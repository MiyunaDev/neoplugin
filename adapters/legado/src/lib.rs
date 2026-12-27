//! Phase 4 `EcosystemAdapter` for Legado JSON book sources using `uee-rule-engine`.

pub mod models;
pub use models::{
    LegadoBookSource, LegadoRuleBookInfo, LegadoRuleContent, LegadoRuleSearch, LegadoRuleToc,
};

use async_trait::async_trait;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, RwLock};
use uee_adapter_api::{
    is_supported_source_operation, AdapterDiagnostics, AdapterError, CompatibilityLevel,
    DependencyPlan, EcosystemAdapter, EcosystemInfo, ExecutionModel, ItemType, PackageInspection,
    PreferenceEntry, RepositoryParseResult, RuntimeRequirement, SourceDescriptor,
};
use uee_broker::CapabilityBroker;
use uee_cap_source::{
    Chapter, Content, HtmlContent, Media, MediaDetail, MediaType, SourceCapabilities,
    SourceMetadata, SourceStatus,
};
use uee_core::{is_valid_plugin_id, PluginState, UeeError};
use uee_rule_engine::{LegadoRuleEngine, LegadoUrlSpec};
use uee_storage::UeeStorage;

const ECOSYSTEM_ID: &str = "legado";
const PREFS_KV_KEY: &str = "legado:preferences";
const PREFS_QUOTA_BYTES: u64 = 1024 * 1024;
const MAX_CONTENT_PAGES: usize = 30;

#[derive(Debug, Clone)]
struct RegisteredLegadoSource {
    descriptor: SourceDescriptor,
    book_source: LegadoBookSource,
    plugin_id: String,
    active: bool,
}

/// `EcosystemAdapter` executing Legado JSON book-source rules natively via [`LegadoRuleEngine`].
pub struct LegadoAdapter {
    broker: Arc<CapabilityBroker>,
    storage: Arc<UeeStorage>,
    engine: LegadoRuleEngine,
    sources: RwLock<HashMap<String, RegisteredLegadoSource>>,
    logs: RwLock<Vec<String>>,
    last_error: RwLock<Option<String>>,
}

impl LegadoAdapter {
    /// Creates a new [`LegadoAdapter`] backed by the shared capability broker and storage.
    pub fn new(broker: Arc<CapabilityBroker>, storage: Arc<UeeStorage>) -> Self {
        Self {
            broker,
            storage,
            engine: LegadoRuleEngine::new(),
            sources: RwLock::new(HashMap::new()),
            logs: RwLock::new(Vec::new()),
            last_error: RwLock::new(None),
        }
    }

