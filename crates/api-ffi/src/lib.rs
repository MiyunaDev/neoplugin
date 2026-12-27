//! Embedded Native Integration (C ABI / UniFFI-compatible facade) for Mobile & Desktop hosts.

use base64::Engine as _;
use serde_json::{json, Value};
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::runtime::Runtime;
use uee_adapter_aidoku::AidokuAdapter;
use uee_adapter_aniyomi::AniyomiAdapter;
use uee_adapter_api::{AdapterRegistry, SourceDescriptor};
use uee_adapter_kotatsu::KotatsuAdapter;
use uee_adapter_legado::LegadoAdapter;
use uee_adapter_lnreader::LnReaderPocAdapter;
use uee_adapter_mangayomi::MangayomiAdapter;
use uee_adapter_shosetsu::ShosetsuAdapter;
use uee_adapter_sora::SoraAdapter;
use uee_auth::AuthenticationManager;
use uee_broker::{CapabilityBroker, JsonRpcRequest, JsonRpcResponse};
use uee_cap_connector::{AuthCapabilityProvider, ConfigurationProvider, SecureKeyringProvider};
use uee_cap_source::SourceCapabilityProvider;
use uee_cap_theme::{ThemeCapabilityProvider, ThemeRegistry, ThemeRuntime};
use uee_config::{ConfigScope, ConfigurationManager, ConfigurationRegistry, ConfigurationWatcher};
use uee_core::{
    BrokerErrorCode, HealthMonitor, HealthState, LogBuffer, MetricsRegistry, PluginManifest,
    PluginState, UeeError,
};
use uee_network::NetworkClientManager;
use uee_package_manager::{unpack_mpk_bytes, UnpackOptions};
use uee_permissions::{
    PermissionStore, SecurityAuditEvent, SecurityAuditEventType, SecurityAuditLog,
    SecurityAuditResult,
};
use uee_repository_manager::{RepositoryManager, RepositoryManagerConfig};
use uee_runtime_manager::RuntimeManager;
use uee_runtime_quickjs::QuickJsRuntime;
use uee_runtime_wasm::WasmRuntime;
use uee_storage::{PluginRecord, UeeStorage};

/// C ABI version constant (`v1.0`).
pub const UEE_ABI_VERSION: u32 = 0x0001_0000;

pub struct ExtensionEngine {
    rt: Runtime,
    data_root: PathBuf,
    storage: Arc<UeeStorage>,
    permissions: Arc<PermissionStore>,
    broker: Arc<CapabilityBroker>,
    runtime_manager: Arc<RuntimeManager>,
    repository_manager: Arc<RepositoryManager>,
    log_buffer: Arc<LogBuffer>,
    audit_log: Arc<SecurityAuditLog>,
    keyring: Arc<SecureKeyringProvider>,
    configuration: Arc<ConfigurationProvider>,
    auth_manager: Arc<AuthenticationManager>,
    config_manager: Arc<ConfigurationManager>,
    metrics_registry: Arc<MetricsRegistry>,
    health_monitor: Arc<HealthMonitor>,
    adapter_registry: Arc<AdapterRegistry>,
}

