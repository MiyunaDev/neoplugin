//! Axum REST + WebSocket JSON-RPC 2.0 gateway with local bearer-token authentication.

use axum::{
    body::Bytes,
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::cors::CorsLayer;
use uee_adapter_aidoku::AidokuAdapter;
use uee_adapter_aniyomi::AniyomiAdapter;
use uee_adapter_api::{AdapterRegistry, ItemType, RepositoryParseResult};
use uee_adapter_kotatsu::KotatsuAdapter;
use uee_adapter_legado::LegadoAdapter;
use uee_adapter_lnreader::LnReaderPocAdapter;
use uee_adapter_mangayomi::MangayomiAdapter;
use uee_adapter_shosetsu::ShosetsuAdapter;
use uee_adapter_sora::SoraAdapter;
use uee_auth::AuthenticationManager;
use uee_broker::{
    CapabilityBroker, EventDispatcher, EventPolicyManager, EventSubscriptionManager,
    InMemoryEventJournal, InterExtensionBroker, InternalEventBus, JsonRpcRequest,
    PersistentEventJournal, ServiceRegistry,
};
use uee_cap_connector::{AuthCapabilityProvider, ConfigurationProvider, SecureKeyringProvider};
use uee_cap_source::SourceCapabilityProvider;
use uee_cap_theme::{ThemeCapabilityProvider, ThemeRegistry, ThemeRuntime};
use uee_config::{
    ConfigErrorCode, ConfigScope, ConfigurationManager, ConfigurationRegistry,
    ConfigurationWatcher,
};
use uee_core::{
    is_valid_semver, normalize_plugin_id, ArtifactType, CapabilityDeclaration, Contribution,
    ContributionType, DeploymentTarget, DiagnosticBuffer, HealthMonitor, HealthState, LogBuffer,
    LogEntry, LogLevel, MetricsRegistry, PluginArtifact, PluginAuthor, PluginEngines,
    PluginManifest, PluginState, RuntimeTarget, UeeError,
};
use uee_network::NetworkClientManager;
use uee_package_manager::{unpack_mpk_bytes, UnpackOptions};
use uee_permissions::{
    PermissionStore, SecurityAuditEvent, SecurityAuditEventType, SecurityAuditLog,
    SecurityAuditResult,
};
use uee_repository_manager::{
    ExtensionDiscovery, IndexExtension, IndexRef, IndexVersionEntry, RegistryIndex, RepositoryAuth,
    RepositoryConfig, RepositoryError, RepositoryInfo, RepositoryManager, RepositoryManagerConfig,
    RepositoryManifest, RepositoryState, RepositoryType, SearchOptions, TrustPolicy,
};
use uee_runtime_jvm::{JvmRuntime, JvmSidecarConfig};
use uee_runtime_manager::{ExtensionLifecycleState, RuntimeManager, TaskScheduler};
use uee_runtime_quickjs::QuickJsRuntime;
use uee_runtime_wasm::WasmRuntime;
use uee_storage::{PluginRecord, RepositoryRecord, UeeStorage};

pub struct EngineContext {
    pub storage: Arc<UeeStorage>,
    pub permissions: Arc<PermissionStore>,
    pub broker: Arc<CapabilityBroker>,
    pub runtime_manager: Arc<RuntimeManager>,
    pub repository_manager: Arc<RepositoryManager>,
    pub log_buffer: Arc<LogBuffer>,
    pub audit_log: Arc<SecurityAuditLog>,
    pub keyring: Arc<SecureKeyringProvider>,
    pub configuration: Arc<ConfigurationProvider>,
    pub auth_manager: Arc<AuthenticationManager>,
    pub config_manager: Arc<ConfigurationManager>,
    pub metrics_registry: Arc<MetricsRegistry>,
    pub health_monitor: Arc<HealthMonitor>,
    pub diagnostic_buffer: Arc<DiagnosticBuffer>,
    pub task_scheduler: Arc<TaskScheduler>,
    pub event_dispatcher: Arc<EventDispatcher>,
    pub event_journal: Arc<InMemoryEventJournal>,
    pub inter_extension_broker: Arc<InterExtensionBroker>,
    pub adapter_registry: Arc<AdapterRegistry>,
    pub jvm_runtime: Arc<JvmRuntime>,
    pub network_manager: Arc<NetworkClientManager>,
    pub data_root: PathBuf,
    pub auth_token: String,
}

fn push_bootstrap_warn(log_buffer: &LogBuffer, message: String) {
    log_buffer.push(LogEntry {
        timestamp_ms: 0,
        level: LogLevel::Warn,
        extension_id: "bootstrap".to_string(),
        request_id: None,
        message,
        data: None,
    });
}

impl EngineContext {
    pub async fn bootstrap(data_root: PathBuf, auth_token: String) -> Result<Arc<Self>, UeeError> {
        let health_monitor = Arc::new(HealthMonitor::new(HealthState::Starting));
        let metrics_registry = Arc::new(MetricsRegistry::default());
        let diagnostic_buffer = Arc::new(DiagnosticBuffer::new(256));

        let db_path = data_root.join("uee.db");
        let storage = Arc::new(UeeStorage::connect(&db_path, &data_root).await?);
        health_monitor.set_component_health("storage", HealthState::Healthy, true, None);

        let permissions = Arc::new(PermissionStore::new());
        let network = Arc::new(NetworkClientManager::new());

        let broker = Arc::new(CapabilityBroker::with_core_providers(
            permissions.clone(),
            storage.clone(),
            network.clone(),
        ));

        let theme_registry = Arc::new(ThemeRegistry::new());
        broker.register_provider(Arc::new(ThemeCapabilityProvider::new(theme_registry.clone())));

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
        let jvm_runtime = Arc::new(JvmRuntime::new(JvmSidecarConfig::default()));
        runtime_manager
            .register_runtime(jvm_runtime.clone())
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

        let task_scheduler = runtime_manager.scheduler().clone();

        let event_bus = Arc::new(InternalEventBus::new(256));
        let event_subs = Arc::new(EventSubscriptionManager::new(64));
        let event_policy = Arc::new(EventPolicyManager::new(Default::default()));
        let event_journal = Arc::new(InMemoryEventJournal::default());
        let event_dispatcher = Arc::new(
            EventDispatcher::new(event_bus, event_subs, event_policy)
                .with_journal(event_journal.clone())
                .with_permissions(permissions.clone()),
        );

        let service_registry = Arc::new(ServiceRegistry::new());
        let inter_extension_broker =
            Arc::new(InterExtensionBroker::new(permissions.clone(), service_registry));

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

        // Reload persisted repositories into RepositoryManager
        if let Ok(saved_repos) = storage.list_repositories().await {
            for rec in saved_repos {
                match serde_json::from_str::<RepositoryConfig>(&rec.config_json) {
                    Ok(config) => {
                        if let Err(e) = repository_manager.add_repository(config).await {
                            push_bootstrap_warn(
                                &log_buffer,
                                format!("Failed reloading repository '{}': {e}", rec.id),
                            );
                        }
                    }
                    Err(e) => {
                        push_bootstrap_warn(
                            &log_buffer,
                            format!("Failed parsing repository config '{}': {e}", rec.id),
                        );
                    }
                }
            }
        }

        // Reload persisted plugins: re-grant declared capabilities and re-activate Active plugins
        if let Ok(saved_plugins) = storage.list_plugins().await {
            for mut rec in saved_plugins {
                match PluginManifest::parse_json(&rec.manifest_json) {
                    Ok(mut manifest) => {
                        let entry_lower = manifest.artifact.entry.to_ascii_lowercase();
                        // Auto-repair old .apk/.jar manifests misclassified as QuickjsModule
                        if (entry_lower.ends_with(".apk") || entry_lower.ends_with(".jar"))
                            && manifest.artifact.artifact_type == ArtifactType::QuickjsModule
                        {
                            manifest.artifact.artifact_type = ArtifactType::JvmModule;
                            manifest.engines.runtime = Some(vec![RuntimeTarget::Jvm]);
                            if rec.state == PluginState::Error {
                                rec.state = PluginState::Installed;
                            }
                            if let Ok(updated_json) = serde_json::to_string(&manifest) {
                                rec.manifest_json = updated_json;
                                let _ = storage.upsert_plugin(&rec).await;
                            }
                        }

                        // Auto-upgrade old LNReader wrappers lacking dayjs/plugin/* or __resolveFilters support
                        if manifest.artifact.artifact_type == ArtifactType::QuickjsModule {
                            let entry_path =
                                PathBuf::from(&rec.install_dir).join(&manifest.artifact.entry);
                            if let Ok(existing_js) = std::fs::read_to_string(&entry_path) {
                                if existing_js.starts_with("// Auto-generated UEE LNReader wrapper")
                                    && (!existing_js.contains("\"dayjs/plugin/\"")
                                        || !existing_js.contains("__resolveFilters"))
                                {
                                    if let Some(raw_js) = extract_lnreader_raw_js(&existing_js) {
                                        let upgraded = uee_adapter_lnreader::wrap_lnreader_plugin(
                                            &manifest.id,
                                            &raw_js,
                                        );
                                        let _ = std::fs::write(&entry_path, upgraded.as_bytes());
                                    }
                                }
                            }
                        }

                        permissions.grant_from_manifest(&manifest, false);
                        if rec.state == PluginState::Active {
                            if let Err(e) = runtime_manager
                                .activate(manifest, PathBuf::from(&rec.install_dir))
                                .await
                            {
                                push_bootstrap_warn(
                                    &log_buffer,
                                    format!("Failed re-activating plugin '{}': {e}", rec.id),
                                );
                            }
                        }
                    }
                    Err(e) => {
                        push_bootstrap_warn(
                            &log_buffer,
                            format!("Failed parsing manifest for saved plugin '{}': {e}", rec.id),
                        );
                    }
                }
            }
        }

        health_monitor.set_engine_state(HealthState::Healthy);

        Ok(Arc::new(Self {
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
            diagnostic_buffer,
            task_scheduler,
            event_dispatcher,
            event_journal,
            inter_extension_broker,
            adapter_registry,
            jvm_runtime,
            network_manager: network,
            data_root,
            auth_token,
        }))
    }
}

pub fn build_router(ctx: Arc<EngineContext>) -> Router {
    Router::new()
        .route("/api/v1/health", get(health_handler))
        // Extensions
        .route("/api/v1/extensions", get(list_extensions_handler))
        .route("/api/v1/extensions/search", get(search_extensions_handler))
        .route("/api/v1/extensions/install", post(install_extension_handler))
        .route(
            "/api/v1/extensions/:id/install",
            post(install_from_repository_handler),
        )
        .route(
            "/api/v1/extensions/:id",
            get(get_extension_handler).delete(uninstall_extension_handler),
        )
        .route("/api/v1/extensions/:id/enable", post(enable_extension_handler))
        .route("/api/v1/extensions/:id/disable", post(disable_extension_handler))
        .route("/api/v1/extensions/:id/logs", get(extension_logs_handler))
        .route("/api/v1/logs", get(all_logs_handler))
        .route("/api/v1/network/config", post(set_network_config_handler))
        .route("/api/v1/network/cookies", post(set_network_cookies_handler))
        .route("/api/v1/extensions/:id/versions", get(extension_versions_handler))
        .route("/api/v1/extensions/:id/rollback", post(rollback_extension_handler))
        // Sources (UEE §14)
        .route("/api/v1/sources", get(list_sources_handler))
        .route("/api/v1/sources/:id", get(get_source_handler))
        .route("/api/v1/sources/:id/invoke", post(invoke_source_handler))
        .route("/api/v1/sources/:id/search", post(search_source_handler))
        .route("/api/v1/sources/:id/popular", get(popular_source_handler))
        .route("/api/v1/sources/:id/latest", get(latest_source_handler))
        .route("/api/v1/sources/:id/details/:mediaId", get(details_source_handler))
        .route("/api/v1/sources/:id/chapters/:mediaId", get(chapters_source_handler))
        .route("/api/v1/sources/:id/content/:chapterId", get(content_source_handler))
        // Repositories (ADR-08 §19)
        .route(
            "/api/v1/repositories",
            get(list_repositories_handler).post(add_repository_handler),
        )
        .route("/api/v1/repositories/:id", delete(remove_repository_handler))
        .route("/api/v1/repositories/:id/sync", post(sync_repository_handler))
        .route("/api/v1/repositories/:id/enable", post(enable_repository_handler))
        .route("/api/v1/repositories/:id/disable", post(disable_repository_handler))
        // Security Audit
        .route("/api/v1/security/audit", get(security_audit_handler))
        // Observability (ADR-012)
        .route("/api/v1/observability/health", get(observability_health_handler))
        .route("/api/v1/observability/metrics", get(observability_metrics_handler))
        .route(
            "/api/v1/observability/diagnostics",
            get(observability_diagnostics_handler),
        )
        // Tasks / Lifecycle (ADR-016)
        .route("/api/v1/tasks", get(list_tasks_handler))
        .route("/api/v1/extensions/:id/suspend", post(suspend_extension_handler))
        .route("/api/v1/extensions/:id/resume", post(resume_extension_handler))
        // Events & Messaging (ADR-018)
        .route("/api/v1/events/history", get(events_history_handler))
        .route("/api/v1/extensions/:id/messages", post(send_extension_message_handler))
        // Configuration (ADR-019)
        .route("/api/v1/config", get(get_config_handler).put(put_config_handler))
        // Auth (ADR-009)
        .route("/api/v1/auth/:id/state", get(auth_state_handler))
        .route("/api/v1/auth/:id/logout", post(auth_logout_handler))
        // Broker & WS
        .route("/api/v1/broker/invoke", post(broker_invoke_handler))
        .route("/api/v1/ws", get(ws_handler))
        .layer(CorsLayer::permissive())
        .with_state(ctx)
}

fn check_bearer(headers: &HeaderMap, expected: &str) -> Result<(), Response> {
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let token = auth.strip_prefix("Bearer ").unwrap_or("");
    if token != expected {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized: invalid or missing bearer token" })),
        )
            .into_response());
    }
    Ok(())
}

