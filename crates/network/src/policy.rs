//! Request policy engine and permission enforcement for ADR-017 (Section 6 & 14).

use crate::dns::is_internal_hostname;
use crate::error::{NetworkError, NetworkErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use uee_permissions::{is_domain_allowed, PermissionStore};
use url::Url;
use uuid::Uuid;

pub const PERM_NETWORK_HTTP: &str = "network.http";
pub const PERM_NETWORK_WEBSOCKET: &str = "network.websocket";
pub const PERM_NETWORK_DOWNLOAD: &str = "network.download";
pub const PERM_NETWORK_CUSTOM_HEADERS: &str = "network.custom_headers";
pub const PERM_NETWORK_CROSS_ORIGIN: &str = "network.cross_origin";

/// Standard HTTP headers allowed without requiring `network.custom_headers`.
const STANDARD_REQUEST_HEADERS: &[&str] = &[
    "accept",
    "accept-encoding",
    "accept-language",
    "cache-control",
    "content-length",
    "content-type",
    "if-modified-since",
    "if-none-match",
    "if-range",
    "range",
    "user-agent",
];

/// Extension and engine-level network policy (ADR-017 Section 6.1 & 14).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkPolicy {
    pub allowed_domains: Vec<String>,
    pub allow_subdomains: bool,
    pub allow_local_network: bool,
    pub allow_cross_origin_redirect: bool,
    pub max_redirects: usize,
    pub max_response_bytes: usize,
    pub max_request_bytes: usize,
    pub timeout_secs: u64,
    pub connect_timeout_secs: u64,
    pub max_concurrent_requests: usize,
    pub max_concurrent_downloads: usize,
}

impl Default for NetworkPolicy {
    fn default() -> Self {
        Self {
            allowed_domains: Vec::new(),
            allow_subdomains: true,
            allow_local_network: false,
            allow_cross_origin_redirect: false,
            max_redirects: 10,
            max_response_bytes: 20 * 1024 * 1024,
            max_request_bytes: 10 * 1024 * 1024,
            timeout_secs: 30,
            connect_timeout_secs: 10,
            max_concurrent_requests: 5,
            max_concurrent_downloads: 2,
        }
    }
}

/// Execution and security context for a network operation (ADR-017 Section 3.1 & 19).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestContext {
    pub extension_id: String,
    pub source_id: Option<String>,
    pub source_instance_id: Option<String>,
    pub account_id: Option<String>,
    pub session_id: Option<String>,
    pub runtime: Option<String>,
    pub request_id: String,
    pub trace_id: String,
    pub is_production_extension: bool,
}

impl RequestContext {
    pub fn new(extension_id: impl Into<String>) -> Self {
        Self {
            extension_id: extension_id.into(),
            source_id: None,
            source_instance_id: None,
            account_id: None,
            session_id: None,
            runtime: None,
            request_id: Uuid::new_v4().to_string(),
            trace_id: Uuid::new_v4().to_string(),
            is_production_extension: true,
        }
    }

    pub fn with_source(mut self, source_id: impl Into<String>) -> Self {
        self.source_id = Some(source_id.into());
        self
    }

    pub fn with_source_instance(mut self, instance_id: impl Into<String>) -> Self {
        self.source_instance_id = Some(instance_id.into());
        self
    }

    pub fn with_production(mut self, is_prod: bool) -> Self {
        self.is_production_extension = is_prod;
        self
    }
}

/// Enforces ADR-007 permissions and ADR-017 domain/scheme/header policies.
#[derive(Clone, Default)]
pub struct RequestPolicyEngine {
    permission_store: Option<Arc<PermissionStore>>,
}

impl RequestPolicyEngine {
    pub fn new(permission_store: Option<Arc<PermissionStore>>) -> Self {
        Self { permission_store }
    }