impl ExtensionEngine {
    pub fn init(data_dir: &str) -> Result<Self, UeeError> {
        let rt = Runtime::new()
            .map_err(|e| UeeError::Internal(format!("Failed creating Tokio runtime: {e}")))?;
        let data_root = PathBuf::from(data_dir);
        let db_path = data_root.join("uee.db");

        let (
            storage,
            permissions,
            broker,
            runtime_manager,
            repository_manager,
            log_buffer,
            audit_log,
            keyring,
            configuration,
            auth_manager,
            config_manager,
            metrics_registry,
            health_monitor,
            adapter_registry,
        ) = rt.block_on(async {
            let health_monitor = Arc::new(HealthMonitor::new(HealthState::Starting));
            let metrics_registry = Arc::new(MetricsRegistry::default());

            let storage = Arc::new(UeeStorage::connect(&db_path, &data_root).await?);
            health_monitor.set_component_health("storage", HealthState::Healthy, true, None);

            let permissions = Arc::new(PermissionStore::new());
            let network = Arc::new(NetworkClientManager::new());

            let broker = Arc::new(CapabilityBroker::with_core_providers(
                permissions.clone(),
                storage.clone(),
                network,
            ));

            let theme_registry = Arc::new(ThemeRegistry::new());
            broker.register_provider(Arc::new(ThemeCapabilityProvider::new(
                theme_registry.clone(),
            )));

            let keyring = Arc::new(SecureKeyringProvider::new());
            broker.register_provider(keyring.clone());
            broker.register_provider(Arc::new(AuthCapabilityProvider::new(keyring.clone())));

            let configuration = Arc::new(ConfigurationProvider::new());
            broker.register_provider(configuration.clone());

            let runtime_manager = Arc::new(RuntimeManager::new(broker.clone()));
            runtime_manager
                .register_runtime(Arc::new(QuickJsRuntime::new()))
                .await?;
            runtime_manager
                .register_runtime(Arc::new(WasmRuntime::new()?))
                .await?;
            runtime_manager
                .register_runtime(Arc::new(ThemeRuntime::new(theme_registry)))
                .await?;
            health_monitor.set_component_health("runtime_manager", HealthState::Healthy, true, None);

            broker.register_provider(Arc::new(SourceCapabilityProvider::new(
                runtime_manager.clone(),
            )));
            health_monitor.set_component_health("broker", HealthState::Healthy, true, None);

            let repo_config = RepositoryManagerConfig {
                cache_dir: Some(data_root.join("repo-cache")),
                ..Default::default()
            };
            let repository_manager = Arc::new(
                RepositoryManager::new(repo_config)
                    .map_err(|e| UeeError::Internal(format!("RepositoryManager init failed: {e}")))?,
            );
            let log_buffer = Arc::new(LogBuffer::default());
            let audit_log = Arc::new(SecurityAuditLog::new());

            let auth_manager = Arc::new(AuthenticationManager::new(Some(storage.pool().clone())));
            health_monitor.set_component_health("auth", HealthState::Healthy, true, None);

            let config_manager = Arc::new(ConfigurationManager::new(
                Arc::new(ConfigurationRegistry::new()),
                Arc::new(ConfigurationWatcher::new(128)),
            ));
            health_monitor.set_component_health("config", HealthState::Healthy, true, None);

            let adapter_registry = Arc::new(AdapterRegistry::new());
            adapter_registry.register(Arc::new(AidokuAdapter::new(
                broker.clone(),
                storage.clone(),
            )?))?;
            adapter_registry.register(Arc::new(AniyomiAdapter::new(
                broker.clone(),
                storage.clone(),
            )?))?;
            adapter_registry.register(Arc::new(KotatsuAdapter::new(
                broker.clone(),
                storage.clone(),
            )?))?;
            adapter_registry.register(Arc::new(LegadoAdapter::new(
                broker.clone(),
                storage.clone(),
            )))?;
            adapter_registry.register(Arc::new(LnReaderPocAdapter::new(
                broker.clone(),
                runtime_manager.clone(),
                storage.clone(),
                data_root.clone(),
            )))?;
            adapter_registry.register(Arc::new(MangayomiAdapter::new(
                broker.clone(),
                runtime_manager.clone(),
                storage.clone(),
                data_root.clone(),
            )))?;
            adapter_registry.register(Arc::new(ShosetsuAdapter::new(
                broker.clone(),
                runtime_manager.clone(),
                storage.clone(),
                data_root.clone(),
            )))?;
            adapter_registry.register(Arc::new(SoraAdapter::new(
                broker.clone(),
                runtime_manager.clone(),
                storage.clone(),
                data_root.clone(),
            )))?;
            health_monitor.set_component_health("adapters", HealthState::Healthy, true, None);
            health_monitor.set_engine_state(HealthState::Healthy);

            Ok::<_, UeeError>((
                storage,
                permissions,
                broker,
                runtime_manager,
                repository_manager,
                log_buffer,
                audit_log,
                keyring,
                configuration,
                auth_manager,
                config_manager,
                metrics_registry,
                health_monitor,
                adapter_registry,
            ))
        })?;

        Ok(Self {
            rt,
            data_root,
            storage,
            permissions,
            broker,
            runtime_manager,
            repository_manager,
            log_buffer,
            audit_log,
            keyring,
            configuration,
            auth_manager,
            config_manager,
            metrics_registry,
            health_monitor,
            adapter_registry,
        })
    }

    pub fn repository_manager(&self) -> &Arc<RepositoryManager> {
        &self.repository_manager
    }

    pub fn log_buffer(&self) -> &Arc<LogBuffer> {
        &self.log_buffer
    }

