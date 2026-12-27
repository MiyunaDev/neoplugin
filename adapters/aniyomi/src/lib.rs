//! Phase 6 `EcosystemAdapter` for Aniyomi / Tachiyomi (`.apk` / `.jar`, `index.pb`, `index.min.json`)
//! backed by `uee-runtime-jvm` NDJSON sidecar.

pub mod package;
pub mod proto;
pub mod repo;

pub use package::{has_zip_signature, inspect_aniyomi_package, sha256_hex};
pub use proto::{decode_index_pb, is_gzip, DecodedPbIndex, ProtoExtensionRecord, ProtoSourceRecord};
pub use repo::parse_aniyomi_repository;

use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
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

const ECOSYSTEM_ID: &str = "aniyomi";
const PREFS_KV_KEY: &str = "aniyomi:preferences";
const PREFS_QUOTA_BYTES: u64 = 1024 * 1024;

/// Core Aniyomi/Tachiyomi `source.media` operations dispatched to the JVM sidecar.
pub const ANIYOMI_SUPPORTED_OPERATIONS: &[&str] = &[
    "getPopular",
    "getLatestUpdates",
    "search",
    "getDetail",
    "getPageList",
    "getVideoList",
];

#[derive(Debug, Clone)]
struct RegisteredAniyomiSource {
    descriptor: SourceDescriptor,
    plugin_id: String,
    active: bool,
}

/// `EcosystemAdapter` executing Aniyomi / Tachiyomi extensions via `uee-runtime-jvm` NDJSON sidecar.
pub struct AniyomiAdapter {
    broker: Arc<CapabilityBroker>,
    storage: Arc<UeeStorage>,
    runtime: Arc<JvmRuntime>,
    runtime_initialized: OnceCell<()>,
    sources: RwLock<HashMap<String, RegisteredAniyomiSource>>,
    logs: RwLock<Vec<String>>,
    last_error: RwLock<Option<String>>,
}

impl AniyomiAdapter {
    /// Creates a new [`AniyomiAdapter`] using the default [`JvmSidecarConfig`].
    pub fn new(broker: Arc<CapabilityBroker>, storage: Arc<UeeStorage>) -> Result<Self, UeeError> {
        Self::with_jvm_config(broker, storage, JvmSidecarConfig::default())
    }

    /// Creates a new [`AniyomiAdapter`] with a custom [`JvmSidecarConfig`] (e.g. for sidecar testing).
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

    /// Deterministically maps an Aniyomi `source_id` to a valid reverse-domain UEE `plugin_id`.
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
        let slug = if slug.is_empty() { "source" } else { slug };
        format!("org.aniyomi.{slug}")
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

    fn get_registered(&self, source_id: &str) -> Result<RegisteredAniyomiSource, UeeError> {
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
            .kv_set(plugin_id, PREFS_KV_KEY, &serialized, PREFS_QUOTA_BYTES)
            .await
    }

