//! Compatibility `EcosystemAdapter` (L4) for Sora JS modules.
//!
//! Bridges `uee-adapter-api`, `uee-runtime-quickjs`, `uee-runtime-manager`,
//! `uee-broker`, `uee-network`, `uee-storage`, and `uee-cap-source`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use uee_adapter_api::{
    is_supported_source_operation, AdapterDiagnostics, AdapterError, CompatibilityLevel,
    DependencyPlan, EcosystemAdapter, EcosystemInfo, ExecutionModel, ItemType, PackageInspection,
    PreferenceEntry, RepositoryParseResult, RuntimeRequirement, SourceDescriptor,
};
use uee_broker::CapabilityBroker;
use uee_cap_source::{
    Chapter, Content, ContentPage, Media, MediaDetail, MediaType, PageContent, Subtitle,
    SubtitleFormat, VideoContent, VideoStream,
};
use uee_core::{
    is_valid_plugin_id, is_valid_semver, normalize_plugin_id, ArtifactType, PluginArtifact,
    PluginEngines, PluginManifest, PluginState, RuntimeTarget, UeeError,
};
use uee_runtime_manager::RuntimeManager;
pub use uee_runtime_quickjs::QuickJsRuntime;
use uee_storage::UeeStorage;

const ECOSYSTEM_ID: &str = "sora";
const PREFS_KV_KEY: &str = "sora:preferences";
const PREFS_QUOTA_BYTES: u64 = 1024 * 1024;
const SORA_POLYFILLS_JS: &str = include_str!("polyfills.js");

/// Sora module manifest JSON (`module.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoraModuleManifest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub source_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<Value>,
    #[serde(default = "default_version")]
    pub version: String,
    pub script_url: String,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub module_type: Option<String>,
    #[serde(rename = "asyncJS", default)]
    pub async_js: Option<bool>,
    #[serde(rename = "streamAsyncJS", default)]
    pub stream_async_js: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, alias = "lang", skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nsfw: Option<bool>,
}

fn default_version() -> String {
    "1.0.0".to_string()
}

#[derive(Debug, Deserialize)]
struct SoraModuleCollection {
    #[serde(alias = "sources")]
    modules: Vec<SoraModuleManifest>,
}

#[derive(Debug, Clone)]
struct RegisteredSource {
    descriptor: SourceDescriptor,
    plugin_id: String,
    install_dir: PathBuf,
    active: bool,
}

/// `EcosystemAdapter` executing Sora JS modules inside `QuickJsRuntime`.
pub struct SoraAdapter {
    broker: Arc<CapabilityBroker>,
    runtime_manager: Arc<RuntimeManager>,
    storage: Arc<UeeStorage>,
    data_root: PathBuf,
    sources: RwLock<HashMap<String, RegisteredSource>>,
    logs: RwLock<Vec<String>>,
    last_error: RwLock<Option<String>>,
}

impl SoraAdapter {
    /// Creates a new Sora adapter backed by the shared UEE broker, runtime manager, and storage.
    pub fn new(
        broker: Arc<CapabilityBroker>,
        runtime_manager: Arc<RuntimeManager>,
        storage: Arc<UeeStorage>,
        data_root: PathBuf,
    ) -> Self {
        Self {
            broker,
            runtime_manager,
            storage,
            data_root,
            sources: RwLock::new(HashMap::new()),
            logs: RwLock::new(Vec::new()),
            last_error: RwLock::new(None),
        }
    }

    /// Deterministically maps a Sora `source_id` to a valid reverse-domain UEE `plugin_id`.
    pub fn plugin_id_for_source(source_id: &str) -> String {
        if is_valid_plugin_id(source_id) {
            return source_id.to_string();
        }
        let slug = slugify(source_id);
        format!("org.sora.{slug}")
    }

    fn record_log(&self, msg: impl Into<String>) {
        if let Ok(mut guard) = self.logs.write() {
            guard.push(msg.into());
        }
    }

    fn record_error(&self, err: &UeeError) -> UeeError {
        let msg = err.to_string();
        if let Ok(mut guard) = self.last_error.write() {
            *guard = Some(msg.clone());
        }
        self.record_log(format!("ERROR: {msg}"));
        UeeError::Internal(msg)
    }

    fn get_registered(&self, source_id: &str) -> Result<RegisteredSource, UeeError> {
        self.sources
            .read()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .get(source_id)
            .cloned()
            .ok_or_else(|| AdapterError::SourceNotFound(source_id.to_string()).into())
    }