async fn health_handler() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "engine": "uee",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

async fn list_extensions_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    match ctx.storage.list_plugins().await {
        Ok(list) => Json(json!({ "extensions": list })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallRequest {
    package_base64: String,
    #[serde(default)]
    allow_local_network: bool,
}

async fn install_extension_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Json(body): Json<InstallRequest>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let bytes = match base64::engine::general_purpose::STANDARD.decode(&body.package_base64) {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Invalid base64: {e}") })),
            )
                .into_response();
        }
    };

    let temp_unpack = ctx.data_root.join("plugins").join("staging");
    if temp_unpack.exists() {
        let _ = std::fs::remove_dir_all(&temp_unpack);
    }
    let res = match unpack_mpk_bytes(
        &bytes,
        &temp_unpack,
        &UnpackOptions {
            verify_checksums: true,
            ..Default::default()
        },
    ) {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let final_dir = ctx.data_root.join("plugins").join(&res.manifest.id);
    if final_dir.exists() {
        let _ = std::fs::remove_dir_all(&final_dir);
    }
    if let Err(e) = std::fs::rename(&temp_unpack, &final_dir) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Failed moving unpacked plugin: {e}") })),
        )
            .into_response();
    }

    ctx.permissions
        .grant_from_manifest(&res.manifest, body.allow_local_network);

    match finalize_plugin_install(&ctx, &res.manifest, &final_dir).await {
        Ok(rec) => Json(json!({ "installed": rec })).into_response(),
        Err(resp) => resp,
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct InstallFromRepoRequest {
    version: Option<String>,
    repository_id: Option<String>,
    #[serde(default)]
    allow_local_network: bool,
}

async fn install_from_repository_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<InstallFromRepoRequest>>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let body = body.map(|Json(b)| b).unwrap_or_default();

    let Some((repo_url, ext, ver)) = resolve_repo_extension_version(
        &ctx.repository_manager,
        &id,
        body.repository_id.as_deref(),
        body.version.as_deref(),
    )
    .await
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Extension '{id}' not found in synced repositories") })),
        )
            .into_response();
    };

    let bytes = match fetch_package_bytes(&ver.package, &repo_url).await {
        Ok(b) => b,
        Err((status, msg)) => return (status, Json(json!({ "error": msg }))).into_response(),
    };

    let temp_unpack = ctx.data_root.join("plugins").join(format!("staging-{id}"));
    if temp_unpack.exists() {
        let _ = std::fs::remove_dir_all(&temp_unpack);
    }

    let (final_dir, manifest) = match unpack_mpk_bytes(
        &bytes,
        &temp_unpack,
        &UnpackOptions {
            verify_checksums: true,
            ..Default::default()
        },
    ) {
        Ok(res) => {
            let final_dir = ctx.data_root.join("plugins").join(&res.manifest.id);
            if final_dir.exists() {
                let _ = std::fs::remove_dir_all(&final_dir);
            }
            if let Err(e) = std::fs::rename(&temp_unpack, &final_dir) {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("Failed moving unpacked plugin: {e}") })),
                )
                    .into_response();
            }
            (final_dir, res.manifest)
        }
        Err(_) => {
            if temp_unpack.exists() {
                let _ = std::fs::remove_dir_all(&temp_unpack);
            }
            match install_external_artifact(&ctx.data_root, &ext, &ver, &bytes) {
                Ok(res) => res,
                Err(e) => {
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({ "error": format!("Failed installing external artifact: {e}") })),
                    )
                        .into_response();
                }
            }
        }
    };

    ctx.permissions
        .grant_from_manifest(&manifest, body.allow_local_network);

    match finalize_plugin_install(&ctx, &manifest, &final_dir).await {
        Ok(rec) => (
            StatusCode::CREATED,
            Json(json!({
                "installed": true,
                "plugin": rec,
                "manifest": manifest,
            })),
        )
            .into_response(),
        Err(resp) => resp,
    }
}

async fn finalize_plugin_install(
    ctx: &EngineContext,
    manifest: &PluginManifest,
    final_dir: &std::path::Path,
) -> Result<PluginRecord, Response> {
    let manifest_json = serde_json::to_string(manifest).unwrap_or_default();
    let rec = PluginRecord {
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        state: PluginState::Inactive,
        install_dir: final_dir.to_string_lossy().to_string(),
        manifest_json,
    };
    if let Err(e) = ctx.storage.upsert_plugin(&rec).await {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response());
    }
    let _ = ctx
        .storage
        .record_extension_version(&rec.id, &rec.version, &rec.install_dir, true)
        .await;
    ctx.audit_log.record(SecurityAuditEvent::new(
        &rec.id,
        SecurityAuditEventType::PermissionGranted,
        SecurityAuditResult::Success,
    ));
    Ok(rec)
}

fn ecosystem_namespace(ecosystem: Option<&str>) -> &str {
    match ecosystem.map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("lnreader") => "lnreader",
        Some(s) if s.eq_ignore_ascii_case("mangayomi") => "mangayomi",
        Some(s) if s.eq_ignore_ascii_case("sora") => "sora",
        Some(s) if !s.is_empty() && !s.eq_ignore_ascii_case("unknown") => s,
        _ => "uee",
    }
}

fn extension_matches_id(ext: &IndexExtension, repo_publisher: Option<&str>, query_id: &str) -> bool {
    if ext.id == query_id || ext.id.eq_ignore_ascii_case(query_id) {
        return true;
    }
    let ns = ecosystem_namespace(ext.runtime.as_deref().or(repo_publisher));
    normalize_plugin_id(Some(ns), &ext.id) == query_id
        || normalize_plugin_id(Some(ns), query_id) == ext.id
}

async fn resolve_repo_extension_version(
    repo_manager: &Arc<RepositoryManager>,
    extension_id: &str,
    repository_id: Option<&str>,
    requested_version: Option<&str>,
) -> Option<(String, IndexExtension, IndexVersionEntry)> {
    let snapshots = repo_manager.synced_snapshots().await;

    if requested_version.is_none() {
        let discovery = ExtensionDiscovery::new(repo_manager.clone());
        if let Ok(listing) = discovery.get_details(extension_id, repository_id).await {
            if let Some(snap) = snapshots.iter().find(|s| s.config.id == listing.repository_id) {
                if let Some(ext) = snap.index.extensions.iter().find(|e| e.id == extension_id) {
                    let ver = ext
                        .versions
                        .iter()
                        .find(|v| v.version == ext.latest_version)
                        .or_else(|| ext.versions.first())?
                        .clone();
                    return Some((snap.config.url.clone(), ext.clone(), ver));
                }
            }
        }
    }

    let mut matches: Vec<_> = snapshots
        .iter()
        .filter(|s| repository_id.map(|r| s.config.id == r).unwrap_or(true))
        .filter_map(|snap| {
            let repo_pub = snap.manifest.repository.publisher.as_deref();
            let ext = snap
                .index
                .extensions
                .iter()
                .find(|e| extension_matches_id(e, repo_pub, extension_id))?;
            let ver = if let Some(req_ver) = requested_version {
                ext.versions.iter().find(|v| v.version == req_ver)?
            } else {
                ext.versions
                    .iter()
                    .find(|v| v.version == ext.latest_version)
                    .or_else(|| ext.versions.first())?
            };
            Some((snap, ext, ver))
        })
        .collect();

    matches.sort_by(|(a, _, _), (b, _, _)| {
        b.trust_level
            .cmp(&a.trust_level)
            .then_with(|| b.signature_verified.cmp(&a.signature_verified))
            .then_with(|| b.config.priority.cmp(&a.config.priority))
    });

    matches
        .into_iter()
        .next()
        .map(|(snap, ext, ver)| (snap.config.url.clone(), ext.clone(), ver.clone()))
}

