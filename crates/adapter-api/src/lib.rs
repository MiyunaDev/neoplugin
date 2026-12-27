//! Runtime Ecosystem Adapter Contract (`EcosystemAdapter`) and registry for UEE.
//!
//! Defines the 12-surface internal adapter contract bridging repository parsing,
//! package inspection, runtime management, host capability callbacks, and `source.media`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use thiserror::Error;
use uee_cap_source::SOURCE_OPERATIONS;
use uee_core::{PluginState, UeeError};

/// Compatibility tier for an ecosystem adapter (`L0` unimplemented .. `L5` full parity).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CompatibilityLevel {
    L0,
    L1,
    L2,
    L3,
    L4,
    L5,
}

/// Media item category supported by an ecosystem or source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemType {
    Anime,
    Manga,
    Novel,
    Video,
    Audio,
    Other,
}

/// Identifying metadata and capability summary for an ecosystem adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EcosystemInfo {
    pub ecosystem_id: String,
    pub display_name: String,
    pub item_types: Vec<ItemType>,
    pub platforms: Vec<String>,
    pub compatibility_level: CompatibilityLevel,
}

/// Explicit execution model descriptor for how an ecosystem's sources run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExecutionModel {
    JsModule {
        runtime: String,
        isolate_per_source: bool,
        required_polyfills: Vec<String>,
    },
    WasmComponent {
        abi: String,
        memory_limit: usize,
    },
    RuleEngine {
        dialect: String,
    },
    JvmSidecar {
        min_java_version: u8,
        requires_core_jar: bool,
        transport: String,
    },
    LuaScript {
        runtime: String,
        requires_stdlib: bool,
    },
    DartScript {
        interpreter: String,
    },
}

/// Result of static package inspection without executing untrusted code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageInspection {
    pub ecosystem_id: String,
    pub format: String,
    pub checksum_sha256: String,
    pub entrypoint: Option<String>,
    pub embedded_assets: Vec<String>,
    pub valid: bool,
    pub warnings: Vec<String>,
}

/// Normalized source descriptor extracted from a repository index or manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceDescriptor {
    pub id: String,
    pub ecosystem_id: String,
    pub name: String,
    pub version: String,
    pub base_url: Option<String>,
    pub language: Option<String>,
    pub item_types: Vec<ItemType>,
    pub package_url: Option<String>,
    pub icon_url: Option<String>,
    pub nsfw: bool,
    #[serde(default)]
    pub metadata: Value,
}

/// Normalized result of parsing an ecosystem repository index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepositoryParseResult {
    pub ecosystem_id: String,
    pub repo_format: String,
    pub repo_url: Option<String>,
    pub sources: Vec<SourceDescriptor>,
}

/// Host runtime requirement declared by an ecosystem adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeRequirement {
    pub runtime_id: String,
    pub min_version: Option<String>,
    pub optional: bool,
}

/// Shared artifact or library required before initializing a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyArtifact {
    pub name: String,
    pub version_req: Option<String>,
    pub url: Option<String>,
    pub checksum_sha256: Option<String>,
    pub required: bool,
}

/// Dependency resolution plan for a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyPlan {
    pub required_artifacts: Vec<DependencyArtifact>,
    pub satisfied: bool,
    pub notes: Vec<String>,
}

/// Source-scoped preference entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreferenceEntry {
    pub key: String,
    pub title: Option<String>,
    pub kind: String,
    pub value: Value,
    pub default_value: Option<Value>,
    #[serde(default)]
    pub options: Vec<Value>,
}

/// Health and resource diagnostics for an adapter or a specific source runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterDiagnostics {
    pub ecosystem_id: String,
    pub healthy: bool,
    pub active_sources: usize,
    pub memory_bytes: Option<u64>,
    pub fuel_consumed: Option<u64>,
    pub last_error: Option<String>,
    pub logs: Vec<String>,
}

/// Typed adapter error that maps cleanly into [`UeeError`].
#[derive(Debug, Error)]
pub enum AdapterError {
    #[error("Invalid adapter or repository payload: {0}")]
    InvalidPayload(String),
    #[error("Unsupported operation: {0}")]
    UnsupportedOperation(String),
    #[error("Adapter runtime error: {0}")]
    Runtime(String),
    #[error("Source not found: {0}")]
    SourceNotFound(String),
}

