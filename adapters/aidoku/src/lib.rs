//! Phase 4 `EcosystemAdapter` for Aidoku `.aix` WASM extensions on top of `uee-runtime-wasm` (`wasmtime`).

pub mod codec;
pub mod host;
pub mod package;
pub mod rid;

pub use codec::{
    aidoku_chapter_to_chapter, aidoku_manga_to_media, aidoku_pages_to_content, decode_postcard,
    encode_default_value_postcard, encode_postcard, parse_settings_entries, parse_source_json,
    AidokuChapter, AidokuManga, AidokuMangaPageResult, AidokuMangaStatus, AidokuPage,
    AidokuSettingEntry, AidokuSourceInfo, AidokuSourceJson,
};
pub use host::{
    aidoku_security_policy, AidokuExecutionResult, AidokuStoreData, AidokuWasmHost,
    AIDOKU_DEFAULT_FUEL_LIMIT, AIDOKU_MEMORY_LIMIT_BYTES,
};
pub use package::{extract_aix_bytes, inspect_aix_bytes, validate_zip_entry_path, AixArchive};
pub use rid::{AidokuHttpMethod, AidokuHttpRequest, AidokuHttpResponse, AidokuResource, Rid, RidTable};

use async_trait::async_trait;
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use uee_adapter_api::{
    is_supported_source_operation, AdapterDiagnostics, AdapterError, CompatibilityLevel,
    DependencyPlan, EcosystemAdapter, EcosystemInfo, ExecutionModel, ItemType, PackageInspection,
    PreferenceEntry, RepositoryParseResult, RuntimeRequirement, SourceDescriptor,
};
use uee_broker::CapabilityBroker;
use uee_core::{is_valid_plugin_id, PluginState, UeeError};
use uee_storage::UeeStorage;

const ECOSYSTEM_ID: &str = "aidoku";
const PREFS_KV_KEY: &str = "aidoku:preferences";
const PREFS_QUOTA_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone)]
struct RegisteredAidokuSource {
    descriptor: SourceDescriptor,
    plugin_id: String,
    wasm_bytes: Option<Vec<u8>>,
    preferences: Vec<PreferenceEntry>,
    active: bool,
}

/// `EcosystemAdapter` executing Aidoku `.aix` WASM extensions via `wasmtime` and `uee-runtime-wasm`.
pub struct AidokuAdapter {
    broker: Arc<CapabilityBroker>,
    storage: Arc<UeeStorage>,
    host: AidokuWasmHost,
    sources: RwLock<HashMap<String, RegisteredAidokuSource>>,
    logs: RwLock<Vec<String>>,
    last_error: RwLock<Option<String>>,
    total_fuel_consumed: RwLock<u64>,
}

impl AidokuAdapter {
    /// Creates a new [`AidokuAdapter`] backed by the shared UEE broker and storage.
    pub fn new(broker: Arc<CapabilityBroker>, storage: Arc<UeeStorage>) -> Result<Self, UeeError> {
        Ok(Self {
            broker,
            storage,
            host: AidokuWasmHost::new()?,
            sources: RwLock::new(HashMap::new()),
            logs: RwLock::new(Vec::new()),
            last_error: RwLock::new(None),
            total_fuel_consumed: RwLock::new(0),
        })
    }

    /// Deterministically maps an Aidoku `source_id` to a valid reverse-domain UEE `plugin_id`.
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
        format!("org.aidoku.{slug}")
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

    fn get_registered(&self, source_id: &str) -> Result<RegisteredAidokuSource, UeeError> {
        self.sources
            .read()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .get(source_id)
            .cloned()
            .ok_or_else(|| AdapterError::SourceNotFound(source_id.to_string()).into())
    }

    async fn fetch_aix_bytes(
        &self,
        plugin_id: &str,
        descriptor: &SourceDescriptor,
    ) -> Result<Vec<u8>, UeeError> {
        if let Some(b64) = descriptor
            .metadata
            .get("aixBytesBase64")
            .and_then(|v| v.as_str())
        {
            return base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| UeeError::Validation(format!("Invalid aixBytesBase64: {e}")));
        }

        let url = descriptor.package_url.as_deref().ok_or_else(|| {
            UeeError::Validation(format!(
                "Aidoku source '{}' has neither package_url nor metadata.aixBytesBase64",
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
                "Failed downloading Aidoku .aix from '{url}': HTTP {status}"
            )));
        }

