//! DNS resolution, IP classification, SSRF protection, and DNS rebinding defense (ADR-017 Section 7).

use crate::error::{NetworkError, NetworkErrorCode};
use async_trait::async_trait;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

const DEFAULT_DNS_TTL: Duration = Duration::from_secs(60);

/// Pluggable DNS lookup backend so tests can simulate DNS rebinding without real network.
#[async_trait]
pub trait DnsLookupBackend: Send + Sync {
    async fn lookup(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, NetworkError>;
}

/// Default system DNS lookup backend backed by `tokio::net::lookup_host`.
#[derive(Debug, Default)]
pub struct SystemDnsBackend;

#[async_trait]
impl DnsLookupBackend for SystemDnsBackend {
    async fn lookup(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, NetworkError> {
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| {
                NetworkError::new(
                    NetworkErrorCode::NetworkDnsFailed,
                    format!("DNS resolution failed for '{host}': {e}"),
                )
            })?
            .collect();
        if addrs.is_empty() {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkDnsFailed,
                format!("DNS resolution returned no addresses for '{host}'"),
            ));
        }
        Ok(addrs)
    }
}

#[derive(Debug, Clone)]
struct DnsCacheEntry {
    addrs: Vec<SocketAddr>,
    expires_at: Instant,
}

/// DNS resolver with TTL caching, IP classification, and DNS rebinding validation.
#[derive(Clone)]
pub struct DnsResolver {
    backend: Arc<dyn DnsLookupBackend>,
    cache: Arc<RwLock<HashMap<(String, u16), DnsCacheEntry>>>,
    ttl: Duration,
}

impl Default for DnsResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl DnsResolver {
    pub fn new() -> Self {
        Self {
            backend: Arc::new(SystemDnsBackend),
            cache: Arc::new(RwLock::new(HashMap::new())),
            ttl: DEFAULT_DNS_TTL,
        }
    }

    pub fn with_backend(backend: Arc<dyn DnsLookupBackend>, ttl: Duration) -> Self {
        Self {
            backend,
            cache: Arc::new(RwLock::new(HashMap::new())),
            ttl,
        }
    }

    /// Invalidates any cached entry for `host:port` (e.g., on redirect or expiry).
    pub fn invalidate(&self, host: &str, port: u16) {
        let mut guard = self.cache.write().expect("dns cache lock poisoned");
        guard.remove(&(host.to_ascii_lowercase(), port));
    }

    /// Resolves `host:port` and validates *every* returned IP address against SSRF policy.
    /// Cached entries are also re-validated against `allow_local_network` on every call.
    pub async fn resolve_and_validate(
        &self,
        host: &str,
        port: u16,
        allow_local_network: bool,
    ) -> Result<Vec<SocketAddr>, NetworkError> {
        let normalized_host = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();

        if !allow_local_network && is_internal_hostname(&normalized_host) {
            return Err(NetworkError::new(
                NetworkErrorCode::NetworkDestinationBlocked,
                format!("SSRF protection blocked internal hostname '{host}'"),
            ));
        }

        // Direct IP literal fast-path
        if let Ok(ip) = normalized_host.parse::<IpAddr>() {
            validate_ip(ip, allow_local_network)?;
            return Ok(vec![SocketAddr::new(ip, port)]);
        }

        // Check TTL cache
        let cached = {
            let guard = self.cache.read().expect("dns cache lock poisoned");
            guard
                .get(&(normalized_host.clone(), port))
                .filter(|entry| entry.expires_at > Instant::now())
                .map(|entry| entry.addrs.clone())
        };

        let addrs = if let Some(addrs) = cached {
            addrs
        } else {
            let resolved = self.backend.lookup(&normalized_host, port).await?;
            // Validate all resolved IPs before caching
            for addr in &resolved {
                validate_ip(addr.ip(), allow_local_network)?;
            }
            let mut guard = self.cache.write().expect("dns cache lock poisoned");
            guard.insert(
                (normalized_host, port),
                DnsCacheEntry {
                    addrs: resolved.clone(),
                    expires_at: Instant::now() + self.ttl,
                },
            );
            resolved
        };

        // Always re-validate even cached addresses against the caller's policy
        for addr in &addrs {
            validate_ip(addr.ip(), allow_local_network)?;
        }

        Ok(addrs)
    }
}

/// Validates a single IP address against SSRF rules.
pub fn validate_ip(ip: IpAddr, allow_local_network: bool) -> Result<(), NetworkError> {
    if !allow_local_network && is_restricted_ip(ip) {
        return Err(NetworkError::new(
            NetworkErrorCode::NetworkDestinationBlocked,
            format!("SSRF protection blocked restricted IP address '{ip}'"),
        ));
    }
    Ok(())
}

/// Returns `true` if the hostname refers to localhost, mDNS `.local`, `.internal`, or cloud metadata.
pub fn is_internal_hostname(host: &str) -> bool {
    let lower = host.trim_matches(|c| c == '[' || c == ']').to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower.ends_with(".localdomain")
        || lower == "metadata.google.internal"
        || lower == "metadata"
    {
        return true;
    }

    if let Ok(ip) = lower.parse::<IpAddr>() {
        return is_restricted_ip(ip);
    }

    false
}

/// Returns `true` if `ip` is loopback, private, link-local, metadata, CGNAT, multicast, or unspecified.
pub fn is_restricted_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_restricted_ipv4(v4),
        IpAddr::V6(v6) => is_restricted_ipv6(v6),
    }
}

pub fn is_restricted_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local() // Includes cloud metadata 169.254.169.254
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        // Carrier-grade NAT 100.64.0.0/10
        || (ip.octets()[0] == 100 && (ip.octets()[1] & 0b1100_0000) == 64)
}

pub fn is_restricted_ipv6(ip: Ipv6Addr) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Unique local fc00::/7
        || (ip.segments()[0] & 0xfe00) == 0xfc00
        // Link-local fe80::/10
        || (ip.segments()[0] & 0xffc0) == 0xfe80
        || ip.to_ipv4_mapped().is_some_and(is_restricted_ipv4)
}
