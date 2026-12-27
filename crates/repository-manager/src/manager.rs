//! Repository registration, synchronization, caching, and event emission (ADR-008 Section 9, 12, 17, 20).

use crate::error::RepositoryError;
use crate::models::{
    AuthType, RegistryIndex, RepositoryAuth, RepositoryConfig, RepositoryEvent, RepositoryManifest,
    RepositoryState, RepositoryType, SyncResult, SyncStatus, TrustLevel,
};
use crate::signature::{decode_public_key, verify_manifest_signatures};
use crate::time::{is_expired, now_rfc3339, now_unix_secs};
use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED};
use reqwest::StatusCode;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, RwLock};
use tracing::{debug, warn};
use url::Url;

/// Resolves `credential_reference` values into HTTP authentication headers without
/// storing raw secrets inside `RepositoryConfig` (ADR-008 Section 17).
#[async_trait]
pub trait CredentialProvider: Send + Sync {
    async fn resolve_header(
        &self,
        auth: &RepositoryAuth,
    ) -> Result<Option<(String, String)>, RepositoryError>;
}

/// Default credential provider that rejects authenticated repositories unless a
/// host-backed `CredentialProvider` is supplied.
#[derive(Debug, Default)]
pub struct NoopCredentialProvider;

#[async_trait]
impl CredentialProvider for NoopCredentialProvider {
    async fn resolve_header(
        &self,
        auth: &RepositoryAuth,
    ) -> Result<Option<(String, String)>, RepositoryError> {
        match auth.auth_type {
            AuthType::None => Ok(None),
            _ => Err(RepositoryError::Authentication(
                "No CredentialProvider configured to resolve repository credentials".into(),
            )),
        }
    }
}

/// Configuration for `RepositoryManager`.
#[derive(Debug, Clone)]
pub struct RepositoryManagerConfig {
    pub cache_dir: Option<PathBuf>,
    pub request_timeout_secs: u64,
    pub max_retries: u32,
    /// Allow plain `http://` URLs (disabled by default per ADR-008 Section 18; useful for local tests).
    pub allow_insecure_http: bool,
    /// Reject expired manifests with an error instead of returning a warning.
    pub fail_on_expired: bool,
    pub event_channel_capacity: usize,
}

impl Default for RepositoryManagerConfig {
    fn default() -> Self {
        Self {
            cache_dir: None,
            request_timeout_secs: 30,
            max_retries: 2,
            allow_insecure_http: false,
            fail_on_expired: false,
            event_channel_capacity: 128,
        }
    }
}

/// Read-only snapshot of a synced repository for discovery and dependency resolution.
#[derive(Debug, Clone)]
pub struct SyncedRepositorySnapshot {
    pub config: RepositoryConfig,
    pub manifest: RepositoryManifest,
    pub index: RegistryIndex,
    pub trust_level: TrustLevel,
    pub signature_verified: bool,
    pub base_url: String,
}

#[derive(Debug, Clone)]
struct RepositoryEntry {
    config: RepositoryConfig,
    trusted_keys: HashMap<String, [u8; 32]>,
    manifest: Option<RepositoryManifest>,
    index: Option<RegistryIndex>,
    trust_level: TrustLevel,
    signature_verified: bool,
    last_synced_at: Option<String>,
    etag: Option<String>,
    last_modified: Option<String>,
    expired: bool,
}

impl RepositoryEntry {
    fn new(config: RepositoryConfig) -> Result<Self, RepositoryError> {
        let mut trusted_keys = HashMap::new();
        for (key_id, encoded) in &config.trusted_keys {
            trusted_keys.insert(key_id.clone(), decode_public_key(encoded)?);
        }
        Ok(Self {
            config,
            trusted_keys,
            manifest: None,
            index: None,
            trust_level: TrustLevel::Unverified,
            signature_verified: false,
            last_synced_at: None,
            etag: None,
            last_modified: None,
            expired: false,
        })
    }