async fn fetch_package_bytes(
    package_url: &str,
    repo_url: &str,
) -> Result<Vec<u8>, (StatusCode, String)> {
    let trimmed = package_url.trim();
    if trimmed.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Extension version has no package URL".to_string(),
        ));
    }

    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let resp = reqwest::Client::new()
            .get(trimmed)
            .send()
            .await
            .map_err(|e| (StatusCode::BAD_GATEWAY, format!("Failed fetching '{trimmed}': {e}")))?;
        if !resp.status().is_success() {
            return Err((
                StatusCode::BAD_GATEWAY,
                format!("HTTP {} fetching package '{trimmed}'", resp.status()),
            ));
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| (StatusCode::BAD_GATEWAY, format!("Failed reading '{trimmed}' body: {e}")))?;
        return Ok(body.to_vec());
    }

    let mut path = local_path_from_url(trimmed);
    if !path.exists() && path.is_relative() {
        let repo_path = local_path_from_url(repo_url);
        if let Some(parent) = repo_path.parent() {
            let candidate = parent.join(&path);
            if candidate.exists() {
                path = candidate;
            }
        }
    }

    tokio::fs::read(&path).await.map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            format!("Failed reading local package '{}': {e}", path.display()),
        )
    })
}

fn local_path_from_url(url: &str) -> PathBuf {
    if let Some(stripped) = url.strip_prefix("file://") {
        let normalized = if stripped.starts_with('/')
            && stripped.as_bytes().get(2) == Some(&b':')
        {
            &stripped[1..]
        } else {
            stripped
        };
        PathBuf::from(normalized)
    } else {
        PathBuf::from(url)
    }
}

fn sanitize_artifact_filename(package_url: &str, ext_id: &str) -> String {
    let base = package_url.split(['?', '#']).next().unwrap_or(package_url);
    let raw_name = base.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = raw_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." || !cleaned.contains('.') {
        format!("{ext_id}.js")
    } else {
        cleaned
    }
}

fn detect_external_ecosystem(ext: &IndexExtension, ver: &IndexVersionEntry) -> Option<String> {
    if let Some(rt) = ext
        .runtime
        .as_deref()
        .or(ver.runtime.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("quickjs"))
    {
        return Some(rt.to_ascii_lowercase());
    }

    let pkg_lower = ver.package.to_ascii_lowercase();
    let id_lower = ext.id.to_ascii_lowercase();
    for eco in ["lnreader", "mangayomi", "sora"] {
        if pkg_lower.contains(eco) || id_lower.starts_with(&format!("org.{eco}.")) {
            return Some(eco.to_string());
        }
    }
    None
}

fn is_non_js_binary(filename: &str, bytes: &[u8]) -> bool {
    let lower = filename.to_ascii_lowercase();
    if [
        ".wasm", ".apk", ".zip", ".aix", ".jar", ".so", ".dll", ".exe",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
    {
        return true;
    }
    if bytes.starts_with(b"\0asm") || bytes.starts_with(b"PK\x03\x04") {
        return true;
    }
    std::str::from_utf8(bytes).is_err()
}

fn extract_lnreader_raw_js(wrapped: &str) -> Option<String> {
    const MARKER: &str = "new Function(\"exports\", \"require\", \"module\", ";
    let idx = wrapped.find(MARKER)?;
    let rest = &wrapped[idx + MARKER.len()..];
    let line = rest.lines().next()?.trim_end();
    let json_literal = line.strip_suffix(");")?;
    serde_json::from_str::<String>(json_literal).ok()
}

fn wrap_external_js(ecosystem: Option<&str>, plugin_id: &str, raw_js: &str) -> String {
    if raw_js.contains("__miyunaHandler") {
        return raw_js.to_string();
    }
    match ecosystem.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("lnreader") => uee_adapter_lnreader::wrap_lnreader_plugin(plugin_id, raw_js),
        Some("mangayomi") => uee_adapter_mangayomi::wrap_mangayomi_plugin(plugin_id, raw_js),
        Some("sora") => uee_adapter_sora::wrap_sora_plugin(plugin_id, raw_js),
        _ => uee_adapter_lnreader::wrap_lnreader_plugin(plugin_id, raw_js),
    }
}

fn install_external_artifact(
    data_root: &std::path::Path,
    ext: &IndexExtension,
    ver: &IndexVersionEntry,
    bytes: &[u8],
) -> Result<(PathBuf, PluginManifest), std::io::Error> {
    let detected_ecosystem = detect_external_ecosystem(ext, ver);
    let namespace = ecosystem_namespace(detected_ecosystem.as_deref());
    let normalized_id = normalize_plugin_id(Some(namespace), &ext.id);

    let final_dir = data_root.join("plugins").join(&normalized_id);
    if final_dir.exists() {
        let _ = std::fs::remove_dir_all(&final_dir);
    }
    let dist_dir = final_dir.join("dist");
    std::fs::create_dir_all(&dist_dir)?;

    let filename = sanitize_artifact_filename(&ver.package, &normalized_id);
    if is_non_js_binary(&filename, bytes) {
        std::fs::write(dist_dir.join(&filename), bytes)?;
    } else {
        let raw_js = String::from_utf8_lossy(bytes);
        let wrapped = wrap_external_js(detected_ecosystem.as_deref(), &normalized_id, &raw_js);
        std::fs::write(dist_dir.join(&filename), wrapped.as_bytes())?;
    }

    let display_name = if ext.name.trim().len() < 2 {
        normalized_id.clone()
    } else if ext.name.chars().count() > 64 {
        ext.name.chars().take(64).collect()
    } else {
        ext.name.clone()
    };

    let version = if is_valid_semver(&ver.version) {
        ver.version.clone()
    } else {
        "1.0.0".to_string()
    };

    let filename_lower = filename.to_ascii_lowercase();
    let (artifact_type, runtime_target) = if filename_lower.ends_with(".apk")
        || filename_lower.ends_with(".jar")
        || detected_ecosystem.as_deref() == Some("aniyomi")
    {
        (ArtifactType::JvmModule, RuntimeTarget::Jvm)
    } else if filename_lower.ends_with(".wasm")
        || detected_ecosystem.as_deref() == Some("aidoku")
    {
        (ArtifactType::WasmModule, RuntimeTarget::Wasmtime)
    } else {
        (ArtifactType::QuickjsModule, RuntimeTarget::Quickjs)
    };

    let manifest = PluginManifest {
        schema: Some("https://specs.miyunadev.org/schemas/v1/plugin.schema.json".to_string()),
        id: normalized_id.clone(),
        name: display_name.clone(),
        version,
        api_version: Some("1.0".to_string()),
        description: ext.description.clone(),
        author: ext.publisher.clone().map(|name| PluginAuthor {
            name,
            email: None,
            url: None,
        }),
        license: None,
        homepage: None,
        icon: None,
        engines: PluginEngines {
            miyuna: ">=1.0.0 <2.0.0".to_string(),
            client: None,
            runtime: Some(vec![runtime_target]),
            deployment: Some(vec![DeploymentTarget::StandaloneDaemon]),
        },
        artifact: PluginArtifact {
            artifact_type,
            entry: format!("dist/{filename}"),
            integrity: None,
        },
        worker: None,
        contributions: vec![Contribution {
            contribution_type: ContributionType::SourceProvider,
            id: normalized_id.clone(),
            title: display_name,
            path: None,
            icon: None,
            slot: None,
            events: None,
            provides_capability: Some("source.media".to_string()),
        }],
        capabilities: ["source.media", "network.fetch", "storage.local"]
            .into_iter()
            .map(|cap| CapabilityDeclaration {
                name: cap.to_string(),
                reason: Some(format!("External ecosystem capability: {cap}")),
                quota: None,
                domains: if cap == "network.fetch" {
                    Some(vec!["*".to_string()])
                } else {
                    None
                },
                operations: None,
            })
            .collect(),
        dependencies: HashMap::new(),
    };

    let manifest_pretty = serde_json::to_string_pretty(&manifest)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(final_dir.join("plugin.json"), manifest_pretty)?;

    Ok((final_dir, manifest))
}

async fn enable_extension_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let rec = match ctx.storage.get_plugin(&id).await {
        Ok(Some(r)) => r,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("Plugin '{id}' not found") })),
            )
                .into_response();
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let manifest = match PluginManifest::parse_json(&rec.manifest_json) {
        Ok(m) => m,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    if let Err(e) = ctx
        .runtime_manager
        .activate(manifest, PathBuf::from(&rec.install_dir))
        .await
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response();
    }

    let mut updated = rec;
    updated.state = PluginState::Active;
    let _ = ctx.storage.upsert_plugin(&updated).await;

    Json(json!({ "enabled": true, "id": id })).into_response()
}

async fn disable_extension_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    if let Err(e) = ctx.runtime_manager.deactivate(&id).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response();
    }
    if let Ok(Some(mut rec)) = ctx.storage.get_plugin(&id).await {
        rec.state = PluginState::Inactive;
        let _ = ctx.storage.upsert_plugin(&rec).await;
    }
    Json(json!({ "disabled": true, "id": id })).into_response()
}

fn uee_error_response(err: UeeError) -> Response {
    let status = match &err {
        UeeError::NotFound(_) => StatusCode::NOT_FOUND,
        UeeError::Validation(_) | UeeError::InvalidStateTransition { .. } => {
            StatusCode::BAD_REQUEST
        }
        UeeError::PermissionDenied(_) | UeeError::Security(_) => StatusCode::FORBIDDEN,
        UeeError::QuotaExceeded(_) => StatusCode::TOO_MANY_REQUESTS,
        UeeError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "error": err.to_string() }))).into_response()
}

fn repo_error_response(err: RepositoryError) -> Response {
    let status = match &err {
        RepositoryError::NotFound(_) | RepositoryError::ExtensionNotFound(_) => {
            StatusCode::NOT_FOUND
        }
        RepositoryError::AlreadyExists(_) => StatusCode::CONFLICT,
        RepositoryError::Validation(_) => StatusCode::BAD_REQUEST,
        RepositoryError::Authentication(_) => StatusCode::UNAUTHORIZED,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "error": err.to_string() }))).into_response()
}

async fn get_extension_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    match ctx.storage.get_plugin(&id).await {
        Ok(Some(rec)) => {
            let versions = ctx
                .storage
                .list_extension_versions(&id)
                .await
                .unwrap_or_default();
            Json(json!({ "extension": rec, "installedVersions": versions })).into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Plugin '{id}' not found") })),
        )
            .into_response(),
        Err(e) => uee_error_response(e),
    }
}

async fn uninstall_extension_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let existing = match ctx.storage.get_plugin(&id).await {
        Ok(r) => r,
        Err(e) => return uee_error_response(e),
    };
    let Some(rec) = existing else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Plugin '{id}' not found") })),
        )
            .into_response();
    };
    let _ = ctx.runtime_manager.deactivate(&id).await;
    let install_path = PathBuf::from(&rec.install_dir);
    if install_path.exists() {
        let _ = std::fs::remove_dir_all(&install_path);
    }
    if let Err(e) = ctx.storage.remove_plugin(&id).await {
        return uee_error_response(e);
    }
    ctx.log_buffer.clear(&id);
    ctx.audit_log.record(SecurityAuditEvent::new(
        &id,
        SecurityAuditEventType::PermissionRevoked,
        SecurityAuditResult::Success,
    ));
    Json(json!({ "uninstalled": true, "id": id })).into_response()
}

#[derive(Deserialize)]
struct LogsQuery {
    level: Option<String>,
}

fn jvm_line_to_log_entry(extension_id: &str, line: &str) -> LogEntry {
    let lower = line.to_ascii_lowercase();
    let level = if lower.contains("error") || lower.contains("exception") || lower.contains("failed") || lower.contains("exited") {
        LogLevel::Error
    } else if lower.contains("warn") {
        LogLevel::Warn
    } else {
        LogLevel::Info
    };
    LogEntry {
        timestamp_ms: 0,
        level,
        extension_id: extension_id.to_string(),
        request_id: None,
        message: line.to_string(),
        data: None,
    }
}