    pub fn audit_log(&self) -> &Arc<SecurityAuditLog> {
        &self.audit_log
    }

    pub fn keyring(&self) -> &Arc<SecureKeyringProvider> {
        &self.keyring
    }

    pub fn configuration(&self) -> &Arc<ConfigurationProvider> {
        &self.configuration
    }

    pub fn auth_manager(&self) -> &Arc<AuthenticationManager> {
        &self.auth_manager
    }

    pub fn config_manager(&self) -> &Arc<ConfigurationManager> {
        &self.config_manager
    }

    pub fn metrics_registry(&self) -> &Arc<MetricsRegistry> {
        &self.metrics_registry
    }

    pub fn health_monitor(&self) -> &Arc<HealthMonitor> {
        &self.health_monitor
    }

    pub fn adapter_registry(&self) -> &Arc<AdapterRegistry> {
        &self.adapter_registry
    }

    /// Returns a JSON representation of the current engine and component health report.
    pub fn health_json(&self) -> String {
        serde_json::to_string(&self.health_monitor.report()).unwrap_or_else(|_| "{}".into())
    }

    /// Reads a configuration value (or full namespace object when `key` is `None`).
    pub fn get_config(
        &self,
        scope: ConfigScope,
        scope_id: &str,
        namespace: &str,
        key: Option<&str>,
    ) -> Result<Value, String> {
        self.config_manager
            .get(scope, scope_id, namespace, key)
            .map_err(|e| e.to_string())
    }

    /// Sets a single configuration key and returns the updated revision.
    pub fn set_config(
        &self,
        scope: ConfigScope,
        scope_id: &str,
        namespace: &str,
        key: &str,
        value: Value,
        expected_revision: Option<u64>,
    ) -> Result<u64, String> {
        self.config_manager
            .set(scope, scope_id, namespace, key, value, expected_revision)
            .map(|res| res.revision)
            .map_err(|e| e.to_string())
    }

    pub fn install_package(
        &self,
        mpk_bytes: &[u8],
        allow_local_network: bool,
    ) -> Result<String, UeeError> {
        let staging = self.data_root.join("plugins").join("staging");
        if staging.exists() {
            let _ = std::fs::remove_dir_all(&staging);
        }
        let res = unpack_mpk_bytes(
            mpk_bytes,
            &staging,
            &UnpackOptions {
                verify_checksums: true,
                ..Default::default()
            },
        )?;

        let final_dir = self.data_root.join("plugins").join(&res.manifest.id);
        if final_dir.exists() {
            let _ = std::fs::remove_dir_all(&final_dir);
        }
        std::fs::rename(&staging, &final_dir)
            .map_err(|e| UeeError::Internal(format!("Failed moving unpacked plugin: {e}")))?;

        self.permissions
            .grant_from_manifest(&res.manifest, allow_local_network);

        let manifest_json = serde_json::to_string(&res.manifest)
            .map_err(|e| UeeError::Internal(e.to_string()))?;
        let plugin_id = res.manifest.id.clone();
        let version = res.manifest.version.clone();
        let rec = PluginRecord {
            id: plugin_id.clone(),
            version: version.clone(),
            state: PluginState::Inactive,
            install_dir: final_dir.to_string_lossy().to_string(),
            manifest_json,
        };
        self.rt.block_on(async {
            self.storage.upsert_plugin(&rec).await?;
            self.storage
                .record_extension_version(
                    &plugin_id,
                    &version,
                    &final_dir.to_string_lossy(),
                    true,
                )
                .await
        })?;
        self.audit_log.record(SecurityAuditEvent::new(
            &plugin_id,
            SecurityAuditEventType::PermissionGranted,
            SecurityAuditResult::Success,
        ));
        Ok(plugin_id)
    }

    pub fn get_extension_details(&self, plugin_id: &str) -> Result<PluginRecord, UeeError> {
        self.rt
            .block_on(self.storage.get_plugin(plugin_id))?
            .ok_or_else(|| UeeError::NotFound(format!("Plugin '{plugin_id}' not found")))
    }