    /// Deterministically maps a Legado `source_id` to a valid reverse-domain UEE `plugin_id`.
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
        format!("org.legado.{slug}")
    }

    fn deterministic_source_id(book_source: &LegadoBookSource) -> String {
        if let Some(id) = book_source.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return id.to_string();
        }
        let mut hasher = Sha256::new();
        hasher.update(book_source.book_source_url.trim().as_bytes());
        hasher.update(b"|");
        hasher.update(book_source.book_source_name.trim().as_bytes());
        let digest = hex::encode(hasher.finalize());
        format!("legado-{}", &digest[..16])
    }

    fn book_source_to_descriptor(book_source: LegadoBookSource) -> Result<SourceDescriptor, UeeError> {
        let id = Self::deterministic_source_id(&book_source);
        let version = book_source
            .version
            .clone()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "1.0.0".to_string());
        let base_url = Some(book_source.book_source_url.clone()).filter(|s| !s.trim().is_empty());
        let metadata = serde_json::to_value(&book_source)
            .map_err(|e| UeeError::Internal(format!("Failed serializing LegadoBookSource: {e}")))?;

        Ok(SourceDescriptor {
            id,
            ecosystem_id: ECOSYSTEM_ID.into(),
            name: book_source.book_source_name.clone(),
            version,
            base_url,
            language: None,
            item_types: vec![ItemType::Novel],
            package_url: None,
            icon_url: None,
            nsfw: false,
            metadata,
        })
    }

    fn parse_book_sources_payload(payload: &[u8]) -> Result<Vec<LegadoBookSource>, UeeError> {
        let val: Value = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid Legado JSON payload: {e}"))
        })?;
        let raw_items: Vec<Value> = match val {
            Value::Array(arr) => arr,
            Value::Object(mut obj) => {
                if obj.contains_key("bookSourceUrl") && obj.contains_key("bookSourceName") {
                    vec![Value::Object(obj)]
                } else if let Some(Value::Array(arr)) = obj
                    .remove("sources")
                    .or_else(|| obj.remove("data"))
                    .or_else(|| obj.remove("bookSourceList"))
                {
                    arr
                } else {
                    return Err(AdapterError::InvalidPayload(
                        "Expected Legado book-source object or array".into(),
                    )
                    .into());
                }
            }
            _ => {
                return Err(AdapterError::InvalidPayload(
                    "Expected Legado JSON array or object".into(),
                )
                .into())
            }
        };

        let mut sources = Vec::with_capacity(raw_items.len());
        for item in raw_items {
            let bs: LegadoBookSource = serde_json::from_value(item).map_err(|e| {
                AdapterError::InvalidPayload(format!("Invalid Legado book-source entry: {e}"))
            })?;
            if bs.book_source_name.trim().is_empty() || bs.book_source_url.trim().is_empty() {
                return Err(AdapterError::InvalidPayload(
                    "Legado book-source entry missing bookSourceName or bookSourceUrl".into(),
                )
                .into());
            }
            sources.push(bs);
        }
        Ok(sources)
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

    fn get_registered(&self, source_id: &str) -> Result<RegisteredLegadoSource, UeeError> {
        self.sources
            .read()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .get(source_id)
            .cloned()
            .ok_or_else(|| AdapterError::SourceNotFound(source_id.to_string()).into())
    }

    async fn fetch_spec(
        &self,
        plugin_id: &str,
        spec: &LegadoUrlSpec,
        base_headers: &HashMap<String, String>,
    ) -> Result<String, UeeError> {
        let mut merged_headers = base_headers.clone();
        for (k, v) in &spec.headers {
            merged_headers.insert(k.clone(), v.clone());
        }
        let params = json!({
            "url": spec.url,
            "method": spec.method,
            "headers": merged_headers,
            "body": spec.body,
        });
        let resp = self
            .broker
            .invoke_capability(plugin_id, "network.fetch", "fetch", params)
            .await?;
        let status = resp.get("status").and_then(|v| v.as_u64()).unwrap_or(0);
        if !(200..300).contains(&status) {
            return Err(UeeError::Internal(format!(
                "HTTP {status} fetching '{}'",
                spec.url
            )));
        }
        resp.get("body")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| UeeError::Internal(format!("Empty response body from '{}'", spec.url)))
    }

    fn extract_media_list(
        &self,
        source_id: &str,
        base_url: Option<&str>,
        html: &str,
        rule: &LegadoRuleSearch,
    ) -> Result<Vec<Media>, UeeError> {
        let Some(list_rule) = rule.book_list.as_deref().filter(|s| !s.trim().is_empty()) else {
            return Ok(Vec::new());
        };
        let elements = self
            .engine
            .select_elements(html, list_rule)
            .map_err(|e| UeeError::Internal(e.to_string()))?;

        let mut items = Vec::with_capacity(elements.len());
        for el_html in elements {
            let title = match rule.name.as_deref() {
                Some(r) if !r.trim().is_empty() => self
                    .engine
                    .select_string(&el_html, r)
                    .map_err(|e| UeeError::Internal(e.to_string()))?
                    .unwrap_or_default(),
                _ => String::new(),
            };
            if title.is_empty() {
                continue;
            }
            let raw_url = match rule.book_url.as_deref() {
                Some(r) if !r.trim().is_empty() => self
                    .engine
                    .select_string(&el_html, r)
                    .map_err(|e| UeeError::Internal(e.to_string()))?
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let resolved_url = self.engine.resolve_url(base_url, &raw_url);
            let id = resolved_url
                .clone()
                .unwrap_or_else(|| format!("{source_id}:{title}"));

            let cover = match rule.cover_url.as_deref() {
                Some(r) if !r.trim().is_empty() => self
                    .engine
                    .select_string(&el_html, r)
                    .map_err(|e| UeeError::Internal(e.to_string()))?
                    .and_then(|c| self.engine.resolve_url(base_url, &c)),
                _ => None,
            };
            let description = match rule.intro.as_deref() {
                Some(r) if !r.trim().is_empty() => self
                    .engine
                    .select_string(&el_html, r)
                    .map_err(|e| UeeError::Internal(e.to_string()))?,
                _ => None,
            };
            let authors = match rule.author.as_deref() {
                Some(r) if !r.trim().is_empty() => self
                    .engine
                    .select_string(&el_html, r)
                    .map_err(|e| UeeError::Internal(e.to_string()))?
                    .map(|a| vec![a]),
                _ => None,
            };
            let genres = match rule.kind.as_deref() {
                Some(r) if !r.trim().is_empty() => self
                    .engine
                    .select_string(&el_html, r)
                    .map_err(|e| UeeError::Internal(e.to_string()))?
                    .map(|k| {
                        k.split([',', '/', '|'])
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    }),
                _ => None,
            };

            items.push(Media {
                id,
                source_id: source_id.to_string(),
                title,
                alternative_titles: None,
                cover,
                description,
                media_type: MediaType::Novel,
                url: resolved_url,
                status: None,
                genres,
                authors,
                metadata: None,
            });
        }
        Ok(items)
    }

    fn select_explore_entry(explore_url: &str, prefer_popular: bool) -> Option<String> {
        let entries: Vec<(&str, &str)> = explore_url
            .lines()
            .flat_map(|line| line.split("&&"))
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|entry| {
                if let Some((title, url)) = entry.split_once("::") {
                    (title.trim(), url.trim())
                } else {
                    ("", entry)
                }
            })
            .filter(|(_, url)| !url.is_empty())
            .collect();

        if entries.is_empty() {
            return None;
        }

        let keywords: &[&str] = if prefer_popular {
            &["hot", "popular", "rank", "top", "热", "榜"]
        } else {
            &["latest", "update", "new", "recent", "新", "更"]
        };

        if let Some((_, url)) = entries.iter().find(|(title, _)| {
            let lower = title.to_ascii_lowercase();
            keywords.iter().any(|kw| lower.contains(kw))
        }) {
            return Some((*url).to_string());
        }

        Some(entries[0].1.to_string())
    }

    fn extract_chapters(
        &self,
        source_id: &str,
        media_id: &str,
        base_url: Option<&str>,
        toc_html: &str,
        rule_toc: &LegadoRuleToc,
    ) -> Result<Vec<Chapter>, UeeError> {
        let Some(list_rule) = rule_toc
            .chapter_list
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            return Ok(Vec::new());
        };
        let elements = self
            .engine
            .select_elements(toc_html, list_rule)
            .map_err(|e| UeeError::Internal(e.to_string()))?;

        let mut chapters = Vec::with_capacity(elements.len());
        for (idx, el_html) in elements.into_iter().enumerate() {
            let title = match rule_toc.chapter_name.as_deref() {
                Some(r) if !r.trim().is_empty() => self
                    .engine
                    .select_string(&el_html, r)
                    .map_err(|e| UeeError::Internal(e.to_string()))?
                    .unwrap_or_else(|| format!("Chapter {}", idx + 1)),
                _ => self
                    .engine
                    .select_string(&el_html, "@text")
                    .map_err(|e| UeeError::Internal(e.to_string()))?
                    .unwrap_or_else(|| format!("Chapter {}", idx + 1)),
            };

            let raw_url = match rule_toc.chapter_url.as_deref() {
                Some(r) if !r.trim().is_empty() => self
                    .engine
                    .select_string(&el_html, r)
                    .map_err(|e| UeeError::Internal(e.to_string()))?
                    .unwrap_or_default(),
                _ => self
                    .engine
                    .select_string(&el_html, "@href")
                    .map_err(|e| UeeError::Internal(e.to_string()))?
                    .unwrap_or_default(),
            };
            let resolved_url = self.engine.resolve_url(base_url, &raw_url);
            let ch_id = resolved_url
                .clone()
                .unwrap_or_else(|| format!("{media_id}#ch-{}", idx + 1));

            let published_at = match rule_toc.update_time.as_deref() {
                Some(r) if !r.trim().is_empty() => self
                    .engine
                    .select_string(&el_html, r)
                    .map_err(|e| UeeError::Internal(e.to_string()))?,
                _ => None,
            };

            chapters.push(Chapter {
                id: ch_id,
                media_id: media_id.to_string(),
                source_id: source_id.to_string(),
                title,
                number: Some((idx + 1) as f64),
                volume: None,
                language: None,
                url: resolved_url,
                published_at,
                scanlator: None,
                metadata: None,
            });
        }
        Ok(chapters)
    }

    async fn load_prefs_map(&self, plugin_id: &str) -> Result<BTreeMap<String, Value>, UeeError> {
        let raw = self.storage.kv_get(plugin_id, PREFS_KV_KEY).await?;
        match raw {
            Some(val) => serde_json::from_value(val)
                .map_err(|e| UeeError::Internal(format!("Corrupt Legado prefs JSON: {e}"))),
            None => Ok(BTreeMap::new()),
        }
    }
}