fn level_matches(entry: &LogEntry, filter: Option<&str>) -> bool {
    match filter.map(str::to_ascii_lowercase).as_deref() {
        Some("debug") => entry.level == LogLevel::Debug,
        Some("info") => entry.level == LogLevel::Info,
        Some("warn") => entry.level == LogLevel::Warn,
        Some("error") => entry.level == LogLevel::Error,
        _ => true,
    }
}

async fn extension_logs_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<LogsQuery>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let mut logs = match query.level.as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("debug") => ctx.log_buffer.entries_by_level(&id, LogLevel::Debug),
        Some("info") => ctx.log_buffer.entries_by_level(&id, LogLevel::Info),
        Some("warn") => ctx.log_buffer.entries_by_level(&id, LogLevel::Warn),
        Some("error") => ctx.log_buffer.entries_by_level(&id, LogLevel::Error),
        _ => ctx.log_buffer.entries(&id),
    };
    for line in ctx.jvm_runtime.get_logs(&id).await {
        let entry = jvm_line_to_log_entry(&id, &line);
        if level_matches(&entry, query.level.as_deref()) {
            logs.push(entry);
        }
    }
    Json(json!({ "id": id, "logs": logs })).into_response()
}

async fn all_logs_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Query(query): Query<LogsQuery>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let mut logs: Vec<LogEntry> = Vec::new();
    for entry in ctx.log_buffer.entries("bootstrap") {
        if level_matches(&entry, query.level.as_deref()) {
            logs.push(entry);
        }
    }
    if let Ok(plugins) = ctx.storage.list_plugins().await {
        for p in plugins {
            for entry in ctx.log_buffer.entries(&p.id) {
                if level_matches(&entry, query.level.as_deref()) {
                    logs.push(entry);
                }
            }
        }
    }
    for (plugin_id, lines) in ctx.jvm_runtime.all_logs().await {
        for line in lines {
            let entry = jvm_line_to_log_entry(&plugin_id, &line);
            if level_matches(&entry, query.level.as_deref()) {
                logs.push(entry);
            }
        }
    }
    Json(json!({ "logs": logs })).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NetworkConfigBody {
    doh_url: Option<String>,
    proxy_url: Option<String>,
    user_agent: Option<String>,
}

async fn set_network_config_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Json(body): Json<NetworkConfigBody>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    ctx.network_manager
        .set_network_config(body.doh_url.clone(), body.user_agent.clone());
    ctx.jvm_runtime
        .update_network_config(body.doh_url, body.proxy_url, body.user_agent)
        .await;
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NetworkCookiesBody {
    url: Option<String>,
    domain: Option<String>,
    cookie_header: String,
    user_agent: Option<String>,
}

async fn set_network_cookies_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Json(body): Json<NetworkCookiesBody>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let resolved_domain = body
        .domain
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            body.url
                .as_deref()
                .and_then(|u| reqwest::Url::parse(u).ok())
                .and_then(|u| u.host_str().map(str::to_string))
        });

    let Some(domain) = resolved_domain else {
        return uee_error_response(UeeError::Validation(
            "Either 'domain' or a valid 'url' is required".into(),
        ));
    };

    ctx.network_manager
        .set_cookies_for_domain(&domain, body.cookie_header);
    if let Some(ref ua) = body.user_agent {
        ctx.network_manager
            .set_network_config(None, Some(ua.clone()));
        ctx.jvm_runtime
            .update_network_config(None, None, Some(ua.clone()))
            .await;
    }
    Json(json!({ "ok": true, "domain": domain })).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchExtensionsQuery {
    #[serde(default)]
    q: String,
    repository_id: Option<String>,
    category: Option<String>,
    runtime: Option<String>,
    media_type: Option<String>,
    platform: Option<String>,
    #[serde(default = "default_include_unverified")]
    include_unverified: bool,
}

fn default_include_unverified() -> bool {
    true
}

async fn search_extensions_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Query(query): Query<SearchExtensionsQuery>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let discovery = ExtensionDiscovery::new(ctx.repository_manager.clone());
    let options = SearchOptions {
        repository_id: query.repository_id,
        category: query.category,
        runtime: query.runtime,
        media_type: query.media_type,
        platform: query.platform,
        include_unverified: query.include_unverified,
        ..Default::default()
    };
    match discovery.search(&query.q, &options).await {
        Ok(results) => Json(json!({ "extensions": results })).into_response(),
        Err(e) => repo_error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VersionsQuery {
    repository_id: Option<String>,
}

async fn extension_versions_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<VersionsQuery>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let discovery = ExtensionDiscovery::new(ctx.repository_manager.clone());
    match discovery
        .get_versions(&id, query.repository_id.as_deref())
        .await
    {
        Ok(versions) => Json(json!({ "id": id, "versions": versions })).into_response(),
        Err(e) => repo_error_response(e),
    }
}

#[derive(Deserialize)]
struct RollbackRequest {
    version: Option<String>,
}

async fn rollback_extension_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<RollbackRequest>>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let versions = match ctx.storage.list_extension_versions(&id).await {
        Ok(v) => v,
        Err(e) => return uee_error_response(e),
    };
    if versions.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("No recorded versions for '{id}'") })),
        )
            .into_response();
    }

    let requested = body.and_then(|Json(b)| b.version);
    let target_version = match requested {
        Some(v) => v,
        None => match versions.iter().find(|v| !v.is_active) {
            Some(prev) => prev.version.clone(),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "No previous version available to rollback to" })),
                )
                    .into_response();
            }
        },
    };

    if let Err(e) = ctx
        .storage
        .set_active_extension_version(&id, &target_version)
        .await
    {
        return uee_error_response(e);
    }

    if let Ok(Some(mut rec)) = ctx.storage.get_plugin(&id).await {
        rec.version = target_version.clone();
        if let Some(ver_rec) = versions.iter().find(|v| v.version == target_version) {
            rec.install_dir = ver_rec.package_path.clone();
        }
        let _ = ctx.storage.upsert_plugin(&rec).await;
    }

    Json(json!({ "rolledBack": true, "id": id, "version": target_version })).into_response()
}

// --- Source Endpoints (UEE §14) ---

async fn invoke_source_op(
    ctx: &EngineContext,
    source_id: &str,
    operation: &str,
    args: Value,
) -> Response {
    match ctx
        .broker
        .invoke_capability(source_id, "source.media", operation, args)
        .await
    {
        Ok(val) => Json(val).into_response(),
        Err(e) => uee_error_response(e),
    }
}

fn infer_media_types(plugin_id: &str, metadata: Option<&Value>) -> Vec<String> {
    if let Some(arr) = metadata
        .and_then(|m| m.get("mediaTypes"))
        .and_then(|v| v.as_array())
    {
        let items: Vec<String> = arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        if !items.is_empty() {
            return items;
        }
    }
    if let Some(single) = metadata
        .and_then(|m| m.get("mediaType").or_else(|| m.get("type")))
        .and_then(|v| v.as_str())
    {
        return vec![single.to_string()];
    }
    let id_lower = plugin_id.to_ascii_lowercase();
    if id_lower.contains(".lnreader.")
        || id_lower.contains(".legado.")
        || id_lower.contains(".shosetsu.")
    {
        vec!["novel".to_string()]
    } else if id_lower.contains(".mangayomi.")
        || id_lower.contains(".aidoku.")
        || id_lower.contains(".kotatsu.")
    {
        vec!["manga".to_string()]
    } else if id_lower.contains(".sora.") || id_lower.contains(".aniyomi.") {
        vec!["anime".to_string()]
    } else {
        Vec::new()
    }
}

async fn list_sources_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let plugins = match ctx.storage.list_plugins().await {
        Ok(p) => p,
        Err(e) => return uee_error_response(e),
    };
    let mut sources = Vec::new();
    for p in plugins {
        let Ok(manifest) = PluginManifest::parse_json(&p.manifest_json) else {
            continue;
        };
        let is_source = manifest
            .capabilities
            .iter()
            .any(|c| c.name == "source.media")
            || p.state == PluginState::Active;
        if !is_source {
            continue;
        }
        let metadata = if p.state == PluginState::Active {
            ctx.runtime_manager
                .invoke(&p.id, "getMetadata", json!({}))
                .await
                .ok()
        } else {
            None
        };
        let description = metadata
            .as_ref()
            .and_then(|m| m.get("description"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| manifest.description.clone());
        let language = metadata
            .as_ref()
            .and_then(|m| m.get("language").or_else(|| m.get("lang")))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let media_types = infer_media_types(&p.id, metadata.as_ref());
        let capabilities: Vec<String> = manifest
            .capabilities
            .iter()
            .map(|c| c.name.clone())
            .collect();

        sources.push(json!({
            "id": p.id,
            "name": manifest.name,
            "version": p.version,
            "state": p.state,
            "description": description,
            "language": language,
            "mediaTypes": media_types,
            "capabilities": capabilities,
            "metadata": metadata,
        }));
    }
    Json(json!({ "sources": sources })).into_response()
}

async fn get_source_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    invoke_source_op(&ctx, &id, "getMetadata", json!({})).await
}

async fn search_source_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    invoke_source_op(&ctx, &id, "search", body).await
}

async fn popular_source_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    invoke_source_op(&ctx, &id, "getPopular", json!(query)).await
}

async fn latest_source_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    invoke_source_op(&ctx, &id, "getLatest", json!(query)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SourceInvokeBody {
    operation: String,
    #[serde(default)]
    args: Value,
}

async fn invoke_source_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<SourceInvokeBody>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    invoke_source_op(&ctx, &id, &body.operation, body.args).await
}

async fn details_source_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path((id, media_id)): Path<(String, String)>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    invoke_source_op(&ctx, &id, "getDetails", json!({ "mediaId": media_id })).await
}

async fn chapters_source_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path((id, media_id)): Path<(String, String)>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    invoke_source_op(&ctx, &id, "getChapters", json!({ "mediaId": media_id })).await
}

async fn content_source_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path((id, chapter_id)): Path<(String, String)>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    invoke_source_op(&ctx, &id, "getContent", json!({ "chapterId": chapter_id })).await
}

// --- Repository Endpoints (ADR-08 §19) ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddRepositoryRequest {
    id: String,
    name: Option<String>,
    description: Option<String>,
    url: String,
    #[serde(default = "default_repo_type")]
    repo_type: RepositoryType,
    #[serde(default = "default_include_unverified")]
    enabled: bool,
    #[serde(default = "default_repo_priority")]
    priority: i32,
    auth: Option<RepositoryAuth>,
    #[serde(default)]
    trust_policy: TrustPolicy,
    #[serde(default)]
    trusted_keys: HashMap<String, String>,
}

fn default_repo_type() -> RepositoryType {
    RepositoryType::Remote
}

fn default_repo_priority() -> i32 {
    50
}

async fn list_repositories_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let repos = ctx.repository_manager.list_repositories().await;
    Json(json!({ "repositories": repos })).into_response()
}

