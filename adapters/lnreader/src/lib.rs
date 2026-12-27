//! Compatibility `EcosystemAdapter` (L4) for LNReader JS plugins.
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
use uee_cap_source::{Chapter, Content, HtmlContent, Media, MediaDetail, MediaType};
use uee_core::{
    is_valid_plugin_id, is_valid_semver, normalize_plugin_id, ArtifactType, PluginArtifact,
    PluginEngines, PluginManifest, PluginState, RuntimeTarget, UeeError,
};
use uee_runtime_manager::RuntimeManager;
pub use uee_runtime_quickjs::QuickJsRuntime;
use uee_storage::UeeStorage;

const ECOSYSTEM_ID: &str = "lnreader";
const PREFS_KV_KEY: &str = "lnreader:preferences";
const PREFS_QUOTA_BYTES: u64 = 1024 * 1024;

/// Entry in an LNReader `plugins.min.json` repository index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LnReaderPluginEntry {
    pub id: String,
    pub name: String,
    pub site: String,
    pub lang: String,
    pub version: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone)]
struct RegisteredSource {
    descriptor: SourceDescriptor,
    plugin_id: String,
    install_dir: PathBuf,
    active: bool,
}

/// `EcosystemAdapter` executing LNReader JS plugins inside `QuickJsRuntime`.
pub struct LnReaderPocAdapter {
    broker: Arc<CapabilityBroker>,
    runtime_manager: Arc<RuntimeManager>,
    storage: Arc<UeeStorage>,
    data_root: PathBuf,
    sources: RwLock<HashMap<String, RegisteredSource>>,
    logs: RwLock<Vec<String>>,
    last_error: RwLock<Option<String>>,
}

/// Type alias for `LnReaderPocAdapter`.
pub type LnReaderAdapter = LnReaderPocAdapter;

impl LnReaderPocAdapter {
    /// Creates a new LNReader PoC adapter backed by the shared UEE broker, runtime manager, and storage.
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

    /// Deterministically maps an LNReader `source_id` to a valid reverse-domain UEE `plugin_id`.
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
        format!("org.lnreader.{slug}")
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

    async fn fetch_plugin_script(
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
                "Failed downloading LNReader plugin from '{url}': HTTP {status}"
            )));
        }
        resp.get("body")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| UeeError::Internal("Empty body in plugin fetch response".into()))
    }
}

#[async_trait]
impl EcosystemAdapter for LnReaderPocAdapter {
    fn ecosystem_info(&self) -> EcosystemInfo {
        EcosystemInfo {
            ecosystem_id: ECOSYSTEM_ID.into(),
            display_name: "LNReader".into(),
            item_types: vec![ItemType::Novel],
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
            isolate_per_source: true,
            required_polyfills: vec![
                "@libs/fetch".into(),
                "@libs/storage".into(),
                "@libs/novelStatus".into(),
                "@libs/filterInputs".into(),
                "cheerio".into(),
                "URL".into(),
                "URLSearchParams".into(),
            ],
        }
    }

    fn can_handle_repository(&self, repo_url: Option<&str>, payload: &[u8]) -> bool {
        if repo_url.is_some_and(|u| u.ends_with("plugins.min.json")) {
            return true;
        }
        serde_json::from_slice::<Vec<LnReaderPluginEntry>>(payload).is_ok()
    }

    async fn inspect_package(
        &self,
        bytes: &[u8],
        filename_hint: Option<&str>,
    ) -> Result<PackageInspection, UeeError> {
        let mut warnings = Vec::new();
        let text = std::str::from_utf8(bytes).map_err(|_| {
            UeeError::Validation("LNReader plugin package must be valid UTF-8 JS".into())
        })?;
        let valid = !text.trim().is_empty();
        if !valid {
            warnings.push("Plugin script is empty".into());
        }
        if let Some(hint) = filename_hint {
            if !hint.ends_with(".js") {
                warnings.push(format!("Expected .js extension, got '{hint}'"));
            }
        }
        let digest = Sha256::digest(bytes);
        Ok(PackageInspection {
            ecosystem_id: ECOSYSTEM_ID.into(),
            format: "lnreader-js".into(),
            checksum_sha256: hex::encode(digest),
            entrypoint: filename_hint
                .map(str::to_string)
                .or_else(|| Some("index.js".into())),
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
        let entries: Vec<LnReaderPluginEntry> = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid LNReader plugins.min.json: {e}"))
        })?;
        let sources = entries.into_iter().map(entry_to_descriptor).collect();
        Ok(RepositoryParseResult {
            ecosystem_id: ECOSYSTEM_ID.into(),
            repo_format: "lnreader-plugins-min-json".into(),
            repo_url: repo_url.map(str::to_string),
            sources,
        })
    }

