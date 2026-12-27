//! Compatibility `EcosystemAdapter` (L4) for Shosetsu Lua 5.4 extensions.
//!
//! Bridges `uee-adapter-api`, `uee-runtime-lua`, `uee-runtime-manager`,
//! `uee-broker`, `uee-network`, `uee-storage`, and `uee-cap-source`.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use uee_adapter_api::{
    is_supported_source_operation, AdapterDiagnostics, AdapterError, CompatibilityLevel,
    DependencyArtifact, DependencyPlan, EcosystemAdapter, EcosystemInfo, ExecutionModel, ItemType,
    PackageInspection, PreferenceEntry, RepositoryParseResult, RuntimeRequirement,
    SourceDescriptor,
};
use uee_broker::CapabilityBroker;
use uee_cap_source::{
    Chapter, Content, HtmlContent, Media, MediaDetail, MediaType, TextContent, TextFormat,
};
use uee_core::{
    is_valid_plugin_id, is_valid_semver, ArtifactType, PluginArtifact, PluginEngines,
    PluginManifest, PluginState, UeeError,
};
use uee_runtime_manager::RuntimeManager;
pub use uee_runtime_lua::LuaRuntime;
use uee_storage::UeeStorage;

const ECOSYSTEM_ID: &str = "shosetsu";
const PREFS_KV_KEY: &str = "shosetsu:preferences";
const PREFS_QUOTA_BYTES: u64 = 1024 * 1024;
const SHOSETSU_WRAPPER_LUA: &str = include_str!("shosetsu_wrapper.lua");

/// Library entry in a Shosetsu `index.json` repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShosetsuLibraryEntry {
    pub name: String,
    #[serde(default, alias = "ver")]
    pub version: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, alias = "md5")]
    pub hash: Option<String>,
}

/// Style entry in a Shosetsu `index.json` repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShosetsuStyleEntry {
    pub name: String,
    #[serde(default, alias = "ver")]
    pub version: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, alias = "md5")]
    pub hash: Option<String>,
}

/// Script entry in a Shosetsu `index.json` repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShosetsuScriptEntry {
    pub id: Value,
    pub name: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub lang: String,
    #[serde(default = "default_version")]
    pub ver: String,
    #[serde(default, rename = "imageURL", alias = "imageUrl")]
    pub image_url: Option<String>,
    #[serde(default, rename = "type")]
    pub script_type: Option<String>,
    #[serde(default)]
    pub md5: Option<String>,
    #[serde(default)]
    pub lib_version: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, rename = "baseURL", alias = "baseUrl")]
    pub base_url: Option<String>,
}

fn default_version() -> String {
    "1.0.0".to_string()
}

/// Top-level Shosetsu `index.json` repository schema.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShosetsuRepoIndex {
    #[serde(default)]
    pub libraries: Vec<ShosetsuLibraryEntry>,
    #[serde(default)]
    pub scripts: Vec<ShosetsuScriptEntry>,
    #[serde(default)]
    pub styles: Vec<ShosetsuStyleEntry>,
}

#[derive(Debug, Clone)]
struct RegisteredSource {
    descriptor: SourceDescriptor,
    plugin_id: String,
    install_dir: PathBuf,
    active: bool,
}

/// `EcosystemAdapter` executing Shosetsu Lua 5.4 extensions inside `LuaRuntime`.
pub struct ShosetsuAdapter {
    broker: Arc<CapabilityBroker>,
    runtime_manager: Arc<RuntimeManager>,
    storage: Arc<UeeStorage>,
    data_root: PathBuf,
    sources: RwLock<HashMap<String, RegisteredSource>>,
    logs: RwLock<Vec<String>>,
    last_error: RwLock<Option<String>>,
}

impl ShosetsuAdapter {
    /// Creates a new Shosetsu adapter backed by the shared UEE broker, runtime manager, and storage.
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

    /// Deterministically maps a Shosetsu `source_id` to a valid reverse-domain UEE `plugin_id`.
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
        format!("org.shosetsu.{slug}")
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