impl From<AdapterError> for UeeError {
    fn from(err: AdapterError) -> Self {
        match err {
            AdapterError::InvalidPayload(msg) | AdapterError::UnsupportedOperation(msg) => {
                UeeError::Validation(msg)
            }
            AdapterError::SourceNotFound(msg) => UeeError::NotFound(msg),
            AdapterError::Runtime(msg) => UeeError::Internal(msg),
        }
    }
}

/// Returns `true` if `operation` is part of the `uee-cap-source` `SOURCE_OPERATIONS` contract.
pub fn is_supported_source_operation(operation: &str) -> bool {
    SOURCE_OPERATIONS.contains(&operation)
}

/// 12-surface internal contract for a UEE Ecosystem Adapter.
#[async_trait]
pub trait EcosystemAdapter: Send + Sync {
    /// 1. Ecosystem identification metadata.
    fn ecosystem_info(&self) -> EcosystemInfo;

    /// 2. Explicit execution model descriptor.
    fn execution_model(&self) -> ExecutionModel;

    /// Optional fast probe used by [`AdapterRegistry::detect_by_repo_url_or_payload`].
    fn can_handle_repository(&self, _repo_url: Option<&str>, _payload: &[u8]) -> bool {
        false
    }

    /// 3. Validate raw package bytes and extract metadata without executing untrusted code.
    async fn inspect_package(
        &self,
        bytes: &[u8],
        filename_hint: Option<&str>,
    ) -> Result<PackageInspection, UeeError>;

    /// 4a. Detect format and parse an ecosystem repository index into normalized descriptors.
    async fn parse_repository(
        &self,
        repo_url: Option<&str>,
        payload: &[u8],
    ) -> Result<RepositoryParseResult, UeeError>;

    /// 4b. Parse a single source manifest into a normalized descriptor.
    async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError>;

    /// 5. Declare required host runtimes and minimum versions.
    fn runtime_requirements(&self) -> Vec<RuntimeRequirement>;

    /// 6. Resolve shared runtime artifacts/libraries required before source initialization.
    async fn resolve_dependencies(
        &self,
        descriptor: &SourceDescriptor,
    ) -> Result<DependencyPlan, UeeError>;

    /// 7a. Persist and register a source with the adapter.
    async fn register_source(&self, descriptor: SourceDescriptor) -> Result<(), UeeError>;

    /// 7b. Unregister a previously registered source.
    async fn unregister_source(&self, source_id: &str) -> Result<(), UeeError>;

    /// 8. Boot or attach to the underlying runtime for `source_id`.
    async fn initialize_runtime(&self, source_id: &str) -> Result<PluginState, UeeError>;

    /// 9. Dispatch a normalized `source.media` operation to the underlying runtime.
    async fn invoke_source_method(
        &self,
        source_id: &str,
        operation: &str,
        args: Value,
    ) -> Result<Value, UeeError>;

    /// 10a. Retrieve preference schema and current values for `source_id`.
    async fn get_preferences(&self, source_id: &str) -> Result<Vec<PreferenceEntry>, UeeError>;

    /// 10b. Update a preference value for `source_id`.
    async fn set_preference(
        &self,
        source_id: &str,
        key: &str,
        value: Value,
    ) -> Result<(), UeeError>;

    /// 11. Route runtime-initiated host API callbacks (HTTP, cookies, KV, challenges).
    async fn handle_host_request(
        &self,
        source_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, UeeError>;

    /// 12a. Report runtime health, resource usage, and recent logs.
    async fn diagnostics(&self, source_id: Option<&str>) -> Result<AdapterDiagnostics, UeeError>;

    /// 12b. Cleanly tear down isolates, processes, and file locks for `source_id`.
    async fn dispose_runtime(&self, source_id: &str) -> Result<(), UeeError>;
}

/// Thread-safe registry of [`EcosystemAdapter`] implementations keyed by `ecosystem_id`.
#[derive(Default)]
pub struct AdapterRegistry {
    adapters: RwLock<BTreeMap<String, Arc<dyn EcosystemAdapter>>>,
}

impl AdapterRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an adapter. Returns an error if `ecosystem_id` is empty or already registered.
    pub fn register(&self, adapter: Arc<dyn EcosystemAdapter>) -> Result<(), UeeError> {
        let info = adapter.ecosystem_info();
        if info.ecosystem_id.trim().is_empty() {
            return Err(UeeError::Validation(
                "Adapter ecosystem_id cannot be empty".into(),
            ));
        }
        let mut guard = self
            .adapters
            .write()
            .map_err(|_| UeeError::Internal("AdapterRegistry lock poisoned".into()))?;
        if guard.contains_key(&info.ecosystem_id) {
            return Err(UeeError::Validation(format!(
                "Adapter '{}' is already registered",
                info.ecosystem_id
            )));
        }
        guard.insert(info.ecosystem_id, adapter);
        Ok(())
    }