    async fn fetch_module_script(
        &self,
        plugin_id: &str,
        descriptor: &SourceDescriptor,
    ) -> Result<String, UeeError> {
        if let Some(inline) = descriptor.metadata.get("script").and_then(|v| v.as_str()) {
            return Ok(inline.to_string());
        }
        let url = descriptor.package_url.as_deref().ok_or_else(|| {
            UeeError::Validation(format!(
                "Source '{}' has neither package_url nor inline metadata.script",
                descriptor.id
            ))
        })?;
        let resp = self
            .broker
            .invoke_capability(
                plugin_id,
                "network.fetch",
                "fetch",
                json!({ "url": url, "method": "GET" }),
            )
            .await?;
        let status = resp.get("status").and_then(|v| v.as_u64()).unwrap_or(0);
        if !(200..300).contains(&status) {
            return Err(UeeError::Internal(format!(
                "Failed downloading Sora script from '{url}': HTTP {status}"
            )));
        }
        resp.get("body")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| UeeError::Internal("Empty body in Sora script fetch response".into()))
    }
}

#[async_trait]
impl EcosystemAdapter for SoraAdapter {
    fn ecosystem_info(&self) -> EcosystemInfo {
        EcosystemInfo {
            ecosystem_id: ECOSYSTEM_ID.into(),
            display_name: "Sora".into(),
            item_types: vec![ItemType::Anime, ItemType::Manga],
            platforms: vec![
                "windows".into(),
                "linux".into(),
                "macos".into(),
                "android".into(),
                "ios".into(),
            ],
            compatibility_level: CompatibilityLevel::L4,
        }
    }

    fn execution_model(&self) -> ExecutionModel {
        ExecutionModel::JsModule {
            runtime: "quickjs".into(),
            isolate_per_source: false,
            required_polyfills: vec![
                "fetch".into(),
                "fetchv2".into(),
                "soshiki".into(),
            ],
        }
    }

    fn can_handle_repository(&self, repo_url: Option<&str>, payload: &[u8]) -> bool {
        if parse_sora_entries(payload).is_ok() {
            return true;
        }
        repo_url.is_some_and(|u| u.contains("sora") && u.ends_with(".json"))
    }

    async fn inspect_package(
        &self,
        bytes: &[u8],
        filename_hint: Option<&str>,
    ) -> Result<PackageInspection, UeeError> {
        let mut warnings = Vec::new();
        let text = std::str::from_utf8(bytes).map_err(|_| {
            UeeError::Validation("Sora module package must be valid UTF-8 JS".into())
        })?;
        let valid = !text.trim().is_empty();
        if !valid {
            warnings.push("Sora module script is empty".into());
        }
        if let Some(hint) = filename_hint {
            if !hint.ends_with(".js") {
                warnings.push(format!("Expected .js extension, got '{hint}'"));
            }
        }
        let digest = Sha256::digest(bytes);
        Ok(PackageInspection {
            ecosystem_id: ECOSYSTEM_ID.into(),
            format: "sora-js".into(),
            checksum_sha256: hex::encode(digest),
            entrypoint: filename_hint
                .map(str::to_string)
                .or_else(|| Some("module.js".into())),
            embedded_assets: Vec::new(),
            valid,
            warnings,
        })
    }

    async fn parse_repository(
        &self,
        repo_url: Option<&str>,
        payload: &[u8],
    ) -> Result<RepositoryParseResult, UeeError> {
        let entries = parse_sora_entries(payload)?;
        let sources = entries.into_iter().map(manifest_to_descriptor).collect();
        Ok(RepositoryParseResult {
            ecosystem_id: ECOSYSTEM_ID.into(),
            repo_format: "sora-module-json".into(),
            repo_url: repo_url.map(str::to_string),
            sources,
        })
    }

