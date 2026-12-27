//! Phase 6 `EcosystemAdapter` for Kotatsu shared-JAR manga parsers
//! backed by `uee-runtime-jvm` NDJSON sidecar and `UeeStorage` active-source allow-list.

pub mod package;

pub use package::{has_zip_signature, inspect_kotatsu_package, sha256_hex};

use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;
use uee_adapter_api::{
    is_supported_source_operation, AdapterDiagnostics, AdapterError, CompatibilityLevel,
    DependencyArtifact, DependencyPlan, EcosystemAdapter, EcosystemInfo, ExecutionModel, ItemType,
    PackageInspection, PreferenceEntry, RepositoryParseResult, RuntimeRequirement, SourceDescriptor,
};
use uee_broker::CapabilityBroker;
use uee_core::{is_valid_plugin_id, ArtifactType, PluginManifest, PluginState, UeeError};
use uee_runtime_jvm::{JvmRuntime, JvmSidecarConfig};
use uee_runtime_manager::{ExtensionRuntime, LoadedPluginContext};
use uee_storage::UeeStorage;

const ECOSYSTEM_ID: &str = "kotatsu";
/// `UeeStorage` KV key storing the JSON array of active Kotatsu source IDs.
pub const ACTIVE_SOURCES_KV_KEY: &str = "kotatsu:active_sources";
/// Namespace used in `UeeStorage` for Kotatsu's shared active-source allow-list.
pub const KOTATSU_STORAGE_NAMESPACE: &str = "org.koitharu.kotatsu";
const PREFS_KV_KEY: &str = "kotatsu:preferences";
const KV_QUOTA_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone)]
struct RegisteredKotatsuSource {
    descriptor: SourceDescriptor,
    plugin_id: String,
    active: bool,
}

/// `EcosystemAdapter` executing Kotatsu shared-JAR parsers via `uee-runtime-jvm` NDJSON sidecar.
pub struct KotatsuAdapter {
    broker: Arc<CapabilityBroker>,
    storage: Arc<UeeStorage>,
    runtime: Arc<JvmRuntime>,
    runtime_initialized: OnceCell<()>,
    sources: RwLock<HashMap<String, RegisteredKotatsuSource>>,
    logs: RwLock<Vec<String>>,
    last_error: RwLock<Option<String>>,
}

impl KotatsuAdapter {
    /// Creates a new [`KotatsuAdapter`] using the default [`JvmSidecarConfig`].
    pub fn new(broker: Arc<CapabilityBroker>, storage: Arc<UeeStorage>) -> Result<Self, UeeError> {
        Self::with_jvm_config(broker, storage, JvmSidecarConfig::default())
    }

    /// Creates a new [`KotatsuAdapter`] with a custom [`JvmSidecarConfig`] (e.g. for sidecar testing).
    pub fn with_jvm_config(
        broker: Arc<CapabilityBroker>,
        storage: Arc<UeeStorage>,
        config: JvmSidecarConfig,
    ) -> Result<Self, UeeError> {
        Ok(Self {
            broker,
            storage,
            runtime: Arc::new(JvmRuntime::new(config)),
            runtime_initialized: OnceCell::new(),
            sources: RwLock::new(HashMap::new()),
            logs: RwLock::new(Vec::new()),
            last_error: RwLock::new(None),
        })
    }

    /// Deterministically maps a Kotatsu `source_id` to a valid reverse-domain UEE `plugin_id`.
    pub fn plugin_id_for_source(source_id: &str) -> String {
        if is_valid_plugin_id(source_id) {
            return source_id.to_string();
        }
        let sanitized: String = source_id
            .trim()
            .to_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let slug = sanitized.trim_matches('-');
        let slug = if slug.is_empty() { "parser" } else { slug };
        format!("org.koitharu.kotatsu.{slug}")
    }

    /// Returns the persisted active-source allow-list from `UeeStorage` (`kotatsu:active_sources`).
    pub async fn active_sources(&self) -> Result<Vec<String>, UeeError> {
        let raw = self
            .storage
            .kv_get(KOTATSU_STORAGE_NAMESPACE, ACTIVE_SOURCES_KV_KEY)
            .await?;
        let Some(raw) = raw else {
            return Ok(Vec::new());
        };
        serde_json::from_value(raw)
            .map_err(|e| UeeError::Internal(format!("Failed parsing kotatsu:active_sources: {e}")))
    }

