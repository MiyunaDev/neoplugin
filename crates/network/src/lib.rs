//! Centralized Network Service, HTTP client, proxy, DNS/SSRF, TLS, WebSocket,
//! and Download Manager architecture (ADR-007 & ADR-017).

pub mod client;
pub mod diagnostics;
pub mod dns;
pub mod download;
pub mod error;
pub mod middleware;
pub mod policy;
pub mod proxy;
pub mod redirect;
pub mod retry;
pub mod tls;
pub mod types;
pub mod websocket;

pub use client::{ClientPoolKey, HttpClientManager, NetworkService};
pub use diagnostics::{ConnectivityState, NetworkDiagnostics, NetworkMetricsSnapshot};
pub use dns::{
    is_internal_hostname, is_restricted_ip, is_restricted_ipv4, is_restricted_ipv6, validate_ip,
    DnsLookupBackend, DnsResolver, SystemDnsBackend,
};
pub use download::{
    DownloadManager, DownloadProgress, DownloadRequest, DownloadResult, DownloadState,
};
pub use error::{redact_sensitive_text, NetworkError, NetworkErrorCode};
pub use middleware::{
    redact_headers, redact_url_query, DefaultNormalizationMiddleware, MiddlewareStage,
    NetworkMiddleware, NetworkMiddlewarePipeline,
};
pub use policy::{
    NetworkPolicy, RequestContext, RequestPolicyEngine, PERM_NETWORK_CROSS_ORIGIN,
    PERM_NETWORK_CUSTOM_HEADERS, PERM_NETWORK_DOWNLOAD, PERM_NETWORK_HTTP, PERM_NETWORK_WEBSOCKET,
};
pub use proxy::{ProxyConfig, ProxyCredentials, ProxyManager, ProxyScope, ProxyType};
pub use redirect::RedirectPolicy;
pub use retry::RetryPolicy;
pub use tls::{ExtensionTlsRequest, MinTlsVersion, TlsConfig, TlsManager};
pub use types::{HttpRequest, HttpResponse, RequestBody, ResponseType};
pub use websocket::{WebSocketConfig, WebSocketManager, WebSocketSession, WebSocketState};

use reqwest::cookie::{CookieStore, Jar};
use reqwest::header::HeaderValue;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::Semaphore;
use uee_core::UeeError;
use uee_permissions::is_domain_allowed;
use url::Url;

/// Resource limits for per-plugin HTTP requests (ADR-007 Section 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkLimits {
    pub max_response_bytes: usize,
    pub max_redirects: usize,
    pub max_concurrent_requests: usize,
    pub timeout_secs: u64,
}