        if let Some(b64) = resp.get("bodyBase64").and_then(|v| v.as_str()) {
            return base64::engine::general_purpose::STANDARD
                .decode(b64)
                .map_err(|e| UeeError::Internal(format!("Invalid base64 body from fetch: {e}")));
        }

        resp.get("body")
            .and_then(|v| v.as_str())
            .map(|s| s.as_bytes().to_vec())
            .ok_or_else(|| UeeError::Internal("Empty response body fetching .aix".into()))
    }

    async fn load_defaults_map(&self, plugin_id: &str) -> Result<HashMap<String, Value>, UeeError> {
        let raw = self.storage.kv_get(plugin_id, PREFS_KV_KEY).await?;
        let Some(raw) = raw else {
            return Ok(HashMap::new());
        };
        serde_json::from_value(raw)
            .map_err(|e| UeeError::Internal(format!("Corrupt Aidoku preferences JSON: {e}")))
    }

    async fn save_defaults_map(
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
}

fn resolve_relative_url(repo_url: Option<&str>, raw: &str) -> String {
    if raw.starts_with("http://") || raw.starts_with("https://") {
        return raw.to_string();
    }
    let Some(base) = repo_url else {
        return raw.to_string();
    };
    let trimmed_base = base.rsplit_once('/').map(|(prefix, _)| prefix).unwrap_or(base);
    let trimmed_raw = raw.trim_start_matches('/');
    format!("{trimmed_base}/{trimmed_raw}")
}

fn aidoku_export_for_operation(operation: &str, args: &Value) -> String {
    if let Some(custom) = args.get("wasmExport").and_then(|v| v.as_str()) {
        return custom.to_string();
    }
    match operation {
        "search" | "getPopular" | "getLatest" | "getLatestUpdates" => {
            "get_search_manga_list".to_string()
        }
        "getDetails" | "getDetail" => "get_manga_update".to_string(),
        "getContent" | "getPageList" => "get_page_list".to_string(),
        "getFilters" | "getFilterList" => "get_listings".to_string(),
        other => other.to_string(),
    }
}

#[async_trait]
impl EcosystemAdapter for AidokuAdapter {
    fn ecosystem_info(&self) -> EcosystemInfo {
        EcosystemInfo {
            ecosystem_id: ECOSYSTEM_ID.into(),
            display_name: "Aidoku".into(),
            item_types: vec![ItemType::Manga],
            platforms: vec![
                "android".into(),
                "ios".into(),
                "windows".into(),
                "linux".into(),
                "macos".into(),
            ],
            compatibility_level: CompatibilityLevel::L3,
        }
    }

    fn execution_model(&self) -> ExecutionModel {
        ExecutionModel::WasmComponent {
            abi: "aidoku-rid-postcard".into(),
            memory_limit: AIDOKU_MEMORY_LIMIT_BYTES,
        }
    }

    fn can_handle_repository(&self, repo_url: Option<&str>, payload: &[u8]) -> bool {
        if let Some(url) = repo_url {
            if url.to_ascii_lowercase().contains("aidoku") {
                return true;
            }
        }
        let Ok(val) = serde_json::from_slice::<Value>(payload) else {
            return false;
        };
        let list = val
            .as_array()
            .or_else(|| val.get("sources").and_then(|s| s.as_array()));
        let Some(entries) = list else {
            return false;
        };
        entries.iter().any(|item| {
            item.get("downloadURL").is_some()
                || item.get("minAppVersion").is_some()
                || item.get("contentRating").is_some()
        })
    }

    async fn inspect_package(
        &self,
        bytes: &[u8],
        _filename_hint: Option<&str>,
    ) -> Result<PackageInspection, UeeError> {
        inspect_aix_bytes(bytes)
    }