    pub fn uninstall_package(&self, plugin_id: &str) -> Result<(), UeeError> {
        self.rt.block_on(async {
            let existing = self.storage.get_plugin(plugin_id).await?;
            let _ = self.runtime_manager.deactivate(plugin_id).await;
            if let Some(rec) = existing {
                let install_path = PathBuf::from(&rec.install_dir);
                if install_path.exists() {
                    let _ = std::fs::remove_dir_all(&install_path);
                }
            } else {
                let fallback_dir = self.data_root.join("plugins").join(plugin_id);
                if fallback_dir.exists() {
                    let _ = std::fs::remove_dir_all(&fallback_dir);
                }
            }
            self.storage.remove_plugin(plugin_id).await?;
            self.log_buffer.clear(plugin_id);
            self.audit_log.record(SecurityAuditEvent::new(
                plugin_id,
                SecurityAuditEventType::PermissionRevoked,
                SecurityAuditResult::Success,
            ));
            Ok(())
        })
    }

    pub fn enable(&self, plugin_id: &str) -> Result<(), UeeError> {
        self.rt.block_on(async {
            let mut rec = self
                .storage
                .get_plugin(plugin_id)
                .await?
                .ok_or_else(|| UeeError::NotFound(format!("Plugin '{plugin_id}' not found")))?;
            let manifest = PluginManifest::parse_json(&rec.manifest_json)?;
            self.runtime_manager
                .activate(manifest, PathBuf::from(&rec.install_dir))
                .await?;
            rec.state = PluginState::Active;
            self.storage.upsert_plugin(&rec).await
        })
    }

    pub fn disable(&self, plugin_id: &str) -> Result<(), UeeError> {
        self.rt.block_on(async {
            self.runtime_manager.deactivate(plugin_id).await?;
            if let Some(mut rec) = self.storage.get_plugin(plugin_id).await? {
                rec.state = PluginState::Inactive;
                self.storage.upsert_plugin(&rec).await?;
            }
            Ok(())
        })
    }