impl Default for NetworkLimits {
    fn default() -> Self {
        Self {
            max_response_bytes: 20 * 1024 * 1024,
            max_redirects: 10,
            max_concurrent_requests: 5,
            timeout_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkFetchRequest {
    pub url: String,
    pub method: Option<String>,
    pub headers: Option<HashMap<String, String>>,
    pub body: Option<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkFetchResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: HashMap<String, String>,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_base64: Option<String>,
}

#[derive(Clone)]
struct PluginNetworkEntry {
    client: Client,
    jar: Arc<Jar>,
    semaphore: Arc<Semaphore>,
}

fn default_doh_url_from_env() -> Option<String> {
    match std::env::var("UEE_DOH_URL") {
        Ok(v) if v.trim().eq_ignore_ascii_case("off") || v.trim().is_empty() => None,
        Ok(v) => Some(v.trim().to_string()),
        Err(_) => Some("https://cloudflare-dns.com/dns-query".to_string()),
    }
}

#[derive(Clone)]
pub struct NetworkClientManager {
    clients: Arc<RwLock<HashMap<String, PluginNetworkEntry>>>,
    limits: NetworkLimits,
    doh_url: Arc<RwLock<Option<String>>>,
    user_agent_override: Arc<RwLock<Option<String>>>,
    domain_cookies: Arc<RwLock<HashMap<String, String>>>,
    doh_cache: Arc<RwLock<HashMap<String, (std::net::IpAddr, std::time::Instant)>>>,
}

impl Default for NetworkClientManager {
    fn default() -> Self {
        Self::with_limits(NetworkLimits::default())
    }
}

impl NetworkClientManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_limits(limits: NetworkLimits) -> Self {
        Self {
            clients: Arc::new(RwLock::new(HashMap::new())),
            limits,
            doh_url: Arc::new(RwLock::new(default_doh_url_from_env())),
            user_agent_override: Arc::new(RwLock::new(None)),
            domain_cookies: Arc::new(RwLock::new(HashMap::new())),
            doh_cache: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Updates DoH resolver URL (pass `Some("off")` or `Some("")` to disable) and optional User-Agent override.
    pub fn set_network_config(&self, doh_url: Option<String>, user_agent: Option<String>) {
        if let Some(doh) = doh_url {
            let mut guard = self.doh_url.write().expect("doh_url lock poisoned");
            *guard = if doh.trim().eq_ignore_ascii_case("off") || doh.trim().is_empty() {
                None
            } else {
                Some(doh.trim().to_string())
            };
            self.doh_cache.write().expect("doh_cache lock poisoned").clear();
        }
        if let Some(ua) = user_agent {
            let mut guard = self
                .user_agent_override
                .write()
                .expect("user_agent_override lock poisoned");
            *guard = if ua.trim().is_empty() {
                None
            } else {
                Some(ua.trim().to_string())
            };
        }
    }

    /// Stores a `Cookie` header string for `domain` (used by built-in browser CAPTCHA/login sync).
    pub fn set_cookies_for_domain(&self, domain: &str, cookie_header: String) {
        let normalized = domain.trim().trim_start_matches('.').to_ascii_lowercase();
        if normalized.is_empty() {
            return;
        }
        let mut guard = self
            .domain_cookies
            .write()
            .expect("domain_cookies lock poisoned");
        if cookie_header.trim().is_empty() {
            guard.remove(&normalized);
        } else {
            guard.insert(normalized, cookie_header);
        }
    }

    fn cookies_for_host(&self, host: &str) -> Option<String> {
        let h = host.trim().to_ascii_lowercase();
        let guard = self
            .domain_cookies
            .read()
            .expect("domain_cookies lock poisoned");
        if let Some(v) = guard.get(&h) {
            return Some(v.clone());
        }
        for (domain, val) in guard.iter() {
            if h.ends_with(&format!(".{domain}")) {
                return Some(val.clone());
            }
        }
        None
    }

    async fn resolve_doh_ip(&self, host: &str) -> Option<std::net::IpAddr> {
        if host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok() {
            return None;
        }
        let doh = self.doh_url.read().expect("doh_url lock poisoned").clone()?;
        {
            let cache = self.doh_cache.read().expect("doh_cache lock poisoned");
            if let Some((ip, ts)) = cache.get(host) {
                if ts.elapsed() < Duration::from_secs(300) {
                    return Some(*ip);
                }
            }
        }
        let client = Client::builder().timeout(Duration::from_secs(5)).build().ok()?;
        let resp = client
            .get(&doh)
            .query(&[("name", host), ("type", "A")])
            .header("Accept", "application/dns-json")
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let json: serde_json::Value = resp.json().await.ok()?;
        let answers = json.get("Answer").and_then(|v| v.as_array())?;
        for ans in answers {
            if ans.get("type").and_then(|v| v.as_u64()) == Some(1) {
                if let Some(ip_str) = ans.get("data").and_then(|v| v.as_str()) {
                    if let Ok(ip) = ip_str.parse::<std::net::IpAddr>() {
                        self.doh_cache
                            .write()
                            .expect("doh_cache lock poisoned")
                            .insert(host.to_string(), (ip, std::time::Instant::now()));
                        return Some(ip);
                    }
                }
            }
        }
        None
    }

    pub fn limits(&self) -> NetworkLimits {
        self.limits
    }

    fn build_client(jar: Arc<Jar>) -> Result<Client, UeeError> {
        Client::builder()
            .cookie_provider(jar)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| UeeError::Internal(format!("Failed building HTTP client: {e}")))
    }

    fn entry_for_plugin(&self, plugin_id: &str) -> Result<PluginNetworkEntry, UeeError> {
        {
            let guard = self.clients.read().expect("network clients lock poisoned");
            if let Some(entry) = guard.get(plugin_id) {
                return Ok(entry.clone());
            }
        }
        let jar = Arc::new(Jar::default());
        let client = Self::build_client(jar.clone())?;
        let entry = PluginNetworkEntry {
            client,
            jar,
            semaphore: Arc::new(Semaphore::new(self.limits.max_concurrent_requests.max(1))),
        };

        let mut guard = self.clients.write().expect("network clients lock poisoned");
        let existing = guard
            .entry(plugin_id.to_string())
            .or_insert_with(|| entry.clone());
        Ok(existing.clone())
    }

    /// Returns the Cookie header string stored in `plugin_id`'s isolated cookie jar for `url`.
    pub fn get_cookies(&self, plugin_id: &str, url: &str) -> Result<Option<String>, UeeError> {
        let parsed = Url::parse(url)
            .map_err(|e| UeeError::Validation(format!("Invalid URL '{url}': {e}")))?;
        let entry = self.entry_for_plugin(plugin_id)?;
        Ok(entry
            .jar
            .cookies(&parsed)
            .and_then(|v| v.to_str().ok().map(str::to_string)))
    }

    /// Stores `Set-Cookie` header values into `plugin_id`'s isolated cookie jar for `url`.
    pub fn set_cookies(
        &self,
        plugin_id: &str,
        url: &str,
        set_cookie_headers: &[String],
    ) -> Result<(), UeeError> {
        let parsed = Url::parse(url)
            .map_err(|e| UeeError::Validation(format!("Invalid URL '{url}': {e}")))?;
        let entry = self.entry_for_plugin(plugin_id)?;
        let header_vals: Vec<HeaderValue> = set_cookie_headers
            .iter()
            .filter_map(|s| HeaderValue::from_str(s).ok())
            .collect();
        let mut iter = header_vals.iter();
        entry.jar.set_cookies(&mut iter, &parsed);
        Ok(())
    }

    /// Clears all cookies for `plugin_id` by resetting its isolated cookie jar.
    pub fn clear_cookies(&self, plugin_id: &str) -> Result<(), UeeError> {
        let mut guard = self.clients.write().expect("network clients lock poisoned");
        if let Some(entry) = guard.get_mut(plugin_id) {
            let new_jar = Arc::new(Jar::default());
            entry.client = Self::build_client(new_jar.clone())?;
            entry.jar = new_jar;
        }
        Ok(())
    }

    /// Returns the number of currently available concurrency permits for `plugin_id`.
    pub fn available_permits(&self, plugin_id: &str) -> usize {
        let guard = self.clients.read().expect("network clients lock poisoned");
        guard
            .get(plugin_id)
            .map(|e| e.semaphore.available_permits())
            .unwrap_or(self.limits.max_concurrent_requests.max(1))
    }

    pub async fn fetch(
        &self,
        plugin_id: &str,
        req: NetworkFetchRequest,
        allowed_domains: &[String],
        allow_local_network: bool,
    ) -> Result<NetworkFetchResponse, UeeError> {
        let parsed = validate_target_url(&req.url, allowed_domains, allow_local_network)?;
        let entry = self.entry_for_plugin(plugin_id)?;
        let _permit = entry
            .semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| UeeError::Internal("Network concurrency semaphore closed".into()))?;

        let method_str = req.method.as_deref().unwrap_or("GET").to_ascii_uppercase();
        let method = reqwest::Method::from_bytes(method_str.as_bytes())
            .map_err(|_| UeeError::Validation(format!("Invalid HTTP method: '{method_str}'")))?;

        let default_timeout_ms = self.limits.timeout_secs.saturating_mul(1000);
        let max_timeout_ms = default_timeout_ms.max(60_000);
        let timeout = Duration::from_millis(
            req.timeout_ms
                .unwrap_or(default_timeout_ms)
                .min(max_timeout_ms),
        );
        let host_opt = parsed.host_str().map(str::to_string);
        let port = parsed.port_or_known_default().unwrap_or(443);
        let active_client = if let Some(ref host) = host_opt {
            if let Some(ip) = self.resolve_doh_ip(host).await {
                Client::builder()
                    .cookie_provider(entry.jar.clone())
                    .redirect(reqwest::redirect::Policy::none())
                    .resolve(host, std::net::SocketAddr::new(ip, port))
                    .build()
                    .unwrap_or_else(|_| entry.client.clone())
            } else {
                entry.client.clone()
            }
        } else {
            entry.client.clone()
        };

        let mut builder = active_client.request(method, parsed).timeout(timeout);

        let mut has_user_agent = false;
        let mut has_cookie = false;
        if let Some(headers) = req.headers {
            for (k, v) in headers {
                if k.eq_ignore_ascii_case("user-agent") {
                    has_user_agent = true;
                } else if k.eq_ignore_ascii_case("cookie") {
                    has_cookie = true;
                }
                builder = builder.header(&k, &v);
            }
        }
        if !has_user_agent {
            let ua = self
                .user_agent_override
                .read()
                .expect("user_agent_override lock poisoned")
                .clone()
                .unwrap_or_else(|| {
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36".to_string()
                });
            builder = builder.header("User-Agent", ua);
        }
        if !has_cookie {
            if let Some(ref host) = host_opt {
                if let Some(cookie_header) = self.cookies_for_host(host) {
                    builder = builder.header("Cookie", cookie_header);
                }
            }
        }
        if let Some(body) = req.body {
            builder = builder.body(body);
        }

        let mut resp = builder.send().await.map_err(|e| {
            if e.is_timeout() {
                UeeError::Timeout(format!("HTTP request timed out: {e}"))
            } else {
                UeeError::Internal(format!("HTTP request failed: {e}"))
            }
        })?;

        let max_bytes = self.limits.max_response_bytes;
        if let Some(content_len) = resp.content_length() {
            if content_len > max_bytes as u64 {
                return Err(UeeError::QuotaExceeded(format!(
                    "HTTP response Content-Length ({content_len} bytes) exceeds limit ({max_bytes} bytes)"
                )));
            }
        }

        let status = resp.status();
        let status_text = status.canonical_reason().unwrap_or("").to_string();
        let mut resp_headers = HashMap::new();
        for (k, v) in resp.headers() {
            if let Ok(val) = v.to_str() {
                resp_headers.insert(k.as_str().to_string(), val.to_string());
            }
        }

        let mut body_bytes = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| UeeError::Internal(format!("Failed reading response body: {e}")))?
        {
            if body_bytes.len().saturating_add(chunk.len()) > max_bytes {
                return Err(UeeError::QuotaExceeded(format!(
                    "HTTP response body exceeds limit ({max_bytes} bytes)"
                )));
            }
            body_bytes.extend_from_slice(&chunk);
        }

        let body_base64 = if std::str::from_utf8(&body_bytes).is_err() {
            use base64::Engine as _;
            Some(base64::engine::general_purpose::STANDARD.encode(&body_bytes))
        } else {
            None
        };
        let body = String::from_utf8_lossy(&body_bytes).into_owned();

        Ok(NetworkFetchResponse {
            status: status.as_u16(),
            status_text,
            headers: resp_headers,
            body,
            body_base64,
        })
    }
}

pub fn validate_target_url(
    raw_url: &str,
    allowed_domains: &[String],
    allow_local_network: bool,
) -> Result<Url, UeeError> {
    let url = Url::parse(raw_url)
        .map_err(|e| UeeError::Validation(format!("Invalid URL '{raw_url}': {e}")))?;

    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(UeeError::Security(format!(
                "Blocked non-HTTP scheme '{other}:' in URL '{raw_url}'"
            )));
        }
    }

    let host = url
        .host_str()
        .ok_or_else(|| UeeError::Validation(format!("URL missing host: '{raw_url}'")))?;

    if !allow_local_network && is_restricted_host(host) {
        return Err(UeeError::Security(format!(
            "SSRF protection blocked access to restricted host '{host}'"
        )));
    }

    if !allowed_domains.is_empty() && !is_domain_allowed(host, allowed_domains) {
        return Err(UeeError::PermissionDenied(format!(
            "Domain '{host}' is not in plugin allowed domains whitelist"
        )));
    }

    Ok(url)
}

