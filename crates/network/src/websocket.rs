//! WebSocket session management, policy enforcement, and quotas (ADR-017 Section 12).

use crate::dns::DnsResolver;
use crate::error::{NetworkError, NetworkErrorCode};
use crate::policy::{NetworkPolicy, RequestContext, RequestPolicyEngine};
use crate::proxy::{ProxyConfig, ProxyManager, ProxyType};
use crate::tls::{ExtensionTlsRequest, TlsManager};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{Notify, RwLock, Semaphore};
use url::Url;
use uuid::Uuid;

/// Lifecycle state of a managed WebSocket session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WebSocketState {
    Connecting,
    Open,
    Closing,
    Closed,
}

/// Configuration for a WebSocket connection (ADR-017 Section 12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebSocketConfig {
    pub url: String,
    pub headers: HashMap<String, String>,
    pub subprotocols: Vec<String>,
    pub connect_timeout_secs: u64,
    pub idle_timeout_secs: u64,
    pub ping_interval_secs: u64,
    pub max_message_bytes: usize,
    pub max_connections_per_extension: usize,
}

impl Default for WebSocketConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            headers: HashMap::new(),
            subprotocols: Vec::new(),
            connect_timeout_secs: 10,
            idle_timeout_secs: 60,
            ping_interval_secs: 30,
            max_message_bytes: 1024 * 1024,
            max_connections_per_extension: 4,
        }
    }
}

/// Handle representing an active or closed WebSocket session.
#[derive(Clone)]
pub struct WebSocketSession {
    pub id: String,
    pub extension_id: String,
    pub url: Url,
    pub max_message_bytes: usize,
    state: Arc<RwLock<WebSocketState>>,
    cancel_notify: Arc<Notify>,
    _permit: Arc<tokio::sync::OwnedSemaphorePermit>,
}

impl WebSocketSession {
    pub async fn state(&self) -> WebSocketState {
        *self.state.read().await
    }

    pub async fn set_state(&self, new_state: WebSocketState) {
        let mut guard = self.state.write().await;
        *guard = new_state;
    }

    /// Validates an outgoing/incoming WebSocket message size against `max_message_bytes`.
    pub fn validate_message_size(&self, payload_len: usize) -> Result<(), NetworkError> {
        if payload_len > self.max_message_bytes {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkResponseTooLarge,
                format!(
                    "WebSocket message size ({payload_len} bytes) exceeds limit ({} bytes)",
                    self.max_message_bytes
                ),
            ));
        }
        Ok(())
    }

    /// Cancels and closes the WebSocket session.
    pub async fn close(&self) {
        self.set_state(WebSocketState::Closed).await;
        self.cancel_notify.notify_waiters();
    }
}

/// Manages WebSocket handshakes, quotas, proxy compatibility, and cancellation.
#[derive(Clone, Default)]
pub struct WebSocketManager {
    semaphores: Arc<std::sync::RwLock<HashMap<String, Arc<Semaphore>>>>,
    sessions: Arc<RwLock<HashMap<String, WebSocketSession>>>,
}

impl WebSocketManager {
    pub fn new() -> Self {
        Self::default()
    }

    fn semaphore_for(&self, extension_id: &str, max_conns: usize) -> Arc<Semaphore> {
        let mut guard = self.semaphores.write().expect("ws semaphores lock poisoned");
        guard
            .entry(extension_id.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(max_conns.max(1))))
            .clone()
    }

    /// Validates proxy compatibility with WebSocket (ADR-017 Section 12).
    pub fn check_proxy_compatibility(proxy: Option<&ProxyConfig>) -> Result<(), NetworkError> {
        if let Some(cfg) = proxy {
            if cfg.enabled && cfg.proxy_type != ProxyType::Direct && cfg.proxy_type != ProxyType::System {
                ProxyManager::validate_proxy_config(cfg)?;
            }
        }
        Ok(())
    }

    /// Opens a validated WebSocket session after checking `network.websocket`,
    /// domain allowlist, SSRF/DNS, TLS, proxy compatibility, and per-extension quotas.
    #[allow(clippy::too_many_arguments)]
    pub async fn open_session(
        &self,
        ctx: &RequestContext,
        config: WebSocketConfig,
        policy: &NetworkPolicy,
        policy_engine: &RequestPolicyEngine,
        dns: &DnsResolver,
        tls: &TlsManager,
        proxy: Option<&ProxyConfig>,
        ext_tls: Option<ExtensionTlsRequest>,
    ) -> Result<WebSocketSession, NetworkError> {
        let validated_url =
            policy_engine.validate_websocket_request(ctx, &config.url, &config.headers, policy)?;

        let _tls_cfg = tls.validate_request_tls(ctx.is_production_extension, ext_tls)?;
        Self::check_proxy_compatibility(proxy)?;

        let host = validated_url.host_str().unwrap_or_default();
        let default_port = if validated_url.scheme() == "wss" { 443 } else { 80 };
        let port = validated_url.port().unwrap_or(default_port);

        if proxy.is_none() || !proxy.is_some_and(|p| p.remote_dns) {
            dns.resolve_and_validate(host, port, policy.allow_local_network)
                .await?;
        }

        let sem = self.semaphore_for(&ctx.extension_id, config.max_connections_per_extension);
        let permit = sem.try_acquire_owned().map_err(|_| {
            NetworkError::new(
                NetworkErrorCode::NetworkRateLimited,
                format!(
                    "WebSocket connection quota exceeded for extension '{}'",
                    ctx.extension_id
                ),
            )
        })?;

        let session = WebSocketSession {
            id: Uuid::new_v4().to_string(),
            extension_id: ctx.extension_id.clone(),
            url: validated_url,
            max_message_bytes: config.max_message_bytes,
            state: Arc::new(RwLock::new(WebSocketState::Open)),
            cancel_notify: Arc::new(Notify::new()),
            _permit: Arc::new(permit),
        };

        let mut guard = self.sessions.write().await;
        guard.insert(session.id.clone(), session.clone());
        Ok(session)
    }

    pub async fn close_session(&self, session_id: &str) -> bool {
        let session = {
            let mut guard = self.sessions.write().await;
            guard.remove(session_id)
        };
        if let Some(s) = session {
            s.close().await;
            true
        } else {
            false
        }
    }

    pub async fn active_session_count(&self) -> usize {
        self.sessions.read().await.len()
    }
}
