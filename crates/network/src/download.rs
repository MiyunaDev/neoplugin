//! Streaming download manager with HTTP Range resume, ETag/Last-Modified validation,
//! SHA-256 checksum verification, atomic finalization, and progress events (ADR-017 Section 13).

use crate::diagnostics::{ConnectivityState, NetworkDiagnostics};
use crate::dns::DnsResolver;
use crate::error::{NetworkError, NetworkErrorCode};
use crate::policy::{NetworkPolicy, RequestContext, RequestPolicyEngine};
use crate::redirect::RedirectPolicy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, Semaphore};
use uuid::Uuid;

/// Download lifecycle state (ADR-017 Section 13.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DownloadState {
    Created,
    Queued,
    Connecting,
    Downloading,
    Paused,
    Retrying,
    Verifying,
    Finalizing,
    Completed,
    Failed,
    Cancelled,
    Expired,
    Blocked,
}

/// Progress event emitted during a download (ADR-017 Section 13.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub download_id: String,
    pub received_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percentage: Option<f64>,
    pub state: DownloadState,
}

/// Request parameters for `DownloadManager::download`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRequest {
    pub url: String,
    pub destination_path: PathBuf,
    pub expected_sha256: Option<String>,
    pub headers: HashMap<String, String>,
    pub resume: bool,
    pub timeout_secs: Option<u64>,
}

impl DownloadRequest {
    pub fn new(url: impl Into<String>, destination_path: impl Into<PathBuf>) -> Self {
        Self {
            url: url.into(),
            destination_path: destination_path.into(),
            expected_sha256: None,
            headers: HashMap::new(),
            resume: true,
            timeout_secs: None,
        }
    }
}

/// Result returned upon successful download completion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadResult {
    pub download_id: String,
    pub destination_path: PathBuf,
    pub bytes_written: u64,
    pub sha256: String,
    pub resumed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PartialMeta {
    etag: Option<String>,
    last_modified: Option<String>,
}

/// Streaming download manager with resume, checksum verification, and cancellation.
#[derive(Clone)]
pub struct DownloadManager {
    client: reqwest::Client,
    semaphores: Arc<std::sync::RwLock<HashMap<String, Arc<Semaphore>>>>,
    cancellations: Arc<std::sync::RwLock<HashMap<String, Arc<AtomicBool>>>>,
    progress_tx: broadcast::Sender<DownloadProgress>,
    diagnostics: NetworkDiagnostics,
}

impl Default for DownloadManager {
    fn default() -> Self {
        Self::new(NetworkDiagnostics::default())
    }
}

