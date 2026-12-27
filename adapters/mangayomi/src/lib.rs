//! Compatibility `EcosystemAdapter` (L4) for Mangayomi JS extensions.
//!
//! Supports Mangayomi JavaScript sources (`sourceCodeLanguage = 1`) via
//! `QuickJsRuntime` with `MProvider`, `Client`, `Document`, and `SharedPreferences`
//! polyfills. Dart (`d4rt`, `sourceCodeLanguage = 0`) sources are explicitly rejected
//! as `NOT_SUPPORTED` in pure-Rust mode.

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
    Chapter, Content, ContentPage, HtmlContent, Media, MediaDetail, MediaType, PageContent,
    Subtitle, SubtitleFormat, VideoContent, VideoStream,
};
use uee_core::{
    is_valid_plugin_id, is_valid_semver, normalize_plugin_id, ArtifactType, PluginArtifact,
    PluginEngines, PluginManifest, PluginState, RuntimeTarget, UeeError,
};
use uee_runtime_manager::RuntimeManager;
pub use uee_runtime_quickjs::QuickJsRuntime;
use uee_storage::UeeStorage;

const ECOSYSTEM_ID: &str = "mangayomi";
const PREFS_KV_KEY: &str = "mangayomi:preferences";
const PREFS_QUOTA_BYTES: u64 = 1024 * 1024;
const MANGAYOMI_POLYFILLS_JS: &str = include_str!("polyfills.js");

/// Source code language discriminant in Mangayomi `index.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceCodeLanguage {
    Dart = 0,
    JavaScript = 1,
}

/// Entry in a Mangayomi `index.json` repository index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MangayomiIndexEntry {
    pub id: Value,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub item_type: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_code_url: Option<String>,
    #[serde(default)]
    pub source_code_language: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_nsfw: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pkg_name: Option<String>,
}

fn default_version() -> String {
    "1.0.0".to_string()
}

#[derive(Debug, Clone)]
struct RegisteredSource {
    descriptor: SourceDescriptor,
    plugin_id: String,
    install_dir: PathBuf,
    active: bool,
}

/// `EcosystemAdapter` executing Mangayomi JS extensions inside `QuickJsRuntime`.
pub struct MangayomiAdapter {
    broker: Arc<CapabilityBroker>,
    runtime_manager: Arc<RuntimeManager>,
    storage: Arc<UeeStorage>,
    data_root: PathBuf,
    sources: RwLock<HashMap<String, RegisteredSource>>,
    logs: RwLock<Vec<String>>,
    last_error: RwLock<Option<String>>,
}

impl MangayomiAdapter {
    /// Creates a new Mangayomi adapter backed by the shared UEE broker, runtime manager, and storage.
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

    /// Deterministically maps a Mangayomi `source_id` to a valid reverse-domain UEE `plugin_id`.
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
        format!("org.mangayomi.{slug}")
    }

    /// Returns `true` if `descriptor` represents a Dart (`d4rt`) source (`sourceCodeLanguage == 0`).
    pub fn is_dart_source(descriptor: &SourceDescriptor) -> bool {
        descriptor
            .metadata
            .get("sourceCodeLanguage")
            .and_then(|v| v.as_u64())
            == Some(SourceCodeLanguage::Dart as u64)
            || descriptor
                .package_url
                .as_deref()
                .is_some_and(|u| u.ends_with(".dart"))
    }

    fn ensure_js_supported(descriptor: &SourceDescriptor) -> Result<(), UeeError> {
        if Self::is_dart_source(descriptor) {
            return Err(UeeError::Validation(format!(
                "NOT_SUPPORTED: Mangayomi Dart (d4rt) source '{}' (sourceCodeLanguage=0) is not supported in pure-Rust mode without a Dart host",
                descriptor.id
            )));
        }
        Ok(())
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

    async fn fetch_source_script(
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
                "Failed downloading Mangayomi script from '{url}': HTTP {status}"
            )));
        }
        resp.get("body")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| UeeError::Internal("Empty body in Mangayomi script response".into()))
    }
}