    async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
        let entry: LnReaderPluginEntry = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid LNReader plugin manifest entry: {e}"))
        })?;
        Ok(entry_to_descriptor(entry))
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
            notes: vec![
                "Built-in QuickJS polyfills: @libs/fetch, @libs/storage, cheerio".into(),
            ],
        })
    }

    async fn register_source(&self, descriptor: SourceDescriptor) -> Result<(), UeeError> {
        if descriptor.id.trim().is_empty() {
            return Err(UeeError::Validation("Source id cannot be empty".into()));
        }
        let plugin_id = Self::plugin_id_for_source(&descriptor.id);
        let install_dir = self.data_root.join("lnreader").join(&descriptor.id);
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
        self.record_log(format!("Registered source '{}'", descriptor.id));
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
        self.record_log(format!("Unregistered source '{source_id}'"));
        Ok(())
    }

    async fn initialize_runtime(&self, source_id: &str) -> Result<PluginState, UeeError> {
        let reg = self.get_registered(source_id)?;
        let script = match self
            .fetch_plugin_script(&reg.plugin_id, &reg.descriptor)
            .await
        {
            Ok(s) => s,
            Err(e) => return Err(self.record_error(&e)),
        };

        let inspection = self
            .inspect_package(script.as_bytes(), Some("plugin.js"))
            .await?;
        if !inspection.valid {
            return Err(UeeError::Validation(format!(
                "Invalid LNReader JS package for '{source_id}'"
            )));
        }

        fs::create_dir_all(&reg.install_dir).map_err(|e| {
            UeeError::Internal(format!(
                "Failed creating install dir '{}': {e}",
                reg.install_dir.display()
            ))
        })?;

        let wrapped = wrap_lnreader_plugin(&reg.descriptor.id, &script);
        fs::write(reg.install_dir.join("entry.js"), wrapped).map_err(|e| {
            UeeError::Internal(format!("Failed writing wrapped entry.js: {e}"))
        })?;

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
            "Initialized QuickJS runtime for '{source_id}' (plugin_id='{}', sha256={})",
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
            .invoke(&reg.plugin_id, operation, args)
            .await
        {
            Ok(v) => v,
            Err(e) => return Err(self.record_error(&e)),
        };

        let base_url = reg.descriptor.base_url.as_deref();
        match operation {
            "getPopular" | "getLatestUpdates" | "getLatest" | "search" => {
                normalize_media_list(source_id, base_url, raw)
            }
            "getDetail" | "getDetails" => normalize_media_detail(source_id, base_url, raw),
            "getChapters" => normalize_chapters(source_id, base_url, raw),
            "getNovelContent" | "getContent" => normalize_content(base_url, raw),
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
            .kv_set(&reg.plugin_id, PREFS_KV_KEY, &Value::Object(map), PREFS_QUOTA_BYTES)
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
        self.record_log(format!("Disposed runtime for '{source_id}'"));
        Ok(())
    }
}

fn entry_to_descriptor(entry: LnReaderPluginEntry) -> SourceDescriptor {
    let metadata = serde_json::to_value(&entry).unwrap_or(Value::Null);
    SourceDescriptor {
        id: normalize_plugin_id(Some(ECOSYSTEM_ID), &entry.id),
        ecosystem_id: ECOSYSTEM_ID.into(),
        name: entry.name,
        version: entry.version,
        base_url: Some(entry.site),
        language: Some(entry.lang),
        item_types: vec![ItemType::Novel],
        package_url: Some(entry.url),
        icon_url: entry.icon_url,
        nsfw: false,
        metadata,
    }
}