    pub fn invoke_rpc(&self, plugin_id: &str, rpc_json: &str) -> String {
        let resp = match serde_json::from_str::<JsonRpcRequest>(rpc_json) {
            Ok(req) => match self.try_handle_host_rpc(plugin_id, &req) {
                Some(Ok(result)) => JsonRpcResponse::success(req.id, result),
                Some(Err(err)) => JsonRpcResponse::error(
                    Some(req.id),
                    err.to_broker_code(),
                    err.to_string(),
                ),
                None => self.rt.block_on(self.broker.handle_rpc(plugin_id, req)),
            },
            Err(e) => JsonRpcResponse::error(
                None,
                BrokerErrorCode::ParseError,
                format!("Invalid JSON-RPC request: {e}"),
            ),
        };
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into())
    }

    fn try_handle_host_rpc(
        &self,
        plugin_id: &str,
        req: &JsonRpcRequest,
    ) -> Option<Result<Value, UeeError>> {
        let params = req.params.as_ref().unwrap_or(&Value::Null);
        match req.method.as_str() {
            "package.install" => Some((|| {
                let b64 = params
                    .get("mpkBase64")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing mpkBase64".into()))?;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|e| UeeError::Validation(format!("Invalid base64 mpkBytes: {e}")))?;
                let allow_local = params
                    .get("allowLocalNetwork")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let id = self.install_package(&bytes, allow_local)?;
                Ok(json!({ "pluginId": id }))
            })()),
            "package.uninstall" => Some((|| {
                let pid = params
                    .get("pluginId")
                    .and_then(|v| v.as_str())
                    .unwrap_or(plugin_id);
                self.uninstall_package(pid)?;
                Ok(json!({ "ok": true }))
            })()),
            "package.enable" => Some((|| {
                let pid = params
                    .get("pluginId")
                    .and_then(|v| v.as_str())
                    .unwrap_or(plugin_id);
                self.enable(pid)?;
                Ok(json!({ "ok": true }))
            })()),
            "package.disable" => Some((|| {
                let pid = params
                    .get("pluginId")
                    .and_then(|v| v.as_str())
                    .unwrap_or(plugin_id);
                self.disable(pid)?;
                Ok(json!({ "ok": true }))
            })()),
            "adapter.list" => Some(Ok(json!({ "adapters": self.adapter_registry.list() }))),
            "adapter.parseRepository" => Some(self.rt.block_on(async {
                let repo_url = params.get("repoUrl").and_then(|v| v.as_str());
                let payload: Vec<u8> = if let Some(b64) =
                    params.get("payloadBase64").and_then(|v| v.as_str())
                {
                    base64::engine::general_purpose::STANDARD
                        .decode(b64)
                        .map_err(|e| UeeError::Validation(format!("Invalid base64 payload: {e}")))?
                } else if let Some(text) = params.get("payloadText").and_then(|v| v.as_str()) {
                    text.as_bytes().to_vec()
                } else {
                    return Err(UeeError::Validation(
                        "Missing payloadBase64 or payloadText".into(),
                    ));
                };
                let adapter = if let Some(eco) =
                    params.get("ecosystemId").and_then(|v| v.as_str())
                {
                    self.adapter_registry.get(eco).ok_or_else(|| {
                        UeeError::NotFound(format!("Unknown ecosystem adapter '{eco}'"))
                    })?
                } else {
                    self.adapter_registry
                        .detect_by_repo_url_or_payload(repo_url, &payload)
                        .ok_or_else(|| {
                            UeeError::NotFound("No matching ecosystem adapter found".into())
                        })?
                };
                let parsed = adapter.parse_repository(repo_url, &payload).await?;
                serde_json::to_value(parsed).map_err(|e| UeeError::Internal(e.to_string()))
            })),
            "adapter.registerSource" => Some(self.rt.block_on(async {
                let eco = params
                    .get("ecosystemId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing ecosystemId".into()))?;
                let desc_val = params
                    .get("descriptor")
                    .cloned()
                    .ok_or_else(|| UeeError::Validation("Missing descriptor".into()))?;
                let desc: SourceDescriptor = serde_json::from_value(desc_val)
                    .map_err(|e| UeeError::Validation(format!("Invalid SourceDescriptor: {e}")))?;
                let adapter = self.adapter_registry.get(eco).ok_or_else(|| {
                    UeeError::NotFound(format!("Unknown ecosystem adapter '{eco}'"))
                })?;
                adapter.register_source(desc).await?;
                Ok(json!({ "ok": true }))
            })),
            "adapter.initializeRuntime" => Some(self.rt.block_on(async {
                let eco = params
                    .get("ecosystemId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing ecosystemId".into()))?;
                let source_id = params
                    .get("sourceId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing sourceId".into()))?;
                let adapter = self.adapter_registry.get(eco).ok_or_else(|| {
                    UeeError::NotFound(format!("Unknown ecosystem adapter '{eco}'"))
                })?;
                let state = adapter.initialize_runtime(source_id).await?;
                Ok(json!({ "state": state }))
            })),
            "adapter.invokeSource" => Some(self.rt.block_on(async {
                let eco = params
                    .get("ecosystemId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing ecosystemId".into()))?;
                let source_id = params
                    .get("sourceId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing sourceId".into()))?;
                let operation = params
                    .get("operation")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing operation".into()))?;
                let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
                let adapter = self.adapter_registry.get(eco).ok_or_else(|| {
                    UeeError::NotFound(format!("Unknown ecosystem adapter '{eco}'"))
                })?;
                adapter.invoke_source_method(source_id, operation, args).await
            })),
            _ => None,
        }
    }
}

// --- C ABI Exports for Android JNI / iOS Swift / Desktop N-API ---

/// Returns the UEE C ABI version (`0x0001_0000` = v1.0).
#[no_mangle]
pub extern "C" fn uee_abi_version() -> u32 {
    UEE_ABI_VERSION
}

