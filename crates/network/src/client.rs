//! Centralized Network Service and pooled HTTP Client Manager (ADR-017 Section 3 & 5).

use crate::diagnostics::{ConnectivityState, NetworkDiagnostics};
use crate::dns::DnsResolver;
use crate::download::{DownloadManager, DownloadProgress, DownloadRequest, DownloadResult};
use crate::error::{NetworkError, NetworkErrorCode};
use crate::middleware::{
    redact_url_query, DefaultNormalizationMiddleware, NetworkMiddlewarePipeline,
};
use crate::policy::{NetworkPolicy, RequestContext, RequestPolicyEngine};
use crate::proxy::{ProxyConfig, ProxyCredentials, ProxyManager};
use crate::redirect::RedirectPolicy;
use crate::retry::RetryPolicy;
use crate::tls::{ExtensionTlsRequest, MinTlsVersion, TlsConfig, TlsManager};
use crate::types::{HttpRequest, HttpResponse, RequestBody};
use crate::websocket::{WebSocketConfig, WebSocketManager, WebSocketSession};
use reqwest::cookie::Jar;
use reqwest::Client;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Semaphore};
use tracing::debug;

/// Pool key isolating HTTP clients by security context, proxy, and TLS/policy settings (ADR-017 Section 5.2).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ClientPoolKey {
    pub extension_id: String,
    pub source_instance_id: Option<String>,
    pub proxy_id: Option<String>,
    pub verify_certificates: bool,
    pub verify_hostname: bool,
    pub min_tls_version: MinTlsVersion,
}

#[derive(Clone)]
struct PooledClientEntry {
    client: Client,
    jar: Arc<Jar>,
}

/// Manages pooled `reqwest::Client` instances with keep-alive, connection reuse, and per-scope concurrency limits.
#[derive(Clone, Default)]
pub struct HttpClientManager {
    pool: Arc<RwLock<HashMap<ClientPoolKey, PooledClientEntry>>>,
    ext_semaphores: Arc<RwLock<HashMap<String, Arc<Semaphore>>>>,
    instance_semaphores: Arc<RwLock<HashMap<String, Arc<Semaphore>>>>,
}

impl HttpClientManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pool_size(&self) -> usize {
        self.pool.read().expect("client pool lock poisoned").len()
    }

    fn extension_semaphore(&self, extension_id: &str, max_concurrent: usize) -> Arc<Semaphore> {
        let mut guard = self
            .ext_semaphores
            .write()
            .expect("ext semaphores lock poisoned");
        guard
            .entry(extension_id.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(max_concurrent.max(1))))
            .clone()
    }

    fn instance_semaphore(&self, instance_id: &str, max_concurrent: usize) -> Arc<Semaphore> {
        let mut guard = self
            .instance_semaphores
            .write()
            .expect("instance semaphores lock poisoned");
        guard
            .entry(instance_id.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(max_concurrent.max(1))))
            .clone()
    }

    fn get_or_build_client(
        &self,
        key: ClientPoolKey,
        policy: &NetworkPolicy,
        tls_manager: &TlsManager,
        tls_config: &TlsConfig,
        proxy: Option<&ProxyConfig>,
        proxy_creds: Option<&ProxyCredentials>,
    ) -> Result<PooledClientEntry, NetworkError> {
        {
            let guard = self.pool.read().expect("client pool lock poisoned");
            if let Some(entry) = guard.get(&key) {
                return Ok(entry.clone());
            }
        }

        let jar = Arc::new(Jar::default());
        let mut builder = Client::builder()
            .cookie_provider(jar.clone())
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(policy.connect_timeout_secs.max(1)))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(policy.max_concurrent_requests.max(2));

        builder = tls_manager.apply_to_client_builder(builder, tls_config)?;
        builder = ProxyManager::apply_to_client_builder(builder, proxy, proxy_creds)?;

        let client = builder.build().map_err(|e| {
            NetworkError::new(
                NetworkErrorCode::NetworkConnectionFailed,
                format!("Failed building HTTP client: {e}"),
            )
        })?;

        let entry = PooledClientEntry { client, jar };
        let mut guard = self.pool.write().expect("client pool lock poisoned");
        let existing = guard.entry(key).or_insert_with(|| entry.clone());
        Ok(existing.clone())
    }

    /// Clears cookies for a specific extension/instance pool entry.
    pub fn clear_cookies(&self, extension_id: &str) {
        let mut guard = self.pool.write().expect("client pool lock poisoned");
        guard.retain(|k, _| k.extension_id != extension_id);
    }

    pub fn jar_for(&self, key: &ClientPoolKey) -> Option<Arc<Jar>> {
        self.pool
            .read()
            .expect("client pool lock poisoned")
            .get(key)
            .map(|e| e.jar.clone())
    }
}