    async fn fetch_text_via_broker(&self, plugin_id: &str, url: &str) -> Result<String, UeeError> {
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
                "Failed fetching '{url}': HTTP {status}"
            )));
        }
        resp.get("body")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| UeeError::Internal(format!("Empty body fetching '{url}'")))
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
        self.fetch_text_via_broker(plugin_id, url).await
    }

    async fn fetch_library_source(
        &self,
        plugin_id: &str,
        descriptor: &SourceDescriptor,
        lib_name: &str,
    ) -> Result<String, UeeError> {
        if let Some(inline) = descriptor
            .metadata
            .get("libs")
            .and_then(|v| v.get(lib_name))
            .and_then(|v| v.as_str())
        {
            return Ok(inline.to_string());
        }
        let url = resolve_library_url(descriptor, lib_name).ok_or_else(|| {
            UeeError::Validation(format!(
                "Cannot resolve library '{lib_name}' for source '{}': missing repoRoot",
                descriptor.id
            ))
        })?;
        self.fetch_text_via_broker(plugin_id, &url).await
    }
}

#[async_trait]
impl EcosystemAdapter for ShosetsuAdapter {
    fn ecosystem_info(&self) -> EcosystemInfo {
        EcosystemInfo {
            ecosystem_id: ECOSYSTEM_ID.into(),
            display_name: "Shosetsu".into(),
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
        ExecutionModel::LuaScript {
            runtime: "mlua-lua54".into(),
            requires_stdlib: true,
        }
    }

    fn can_handle_repository(&self, repo_url: Option<&str>, payload: &[u8]) -> bool {
        if let Ok(idx) = serde_json::from_slice::<ShosetsuRepoIndex>(payload) {
            if !idx.scripts.is_empty() || !idx.libraries.is_empty() {
                return true;
            }
        }
        repo_url.is_some_and(|u| u.ends_with("index.json"))
            && serde_json::from_slice::<Value>(payload)
                .ok()
                .and_then(|v| v.get("scripts").cloned())
                .is_some()
    }

    async fn inspect_package(
        &self,
        bytes: &[u8],
        filename_hint: Option<&str>,
    ) -> Result<PackageInspection, UeeError> {
        let mut warnings = Vec::new();
        let text = std::str::from_utf8(bytes).map_err(|_| {
            UeeError::Validation("Shosetsu package must be valid UTF-8 text".into())
        })?;
        let digest = hex::encode(Sha256::digest(bytes));

        if filename_hint.is_some_and(|h| h.ends_with(".lua.meta.json")) {
            let meta: Value = serde_json::from_str(text).map_err(|e| {
                UeeError::Validation(format!("Invalid Shosetsu .lua.meta.json sidecar: {e}"))
            })?;
            let has_repo = meta.get("repo").and_then(|v| v.as_str()).is_some();
            if !has_repo {
                warnings.push("Sidecar .lua.meta.json is missing 'repo' field".into());
            }
            return Ok(PackageInspection {
                ecosystem_id: ECOSYSTEM_ID.into(),
                format: "shosetsu-lua-meta".into(),
                checksum_sha256: digest,
                entrypoint: filename_hint.map(str::to_string),
                embedded_assets: Vec::new(),
                valid: meta.is_object(),
                warnings,
            });
        }

        let valid = !text.trim().is_empty();
        if !valid {
            warnings.push("Lua script is empty".into());
        }
        if let Some(hint) = filename_hint {
            if !hint.ends_with(".lua") {
                warnings.push(format!("Expected .lua extension, got '{hint}'"));
            }
        }
        if valid && !text.contains("return") {
            warnings.push("Lua script does not appear to return a Shosetsu source table".into());
        }

        Ok(PackageInspection {
            ecosystem_id: ECOSYSTEM_ID.into(),
            format: "shosetsu-lua".into(),
            checksum_sha256: digest,
            entrypoint: filename_hint
                .map(str::to_string)
                .or_else(|| Some("source.lua".into())),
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
        let index: ShosetsuRepoIndex = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid Shosetsu index.json: {e}"))
        })?;
        let repo_root = repo_url.map(derive_repo_root);
        let libs_json = serde_json::to_value(&index.libraries).unwrap_or(Value::Null);
        let styles_json = serde_json::to_value(&index.styles).unwrap_or(Value::Null);

        let sources = index
            .scripts
            .into_iter()
            .filter(|entry| {
                entry
                    .script_type
                    .as_deref()
                    .is_none_or(|t| t == "LuaScript")
                    && !entry.file_name.trim().is_empty()
                    && !entry.lang.trim().is_empty()
            })
            .map(|entry| {
                script_to_descriptor(
                    entry,
                    repo_root.as_deref(),
                    libs_json.clone(),
                    styles_json.clone(),
                )
            })
            .collect();

        Ok(RepositoryParseResult {
            ecosystem_id: ECOSYSTEM_ID.into(),
            repo_format: "shosetsu-index-json".into(),
            repo_url: repo_url.map(str::to_string),
            sources,
        })
    }

    async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
        let entry: ShosetsuScriptEntry = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid Shosetsu script manifest entry: {e}"))
        })?;
        Ok(script_to_descriptor(entry, None, Value::Null, Value::Null))
    }

    fn runtime_requirements(&self) -> Vec<RuntimeRequirement> {
        vec![RuntimeRequirement {
            runtime_id: "lua".into(),
            min_version: Some("5.4".into()),
            optional: false,
        }]
    }

    async fn resolve_dependencies(
        &self,
        descriptor: &SourceDescriptor,
    ) -> Result<DependencyPlan, UeeError> {
        let mut required_names = BTreeSet::new();
        if let Some(script) = descriptor.metadata.get("script").and_then(|v| v.as_str()) {
            for name in extract_lua_requires(script) {
                required_names.insert(name);
            }
        }
        if let Some(arr) = descriptor
            .metadata
            .get("requires")
            .and_then(|v| v.as_array())
        {
            for item in arr {
                if let Some(name) = item.as_str() {
                    required_names.insert(name.to_string());
                }
            }
        }

        let index_libs: HashMap<String, ShosetsuLibraryEntry> = descriptor
            .metadata
            .get("libraries")
            .and_then(|v| serde_json::from_value::<Vec<ShosetsuLibraryEntry>>(v.clone()).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|lib| (lib.name.clone(), lib))
            .collect();

        // If no explicit Require() calls were statically known, include declared repo libraries as optional/available hints.
        let mut required_artifacts = Vec::new();
        for name in &required_names {
            let lib_entry = index_libs.get(name);
            let url = lib_entry
                .and_then(|l| l.url.clone())
                .filter(|u| !u.trim().is_empty())
                .or_else(|| resolve_library_url(descriptor, name));
            required_artifacts.push(DependencyArtifact {
                name: name.clone(),
                version_req: lib_entry.and_then(|l| l.version.clone()),
                url,
                checksum_sha256: lib_entry.and_then(|l| l.hash.clone()),
                required: true,
            });
        }

        let satisfied = required_artifacts.iter().all(|art| {
            art.url.is_some()
                || descriptor
                    .metadata
                    .get("libs")
                    .and_then(|v| v.get(&art.name))
                    .is_some()
        });

        let mut notes = vec![
            "Shosetsu Require(name) resolves from <repoRoot>/lib/<name>.lua into isolated lib/"
                .into(),
        ];
        if required_artifacts.is_empty() && !index_libs.is_empty() {
            notes.push(format!(
                "Repository index declares {} shared library(ies); exact Require() deps resolve at runtime initialization",
                index_libs.len()
            ));
        }

        Ok(DependencyPlan {
            required_artifacts,
            satisfied,
            notes,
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
        self.record_log(format!("Registered Shosetsu source '{}'", descriptor.id));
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
        self.record_log(format!("Unregistered Shosetsu source '{source_id}'"));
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
            .inspect_package(script.as_bytes(), Some("source.lua"))
            .await?;
        if !inspection.valid {
            return Err(UeeError::Validation(format!(
                "Invalid Shosetsu Lua package for '{source_id}'"
            )));
        }

        let lib_dir = reg.install_dir.join("lib");
        fs::create_dir_all(&lib_dir).map_err(|e| {
            UeeError::Internal(format!(
                "Failed creating install dir '{}': {e}",
                lib_dir.display()
            ))
        })?;

        // Resolve and fetch all Require("name") libraries transitively into isolated lib/.
        let mut queue: VecDeque<String> = extract_lua_requires(&script).into_iter().collect();
        let mut visited = BTreeSet::new();
        while let Some(lib_name) = queue.pop_front() {
            if !visited.insert(lib_name.clone()) {
                continue;
            }
            let lib_src = match self
                .fetch_library_source(&reg.plugin_id, &reg.descriptor, &lib_name)
                .await
            {
                Ok(s) => s,
                Err(e) => return Err(self.record_error(&e)),
            };
            for nested in extract_lua_requires(&lib_src) {
                if !visited.contains(&nested) {
                    queue.push_back(nested);
                }
            }
            let target_path = lib_dir.join(format!("{lib_name}.lua"));
            if let Some(parent) = target_path.parent() {
                fs::create_dir_all(parent).map_err(|e| {
                    UeeError::Internal(format!("Failed creating lib subdir: {e}"))
                })?;
            }
            fs::write(&target_path, lib_src).map_err(|e| {
                UeeError::Internal(format!(
                    "Failed writing library '{}': {e}",
                    target_path.display()
                ))
            })?;
        }

        // Write Shosetsu .lua.meta.json sidecar for format parity.
        let sidecar = json!({
            "repo": reg.descriptor.metadata.get("repoRoot").cloned().unwrap_or(Value::Null),
            "lang": reg.descriptor.language,
        });
        fs::write(
            reg.install_dir.join(format!("{}.lua.meta.json", reg.descriptor.id)),
            serde_json::to_string_pretty(&sidecar).unwrap_or_else(|_| "{}".into()),
        )
        .map_err(|e| UeeError::Internal(format!("Failed writing .lua.meta.json: {e}")))?;

        // Write wrapped entry.lua for LuaRuntime.
        let wrapped = wrap_shosetsu_plugin(&reg.descriptor.id, &script);
        fs::write(reg.install_dir.join("entry.lua"), wrapped).map_err(|e| {
            UeeError::Internal(format!("Failed writing wrapped entry.lua: {e}"))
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
            "Initialized LuaRuntime for '{source_id}' (plugin_id='{}', sha256={}, libs={})",
            reg.plugin_id,
            inspection.checksum_sha256,
            visited.len()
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

fn derive_repo_root(repo_url: &str) -> String {
    let trimmed = repo_url.trim_end_matches('/');
    trimmed
        .strip_suffix("/index.json")
        .or_else(|| trimmed.strip_suffix("index.json"))
        .unwrap_or(trimmed)
        .trim_end_matches('/')
        .to_string()
}

fn id_to_string(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn script_to_descriptor(
    entry: ShosetsuScriptEntry,
    repo_root: Option<&str>,
    libraries: Value,
    styles: Value,
) -> SourceDescriptor {
    let id = id_to_string(&entry.id);
    let package_url = entry
        .url
        .clone()
        .filter(|u| !u.trim().is_empty())
        .or_else(|| {
            repo_root.map(|root| format!("{root}/src/{}/{}.lua", entry.lang, entry.file_name))
        });

    let mut metadata = Map::new();
    metadata.insert("fileName".into(), Value::String(entry.file_name));
    metadata.insert("lang".into(), Value::String(entry.lang.clone()));
    if let Some(root) = repo_root {
        metadata.insert("repoRoot".into(), Value::String(root.to_string()));
    }
    if let Some(md5) = entry.md5 {
        metadata.insert("md5".into(), Value::String(md5));
    }
    if let Some(lib_ver) = entry.lib_version {
        metadata.insert("libVersion".into(), Value::String(lib_ver));
    }
    if !libraries.is_null() {
        metadata.insert("libraries".into(), libraries);
    }
    if !styles.is_null() {
        metadata.insert("styles".into(), styles);
    }

    SourceDescriptor {
        id,
        ecosystem_id: ECOSYSTEM_ID.into(),
        name: entry.name,
        version: entry.ver,
        base_url: entry.base_url.or_else(|| repo_root.map(str::to_string)),
        language: Some(entry.lang),
        item_types: vec![ItemType::Novel],
        package_url,
        icon_url: entry.image_url,
        nsfw: false,
        metadata: Value::Object(metadata),
    }
}

fn resolve_library_url(descriptor: &SourceDescriptor, lib_name: &str) -> Option<String> {
    let clean = lib_name.trim().trim_end_matches(".lua").replace('.', "/");
    descriptor
        .metadata
        .get("repoRoot")
        .and_then(|v| v.as_str())
        .map(|root| format!("{}/lib/{clean}.lua", root.trim_end_matches('/')))
}

/// Extracts `Require("...")` / `Require('...')` library names from Lua source code.
pub fn extract_lua_requires(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let bytes = source.as_bytes();
    let needle = b"Require";
    let mut i = 0;
    while i + needle.len() < bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let mut j = i + needle.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'(' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                    let quote = bytes[j];
                    j += 1;
                    let start = j;
                    while j < bytes.len() && bytes[j] != quote && bytes[j] != b'\n' {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j] == quote {
                        if let Ok(name) = std::str::from_utf8(&bytes[start..j]) {
                            let trimmed = name.trim();
                            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                                out.push(trimmed.to_string());
                            }
                        }
                    }
                }
            }
        }
        i += 1;
    }
    out
}

fn build_plugin_manifest(plugin_id: &str, descriptor: &SourceDescriptor) -> PluginManifest {
    let name = {
        let trimmed = descriptor.name.trim();
        if trimmed.len() < 2 {
            "Shosetsu Source".to_string()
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
            runtime: None,
            deployment: None,
        },
        artifact: PluginArtifact {
            artifact_type: ArtifactType::NativeAdapter,
            entry: "entry.lua".into(),
            integrity: None,
        },
        worker: None,
        contributions: Vec::new(),
        capabilities: Vec::new(),
        dependencies: HashMap::new(),
    }
}

fn lua_long_string(s: &str) -> String {
    let mut eq = String::new();
    while s.contains(&format!("]{eq}]")) || s.contains(&format!("[{eq}[")) {
        eq.push('=');
    }
    format!("[{eq}[\n{s}]{eq}]")
}

fn wrap_shosetsu_plugin(source_id: &str, plugin_lua: &str) -> String {
    let source_id_lit = lua_long_string(source_id);
    let source_code_lit = lua_long_string(plugin_lua);
    format!(
        "-- Auto-generated UEE Shosetsu Lua wrapper\n__SHOSETSU_SOURCE_ID = {source_id_lit}\n__SHOSETSU_SOURCE_CODE = {source_code_lit}\n{SHOSETSU_WRAPPER_LUA}\n"
    )
}

fn resolve_url(base_url: Option<&str>, path: &str) -> Option<String> {
    if path.starts_with("http://") || path.starts_with("https://") {
        return Some(path.to_string());
    }
    if path.is_empty() {
        return None;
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
        UeeError::Internal("Expected array from Shosetsu listing/search".into())
    })?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let title = item
            .get("title")
            .or_else(|| item.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("Untitled")
            .to_string();
        let link = item
            .get("link")
            .or_else(|| item.get("url"))
            .or_else(|| item.get("path"))
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cover = item
            .get("imageURL")
            .or_else(|| item.get("imageUrl"))
            .or_else(|| item.get("cover"))
            .and_then(|v| v.as_str())
            .and_then(|c| resolve_url(base_url, c));
        let description = item
            .get("description")
            .or_else(|| item.get("summary"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        out.push(Media {
            id: link.clone(),
            source_id: source_id.to_string(),
            title,
            alternative_titles: None,
            cover,
            description,
            media_type: MediaType::Novel,
            url: resolve_url(base_url, &link),
            status: item
                .get("status")
                .and_then(|v| v.as_str())
                .map(str::to_string),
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
                let ch_link = ch
                    .get("link")
                    .or_else(|| ch.get("url"))
                    .or_else(|| ch.get("path"))
                    .or_else(|| ch.get("id"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let ch_title = ch
                    .get("title")
                    .or_else(|| ch.get("name"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("Chapter")
                    .to_string();
                let number = ch
                    .get("order")
                    .or_else(|| ch.get("chapterNumber"))
                    .or_else(|| ch.get("number"))
                    .and_then(|x| x.as_f64())
                    .or(Some((idx + 1) as f64));
                let published_at = ch
                    .get("releaseDate")
                    .or_else(|| ch.get("releaseTime"))
                    .or_else(|| ch.get("publishedAt"))
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
                Chapter {
                    id: ch_link.clone(),
                    media_id: media_id.to_string(),
                    source_id: source_id.to_string(),
                    title: ch_title,
                    number,
                    volume: None,
                    language: None,
                    url: resolve_url(base_url, &ch_link),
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
        .get("link")
        .or_else(|| raw.get("url"))
        .or_else(|| raw.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let chapters = extract_chapters(source_id, base_url, media_id, &raw).unwrap_or_default();
    serde_json::to_value(chapters).map_err(|e| UeeError::Internal(e.to_string()))
}

fn string_or_array(val: Option<&Value>) -> Option<Vec<String>> {
    val.and_then(|v| match v {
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
    })
}

fn normalize_media_detail(
    source_id: &str,
    base_url: Option<&str>,
    raw: Value,
) -> Result<Value, UeeError> {
    let link = raw
        .get("link")
        .or_else(|| raw.get("url"))
        .or_else(|| raw.get("path"))
        .or_else(|| raw.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let title = raw
        .get("title")
        .or_else(|| raw.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("Untitled")
        .to_string();
    let cover = raw
        .get("imageURL")
        .or_else(|| raw.get("imageUrl"))
        .or_else(|| raw.get("cover"))
        .and_then(|v| v.as_str())
        .and_then(|c| resolve_url(base_url, c));
    let description = raw
        .get("description")
        .or_else(|| raw.get("summary"))
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let status = raw
        .get("status")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let authors = string_or_array(raw.get("authors").or_else(|| raw.get("author")));
    let genres = string_or_array(raw.get("genres"));
    let alternative_titles = string_or_array(raw.get("alternativeTitles"));
    let chapters = extract_chapters(source_id, base_url, &link, &raw);

    let detail = MediaDetail {
        media: Media {
            id: link.clone(),
            source_id: source_id.to_string(),
            title,
            alternative_titles,
            cover,
            description,
            media_type: MediaType::Novel,
            url: resolve_url(base_url, &link),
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
    let content = match raw {
        Value::String(s) => {
            if s.contains('<') && s.contains('>') {
                Content::Html(HtmlContent {
                    html: s,
                    base_url: base_url.map(str::to_string),
                })
            } else {
                Content::Text(TextContent {
                    text: s,
                    format: Some(TextFormat::Plain),
                })
            }
        }
        Value::Object(ref map) => {
            if let Some(html) = map.get("html").and_then(|v| v.as_str()) {
                Content::Html(HtmlContent {
                    html: html.to_string(),
                    base_url: base_url.map(str::to_string),
                })
            } else if let Some(text) = map.get("text").and_then(|v| v.as_str()) {
                Content::Text(TextContent {
                    text: text.to_string(),
                    format: Some(TextFormat::Plain),
                })
            } else {
                return Err(UeeError::Internal(
                    "Expected {html} or {text} from Shosetsu getPassage".into(),
                ));
            }
        }
        _ => {
            return Err(UeeError::Internal(
                "Expected string or {html}/{text} from Shosetsu getPassage".into(),
            ))
        }
    };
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
            ShosetsuAdapter::plugin_id_for_source("demo-novel"),
            "org.shosetsu.demo-novel"
        );
        assert_eq!(
            ShosetsuAdapter::plugin_id_for_source("42"),
            "org.shosetsu.42"
        );
        assert_eq!(
            ShosetsuAdapter::plugin_id_for_source("org.example.shosetsu"),
            "org.example.shosetsu"
        );
    }

    #[test]
    fn extract_lua_requires_parses_single_and_double_quotes() {
        let src = r#"
            local h = Require("helper")
            local p = Require( 'parser.html' )
            local h2 = Require("helper")
        "#;
        assert_eq!(
            extract_lua_requires(src),
            vec!["helper".to_string(), "parser.html".to_string()]
        );
    }
}