impl DownloadManager {
    pub fn new(diagnostics: NetworkDiagnostics) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("failed to build download reqwest client");
        let (progress_tx, _) = broadcast::channel(256);
        Self {
            client,
            semaphores: Arc::new(std::sync::RwLock::new(HashMap::new())),
            cancellations: Arc::new(std::sync::RwLock::new(HashMap::new())),
            progress_tx,
            diagnostics,
        }
    }

    /// Subscribes to `DownloadProgress` events.
    pub fn subscribe_progress(&self) -> broadcast::Receiver<DownloadProgress> {
        self.progress_tx.subscribe()
    }

    /// Requests cancellation of an in-flight download by `download_id`.
    pub fn cancel(&self, download_id: &str) -> bool {
        let guard = self
            .cancellations
            .read()
            .expect("download cancellations lock poisoned");
        if let Some(flag) = guard.get(download_id) {
            flag.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    fn semaphore_for(&self, extension_id: &str, max_downloads: usize) -> Arc<Semaphore> {
        let mut guard = self
            .semaphores
            .write()
            .expect("download semaphores lock poisoned");
        guard
            .entry(extension_id.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(max_downloads.max(1))))
            .clone()
    }

    fn emit_progress(
        &self,
        download_id: &str,
        received_bytes: u64,
        total_bytes: Option<u64>,
        state: DownloadState,
    ) {
        let percentage = total_bytes.and_then(|tot| {
            if tot == 0 {
                None
            } else {
                Some(((received_bytes as f64 / tot as f64) * 100.0).min(100.0))
            }
        });
        let _ = self.progress_tx.send(DownloadProgress {
            download_id: download_id.to_string(),
            received_bytes,
            total_bytes,
            percentage,
            state,
        });
    }

    fn part_and_meta_paths(dest: &Path) -> (PathBuf, PathBuf) {
        let file_name = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download");
        let part_path = dest.with_file_name(format!("{file_name}.part"));
        let meta_path = dest.with_file_name(format!("{file_name}.meta.json"));
        (part_path, meta_path)
    }

    /// Executes a streaming download with permission/SSRF/redirect checks,
    /// HTTP Range resume, SHA-256 verification, and atomic finalization.
    pub async fn download(
        &self,
        ctx: &RequestContext,
        req: DownloadRequest,
        policy: &NetworkPolicy,
        policy_engine: &RequestPolicyEngine,
        dns: &DnsResolver,
    ) -> Result<DownloadResult, NetworkError> {
        if self.diagnostics.connectivity() == ConnectivityState::Offline {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkOffline,
                "Network is offline",
            ));
        }

        let download_id = Uuid::new_v4().to_string();
        self.emit_progress(&download_id, 0, None, DownloadState::Created);

        let mut current_url =
            policy_engine.validate_download_request(ctx, &req.url, &req.headers, policy)?;

        let sem = self.semaphore_for(&ctx.extension_id, policy.max_concurrent_downloads);
        self.emit_progress(&download_id, 0, None, DownloadState::Queued);
        let _permit = sem.acquire_owned().await.map_err(|_| {
            NetworkError::new(
                NetworkErrorCode::NetworkCancelled,
                "Download semaphore closed",
            )
        })?;

        let cancel_flag = Arc::new(AtomicBool::new(false));
        {
            let mut guard = self
                .cancellations
                .write()
                .expect("download cancellations lock poisoned");
            guard.insert(download_id.clone(), cancel_flag.clone());
        }
        self.diagnostics.inc_active_downloads();

        let result = self
            .execute_download(
                &download_id,
                &mut current_url,
                &req,
                policy,
                policy_engine,
                dns,
                &cancel_flag,
            )
            .await;

        self.diagnostics.dec_active_downloads();
        {
            let mut guard = self
                .cancellations
                .write()
                .expect("download cancellations lock poisoned");
            guard.remove(&download_id);
        }

        if result.is_err() && cancel_flag.load(Ordering::SeqCst) {
            self.emit_progress(&download_id, 0, None, DownloadState::Cancelled);
        } else if result.is_err() {
            self.emit_progress(&download_id, 0, None, DownloadState::Failed);
        }

        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_download(
        &self,
        download_id: &str,
        current_url: &mut url::Url,
        req: &DownloadRequest,
        policy: &NetworkPolicy,
        policy_engine: &RequestPolicyEngine,
        dns: &DnsResolver,
        cancel_flag: &AtomicBool,
    ) -> Result<DownloadResult, NetworkError> {
        let (part_path, meta_path) = Self::part_and_meta_paths(&req.destination_path);
        if let Some(parent) = req.destination_path.parent() {
            fs::create_dir_all(parent).await.map_err(|e| {
                NetworkError::new(
                    NetworkErrorCode::NetworkConnectionFailed,
                    format!("Failed creating destination directory: {e}"),
                )
            })?;
        }

        let mut existing_len: u64 = 0;
        let mut stored_meta = PartialMeta::default();
        if req.resume && part_path.exists() {
            if let Ok(meta) = fs::metadata(&part_path).await {
                existing_len = meta.len();
            }
            if let Ok(raw_meta) = fs::read_to_string(&meta_path).await {
                if let Ok(parsed) = serde_json::from_str::<PartialMeta>(&raw_meta) {
                    stored_meta = parsed;
                }
            }
        }

        self.emit_progress(download_id, existing_len, None, DownloadState::Connecting);

        let redirect_policy = RedirectPolicy {
            max_redirects: policy.max_redirects,
            allow_cross_origin: policy.allow_cross_origin_redirect,
            ..RedirectPolicy::default()
        };

        let mut headers = req.headers.clone();
        let timeout = Duration::from_secs(req.timeout_secs.unwrap_or(policy.timeout_secs.max(60)));
        let mut hops = 0usize;

        let mut resp = loop {
            if cancel_flag.load(Ordering::SeqCst) {
                return Err(NetworkError::new(
                    NetworkErrorCode::NetworkCancelled,
                    "Download cancelled",
                ));
            }

            let host = current_url.host_str().unwrap_or_default();
            let port = current_url.port_or_known_default().unwrap_or(80);
            dns.resolve_and_validate(host, port, policy.allow_local_network)
                .await?;

            let mut builder = self.client.get(current_url.clone()).timeout(timeout);
            for (k, v) in &headers {
                builder = builder.header(k, v);
            }
            if existing_len > 0 {
                builder = builder.header("Range", format!("bytes={existing_len}-"));
                if let Some(etag) = &stored_meta.etag {
                    builder = builder.header("If-Range", etag);
                } else if let Some(lm) = &stored_meta.last_modified {
                    builder = builder.header("If-Range", lm);
                }
            }

            let r = builder.send().await.map_err(|e| {
                if e.is_timeout() {
                    NetworkError::new(NetworkErrorCode::NetworkTimeout, format!("Download timed out: {e}"))
                } else {
                    NetworkError::new(
                        NetworkErrorCode::NetworkConnectionFailed,
                        format!("Download request failed: {e}"),
                    )
                }
            })?;

            if r.status().is_redirection() {
                let Some(loc) = r.headers().get("location").and_then(|v| v.to_str().ok()) else {
                    return Err(NetworkError::new(
                        NetworkErrorCode::NetworkRedirectBlocked,
                        "Redirect response missing Location header",
                    ));
                };
                *current_url = redirect_policy
                    .evaluate_hop(
                        current_url,
                        loc,
                        hops,
                        &mut headers,
                        policy,
                        policy_engine,
                        Some(dns),
                    )
                    .await?;
                hops += 1;
                self.diagnostics.record_redirect();
                continue;
            }

            break r;
        };

        let status = resp.status();
        if !status.is_success() {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkInvalidResponse,
                format!("Download failed with HTTP status {}", status.as_u16()),
            ));
        }

        let resp_etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let resp_lm = resp
            .headers()
            .get("last-modified")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        // Validate remote version consistency for Range resume (ADR-017 Section 13.2)
        let validator_matches = match (&stored_meta.etag, &resp_etag) {
            (Some(old), Some(new)) => old == new,
            _ => match (&stored_meta.last_modified, &resp_lm) {
                (Some(old), Some(new)) => old == new,
                (None, _) => true,
                _ => false,
            },
        };

        let resumed = existing_len > 0 && status.as_u16() == 206 && validator_matches;
        let mut received_bytes = if resumed { existing_len } else { 0 };

        let total_bytes = resp.content_length().map(|cl| {
            if resumed {
                existing_len.saturating_add(cl)
            } else {
                cl
            }
        });

        // Persist metadata sidecar
        let new_meta = PartialMeta {
            etag: resp_etag,
            last_modified: resp_lm,
        };
        if let Ok(serialized) = serde_json::to_string(&new_meta) {
            let _ = fs::write(&meta_path, serialized).await;
        }

        let mut file = if resumed {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part_path)
                .await
        } else {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)
                .await
        }
        .map_err(|e| {
            NetworkError::new(
                NetworkErrorCode::NetworkConnectionFailed,
                format!("Failed opening temporary download file: {e}"),
            )
        })?;

        self.emit_progress(
            download_id,
            received_bytes,
            total_bytes,
            DownloadState::Downloading,
        );

        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            NetworkError::new(
                NetworkErrorCode::NetworkConnectionFailed,
                format!("Failed reading download stream: {e}"),
            )
        })? {
            if cancel_flag.load(Ordering::SeqCst) {
                return Err(NetworkError::new(
                    NetworkErrorCode::NetworkCancelled,
                    "Download cancelled",
                ));
            }
            file.write_all(&chunk).await.map_err(|e| {
                NetworkError::new(
                    NetworkErrorCode::NetworkConnectionFailed,
                    format!("Failed writing download chunk: {e}"),
                )
            })?;
            let chunk_len = chunk.len() as u64;
            received_bytes = received_bytes.saturating_add(chunk_len);
            self.diagnostics.add_bytes_transferred(chunk_len);
            self.emit_progress(
                download_id,
                received_bytes,
                total_bytes,
                DownloadState::Downloading,
            );
        }

        file.flush().await.map_err(|e| {
            NetworkError::new(
                NetworkErrorCode::NetworkConnectionFailed,
                format!("Failed flushing download file: {e}"),
            )
        })?;
        drop(file);

        // Verification stage (ADR-017 Section 13.1)
        self.emit_progress(
            download_id,
            received_bytes,
            total_bytes,
            DownloadState::Verifying,
        );
        let computed_sha256 = compute_file_sha256(&part_path).await?;
        if let Some(expected) = &req.expected_sha256 {
            if !computed_sha256.eq_ignore_ascii_case(expected.trim()) {
                let _ = fs::remove_file(&part_path).await;
                let _ = fs::remove_file(&meta_path).await;
                return Err(NetworkError::new(
                    NetworkErrorCode::NetworkInvalidResponse,
                    format!(
                        "Checksum mismatch: expected '{}', got '{computed_sha256}'",
                        expected.trim()
                    ),
                ));
            }
        }

        // Atomic finalization stage
        self.emit_progress(
            download_id,
            received_bytes,
            total_bytes,
            DownloadState::Finalizing,
        );
        if req.destination_path.exists() {
            let _ = fs::remove_file(&req.destination_path).await;
        }
        fs::rename(&part_path, &req.destination_path)
            .await
            .map_err(|e| {
                NetworkError::new(
                    NetworkErrorCode::NetworkConnectionFailed,
                    format!("Failed finalizing download file: {e}"),
                )
            })?;
        let _ = fs::remove_file(&meta_path).await;

        self.emit_progress(
            download_id,
            received_bytes,
            Some(received_bytes),
            DownloadState::Completed,
        );

        Ok(DownloadResult {
            download_id: download_id.to_string(),
            destination_path: req.destination_path.clone(),
            bytes_written: received_bytes,
            sha256: computed_sha256,
            resumed,
        })
    }
}

async fn compute_file_sha256(path: &Path) -> Result<String, NetworkError> {
    let mut file = fs::File::open(path).await.map_err(|e| {
        NetworkError::new(
            NetworkErrorCode::NetworkConnectionFailed,
            format!("Failed opening file for checksum verification: {e}"),
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).await.map_err(|e| {
            NetworkError::new(
                NetworkErrorCode::NetworkConnectionFailed,
                format!("Failed reading file for checksum verification: {e}"),
            )
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}