fn build_plugin_manifest(plugin_id: &str, descriptor: &SourceDescriptor) -> PluginManifest {
    let name = {
        let trimmed = descriptor.name.trim();
        if trimmed.len() < 2 {
            "LNReader Source".to_string()
        } else if trimmed.len() > 64 {
            trimmed[..64].to_string()
        } else {
            trimmed.to_string()
        }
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

const LNREADER_POLYFILLS_JS: &str = include_str!("polyfills.js");

/// Wraps raw LNReader CommonJS plugin code with UEE polyfills and `__miyunaHandler`.
pub fn wrap_lnreader_plugin(source_id: &str, plugin_js: &str) -> String {
    let source_id_json = serde_json::to_string(source_id).unwrap_or_else(|_| "\"unknown\"".into());
    let normalized_js = plugin_js.replace("export default ", "module.exports = ");
    let plugin_code_json = serde_json::to_string(&normalized_js).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"// Auto-generated UEE LNReader wrapper for {source_id_json}
{LNREADER_POLYFILLS_JS}
(function() {{
  const __pluginModule = {{ exports: {{}} }};
  const __pluginFn = new Function("exports", "require", "module", {plugin_code_json});
  __pluginFn(__pluginModule.exports, globalThis.require, __pluginModule);

  let __plugin = (__pluginModule.exports && __pluginModule.exports.default)
    ? __pluginModule.exports.default
    : __pluginModule.exports;
  if (typeof __plugin === "function") {{
    __plugin = new __plugin();
  }}

  function __resolveFilters(provided) {{
    const base = {{}};
    const defs = __plugin && __plugin.filters;
    if (defs && typeof defs === "object") {{
      const keys = Object.keys(defs);
      for (let i = 0; i < keys.length; i++) {{
        const k = keys[i];
        const def = defs[k];
        if (def && typeof def === "object") {{
          base[k] = {{
            value: def.value !== undefined ? def.value : "",
            type: def.type
          }};
        }}
      }}
    }}
    if (provided && typeof provided === "object") {{
      const pKeys = Object.keys(provided);
      for (let i = 0; i < pKeys.length; i++) {{
        const k = pKeys[i];
        const v = provided[k];
        if (v && typeof v === "object" && "value" in v) {{
          base[k] = v;
        }} else {{
          base[k] = {{ value: v }};
        }}
      }}
    }}
    return base;
  }}

  globalThis.__miyunaHandler = {{
    invoke: function(operation, args) {{
      const a = args || {{}};
      switch (operation) {{
        case "getPopular":
          return __plugin.popularNovels(
            a.page || 1,
            Object.assign({{ showLatestNovels: false, filters: __resolveFilters(a.filters) }}, a.options || {{}})
          );
        case "getLatestUpdates":
        case "getLatest":
          return __plugin.popularNovels(
            a.page || 1,
            Object.assign({{ showLatestNovels: true, filters: __resolveFilters(a.filters) }}, a.options || {{}})
          );
        case "search":
          return __plugin.searchNovels(
            a.query || a.searchTerm || "",
            a.page || 1,
            __resolveFilters(a.filters)
          );
        case "getDetail":
        case "getDetails":
        case "getChapters":
          return __plugin.parseNovel(a.novelPath || a.id || a.url || "");
        case "getNovelContent":
        case "getContent":
          return __plugin.parseChapter(a.chapterPath || a.id || a.url || "");
        case "getFilterList":
        case "getFilters":
          return __plugin.filters !== undefined ? __plugin.filters : {{}};
        default:
          throw new Error("Unsupported LNReader operation: " + operation);
      }}
    }}
  }};
}})();
"#
    )
}

fn resolve_url(base_url: Option<&str>, path: &str) -> Option<String> {
    if path.starts_with("http://") || path.starts_with("https://") {
        return Some(path.to_string());
    }
    base_url.map(|base| {
        let base_trimmed = base.trim_end_matches('/');
        let path_trimmed = path.trim_start_matches('/');
        format!("{base_trimmed}/{path_trimmed}")
    })
}

fn normalize_media_list(
    source_id: &str,
    base_url: Option<&str>,
    raw: Value,
) -> Result<Value, UeeError> {
    let items = raw.as_array().ok_or_else(|| {
        UeeError::Internal("Expected array from LNReader popularNovels/searchNovels".into())
    })?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let title = item
            .get("name")
            .or_else(|| item.get("title"))
            .and_then(|v| v.as_str())
            .unwrap_or("Untitled")
            .to_string();
        let path = item
            .get("path")
            .or_else(|| item.get("url"))
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cover = item
            .get("cover")
            .and_then(|v| v.as_str())
            .and_then(|c| resolve_url(base_url, c));
        out.push(Media {
            id: path.clone(),
            source_id: source_id.to_string(),
            title,
            alternative_titles: None,
            cover,
            description: None,
            media_type: MediaType::Novel,
            url: resolve_url(base_url, &path),
            status: None,
            genres: None,
            authors: None,
            metadata: None,
        });
    }
    serde_json::to_value(out).map_err(|e| UeeError::Internal(e.to_string()))
}