    async fn save_active_sources(&self, list: &[String]) -> Result<(), UeeError> {
        let serialized = serde_json::to_value(list).map_err(|e| {
            UeeError::Internal(format!("Failed serializing kotatsu:active_sources: {e}"))
        })?;
        self.storage
            .kv_set(
                KOTATSU_STORAGE_NAMESPACE,
                ACTIVE_SOURCES_KV_KEY,
                &serialized,
                KV_QUOTA_BYTES,
            )
            .await
    }

    async fn add_to_allow_list(&self, source_id: &str) -> Result<(), UeeError> {
        let mut set: BTreeSet<String> = self.active_sources().await?.into_iter().collect();
        set.insert(source_id.to_string());
        let list: Vec<String> = set.into_iter().collect();
        self.save_active_sources(&list).await
    }

    async fn remove_from_allow_list(&self, source_id: &str) -> Result<(), UeeError> {
        let mut set: BTreeSet<String> = self.active_sources().await?.into_iter().collect();
        if set.remove(source_id) {
            let list: Vec<String> = set.into_iter().collect();
            self.save_active_sources(&list).await?;
        }
        Ok(())
    }

    async fn is_in_allow_list(&self, source_id: &str) -> Result<bool, UeeError> {
        let list = self.active_sources().await?;
        Ok(list.iter().any(|id| id == source_id))
    }

    async fn ensure_runtime_initialized(&self) -> Result<(), UeeError> {
        self.runtime_initialized
            .get_or_try_init(|| async { self.runtime.initialize(self.broker.clone()).await })
            .await
            .map(|_| ())
    }

    fn record_log(&self, msg: impl Into<String>) {
        if let Ok(mut guard) = self.logs.write() {
            guard.push(msg.into());
        }
    }

    fn record_error(&self, err: UeeError) -> UeeError {
        let msg = err.to_string();
        if let Ok(mut guard) = self.last_error.write() {
            *guard = Some(msg.clone());
        }
        self.record_log(format!("ERROR: {msg}"));
        err
    }

    fn get_registered(&self, source_id: &str) -> Result<RegisteredKotatsuSource, UeeError> {
        self.sources
            .read()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .get(source_id)
            .cloned()
            .ok_or_else(|| AdapterError::SourceNotFound(source_id.to_string()).into())
    }

    async fn load_prefs_map(&self, plugin_id: &str) -> Result<HashMap<String, Value>, UeeError> {
        let raw = self.storage.kv_get(plugin_id, PREFS_KV_KEY).await?;
        let Some(raw) = raw else {
            return Ok(HashMap::new());
        };
        serde_json::from_value(raw)
            .map_err(|e| UeeError::Internal(format!("Failed parsing stored preferences: {e}")))
    }

    async fn save_prefs_map(
        &self,
        plugin_id: &str,
        map: &HashMap<String, Value>,
    ) -> Result<(), UeeError> {
        let serialized = serde_json::to_value(map)
            .map_err(|e| UeeError::Internal(format!("Failed serializing preferences: {e}")))?;
        self.storage
            .kv_set(plugin_id, PREFS_KV_KEY, &serialized, KV_QUOTA_BYTES)
            .await
    }

    fn build_sidecar_manifest(reg: &RegisteredKotatsuSource) -> Result<PluginManifest, UeeError> {
        let entry = reg
            .descriptor
            .metadata
            .get("jarEntry")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("kotatsu-parsers.jar");

        PluginManifest::parse_json(
            &json!({
                "id": reg.plugin_id,
                "name": reg.descriptor.name,
                "version": reg.descriptor.version,
                "engines": { "miyuna": "^1.0.0" },
                "artifact": { "type": "jvm-module", "entry": entry },
                "capabilities": []
            })
            .to_string(),
        )
    }
}

#[async_trait]
impl EcosystemAdapter for KotatsuAdapter {
    fn ecosystem_info(&self) -> EcosystemInfo {
        EcosystemInfo {
            ecosystem_id: ECOSYSTEM_ID.to_string(),
            display_name: "Kotatsu".to_string(),
            item_types: vec![ItemType::Manga],
            platforms: vec![
                "android".into(),
                "windows".into(),
                "linux".into(),
                "macos".into(),
            ],
            compatibility_level: CompatibilityLevel::L3,
        }
    }

    fn execution_model(&self) -> ExecutionModel {
        ExecutionModel::JvmSidecar {
            min_java_version: 21,
            requires_core_jar: true,
            transport: "stdio".to_string(),
        }
    }