    async fn parse_repository(
        &self,
        repo_url: Option<&str>,
        payload: &[u8],
    ) -> Result<RepositoryParseResult, UeeError> {
        let val: Value = serde_json::from_slice(payload)
            .map_err(|e| UeeError::Validation(format!("Invalid Aidoku repository JSON: {e}")))?;
        let entries = val
            .as_array()
            .or_else(|| val.get("sources").and_then(|s| s.as_array()))
            .ok_or_else(|| {
                UeeError::Validation(
                    "Aidoku repository JSON must be an array or {\"sources\": [...]}".into(),
                )
            })?;

        let mut sources = Vec::with_capacity(entries.len());
        for entry in entries {
            let Some(id) = entry.get("id").and_then(|v| v.as_str()) else {
                continue;
            };
            let name = entry
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(id)
                .to_string();
            let version = match entry.get("version") {
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
                _ => "0".into(),
            };
            let base_url = entry
                .get("baseURL")
                .or_else(|| entry.get("baseUrl"))
                .and_then(|v| v.as_str())
                .map(str::to_string);
            let language = entry
                .get("languages")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
                .and_then(|v| v.as_str())
                .or_else(|| entry.get("lang").and_then(|v| v.as_str()))
                .map(str::to_string);
            let package_url = entry
                .get("downloadURL")
                .or_else(|| entry.get("downloadUrl"))
                .and_then(|v| v.as_str())
                .map(|raw| resolve_relative_url(repo_url, raw));
            let icon_url = entry
                .get("iconURL")
                .or_else(|| entry.get("iconUrl"))
                .and_then(|v| v.as_str())
                .map(|raw| resolve_relative_url(repo_url, raw));
            let nsfw = entry
                .get("contentRating")
                .and_then(|v| v.as_u64())
                .is_some_and(|r| r >= 2)
                || entry.get("nsfw").and_then(|v| v.as_bool()).unwrap_or(false);

            sources.push(SourceDescriptor {
                id: id.to_string(),
                ecosystem_id: ECOSYSTEM_ID.into(),
                name,
                version,
                base_url,
                language,
                item_types: vec![ItemType::Manga],
                package_url,
                icon_url,
                nsfw,
                metadata: entry.clone(),
            });
        }

        Ok(RepositoryParseResult {
            ecosystem_id: ECOSYSTEM_ID.into(),
            repo_format: "aidoku-json".into(),
            repo_url: repo_url.map(str::to_string),
            sources,
        })
    }