fn extract_chapters(
    source_id: &str,
    base_url: Option<&str>,
    media_id: &str,
    raw: &Value,
) -> Option<Vec<Chapter>> {
    raw.get("chapters").and_then(|v| v.as_array()).map(|arr| {
        arr.iter()
            .enumerate()
            .map(|(idx, ch)| {
                let ch_path = ch
                    .get("path")
                    .or_else(|| ch.get("url"))
                    .or_else(|| ch.get("id"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let ch_title = ch
                    .get("name")
                    .or_else(|| ch.get("title"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("Chapter")
                    .to_string();
                let number = ch
                    .get("chapterNumber")
                    .or_else(|| ch.get("number"))
                    .and_then(|x| x.as_f64())
                    .or(Some((idx + 1) as f64));
                let published_at = ch
                    .get("releaseTime")
                    .or_else(|| ch.get("publishedAt"))
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
                Chapter {
                    id: ch_path.clone(),
                    media_id: media_id.to_string(),
                    source_id: source_id.to_string(),
                    title: ch_title,
                    number,
                    volume: None,
                    language: None,
                    url: resolve_url(base_url, &ch_path),
                    published_at,
                    scanlator: None,
                    metadata: None,
                }
            })
            .collect()
    })
}

fn normalize_chapters(
    source_id: &str,
    base_url: Option<&str>,
    raw: Value,
) -> Result<Value, UeeError> {
    let media_id = raw
        .get("path")
        .or_else(|| raw.get("url"))
        .or_else(|| raw.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let chapters = extract_chapters(source_id, base_url, media_id, &raw).unwrap_or_default();
    serde_json::to_value(chapters).map_err(|e| UeeError::Internal(e.to_string()))
}

fn normalize_media_detail(
    source_id: &str,
    base_url: Option<&str>,
    raw: Value,
) -> Result<Value, UeeError> {
    let path = raw
        .get("path")
        .or_else(|| raw.get("url"))
        .or_else(|| raw.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let title = raw
        .get("name")
        .or_else(|| raw.get("title"))
        .and_then(|v| v.as_str())
        .unwrap_or("Untitled")
        .to_string();
    let cover = raw
        .get("cover")
        .and_then(|v| v.as_str())
        .and_then(|c| resolve_url(base_url, c));
    let description = raw
        .get("summary")
        .or_else(|| raw.get("description"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let status = raw
        .get("status")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let authors = raw
        .get("author")
        .and_then(|v| v.as_str())
        .map(|a| vec![a.to_string()]);
    let genres = raw.get("genres").and_then(|v| match v {
        Value::String(s) => Some(
            s.split(',')
                .map(|g| g.trim().to_string())
                .filter(|g| !g.is_empty())
                .collect(),
        ),
        Value::Array(arr) => Some(
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
        ),
        _ => None,
    });

    let chapters = extract_chapters(source_id, base_url, &path, &raw);

    let detail = MediaDetail {
        media: Media {
            id: path.clone(),
            source_id: source_id.to_string(),
            title,
            alternative_titles: None,
            cover,
            description,
            media_type: MediaType::Novel,
            url: resolve_url(base_url, &path),
            status,
            genres,
            authors,
            metadata: None,
        },
        chapters,
        release_year: None,
        rating: None,
        artists: None,
        publishers: None,
        tags: None,
    };
    serde_json::to_value(detail).map_err(|e| UeeError::Internal(e.to_string()))
}

fn normalize_content(base_url: Option<&str>, raw: Value) -> Result<Value, UeeError> {
    let html = match raw {
        Value::String(s) => s,
        Value::Object(ref map) => map
            .get("html")
            .or_else(|| map.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        _ => {
            return Err(UeeError::Internal(
                "Expected string or {html} from LNReader parseChapter".into(),
            ))
        }
    };
    let content = Content::Html(HtmlContent {
        html,
        base_url: base_url.map(str::to_string),
    });
    serde_json::to_value(content).map_err(|e| UeeError::Internal(e.to_string()))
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
            LnReaderPocAdapter::plugin_id_for_source("controlled-novel"),
            "org.lnreader.controlled-novel"
        );
        assert_eq!(
            LnReaderPocAdapter::plugin_id_for_source("org.example.novel"),
            "org.example.novel"
        );
    }

    #[test]
    fn entry_to_descriptor_normalizes_id_to_reverse_domain() {
        let entry = LnReaderPluginEntry {
            id: "meionovel".into(),
            name: "MeioNovel".into(),
            site: "https://meionovel.id".into(),
            lang: "id".into(),
            version: "1.0.0".into(),
            url: "https://example.com/meionovel.js".into(),
            icon_url: None,
        };
        let desc = entry_to_descriptor(entry);
        assert_eq!(desc.id, "org.lnreader.meionovel");
        assert!(is_valid_plugin_id(&desc.id));
    }

    #[tokio::test]
    async fn wrap_lnreader_plugin_runs_async_plugin_with_dayjs_buffer_and_fetch() {
        use axum::{routing::get, Router};
        use tempfile::tempdir;
        use tokio::net::TcpListener;
        use uee_network::NetworkClientManager;
        use uee_permissions::{
            PermissionConstraints, PermissionGrant, PermissionStatus, PermissionStore,
        };

        let app = Router::new().route(
            "/novels",
            get(|| async { r#"{"title":"Meio Novel","slug":"meio-1"}"# }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let permissions = Arc::new(PermissionStore::new());
        let plugin_id = "org.lnreader.async-test";
        permissions.grant(PermissionGrant {
            plugin_id: plugin_id.into(),
            capability: "network.fetch".into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints {
                allow_local_network: true,
                ..Default::default()
            },
        });
        let broker = Arc::new(CapabilityBroker::with_core_providers(
            permissions,
            storage,
            Arc::new(NetworkClientManager::new()),
        ));
        let mgr = RuntimeManager::new(broker);
        mgr.register_runtime(Arc::new(QuickJsRuntime::new()))
            .await
            .unwrap();

        let plugin_js = format!(
            r#"
            const dayjs = require("dayjs");
            export default class AsyncPlugin {{
                async popularNovels(page) {{
                    const resp = await fetch("http://{addr}/novels");
                    const data = await resp.json();
                    const dateTag = dayjs("2025-01-15T00:00:00Z").add(1, "day").format("YYYY-MM-DD");
                    const encoded = Buffer.from(data.slug + ":" + page + ":" + dateTag).toString("base64");
                    const decoded = Buffer.from(encoded, "base64").toString("utf8");
                    return [{{ name: data.title + " (" + decoded + ")", path: data.slug }}];
                }}
            }}
            "#
        );

        let wrapped = wrap_lnreader_plugin("async-test", &plugin_js);
        let plugin_dir = dir.path().join("plugin");
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(plugin_dir.join("entry.js"), wrapped).unwrap();

        let manifest = PluginManifest::parse_json(&format!(
            r#"{{
                "id": "{plugin_id}",
                "name": "Async Test",
                "version": "1.0.0",
                "engines": {{ "miyuna": ">=1.0.0" }},
                "artifact": {{ "type": "quickjs-module", "entry": "entry.js" }}
            }}"#
        ))
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let out = mgr
            .invoke(plugin_id, "getPopular", json!({ "page": 2 }))
            .await
            .unwrap();
        let arr = out.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["name"], "Meio Novel (meio-1:2:2025-01-16)");
        assert_eq!(arr[0]["path"], "meio-1");

        server.abort();
    }

    #[tokio::test]
    async fn wrap_lnreader_plugin_populates_default_filters_on_get_popular() {
        use tempfile::tempdir;
        use uee_network::NetworkClientManager;
        use uee_permissions::PermissionStore;

        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let permissions = Arc::new(PermissionStore::new());
        let plugin_id = "org.lnreader.filters-test";
        let broker = Arc::new(CapabilityBroker::with_core_providers(
            permissions,
            storage,
            Arc::new(NetworkClientManager::new()),
        ));
        let mgr = RuntimeManager::new(broker);
        mgr.register_runtime(Arc::new(QuickJsRuntime::new()))
            .await
            .unwrap();

        let plugin_js = r#"
            export default class FilterPlugin {
                constructor() {
                    this.filters = {
                        sort: { value: "popular", type: "Picker" },
                        genre: { type: "CheckboxGroup" }
                    };
                }
                async popularNovels(page, options) {
                    const sortVal = options && options.filters && options.filters.sort
                        ? options.filters.sort.value
                        : "missing";
                    const genreVal = options && options.filters && options.filters.genre
                        ? options.filters.genre.value
                        : "missing";
                    return [{ name: sortVal + ":" + genreVal + ":" + page, path: "n1" }];
                }
            }
        "#;

        let wrapped = wrap_lnreader_plugin("filters-test", plugin_js);
        let plugin_dir = dir.path().join("plugin");
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(plugin_dir.join("entry.js"), wrapped).unwrap();

        let manifest = PluginManifest::parse_json(&format!(
            r#"{{
                "id": "{plugin_id}",
                "name": "Filters Test",
                "version": "1.0.0",
                "engines": {{ "miyuna": ">=1.0.0" }},
                "artifact": {{ "type": "quickjs-module", "entry": "entry.js" }}
            }}"#
        ))
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let out = mgr
            .invoke(plugin_id, "getPopular", json!({ "page": 1 }))
            .await
            .unwrap();
        let arr = out.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["name"], "popular::1");
    }
}