    fn to_state(&self) -> RepositoryState {
        RepositoryState {
            config: self.config.clone(),
            trust_level: self.trust_level,
            signature_verified: self.signature_verified,
            last_synced_at: self.last_synced_at.clone(),
            etag: self.etag.clone(),
            last_modified: self.last_modified.clone(),
            expired: self.expired,
            has_cached_metadata: self.manifest.is_some() && self.index.is_some(),
        }
    }
}

/// Manages repository configurations, metadata synchronization, caching, and events.
pub struct RepositoryManager {
    config: RepositoryManagerConfig,
    entries: Arc<RwLock<HashMap<String, RepositoryEntry>>>,
    events: broadcast::Sender<RepositoryEvent>,
    http: reqwest::Client,
    credentials: Arc<dyn CredentialProvider>,
}

impl RepositoryManager {
    /// Creates a new `RepositoryManager` with the default `NoopCredentialProvider`.
    pub fn new(config: RepositoryManagerConfig) -> Result<Self, RepositoryError> {
        Self::with_credential_provider(config, Arc::new(NoopCredentialProvider))
    }

    /// Creates a new `RepositoryManager` with a custom `CredentialProvider`.
    pub fn with_credential_provider(
        config: RepositoryManagerConfig,
        credentials: Arc<dyn CredentialProvider>,
    ) -> Result<Self, RepositoryError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(config.request_timeout_secs))
            .build()
            .map_err(|e| RepositoryError::Network(format!("Failed building HTTP client: {e}")))?;
        let (events, _) = broadcast::channel(config.event_channel_capacity.max(16));

        Ok(Self {
            config,
            entries: Arc::new(RwLock::new(HashMap::new())),
            events,
            http,
            credentials,
        })
    }

    /// Subscribes to `RepositoryEvent` notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<RepositoryEvent> {
        self.events.subscribe()
    }

    /// Emits a `RepositoryEvent` to all active subscribers.
    pub fn emit_event(&self, event: RepositoryEvent) {
        let _ = self.events.send(event);
    }

    /// Registers a new repository configuration.
    pub async fn add_repository(&self, config: RepositoryConfig) -> Result<(), RepositoryError> {
        if config.id.trim().is_empty() {
            return Err(RepositoryError::Validation(
                "Repository ID must not be empty".into(),
            ));
        }
        if config.url.trim().is_empty() {
            return Err(RepositoryError::Validation(
                "Repository URL must not be empty".into(),
            ));
        }

        let entry = RepositoryEntry::new(config.clone())?;
        let mut guard = self.entries.write().await;
        if guard.contains_key(&config.id) {
            return Err(RepositoryError::AlreadyExists(config.id));
        }
        guard.insert(config.id, entry);
        Ok(())
    }

    /// Removes a registered repository by ID.
    pub async fn remove_repository(&self, repository_id: &str) -> Result<(), RepositoryError> {
        let mut guard = self.entries.write().await;
        guard
            .remove(repository_id)
            .map(|_| ())
            .ok_or_else(|| RepositoryError::NotFound(repository_id.to_string()))
    }

    /// Enables a repository without altering its configuration or cached metadata.
    pub async fn enable_repository(&self, repository_id: &str) -> Result<(), RepositoryError> {
        let mut guard = self.entries.write().await;
        let entry = guard
            .get_mut(repository_id)
            .ok_or_else(|| RepositoryError::NotFound(repository_id.to_string()))?;
        entry.config.enabled = true;
        Ok(())
    }

    /// Disables a repository without removing its configuration or installed extensions.
    pub async fn disable_repository(&self, repository_id: &str) -> Result<(), RepositoryError> {
        let mut guard = self.entries.write().await;
        let entry = guard
            .get_mut(repository_id)
            .ok_or_else(|| RepositoryError::NotFound(repository_id.to_string()))?;
        entry.config.enabled = false;
        Ok(())
    }

    /// Lists all registered repositories and their current sync/trust state.
    pub async fn list_repositories(&self) -> Vec<RepositoryState> {
        let guard = self.entries.read().await;
        let mut states: Vec<RepositoryState> = guard.values().map(RepositoryEntry::to_state).collect();
        states.sort_by(|a, b| {
            b.config
                .priority
                .cmp(&a.config.priority)
                .then_with(|| a.config.id.cmp(&b.config.id))
        });
        states
    }

    /// Returns the state of a single repository.
    pub async fn get_repository(&self, repository_id: &str) -> Result<RepositoryState, RepositoryError> {
        let guard = self.entries.read().await;
        guard
            .get(repository_id)
            .map(RepositoryEntry::to_state)
            .ok_or_else(|| RepositoryError::NotFound(repository_id.to_string()))
    }

    /// Registers an additional trusted Ed25519 public key for a repository.
    pub async fn add_trusted_key(
        &self,
        repository_id: &str,
        key_id: impl Into<String>,
        public_key: [u8; 32],
    ) -> Result<(), RepositoryError> {
        let mut guard = self.entries.write().await;
        let entry = guard
            .get_mut(repository_id)
            .ok_or_else(|| RepositoryError::NotFound(repository_id.to_string()))?;
        entry.trusted_keys.insert(key_id.into(), public_key);
        Ok(())
    }

    /// Returns snapshots of all enabled repositories that have valid synced/cached metadata.
    pub async fn synced_snapshots(&self) -> Vec<SyncedRepositorySnapshot> {
        let guard = self.entries.read().await;
        guard
            .values()
            .filter(|e| e.config.enabled)
            .filter_map(|e| {
                Some(SyncedRepositorySnapshot {
                    config: e.config.clone(),
                    manifest: e.manifest.clone()?,
                    index: e.index.clone()?,
                    trust_level: e.trust_level,
                    signature_verified: e.signature_verified,
                    base_url: e.config.url.clone(),
                })
            })
            .collect()
    }

    /// Synchronizes a single repository by ID, supporting local directories and remote HTTP(S)
    /// with conditional requests (`ETag` / `If-Modified-Since`) and offline cache fallback.
    pub async fn sync_repository(&self, repository_id: &str) -> Result<SyncResult, RepositoryError> {
        let snapshot = {
            let guard = self.entries.read().await;
            guard
                .get(repository_id)
                .cloned()
                .ok_or_else(|| RepositoryError::NotFound(repository_id.to_string()))?
        };

        if !snapshot.config.enabled {
            return Ok(SyncResult {
                repository_id: repository_id.to_string(),
                status: SyncStatus::SkippedDisabled,
                synced_at: snapshot.last_synced_at,
                expires_at: snapshot.manifest.as_ref().and_then(|m| m.expires_at.clone()),
                expired: snapshot.expired,
                signature_verified: snapshot.signature_verified,
                trust_level: snapshot.trust_level,
                extension_count: snapshot.index.as_ref().map(|i| i.extensions.len()).unwrap_or(0),
                warning: Some("Repository is disabled".to_string()),
            });
        }

        self.emit_event(RepositoryEvent::SyncStarted {
            repository_id: repository_id.to_string(),
        });

        let outcome = match snapshot.config.repo_type {
            RepositoryType::Local => self.sync_local(&snapshot).await,
            RepositoryType::Remote | RepositoryType::Private => self.sync_remote(&snapshot).await,
        };

        match outcome {
            Ok(fetched) => {
                let mut guard = self.entries.write().await;
                let entry = guard
                    .get_mut(repository_id)
                    .ok_or_else(|| RepositoryError::NotFound(repository_id.to_string()))?;

                let synced_at = now_rfc3339();
                entry.last_synced_at = Some(synced_at.clone());

                match fetched {
                    FetchOutcome::NotModified => {
                        let expired = entry
                            .manifest
                            .as_ref()
                            .map(|m| is_expired(m.expires_at.as_deref(), now_unix_secs()))
                            .transpose()?
                            .unwrap_or(false);
                        entry.expired = expired;
                        let ext_count = entry.index.as_ref().map(|i| i.extensions.len()).unwrap_or(0);
                        let expires_at = entry.manifest.as_ref().and_then(|m| m.expires_at.clone());
                        let warning = if expired {
                            Some("Cached repository metadata is expired".to_string())
                        } else {
                            None
                        };

                        self.emit_event(RepositoryEvent::SyncCompleted {
                            repository_id: repository_id.to_string(),
                        });

                        Ok(SyncResult {
                            repository_id: repository_id.to_string(),
                            status: SyncStatus::NotModified,
                            synced_at: Some(synced_at),
                            expires_at,
                            expired,
                            signature_verified: entry.signature_verified,
                            trust_level: entry.trust_level,
                            extension_count: ext_count,
                            warning,
                        })
                    }
                    FetchOutcome::Updated {
                        manifest,
                        index,
                        etag,
                        last_modified,
                        signature_verified,
                        trust_level,
                        expired,
                        warning,
                    } => {
                        let ext_count = index.extensions.len();
                        let expires_at = manifest.expires_at.clone();

                        if let Some(ref cache_root) = self.config.cache_dir {
                            if let Err(e) = persist_cache(cache_root, repository_id, &manifest, &index).await {
                                warn!(repository_id, error = %e, "Failed persisting repository cache");
                            }
                        }

                        entry.manifest = Some(manifest);
                        entry.index = Some(index);
                        if etag.is_some() {
                            entry.etag = etag;
                        }
                        if last_modified.is_some() {
                            entry.last_modified = last_modified;
                        }
                        entry.signature_verified = signature_verified;
                        entry.trust_level = trust_level;
                        entry.expired = expired;

                        self.emit_event(RepositoryEvent::SyncCompleted {
                            repository_id: repository_id.to_string(),
                        });

                        Ok(SyncResult {
                            repository_id: repository_id.to_string(),
                            status: SyncStatus::Updated,
                            synced_at: Some(synced_at),
                            expires_at,
                            expired,
                            signature_verified,
                            trust_level,
                            extension_count: ext_count,
                            warning,
                        })
                    }
                }
            }
            Err(err) => {
                let err_msg = err.to_string();
                self.emit_event(RepositoryEvent::SyncFailed {
                    repository_id: repository_id.to_string(),
                    error: err_msg.clone(),
                });

                // Offline cache fallback: preserve last valid metadata if available (ADR-008 Section 12.1).
                let guard = self.entries.read().await;
                if let Some(entry) = guard.get(repository_id) {
                    if let (Some(ref manifest), Some(ref index)) = (&entry.manifest, &entry.index) {
                        let expired = is_expired(manifest.expires_at.as_deref(), now_unix_secs())
                            .unwrap_or(true);
                        return Ok(SyncResult {
                            repository_id: repository_id.to_string(),
                            status: SyncStatus::CachedFallback,
                            synced_at: entry.last_synced_at.clone(),
                            expires_at: manifest.expires_at.clone(),
                            expired,
                            signature_verified: entry.signature_verified,
                            trust_level: entry.trust_level,
                            extension_count: index.extensions.len(),
                            warning: Some(format!("Sync failed, using cached metadata: {err_msg}")),
                        });
                    }
                }

                Err(err)
            }
        }
    }

    /// Synchronizes all enabled repositories.
    pub async fn sync_all(&self) -> Vec<Result<SyncResult, RepositoryError>> {
        let ids: Vec<String> = {
            let guard = self.entries.read().await;
            guard
                .values()
                .filter(|e| e.config.enabled)
                .map(|e| e.config.id.clone())
                .collect()
        };

        let mut results = Vec::with_capacity(ids.len());
        for id in ids {
            results.push(self.sync_repository(&id).await);
        }
        results
    }

    /// Stores a normalized manifest and registry index parsed from an external ecosystem
    /// repository, marking it as unverified and emitting `RepositoryEvent::SyncCompleted`.
    pub async fn sync_external_index(
        &self,
        repo_id: &str,
        manifest: RepositoryManifest,
        index: RegistryIndex,
    ) -> Result<SyncResult, RepositoryError> {
        validate_index(&index)?;

        let mut guard = self.entries.write().await;
        let entry = guard
            .get_mut(repo_id)
            .ok_or_else(|| RepositoryError::NotFound(repo_id.to_string()))?;

        let synced_at = now_rfc3339();
        let ext_count = index.extensions.len();
        let expires_at = manifest.expires_at.clone();

        if let Some(ref cache_root) = self.config.cache_dir {
            if let Err(e) = persist_cache(cache_root, repo_id, &manifest, &index).await {
                warn!(repository_id = repo_id, error = %e, "Failed persisting repository cache");
            }
        }

        entry.manifest = Some(manifest);
        entry.index = Some(index);
        entry.last_synced_at = Some(synced_at.clone());
        entry.trust_level = TrustLevel::Unverified;
        entry.signature_verified = false;
        entry.expired = false;

        self.emit_event(RepositoryEvent::SyncCompleted {
            repository_id: repo_id.to_string(),
        });

        Ok(SyncResult {
            repository_id: repo_id.to_string(),
            status: SyncStatus::Updated,
            synced_at: Some(synced_at),
            expires_at,
            expired: false,
            signature_verified: false,
            trust_level: TrustLevel::Unverified,
            extension_count: ext_count,
            warning: None,
        })
    }

    async fn sync_local(&self, entry: &RepositoryEntry) -> Result<FetchOutcome, RepositoryError> {
        let base_path = resolve_local_path(&entry.config.url)?;
        let (manifest_path, base_dir) = if base_path.is_dir() {
            let repo_json = base_path.join("repository.json");
            let manifest_json = base_path.join("manifest.json");
            if repo_json.exists() {
                (repo_json, base_path.clone())
            } else if manifest_json.exists() {
                (manifest_json, base_path.clone())
            } else {
                return Err(RepositoryError::Io(format!(
                    "Local repository directory '{}' missing repository.json or manifest.json",
                    base_path.display()
                )));
            }
        } else {
            let parent = base_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            (base_path, parent)
        };

        let manifest_bytes = tokio::fs::read(&manifest_path).await.map_err(|e| {
            RepositoryError::Io(format!(
                "Failed reading local manifest '{}': {e}",
                manifest_path.display()
            ))
        })?;
        let manifest: RepositoryManifest = serde_json::from_slice(&manifest_bytes).map_err(|e| {
            RepositoryError::Validation(format!("Invalid repository manifest JSON: {e}"))
        })?;

        let (sig_result, expired, mut warning) =
            self.validate_manifest(&entry.config, &entry.trusted_keys, &manifest)?;

        let index_path = resolve_local_index_path(&base_dir, &manifest.index.url)?;
        let index_bytes = tokio::fs::read(&index_path).await.map_err(|e| {
            RepositoryError::Io(format!(
                "Failed reading local index '{}': {e}",
                index_path.display()
            ))
        })?;
        let index: RegistryIndex = serde_json::from_slice(&index_bytes)
            .map_err(|e| RepositoryError::Validation(format!("Invalid registry index JSON: {e}")))?;
        validate_index(&index)?;

        if expired && warning.is_none() {
            warning = Some("Repository metadata is expired".to_string());
        }

        Ok(FetchOutcome::Updated {
            manifest,
            index,
            etag: None,
            last_modified: None,
            signature_verified: sig_result.verified,
            trust_level: sig_result.trust_level,
            expired,
            warning,
        })
    }

    async fn sync_remote(&self, entry: &RepositoryEntry) -> Result<FetchOutcome, RepositoryError> {
        let manifest_url = Url::parse(&entry.config.url).map_err(|e| {
            RepositoryError::Validation(format!("Invalid repository URL '{}': {e}", entry.config.url))
        })?;

        if manifest_url.scheme() != "https" {
            if !(self.config.allow_insecure_http && manifest_url.scheme() == "http") {
                return Err(RepositoryError::Security(format!(
                    "Remote repository '{}' must use HTTPS",
                    entry.config.id
                )));
            }
        }

        let auth_headers = self.build_auth_headers(entry.config.auth.as_ref()).await?;

        let mut req_headers = auth_headers.clone();
        if let Some(ref etag) = entry.etag {
            if let Ok(val) = HeaderValue::from_str(etag) {
                req_headers.insert(IF_NONE_MATCH, val);
            }
        }
        if let Some(ref lm) = entry.last_modified {
            if let Ok(val) = HeaderValue::from_str(lm) {
                req_headers.insert(IF_MODIFIED_SINCE, val);
            }
        }

        let resp = self
            .send_with_retries(manifest_url.as_str(), &req_headers)
            .await?;

        if resp.status() == StatusCode::NOT_MODIFIED {
            debug!(repository_id = %entry.config.id, "Repository manifest not modified (304)");
            return Ok(FetchOutcome::NotModified);
        }

        if !resp.status().is_success() {
            return Err(RepositoryError::Network(format!(
                "HTTP {} fetching manifest from '{}'",
                resp.status(),
                manifest_url
            )));
        }

        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(ToString::to_string);
        let last_modified = resp
            .headers()
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(ToString::to_string);

        let manifest: RepositoryManifest = resp.json().await.map_err(|e| {
            RepositoryError::Validation(format!("Failed parsing remote manifest JSON: {e}"))
        })?;

        let (sig_result, expired, mut warning) =
            self.validate_manifest(&entry.config, &entry.trusted_keys, &manifest)?;

        let index_url = manifest_url.join(&manifest.index.url).map_err(|e| {
            RepositoryError::Validation(format!(
                "Invalid index URL '{}' relative to '{}': {e}",
                manifest.index.url, manifest_url
            ))
        })?;

        if index_url.scheme() != "https" && !self.config.allow_insecure_http {
            return Err(RepositoryError::Security(
                "Registry index URL must use HTTPS".into(),
            ));
        }

        let index_resp = self
            .send_with_retries(index_url.as_str(), &auth_headers)
            .await?;
        if !index_resp.status().is_success() {
            return Err(RepositoryError::Network(format!(
                "HTTP {} fetching registry index from '{}'",
                index_resp.status(),
                index_url
            )));
        }

        let index: RegistryIndex = index_resp.json().await.map_err(|e| {
            RepositoryError::Validation(format!("Failed parsing remote registry index JSON: {e}"))
        })?;
        validate_index(&index)?;

        if expired && warning.is_none() {
            warning = Some("Repository metadata is expired".to_string());
        }

        Ok(FetchOutcome::Updated {
            manifest,
            index,
            etag,
            last_modified,
            signature_verified: sig_result.verified,
            trust_level: sig_result.trust_level,
            expired,
            warning,
        })
    }

    async fn build_auth_headers(
        &self,
        auth: Option<&RepositoryAuth>,
    ) -> Result<HeaderMap, RepositoryError> {
        let mut headers = HeaderMap::new();
        let Some(auth_cfg) = auth else {
            return Ok(headers);
        };
        if let Some((name, value)) = self.credentials.resolve_header(auth_cfg).await? {
            let header_name = HeaderName::from_bytes(name.as_bytes()).map_err(|e| {
                RepositoryError::Authentication(format!("Invalid auth header name '{name}': {e}"))
            })?;
            let header_val = HeaderValue::from_str(&value).map_err(|e| {
                RepositoryError::Authentication(format!("Invalid auth header value: {e}"))
            })?;
            headers.insert(header_name, header_val);
        }
        Ok(headers)
    }

    async fn send_with_retries(
        &self,
        url: &str,
        headers: &HeaderMap,
    ) -> Result<reqwest::Response, RepositoryError> {
        let mut last_err: Option<RepositoryError> = None;
        for attempt in 0..=self.config.max_retries {
            match self.http.get(url).headers(headers.clone()).send().await {
                Ok(resp) => {
                    if resp.status().is_server_error() && attempt < self.config.max_retries {
                        tokio::time::sleep(Duration::from_millis(100 * (attempt as u64 + 1))).await;
                        continue;
                    }
                    return Ok(resp);
                }
                Err(e) => {
                    last_err = Some(RepositoryError::Network(format!(
                        "Request to '{url}' failed: {e}"
                    )));
                    if attempt < self.config.max_retries {
                        tokio::time::sleep(Duration::from_millis(100 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| RepositoryError::Network("Unknown network error".into())))
    }

    fn validate_manifest(
        &self,
        config: &RepositoryConfig,
        trusted_keys: &HashMap<String, [u8; 32]>,
        manifest: &RepositoryManifest,
    ) -> Result<(crate::signature::SignatureVerification, bool, Option<String>), RepositoryError> {
        if manifest.schema_version.trim().is_empty()
            || manifest.repository.id.trim().is_empty()
            || manifest.repository.name.trim().is_empty()
            || manifest.generated_at.trim().is_empty()
            || manifest.index.url.trim().is_empty()
        {
            return Err(RepositoryError::Validation(
                "Repository manifest is missing required fields".into(),
            ));
        }

        if manifest.repository.id != config.id {
            return Err(RepositoryError::Security(format!(
                "Repository identity mismatch: configured '{}', manifest claims '{}'",
                config.id, manifest.repository.id
            )));
        }

        let sig_result = verify_manifest_signatures(manifest, trusted_keys, config.trust_policy)?;
        let expired = is_expired(manifest.expires_at.as_deref(), now_unix_secs())?;

        if expired && self.config.fail_on_expired {
            return Err(RepositoryError::Expired(
                manifest.expires_at.clone().unwrap_or_default(),
            ));
        }

        let warning = sig_result.warning.clone();
        Ok((sig_result, expired, warning))
    }
}

enum FetchOutcome {
    NotModified,
    Updated {
        manifest: RepositoryManifest,
        index: RegistryIndex,
        etag: Option<String>,
        last_modified: Option<String>,
        signature_verified: bool,
        trust_level: TrustLevel,
        expired: bool,
        warning: Option<String>,
    },
}

fn validate_index(index: &RegistryIndex) -> Result<(), RepositoryError> {
    if index.schema_version.trim().is_empty() {
        return Err(RepositoryError::Validation(
            "Registry index missing schemaVersion".into(),
        ));
    }
    for ext in &index.extensions {
        if ext.id.trim().is_empty() || ext.name.trim().is_empty() {
            return Err(RepositoryError::Validation(
                "Registry index contains extension with empty id or name".into(),
            ));
        }
    }
    Ok(())
}

fn resolve_local_path(raw_url: &str) -> Result<PathBuf, RepositoryError> {
    if raw_url.starts_with("file://") {
        let parsed = Url::parse(raw_url).map_err(|e| {
            RepositoryError::Validation(format!("Invalid file:// URL '{raw_url}': {e}"))
        })?;
        parsed.to_file_path().map_err(|_| {
            RepositoryError::Validation(format!("Cannot convert '{raw_url}' to local file path"))
        })
    } else {
        Ok(PathBuf::from(raw_url))
    }
}

fn resolve_local_index_path(base_dir: &Path, index_rel: &str) -> Result<PathBuf, RepositoryError> {
    if !uee_core::is_safe_relative_path(index_rel) {
        return Err(RepositoryError::Security(format!(
            "Unsafe relative index path: '{index_rel}'"
        )));
    }
    Ok(base_dir.join(index_rel))
}

async fn persist_cache(
    cache_root: &Path,
    repository_id: &str,
    manifest: &RepositoryManifest,
    index: &RegistryIndex,
) -> Result<(), RepositoryError> {
    if !uee_core::is_safe_relative_path(repository_id) {
        return Err(RepositoryError::Security(format!(
            "Unsafe repository ID for cache path: '{repository_id}'"
        )));
    }
    let repo_dir = cache_root.join("repositories").join(repository_id);
    tokio::fs::create_dir_all(&repo_dir)
        .await
        .map_err(|e| RepositoryError::Io(format!("Failed creating cache dir: {e}")))?;

    let manifest_bytes = serde_json::to_vec_pretty(manifest)
        .map_err(|e| RepositoryError::Validation(format!("Failed serializing manifest cache: {e}")))?;
    let index_bytes = serde_json::to_vec_pretty(index)
        .map_err(|e| RepositoryError::Validation(format!("Failed serializing index cache: {e}")))?;

    tokio::fs::write(repo_dir.join("manifest.json"), manifest_bytes)
        .await
        .map_err(|e| RepositoryError::Io(format!("Failed writing manifest cache: {e}")))?;
    tokio::fs::write(repo_dir.join("index.json"), index_bytes)
        .await
        .map_err(|e| RepositoryError::Io(format!("Failed writing index cache: {e}")))?;

    Ok(())
}