    /// Checks a capability in the attached `PermissionStore` (if present).
    pub fn check_permission(
        &self,
        extension_id: &str,
        capability: &str,
    ) -> Result<(), NetworkError> {
        let Some(store) = &self.permission_store else {
            return Ok(());
        };
        store.check(extension_id, capability, None).map_err(|e| {
            NetworkError::new(
                NetworkErrorCode::NetworkPermissionDenied,
                format!("Permission '{capability}' denied for '{extension_id}': {e}"),
            )
        })?;
        Ok(())
    }

    /// Validates custom headers against `network.custom_headers` if non-standard headers exist.
    pub fn validate_headers(
        &self,
        extension_id: &str,
        headers: &HashMap<String, String>,
    ) -> Result<(), NetworkError> {
        let has_custom = headers
            .keys()
            .any(|k| !STANDARD_REQUEST_HEADERS.contains(&k.to_ascii_lowercase().as_str()));
        if has_custom {
            self.check_permission(extension_id, PERM_NETWORK_CUSTOM_HEADERS)?;
        }
        Ok(())
    }

    /// Validates an HTTP(S) or WebSocket URL against scheme, SSRF host rules, and domain allowlist.
    pub fn validate_url(
        &self,
        raw_url: &str,
        policy: &NetworkPolicy,
        allowed_schemes: &[&str],
    ) -> Result<Url, NetworkError> {
        let url = Url::parse(raw_url).map_err(|e| {
            NetworkError::new(
                NetworkErrorCode::NetworkInvalidResponse,
                format!("Invalid URL '{raw_url}': {e}"),
            )
        })?;

        if !allowed_schemes.contains(&url.scheme()) {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkDestinationBlocked,
                format!("Blocked scheme '{}:' in URL", url.scheme()),
            ));
        }

        let host = url.host_str().ok_or_else(|| {
            NetworkError::new(
                NetworkErrorCode::NetworkInvalidResponse,
                "URL is missing host",
            )
        })?;

        if !policy.allow_local_network && is_internal_hostname(host) {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkDestinationBlocked,
                format!("SSRF protection blocked access to restricted host '{host}'"),
            ));
        }

        if !policy.allowed_domains.is_empty() && !is_domain_allowed(host, &policy.allowed_domains) {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkDomainBlocked,
                format!("Domain '{host}' is not in allowed domains"),
            ));
        }

        Ok(url)
    }

    /// Full pre-flight validation for an HTTP request.
    pub fn validate_http_request(
        &self,
        ctx: &RequestContext,
        raw_url: &str,
        headers: &HashMap<String, String>,
        body_len: usize,
        policy: &NetworkPolicy,
    ) -> Result<Url, NetworkError> {
        self.check_permission(&ctx.extension_id, PERM_NETWORK_HTTP)?;
        self.validate_headers(&ctx.extension_id, headers)?;
        if body_len > policy.max_request_bytes {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkRateLimited,
                format!(
                    "Request body ({body_len} bytes) exceeds limit ({} bytes)",
                    policy.max_request_bytes
                ),
            ));
        }
        self.validate_url(raw_url, policy, &["http", "https"])
    }

    /// Full pre-flight validation for a WebSocket handshake URL.
    pub fn validate_websocket_request(
        &self,
        ctx: &RequestContext,
        raw_url: &str,
        headers: &HashMap<String, String>,
        policy: &NetworkPolicy,
    ) -> Result<Url, NetworkError> {
        self.check_permission(&ctx.extension_id, PERM_NETWORK_WEBSOCKET)?;
        self.validate_headers(&ctx.extension_id, headers)?;
        self.validate_url(raw_url, policy, &["ws", "wss"])
    }

    /// Full pre-flight validation for a file download.
    pub fn validate_download_request(
        &self,
        ctx: &RequestContext,
        raw_url: &str,
        headers: &HashMap<String, String>,
        policy: &NetworkPolicy,
    ) -> Result<Url, NetworkError> {
        self.check_permission(&ctx.extension_id, PERM_NETWORK_DOWNLOAD)?;
        self.validate_headers(&ctx.extension_id, headers)?;
        self.validate_url(raw_url, policy, &["http", "https"])
    }
}