/// Centralized Network Service facade (ADR-017 Section 3).
#[derive(Clone)]
pub struct NetworkService {
    pub clients: HttpClientManager,
    pub policy_engine: RequestPolicyEngine,
    pub dns: DnsResolver,
    pub tls: TlsManager,
    pub proxy: ProxyManager,
    pub redirect_policy: RedirectPolicy,
    pub retry_policy: RetryPolicy,
    pub pipeline: NetworkMiddlewarePipeline,
    pub websocket: WebSocketManager,
    pub download: DownloadManager,
    pub diagnostics: NetworkDiagnostics,
}

impl Default for NetworkService {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkService {
    pub fn new() -> Self {
        let diagnostics = NetworkDiagnostics::new();
        let mut pipeline = NetworkMiddlewarePipeline::new();
        pipeline.add(Arc::new(DefaultNormalizationMiddleware::new("UEE-Network/1.0")));
        Self {
            clients: HttpClientManager::new(),
            policy_engine: RequestPolicyEngine::default(),
            dns: DnsResolver::new(),
            tls: TlsManager::default(),
            proxy: ProxyManager::new(),
            redirect_policy: RedirectPolicy::default(),
            retry_policy: RetryPolicy::default(),
            pipeline,
            websocket: WebSocketManager::new(),
            download: DownloadManager::new(diagnostics.clone()),
            diagnostics,
        }
    }

    pub fn with_policy_engine(mut self, policy_engine: RequestPolicyEngine) -> Self {
        self.policy_engine = policy_engine;
        self
    }

    pub fn with_dns(mut self, dns: DnsResolver) -> Self {
        self.dns = dns;
        self
    }

    pub fn with_tls(mut self, tls: TlsManager) -> Self {
        self.tls = tls;
        self
    }

    pub fn subscribe_download_progress(&self) -> broadcast::Receiver<DownloadProgress> {
        self.download.subscribe_progress()
    }

    /// Executes an HTTP request through the full ADR-017 pipeline:
    /// offline check -> permission/policy -> TLS policy -> middleware -> concurrency limits
    /// -> retry loop -> per-hop redirect & DNS/SSRF validation -> response size limit -> diagnostics.
    pub async fn execute_http(
        &self,
        ctx: &RequestContext,
        mut req: HttpRequest,
        policy: &NetworkPolicy,
        ext_tls: Option<ExtensionTlsRequest>,
        proxy_creds: Option<&ProxyCredentials>,
    ) -> Result<HttpResponse, NetworkError> {
        if self.diagnostics.connectivity() == ConnectivityState::Offline {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkOffline,
                "Network is currently offline",
            ));
        }

        self.pipeline.run_request(ctx, &mut req).await?;

        let body_len = req.body.as_ref().map_or(0, RequestBody::byte_len);
        let initial_url = self.policy_engine.validate_http_request(
            ctx,
            &req.url,
            &req.headers,
            body_len,
            policy,
        )?;

        let tls_config = self
            .tls
            .validate_request_tls(ctx.is_production_extension, ext_tls)?;

        let ext_sem = self
            .clients
            .extension_semaphore(&ctx.extension_id, policy.max_concurrent_requests);
        let _ext_permit = ext_sem.acquire_owned().await.map_err(|_| {
            NetworkError::new(
                NetworkErrorCode::NetworkRateLimited,
                "Extension concurrency semaphore closed",
            )
        })?;

        let _inst_permit = if let Some(inst_id) = &ctx.source_instance_id {
            let inst_sem = self.clients.instance_semaphore(inst_id, 3);
            Some(inst_sem.acquire_owned().await.map_err(|_| {
                NetworkError::new(
                    NetworkErrorCode::NetworkRateLimited,
                    "Source instance concurrency semaphore closed",
                )
            })?)
        } else {
            None
        };