#[no_mangle]
pub unsafe extern "C" fn uee_engine_create(data_dir: *const c_char) -> *mut ExtensionEngine {
    if data_dir.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(dir_str) = CStr::from_ptr(data_dir).to_str() else {
        return std::ptr::null_mut();
    };
    match ExtensionEngine::init(dir_str) {
        Ok(engine) => Box::into_raw(Box::new(engine)),
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn uee_engine_invoke_rpc(
    engine: *mut ExtensionEngine,
    plugin_id: *const c_char,
    rpc_json: *const c_char,
) -> *mut c_char {
    if engine.is_null() || plugin_id.is_null() || rpc_json.is_null() {
        return std::ptr::null_mut();
    }
    let engine = &*engine;
    let pid = CStr::from_ptr(plugin_id).to_str().unwrap_or("");
    let rpc = CStr::from_ptr(rpc_json).to_str().unwrap_or("{}");
    let out = engine.invoke_rpc(pid, rpc);
    CString::new(out)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        None
    } else {
        CStr::from_ptr(ptr).to_str().ok()
    }
}

fn string_into_raw(s: String) -> *mut c_char {
    CString::new(s)
        .map(CString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

fn parse_config_scope(scope: Option<&str>) -> Result<ConfigScope, String> {
    match scope {
        None | Some("") => Ok(ConfigScope::HostApplication),
        Some(raw) => serde_json::from_value(Value::String(raw.to_string()))
            .map_err(|e| format!("Invalid config scope '{raw}': {e}")),
    }
}

/// Returns the engine and component health report as a JSON C-string (free with `uee_engine_free_string`).
#[no_mangle]
pub unsafe extern "C" fn uee_engine_health(engine: *mut ExtensionEngine) -> *mut c_char {
    if engine.is_null() {
        return std::ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let engine = &*engine;
        string_into_raw(engine.health_json())
    }))
    .unwrap_or(std::ptr::null_mut())
}

/// Reads a configuration value or namespace object as a JSON C-string (free with `uee_engine_free_string`).
#[no_mangle]
pub unsafe extern "C" fn uee_engine_get_config(
    engine: *mut ExtensionEngine,
    scope: *const c_char,
    scope_id: *const c_char,
    namespace: *const c_char,
    key: *const c_char,
) -> *mut c_char {
    if engine.is_null() {
        return std::ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let engine = &*engine;
        let parsed_scope = match parse_config_scope(cstr_to_str(scope)) {
            Ok(s) => s,
            Err(e) => return string_into_raw(json!({ "ok": false, "error": e }).to_string()),
        };
        let sid = cstr_to_str(scope_id).unwrap_or("host");
        let ns = cstr_to_str(namespace).unwrap_or("engine");
        let key_opt = cstr_to_str(key).filter(|k| !k.is_empty());

        let payload = match engine.get_config(parsed_scope, sid, ns, key_opt) {
            Ok(val) => json!({ "ok": true, "value": val }),
            Err(err) => json!({ "ok": false, "error": err }),
        };
        string_into_raw(payload.to_string())
    }))
    .unwrap_or(std::ptr::null_mut())
}