    async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
        let entry: SoraModuleManifest = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid Sora module manifest JSON: {e}"))
        })?;
        Ok(manifest_to_descriptor(entry))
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
            required_artifacts: Vec::new(),
            satisfied: true,
            notes: vec!["Built-in QuickJS polyfills: fetch, fetchv2, soshiki".into()],
        })
    }

    async fn register_source(&self, descriptor: SourceDescriptor) -> Result<(), UeeError> {
        if descriptor.id.trim().is_empty() {
            return Err(UeeError::Validation("Source id cannot be empty".into()));
        }
        let plugin_id = Self::plugin_id_for_source(&descriptor.id);
        let install_dir = self.data_root.join(ECOSYSTEM_ID).join(&descriptor.id);
        let record = RegisteredSource {
            descriptor: descriptor.clone(),
            plugin_id,
            install_dir,
            active: false,
        };
        self.sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .insert(descriptor.id.clone(), record);
        self.record_log(format!("Registered Sora source '{}'", descriptor.id));
        Ok(())
    }

    async fn unregister_source(&self, source_id: &str) -> Result<(), UeeError> {
        let _ = self.dispose_runtime(source_id).await;
        let removed = self
            .sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .remove(source_id)
            .is_some();
        if !removed {
            return Err(AdapterError::SourceNotFound(source_id.to_string()).into());
        }
        self.record_log(format!("Unregistered Sora source '{source_id}'"));
        Ok(())
    }

    async fn initialize_runtime(&self, source_id: &str) -> Result<PluginState, UeeError> {
        let reg = self.get_registered(source_id)?;
        let script = match self
            .fetch_module_script(&reg.plugin_id, &reg.descriptor)
            .await
        {
            Ok(s) => s,
            Err(e) => return Err(self.record_error(&e)),
        };

        let inspection = self
            .inspect_package(script.as_bytes(), Some("module.js"))
            .await?;
        if !inspection.valid {
            return Err(UeeError::Validation(format!(
                "Invalid Sora JS module for '{source_id}'"
            )));
        }

        fs::create_dir_all(&reg.install_dir).map_err(|e| {
            UeeError::Internal(format!(
                "Failed creating install dir '{}': {e}",
                reg.install_dir.display()
            ))
        })?;

        let wrapped = wrap_sora_module(&reg.descriptor.id, &script);
        fs::write(reg.install_dir.join("entry.js"), wrapped)
            .map_err(|e| UeeError::Internal(format!("Failed writing wrapped entry.js: {e}")))?;

        let manifest = build_plugin_manifest(&reg.plugin_id, &reg.descriptor);
        if let Err(e) = self
            .runtime_manager
            .activate(manifest, reg.install_dir.clone())
            .await
        {
            return Err(self.record_error(&e));
        }

        if let Ok(mut guard) = self.sources.write() {
            if let Some(entry) = guard.get_mut(source_id) {
                entry.active = true;
            }
        }
        self.record_log(format!(
            "Initialized QuickJS runtime for Sora '{source_id}' (plugin_id='{}', sha256={})",
            reg.plugin_id, inspection.checksum_sha256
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
            return Err(AdapterError::UnsupportedOperation(format!(
                "Unsupported source.media operation: '{operation}'"
            ))
            .into());
        }
        let reg = self.get_registered(source_id)?;
        if !reg.active {
            return Err(UeeError::Validation(format!(
                "Source '{source_id}' runtime is not initialized"
            )));
        }

        let raw = match self
            .runtime_manager
            .invoke(&reg.plugin_id, operation, args.clone())
            .await
        {
            Ok(v) => parse_if_json_string(v),
            Err(e) => return Err(self.record_error(&e)),
        };

        let base_url = reg.descriptor.base_url.as_deref();
        let default_media_type = default_media_type(&reg.descriptor.item_types);
        match operation {
            "getPopular" | "getLatestUpdates" | "getLatest" | "search" => {
                normalize_media_list(source_id, base_url, default_media_type, raw)
            }
            "getDetail" | "getDetails" => {
                let id_hint = args
                    .get("url")
                    .or_else(|| args.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                normalize_media_detail(source_id, base_url, default_media_type, id_hint, raw)
            }
            "getChapters" => {
                let media_id = args
                    .get("url")
                    .or_else(|| args.get("mediaId"))
                    .or_else(|| args.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                normalize_chapters(source_id, base_url, media_id, raw)
            }
            "getContent" | "getVideoList" | "getPageList" => {
                normalize_content(operation, default_media_type, raw)
            }
            _ => Ok(raw),
        }
    }

    async fn get_preferences(&self, source_id: &str) -> Result<Vec<PreferenceEntry>, UeeError> {
        let reg = self.get_registered(source_id)?;
        let stored = self
            .storage
            .kv_get(&reg.plugin_id, PREFS_KV_KEY)
            .await?
            .unwrap_or_else(|| Value::Object(Map::new()));
        let obj = stored.as_object().cloned().unwrap_or_default();
        let ordered: BTreeMap<String, Value> = obj.into_iter().collect();
        Ok(ordered
            .into_iter()
            .map(|(key, value)| PreferenceEntry {
                key,
                title: None,
                kind: infer_pref_kind(&value).into(),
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
        let mut map = self
            .storage
            .kv_get(&reg.plugin_id, PREFS_KV_KEY)
            .await?
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        map.insert(key.to_string(), value);
        self.storage
            .kv_set(
                &reg.plugin_id,
                PREFS_KV_KEY,
                &Value::Object(map),
                PREFS_QUOTA_BYTES,
            )
            .await
    }

    async fn handle_host_request(
        &self,
        source_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, UeeError> {
        let reg = self.get_registered(source_id)?;
        let (capability, operation) = method.split_once(':').unwrap_or((method, "fetch"));
        self.broker
            .invoke_capability(&reg.plugin_id, capability, operation, params)
            .await
    }

    async fn diagnostics(&self, source_id: Option<&str>) -> Result<AdapterDiagnostics, UeeError> {
        let guard = self
            .sources
            .read()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?;
        let active_sources = match source_id {
            Some(id) => usize::from(guard.get(id).is_some_and(|s| s.active)),
            None => guard.values().filter(|s| s.active).count(),
        };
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
            ecosystem_id: ECOSYSTEM_ID.into(),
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
        self.runtime_manager.deactivate(&reg.plugin_id).await?;
        if let Ok(mut guard) = self.sources.write() {
            if let Some(entry) = guard.get_mut(source_id) {
                entry.active = false;
            }
        }
        self.record_log(format!("Disposed Sora runtime for '{source_id}'"));
        Ok(())
    }
}

fn slugify(input: &str) -> String {
    let sanitized: String = input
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
    let trimmed = sanitized.trim_matches('-');
    if trimmed.is_empty() {
        "source".to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_sora_entries(payload: &[u8]) -> Result<Vec<SoraModuleManifest>, AdapterError> {
    if let Ok(single) = serde_json::from_slice::<SoraModuleManifest>(payload) {
        return Ok(vec![single]);
    }
    if let Ok(list) = serde_json::from_slice::<Vec<SoraModuleManifest>>(payload) {
        return Ok(list);
    }
    if let Ok(collection) = serde_json::from_slice::<SoraModuleCollection>(payload) {
        return Ok(collection.modules);
    }
    Err(AdapterError::InvalidPayload(
        "Payload is not a valid Sora module JSON manifest or list".into(),
    ))
}

fn map_item_types(module_type: Option<&str>) -> Vec<ItemType> {
    match module_type.map(|s| s.to_ascii_lowercase()) {
        Some(ref t) if t.contains("manga") || t.contains("comic") => vec![ItemType::Manga],
        Some(ref t) if t.contains("anime") || t.contains("movie") || t.contains("show") => {
            vec![ItemType::Anime]
        }
        _ => vec![ItemType::Anime, ItemType::Manga],
    }
}

fn manifest_to_descriptor(entry: SoraModuleManifest) -> SourceDescriptor {
    let raw_id = entry
        .id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| entry.source_name.clone());
    let id = normalize_plugin_id(Some(ECOSYSTEM_ID), &raw_id);
    let item_types = map_item_types(entry.module_type.as_deref());
    let metadata = serde_json::to_value(&entry).unwrap_or(Value::Null);
    SourceDescriptor {
        id,
        ecosystem_id: ECOSYSTEM_ID.into(),
        name: entry.source_name,
        version: entry.version,
        base_url: entry.base_url,
        language: entry.language,
        item_types,
        package_url: Some(entry.script_url),
        icon_url: entry.icon_url,
        nsfw: entry.nsfw.unwrap_or(false),
        metadata,
    }
}

fn build_plugin_manifest(plugin_id: &str, descriptor: &SourceDescriptor) -> PluginManifest {
    let trimmed = descriptor.name.trim();
    let name = if trimmed.len() < 2 {
        "Sora Source".to_string()
    } else if trimmed.len() > 64 {
        trimmed[..64].to_string()
    } else {
        trimmed.to_string()
    };
    let version = if is_valid_semver(&descriptor.version) {
        descriptor.version.clone()
    } else {
        "1.0.0".to_string()
    };
    PluginManifest {
        schema: None,
        id: plugin_id.to_string(),
        name,
        version,
        api_version: Some("1.0".into()),
        description: None,
        author: None,
        license: Some("MIT".into()),
        homepage: descriptor.base_url.clone(),
        icon: None,
        engines: PluginEngines {
            miyuna: ">=0.1.0".into(),
            client: None,
            runtime: Some(vec![RuntimeTarget::Quickjs]),
            deployment: None,
        },
        artifact: PluginArtifact {
            artifact_type: ArtifactType::QuickjsModule,
            entry: "entry.js".into(),
            integrity: None,
        },
        worker: None,
        contributions: Vec::new(),
        capabilities: Vec::new(),
        dependencies: HashMap::new(),
    }
}

/// Wraps a raw Sora module script with UEE polyfills and `__miyunaHandler`.
pub fn wrap_sora_plugin(plugin_id: &str, raw_js: &str) -> String {
    wrap_sora_module(plugin_id, raw_js)
}

/// Wraps a raw Sora module script with UEE polyfills and `__miyunaHandler`.
pub fn wrap_sora_module(source_id: &str, module_js: &str) -> String {
    let source_id_json = serde_json::to_string(source_id).unwrap_or_else(|_| "\"sora\"".into());
    format!(
        r#"// Auto-generated UEE Sora wrapper for {source_id_json}
{SORA_POLYFILLS_JS}
(function() {{
  const __soraExports = (function() {{
    const module = {{ exports: {{}} }};
    const exports = module.exports;
{module_js}
    const out = (module.exports && Object.keys(module.exports).length > 0)
      ? module.exports
      : {{}};
    if (typeof searchResults === "function" && !out.searchResults) out.searchResults = searchResults;
    if (typeof search === "function" && !out.search) out.search = search;
    if (typeof getPopular === "function" && !out.getPopular) out.getPopular = getPopular;
    if (typeof getLatestUpdates === "function" && !out.getLatestUpdates) out.getLatestUpdates = getLatestUpdates;
    if (typeof getLatest === "function" && !out.getLatest) out.getLatest = getLatest;
    if (typeof extractDetails === "function" && !out.extractDetails) out.extractDetails = extractDetails;
    if (typeof extractEpisodes === "function" && !out.extractEpisodes) out.extractEpisodes = extractEpisodes;
    if (typeof extractChapters === "function" && !out.extractChapters) out.extractChapters = extractChapters;
    if (typeof extractStreamUrl === "function" && !out.extractStreamUrl) out.extractStreamUrl = extractStreamUrl;
    if (typeof extractImages === "function" && !out.extractImages) out.extractImages = extractImages;
    if (typeof extractPages === "function" && !out.extractPages) out.extractPages = extractPages;
    return out;
  }})();

  globalThis.__soraModules = globalThis.__soraModules || {{}};
  globalThis.__soraModules[{source_id_json}] = __soraExports;

  globalThis.__miyunaHandler = {{
    invoke: function(operation, args) {{
      const a = args || {{}};
      const targetUrl = a.url || a.href || a.chapterPath || a.novelPath || a.id || "";
      switch (operation) {{
        case "search":
          if (typeof __soraExports.searchResults === "function") {{
            return __soraExports.searchResults(a.query || a.searchTerm || "");
          }}
          if (typeof __soraExports.search === "function") {{
            return __soraExports.search(a.query || a.searchTerm || "", a.page || 1);
          }}
          throw new Error("Sora module missing searchResults/search");
        case "getPopular":
          if (typeof __soraExports.getPopular === "function") {{
            return __soraExports.getPopular(a.page || 1);
          }}
          if (typeof __soraExports.searchResults === "function") {{
            return __soraExports.searchResults(a.query || "");
          }}
          throw new Error("Sora module missing getPopular/searchResults");
        case "getLatestUpdates":
        case "getLatest":
          if (typeof __soraExports.getLatestUpdates === "function") {{
            return __soraExports.getLatestUpdates(a.page || 1);
          }}
          if (typeof __soraExports.getLatest === "function") {{
            return __soraExports.getLatest(a.page || 1);
          }}
          if (typeof __soraExports.searchResults === "function") {{
            return __soraExports.searchResults(a.query || "");
          }}
          throw new Error("Sora module missing getLatestUpdates/searchResults");
        case "getDetail":
        case "getDetails":
          if (typeof __soraExports.extractDetails === "function") {{
            return __soraExports.extractDetails(targetUrl);
          }}
          throw new Error("Sora module missing extractDetails");
        case "getChapters":
          if (typeof __soraExports.extractEpisodes === "function") {{
            return __soraExports.extractEpisodes(targetUrl);
          }}
          if (typeof __soraExports.extractChapters === "function") {{
            return __soraExports.extractChapters(targetUrl);
          }}
          throw new Error("Sora module missing extractEpisodes/extractChapters");
        case "getPageList":
          if (typeof __soraExports.extractImages === "function") {{
            return __soraExports.extractImages(targetUrl);
          }}
          if (typeof __soraExports.extractPages === "function") {{
            return __soraExports.extractPages(targetUrl);
          }}
          throw new Error("Sora module missing extractImages/extractPages");
        case "getVideoList":
          if (typeof __soraExports.extractStreamUrl === "function") {{
            return __soraExports.extractStreamUrl(targetUrl);
          }}
          throw new Error("Sora module missing extractStreamUrl");
        case "getContent":
          if (typeof __soraExports.extractStreamUrl === "function") {{
            return __soraExports.extractStreamUrl(targetUrl);
          }}
          if (typeof __soraExports.extractImages === "function") {{
            return __soraExports.extractImages(targetUrl);
          }}
          if (typeof __soraExports.extractPages === "function") {{
            return __soraExports.extractPages(targetUrl);
          }}
          throw new Error("Sora module missing extractStreamUrl/extractImages");
        default:
          throw new Error("Unsupported Sora operation: " + operation);
      }}
    }}
  }};
}})();
"#
    )
}

fn parse_if_json_string(val: Value) -> Value {
    if let Value::String(ref s) = val {
        let trimmed = s.trim();
        if (trimmed.starts_with('[') && trimmed.ends_with(']'))
            || (trimmed.starts_with('{') && trimmed.ends_with('}'))
        {
            if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                return parsed;
            }
        }
    }
    val
}

fn default_media_type(item_types: &[ItemType]) -> MediaType {
    if item_types.contains(&ItemType::Anime) {
        MediaType::Anime
    } else if item_types.contains(&ItemType::Manga) {
        MediaType::Manga
    } else {
        MediaType::Other
    }
}

fn resolve_url(base_url: Option<&str>, path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    if path.starts_with("http://") || path.starts_with("https://") {
        return Some(path.to_string());
    }
    base_url.map(|base| {
        format!(
            "{}/{}",
            base.trim_end_matches('/'),
            path.trim_start_matches('/')
        )
    })
}

fn str_field<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| val.get(*k).and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
}

fn normalize_media_list(
    source_id: &str,
    base_url: Option<&str>,
    media_type: MediaType,
    raw: Value,
) -> Result<Value, UeeError> {
    let items = raw
        .as_array()
        .or_else(|| raw.get("results").and_then(|v| v.as_array()))
        .or_else(|| raw.get("list").and_then(|v| v.as_array()))
        .ok_or_else(|| UeeError::Internal("Expected array from Sora search/popular".into()))?;

    let out: Vec<Media> = items
        .iter()
        .map(|item| {
            let title = str_field(item, &["title", "name"])
                .unwrap_or("Untitled")
                .to_string();
            let href = str_field(item, &["href", "url", "id", "link"]).unwrap_or("");
            let cover = str_field(item, &["image", "cover", "imageUrl", "poster"])
                .and_then(|c| resolve_url(base_url, c).or_else(|| Some(c.to_string())));
            Media {
                id: href.to_string(),
                source_id: source_id.to_string(),
                title,
                alternative_titles: None,
                cover,
                description: str_field(item, &["description", "summary"]).map(str::to_string),
                media_type,
                url: resolve_url(base_url, href),
                status: str_field(item, &["status"]).map(str::to_string),
                genres: None,
                authors: None,
                metadata: None,
            }
        })
        .collect();
    serde_json::to_value(out).map_err(|e| UeeError::Internal(e.to_string()))
}

fn normalize_media_detail(
    source_id: &str,
    base_url: Option<&str>,
    media_type: MediaType,
    id_hint: &str,
    raw: Value,
) -> Result<Value, UeeError> {
    let obj = match &raw {
        Value::Array(arr) => arr.first().unwrap_or(&raw),
        _ => &raw,
    };
    let id = str_field(obj, &["href", "url", "id"])
        .unwrap_or(id_hint)
        .to_string();
    let title = str_field(obj, &["title", "name"])
        .unwrap_or("Untitled")
        .to_string();
    let cover = str_field(obj, &["image", "cover", "imageUrl"])
        .and_then(|c| resolve_url(base_url, c).or_else(|| Some(c.to_string())));
    let description = str_field(obj, &["description", "summary", "synopsis"]).map(str::to_string);
    let alternative_titles = obj.get("aliases").and_then(|v| match v {
        Value::String(s) if !s.trim().is_empty() => Some(
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect(),
        ),
        Value::Array(arr) => Some(
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
        ),
        _ => None,
    });
    let genres = obj.get("genres").and_then(|v| match v {
        Value::String(s) => Some(
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect(),
        ),
        Value::Array(arr) => Some(
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
        ),
        _ => None,
    });
    let release_year = obj
        .get("airdate")
        .or_else(|| obj.get("releaseYear"))
        .and_then(|v| {
            v.as_u64()
                .map(|y| y as u32)
                .or_else(|| v.as_str().and_then(|s| s.get(..4)?.parse::<u32>().ok()))
        });

    let detail = MediaDetail {
        media: Media {
            id: id.clone(),
            source_id: source_id.to_string(),
            title,
            alternative_titles,
            cover,
            description,
            media_type,
            url: resolve_url(base_url, &id),
            status: str_field(obj, &["status"]).map(str::to_string),
            genres,
            authors: None,
            metadata: None,
        },
        chapters: None,
        release_year,
        rating: None,
        artists: None,
        publishers: None,
        tags: None,
    };
    serde_json::to_value(detail).map_err(|e| UeeError::Internal(e.to_string()))
}

fn normalize_chapters(
    source_id: &str,
    base_url: Option<&str>,
    media_id: &str,
    raw: Value,
) -> Result<Value, UeeError> {
    let items = raw
        .as_array()
        .ok_or_else(|| UeeError::Internal("Expected array from Sora extractEpisodes".into()))?;
    let chapters: Vec<Chapter> = items
        .iter()
        .enumerate()
        .map(|(idx, ch)| {
            let href = str_field(ch, &["href", "url", "id"]).unwrap_or("");
            let number = ch
                .get("number")
                .and_then(|v| {
                    v.as_f64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
                })
                .or(Some((idx + 1) as f64));
            let title = str_field(ch, &["title", "name"])
                .map(str::to_string)
                .unwrap_or_else(|| format!("Episode {}", number.unwrap_or((idx + 1) as f64)));
            Chapter {
                id: href.to_string(),
                media_id: media_id.to_string(),
                source_id: source_id.to_string(),
                title,
                number,
                volume: None,
                language: None,
                url: resolve_url(base_url, href),
                published_at: str_field(ch, &["publishedAt", "date"]).map(str::to_string),
                scanlator: None,
                metadata: None,
            }
        })
        .collect();
    serde_json::to_value(chapters).map_err(|e| UeeError::Internal(e.to_string()))
}

fn extract_headers(val: &Value) -> Option<HashMap<String, String>> {
    val.get("headers").and_then(|h| h.as_object()).map(|map| {
        map.iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
            .collect()
    })
}

fn normalize_content(
    operation: &str,
    default_media_type: MediaType,
    raw: Value,
) -> Result<Value, UeeError> {
    let is_pages = operation == "getPageList"
        || (operation == "getContent"
            && default_media_type == MediaType::Manga
            && raw.get("stream").is_none()
            && raw.get("streams").is_none());

    if is_pages {
        let arr = raw
            .as_array()
            .or_else(|| raw.get("pages").and_then(|v| v.as_array()))
            .ok_or_else(|| UeeError::Internal("Expected page array from Sora extractImages".into()))?;
        let pages = arr
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| match item {
                Value::String(u) => Some(ContentPage {
                    index: idx as u32,
                    url: u.clone(),
                    headers: None,
                    metadata: None,
                }),
                Value::Object(_) => str_field(item, &["url", "src", "image"]).map(|u| ContentPage {
                    index: item
                        .get("index")
                        .and_then(|v| v.as_u64())
                        .map(|i| i as u32)
                        .unwrap_or(idx as u32),
                    url: u.to_string(),
                    headers: extract_headers(item),
                    metadata: None,
                }),
                _ => None,
            })
            .collect();
        return serde_json::to_value(Content::Pages(PageContent { pages }))
            .map_err(|e| UeeError::Internal(e.to_string()));
    }

    let mut streams = Vec::new();
    let mut subtitles: Option<Vec<Subtitle>> = None;

    match &raw {
        Value::String(url) => {
            streams.push(VideoStream {
                id: "default".into(),
                url: url.clone(),
                quality: None,
                format: None,
                mime_type: None,
                headers: None,
                is_default: Some(true),
            });
        }
        Value::Object(map) => {
            if let Some(arr) = map.get("streams").and_then(|v| v.as_array()) {
                for (idx, item) in arr.iter().enumerate() {
                    if let Some(url) = str_field(item, &["url", "stream"]) {
                        streams.push(VideoStream {
                            id: str_field(item, &["id", "title", "quality"])
                                .unwrap_or(&format!("stream-{idx}"))
                                .to_string(),
                            url: url.to_string(),
                            quality: str_field(item, &["quality"]).map(str::to_string),
                            format: str_field(item, &["format"]).map(str::to_string),
                            mime_type: str_field(item, &["mimeType"]).map(str::to_string),
                            headers: extract_headers(item),
                            is_default: Some(idx == 0),
                        });
                    }
                }
            } else if let Some(url) = str_field(&raw, &["stream", "url"]) {
                streams.push(VideoStream {
                    id: "default".into(),
                    url: url.to_string(),
                    quality: str_field(&raw, &["quality"]).map(str::to_string),
                    format: str_field(&raw, &["format"]).map(str::to_string),
                    mime_type: str_field(&raw, &["mimeType"]).map(str::to_string),
                    headers: extract_headers(&raw),
                    is_default: Some(true),
                });
            }

            if let Some(subs) = map
                .get("subtitles")
                .or_else(|| map.get("subtitle"))
                .and_then(|v| v.as_array())
            {
                let parsed: Vec<Subtitle> = subs
                    .iter()
                    .filter_map(|s| {
                        let url = str_field(s, &["url", "file"])?;
                        Some(Subtitle {
                            language: str_field(s, &["language", "lang", "label"])
                                .unwrap_or("und")
                                .to_string(),
                            url: url.to_string(),
                            format: str_field(s, &["format"]).map(|f| match f {
                                "srt" => SubtitleFormat::Srt,
                                "vtt" => SubtitleFormat::Vtt,
                                "ass" => SubtitleFormat::Ass,
                                _ => SubtitleFormat::Other,
                            }),
                            label: str_field(s, &["label", "language"]).map(str::to_string),
                        })
                    })
                    .collect();
                if !parsed.is_empty() {
                    subtitles = Some(parsed);
                }
            }
        }
        Value::Array(arr) => {
            for (idx, item) in arr.iter().enumerate() {
                if let Some(url) = item
                    .as_str()
                    .or_else(|| str_field(item, &["url", "stream"]))
                {
                    streams.push(VideoStream {
                        id: format!("stream-{idx}"),
                        url: url.to_string(),
                        quality: str_field(item, &["quality"]).map(str::to_string),
                        format: None,
                        mime_type: None,
                        headers: extract_headers(item),
                        is_default: Some(idx == 0),
                    });
                }
            }
        }
        _ => {
            return Err(UeeError::Internal(
                "Unexpected return type from Sora extractStreamUrl".into(),
            ))
        }
    }

    serde_json::to_value(Content::Video(VideoContent { streams, subtitles }))
        .map_err(|e| UeeError::Internal(e.to_string()))
}

fn infer_pref_kind(val: &Value) -> &'static str {
    match val {
        Value::Bool(_) => "switch",
        Value::Number(_) => "number",
        Value::String(_) => "text",
        _ => "json",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_id_mapping_produces_valid_reverse_domain_id() {
        assert_eq!(
            SoraAdapter::plugin_id_for_source("HiAnime"),
            "org.sora.hianime"
        );
        assert_eq!(
            SoraAdapter::plugin_id_for_source("org.sora.custom"),
            "org.sora.custom"
        );
    }

    #[test]
    fn parse_sora_manifest_supports_single_and_array() {
        let single = br#"{
            "sourceName": "TestAnime",
            "author": { "name": "Dev" },
            "version": "1.2.0",
            "scriptUrl": "https://example.com/test.js",
            "type": "anime",
            "asyncJS": true,
            "streamAsyncJS": true
        }"#;
        let entries = parse_sora_entries(single).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source_name, "TestAnime");
        assert_eq!(entries[0].async_js, Some(true));
        assert_eq!(entries[0].stream_async_js, Some(true));

        let desc = manifest_to_descriptor(entries.into_iter().next().unwrap());
        assert_eq!(desc.id, "org.sora.testanime");
        assert!(is_valid_plugin_id(&desc.id));
        assert_eq!(desc.ecosystem_id, "sora");
        assert_eq!(desc.item_types, vec![ItemType::Anime]);
    }
}