#[async_trait]
impl EcosystemAdapter for MangayomiAdapter {
    fn ecosystem_info(&self) -> EcosystemInfo {
        EcosystemInfo {
            ecosystem_id: ECOSYSTEM_ID.into(),
            display_name: "Mangayomi".into(),
            item_types: vec![ItemType::Anime, ItemType::Manga, ItemType::Novel],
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
                "Client".into(),
                "Document".into(),
                "SharedPreferences".into(),
            ],
        }
    }

    fn can_handle_repository(&self, repo_url: Option<&str>, payload: &[u8]) -> bool {
        if let Ok(entries) = serde_json::from_slice::<Vec<MangayomiIndexEntry>>(payload) {
            if entries
                .iter()
                .any(|e| e.source_code_language.is_some() || e.source_code_url.is_some())
            {
                return true;
            }
        }
        repo_url.is_some_and(|u| u.ends_with("index.json") && u.contains("mangayomi"))
    }

    async fn inspect_package(
        &self,
        bytes: &[u8],
        filename_hint: Option<&str>,
    ) -> Result<PackageInspection, UeeError> {
        let mut warnings = Vec::new();
        let text = std::str::from_utf8(bytes).map_err(|_| {
            UeeError::Validation("Mangayomi source package must be valid UTF-8".into())
        })?;
        let is_dart = filename_hint.is_some_and(|h| h.ends_with(".dart"));
        let mut valid = !text.trim().is_empty();
        if !valid {
            warnings.push("Source script is empty".into());
        }
        if is_dart {
            valid = false;
            warnings.push(
                "NOT_SUPPORTED: Dart (d4rt) Mangayomi sources are not supported in pure-Rust mode"
                    .into(),
            );
        } else if let Some(hint) = filename_hint {
            if !hint.ends_with(".js") {
                warnings.push(format!("Expected .js extension, got '{hint}'"));
            }
        }
        let digest = Sha256::digest(bytes);
        Ok(PackageInspection {
            ecosystem_id: ECOSYSTEM_ID.into(),
            format: if is_dart {
                "mangayomi-dart"
            } else {
                "mangayomi-js"
            }
            .into(),
            checksum_sha256: hex::encode(digest),
            entrypoint: filename_hint
                .map(str::to_string)
                .or_else(|| Some("source.js".into())),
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
        let entries: Vec<MangayomiIndexEntry> = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid Mangayomi index.json: {e}"))
        })?;
        let sources = entries.into_iter().map(entry_to_descriptor).collect();
        Ok(RepositoryParseResult {
            ecosystem_id: ECOSYSTEM_ID.into(),
            repo_format: "mangayomi-index-json".into(),
            repo_url: repo_url.map(str::to_string),
            sources,
        })
    }

    async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
        let entry: MangayomiIndexEntry = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid Mangayomi manifest entry: {e}"))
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
        descriptor: &SourceDescriptor,
    ) -> Result<DependencyPlan, UeeError> {
        if Self::is_dart_source(descriptor) {
            return Ok(DependencyPlan {
                required_artifacts: Vec::new(),
                satisfied: false,
                notes: vec![
                    "NOT_SUPPORTED: Dart (d4rt) Mangayomi sources require a Dart host runtime"
                        .into(),
                ],
            });
        }
        Ok(DependencyPlan {
            required_artifacts: Vec::new(),
            satisfied: true,
            notes: vec![
                "Built-in QuickJS polyfills: MProvider, Client, Document, SharedPreferences".into(),
            ],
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
        self.record_log(format!("Registered Mangayomi source '{}'", descriptor.id));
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
        self.record_log(format!("Unregistered Mangayomi source '{source_id}'"));
        Ok(())
    }

    async fn initialize_runtime(&self, source_id: &str) -> Result<PluginState, UeeError> {
        let reg = self.get_registered(source_id)?;
        Self::ensure_js_supported(&reg.descriptor)?;

        let script = match self
            .fetch_source_script(&reg.plugin_id, &reg.descriptor)
            .await
        {
            Ok(s) => s,
            Err(e) => return Err(self.record_error(&e)),
        };

        let inspection = self
            .inspect_package(script.as_bytes(), Some("source.js"))
            .await?;
        if !inspection.valid {
            return Err(UeeError::Validation(format!(
                "Invalid Mangayomi JS package for '{source_id}'"
            )));
        }

        fs::create_dir_all(&reg.install_dir).map_err(|e| {
            UeeError::Internal(format!(
                "Failed creating install dir '{}': {e}",
                reg.install_dir.display()
            ))
        })?;

        let wrapped = wrap_mangayomi_source(&reg.descriptor, &script);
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
            "Initialized QuickJS runtime for Mangayomi '{source_id}' (plugin_id='{}', sha256={})",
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
        Self::ensure_js_supported(&reg.descriptor)?;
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
            Ok(v) => v,
            Err(e) => return Err(self.record_error(&e)),
        };

        let base_url = reg.descriptor.base_url.as_deref();
        let media_type = default_media_type(&reg.descriptor.item_types);
        match operation {
            "getPopular" | "getLatestUpdates" | "getLatest" | "search" => {
                normalize_media_list(source_id, base_url, media_type, raw)
            }
            "getDetail" | "getDetails" => {
                let id_hint = args
                    .get("url")
                    .or_else(|| args.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                normalize_media_detail(source_id, base_url, media_type, id_hint, raw)
            }
            "getChapters" => {
                let media_id = args
                    .get("url")
                    .or_else(|| args.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                normalize_chapters(source_id, base_url, media_id, raw)
            }
            "getPageList" => normalize_pages(raw),
            "getVideoList" => normalize_videos(raw),
            "getNovelContent" => normalize_html_content(base_url, raw),
            "getContent" => match media_type {
                MediaType::Anime => normalize_videos(raw),
                MediaType::Novel => normalize_html_content(base_url, raw),
                _ => normalize_pages(raw),
            },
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
        self.record_log(format!("Disposed Mangayomi runtime for '{source_id}'"));
        Ok(())
    }
}

fn entry_to_descriptor(entry: MangayomiIndexEntry) -> SourceDescriptor {
    let raw_id = match &entry.id {
        Value::String(s) if !s.trim().is_empty() => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => entry.name.clone(),
    };
    let id = normalize_plugin_id(Some(ECOSYSTEM_ID), &raw_id);
    let item_types = match entry.item_type {
        Some(0) => vec![ItemType::Manga],
        Some(1) => vec![ItemType::Anime],
        Some(2) => vec![ItemType::Novel],
        _ => vec![ItemType::Manga, ItemType::Anime, ItemType::Novel],
    };
    let metadata = serde_json::to_value(&entry).unwrap_or(Value::Null);
    SourceDescriptor {
        id,
        ecosystem_id: ECOSYSTEM_ID.into(),
        name: entry.name,
        version: entry.version,
        base_url: entry.base_url,
        language: entry.lang,
        item_types,
        package_url: entry.source_code_url,
        icon_url: entry.icon_url,
        nsfw: entry.is_nsfw.unwrap_or(false),
        metadata,
    }
}

fn build_plugin_manifest(plugin_id: &str, descriptor: &SourceDescriptor) -> PluginManifest {
    let trimmed = descriptor.name.trim();
    let name = if trimmed.len() < 2 {
        "Mangayomi Source".to_string()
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

/// Wraps raw Mangayomi JavaScript source code with UEE polyfills and `__miyunaHandler`.
pub fn wrap_mangayomi_plugin(plugin_id: &str, raw_js: &str) -> String {
    let descriptor = SourceDescriptor {
        id: plugin_id.to_string(),
        ecosystem_id: ECOSYSTEM_ID.into(),
        name: plugin_id.to_string(),
        version: "1.0.0".into(),
        base_url: None,
        language: None,
        item_types: vec![ItemType::Manga],
        package_url: None,
        icon_url: None,
        nsfw: false,
        metadata: Value::Null,
    };
    wrap_mangayomi_source(&descriptor, raw_js)
}

/// Wraps a Mangayomi source descriptor and script with UEE polyfills and `__miyunaHandler`.
pub fn wrap_mangayomi_source(descriptor: &SourceDescriptor, script: &str) -> String {
    let source_json = serde_json::to_string(&json!({
        "id": descriptor.id,
        "name": descriptor.name,
        "baseUrl": descriptor.base_url,
        "lang": descriptor.language,
        "version": descriptor.version,
        "itemType": descriptor.metadata.get("itemType").cloned().unwrap_or(Value::Null),
    }))
    .unwrap_or_else(|_| "{}".into());

    let item_type_str = match default_media_type(&descriptor.item_types) {
        MediaType::Anime => "anime",
        MediaType::Novel => "novel",
        _ => "manga",
    };

    format!(
        r#"// Auto-generated UEE Mangayomi wrapper
globalThis.__mangayomiSource = {source_json};
{MANGAYOMI_POLYFILLS_JS}
{script}

(function() {{
  const __ext = (typeof extention !== "undefined")
    ? extention
    : (typeof DefaultExtension === "function" ? new DefaultExtension() : null);

  if (!__ext) {{
    throw new Error("Mangayomi JS source must define DefaultExtension extending MProvider");
  }}
  if (!__ext.source) {{
    __ext.source = globalThis.__mangayomiSource;
  }}

  globalThis.__miyunaHandler = {{
    invoke: function(operation, args) {{
      const a = args || {{}};
      const targetUrl = a.url || a.link || a.chapterPath || a.id || "";
      switch (operation) {{
        case "getPopular":
          return __ext.getPopular(a.page || 1);
        case "getLatestUpdates":
        case "getLatest":
          return __ext.getLatestUpdates(a.page || 1);
        case "search":
          return __ext.search(
            a.query || a.searchTerm || "",
            a.page || 1,
            (Array.isArray(a.filters) && a.filters.length > 0)
              ? a.filters
              : (typeof __ext.getFilterList === "function" ? (__ext.getFilterList() || []) : [])
          );
        case "getDetail":
        case "getDetails":
        case "getChapters":
          return __ext.getDetail(targetUrl);
        case "getPageList":
          return __ext.getPageList(targetUrl);
        case "getVideoList":
          return __ext.getVideoList(targetUrl);
        case "getNovelContent":
          if (typeof __ext.getHtmlContent === "function") {{
            return __ext.getHtmlContent(a.title || "", targetUrl);
          }}
          return __ext.getPageList(targetUrl);
        case "getContent":
          if ("{item_type_str}" === "anime") {{
            return __ext.getVideoList(targetUrl);
          }}
          if ("{item_type_str}" === "novel" && typeof __ext.getHtmlContent === "function") {{
            return __ext.getHtmlContent(a.title || "", targetUrl);
          }}
          return __ext.getPageList(targetUrl);
        case "getFilterList":
        case "getFilters":
          return __ext.getFilterList();
        default:
          throw new Error("Unsupported Mangayomi operation: " + operation);
      }}
    }}
  }};
}})();
"#
    )
}

fn default_media_type(item_types: &[ItemType]) -> MediaType {
    if item_types.contains(&ItemType::Anime) && !item_types.contains(&ItemType::Manga) {
        MediaType::Anime
    } else if item_types.contains(&ItemType::Novel) && !item_types.contains(&ItemType::Manga) {
        MediaType::Novel
    } else {
        MediaType::Manga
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

fn extract_headers(val: &Value) -> Option<HashMap<String, String>> {
    val.get("headers").and_then(|h| h.as_object()).map(|map| {
        map.iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
            .collect()
    })
}

fn normalize_media_list(
    source_id: &str,
    base_url: Option<&str>,
    media_type: MediaType,
    raw: Value,
) -> Result<Value, UeeError> {
    let items = raw
        .get("list")
        .and_then(|v| v.as_array())
        .or_else(|| raw.as_array())
        .ok_or_else(|| {
            UeeError::Internal("Expected {list} or array from Mangayomi MProvider".into())
        })?;
    let out: Vec<Media> = items
        .iter()
        .map(|item| {
            let title = str_field(item, &["name", "title"])
                .unwrap_or("Untitled")
                .to_string();
            let link = str_field(item, &["link", "url", "id"]).unwrap_or("");
            let cover = str_field(item, &["imageUrl", "cover", "image"])
                .and_then(|c| resolve_url(base_url, c).or_else(|| Some(c.to_string())));
            Media {
                id: link.to_string(),
                source_id: source_id.to_string(),
                title,
                alternative_titles: None,
                cover,
                description: str_field(item, &["description", "summary"]).map(str::to_string),
                media_type,
                url: resolve_url(base_url, link),
                status: None,
                genres: None,
                authors: None,
                metadata: None,
            }
        })
        .collect();
    serde_json::to_value(out).map_err(|e| UeeError::Internal(e.to_string()))
}

fn extract_chapters(
    source_id: &str,
    base_url: Option<&str>,
    media_id: &str,
    raw: &Value,
) -> Option<Vec<Chapter>> {
    raw.get("chapters")
        .or_else(|| raw.get("episodes"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .enumerate()
                .map(|(idx, ch)| {
                    let link = str_field(ch, &["url", "link", "id"]).unwrap_or("");
                    let title = str_field(ch, &["name", "title"])
                        .unwrap_or("Chapter")
                        .to_string();
                    let number = ch
                        .get("chapterNumber")
                        .or_else(|| ch.get("number"))
                        .and_then(|x| x.as_f64())
                        .or(Some((idx + 1) as f64));
                    Chapter {
                        id: link.to_string(),
                        media_id: media_id.to_string(),
                        source_id: source_id.to_string(),
                        title,
                        number,
                        volume: None,
                        language: None,
                        url: resolve_url(base_url, link),
                        published_at: str_field(ch, &["dateUpload", "publishedAt"])
                            .map(str::to_string),
                        scanlator: str_field(ch, &["scanlator"]).map(str::to_string),
                        metadata: None,
                    }
                })
                .collect()
        })
}

fn normalize_chapters(
    source_id: &str,
    base_url: Option<&str>,
    media_id: &str,
    raw: Value,
) -> Result<Value, UeeError> {
    let chapters = extract_chapters(source_id, base_url, media_id, &raw).unwrap_or_default();
    serde_json::to_value(chapters).map_err(|e| UeeError::Internal(e.to_string()))
}

fn normalize_media_detail(
    source_id: &str,
    base_url: Option<&str>,
    media_type: MediaType,
    id_hint: &str,
    raw: Value,
) -> Result<Value, UeeError> {
    let id = str_field(&raw, &["link", "url", "id"])
        .unwrap_or(id_hint)
        .to_string();
    let title = str_field(&raw, &["name", "title"])
        .unwrap_or("Untitled")
        .to_string();
    let cover = str_field(&raw, &["imageUrl", "cover", "image"])
        .and_then(|c| resolve_url(base_url, c).or_else(|| Some(c.to_string())));
    let description = str_field(&raw, &["description", "summary"]).map(str::to_string);
    let authors = str_field(&raw, &["author"]).map(|a| vec![a.to_string()]);
    let artists = str_field(&raw, &["artist"]).map(|a| vec![a.to_string()]);
    let genres = raw
        .get("genre")
        .or_else(|| raw.get("genres"))
        .and_then(|v| match v {
            Value::Array(arr) => Some(
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect(),
            ),
            Value::String(s) => Some(
                s.split(',')
                    .map(|g| g.trim().to_string())
                    .filter(|g| !g.is_empty())
                    .collect(),
            ),
            _ => None,
        });
    let status = raw.get("status").and_then(|v| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => match n.as_u64() {
            Some(0) => Some("Ongoing".into()),
            Some(1) => Some("Completed".into()),
            Some(2) => Some("Canceled".into()),
            Some(3) => Some("On Hiatus".into()),
            _ => Some("Unknown".into()),
        },
        _ => None,
    });
    let chapters = extract_chapters(source_id, base_url, &id, &raw);

    let detail = MediaDetail {
        media: Media {
            id: id.clone(),
            source_id: source_id.to_string(),
            title,
            alternative_titles: None,
            cover,
            description,
            media_type,
            url: resolve_url(base_url, &id),
            status,
            genres,
            authors,
            metadata: None,
        },
        chapters,
        release_year: None,
        rating: None,
        artists,
        publishers: None,
        tags: None,
    };
    serde_json::to_value(detail).map_err(|e| UeeError::Internal(e.to_string()))
}

fn normalize_pages(raw: Value) -> Result<Value, UeeError> {
    let arr = raw
        .as_array()
        .ok_or_else(|| UeeError::Internal("Expected array from Mangayomi getPageList".into()))?;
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
            Value::Object(_) => str_field(item, &["url", "imageUrl"]).map(|u| ContentPage {
                index: idx as u32,
                url: u.to_string(),
                headers: extract_headers(item),
                metadata: None,
            }),
            _ => None,
        })
        .collect();
    serde_json::to_value(Content::Pages(PageContent { pages }))
        .map_err(|e| UeeError::Internal(e.to_string()))
}

fn normalize_videos(raw: Value) -> Result<Value, UeeError> {
    let arr = raw
        .as_array()
        .ok_or_else(|| UeeError::Internal("Expected array from Mangayomi getVideoList".into()))?;
    let mut streams = Vec::new();
    let mut subtitles = Vec::new();

    for (idx, item) in arr.iter().enumerate() {
        if let Some(url) = str_field(item, &["url", "originalUrl"]) {
            streams.push(VideoStream {
                id: str_field(item, &["quality"])
                    .unwrap_or(&format!("stream-{idx}"))
                    .to_string(),
                url: url.to_string(),
                quality: str_field(item, &["quality"]).map(str::to_string),
                format: None,
                mime_type: None,
                headers: extract_headers(item),
                is_default: Some(idx == 0),
            });
        }
        if let Some(subs) = item.get("subtitles").and_then(|v| v.as_array()) {
            for s in subs {
                if let Some(url) = str_field(s, &["file", "url"]) {
                    subtitles.push(Subtitle {
                        language: str_field(s, &["label", "language", "lang"])
                            .unwrap_or("und")
                            .to_string(),
                        url: url.to_string(),
                        format: str_field(s, &["format"]).map(|f| match f {
                            "srt" => SubtitleFormat::Srt,
                            "vtt" => SubtitleFormat::Vtt,
                            "ass" => SubtitleFormat::Ass,
                            _ => SubtitleFormat::Other,
                        }),
                        label: str_field(s, &["label"]).map(str::to_string),
                    });
                }
            }
        }
    }

    serde_json::to_value(Content::Video(VideoContent {
        streams,
        subtitles: if subtitles.is_empty() {
            None
        } else {
            Some(subtitles)
        },
    }))
    .map_err(|e| UeeError::Internal(e.to_string()))
}

fn normalize_html_content(base_url: Option<&str>, raw: Value) -> Result<Value, UeeError> {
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
                "Expected string or {html} from Mangayomi getHtmlContent".into(),
            ))
        }
    };
    serde_json::to_value(Content::Html(HtmlContent {
        html,
        base_url: base_url.map(str::to_string),
    }))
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
            MangayomiAdapter::plugin_id_for_source("12345"),
            "org.mangayomi.12345"
        );
        assert_eq!(
            MangayomiAdapter::plugin_id_for_source("org.mangayomi.custom"),
            "org.mangayomi.custom"
        );
    }

    #[test]
    fn dart_source_detection_flags_source_code_language_zero() {
        let dart_entry: MangayomiIndexEntry = serde_json::from_str(
            r#"{
                "id": 99,
                "name": "DartSource",
                "baseUrl": "https://example.com",
                "lang": "en",
                "version": "1.0.0",
                "itemType": 0,
                "sourceCodeUrl": "https://example.com/dart_source.dart",
                "sourceCodeLanguage": 0
            }"#,
        )
        .unwrap();
        let desc = entry_to_descriptor(dart_entry);
        assert_eq!(desc.id, "org.mangayomi.99");
        assert!(is_valid_plugin_id(&desc.id));
        assert!(MangayomiAdapter::is_dart_source(&desc));
        assert!(MangayomiAdapter::ensure_js_supported(&desc)
            .unwrap_err()
            .to_string()
            .contains("NOT_SUPPORTED"));
    }
}