    /// Looks up an adapter by `ecosystem_id`.
    pub fn get(&self, ecosystem_id: &str) -> Option<Arc<dyn EcosystemAdapter>> {
        self.adapters
            .read()
            .ok()
            .and_then(|guard| guard.get(ecosystem_id).cloned())
    }

    /// Lists metadata for all registered adapters in deterministic `ecosystem_id` order.
    pub fn list(&self) -> Vec<EcosystemInfo> {
        self.adapters
            .read()
            .map(|guard| guard.values().map(|a| a.ecosystem_info()).collect())
            .unwrap_or_default()
    }

    /// Detects the first registered adapter capable of handling `repo_url` or `payload`.
    pub fn detect_by_repo_url_or_payload(
        &self,
        repo_url: Option<&str>,
        payload: &[u8],
    ) -> Option<Arc<dyn EcosystemAdapter>> {
        let adapters: Vec<Arc<dyn EcosystemAdapter>> = self
            .adapters
            .read()
            .ok()
            .map(|guard| guard.values().cloned().collect())
            .unwrap_or_default();
        adapters
            .into_iter()
            .find(|adapter| adapter.can_handle_repository(repo_url, payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tokio::sync::Mutex;

    struct MockAdapter {
        id: String,
        repo_marker: String,
        sources: Mutex<HashMap<String, SourceDescriptor>>,
        states: Mutex<HashMap<String, PluginState>>,
        prefs: Mutex<HashMap<(String, String), Value>>,
    }

    impl MockAdapter {
        fn new(id: &str, repo_marker: &str) -> Self {
            Self {
                id: id.to_string(),
                repo_marker: repo_marker.to_string(),
                sources: Mutex::new(HashMap::new()),
                states: Mutex::new(HashMap::new()),
                prefs: Mutex::new(HashMap::new()),
            }
        }
    }

    #[async_trait]
    impl EcosystemAdapter for MockAdapter {
        fn ecosystem_info(&self) -> EcosystemInfo {
            EcosystemInfo {
                ecosystem_id: self.id.clone(),
                display_name: format!("Mock {}", self.id),
                item_types: vec![ItemType::Novel],
                platforms: vec!["windows".into(), "linux".into()],
                compatibility_level: CompatibilityLevel::L3,
            }
        }

        fn execution_model(&self) -> ExecutionModel {
            ExecutionModel::JsModule {
                runtime: "quickjs".into(),
                isolate_per_source: true,
                required_polyfills: vec!["@libs/fetch".into(), "@libs/storage".into()],
            }
        }

        fn can_handle_repository(&self, repo_url: Option<&str>, payload: &[u8]) -> bool {
            let url_match = repo_url.is_some_and(|u| u.contains(&self.repo_marker));
            let payload_match = std::str::from_utf8(payload)
                .is_ok_and(|s| s.contains(&self.repo_marker));
            url_match || payload_match
        }

        async fn inspect_package(
            &self,
            bytes: &[u8],
            filename_hint: Option<&str>,
        ) -> Result<PackageInspection, UeeError> {
            Ok(PackageInspection {
                ecosystem_id: self.id.clone(),
                format: filename_hint.unwrap_or("js").to_string(),
                checksum_sha256: format!("len:{}", bytes.len()),
                entrypoint: Some("index.js".into()),
                embedded_assets: vec![],
                valid: !bytes.is_empty(),
                warnings: vec![],
            })
        }

        async fn parse_repository(
            &self,
            repo_url: Option<&str>,
            _payload: &[u8],
        ) -> Result<RepositoryParseResult, UeeError> {
            Ok(RepositoryParseResult {
                ecosystem_id: self.id.clone(),
                repo_format: "plugins.min.json".into(),
                repo_url: repo_url.map(str::to_string),
                sources: vec![SourceDescriptor {
                    id: "mock.src".into(),
                    ecosystem_id: self.id.clone(),
                    name: "Mock Source".into(),
                    version: "1.0.0".into(),
                    base_url: Some("https://example.com".into()),
                    language: Some("en".into()),
                    item_types: vec![ItemType::Novel],
                    package_url: Some("https://example.com/plugin.js".into()),
                    icon_url: None,
                    nsfw: false,
                    metadata: Value::Null,
                }],
            })
        }

        async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
            serde_json::from_slice(payload)
                .map_err(|e| AdapterError::InvalidPayload(e.to_string()).into())
        }

        fn runtime_requirements(&self) -> Vec<RuntimeRequirement> {
            vec![RuntimeRequirement {
                runtime_id: "quickjs".into(),
                min_version: Some("0.9".into()),
                optional: false,
            }]
        }

        async fn resolve_dependencies(
            &self,
            _descriptor: &SourceDescriptor,
        ) -> Result<DependencyPlan, UeeError> {
            Ok(DependencyPlan {
                required_artifacts: vec![],
                satisfied: true,
                notes: vec![],
            })
        }

        async fn register_source(&self, descriptor: SourceDescriptor) -> Result<(), UeeError> {
            let id = descriptor.id.clone();
            self.sources.lock().await.insert(id.clone(), descriptor);
            self.states.lock().await.insert(id, PluginState::Installed);
            Ok(())
        }

        async fn unregister_source(&self, source_id: &str) -> Result<(), UeeError> {
            self.sources.lock().await.remove(source_id);
            self.states.lock().await.remove(source_id);
            Ok(())
        }

        async fn initialize_runtime(&self, source_id: &str) -> Result<PluginState, UeeError> {
            if !self.sources.lock().await.contains_key(source_id) {
                return Err(AdapterError::SourceNotFound(source_id.into()).into());
            }
            self.states
                .lock()
                .await
                .insert(source_id.to_string(), PluginState::Active);
            Ok(PluginState::Active)
        }

        async fn invoke_source_method(
            &self,
            source_id: &str,
            operation: &str,
            args: Value,
        ) -> Result<Value, UeeError> {
            if !is_supported_source_operation(operation) {
                return Err(AdapterError::UnsupportedOperation(operation.into()).into());
            }
            if !matches!(
                self.states.lock().await.get(source_id),
                Some(PluginState::Active)
            ) {
                return Err(AdapterError::Runtime("source not active".into()).into());
            }
            Ok(serde_json::json!({
                "sourceId": source_id,
                "operation": operation,
                "args": args
            }))
        }

        async fn get_preferences(&self, source_id: &str) -> Result<Vec<PreferenceEntry>, UeeError> {
            let guard = self.prefs.lock().await;
            Ok(guard
                .iter()
                .filter(|((sid, _), _)| sid == source_id)
                .map(|((_, key), val)| PreferenceEntry {
                    key: key.clone(),
                    title: None,
                    kind: "text".into(),
                    value: val.clone(),
                    default_value: None,
                    options: vec![],
                })
                .collect())
        }

        async fn set_preference(
            &self,
            source_id: &str,
            key: &str,
            value: Value,
        ) -> Result<(), UeeError> {
            self.prefs
                .lock()
                .await
                .insert((source_id.to_string(), key.to_string()), value);
            Ok(())
        }

        async fn handle_host_request(
            &self,
            source_id: &str,
            method: &str,
            params: Value,
        ) -> Result<Value, UeeError> {
            Ok(serde_json::json!({
                "sourceId": source_id,
                "method": method,
                "params": params
            }))
        }

        async fn diagnostics(
            &self,
            _source_id: Option<&str>,
        ) -> Result<AdapterDiagnostics, UeeError> {
            let active = self
                .states
                .lock()
                .await
                .values()
                .filter(|s| **s == PluginState::Active)
                .count();
            Ok(AdapterDiagnostics {
                ecosystem_id: self.id.clone(),
                healthy: true,
                active_sources: active,
                memory_bytes: Some(1024),
                fuel_consumed: None,
                last_error: None,
                logs: vec![],
            })
        }

        async fn dispose_runtime(&self, source_id: &str) -> Result<(), UeeError> {
            self.states
                .lock()
                .await
                .insert(source_id.to_string(), PluginState::Inactive);
            Ok(())
        }
    }

    #[test]
    fn execution_model_variants_roundtrip() {
        let models = vec![
            ExecutionModel::JsModule {
                runtime: "quickjs".into(),
                isolate_per_source: true,
                required_polyfills: vec!["@libs/fetch".into()],
            },
            ExecutionModel::WasmComponent {
                abi: "aidoku-rid-postcard".into(),
                memory_limit: 64 * 1024 * 1024,
            },
            ExecutionModel::RuleEngine {
                dialect: "legado-jsoup".into(),
            },
            ExecutionModel::JvmSidecar {
                min_java_version: 21,
                requires_core_jar: true,
                transport: "stdio".into(),
            },
            ExecutionModel::LuaScript {
                runtime: "mlua".into(),
                requires_stdlib: true,
            },
            ExecutionModel::DartScript {
                interpreter: "d4rt".into(),
            },
        ];

        for model in models {
            let json = serde_json::to_string(&model).unwrap();
            let decoded: ExecutionModel = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, model);
        }
    }

    #[test]
    fn adapter_registry_registers_lists_and_detects() {
        let registry = AdapterRegistry::new();
        let lnreader = Arc::new(MockAdapter::new("lnreader", "plugins.min.json"));
        let legado = Arc::new(MockAdapter::new("legado", "bookSourceUrl"));

        registry.register(lnreader.clone()).unwrap();
        registry.register(legado.clone()).unwrap();

        // Duplicate registration fails
        assert!(registry.register(lnreader).is_err());

        // Deterministic list sorted by ecosystem_id
        let listed = registry.list();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].ecosystem_id, "legado");
        assert_eq!(listed[1].ecosystem_id, "lnreader");