/// Sets a single configuration key from a JSON value C-string and returns a JSON result C-string.
#[no_mangle]
pub unsafe extern "C" fn uee_engine_set_config(
    engine: *mut ExtensionEngine,
    scope: *const c_char,
    scope_id: *const c_char,
    namespace: *const c_char,
    key: *const c_char,
    value_json: *const c_char,
) -> *mut c_char {
    if engine.is_null() || key.is_null() || value_json.is_null() {
        return std::ptr::null_mut();
    }
    catch_unwind(AssertUnwindSafe(|| {
        let engine = &*engine;
        let parsed_scope = match parse_config_scope(cstr_to_str(scope)) {
            Ok(s) => s,
            Err(e) => return string_into_raw(json!({ "ok": false, "error": e }).to_string()),
        };
        let sid = cstr_to_str(scope_id).unwrap_or("host");
        let ns = cstr_to_str(namespace).unwrap_or("engine");
        let Some(key_str) = cstr_to_str(key).filter(|k| !k.is_empty()) else {
            return string_into_raw(
                json!({ "ok": false, "error": "key must be valid non-empty UTF-8" }).to_string(),
            );
        };
        let Some(val_str) = cstr_to_str(value_json) else {
            return string_into_raw(
                json!({ "ok": false, "error": "value_json must be valid UTF-8" }).to_string(),
            );
        };
        let value: Value = match serde_json::from_str(val_str) {
            Ok(v) => v,
            Err(e) => {
                return string_into_raw(
                    json!({ "ok": false, "error": format!("Invalid JSON value: {e}") })
                        .to_string(),
                )
            }
        };

        let payload = match engine.set_config(parsed_scope, sid, ns, key_str, value, None) {
            Ok(rev) => json!({ "ok": true, "revision": rev }),
            Err(err) => json!({ "ok": false, "error": err }),
        };
        string_into_raw(payload.to_string())
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn uee_engine_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}

#[no_mangle]
pub unsafe extern "C" fn uee_engine_destroy(engine: *mut ExtensionEngine) {
    if !engine.is_null() {
        drop(Box::from_raw(engine));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn initializes_ffi_engine_and_lists_capabilities() {
        let dir = tempdir().unwrap();
        let engine = ExtensionEngine::init(dir.path().to_str().unwrap()).unwrap();
        let resp_json = engine.invoke_rpc(
            "org.miyunadev.host",
            r#"{"jsonrpc":"2.0","id":"1","method":"broker.getCapabilities"}"#,
        );
        let parsed: serde_json::Value = serde_json::from_str(&resp_json).unwrap();
        let caps = parsed["result"]["capabilities"].as_array().unwrap();
        assert!(caps.iter().any(|c| c["name"] == "storage.local"));
        assert!(caps.iter().any(|c| c["name"] == "theme.tokens"));
        assert!(caps.iter().any(|c| c["name"] == "source.media"));
        assert!(caps.iter().any(|c| c["name"] == "auth.secureKeyring"));
        assert!(caps.iter().any(|c| c["name"] == "auth.session"));
        assert!(caps.iter().any(|c| c["name"] == "host.configuration"));
    }

    #[test]
    fn exposes_abi_version_and_handles_missing_extension_details() {
        assert_eq!(uee_abi_version(), 0x0001_0000);
        let dir = tempdir().unwrap();
        let engine = ExtensionEngine::init(dir.path().to_str().unwrap()).unwrap();
        let err = engine.get_extension_details("non.existent.plugin").unwrap_err();
        assert!(matches!(err, UeeError::NotFound(_)));
        engine.uninstall_package("non.existent.plugin").unwrap();
    }

    #[test]
    fn exposes_health_and_config_over_rust_and_c_abi() {
        assert_eq!(uee_abi_version(), 0x0001_0000);
        let dir = tempdir().unwrap();
        let data_dir = CString::new(dir.path().to_str().unwrap()).unwrap();

        unsafe {
            let engine = uee_engine_create(data_dir.as_ptr());
            assert!(!engine.is_null());

            // Health via C ABI
            let health_ptr = uee_engine_health(engine);
            assert!(!health_ptr.is_null());
            let health_str = CStr::from_ptr(health_ptr).to_str().unwrap().to_owned();
            uee_engine_free_string(health_ptr);
            let health_val: Value = serde_json::from_str(&health_str).unwrap();
            assert_eq!(health_val["engine"], "HEALTHY");
            assert_eq!(health_val["components"]["auth"]["state"], "HEALTHY");
            assert_eq!(health_val["components"]["config"]["state"], "HEALTHY");

            // Set config via C ABI
            let scope = CString::new("host_application").unwrap();
            let scope_id = CString::new("host").unwrap();
            let ns = CString::new("engine").unwrap();
            let key = CString::new("theme").unwrap();
            let val = CString::new(r#""dark""#).unwrap();
            let set_ptr = uee_engine_set_config(
                engine,
                scope.as_ptr(),
                scope_id.as_ptr(),
                ns.as_ptr(),
                key.as_ptr(),
                val.as_ptr(),
            );
            assert!(!set_ptr.is_null());
            let set_str = CStr::from_ptr(set_ptr).to_str().unwrap().to_owned();
            uee_engine_free_string(set_ptr);
            let set_val: Value = serde_json::from_str(&set_str).unwrap();
            assert_eq!(set_val["ok"], true);
            assert_eq!(set_val["revision"], 1);

            // Get config via C ABI
            let get_ptr = uee_engine_get_config(
                engine,
                scope.as_ptr(),
                scope_id.as_ptr(),
                ns.as_ptr(),
                key.as_ptr(),
            );
            assert!(!get_ptr.is_null());
            let get_str = CStr::from_ptr(get_ptr).to_str().unwrap().to_owned();
            uee_engine_free_string(get_ptr);
            let get_val: Value = serde_json::from_str(&get_str).unwrap();
            assert_eq!(get_val["ok"], true);
            assert_eq!(get_val["value"], "dark");

            // AdapterRegistry exposed via adapter.list RPC
            let host_id = CString::new("org.miyunadev.host").unwrap();
            let list_rpc = CString::new(r#"{"jsonrpc":"2.0","id":1,"method":"adapter.list"}"#).unwrap();
            let list_ptr = uee_engine_invoke_rpc(engine, host_id.as_ptr(), list_rpc.as_ptr());
            assert!(!list_ptr.is_null());
            let list_str = CStr::from_ptr(list_ptr).to_str().unwrap().to_owned();
            uee_engine_free_string(list_ptr);
            let list_val: Value = serde_json::from_str(&list_str).unwrap();
            let adapters = list_val["result"]["adapters"].as_array().unwrap();
            assert_eq!(adapters.len(), 8);

            // Null safety check
            assert!(uee_engine_health(std::ptr::null_mut()).is_null());

            uee_engine_destroy(engine);
        }
    }
}