pub fn is_restricted_host(host: &str) -> bool {
    let lower = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".local") {
        return true;
    }

    if let Ok(ip) = lower.parse::<IpAddr>() {
        return is_restricted_ip(ip);
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn blocks_ssrf_schemes_and_private_ips() {
        let blocked = [
            "file:///etc/passwd",
            "data:text/html,<script>alert(1)</script>",
            "javascript:void(0)",
            "gopher://127.0.0.1:70/",
            "http://127.0.0.1:8080/admin",
            "http://localhost:3000/metrics",
            "http://10.0.0.1/internal",
            "http://192.168.1.1/router",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]:8080/",
        ];
        for url in blocked {
            let err = validate_target_url(url, &["*".into()], false).unwrap_err();
            assert!(
                matches!(err, UeeError::Security(_)),
                "Expected Security error for {url}, got {err:?}"
            );
        }
    }

    #[test]
    fn allows_local_network_when_explicitly_opted_in() {
        let ok = validate_target_url(
            "http://192.168.1.50:8096/System/Info",
            &["192.168.1.50".into()],
            true,
        );
        assert!(ok.is_ok());
    }

    #[test]
    fn cookie_jar_helpers_isolate_and_clear() {
        let mgr = NetworkClientManager::new();
        let url = "https://example.com/path";
        mgr.set_cookies("plugin.a", url, &["session=abc123; Path=/".to_string()])
            .unwrap();

        assert_eq!(
            mgr.get_cookies("plugin.a", url).unwrap().as_deref(),
            Some("session=abc123")
        );
        assert_eq!(mgr.get_cookies("plugin.b", url).unwrap(), None);

        mgr.clear_cookies("plugin.a").unwrap();
        assert_eq!(mgr.get_cookies("plugin.a", url).unwrap(), None);
    }

    #[tokio::test]
    async fn enforces_response_size_and_concurrency_limits() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            loop {
                if let Ok((mut socket, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 512];
                        let _ = socket.read(&mut buf).await;
                        let body = "X".repeat(2048);
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    });
                }
            }
        });

        let mgr = NetworkClientManager::with_limits(NetworkLimits {
            max_response_bytes: 512,
            max_redirects: 10,
            max_concurrent_requests: 2,
            timeout_secs: 5,
        });

        assert_eq!(mgr.available_permits("plugin.limit"), 2);

        let url = format!("http://{addr}/big");
        let err = mgr
            .fetch(
                "plugin.limit",
                NetworkFetchRequest {
                    url,
                    method: None,
                    headers: None,
                    body: None,
                    timeout_ms: None,
                },
                &["127.0.0.1".into()],
                true,
            )
            .await
            .unwrap_err();

        assert!(
            matches!(err, UeeError::QuotaExceeded(_)),
            "expected QuotaExceeded, got {err:?}"
        );
        // Permit must be released after error
        assert_eq!(mgr.available_permits("plugin.limit"), 2);
    }

    // ---- ADR-017 Comprehensive Unit Tests ----

    #[test]
    fn proxy_scope_precedence_and_bypass() {
        let pm = ProxyManager::new();
        pm.set_proxy(
            ProxyScope::Engine,
            ProxyConfig {
                id: "engine-proxy".into(),
                proxy_type: ProxyType::Http,
                url: Some("http://user:secret@proxy.engine:8080".into()),
                credential_ref: Some("vault://engine-proxy".into()),
                remote_dns: false,
                bypass_domains: vec!["*.internal.example".into()],
                enabled: true,
            },
        );
        pm.set_proxy(
            ProxyScope::Extension("ext.alpha".into()),
            ProxyConfig {
                id: "ext-proxy".into(),
                proxy_type: ProxyType::Https,
                url: Some("https://proxy.ext:8443".into()),
                credential_ref: None,
                remote_dns: false,
                bypass_domains: vec![],
                enabled: true,
            },
        );
        pm.set_proxy(
            ProxyScope::Source("src.one".into()),
            ProxyConfig {
                id: "src-proxy".into(),
                proxy_type: ProxyType::Socks5,
                url: Some("socks5h://proxy.src:1080".into()),
                credential_ref: None,
                remote_dns: true,
                bypass_domains: vec![],
                enabled: true,
            },
        );
        pm.set_proxy(
            ProxyScope::SourceInstance("inst.42".into()),
            ProxyConfig {
                id: "inst-proxy".into(),
                proxy_type: ProxyType::Http,
                url: Some("http://proxy.inst:3128".into()),
                credential_ref: None,
                remote_dns: false,
                bypass_domains: vec![],
                enabled: true,
            },
        );

        // SourceInstance wins over Source, Extension, Engine
        let resolved = pm
            .resolve_proxy("ext.alpha", Some("src.one"), Some("inst.42"), "api.example.com")
            .unwrap();
        assert_eq!(resolved.id, "inst-proxy");

        // Source wins over Extension, Engine
        let resolved = pm
            .resolve_proxy("ext.alpha", Some("src.one"), None, "api.example.com")
            .unwrap();
        assert_eq!(resolved.id, "src-proxy");

        // Extension wins over Engine
        let resolved = pm
            .resolve_proxy("ext.alpha", None, None, "api.example.com")
            .unwrap();
        assert_eq!(resolved.id, "ext-proxy");

        // Fallback to Engine
        let resolved = pm
            .resolve_proxy("ext.other", None, None, "api.example.com")
            .unwrap();
        assert_eq!(resolved.id, "engine-proxy");
        assert_eq!(
            resolved.redacted_url().as_deref(),
            Some("http://[REDACTED]@proxy.engine:8080")
        );

        // Bypass domain returns None
        assert!(pm
            .resolve_proxy("ext.other", None, None, "svc.internal.example")
            .is_none());
    }

    #[tokio::test]
    async fn redirect_strips_cross_origin_headers_and_blocks_downgrade() {
        let policy_engine = RequestPolicyEngine::default();
        let net_policy = NetworkPolicy {
            allowed_domains: vec!["*.example.com".into(), "cdn.other.org".into()],
            allow_cross_origin_redirect: true,
            ..NetworkPolicy::default()
        };
        let redirect_policy = RedirectPolicy::default();

        let current = Url::parse("https://api.example.com/v1/resource").unwrap();
        let mut headers = HashMap::from([
            ("Authorization".into(), "Bearer secret-token".into()),
            ("Proxy-Authorization".into(), "Basic abc".into()),
            ("Cookie".into(), "sid=xyz".into()),
            ("X-Api-Key".into(), "key-123".into()),
            ("Accept".into(), "application/json".into()),
        ]);

        // Cross-origin HTTPS -> HTTPS strips sensitive headers
        let next = redirect_policy
            .evaluate_hop(
                &current,
                "https://cdn.other.org/file",
                0,
                &mut headers,
                &net_policy,
                &policy_engine,
                None,
            )
            .await
            .unwrap();
        assert_eq!(next.as_str(), "https://cdn.other.org/file");
        assert!(!headers.contains_key("Authorization"));
        assert!(!headers.contains_key("Proxy-Authorization"));
        assert!(!headers.contains_key("Cookie"));
        assert!(!headers.contains_key("X-Api-Key"));
        assert_eq!(headers.get("Accept").map(String::as_str), Some("application/json"));

        // HTTPS -> HTTP downgrade must be blocked
        let err = redirect_policy
            .evaluate_hop(
                &current,
                "http://api.example.com/insecure",
                0,
                &mut headers,
                &net_policy,
                &policy_engine,
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, NetworkErrorCode::NetworkRedirectBlocked);

        // Redirect to private IP must be blocked
        let err = redirect_policy
            .evaluate_hop(
                &current,
                "https://169.254.169.254/latest/meta-data/",
                0,
                &mut headers,
                &net_policy,
                &policy_engine,
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, NetworkErrorCode::NetworkRedirectBlocked);

        // Exceeding max_redirects must be blocked
        let err = redirect_policy
            .evaluate_hop(
                &current,
                "https://api.example.com/loop",
                redirect_policy.max_redirects,
                &mut headers,
                &net_policy,
                &policy_engine,
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, NetworkErrorCode::NetworkRedirectBlocked);
    }

    #[test]
    fn retry_policy_idempotency_and_backoff() {
        assert!(RetryPolicy::is_method_retryable("GET", false));
        assert!(RetryPolicy::is_method_retryable("HEAD", false));
        assert!(!RetryPolicy::is_method_retryable("POST", false));
        assert!(RetryPolicy::is_method_retryable("POST", true));
        assert!(!RetryPolicy::is_method_retryable("PUT", false));
        assert!(RetryPolicy::is_method_retryable("PUT", true));

        let rp = RetryPolicy::default();
        assert!(rp.should_retry_status(429, 0));
        assert!(rp.should_retry_status(503, 1));
        assert!(!rp.should_retry_status(401, 0));
        assert!(!rp.should_retry_status(403, 0));
        assert!(!rp.should_retry_status(503, rp.max_retries));

        assert_eq!(RetryPolicy::parse_retry_after("5"), Some(Duration::from_secs(5)));
        assert_eq!(RetryPolicy::parse_retry_after("invalid"), None);

        let d0 = rp.compute_delay(0, None, 0.0);
        let d1 = rp.compute_delay(1, None, 0.0);
        assert_eq!(d0, Duration::from_millis(200));
        assert_eq!(d1, Duration::from_millis(400));

        // Retry-After overrides smaller exponential backoff
        let d_ra = rp.compute_delay(0, Some(Duration::from_secs(3)), 0.5);
        assert_eq!(d_ra, Duration::from_secs(3));
    }

    #[test]
    fn tls_policy_blocks_insecure_mode_for_production_extensions() {
        let tls = TlsManager::default();
        let req = ExtensionTlsRequest {
            allow_insecure_tls: true,
            disable_hostname_verification: false,
        };

        let err = tls.validate_request_tls(true, Some(req)).unwrap_err();
        assert_eq!(err.code, NetworkErrorCode::NetworkTlsFailed);

        let err_host = tls
            .validate_request_tls(
                true,
                Some(ExtensionTlsRequest {
                    allow_insecure_tls: false,
                    disable_hostname_verification: true,
                }),
            )
            .unwrap_err();
        assert_eq!(err_host.code, NetworkErrorCode::NetworkTlsFailed);

        assert!(tls.validate_request_tls(true, None).is_ok());
    }

    struct MockDnsBackend {
        addrs: std::sync::Mutex<Vec<std::net::SocketAddr>>,
    }

    #[async_trait::async_trait]
    impl DnsLookupBackend for MockDnsBackend {
        async fn lookup(
            &self,
            _host: &str,
            _port: u16,
        ) -> Result<Vec<std::net::SocketAddr>, NetworkError> {
            Ok(self.addrs.lock().unwrap().clone())
        }
    }

    #[tokio::test]
    async fn dns_rebinding_protection_blocks_rebound_private_ip() {
        let backend = Arc::new(MockDnsBackend {
            addrs: std::sync::Mutex::new(vec!["93.184.216.34:443".parse().unwrap()]),
        });
        let resolver = DnsResolver::with_backend(backend.clone(), Duration::from_secs(60));

        // Initial public IP succeeds
        let ok = resolver
            .resolve_and_validate("rebind.example.com", 443, false)
            .await
            .unwrap();
        assert_eq!(ok.len(), 1);

        // Simulate DNS rebinding to AWS metadata 169.254.169.254 after cache invalidation
        *backend.addrs.lock().unwrap() = vec!["169.254.169.254:443".parse().unwrap()];
        resolver.invalidate("rebind.example.com", 443);

        let err = resolver
            .resolve_and_validate("rebind.example.com", 443, false)
            .await
            .unwrap_err();
        assert_eq!(err.code, NetworkErrorCode::NetworkDestinationBlocked);
    }

    #[tokio::test]
    async fn download_manager_resume_etag_and_sha256_verification() {
        use sha2::{Digest, Sha256};

        let payload = b"Hello, ADR-017 streaming download with resume and SHA-256!";
        let expected_sha = hex::encode(Sha256::digest(payload));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        tokio::spawn(async move {
            loop {
                if let Ok((mut socket, _)) = listener.accept().await {
                    tokio::spawn(async move {
                        let mut buf = [0u8; 1024];
                        let n = socket.read(&mut buf).await.unwrap_or(0);
                        let req_str = String::from_utf8_lossy(&buf[..n]);

                        if let Some(range_line) = req_str
                            .lines()
                            .find(|l| l.to_ascii_lowercase().starts_with("range: bytes="))
                        {
                            let offset: usize = range_line
                                .split('=')
                                .nth(1)
                                .and_then(|r| r.split('-').next())
                                .and_then(|s| s.trim().parse().ok())
                                .unwrap_or(0);
                            let slice = &payload[offset..];
                            let resp = format!(
                                "HTTP/1.1 206 Partial Content\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                slice.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            let _ = socket.write_all(slice).await;
                        } else {
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                payload.len()
                            );
                            let _ = socket.write_all(resp.as_bytes()).await;
                            let _ = socket.write_all(payload).await;
                        }
                    });
                }
            }
        });

        let tmp_dir = tempfile::tempdir().unwrap();
        let dest = tmp_dir.path().join("artifact.bin");
        let part = tmp_dir.path().join("artifact.bin.part");
        let meta = tmp_dir.path().join("artifact.bin.meta.json");

        // Pre-seed partial file (first 14 bytes) + matching ETag sidecar
        tokio::fs::write(&part, &payload[..14]).await.unwrap();
        tokio::fs::write(&meta, r#"{"etag":"\"v1\"","last_modified":null}"#)
            .await
            .unwrap();

        let service = NetworkService::new();
        let mut progress_rx = service.subscribe_download_progress();

        let ctx = RequestContext::new("ext.downloader");
        let policy = NetworkPolicy {
            allowed_domains: vec!["127.0.0.1".into()],
            allow_local_network: true,
            ..NetworkPolicy::default()
        };

        let mut req = DownloadRequest::new(format!("http://{addr}/artifact.bin"), &dest);
        req.expected_sha256 = Some(expected_sha.clone());

        let result = service.download_file(&ctx, req, &policy).await.unwrap();
        assert!(result.resumed);
        assert_eq!(result.bytes_written, payload.len() as u64);
        assert_eq!(result.sha256, expected_sha);
        assert!(!part.exists(), ".part file should be atomically moved");
        assert!(!meta.exists(), ".meta.json sidecar should be cleaned up");
        assert_eq!(tokio::fs::read(&dest).await.unwrap(), payload);

        // Verify progress events included Completed
        let mut saw_completed = false;
        while let Ok(ev) = progress_rx.try_recv() {
            if ev.state == DownloadState::Completed {
                saw_completed = true;
            }
        }
        assert!(saw_completed);
    }

    #[tokio::test]
    async fn offline_mode_and_permission_enforcement() {
        let perms = Arc::new(uee_permissions::PermissionStore::new());
        let service = NetworkService::new()
            .with_policy_engine(RequestPolicyEngine::new(Some(perms.clone())));

        let ctx = RequestContext::new("ext.locked");
        let policy = NetworkPolicy {
            allowed_domains: vec!["example.com".into()],
            ..NetworkPolicy::default()
        };

        // Missing network.http permission
        let err = service
            .execute_http(&ctx, HttpRequest::get("https://example.com"), &policy, None, None)
            .await
            .unwrap_err();
        assert_eq!(err.code, NetworkErrorCode::NetworkPermissionDenied);

        // Offline state short-circuits immediately
        service.diagnostics.set_connectivity(ConnectivityState::Offline);
        let err = service
            .execute_http(&ctx, HttpRequest::get("https://example.com"), &policy, None, None)
            .await
            .unwrap_err();
        assert_eq!(err.code, NetworkErrorCode::NetworkOffline);
    }

    #[test]
    fn middleware_pipeline_orders_security_before_observability_and_redacts() {
        struct ObsMw;
        #[async_trait::async_trait]
        impl NetworkMiddleware for ObsMw {
            fn name(&self) -> &str {
                "observability"
            }
            fn stage(&self) -> MiddlewareStage {
                MiddlewareStage::Observability
            }
        }

        let mut pipeline = NetworkMiddlewarePipeline::new();
        pipeline.add(Arc::new(ObsMw));
        pipeline.add(Arc::new(DefaultNormalizationMiddleware::new("UEE/1.0")));
        assert_eq!(
            pipeline.stage_names(),
            vec!["default_normalization", "observability"]
        );

        let headers = HashMap::from([
            ("Authorization".into(), "Bearer topsecret".into()),
            ("Content-Type".into(), "application/json".into()),
        ]);
        let redacted = redact_headers(&headers);
        assert_eq!(redacted.get("Authorization").unwrap(), "[REDACTED]");
        assert_eq!(redacted.get("Content-Type").unwrap(), "application/json");

        let clean_url = redact_url_query("https://example.com/api?token=abc123&page=2");
        assert_eq!(clean_url, "https://example.com/api?token=REDACTED&page=2");
    }
}