async fn add_repository_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Json(body): Json<AddRepositoryRequest>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let config = RepositoryConfig {
        id: body.id.clone(),
        name: body.name.unwrap_or_else(|| body.id.clone()),
        description: body.description,
        url: body.url,
        repo_type: body.repo_type,
        enabled: body.enabled,
        priority: body.priority,
        auth: body.auth,
        trust_policy: body.trust_policy,
        trusted_keys: body.trusted_keys,
    };
    if let Err(e) = ctx.repository_manager.add_repository(config.clone()).await {
        return repo_error_response(e);
    }
    let _ = ctx
        .storage
        .upsert_repository(&RepositoryRecord {
            id: config.id.clone(),
            config_json: serde_json::to_string(&config).unwrap_or_default(),
            last_synced_at: None,
            etag: None,
            last_modified: None,
        })
        .await;
    match ctx.repository_manager.get_repository(&config.id).await {
        Ok(state) => (StatusCode::CREATED, Json(json!({ "repository": state }))).into_response(),
        Err(e) => repo_error_response(e),
    }
}

async fn remove_repository_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    match ctx.repository_manager.remove_repository(&id).await {
        Ok(()) => Json(json!({ "removed": true, "id": id })).into_response(),
        Err(e) => repo_error_response(e),
    }
}

async fn sync_repository_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    match ctx.repository_manager.sync_repository(&id).await {
        Ok(result) => Json(json!({ "sync": result })).into_response(),
        Err(RepositoryError::Validation(orig_err)) => {
            sync_external_repository_fallback(&ctx, &id, orig_err).await
        }
        Err(e) => repo_error_response(e),
    }
}

async fn sync_external_repository_fallback(
    ctx: &EngineContext,
    repo_id: &str,
    orig_err: String,
) -> Response {
    let repo_state = match ctx.repository_manager.get_repository(repo_id).await {
        Ok(state) => state,
        Err(e) => return repo_error_response(e),
    };

    let bytes = match fetch_external_repository_bytes(&repo_state).await {
        Ok(b) => b,
        Err(e) => return repo_error_response(e),
    };

    let parsed = match parse_external_repository(&ctx.adapter_registry, &repo_state.config.url, &bytes).await {
        Ok(Some(res)) => res,
        Ok(None) => return repo_error_response(RepositoryError::Validation(orig_err)),
        Err(adapter_err) => return repo_error_response(RepositoryError::Validation(adapter_err)),
    };

    let (manifest, index) = build_external_manifest_and_index(&repo_state, parsed);
    match ctx
        .repository_manager
        .sync_external_index(repo_id, manifest, index)
        .await
    {
        Ok(result) => Json(json!({ "sync": result })).into_response(),
        Err(e) => repo_error_response(e),
    }
}

async fn fetch_external_repository_bytes(
    repo_state: &RepositoryState,
) -> Result<Vec<u8>, RepositoryError> {
    let url = repo_state.config.url.as_str();
    if repo_state.config.repo_type == RepositoryType::Local {
        let path = if let Some(stripped) = url.strip_prefix("file://") {
            PathBuf::from(stripped)
        } else {
            PathBuf::from(url)
        };
        return tokio::fs::read(&path).await.map_err(|e| {
            RepositoryError::Io(format!(
                "Failed reading local external repository '{}': {e}",
                path.display()
            ))
        });
    }

    if url.starts_with("http://") || url.starts_with("https://") {
        let resp = reqwest::Client::new()
            .get(url)
            .send()
            .await
            .map_err(|e| RepositoryError::Network(format!("Failed fetching '{url}': {e}")))?;
        if !resp.status().is_success() {
            return Err(RepositoryError::Network(format!(
                "HTTP {} fetching external repository '{}'",
                resp.status(),
                url
            )));
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| RepositoryError::Network(format!("Failed reading '{url}' body: {e}")))?;
        return Ok(body.to_vec());
    }

    Err(RepositoryError::Validation(format!(
        "Unsupported repository URL scheme for external sync: '{url}'"
    )))
}

async fn parse_external_repository(
    registry: &AdapterRegistry,
    url: &str,
    bytes: &[u8],
) -> Result<Option<RepositoryParseResult>, String> {
    let mut detected_err: Option<String> = None;
    if let Some(adapter) = registry.detect_by_repo_url_or_payload(Some(url), bytes) {
        match adapter.parse_repository(Some(url), bytes).await {
            Ok(parsed) if !parsed.sources.is_empty() => return Ok(Some(parsed)),
            Ok(_) => {}
            Err(e) => {
                detected_err = Some(e.to_string());
            }
        }
    }

    for info in registry.list() {
        if let Some(adapter) = registry.get(&info.ecosystem_id) {
            if let Ok(parsed) = adapter.parse_repository(Some(url), bytes).await {
                if !parsed.sources.is_empty() {
                    return Ok(Some(parsed));
                }
            }
        }
    }
    match detected_err {
        Some(err) => Err(err),
        None => Ok(None),
    }
}

fn item_type_label(item_type: ItemType) -> &'static str {
    match item_type {
        ItemType::Anime => "anime",
        ItemType::Manga => "manga",
        ItemType::Novel => "novel",
        ItemType::Video => "video",
        ItemType::Audio => "audio",
        ItemType::Other => "other",
    }
}

fn build_external_manifest_and_index(
    repo_state: &RepositoryState,
    parsed: RepositoryParseResult,
) -> (RepositoryManifest, RegistryIndex) {
    let manifest = RepositoryManifest {
        schema_version: "1.0".to_string(),
        repository: RepositoryInfo {
            id: repo_state.config.id.clone(),
            name: repo_state.config.name.clone(),
            description: repo_state.config.description.clone(),
            publisher: Some(parsed.ecosystem_id.clone()),
        },
        generated_at: uee_repository_manager::time::now_rfc3339(),
        expires_at: None,
        index: IndexRef {
            url: repo_state.config.url.clone(),
            format: parsed.repo_format.clone(),
        },
        signatures: Vec::new(),
    };

    let namespace = ecosystem_namespace(Some(&parsed.ecosystem_id));
    let extensions = parsed
        .sources
        .into_iter()
        .map(|src| {
            let normalized_id = normalize_plugin_id(Some(namespace), &src.id);
            let version = if src.version.trim().is_empty() {
                "1.0.0".to_string()
            } else {
                src.version
            };
            let media_types: Vec<String> =
                src.item_types.into_iter().map(|t| item_type_label(t).to_string()).collect();
            let package = src
                .package_url
                .or(src.base_url)
                .unwrap_or_default();
            let version_entry = IndexVersionEntry {
                version: version.clone(),
                manifest: None,
                package,
                published_at: None,
                checksum: None,
                size: None,
                api_version: None,
                runtime: Some(parsed.ecosystem_id.clone()),
                platforms: Vec::new(),
                compatibility: None,
                dependencies: Vec::new(),
                permissions: Vec::new(),
                channel: None,
                yanked: false,
            };
            IndexExtension {
                id: normalized_id,
                name: src.name,
                description: None,
                publisher: None,
                icon: src.icon_url,
                latest_version: version,
                runtime: Some(parsed.ecosystem_id.clone()),
                platforms: Vec::new(),
                categories: media_types.clone(),
                media_types,
                versions: vec![version_entry],
            }
        })
        .collect();

    let index = RegistryIndex {
        schema_version: "1.0".to_string(),
        extensions,
        revocations: Vec::new(),
    };

    (manifest, index)
}

async fn enable_repository_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    match ctx.repository_manager.enable_repository(&id).await {
        Ok(()) => Json(json!({ "enabled": true, "id": id })).into_response(),
        Err(e) => repo_error_response(e),
    }
}

async fn disable_repository_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    match ctx.repository_manager.disable_repository(&id).await {
        Ok(()) => Json(json!({ "disabled": true, "id": id })).into_response(),
        Err(e) => repo_error_response(e),
    }
}

// --- Security Audit Endpoint ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuditQuery {
    extension_id: Option<String>,
}

async fn security_audit_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Query(query): Query<AuditQuery>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let events = match query.extension_id.as_deref() {
        Some(ext_id) => ctx.audit_log.events_for_extension(ext_id),
        None => ctx.audit_log.events(),
    };
    Json(json!({ "events": events })).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HttpBrokerInvoke {
    #[serde(default = "default_host_plugin")]
    plugin_id: String,
    request: JsonRpcRequest,
}

fn default_host_plugin() -> String {
    "org.miyunadev.host".into()
}

async fn broker_invoke_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Json(body): Json<HttpBrokerInvoke>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let resp = ctx.broker.handle_rpc(&body.plugin_id, body.request).await;
    Json(resp).into_response()
}

#[derive(Deserialize)]
struct WsQuery {
    token: Option<String>,
    #[serde(rename = "pluginId")]
    plugin_id: Option<String>,
}

async fn ws_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Query(query): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    let token_ok = query.token.as_deref() == Some(ctx.auth_token.as_str())
        || check_bearer(&headers, &ctx.auth_token).is_ok();
    if !token_ok {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized WebSocket connection" })),
        )
            .into_response();
    }
    let plugin_id = query.plugin_id.unwrap_or_else(default_host_plugin);
    ws.on_upgrade(move |socket| handle_ws_socket(socket, ctx, plugin_id))
}

// --- Observability (ADR-012) ---

async fn observability_health_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    Json(ctx.health_monitor.report()).into_response()
}

async fn observability_metrics_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    Json(ctx.metrics_registry.snapshot()).into_response()
}

async fn observability_diagnostics_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    Json(json!({
        "health": ctx.health_monitor.report(),
        "metrics": ctx.metrics_registry.snapshot(),
        "scheduler": ctx.task_scheduler.stats(),
        "droppedEvents": ctx.diagnostic_buffer.dropped_count(),
        "events": ctx.diagnostic_buffer.snapshot(),
    }))
    .into_response()
}

// --- Tasks / Lifecycle (ADR-016) ---

async fn list_tasks_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    Json(json!({ "stats": ctx.task_scheduler.stats() })).into_response()
}

async fn transition_extension_lifecycle(
    ctx: &EngineContext,
    id: &str,
    target: ExtensionLifecycleState,
) -> Response {
    if ctx.runtime_manager.lifecycle().state(id).is_none() {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("Extension '{id}' has no active lifecycle state") })),
        )
            .into_response();
    }
    match ctx.runtime_manager.lifecycle().transition(id, target) {
        Ok(state) => Json(json!({ "id": id, "state": state })).into_response(),
        Err(e) => uee_error_response(e),
    }
}

async fn suspend_extension_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    transition_extension_lifecycle(&ctx, &id, ExtensionLifecycleState::Suspended).await
}

async fn resume_extension_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    transition_extension_lifecycle(&ctx, &id, ExtensionLifecycleState::Ready).await
}

// --- Events & Messaging (ADR-018) ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EventHistoryQuery {
    from_sequence: Option<u64>,
    limit: Option<usize>,
    subscriber_id: Option<String>,
}