    async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
        parse_source_json(payload)
    }

    fn runtime_requirements(&self) -> Vec<RuntimeRequirement> {
        vec![RuntimeRequirement {
            runtime_id: "wasmtime".into(),
            min_version: Some("30.0.0".into()),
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
            notes: vec!["Self-contained Aidoku .aix WASM bundle".into()],
        })
    }

    async fn register_source(&self, descriptor: SourceDescriptor) -> Result<(), UeeError> {
        if descriptor.id.trim().is_empty() {
            return Err(UeeError::Validation(
                "Aidoku source descriptor id cannot be empty".into(),
            ));
        }
        let plugin_id = Self::plugin_id_for_source(&descriptor.id);
        let entry = RegisteredAidokuSource {
            descriptor,
            plugin_id,
            wasm_bytes: None,
            preferences: Vec::new(),
            active: false,
        };
        self.sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .insert(entry.descriptor.id.clone(), entry);
        self.record_log("Registered Aidoku source");
        Ok(())
    }

    async fn unregister_source(&self, source_id: &str) -> Result<(), UeeError> {
        let removed = self
            .sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .remove(source_id);
        if removed.is_none() {
            return Err(AdapterError::SourceNotFound(source_id.to_string()).into());
        }
        Ok(())
    }

    async fn initialize_runtime(&self, source_id: &str) -> Result<PluginState, UeeError> {
        let reg = self.get_registered(source_id)?;
        let aix_bytes = self
            .fetch_aix_bytes(&reg.plugin_id, &reg.descriptor)
            .await
            .map_err(|e| self.record_error(e))?;
        let extracted = extract_aix_bytes(&aix_bytes).map_err(|e| self.record_error(e))?;

        // Validate WASM module against Aidoku security policy before any execution.
        self.host
            .validate_bytes(&extracted.wasm_bytes)
            .map_err(|e| self.record_error(e))?;

        let preferences = extracted
            .settings_json
            .as_ref()
            .map(parse_settings_entries)
            .unwrap_or_default();

        // Seed default preference values into UeeStorage KV if not yet set.
        let mut defaults_map = self.load_defaults_map(&reg.plugin_id).await?;
        for pref in &preferences {
            if !defaults_map.contains_key(&pref.key) {
                if let Some(def) = &pref.default_value {
                    defaults_map.insert(pref.key.clone(), def.clone());
                }
            }
        }
        self.save_defaults_map(&reg.plugin_id, &defaults_map).await?;

        // Call optional `start` export if present in the WASM module.
        if let Ok(exec) = self
            .host
            .execute_export(&extracted.wasm_bytes, "start", None, defaults_map)
        {
            if let Ok(mut guard) = self.total_fuel_consumed.write() {
                *guard += exec.fuel_consumed;
            }
            for line in exec.logs {
                self.record_log(line);
            }
        }

        let mut guard = self
            .sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?;
        if let Some(slot) = guard.get_mut(source_id) {
            slot.wasm_bytes = Some(extracted.wasm_bytes);
            slot.preferences = preferences;
            slot.active = true;
        }
        self.record_log(format!("Initialized Aidoku runtime for '{source_id}'"));
        Ok(PluginState::Active)
    }

    async fn invoke_source_method(
        &self,
        source_id: &str,
        operation: &str,
        args: Value,
    ) -> Result<Value, UeeError> {
        if !is_supported_source_operation(operation) {
            return Err(UeeError::Validation(format!(
                "Unsupported source.media operation: '{operation}'"
            )));
        }
        let reg = self.get_registered(source_id)?;
        let wasm_bytes = reg.wasm_bytes.ok_or_else(|| {
            UeeError::Validation(format!(
                "Aidoku source '{source_id}' runtime is not initialized"
            ))
        })?;
        let defaults = self.load_defaults_map(&reg.plugin_id).await?;
        let export_name = aidoku_export_for_operation(operation, &args);
        let arg_i32 = args.get("arg").and_then(|v| v.as_i64()).map(|v| v as i32);

        let exec = tokio::task::spawn_blocking(move || {
            let host = AidokuWasmHost::new()?;
            host.execute_export(&wasm_bytes, &export_name, arg_i32, defaults)
        })
        .await
        .map_err(|e| UeeError::Internal(format!("Aidoku WASM task join error: {e}")))?
        .map_err(|e| self.record_error(e))?;

        if let Ok(mut guard) = self.total_fuel_consumed.write() {
            *guard += exec.fuel_consumed;
        }
        for line in exec.logs {
            self.record_log(line);
        }

        let resource_json = match exec.output_resource {
            Some(AidokuResource::Null) => json!({ "type": "null" }),
            Some(AidokuResource::Bool(b)) => json!({ "type": "bool", "value": b }),
            Some(AidokuResource::Int(i)) => json!({ "type": "int", "value": i }),
            Some(AidokuResource::Float(f)) => json!({ "type": "float", "value": f }),
            Some(AidokuResource::String(s)) => json!({ "type": "string", "value": s }),
            Some(AidokuResource::Html(h)) => json!({ "type": "html", "value": h }),
            Some(AidokuResource::Bytes(b)) => {
                let b64 = base64::engine::general_purpose::STANDARD.encode(b);
                json!({ "type": "bytes", "base64": b64 })
            }
            Some(AidokuResource::Response(r)) => json!({
                "type": "response",
                "statusCode": r.status_code,
                "url": r.url,
            }),
            Some(AidokuResource::Request(r)) => json!({
                "type": "request",
                "method": r.method.as_str(),
                "url": r.url,
            }),
            Some(AidokuResource::Array(items)) => json!({ "type": "array", "rids": items }),
            Some(AidokuResource::Object(map)) => json!({ "type": "object", "fields": map }),
            None => Value::Null,
        };

        Ok(json!({
            "returnValue": exec.return_value,
            "fuelConsumed": exec.fuel_consumed,
            "liveRids": exec.live_rids,
            "resource": resource_json,
        }))
    }

    async fn get_preferences(&self, source_id: &str) -> Result<Vec<PreferenceEntry>, UeeError> {
        let reg = self.get_registered(source_id)?;
        let defaults = self.load_defaults_map(&reg.plugin_id).await?;
        if reg.preferences.is_empty() {
            return Ok(defaults
                .into_iter()
                .map(|(key, value)| PreferenceEntry {
                    key,
                    title: None,
                    kind: "unknown".into(),
                    value,
                    default_value: None,
                    options: Vec::new(),
                })
                .collect());
        }
        Ok(reg
            .preferences
            .into_iter()
            .map(|mut entry| {
                if let Some(val) = defaults.get(&entry.key) {
                    entry.value = val.clone();
                }
                entry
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
        let mut defaults = self.load_defaults_map(&reg.plugin_id).await?;
        defaults.insert(key.to_string(), value);
        self.save_defaults_map(&reg.plugin_id, &defaults).await
    }

    async fn handle_host_request(
        &self,
        source_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, UeeError> {
        let reg = self.get_registered(source_id)?;
        match method {
            "defaults.get" => {
                let key = params
                    .get("key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing defaults.get key".into()))?;
                let defaults = self.load_defaults_map(&reg.plugin_id).await?;
                Ok(defaults.get(key).cloned().unwrap_or(Value::Null))
            }
            "defaults.set" => {
                let key = params
                    .get("key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing defaults.set key".into()))?;
                let val = params.get("value").cloned().unwrap_or(Value::Null);
                self.set_preference(source_id, key, val).await?;
                Ok(json!({ "ok": true }))
            }
            "network.fetch" => {
                self.broker
                    .invoke_capability(&reg.plugin_id, "network.fetch", "fetch", params)
                    .await
            }
            other => Err(AdapterError::UnsupportedOperation(format!(
                "Unsupported Aidoku host request '{other}'"
            ))
            .into()),
        }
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
        let fuel_consumed = *self
            .total_fuel_consumed
            .read()
            .map_err(|_| UeeError::Internal("fuel lock poisoned".into()))?;

        Ok(AdapterDiagnostics {
            ecosystem_id: ECOSYSTEM_ID.into(),
            healthy: last_error.is_none(),
            active_sources,
            memory_bytes: Some(AIDOKU_MEMORY_LIMIT_BYTES as u64),
            fuel_consumed: Some(fuel_consumed),
            last_error,
            logs,
        })
    }

    async fn dispose_runtime(&self, source_id: &str) -> Result<(), UeeError> {
        let mut guard = self
            .sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?;
        let slot = guard
            .get_mut(source_id)
            .ok_or_else(|| AdapterError::SourceNotFound(source_id.to_string()))?;
        slot.wasm_bytes = None;
        slot.active = false;
        self.record_log(format!("Disposed Aidoku runtime for '{source_id}'"));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use tempfile::tempdir;
    use uee_network::NetworkClientManager;
    use uee_permissions::PermissionStore;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_aix(wasm_bytes: &[u8], source_json: &[u8], settings_json: &[u8]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut writer = ZipWriter::new(Cursor::new(&mut buf));
            let opts = SimpleFileOptions::default();
            writer.start_file("Payload/main.wasm", opts).unwrap();
            writer.write_all(wasm_bytes).unwrap();
            writer.start_file("Payload/source.json", opts).unwrap();
            writer.write_all(source_json).unwrap();
            writer.start_file("Payload/settings.json", opts).unwrap();
            writer.write_all(settings_json).unwrap();
            writer.finish().unwrap();
        }
        buf
    }

    #[tokio::test]
    async fn aidoku_adapter_full_lifecycle_with_aix_and_wasm_rid_imports() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let broker = Arc::new(CapabilityBroker::with_core_providers(
            Arc::new(PermissionStore::new()),
            storage.clone(),
            Arc::new(NetworkClientManager::new()),
        ));

        let adapter = AidokuAdapter::new(broker, storage).unwrap();
        assert_eq!(adapter.ecosystem_info().ecosystem_id, "aidoku");
        assert_eq!(
            adapter.execution_model(),
            ExecutionModel::WasmComponent {
                abi: "aidoku-rid-postcard".into(),
                memory_limit: 64 * 1024 * 1024,
            }
        );

        // Minimal valid WASM binary with memory(1), import net.init(i32)->i32, std.destroy(i32), export start(), get_search_manga_list()->i32:
        let minimal_wasm: &[u8] = &[
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic + version
            // Type section (id=1): 4 types: (i32)->i32, (i32)->(), ()->i32, ()->()
            0x01, 0x11, 0x04,
            0x60, 0x01, 0x7f, 0x01, 0x7f, // type 0: (i32) -> i32
            0x60, 0x01, 0x7f, 0x00,       // type 1: (i32) -> ()
            0x60, 0x00, 0x01, 0x7f,       // type 2: () -> i32
            0x60, 0x00, 0x00,             // type 3: () -> ()
            // Import section (id=2): net.init (type 0), std.destroy (type 1)
            0x02, 0x1a, 0x02,
            0x03, b'n', b'e', b't', 0x04, b'i', b'n', b'i', b't', 0x00, 0x00,
            0x03, b's', b't', b'd', 0x07, b'd', b'e', b's', b't', b'r', b'o', b'y', 0x00, 0x01,
            // Function section (id=3): func 2 (type 3: start), func 3 (type 2: get_search_manga_list)
            0x03, 0x03, 0x02, 0x03, 0x02,
            // Memory section (id=5): 1 page
            0x05, 0x03, 0x01, 0x00, 0x01,
            // Export section (id=7): memory, start, get_search_manga_list
            0x07, 0x2a, 0x03,
            0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00,
            0x05, b's', b't', b'a', b'r', b't', 0x00, 0x02,
            0x15, b'g', b'e', b't', b'_', b's', b'e', b'a', b'r', b'c', b'h', b'_', b'm', b'a', b'n', b'g', b'a', b'_', b'l', b'i', b's', b't', 0x00, 0x03,
            // Code section (id=10):
            // func 2 (start): call net.init(0), call std.destroy
            // func 3 (get_search_manga_list): call net.init(0) -> returns Rid 1
            0x0a, 0x11, 0x02,
            0x08, 0x00, 0x41, 0x00, 0x10, 0x00, 0x10, 0x01, 0x0b,
            0x06, 0x00, 0x41, 0x00, 0x10, 0x00, 0x0b,
        ];

        let source_json = br#"{"info":{"id":"en.demo","name":"Demo Aidoku","version":1,"lang":"en","url":"https://example.com"}}"#;
        let settings_json = br#"[{"type":"switch","key":"nsfw","title":"NSFW","default":false}]"#;
        let aix = build_aix(minimal_wasm, source_json, settings_json);

        let inspection = adapter.inspect_package(&aix, Some("demo.aix")).await.unwrap();
        assert!(inspection.valid);
        assert_eq!(inspection.entrypoint.as_deref(), Some("Payload/main.wasm"));

        let mut desc = adapter.parse_manifest(source_json).await.unwrap();
        desc.metadata["aixBytesBase64"] =
            Value::String(base64::engine::general_purpose::STANDARD.encode(&aix));

        adapter.register_source(desc).await.unwrap();
        let state = adapter.initialize_runtime("en.demo").await.unwrap();
        assert_eq!(state, PluginState::Active);

        let prefs = adapter.get_preferences("en.demo").await.unwrap();
        assert_eq!(prefs.len(), 1);
        assert_eq!(prefs[0].key, "nsfw");
        assert_eq!(prefs[0].value, json!(false));

        let result = adapter
            .invoke_source_method("en.demo", "search", json!({}))
            .await
            .unwrap();
        assert_eq!(result["returnValue"], 1);
        assert_eq!(result["resource"]["type"], "request");
        assert_eq!(result["resource"]["method"], "GET");

        let diag = adapter.diagnostics(Some("en.demo")).await.unwrap();
        assert!(diag.healthy);
        assert_eq!(diag.active_sources, 1);
        assert!(diag.fuel_consumed.unwrap_or(0) > 0);

        adapter.dispose_runtime("en.demo").await.unwrap();
        let diag_after = adapter.diagnostics(Some("en.demo")).await.unwrap();
        assert_eq!(diag_after.active_sources, 0);
    }

    #[tokio::test]
    async fn parses_aidoku_repository_index_and_resolves_relative_urls() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let adapter = AidokuAdapter::new(broker, storage).unwrap();

        let repo_payload = br#"{
            "sources": [
                {
                    "id": "en.mangademo",
                    "name": "Manga Demo",
                    "baseURL": "https://mangademo.example.com",
                    "languages": ["en"],
                    "version": 2,
                    "downloadURL": "sources/en.mangademo-v2.aix",
                    "iconURL": "icons/en.mangademo.png",
                    "contentRating": 2,
                    "minAppVersion": "0.6"
                }
            ]
        }"#;

        assert!(adapter.can_handle_repository(None, repo_payload));
        let parsed = adapter
            .parse_repository(
                Some("https://repo.example.com/aidoku/index.min.json"),
                repo_payload,
            )
            .await
            .unwrap();

        assert_eq!(parsed.ecosystem_id, "aidoku");
        assert_eq!(parsed.repo_format, "aidoku-json");
        assert_eq!(parsed.sources.len(), 1);
        let src = &parsed.sources[0];
        assert_eq!(src.id, "en.mangademo");
        assert_eq!(src.version, "2");
        assert!(src.nsfw);
        assert_eq!(
            src.package_url.as_deref(),
            Some("https://repo.example.com/aidoku/sources/en.mangademo-v2.aix")
        );
        assert_eq!(
            src.icon_url.as_deref(),
            Some("https://repo.example.com/aidoku/icons/en.mangademo.png")
        );
    }
}