    fn can_handle_repository(&self, repo_url: Option<&str>, payload: &[u8]) -> bool {
        if has_zip_signature(payload) {
            return true;
        }
        if let Some(url) = repo_url {
            let lower = url.to_ascii_lowercase();
            if lower.contains("kotatsu") || lower.ends_with(".jar") {
                return true;
            }
        }
        false
    }

    async fn inspect_package(
        &self,
        bytes: &[u8],
        filename_hint: Option<&str>,
    ) -> Result<PackageInspection, UeeError> {
        inspect_kotatsu_package(bytes, filename_hint)
    }

    async fn parse_repository(
        &self,
        repo_url: Option<&str>,
        payload: &[u8],
    ) -> Result<RepositoryParseResult, UeeError> {
        if payload.is_empty() {
            return Err(AdapterError::InvalidPayload("Empty Kotatsu repository payload".into()).into());
        }

        if has_zip_signature(payload) {
            let inspection = inspect_kotatsu_package(payload, Some("kotatsu-parsers.jar"))?;
            if !inspection.valid {
                return Err(AdapterError::InvalidPayload(
                    inspection.warnings.join("; "),
                )
                .into());
            }
            let sources = inspection
                .embedded_assets
                .iter()
                .filter_map(|path| {
                    let stem = path
                        .strip_prefix("org/koitharu/kotatsu/parsers/site/")
                        .and_then(|s| s.strip_suffix(".class"))?;
                    if stem.contains('$') {
                        return None;
                    }
                    let id = stem.replace('/', ".").to_ascii_lowercase();
                    Some(SourceDescriptor {
                        id,
                        ecosystem_id: ECOSYSTEM_ID.to_string(),
                        name: stem.rsplit('/').next().unwrap_or(stem).to_string(),
                        version: "1.0.0".to_string(),
                        base_url: None,
                        language: None,
                        item_types: vec![ItemType::Manga],
                        package_url: repo_url.map(str::to_string),
                        icon_url: None,
                        nsfw: false,
                        metadata: json!({
                            "jarSha256": inspection.checksum_sha256,
                            "classPath": path,
                        }),
                    })
                })
                .collect();

            return Ok(RepositoryParseResult {
                ecosystem_id: ECOSYSTEM_ID.to_string(),
                repo_format: "kotatsu-shared-jar".to_string(),
                repo_url: repo_url.map(str::to_string),
                sources,
            });
        }

        // Also accept pre-scanned JSON array of SourceDescriptor
        let sources: Vec<SourceDescriptor> = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid Kotatsu repository payload: {e}"))
        })?;
        Ok(RepositoryParseResult {
            ecosystem_id: ECOSYSTEM_ID.to_string(),
            repo_format: "kotatsu-json".to_string(),
            repo_url: repo_url.map(str::to_string),
            sources,
        })
    }

    async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
        serde_json::from_slice(payload)
            .map_err(|e| AdapterError::InvalidPayload(format!("Invalid Kotatsu manifest: {e}")).into())
    }

    fn runtime_requirements(&self) -> Vec<RuntimeRequirement> {
        vec![RuntimeRequirement {
            runtime_id: "jvm".to_string(),
            min_version: Some("21".to_string()),
            optional: false,
        }]
    }

    async fn resolve_dependencies(
        &self,
        _descriptor: &SourceDescriptor,
    ) -> Result<DependencyPlan, UeeError> {
        Ok(DependencyPlan {
            required_artifacts: vec![
                DependencyArtifact {
                    name: "kotatsu-parsers.jar".to_string(),
                    version_req: None,
                    url: None,
                    checksum_sha256: None,
                    required: true,
                },
            ],
            satisfied: true,
            notes: vec![
                "Kotatsu uses a standalone shared parsers JAR with per-source allow-list gating".into(),
            ],
        })
    }

    async fn register_source(&self, descriptor: SourceDescriptor) -> Result<(), UeeError> {
        let source_id = descriptor.id.clone();
        let plugin_id = Self::plugin_id_for_source(&source_id);

        self.add_to_allow_list(&source_id).await?;
        self.sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .insert(
                source_id.clone(),
                RegisteredKotatsuSource {
                    descriptor,
                    plugin_id,
                    active: false,
                },
            );
        self.record_log(format!(
            "Registered Kotatsu source '{source_id}' in {ACTIVE_SOURCES_KV_KEY}"
        ));
        Ok(())
    }

    async fn unregister_source(&self, source_id: &str) -> Result<(), UeeError> {
        self.remove_from_allow_list(source_id).await?;
        let removed = self
            .sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .remove(source_id);
        if let Some(reg) = removed {
            let _ = self.runtime.unload(&reg.plugin_id).await;
        }
        self.record_log(format!(
            "Unregistered Kotatsu source '{source_id}' from {ACTIVE_SOURCES_KV_KEY}"
        ));
        Ok(())
    }

    async fn initialize_runtime(&self, source_id: &str) -> Result<PluginState, UeeError> {
        if !self.is_in_allow_list(source_id).await? {
            return Err(AdapterError::SourceNotFound(format!(
                "Kotatsu source '{source_id}' is not in {ACTIVE_SOURCES_KV_KEY} allow-list"
            ))
            .into());
        }
        let reg = self.get_registered(source_id)?;
        self.ensure_runtime_initialized().await?;

        let manifest = Self::build_sidecar_manifest(&reg)?;
        debug_assert_eq!(manifest.artifact.artifact_type, ArtifactType::JvmModule);

        let install_dir = reg
            .descriptor
            .metadata
            .get("installDir")
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);

        let ctx = LoadedPluginContext {
            manifest,
            install_dir,
            cancel_token: CancellationToken::new(),
        };

        if let Err(err) = self.runtime.load(&ctx).await {
            return Err(self.record_error(err));
        }

        if let Ok(mut guard) = self.sources.write() {
            if let Some(entry) = guard.get_mut(source_id) {
                entry.active = true;
            }
        }
        self.record_log(format!(
            "Initialized JVM sidecar for Kotatsu source '{source_id}'"
        ));
        Ok(PluginState::Active)
    }

    async fn invoke_source_method(
        &self,
        source_id: &str,
        operation: &str,
        args: Value,
    ) -> Result<Value, UeeError> {
        if !is_supported_source_operation(operation) {
            return Err(AdapterError::UnsupportedOperation(operation.to_string()).into());
        }

        if !self.is_in_allow_list(source_id).await? {
            return Err(AdapterError::SourceNotFound(format!(
                "Kotatsu source '{source_id}' is not in {ACTIVE_SOURCES_KV_KEY} allow-list"
            ))
            .into());
        }

        let reg = self.get_registered(source_id)?;
        if !reg.active {
            return Err(AdapterError::Runtime(format!(
                "Kotatsu source '{source_id}' is not active; call initialize_runtime first"
            ))
            .into());
        }

        let mut payload = match args {
            Value::Object(map) => Value::Object(map),
            Value::Null => json!({}),
            other => json!({ "input": other }),
        };
        if let Some(obj) = payload.as_object_mut() {
            obj.entry("sourceId")
                .or_insert_with(|| Value::String(source_id.to_string()));
        }

        self.runtime
            .invoke(&reg.plugin_id, operation, payload)
            .await
            .map_err(|e| self.record_error(e))
    }

    async fn get_preferences(&self, source_id: &str) -> Result<Vec<PreferenceEntry>, UeeError> {
        let reg = self.get_registered(source_id)?;
        let map = self.load_prefs_map(&reg.plugin_id).await?;
        Ok(map
            .into_iter()
            .map(|(key, value)| PreferenceEntry {
                key,
                title: None,
                kind: "json".to_string(),
                value,
                default_value: None,
                options: Vec::new(),
            })
            .collect())
    }

    async fn set_preference(
        &self,
        source_id: &str,
        key: &str,
        value: Value,
    ) -> Result<(), UeeError> {
        let reg = self.get_registered(source_id)?;
        let mut map = self.load_prefs_map(&reg.plugin_id).await?;
        map.insert(key.to_string(), value);
        self.save_prefs_map(&reg.plugin_id, &map).await
    }

    async fn handle_host_request(
        &self,
        source_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, UeeError> {
        let reg = self.get_registered(source_id)?;
        let (capability, operation) = match method {
            "network.fetch" | "fetch" | "http" => ("network.fetch", "fetch"),
            "storage.kv" | "kv" => ("storage.kv", "get"),
            _ => {
                return Err(AdapterError::UnsupportedOperation(format!(
                    "Unsupported Kotatsu host request '{method}'"
                ))
                .into());
            }
        };
        self.broker
            .invoke_capability(&reg.plugin_id, capability, operation, params)
            .await
    }

    async fn diagnostics(&self, _source_id: Option<&str>) -> Result<AdapterDiagnostics, UeeError> {
        let active_sources = self
            .sources
            .read()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .values()
            .filter(|s| s.active)
            .count();
        let last_error = self
            .last_error
            .read()
            .map_err(|_| UeeError::Internal("last_error lock poisoned".into()))?
            .clone();
        let logs = self
            .logs
            .read()
            .map_err(|_| UeeError::Internal("logs lock poisoned".into()))?
            .clone();

        Ok(AdapterDiagnostics {
            ecosystem_id: ECOSYSTEM_ID.to_string(),
            healthy: last_error.is_none(),
            active_sources,
            memory_bytes: None,
            fuel_consumed: None,
            last_error,
            logs,
        })
    }

    async fn dispose_runtime(&self, source_id: &str) -> Result<(), UeeError> {
        let reg = self.get_registered(source_id)?;
        self.runtime.unload(&reg.plugin_id).await?;
        if let Ok(mut guard) = self.sources.write() {
            if let Some(entry) = guard.get_mut(source_id) {
                entry.active = false;
            }
        }
        self.record_log(format!(
            "Disposed JVM sidecar for Kotatsu source '{source_id}'"
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use uee_permissions::PermissionStore;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    async fn make_adapter() -> (KotatsuAdapter, tempfile::TempDir) {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let adapter = KotatsuAdapter::new(broker, storage).unwrap();
        (adapter, dir)
    }

    fn build_shared_jar_bytes() -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            zip.start_file("META-INF/MANIFEST.MF", opts).unwrap();
            zip.write_all(b"Manifest-Version: 1.0\r\n").unwrap();
            zip.start_file("org/koitharu/kotatsu/parsers/site/en/MangaDex.class", opts)
                .unwrap();
            zip.write_all(&[0xCA, 0xFE, 0xBA, 0xBE]).unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    #[tokio::test]
    async fn ecosystem_metadata_and_execution_model() {
        let (adapter, _dir) = make_adapter().await;
        let info = adapter.ecosystem_info();
        assert_eq!(info.ecosystem_id, "kotatsu");
        assert_eq!(info.item_types, vec![ItemType::Manga]);
        assert_eq!(info.compatibility_level, CompatibilityLevel::L3);

        assert_eq!(
            adapter.execution_model(),
            ExecutionModel::JvmSidecar {
                min_java_version: 21,
                requires_core_jar: true,
                transport: "stdio".into(),
            }
        );
    }

    #[tokio::test]
    async fn inspect_package_validates_shared_jar_and_parses_parsers() {
        let (adapter, _dir) = make_adapter().await;
        let jar = build_shared_jar_bytes();
        let expected_sha = sha256_hex(&jar);

        let ok = adapter
            .inspect_package(&jar, Some("kotatsu-parsers.jar"))
            .await
            .unwrap();
        assert!(ok.valid);
        assert_eq!(ok.format, "jar");
        assert_eq!(ok.checksum_sha256, expected_sha);

        let parsed = adapter
            .parse_repository(Some("https://example.com/kotatsu-parsers.jar"), &jar)
            .await
            .unwrap();
        assert_eq!(parsed.repo_format, "kotatsu-shared-jar");
        assert_eq!(parsed.sources.len(), 1);
        assert_eq!(parsed.sources[0].id, "en.mangadex");

        let bad = adapter
            .inspect_package(b"invalid-jar", Some("bad.jar"))
            .await
            .unwrap();
        assert!(!bad.valid);
    }

    #[tokio::test]
    async fn register_and_unregister_manage_allow_list_in_storage() {
        let (adapter, _dir) = make_adapter().await;
        let desc = SourceDescriptor {
            id: "en.mangadex".into(),
            ecosystem_id: "kotatsu".into(),
            name: "MangaDex".into(),
            version: "1.0.0".into(),
            base_url: Some("https://mangadex.org".into()),
            language: Some("en".into()),
            item_types: vec![ItemType::Manga],
            package_url: None,
            icon_url: None,
            nsfw: false,
            metadata: Value::Null,
        };

        assert!(adapter.active_sources().await.unwrap().is_empty());
        adapter.register_source(desc).await.unwrap();
        assert_eq!(
            adapter.active_sources().await.unwrap(),
            vec!["en.mangadex".to_string()]
        );

        adapter.unregister_source("en.mangadex").await.unwrap();
        assert!(adapter.active_sources().await.unwrap().is_empty());
    }
}