async fn events_history_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Query(query): Query<EventHistoryQuery>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let subscriber = query.subscriber_id.as_deref().unwrap_or("host");
    let limit = query.limit.unwrap_or(100);
    match (
        ctx.event_journal
            .replay(subscriber, query.from_sequence, limit)
            .await,
        ctx.event_journal.latest_sequence().await,
    ) {
        (Ok(events), Ok(latest_sequence)) => Json(json!({
            "events": events,
            "latestSequence": latest_sequence,
        }))
        .into_response(),
        (Err(e), _) | (_, Err(e)) => uee_error_response(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendExtensionMessageRequest {
    from_extension_id: Option<String>,
    message_type: String,
    #[serde(default)]
    payload: Value,
}

async fn send_extension_message_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<SendExtensionMessageRequest>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let from = body.from_extension_id.as_deref().unwrap_or("host");
    match ctx
        .inter_extension_broker
        .send(from, &id, body.message_type, body.payload)
        .await
    {
        Ok(message_id) => Json(json!({
            "messageId": message_id,
            "targetExtensionId": id,
        }))
        .into_response(),
        Err(e) => uee_error_response(e),
    }
}

// --- Configuration (ADR-019) ---

fn default_config_scope() -> ConfigScope {
    ConfigScope::HostApplication
}

fn default_scope_id() -> String {
    "host".to_string()
}

fn default_namespace() -> String {
    "engine".to_string()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GetConfigQuery {
    #[serde(default = "default_config_scope")]
    scope: ConfigScope,
    #[serde(default = "default_scope_id")]
    scope_id: String,
    #[serde(default = "default_namespace")]
    namespace: String,
    key: Option<String>,
}

async fn get_config_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Query(query): Query<GetConfigQuery>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    match ctx.config_manager.get(
        query.scope,
        &query.scope_id,
        &query.namespace,
        query.key.as_deref(),
    ) {
        Ok(value) => Json(json!({
            "scope": query.scope,
            "scopeId": query.scope_id,
            "namespace": query.namespace,
            "value": value,
        }))
        .into_response(),
        Err(e) if e.code == ConfigErrorCode::ConfigNotFound && query.key.is_none() => Json(json!({
            "scope": query.scope,
            "scopeId": query.scope_id,
            "namespace": query.namespace,
            "value": json!({}),
        }))
        .into_response(),
        Err(e) => {
            let status = match e.code {
                ConfigErrorCode::ConfigNotFound => StatusCode::NOT_FOUND,
                ConfigErrorCode::ConfigConflict => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            (status, Json(json!({ "error": e.to_string() }))).into_response()
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PutConfigRequest {
    #[serde(default = "default_config_scope")]
    scope: ConfigScope,
    #[serde(default = "default_scope_id")]
    scope_id: String,
    #[serde(default = "default_namespace")]
    namespace: String,
    values: serde_json::Map<String, Value>,
    expected_revision: Option<u64>,
}

async fn put_config_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Json(body): Json<PutConfigRequest>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    match ctx.config_manager.update(
        body.scope,
        &body.scope_id,
        &body.namespace,
        body.values,
        body.expected_revision,
    ) {
        Ok(res) => Json(json!({
            "revision": res.revision,
            "changedKeys": res.changed_keys,
            "reloadStrategy": res.reload_strategy,
        }))
        .into_response(),
        Err(e) => {
            let status = match e.code {
                ConfigErrorCode::ConfigConflict => StatusCode::CONFLICT,
                ConfigErrorCode::ConfigNotFound => StatusCode::NOT_FOUND,
                _ => StatusCode::BAD_REQUEST,
            };
            (status, Json(json!({ "error": e.to_string() }))).into_response()
        }
    }
}

// --- Auth (ADR-009) ---

async fn auth_state_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    match ctx.auth_manager.get_state(&id).await {
        Ok(state) => Json(state).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct LogoutRequest {
    account_id: Option<String>,
}

async fn auth_logout_handler(
    State(ctx): State<Arc<EngineContext>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    if let Err(resp) = check_bearer(&headers, &ctx.auth_token) {
        return resp;
    }
    let req: LogoutRequest = if body.is_empty() {
        LogoutRequest::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Invalid JSON body: {e}") })),
                )
                    .into_response();
            }
        }
    };

    let account_id = match req.account_id {
        Some(aid) => Some(aid),
        None => match ctx.auth_manager.get_active_account(&id).await {
            Ok(acct) => acct.map(|a| a.id),
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": e.to_string() })),
                )
                    .into_response();
            }
        },
    };

    if let Some(aid) = account_id {
        if let Err(e) = ctx.auth_manager.logout(&id, &aid).await {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
        Json(json!({
            "loggedOut": true,
            "sourceInstanceId": id,
            "accountId": aid,
        }))
        .into_response()
    } else {
        if let Err(e) = ctx.auth_manager.cookies().clear_cookies(&id) {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
        Json(json!({
            "loggedOut": true,
            "sourceInstanceId": id,
            "accountId": Value::Null,
        }))
        .into_response()
    }
}

async fn handle_ws_socket(mut socket: WebSocket, ctx: Arc<EngineContext>, plugin_id: String) {
    let mut events = ctx.broker.subscribe_events();
    loop {
        tokio::select! {
            msg = socket.recv() => {
                match msg {
                    Some(Ok(Message::Text(text))) => {
                        let response_text = match serde_json::from_str::<JsonRpcRequest>(&text) {
                            Ok(req) => {
                                let resp = ctx.broker.handle_rpc(&plugin_id, req).await;
                                serde_json::to_string(&resp).unwrap_or_default()
                            }
                            Err(e) => {
                                serde_json::to_string(&uee_broker::JsonRpcResponse::error(
                                    None,
                                    uee_core::BrokerErrorCode::ParseError,
                                    format!("Invalid JSON-RPC request: {e}"),
                                )).unwrap_or_default()
                            }
                        };
                        if socket.send(Message::Text(response_text)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
            ev = events.recv() => {
                if let Ok(event) = ev {
                    let notif = json!({
                        "jsonrpc": "2.0",
                        "method": event.topic,
                        "params": event.payload
                    });
                    if socket.send(Message::Text(notif.to_string())).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tempfile::tempdir;
    use tower::ServiceExt;

    #[tokio::test]
    async fn enforces_bearer_auth_and_serves_health() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "secret-token".into())
            .await
            .unwrap();
        let app = build_router(ctx);

        let health = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health.status(), StatusCode::OK);

        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/extensions")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let auth = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/extensions")
                    .header("authorization", "Bearer secret-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auth.status(), StatusCode::OK);
    }

    async fn json_body(resp: Response) -> Value {
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn repository_sync_search_and_versions_endpoints() {
        let dir = tempdir().unwrap();
        let repo_dir = tempdir().unwrap();

        std::fs::write(
            repo_dir.path().join("repository.json"),
            serde_json::to_vec_pretty(&json!({
                "schemaVersion": "1.0",
                "repository": {
                    "id": "local-test",
                    "name": "Local Test Repo"
                },
                "generatedAt": "2026-11-28T00:00:00Z",
                "expiresAt": "2099-01-01T00:00:00Z",
                "index": { "url": "index.json", "format": "json" }
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            repo_dir.path().join("index.json"),
            serde_json::to_vec_pretty(&json!({
                "schemaVersion": "1.0",
                "extensions": [{
                    "id": "org.example.manga",
                    "name": "Example Manga",
                    "latestVersion": "1.2.0",
                    "runtime": "quickjs",
                    "versions": [{
                        "version": "1.2.0",
                        "package": "packages/org.example.manga/1.2.0/ext.mpk"
                    }]
                }]
            }))
            .unwrap(),
        )
        .unwrap();

        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();
        let app = build_router(ctx);

        // Add local repository
        let add_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "id": "local-test",
                            "name": "Local Test Repo",
                            "url": repo_dir.path().to_string_lossy(),
                            "repoType": "local"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(add_resp.status(), StatusCode::CREATED);

        // Sync repository
        let sync_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories/local-test/sync")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sync_resp.status(), StatusCode::OK);

        // Search extensions
        let search_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/extensions/search?q=manga")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(search_resp.status(), StatusCode::OK);
        let search_json = json_body(search_resp).await;
        assert_eq!(search_json["extensions"][0]["id"], "org.example.manga");

        // Extension versions
        let ver_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/extensions/org.example.manga/versions")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ver_resp.status(), StatusCode::OK);
        let ver_json = json_body(ver_resp).await;
        assert_eq!(ver_json["versions"][0]["version"], "1.2.0");

        // Disable, enable, list, and delete repository
        let disable_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories/local-test/disable")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(disable_resp.status(), StatusCode::OK);

        let enable_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories/local-test/enable")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(enable_resp.status(), StatusCode::OK);

        let list_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/repositories")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_json = json_body(list_resp).await;
        assert_eq!(list_json["repositories"].as_array().unwrap().len(), 1);

        let del_resp = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/repositories/local-test")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn extension_details_logs_rollback_uninstall_and_audit_endpoints() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();

        let ext_dir = dir.path().join("plugins").join("org.demo.ext");
        std::fs::create_dir_all(&ext_dir).unwrap();
        let manifest_json = serde_json::to_string(&json!({
            "id": "org.demo.ext",
            "name": "Demo Ext",
            "version": "1.1.0",
            "apiVersion": "1.0",
            "artifact": { "type": "quickjs", "entry": "index.js" }
        }))
        .unwrap();
        ctx.storage
            .upsert_plugin(&PluginRecord {
                id: "org.demo.ext".into(),
                version: "1.1.0".into(),
                state: PluginState::Inactive,
                install_dir: ext_dir.to_string_lossy().to_string(),
                manifest_json,
            })
            .await
            .unwrap();
        ctx.storage
            .record_extension_version("org.demo.ext", "1.0.0", &ext_dir.to_string_lossy(), false)
            .await
            .unwrap();
        ctx.storage
            .record_extension_version("org.demo.ext", "1.1.0", &ext_dir.to_string_lossy(), true)
            .await
            .unwrap();

        uee_core::ExtensionLogger::new("org.demo.ext", ctx.log_buffer.clone())
            .info("Extension initialized", None);

        let app = build_router(ctx);

        // Details
        let details_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/extensions/org.demo.ext")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(details_resp.status(), StatusCode::OK);
        let details_json = json_body(details_resp).await;
        assert_eq!(details_json["extension"]["id"], "org.demo.ext");

        // Logs
        let logs_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/extensions/org.demo.ext/logs")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(logs_resp.status(), StatusCode::OK);
        let logs_json = json_body(logs_resp).await;
        assert_eq!(logs_json["logs"].as_array().unwrap().len(), 1);

        // Rollback
        let rb_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/extensions/org.demo.ext/rollback")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"version":"1.0.0"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rb_resp.status(), StatusCode::OK);
        let rb_json = json_body(rb_resp).await;
        assert_eq!(rb_json["version"], "1.0.0");

        // Uninstall
        let del_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/extensions/org.demo.ext")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_resp.status(), StatusCode::OK);

        // Security audit
        let audit_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/security/audit?extensionId=org.demo.ext")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(audit_resp.status(), StatusCode::OK);
        let audit_json = json_body(audit_resp).await;
        assert!(!audit_json["events"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn source_endpoints_route_and_enforce_permissions() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();
        let app = build_router(ctx);

        let list_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/sources")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);

        // Calling a source operation without permission/grant returns 403 Forbidden
        let search_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/sources/org.missing.src/search")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"query":"test"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(search_resp.status(), StatusCode::FORBIDDEN);

        for uri in [
            "/api/v1/sources/org.missing.src",
            "/api/v1/sources/org.missing.src/popular",
            "/api/v1/sources/org.missing.src/latest",
            "/api/v1/sources/org.missing.src/details/m1",
            "/api/v1/sources/org.missing.src/chapters/m1",
            "/api/v1/sources/org.missing.src/content/c1",
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("authorization", "Bearer tok")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "uri={uri}");
        }
    }

    #[tokio::test]
    async fn observability_endpoints_return_health_metrics_and_diagnostics() {
        use uee_core::MetricsProvider;
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();
        ctx.metrics_registry.counter("uee_test_counter", 3);
        let app = build_router(ctx);

        // Unauthorized without token
        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/observability/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let health_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/observability/health")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health_resp.status(), StatusCode::OK);
        let health_json = json_body(health_resp).await;
        assert_eq!(health_json["engine"], "HEALTHY");
        assert_eq!(health_json["components"]["storage"]["state"], "HEALTHY");

        let metrics_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/observability/metrics")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(metrics_resp.status(), StatusCode::OK);
        let metrics_json = json_body(metrics_resp).await;
        assert_eq!(metrics_json["counters"]["uee_test_counter"], 3);

        let diag_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/observability/diagnostics")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(diag_resp.status(), StatusCode::OK);
        let diag_json = json_body(diag_resp).await;
        assert_eq!(diag_json["health"]["engine"], "HEALTHY");
        assert!(diag_json["scheduler"].is_object());
    }

    #[tokio::test]
    async fn config_get_and_put_endpoints_persist_and_detect_conflicts() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();
        let app = build_router(ctx);

        let put_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/config")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"namespace":"engine","values":{"theme":"dark","pageSize":25}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_resp.status(), StatusCode::OK);
        let put_json = json_body(put_resp).await;
        assert_eq!(put_json["revision"], 1);

        let get_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/config?namespace=engine")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_resp.status(), StatusCode::OK);
        let get_json = json_body(get_resp).await;
        assert_eq!(get_json["value"]["theme"], "dark");
        assert_eq!(get_json["value"]["pageSize"], 25);

        // Stale expectedRevision returns 409 Conflict
        let conflict_resp = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/v1/config")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"namespace":"engine","values":{"theme":"light"},"expectedRevision":0}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn auth_state_and_logout_endpoints() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();
        ctx.auth_manager
            .login(
                "org.demo.ext",
                "src-1",
                "Alice",
                uee_auth::AuthenticationInput::UsernamePassword {
                    username: "alice".into(),
                    password: "secret".into(),
                },
            )
            .await
            .unwrap();
        let app = build_router(ctx);

        let state_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/auth/src-1/state")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(state_resp.status(), StatusCode::OK);
        let state_json = json_body(state_resp).await;
        assert_eq!(state_json["state"], "authenticated");

        let logout_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/auth/src-1/logout")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(logout_resp.status(), StatusCode::OK);
        let logout_json = json_body(logout_resp).await;
        assert_eq!(logout_json["loggedOut"], true);

        let after_resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/auth/src-1/state")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(after_resp.status(), StatusCode::OK);
        let after_json = json_body(after_resp).await;
        assert_eq!(after_json["state"], "revoked");
    }

    #[tokio::test]
    async fn tasks_and_lifecycle_suspend_resume_endpoints() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();
        ctx.runtime_manager
            .lifecycle()
            .set_initial("org.demo.ext", ExtensionLifecycleState::Ready);
        let app = build_router(ctx);

        let tasks_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/tasks")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(tasks_resp.status(), StatusCode::OK);
        let tasks_json = json_body(tasks_resp).await;
        assert_eq!(tasks_json["stats"]["submitted"], 0);

        let suspend_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/extensions/org.demo.ext/suspend")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(suspend_resp.status(), StatusCode::OK);
        let suspend_json = json_body(suspend_resp).await;
        assert_eq!(suspend_json["state"], "SUSPENDED");

        let resume_resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/extensions/org.demo.ext/resume")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resume_resp.status(), StatusCode::OK);
        let resume_json = json_body(resume_resp).await;
        assert_eq!(resume_json["state"], "READY");
    }

    #[tokio::test]
    async fn events_history_and_extension_messaging_endpoints() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();

        // Dispatch a persistent event into the journal
        let ev = uee_broker::UeeEvent::new(
            "host.test.ping",
            uee_broker::EventSource::core("api-http"),
            json!({"hello": "world"}),
        )
        .with_persistent();
        ctx.event_dispatcher
            .dispatch(&uee_broker::EventPublisherKind::Host, ev)
            .await
            .unwrap();

        // Grant messaging permissions and register a target mailbox
        ctx.permissions.grant(uee_permissions::PermissionGrant {
            plugin_id: "ext.sender".into(),
            capability: uee_broker::PERM_MESSAGING_SEND.into(),
            status: uee_permissions::PermissionStatus::Granted,
            constraints: Default::default(),
        });
        ctx.permissions.grant(uee_permissions::PermissionGrant {
            plugin_id: "ext.target".into(),
            capability: uee_broker::PERM_MESSAGING_RECEIVE.into(),
            status: uee_permissions::PermissionStatus::Granted,
            constraints: Default::default(),
        });
        let mut rx = ctx
            .inter_extension_broker
            .register_mailbox("ext.target", 8);

        let app = build_router(ctx);

        let history_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/events/history")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(history_resp.status(), StatusCode::OK);
        let history_json = json_body(history_resp).await;
        assert_eq!(history_json["latestSequence"], 1);
        assert_eq!(history_json["events"].as_array().unwrap().len(), 1);
        assert_eq!(
            history_json["events"][0]["event"]["eventType"],
            "host.test.ping"
        );

        let msg_resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/extensions/ext.target/messages")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"fromExtensionId":"ext.sender","messageType":"sync","payload":{"count":42}}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(msg_resp.status(), StatusCode::OK);
        let msg_json = json_body(msg_resp).await;
        assert!(msg_json["messageId"].as_str().is_some());

        let delivered = rx.try_recv().unwrap();
        assert_eq!(delivered.from_extension_id, "ext.sender");
        assert_eq!(delivered.message_type, "sync");
        assert_eq!(delivered.payload["count"], 42);
    }

    #[tokio::test]
    async fn external_repository_sync_and_search_endpoint() {
        let dir = tempdir().unwrap();
        let repo_dir = tempdir().unwrap();
        let lnreader_index_path = repo_dir.path().join("plugins.min.json");

        std::fs::write(
            &lnreader_index_path,
            serde_json::to_vec_pretty(&json!([
                {
                    "id": "novelupdates",
                    "name": "Novel Updates",
                    "site": "https://www.novelupdates.com",
                    "lang": "English",
                    "version": "1.2.3",
                    "url": "https://example.com/plugins/novelupdates.js",
                    "iconUrl": "https://example.com/icons/novelupdates.png"
                }
            ]))
            .unwrap(),
        )
        .unwrap();

        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();
        let app = build_router(ctx);

        let add_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "id": "lnreader-ext",
                            "name": "LNReader Community",
                            "url": lnreader_index_path.to_string_lossy(),
                            "repoType": "local"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(add_resp.status(), StatusCode::CREATED);

        let sync_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories/lnreader-ext/sync")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sync_resp.status(), StatusCode::OK);
        let sync_json = json_body(sync_resp).await;
        assert_eq!(sync_json["sync"]["status"], "updated");
        assert_eq!(sync_json["sync"]["extensionCount"], 1);
        assert_eq!(sync_json["sync"]["trustLevel"], "unverified");

        let search_resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/extensions/search?q=Novel")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(search_resp.status(), StatusCode::OK);
        let search_json = json_body(search_resp).await;
        let extensions = search_json["extensions"].as_array().unwrap();
        assert_eq!(extensions.len(), 1);
        assert_eq!(extensions[0]["name"], "Novel Updates");
        assert_eq!(extensions[0]["repositoryId"], "lnreader-ext");
        assert_eq!(extensions[0]["runtime"], "lnreader");
    }

    #[tokio::test]
    async fn install_from_repository_endpoint_installs_external_extension() {
        let dir = tempdir().unwrap();
        let repo_dir = tempdir().unwrap();
        let plugin_js_path = repo_dir.path().join("novelupdates.js");
        std::fs::write(&plugin_js_path, b"export function search() { return []; }").unwrap();

        let lnreader_index_path = repo_dir.path().join("plugins.min.json");
        std::fs::write(
            &lnreader_index_path,
            serde_json::to_vec_pretty(&json!([
                {
                    "id": "novelupdates",
                    "name": "Novel Updates",
                    "site": "https://www.novelupdates.com",
                    "lang": "English",
                    "version": "1.2.3",
                    "url": plugin_js_path.to_string_lossy(),
                    "iconUrl": "https://example.com/icons/novelupdates.png"
                }
            ]))
            .unwrap(),
        )
        .unwrap();

        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();
        let app = build_router(ctx);

        // 1. Add repository
        let add_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "id": "lnreader-ext",
                            "name": "LNReader Community",
                            "url": lnreader_index_path.to_string_lossy(),
                            "repoType": "local"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(add_resp.status(), StatusCode::CREATED);

        // 2. Sync repository
        let sync_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories/lnreader-ext/sync")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sync_resp.status(), StatusCode::OK);

        // 3a. Installing a non-existent extension returns 404 JSON
        let missing_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/extensions/does-not-exist/install")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

        // 3b. Install synced external extension
        let install_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/extensions/novelupdates/install")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({ "repositoryId": "lnreader-ext" }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(install_resp.status(), StatusCode::CREATED);
        let install_json = json_body(install_resp).await;
        assert_eq!(install_json["installed"], true);
        assert_eq!(install_json["plugin"]["id"], "org.lnreader.novelupdates");
        assert_eq!(install_json["plugin"]["version"], "1.2.3");
        assert_eq!(install_json["manifest"]["id"], "org.lnreader.novelupdates");
        assert_eq!(install_json["manifest"]["artifact"]["type"], "quickjs-module");
        assert_eq!(
            install_json["manifest"]["artifact"]["entry"],
            "dist/novelupdates.js"
        );

        let install_dir = PathBuf::from(install_json["plugin"]["installDir"].as_str().unwrap());
        assert!(install_dir.join("plugin.json").exists());
        assert!(install_dir.join("dist").join("novelupdates.js").exists());

        // 4. Verify GET /api/v1/extensions lists it
        let list_resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/extensions")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_json = json_body(list_resp).await;
        let extensions = list_json["extensions"].as_array().unwrap();
        assert_eq!(extensions.len(), 1);
        assert_eq!(extensions[0]["id"], "org.lnreader.novelupdates");
        assert_eq!(extensions[0]["version"], "1.2.3");
    }

    #[tokio::test]
    async fn external_single_segment_plugin_normalizes_wraps_and_enables() {
        let dir = tempfile::tempdir().unwrap();
        let repo_dir = dir.path().join("ext-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();

        let plugin_js_path = repo_dir.join("meionovel.js");
        std::fs::write(
            &plugin_js_path,
            r#"
            exports.default = {
                id: "meionovel",
                name: "MeioNovel",
                popularNovels: function(page) { return []; },
                searchNovels: function(q, page) { return []; },
                parseNovel: function(path) { return { name: "Test", chapters: [] }; },
                parseChapter: function(path) { return "Chapter text"; }
            };
            "#,
        )
        .unwrap();

        let lnreader_index_path = repo_dir.join("plugins.min.json");
        std::fs::write(
            &lnreader_index_path,
            serde_json::to_string(&json!([
                {
                    "id": "meionovel",
                    "name": "MeioNovel",
                    "site": "https://meionovel.id",
                    "lang": "Indonesian",
                    "version": "1.0.5",
                    "url": plugin_js_path.to_string_lossy(),
                    "iconUrl": "https://meionovel.id/icon.png"
                }
            ]))
            .unwrap(),
        )
        .unwrap();

        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "tok".into())
            .await
            .unwrap();
        let app = build_router(ctx.clone());

        // Add & sync repository
        let add_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({
                            "id": "lnreader-id",
                            "name": "LNReader ID",
                            "url": lnreader_index_path.to_string_lossy(),
                            "repoType": "local"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(add_resp.status(), StatusCode::CREATED);

        let sync_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/repositories/lnreader-id/sync")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sync_resp.status(), StatusCode::OK);

        // Install by single-segment raw ID "meionovel"
        let install_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/extensions/meionovel/install")
                    .header("authorization", "Bearer tok")
                    .header("content-type", "application/json")
                    .body(Body::from(json!({ "repositoryId": "lnreader-id" }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(install_resp.status(), StatusCode::CREATED);
        let install_json = json_body(install_resp).await;
        assert_eq!(install_json["plugin"]["id"], "org.lnreader.meionovel");
        assert_eq!(install_json["manifest"]["id"], "org.lnreader.meionovel");

        // Manifest validates cleanly
        let manifest: PluginManifest =
            serde_json::from_value(install_json["manifest"].clone()).unwrap();
        assert!(manifest.validate().is_ok());

        // network.fetch capability has wildcard domain ["*"]
        let net_cap = manifest
            .capabilities
            .iter()
            .find(|c| c.name == "network.fetch")
            .expect("network.fetch capability");
        assert_eq!(net_cap.domains, Some(vec!["*".to_string()]));

        // Installed JS file is wrapped with __miyunaHandler
        let install_dir = PathBuf::from(install_json["plugin"]["installDir"].as_str().unwrap());
        let wrapped_js = std::fs::read_to_string(install_dir.join("dist").join("meionovel.js")).unwrap();
        assert!(wrapped_js.contains("__miyunaHandler"));

        // Enable the normalized plugin
        let enable_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/extensions/org.lnreader.meionovel/enable")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(enable_resp.status(), StatusCode::OK);

        // Verify GET /api/v1/sources returns normalized metadata fields
        let sources_resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/sources")
                    .header("authorization", "Bearer tok")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sources_resp.status(), StatusCode::OK);
        let sources_json = json_body(sources_resp).await;
        let sources = sources_json["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["id"], "org.lnreader.meionovel");
        assert_eq!(sources[0]["name"], "MeioNovel");
        assert_eq!(sources[0]["version"], "1.0.5");
        assert_eq!(sources[0]["state"], "ACTIVE");
        assert!(sources[0].get("description").is_some());
        assert!(sources[0].get("language").is_some());
        assert_eq!(sources[0]["mediaTypes"], json!(["novel"]));
        let caps = sources[0]["capabilities"].as_array().unwrap();
        assert!(caps.iter().any(|c| c == "source.media"));
        assert!(caps.iter().any(|c| c == "network.fetch"));
    }

    #[tokio::test]
    async fn bootstrap_reloads_persisted_repositories_and_active_plugins() {
        let dir = tempfile::tempdir().unwrap();
        let data_root = dir.path().to_path_buf();
        let repo_dir = data_root.join("ext-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();

        let plugin_js_path = repo_dir.join("meionovel.js");
        std::fs::write(
            &plugin_js_path,
            r#"
            exports.default = {
                popularNovels: function() { return [{ name: "Persisted Novel", path: "/n1" }]; },
                searchNovels: function() { return []; },
                parseNovel: function() { return {}; },
                parseChapter: function() { return ""; }
            };
            "#,
        )
        .unwrap();

        let index_path = repo_dir.join("plugins.min.json");
        std::fs::write(
            &index_path,
            serde_json::to_string(&json!([
                {
                    "id": "meionovel",
                    "name": "MeioNovel",
                    "site": "https://meionovel.id",
                    "lang": "Indonesian",
                    "version": "1.0.0",
                    "url": plugin_js_path.to_string_lossy()
                }
            ]))
            .unwrap(),
        )
        .unwrap();

        // First daemon lifecycle: add repo, sync, install, enable
        {
            let ctx1 = EngineContext::bootstrap(data_root.clone(), "tok".into())
                .await
                .unwrap();
            let app1 = build_router(ctx1);

            let add_resp = app1
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/repositories")
                        .header("authorization", "Bearer tok")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            json!({
                                "id": "persist-repo",
                                "name": "Persist Repo",
                                "url": index_path.to_string_lossy(),
                                "repoType": "local"
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(add_resp.status(), StatusCode::CREATED);

            let sync_resp = app1
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/repositories/persist-repo/sync")
                        .header("authorization", "Bearer tok")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(sync_resp.status(), StatusCode::OK);

            let install_resp = app1
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/extensions/meionovel/install")
                        .header("authorization", "Bearer tok")
                        .header("content-type", "application/json")
                        .body(Body::from(json!({ "repositoryId": "persist-repo" }).to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(install_resp.status(), StatusCode::CREATED);

            let enable_resp = app1
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/v1/extensions/org.lnreader.meionovel/enable")
                        .header("authorization", "Bearer tok")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(enable_resp.status(), StatusCode::OK);
        }

        // Second daemon lifecycle: fresh EngineContext::bootstrap on the same data_root
        let ctx2 = EngineContext::bootstrap(data_root, "tok".into())
            .await
            .unwrap();

        // Repository was reloaded into RepositoryManager
        let repos = ctx2.repository_manager.list_repositories().await;
        assert_eq!(repos.len(), 1);
        assert_eq!(repos[0].config.id, "persist-repo");

        // Active plugin permissions were re-granted & runtime was re-activated
        let pop = ctx2
            .runtime_manager
            .invoke("org.lnreader.meionovel", "getPopular", json!({ "page": 1 }))
            .await
            .expect("re-activated plugin should be invocable after restart");
        assert!(pop.is_array());
        assert_eq!(pop[0]["name"], "Persisted Novel");
    }

    #[test]
    fn install_external_artifact_apk_produces_jvm_module() {
        let dir = tempfile::tempdir().unwrap();
        let ver = IndexVersionEntry {
            version: "1.4.2".to_string(),
            manifest: None,
            package: "https://example.com/tachiyomi-en.demo-v1.4.2.apk".to_string(),
            published_at: None,
            checksum: None,
            size: None,
            api_version: None,
            runtime: Some("aniyomi".to_string()),
            platforms: Vec::new(),
            compatibility: None,
            dependencies: Vec::new(),
            permissions: Vec::new(),
            channel: None,
            yanked: false,
        };
        let ext = IndexExtension {
            id: "demo-apk".to_string(),
            name: "Demo APK".to_string(),
            description: None,
            publisher: None,
            icon: None,
            latest_version: "1.4.2".to_string(),
            runtime: Some("aniyomi".to_string()),
            platforms: Vec::new(),
            categories: Vec::new(),
            media_types: Vec::new(),
            versions: vec![ver.clone()],
        };

        let (_install_dir, manifest) =
            install_external_artifact(dir.path(), &ext, &ver, b"PK\x03\x04fake-apk-bytes")
                .expect("apk artifact install should succeed");

        assert_eq!(manifest.artifact.artifact_type, ArtifactType::JvmModule);
        assert_eq!(manifest.engines.runtime, Some(vec![RuntimeTarget::Jvm]));
        assert!(manifest.artifact.entry.ends_with(".apk"));
    }

    #[tokio::test]
    async fn bootstrap_auto_upgrades_old_lnreader_wrapper() {
        let dir = tempfile::tempdir().unwrap();
        let data_root = dir.path().to_path_buf();

        let plugin_id = "org.lnreader.oldwrapper";
        let install_dir = data_root.join("plugins").join(plugin_id);
        let dist_dir = install_dir.join("dist");
        std::fs::create_dir_all(&dist_dir).unwrap();

        let raw_js = "module.exports = { id: 'oldwrapper', name: 'Old', popularNovels: async function() { return []; } };";
        let raw_js_json = serde_json::to_string(raw_js).unwrap();
        let old_wrapper = format!(
            "// Auto-generated UEE LNReader wrapper for \"{plugin_id}\"\n(function() {{\n  const __pluginModule = {{ exports: {{}} }};\n  const __pluginFn = new Function(\"exports\", \"require\", \"module\", {raw_js_json});\n  __pluginFn(__pluginModule.exports, globalThis.require, __pluginModule);\n}})();\n"
        );
        let entry_path = dist_dir.join("oldwrapper.js");
        std::fs::write(&entry_path, old_wrapper.as_bytes()).unwrap();

        let manifest = PluginManifest {
            schema: Some("https://specs.miyunadev.org/schemas/v1/plugin.schema.json".to_string()),
            id: plugin_id.to_string(),
            name: "Old Wrapper".to_string(),
            version: "1.0.0".to_string(),
            api_version: Some("1.0".to_string()),
            description: None,
            author: None,
            license: None,
            homepage: None,
            icon: None,
            engines: PluginEngines {
                miyuna: ">=1.0.0 <2.0.0".to_string(),
                client: None,
                runtime: Some(vec![RuntimeTarget::Quickjs]),
                deployment: Some(vec![DeploymentTarget::StandaloneDaemon]),
            },
            artifact: PluginArtifact {
                artifact_type: ArtifactType::QuickjsModule,
                entry: "dist/oldwrapper.js".to_string(),
                integrity: None,
            },
            worker: None,
            contributions: Vec::new(),
            capabilities: Vec::new(),
            dependencies: HashMap::new(),
        };

        {
            let storage = UeeStorage::connect(&data_root.join("uee.db"), &data_root)
                .await
                .unwrap();
            let rec = PluginRecord {
                id: plugin_id.to_string(),
                version: "1.0.0".to_string(),
                state: PluginState::Inactive,
                install_dir: install_dir.to_string_lossy().to_string(),
                manifest_json: serde_json::to_string(&manifest).unwrap(),
            };
            storage.upsert_plugin(&rec).await.unwrap();
        }

        let _ctx = EngineContext::bootstrap(data_root, "tok".into())
            .await
            .unwrap();

        let upgraded = std::fs::read_to_string(&entry_path).unwrap();
        assert!(upgraded.starts_with("// Auto-generated UEE LNReader wrapper"));
        assert!(upgraded.contains("\"dayjs/plugin/\""));
        assert!(upgraded.contains("__resolveFilters"));
        assert!(upgraded.contains("\"querystring\""));
        assert!(upgraded.contains("\"buffer\""));
        assert!(upgraded.contains("oldwrapper"));
    }
}