        assert!(registry.get("lnreader").is_some());
        assert!(registry.get("missing").is_none());

        // Detect by URL
        let detected_url = registry
            .detect_by_repo_url_or_payload(
                Some("https://example.com/plugins.min.json"),
                b"{}",
            )
            .unwrap();
        assert_eq!(detected_url.ecosystem_info().ecosystem_id, "lnreader");

        // Detect by payload
        let detected_payload = registry
            .detect_by_repo_url_or_payload(None, br#"[{"bookSourceUrl":"https://a.com"}]"#)
            .unwrap();
        assert_eq!(detected_payload.ecosystem_info().ecosystem_id, "legado");

        assert!(registry
            .detect_by_repo_url_or_payload(Some("https://unknown.example/repo.json"), b"{}")
            .is_none());
    }

    #[tokio::test]
    async fn mock_adapter_full_lifecycle() {
        let adapter = MockAdapter::new("lnreader", "plugins.min.json");
        assert_eq!(adapter.ecosystem_info().compatibility_level, CompatibilityLevel::L3);
        assert!(!adapter.runtime_requirements().is_empty());

        let inspection = adapter.inspect_package(b"console.log(1);", Some("js")).await.unwrap();
        assert!(inspection.valid);

        let repo = adapter
            .parse_repository(Some("https://example.com/plugins.min.json"), b"[]")
            .await
            .unwrap();
        let descriptor = repo.sources.into_iter().next().unwrap();

        let plan = adapter.resolve_dependencies(&descriptor).await.unwrap();
        assert!(plan.satisfied);

        adapter.register_source(descriptor.clone()).await.unwrap();
        let state = adapter.initialize_runtime(&descriptor.id).await.unwrap();
        assert_eq!(state, PluginState::Active);

        // Bridge alias operation supported
        let res = adapter
            .invoke_source_method(&descriptor.id, "getNovelContent", serde_json::json!({"id": "ch1"}))
            .await
            .unwrap();
        assert_eq!(res["operation"], "getNovelContent");

        // Unsupported operation rejected
        assert!(adapter
            .invoke_source_method(&descriptor.id, "nonExistentOp", Value::Null)
            .await
            .is_err());

        adapter
            .set_preference(&descriptor.id, "quality", serde_json::json!("high"))
            .await
            .unwrap();
        let prefs = adapter.get_preferences(&descriptor.id).await.unwrap();
        assert_eq!(prefs.len(), 1);
        assert_eq!(prefs[0].value, serde_json::json!("high"));

        let host_resp = adapter
            .handle_host_request(&descriptor.id, "network.fetch", serde_json::json!({"url": "https://a.com"}))
            .await
            .unwrap();
        assert_eq!(host_resp["method"], "network.fetch");

        let diag = adapter.diagnostics(Some(&descriptor.id)).await.unwrap();
        assert!(diag.healthy);
        assert_eq!(diag.active_sources, 1);

        adapter.dispose_runtime(&descriptor.id).await.unwrap();
        let diag_after = adapter.diagnostics(Some(&descriptor.id)).await.unwrap();
        assert_eq!(diag_after.active_sources, 0);

        adapter.unregister_source(&descriptor.id).await.unwrap();
    }
}
