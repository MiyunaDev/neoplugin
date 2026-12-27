//! Per-hop HTTP redirect policy and cross-origin credential protection (ADR-017 Section 5.3 & 10.1).

use crate::dns::DnsResolver;
use crate::error::{NetworkError, NetworkErrorCode};
use crate::policy::{NetworkPolicy, RequestPolicyEngine};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use url::Url;

const SENSITIVE_HEADERS_LOWER: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "x-api-key",
    "x-auth-token",
    "x-access-token",
];

/// Redirect enforcement policy (ADR-017 Section 5.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedirectPolicy {
    pub max_redirects: usize,
    pub allow_https_to_http_downgrade: bool,
    pub allow_cross_origin: bool,
    pub strip_sensitive_headers_on_cross_origin: bool,
}

impl Default for RedirectPolicy {
    fn default() -> Self {
        Self {
            max_redirects: 10,
            allow_https_to_http_downgrade: false,
            allow_cross_origin: true,
            strip_sensitive_headers_on_cross_origin: true,
        }
    }
}

impl RedirectPolicy {
    /// Returns `true` if `a` and `b` share the exact same `(scheme, host, port_or_default)`.
    pub fn is_same_origin(a: &Url, b: &Url) -> bool {
        a.scheme().eq_ignore_ascii_case(b.scheme())
            && a.host_str()
                .map(|h| h.to_ascii_lowercase())
                == b.host_str().map(|h| h.to_ascii_lowercase())
            && a.port_or_known_default() == b.port_or_known_default()
    }

    /// Strips `Authorization`, `Proxy-Authorization`, `Cookie`, and sensitive token headers
    /// from `headers` (case-insensitive).
    pub fn strip_sensitive_headers(headers: &mut HashMap<String, String>) {
        headers.retain(|k, _| {
            let lower = k.to_ascii_lowercase();
            !SENSITIVE_HEADERS_LOWER.contains(&lower.as_str())
        });
    }

    /// Evaluates a single redirect hop:
    /// 1. Enforces `max_redirects`.
    /// 2. Resolves relative `location` against `current_url`.
    /// 3. Blocks HTTPS -> HTTP downgrade unless explicitly permitted.
    /// 4. Re-validates URL scheme, SSRF host rules, and domain allowlist.
    /// 5. Enforces cross-origin policy and strips credentials/auth headers on origin change.
    /// 6. Re-validates DNS resolution against SSRF/rebinding when `dns` is provided.
    pub async fn evaluate_hop(
        &self,
        current_url: &Url,
        location: &str,
        hop_count: usize,
        headers: &mut HashMap<String, String>,
        network_policy: &NetworkPolicy,
        policy_engine: &RequestPolicyEngine,
        dns: Option<&DnsResolver>,
    ) -> Result<Url, NetworkError> {
        if hop_count >= self.max_redirects {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkRedirectBlocked,
                format!("Maximum redirect count ({}) exceeded", self.max_redirects),
            ));
        }

        let next_url = current_url.join(location).map_err(|e| {
            NetworkError::new(
                NetworkErrorCode::NetworkRedirectBlocked,
                format!("Invalid redirect Location '{location}': {e}"),
            )
        })?;

        if current_url.scheme().eq_ignore_ascii_case("https")
            && next_url.scheme().eq_ignore_ascii_case("http")
            && !self.allow_https_to_http_downgrade
        {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkRedirectBlocked,
                "Blocked insecure HTTPS-to-HTTP redirect downgrade",
            ));
        }

        let validated = policy_engine
            .validate_url(next_url.as_str(), network_policy, &["http", "https"])
            .map_err(|err| {
                NetworkError::new(
                    NetworkErrorCode::NetworkRedirectBlocked,
                    format!("Redirect target blocked: {}", err.message),
                )
            })?;

        let same_origin = Self::is_same_origin(current_url, &validated);
        if !same_origin {
            if !self.allow_cross_origin {
                return Err(NetworkError::new(
                    NetworkErrorCode::NetworkRedirectBlocked,
                    "Cross-origin redirect blocked by policy",
                ));
            }
            if self.strip_sensitive_headers_on_cross_origin {
                Self::strip_sensitive_headers(headers);
            }
        }

        if let Some(resolver) = dns {
            let host = validated.host_str().unwrap_or_default();
            let port = validated.port_or_known_default().unwrap_or(80);
            resolver.invalidate(host, port);
            resolver
                .resolve_and_validate(host, port, network_policy.allow_local_network)
                .await?;
        }

        Ok(validated)
    }
}
