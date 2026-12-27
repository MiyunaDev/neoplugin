//! Proxy configuration and scope-based selection for ADR-017 (Section 9).

use crate::error::{redact_sensitive_text, NetworkError, NetworkErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use uee_permissions::is_domain_allowed;
use url::Url;

/// Supported proxy types (ADR-017 Section 9.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyType {
    Http,
    Https,
    Socks5,
    System,
    Direct,
}

/// Configuration scope in ascending specificity (ADR-017 Section 9.2).
/// Precedence: `SourceInstance > Source > Extension > Engine`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyScope {
    Engine,
    Extension(String),
    Source(String),
    SourceInstance(String),
}

/// Proxy configuration record. Credentials are referenced via `credential_ref` (ADR-009),
/// never stored in manifests or logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfig {
    pub id: String,
    pub proxy_type: ProxyType,
    /// Proxy endpoint URL (e.g. `http://proxy.internal:8080` or `socks5://10.0.0.2:1080`).
    pub url: Option<String>,
    /// Opaque reference to Credential Vault (ADR-009).
    pub credential_ref: Option<String>,
    /// Whether DNS resolution should happen remotely on the proxy (e.g. SOCKS5h).
    pub remote_dns: bool,
    /// Domains that bypass this proxy.
    pub bypass_domains: Vec<String>,
    pub enabled: bool,
}

impl ProxyConfig {
    /// Returns a redacted representation of the proxy URL safe for logging.
    pub fn redacted_url(&self) -> Option<String> {
        self.url.as_deref().map(redact_sensitive_text)
    }

    /// Returns `true` if `host` matches any entry in `bypass_domains`.
    pub fn should_bypass(&self, host: &str) -> bool {
        !self.bypass_domains.is_empty() && is_domain_allowed(host, &self.bypass_domains)
    }
}

/// Resolved proxy credentials retrieved from Credential Vault at transport time.
#[derive(Clone, PartialEq, Eq)]
pub struct ProxyCredentials {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for ProxyCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyCredentials")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Manages scoped proxy configurations and resolves effective proxy per request.
#[derive(Debug, Clone, Default)]
pub struct ProxyManager {
    configs: Arc<RwLock<HashMap<ProxyScope, ProxyConfig>>>,
}

impl ProxyManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_proxy(&self, scope: ProxyScope, config: ProxyConfig) {
        let mut guard = self.configs.write().expect("proxy configs lock poisoned");
        guard.insert(scope, config);
    }

    pub fn remove_proxy(&self, scope: &ProxyScope) -> Option<ProxyConfig> {
        let mut guard = self.configs.write().expect("proxy configs lock poisoned");
        guard.remove(scope)
    }

    /// Resolves the highest-precedence enabled proxy for the given context:
    /// `SourceInstance > Source > Extension > Engine`.
    /// Returns `None` if no proxy is configured or `target_host` is in `bypass_domains`.
    pub fn resolve_proxy(
        &self,
        extension_id: &str,
        source_id: Option<&str>,
        source_instance_id: Option<&str>,
        target_host: &str,
    ) -> Option<ProxyConfig> {
        let guard = self.configs.read().expect("proxy configs lock poisoned");

        let mut candidates = Vec::with_capacity(4);
        if let Some(inst_id) = source_instance_id {
            candidates.push(ProxyScope::SourceInstance(inst_id.to_string()));
        }
        if let Some(src_id) = source_id {
            candidates.push(ProxyScope::Source(src_id.to_string()));
        }
        candidates.push(ProxyScope::Extension(extension_id.to_string()));
        candidates.push(ProxyScope::Engine);

        for scope in candidates {
            if let Some(cfg) = guard.get(&scope) {
                if !cfg.enabled {
                    continue;
                }
                if cfg.proxy_type == ProxyType::Direct || cfg.should_bypass(target_host) {
                    return None;
                }
                return Some(cfg.clone());
            }
        }

        None
    }

    /// Validates that a proxy URL is well-formed and matches its `ProxyType`.
    pub fn validate_proxy_config(config: &ProxyConfig) -> Result<(), NetworkError> {
        if matches!(config.proxy_type, ProxyType::Direct | ProxyType::System) {
            return Ok(());
        }
        let raw_url = config.url.as_deref().ok_or_else(|| {
            NetworkError::new(
                NetworkErrorCode::NetworkProxyFailed,
                format!("Proxy '{}' missing endpoint URL", config.id),
            )
        })?;
        let parsed = Url::parse(raw_url).map_err(|e| {
            NetworkError::new(
                NetworkErrorCode::NetworkProxyFailed,
                format!("Invalid proxy URL for '{}': {e}", config.id),
            )
        })?;
        match (config.proxy_type, parsed.scheme()) {
            (ProxyType::Http, "http")
            | (ProxyType::Https, "http" | "https")
            | (ProxyType::Socks5, "socks5" | "socks5h") => Ok(()),
            (_, scheme) => Err(NetworkError::new(
                NetworkErrorCode::NetworkProxyFailed,
                format!(
                    "Proxy '{}' scheme '{scheme}' does not match type {:?}",
                    config.id, config.proxy_type
                ),
            )),
        }
    }

    /// Applies a `ProxyConfig` (and optional vault credentials) to a `reqwest::ClientBuilder`.
    pub fn apply_to_client_builder(
        builder: reqwest::ClientBuilder,
        config: Option<&ProxyConfig>,
        creds: Option<&ProxyCredentials>,
    ) -> Result<reqwest::ClientBuilder, NetworkError> {
        let Some(cfg) = config else {
            return Ok(builder);
        };
        if !cfg.enabled {
            return Ok(builder);
        }
        match cfg.proxy_type {
            ProxyType::Direct => Ok(builder.no_proxy()),
            ProxyType::System => Ok(builder),
            ProxyType::Http | ProxyType::Https | ProxyType::Socks5 => {
                Self::validate_proxy_config(cfg)?;
                let raw_url = cfg.url.as_deref().unwrap_or_default();
                let mut proxy = reqwest::Proxy::all(raw_url).map_err(|e| {
                    NetworkError::new(
                        NetworkErrorCode::NetworkProxyFailed,
                        format!("Failed configuring proxy '{}': {e}", cfg.id),
                    )
                })?;
                if let Some(c) = creds {
                    proxy = proxy.basic_auth(&c.username, &c.password);
                }
                Ok(builder.proxy(proxy))
            }
        }
    }
}