#[async_trait]
impl EcosystemAdapter for LegadoAdapter {
    fn ecosystem_info(&self) -> EcosystemInfo {
        EcosystemInfo {
            ecosystem_id: ECOSYSTEM_ID.into(),
            display_name: "Legado (Book Source)".into(),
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
        ExecutionModel::RuleEngine {
            dialect: "legado-jsoup".into(),
        }
    }

    fn can_handle_repository(&self, repo_url: Option<&str>, payload: &[u8]) -> bool {
        let url_match = repo_url.is_some_and(|u| {
            let lower = u.to_ascii_lowercase();
            lower.contains("legado") || lower.contains("booksource")
        });
        let payload_match = std::str::from_utf8(payload).is_ok_and(|s| {
            s.contains("bookSourceUrl") && s.contains("bookSourceName")
        });
        url_match || payload_match
    }

    async fn inspect_package(
        &self,
        bytes: &[u8],
        filename_hint: Option<&str>,
    ) -> Result<PackageInspection, UeeError> {
        let checksum_sha256 = hex::encode(Sha256::digest(bytes));
        let format = filename_hint.unwrap_or("json").to_string();
        let mut warnings = Vec::new();
        let mut valid = true;

        match Self::parse_book_sources_payload(bytes) {
            Ok(sources) => {
                if sources.is_empty() {
                    valid = false;
                    warnings.push("Legado book-source array is empty".into());
                }
                for bs in &sources {
                    if bs.search_url.is_none() && bs.explore_url.is_none() {
                        warnings.push(format!(
                            "Source '{}' has neither searchUrl nor exploreUrl",
                            bs.book_source_name
                        ));
                    }
                    if bs.rule_book_info.is_none() {
                        warnings.push(format!(
                            "Source '{}' is missing ruleBookInfo",
                            bs.book_source_name
                        ));
                    }
                    if bs.rule_toc.is_none() {
                        warnings.push(format!(
                            "Source '{}' is missing ruleToc",
                            bs.book_source_name
                        ));
                    }
                    if bs.rule_content.is_none() {
                        warnings.push(format!(
                            "Source '{}' is missing ruleContent",
                            bs.book_source_name
                        ));
                    }
                }
            }
            Err(e) => {
                valid = false;
                warnings.push(e.to_string());
            }
        }

        Ok(PackageInspection {
            ecosystem_id: ECOSYSTEM_ID.into(),
            format,
            checksum_sha256,
            entrypoint: None,
            embedded_assets: vec![],
            valid,
            warnings,
        })
    }

    async fn parse_repository(
        &self,
        repo_url: Option<&str>,
        payload: &[u8],
    ) -> Result<RepositoryParseResult, UeeError> {
        let book_sources = Self::parse_book_sources_payload(payload)?;
        let mut descriptors = Vec::with_capacity(book_sources.len());
        for bs in book_sources {
            descriptors.push(Self::book_source_to_descriptor(bs)?);
        }
        Ok(RepositoryParseResult {
            ecosystem_id: ECOSYSTEM_ID.into(),
            repo_format: "legado-booksource-json".into(),
            repo_url: repo_url.map(str::to_string),
            sources: descriptors,
        })
    }

    async fn parse_manifest(&self, payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
        if let Ok(desc) = serde_json::from_slice::<SourceDescriptor>(payload) {
            if desc.ecosystem_id == ECOSYSTEM_ID {
                return Ok(desc);
            }
        }
        let bs: LegadoBookSource = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid Legado book-source manifest: {e}"))
        })?;
        Self::book_source_to_descriptor(bs)
    }

    fn runtime_requirements(&self) -> Vec<RuntimeRequirement> {
        vec![]
    }

    async fn resolve_dependencies(
        &self,
        _descriptor: &SourceDescriptor,
    ) -> Result<DependencyPlan, UeeError> {
        Ok(DependencyPlan {
            required_artifacts: vec![],
            satisfied: true,
            notes: vec!["Pure-Rust Legado rule engine requires no external runtime artifacts".into()],
        })
    }

    async fn register_source(&self, descriptor: SourceDescriptor) -> Result<(), UeeError> {
        let book_source: LegadoBookSource =
            serde_json::from_value(descriptor.metadata.clone()).map_err(|e| {
                AdapterError::InvalidPayload(format!(
                    "Descriptor metadata is not a valid LegadoBookSource: {e}"
                ))
            })?;
        let plugin_id = Self::plugin_id_for_source(&descriptor.id);
        let source_id = descriptor.id.clone();

        self.sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .insert(
                source_id.clone(),
                RegisteredLegadoSource {
                    descriptor,
                    book_source,
                    plugin_id,
                    active: false,
                },
            );
        self.record_log(format!("Registered Legado source '{source_id}'"));
        Ok(())
    }

    async fn unregister_source(&self, source_id: &str) -> Result<(), UeeError> {
        self.sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?
            .remove(source_id);
        self.record_log(format!("Unregistered Legado source '{source_id}'"));
        Ok(())
    }

    async fn initialize_runtime(&self, source_id: &str) -> Result<PluginState, UeeError> {
        let mut guard = self
            .sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?;
        let entry = guard
            .get_mut(source_id)
            .ok_or_else(|| AdapterError::SourceNotFound(source_id.to_string()))?;
        entry.active = true;
        self.record_log(format!("Initialized Legado rule engine for '{source_id}'"));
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
        let reg = self.get_registered(source_id)?;
        if !reg.active {
            return Err(self.record_error(
                AdapterError::Runtime(format!("Legado source '{source_id}' is not active")).into(),
            ));
        }

        let base_url = reg.descriptor.base_url.as_deref();
        let base_headers = reg.book_source.parsed_headers();

        match operation {
            "getMetadata" => {
                let meta = SourceMetadata {
                    id: reg.descriptor.id.clone(),
                    name: reg.descriptor.name.clone(),
                    version: Some(reg.descriptor.version.clone()),
                    description: reg.book_source.book_source_group.clone(),
                    base_url: reg.descriptor.base_url.clone(),
                    language: reg.descriptor.language.clone(),
                    icon: reg.descriptor.icon_url.clone(),
                    media_types: vec![MediaType::Novel],
                    capabilities: SourceCapabilities {
                        search: reg.book_source.search_url.is_some(),
                        popular: reg.book_source.explore_url.is_some(),
                        latest: reg.book_source.explore_url.is_some(),
                        details: reg.book_source.rule_book_info.is_some(),
                        chapters: reg.book_source.rule_toc.is_some(),
                        content: reg.book_source.rule_content.is_some(),
                        ..Default::default()
                    },
                    status: Some(SourceStatus::Active),
                };
                serde_json::to_value(meta).map_err(|e| UeeError::Internal(e.to_string()))
            }

            "search" => {
                let query = args
                    .get("query")
                    .or_else(|| args.get("key"))
                    .or_else(|| args.get("q"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let page = args.get("page").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                let search_tpl = reg
                    .book_source
                    .search_url
                    .as_deref()
                    .ok_or_else(|| AdapterError::UnsupportedOperation("searchUrl not defined".into()))?;
                let spec = self
                    .engine
                    .build_url(search_tpl, Some(query), page, base_url)
                    .map_err(|e| UeeError::Internal(e.to_string()))?;
                let html = self
                    .fetch_spec(&reg.plugin_id, &spec, &base_headers)
                    .await
                    .map_err(|e| self.record_error(e))?;
                let rule = reg.book_source.rule_search.as_ref().ok_or_else(|| {
                    AdapterError::InvalidPayload("ruleSearch not defined".into())
                })?;
                let items = self.extract_media_list(source_id, base_url, &html, rule)?;
                serde_json::to_value(items).map_err(|e| UeeError::Internal(e.to_string()))
            }

            "getPopular" | "getLatest" | "getLatestUpdates" => {
                let prefer_popular = operation == "getPopular";
                let page = args.get("page").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
                let explore_raw = reg
                    .book_source
                    .explore_url
                    .as_deref()
                    .ok_or_else(|| AdapterError::UnsupportedOperation("exploreUrl not defined".into()))?;
                let selected_tpl = Self::select_explore_entry(explore_raw, prefer_popular)
                    .ok_or_else(|| AdapterError::InvalidPayload("exploreUrl is empty".into()))?;
                let spec = self
                    .engine
                    .build_url(&selected_tpl, None, page, base_url)
                    .map_err(|e| UeeError::Internal(e.to_string()))?;
                let html = self
                    .fetch_spec(&reg.plugin_id, &spec, &base_headers)
                    .await
                    .map_err(|e| self.record_error(e))?;
                let rule = reg
                    .book_source
                    .rule_explore
                    .as_ref()
                    .or(reg.book_source.rule_search.as_ref())
                    .ok_or_else(|| {
                        AdapterError::InvalidPayload("Neither ruleExplore nor ruleSearch defined".into())
                    })?;
                let items = self.extract_media_list(source_id, base_url, &html, rule)?;
                serde_json::to_value(items).map_err(|e| UeeError::Internal(e.to_string()))
            }

            "getDetail" | "getDetails" | "getChapters" => {
                let target = args
                    .get("id")
                    .or_else(|| args.get("url"))
                    .or_else(|| args.get("path"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing id/url/path argument".into()))?;
                let detail_url = self
                    .engine
                    .resolve_url(base_url, target)
                    .unwrap_or_else(|| target.to_string());
                let detail_spec = LegadoUrlSpec {
                    url: detail_url.clone(),
                    method: "GET".into(),
                    body: None,
                    headers: HashMap::new(),
                };
                let detail_html = self
                    .fetch_spec(&reg.plugin_id, &detail_spec, &base_headers)
                    .await
                    .map_err(|e| self.record_error(e))?;

                let info_rule = reg.book_source.rule_book_info.clone().unwrap_or_default();
                let toc_rule = reg.book_source.rule_toc.clone().unwrap_or_default();

                // Resolve optional separate TOC URL (supports `{{@@selector}}` interpolation or direct selector).
                let resolved_toc_url = match info_rule.toc_url.as_deref().map(str::trim) {
                    Some(tpl) if !tpl.is_empty() => {
                        let candidate = if tpl.contains("{{@@") {
                            self.engine
                                .interpolate_rule(&detail_html, tpl)
                                .map_err(|e| UeeError::Internal(e.to_string()))?
                        } else {
                            self.engine
                                .select_string(&detail_html, tpl)
                                .map_err(|e| UeeError::Internal(e.to_string()))?
                                .unwrap_or_default()
                        };
                        if candidate.trim().is_empty() {
                            None
                        } else {
                            self.engine.resolve_url(Some(&detail_url), &candidate)
                        }
                    }
                    _ => None,
                };

                let (toc_base, toc_html) = match resolved_toc_url {
                    Some(ref toc_u) if toc_u != &detail_url => {
                        let toc_spec = LegadoUrlSpec {
                            url: toc_u.clone(),
                            method: "GET".into(),
                            body: None,
                            headers: HashMap::new(),
                        };
                        let fetched = self
                            .fetch_spec(&reg.plugin_id, &toc_spec, &base_headers)
                            .await
                            .map_err(|e| self.record_error(e))?;
                        (toc_u.as_str(), fetched)
                    }
                    _ => (detail_url.as_str(), detail_html.clone()),
                };

                let chapters =
                    self.extract_chapters(source_id, target, Some(toc_base), &toc_html, &toc_rule)?;

                if operation == "getChapters" {
                    return serde_json::to_value(chapters).map_err(|e| UeeError::Internal(e.to_string()));
                }

                let title = match info_rule.name.as_deref() {
                    Some(r) if !r.trim().is_empty() => self
                        .engine
                        .select_string(&detail_html, r)
                        .map_err(|e| UeeError::Internal(e.to_string()))?
                        .unwrap_or_else(|| "Untitled".into()),
                    _ => "Untitled".into(),
                };
                let authors = match info_rule.author.as_deref() {
                    Some(r) if !r.trim().is_empty() => self
                        .engine
                        .select_string(&detail_html, r)
                        .map_err(|e| UeeError::Internal(e.to_string()))?
                        .map(|a| vec![a]),
                    _ => None,
                };
                let description = match info_rule.intro.as_deref() {
                    Some(r) if !r.trim().is_empty() => self
                        .engine
                        .select_string(&detail_html, r)
                        .map_err(|e| UeeError::Internal(e.to_string()))?,
                    _ => None,
                };
                let cover = match info_rule.cover_url.as_deref() {
                    Some(r) if !r.trim().is_empty() => self
                        .engine
                        .select_string(&detail_html, r)
                        .map_err(|e| UeeError::Internal(e.to_string()))?
                        .and_then(|c| self.engine.resolve_url(Some(&detail_url), &c)),
                    _ => None,
                };
                let genres = match info_rule.kind.as_deref() {
                    Some(r) if !r.trim().is_empty() => self
                        .engine
                        .select_string(&detail_html, r)
                        .map_err(|e| UeeError::Internal(e.to_string()))?
                        .map(|k| {
                            k.split([',', '/', '|'])
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect()
                        }),
                    _ => None,
                };

                let detail = MediaDetail {
                    media: Media {
                        id: target.to_string(),
                        source_id: source_id.to_string(),
                        title,
                        alternative_titles: None,
                        cover,
                        description,
                        media_type: MediaType::Novel,
                        url: Some(detail_url),
                        status: None,
                        genres,
                        authors,
                        metadata: None,
                    },
                    chapters: Some(chapters),
                    release_year: None,
                    rating: None,
                    artists: None,
                    publishers: None,
                    tags: None,
                };
                serde_json::to_value(detail).map_err(|e| UeeError::Internal(e.to_string()))
            }

            "getNovelContent" | "getContent" => {
                let target = args
                    .get("id")
                    .or_else(|| args.get("url"))
                    .or_else(|| args.get("path"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing id/url/path argument".into()))?;
                let content_rule = reg.book_source.rule_content.as_ref().ok_or_else(|| {
                    AdapterError::InvalidPayload("ruleContent not defined".into())
                })?;
                let body_rule = content_rule
                    .content
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("@html");

                let mut current_url = self
                    .engine
                    .resolve_url(base_url, target)
                    .unwrap_or_else(|| target.to_string());
                let mut seen_urls = HashSet::new();
                let mut pages = Vec::new();

                for _ in 0..MAX_CONTENT_PAGES {
                    if !seen_urls.insert(current_url.clone()) {
                        break;
                    }
                    let spec = LegadoUrlSpec {
                        url: current_url.clone(),
                        method: "GET".into(),
                        body: None,
                        headers: HashMap::new(),
                    };
                    let html = self
                        .fetch_spec(&reg.plugin_id, &spec, &base_headers)
                        .await
                        .map_err(|e| self.record_error(e))?;

                    let mut chunk = self
                        .engine
                        .select_string(&html, body_rule)
                        .map_err(|e| UeeError::Internal(e.to_string()))?
                        .unwrap_or_default();

                    if let Some(rep_spec) = content_rule.replace_regex.as_deref() {
                        if !rep_spec.trim().is_empty() {
                            chunk = self
                                .engine
                                .apply_replacements(&chunk, rep_spec)
                                .map_err(|e| UeeError::Internal(e.to_string()))?;
                        }
                    }
                    if !chunk.trim().is_empty() {
                        pages.push(chunk);
                    }

                    let Some(next_rule) = content_rule
                        .next_content_url
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                    else {
                        break;
                    };
                    let Some(next_raw) = self
                        .engine
                        .select_string(&html, next_rule)
                        .map_err(|e| UeeError::Internal(e.to_string()))?
                    else {
                        break;
                    };
                    let Some(next_resolved) = self.engine.resolve_url(Some(&current_url), &next_raw)
                    else {
                        break;
                    };
                    if seen_urls.contains(&next_resolved) {
                        break;
                    }
                    current_url = next_resolved;
                }

                let content = Content::Html(HtmlContent {
                    html: pages.join("\n"),
                    base_url: base_url.map(str::to_string),
                });
                serde_json::to_value(content).map_err(|e| UeeError::Internal(e.to_string()))
            }

            "getPreference" => {
                let prefs = self.get_preferences(source_id).await?;
                serde_json::to_value(prefs).map_err(|e| UeeError::Internal(e.to_string()))
            }

            "setPreference" => {
                let key = args
                    .get("key")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| UeeError::Validation("Missing preference key".into()))?;
                let value = args.get("value").cloned().unwrap_or(Value::Null);
                self.set_preference(source_id, key, value).await?;
                Ok(json!({ "ok": true }))
            }

            other => Err(AdapterError::UnsupportedOperation(other.to_string()).into()),
        }
    }

    async fn get_preferences(&self, source_id: &str) -> Result<Vec<PreferenceEntry>, UeeError> {
        let reg = self.get_registered(source_id)?;
        let prefs = self.load_prefs_map(&reg.plugin_id).await?;
        Ok(prefs
            .into_iter()
            .map(|(key, value)| PreferenceEntry {
                key,
                title: None,
                kind: match value {
                    Value::Bool(_) => "switch",
                    Value::Number(_) => "number",
                    Value::String(_) => "text",
                    _ => "json",
                }
                .into(),
                value,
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
        let reg = self.get_registered(source_id)?;
        let mut prefs = self.load_prefs_map(&reg.plugin_id).await?;
        prefs.insert(key.to_string(), value);
        let serialized = serde_json::to_value(&prefs)
            .map_err(|e| UeeError::Internal(format!("Failed serializing prefs: {e}")))?;
        self.storage
            .kv_set(&reg.plugin_id, PREFS_KV_KEY, &serialized, PREFS_QUOTA_BYTES)
            .await
    }

    async fn handle_host_request(
        &self,
        source_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, UeeError> {
        let reg = self.get_registered(source_id)?;
        if method == "network.fetch" {
            return self
                .broker
                .invoke_capability(&reg.plugin_id, "network.fetch", "fetch", params)
                .await;
        }
        Err(AdapterError::UnsupportedOperation(format!(
            "Unsupported host request method '{method}'"
        ))
        .into())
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
        let last_error = self.last_error.read().ok().and_then(|g| g.clone());
        let logs = self.logs.read().map(|g| g.clone()).unwrap_or_default();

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
        let mut guard = self
            .sources
            .write()
            .map_err(|_| UeeError::Internal("sources lock poisoned".into()))?;
        if let Some(entry) = guard.get_mut(source_id) {
            entry.active = false;
        }
        self.record_log(format!("Disposed Legado rule engine for '{source_id}'"));
        Ok(())
    }
}