        let has_idempotency_key = req
            .headers
            .keys()
            .any(|k| k.eq_ignore_ascii_case("idempotency-key"));
        let can_retry_method = RetryPolicy::is_method_retryable(&req.method, has_idempotency_key);

        let mut attempt = 0usize;
        let started = Instant::now();
        self.diagnostics.record_request_start();

        debug!(
            extension_id = %ctx.extension_id,
            request_id = %ctx.request_id,
            method = %req.method,
            url = %redact_url_query(&req.url),
            "Executing centralized HTTP request"
        );

        let mut final_result: Result<HttpResponse, NetworkError>;

        loop {
            final_result = self
                .execute_single_attempt(
                    ctx,
                    &req,
                    initial_url.clone(),
                    policy,
                    &tls_config,
                    proxy_creds,
                )
                .await;

            match &final_result {
                Ok(resp) => {
                    if can_retry_method
                        && self.retry_policy.should_retry_status(resp.status, attempt)
                    {
                        let retry_after = resp
                            .headers
                            .get("retry-after")
                            .and_then(|v| RetryPolicy::parse_retry_after(v));
                        let delay = self.retry_policy.compute_delay(attempt, retry_after, 0.5);
                        attempt += 1;
                        self.diagnostics.record_retry();
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    break;
                }
                Err(err) => {
                    if can_retry_method && self.retry_policy.should_retry_error(err, attempt) {
                        let retry_after = err.retry_after_ms.map(Duration::from_millis);
                        let delay = self.retry_policy.compute_delay(attempt, retry_after, 0.5);
                        attempt += 1;
                        self.diagnostics.record_retry();
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    break;
                }
            }
        }

        let elapsed_ms = started.elapsed().as_millis() as u64;
        match final_result {
            Ok(mut resp) => {
                self.pipeline.run_response(ctx, &mut resp).await?;
                self.diagnostics
                    .record_request_success(resp.body.len() as u64, elapsed_ms);
                Ok(resp)
            }
            Err(err) => {
                self.diagnostics.record_request_failure(elapsed_ms);
                Err(err)
            }
        }
    }

    async fn execute_single_attempt(
        &self,
        ctx: &RequestContext,
        req: &HttpRequest,
        mut current_url: url::Url,
        policy: &NetworkPolicy,
        tls_config: &TlsConfig,
        proxy_creds: Option<&ProxyCredentials>,
    ) -> Result<HttpResponse, NetworkError> {
        let redirect_policy = RedirectPolicy {
            max_redirects: policy.max_redirects,
            allow_cross_origin: policy.allow_cross_origin_redirect || self.redirect_policy.allow_cross_origin,
            ..self.redirect_policy.clone()
        };

        let mut headers = req.headers.clone();
        let mut hops = 0usize;
        let mut redirected = false;

        let default_timeout_ms = policy.timeout_secs.saturating_mul(1000);
        let timeout = Duration::from_millis(req.timeout_ms.unwrap_or(default_timeout_ms));
        let method = reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|_| {
            NetworkError::new(
                NetworkErrorCode::NetworkInvalidResponse,
                format!("Invalid HTTP method '{}'", req.method),
            )
        })?;

        loop {
            let host = current_url.host_str().unwrap_or_default();
            let port = current_url.port_or_known_default().unwrap_or(80);
            let selected_proxy = self.proxy.resolve_proxy(
                &ctx.extension_id,
                ctx.source_id.as_deref(),
                ctx.source_instance_id.as_deref(),
                host,
            );

            if !selected_proxy.as_ref().is_some_and(|p| p.remote_dns) {
                self.diagnostics.record_dns_lookup();
                self.dns
                    .resolve_and_validate(host, port, policy.allow_local_network)
                    .await?;
            }

            let pool_key = ClientPoolKey {
                extension_id: ctx.extension_id.clone(),
                source_instance_id: ctx.source_instance_id.clone(),
                proxy_id: selected_proxy.as_ref().map(|p| p.id.clone()),
                verify_certificates: tls_config.verify_certificates,
                verify_hostname: tls_config.verify_hostname,
                min_tls_version: tls_config.min_tls_version,
            };

            let pooled = self.clients.get_or_build_client(
                pool_key,
                policy,
                &self.tls,
                tls_config,
                selected_proxy.as_ref(),
                proxy_creds,
            )?;

            let mut builder = pooled
                .client
                .request(method.clone(), current_url.clone())
                .timeout(timeout);

            for (k, v) in &headers {
                builder = builder.header(k, v);
            }

            // Only send body on initial hop or non-303/302/301 redirects
            if !redirected {
                if let Some(body) = &req.body {
                    builder = match body {
                        RequestBody::Text(s) => builder.body(s.clone()),
                        RequestBody::Json(v) => builder.json(v),
                        RequestBody::Binary(b) => builder.body(b.clone()),
                        RequestBody::Form(f) => builder.form(f),
                    };
                }
            }

            let mut resp = builder.send().await.map_err(|e| {
                if e.is_timeout() {
                    NetworkError::new(
                        NetworkErrorCode::NetworkTimeout,
                        format!("HTTP request timed out: {e}"),
                    )
                } else {
                    self.diagnostics.record_connection_failure();
                    NetworkError::new(
                        NetworkErrorCode::NetworkConnectionFailed,
                        format!("HTTP request failed: {e}"),
                    )
                }
            })?;

            if resp.status().is_redirection() {
                let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) else {
                    return Err(NetworkError::new(
                        NetworkErrorCode::NetworkRedirectBlocked,
                        "Redirect response missing Location header",
                    ));
                };
                current_url = redirect_policy
                    .evaluate_hop(
                        &current_url,
                        loc,
                        hops,
                        &mut headers,
                        policy,
                        &self.policy_engine,
                        Some(&self.dns),
                    )
                    .await?;
                hops += 1;
                redirected = true;
                self.diagnostics.record_redirect();
                continue;
            }

            let max_bytes = policy.max_response_bytes;
            if let Some(content_len) = resp.content_length() {
                if content_len > max_bytes as u64 {
                    return Err(NetworkError::new(
                        NetworkErrorCode::NetworkResponseTooLarge,
                        format!(
                            "HTTP response Content-Length ({content_len} bytes) exceeds limit ({max_bytes} bytes)"
                        ),
                    ));
                }
            }

            let status = resp.status();
            let status_text = status.canonical_reason().unwrap_or("").to_string();
            let mut resp_headers = HashMap::new();
            for (k, v) in resp.headers() {
                if let Ok(val) = v.to_str() {
                    resp_headers.insert(k.as_str().to_ascii_lowercase(), val.to_string());
                }
            }

            let mut body_bytes = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(|e| {
                NetworkError::new(
                    NetworkErrorCode::NetworkConnectionFailed,
                    format!("Failed reading response body: {e}"),
                )
            })? {
                if body_bytes.len().saturating_add(chunk.len()) > max_bytes {
                    return Err(NetworkError::new(
                        NetworkErrorCode::NetworkResponseTooLarge,
                        format!("HTTP response body exceeds limit ({max_bytes} bytes)"),
                    ));
                }
                body_bytes.extend_from_slice(&chunk);
            }

            return Ok(HttpResponse {
                status: status.as_u16(),
                status_text,
                headers: resp_headers,
                body: body_bytes,
                final_url: current_url.to_string(),
                redirected,
            });
        }
    }

    pub async fn open_websocket(
        &self,
        ctx: &RequestContext,
        config: WebSocketConfig,
        policy: &NetworkPolicy,
        ext_tls: Option<ExtensionTlsRequest>,
    ) -> Result<WebSocketSession, NetworkError> {
        let host = url::Url::parse(&config.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default();
        let proxy = self.proxy.resolve_proxy(
            &ctx.extension_id,
            ctx.source_id.as_deref(),
            ctx.source_instance_id.as_deref(),
            &host,
        );
        self.websocket
            .open_session(
                ctx,
                config,
                policy,
                &self.policy_engine,
                &self.dns,
                &self.tls,
                proxy.as_ref(),
                ext_tls,
            )
            .await
    }

    pub async fn download_file(
        &self,
        ctx: &RequestContext,
        req: DownloadRequest,
        policy: &NetworkPolicy,
    ) -> Result<DownloadResult, NetworkError> {
        self.download
            .download(ctx, req, policy, &self.policy_engine, &self.dns)
            .await
    }
}