    fn build_sidecar_manifest(reg: &RegisteredAniyomiSource) -> Result<PluginManifest, UeeError> {
        let entry = reg
            .descriptor
            .metadata
            .get("jarEntry")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("aniyomi-bridge.jar");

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
impl EcosystemAdapter for AniyomiAdapter {
    fn ecosystem_info(&self) -> EcosystemInfo {
        EcosystemInfo {
            ecosystem_id: ECOSYSTEM_ID.to_string(),
            display_name: "Aniyomi / Tachiyomi".to_string(),
            item_types: vec![ItemType::Anime, ItemType::Manga],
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
        if is_gzip(payload) {
            return true;
        }
        if let Some(url) = repo_url {
            let lower = url.to_ascii_lowercase();
            if lower.ends_with("index.pb") || lower.ends_with("index.min.json") {
                return true;
            }
        }
        if let Ok(text) = std::str::from_utf8(payload) {
            return text.contains("\"pkg\"") && text.contains("\"apk\"");
        }
        false
    }

    async fn inspect_package(
        &self,
        bytes: &[u8],
        filename_hint: Option<&str>,
    ) -> Result<PackageInspection, UeeError> {
        inspect_aniyomi_package(bytes, filename_hint)
    }

    async fn parse_repository(
        &self,
        repo_url: Option<&str>,
        payload: &[u8],
    ) -> Result<RepositoryParseResult, UeeError> {
        parse_aniyomi_repository(repo_url, payload)
    }

    async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
        if let Ok(desc) = serde_json::from_slice::<SourceDescriptor>(payload) {
            return Ok(desc);
        }
        // Also accept a single-object or 1-element array from index.min.json
        let trimmed = payload.iter().copied().find(|b| !b.is_ascii_whitespace());
        if trimmed == Some(b'{') {
            let mut wrapped = Vec::with_capacity(payload.len() + 2);
            wrapped.push(b'[');
            wrapped.extend_from_slice(payload);
            wrapped.push(b']');
            let parsed = parse_aniyomi_repository(None, &wrapped)?;
            if let Some(first) = parsed.sources.into_iter().next() {
                return Ok(first);
            }
        }
        Err(AdapterError::InvalidPayload("Invalid Aniyomi manifest payload".into()).into())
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
                    name: "uee-jvm-bridge.jar".to_string(),
                    version_req: None,
                    url: None,
                    checksum_sha256: None,
                    required: true,
                },
            ],
            satisfied: true,
            notes: vec![
                "Requires Java 21+ UEE JVM sidecar runtime (uee-jvm-bridge.jar or aniyomi-bridge.jar)".into(),
            ],
        })
    }

    async fn register_source(&self, descriptor: SourceDescriptor) -> Result<(), UeeError> {
        let plugin_id = Self::plugin_id_for_source(&descriptor.id);
        let source_id = descriptor.id.clone();
        self.sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .insert(
                source_id.clone(),
                RegisteredAniyomiSource {
                    descriptor,
                    plugin_id,
                    active: false,
                },
            );
        self.record_log(format!("Registered Aniyomi source '{source_id}'"));
        Ok(())
    }

    async fn unregister_source(&self, source_id: &str) -> Result<(), UeeError> {
        let removed = self
            .sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .remove(source_id);
        if let Some(reg) = removed {
            let _ = self.runtime.unload(&reg.plugin_id).await;
            self.record_log(format!("Unregistered Aniyomi source '{source_id}'"));
        }
        Ok(())
    }

    async fn initialize_runtime(&self, source_id: &str) -> Result<PluginState, UeeError> {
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
        self.record_log(format!("Initialized JVM sidecar for Aniyomi source '{source_id}'"));
        Ok(PluginState::Active)
    }

    async fn invoke_source_method(
        &self,
        source_id: &str,
        operation: &str,
        args: Value,
    ) -> Result<Value, UeeError> {
        if !ANIYOMI_SUPPORTED_OPERATIONS.contains(&operation)
            && !is_supported_source_operation(operation)
        {
            return Err(AdapterError::UnsupportedOperation(operation.to_string()).into());
        }

        let reg = self.get_registered(source_id)?;
        if !reg.active {
            return Err(AdapterError::Runtime(format!(
                "Aniyomi source '{source_id}' is not active; call initialize_runtime first"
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
            if let Some(pkg) = reg.descriptor.metadata.get("pkg") {
                obj.entry("pkg").or_insert_with(|| pkg.clone());
            }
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
                    "Unsupported Aniyomi host request '{method}'"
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
        self.record_log(format!("Disposed JVM sidecar for Aniyomi source '{source_id}'"));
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

    async fn make_adapter() -> (AniyomiAdapter, tempfile::TempDir) {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let adapter = AniyomiAdapter::new(broker, storage).unwrap();
        (adapter, dir)
    }

    fn build_sample_apk_bytes() -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            zip.start_file("AndroidManifest.xml", opts).unwrap();
            zip.write_all(b"<manifest package=\"eu.kanade.tachiyomi.test\"/>")
                .unwrap();
            zip.start_file("classes.dex", opts).unwrap();
            zip.write_all(b"dex\n035\0").unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    #[tokio::test]
    async fn ecosystem_metadata_and_execution_model() {
        let (adapter, _dir) = make_adapter().await;
        let info = adapter.ecosystem_info();
        assert_eq!(info.ecosystem_id, "aniyomi");
        assert_eq!(info.item_types, vec![ItemType::Anime, ItemType::Manga]);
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
    async fn parses_index_min_json_for_anime_and_manga() {
        let (adapter, _dir) = make_adapter().await;
        let payload = br#"[
            {
                "name": "Aniyomi: Crunchyroll",
                "pkg": "eu.kanade.tachiyomi.animeextension.en.crunchyroll",
                "apk": "aniyomi-en.crunchyroll-v1.4.0.apk",
                "lang": "en",
                "code": 14,
                "version": "1.4.0",
                "nsfw": 0,
                "sources": [{"id": 12345, "name": "Crunchyroll", "lang": "en", "baseUrl": "https://crunchyroll.com"}]
            },
            {
                "name": "Tachiyomi: MangaDex",
                "pkg": "eu.kanade.tachiyomi.extension.en.mangadex",
                "apk": "tachiyomi-en.mangadex-v1.4.210.apk",
                "lang": "en",
                "code": 210,
                "version": "1.4.210",
                "nsfw": 1,
                "sources": [{"id": 2499283573021220255, "name": "MangaDex", "lang": "en", "baseUrl": "https://mangadex.org"}]
            }
        ]"#;

        let parsed = adapter
            .parse_repository(Some("https://repo.example/index.min.json"), payload)
            .await
            .unwrap();
        assert_eq!(parsed.repo_format, "index.min.json");
        assert_eq!(parsed.sources.len(), 2);

        assert_eq!(parsed.sources[0].id, "12345");
        assert_eq!(parsed.sources[0].item_types, vec![ItemType::Anime]);
        assert_eq!(
            parsed.sources[0].package_url.as_deref(),
            Some("https://repo.example/apk/aniyomi-en.crunchyroll-v1.4.0.apk")
        );
        assert!(!parsed.sources[0].nsfw);

        assert_eq!(parsed.sources[1].item_types, vec![ItemType::Manga]);
        assert!(parsed.sources[1].nsfw);
    }

    #[tokio::test]
    async fn inspect_package_validates_apk_zip_and_sha256() {
        let (adapter, _dir) = make_adapter().await;
        let apk = build_sample_apk_bytes();
        let expected_sha = sha256_hex(&apk);

        let ok = adapter
            .inspect_package(&apk, Some("sample.apk"))
            .await
            .unwrap();
        assert!(ok.valid);
        assert_eq!(ok.format, "apk");
        assert_eq!(ok.checksum_sha256, expected_sha);
        assert_eq!(ok.entrypoint.as_deref(), Some("classes.dex"));

        let bad = adapter
            .inspect_package(b"not-a-zip", Some("broken.apk"))
            .await
            .unwrap();
        assert!(!bad.valid);
        assert!(!bad.warnings.is_empty());
    }
}
