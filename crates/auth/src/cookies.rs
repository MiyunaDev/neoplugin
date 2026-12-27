//! HTTP Cookie Manager with per-source-instance isolation, RFC-style matching,
//! HttpOnly protection, and permission-gated import/export (ADR-009 Section 8).

use crate::error::{AuthenticationError, AuthenticationErrorCode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

/// Cookie `SameSite` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

/// HTTP cookie model per ADR-009 Section 8.1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    /// Optional expiration timestamp in Unix epoch seconds.
    pub expires: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<SameSite>,
    #[serde(default)]
    pub host_only: bool,
}

/// Manages isolated cookie jars keyed by `source_instance_id`.
#[derive(Default)]
pub struct CookieManager {
    jars: RwLock<HashMap<String, Vec<Cookie>>>,
}

impl CookieManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Extension-facing `get_cookies`: returns matching non-expired cookies,
    /// **withholding `http_only` cookies** so extensions cannot read HttpOnly secrets.
    pub fn get_cookies(
        &self,
        source_instance_id: &str,
        url_str: &str,
    ) -> Result<Vec<Cookie>, AuthenticationError> {
        let all = self.matching_cookies(source_instance_id, url_str, now_epoch_secs())?;
        Ok(all.into_iter().filter(|c| !c.http_only).collect())
    }

    /// Host-facing cookie retrieval for HTTP Host Service requests (includes `http_only` cookies).
    pub fn get_cookies_for_host_request(
        &self,
        source_instance_id: &str,
        url_str: &str,
    ) -> Result<Vec<Cookie>, AuthenticationError> {
        self.matching_cookies(source_instance_id, url_str, now_epoch_secs())
    }

    /// Sets/replaces cookies for `source_instance_id` scoped to `url_str`.
    pub fn set_cookies(
        &self,
        source_instance_id: &str,
        url_str: &str,
        cookies: Vec<Cookie>,
    ) -> Result<(), AuthenticationError> {
        let parsed = parse_url(url_str)?;
        let req_host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        let now = now_epoch_secs();

        let mut jars = self.jars.write().map_err(|_| lock_err())?;
        let jar = jars.entry(source_instance_id.to_string()).or_default();

        for mut cookie in cookies {
            if cookie.domain.is_empty() {
                cookie.domain = req_host.clone();
                cookie.host_only = true;
            }
            if cookie.path.is_empty() {
                cookie.path = "/".to_string();
            }
            if !domain_matches(&req_host, &cookie.domain, cookie.host_only) {
                return Err(AuthenticationError::new(
                    AuthenticationErrorCode::InvalidCredentials,
                    format!(
                        "Cookie domain '{}' does not match request host '{}'",
                        cookie.domain, req_host
                    ),
                    false,
                ));
            }

            // Replace existing cookie with same (name, domain, path)
            jar.retain(|c| {
                !(c.name == cookie.name
                    && c.domain.eq_ignore_ascii_case(&cookie.domain)
                    && c.path == cookie.path)
            });

            // Only keep if not already expired
            if cookie.expires.map(|exp| exp > now).unwrap_or(true) {
                jar.push(cookie);
            }
        }
        Ok(())
    }

    /// Clears all cookies in `source_instance_id`'s jar.
    pub fn clear_cookies(&self, source_instance_id: &str) -> Result<(), AuthenticationError> {
        let mut jars = self.jars.write().map_err(|_| lock_err())?;
        jars.remove(source_instance_id);
        Ok(())
    }

    /// Permission-gated cookie import.
    pub fn import_cookies(
        &self,
        source_instance_id: &str,
        has_permission: bool,
        cookies: Vec<Cookie>,
    ) -> Result<(), AuthenticationError> {
        if !has_permission {
            return Err(AuthenticationError::new(
                AuthenticationErrorCode::AuthRequired,
                "Permission required to import cookies",
                false,
            ));
        }
        let now = now_epoch_secs();
        let mut jars = self.jars.write().map_err(|_| lock_err())?;
        let jar = jars.entry(source_instance_id.to_string()).or_default();
        for cookie in cookies {
            jar.retain(|c| {
                !(c.name == cookie.name
                    && c.domain.eq_ignore_ascii_case(&cookie.domain)
                    && c.path == cookie.path)
            });
            if cookie.expires.map(|exp| exp > now).unwrap_or(true) {
                jar.push(cookie);
            }
        }
        Ok(())
    }

    /// Permission-gated cookie export.
    pub fn export_cookies(
        &self,
        source_instance_id: &str,
        has_permission: bool,
    ) -> Result<Vec<Cookie>, AuthenticationError> {
        if !has_permission {
            return Err(AuthenticationError::new(
                AuthenticationErrorCode::AuthRequired,
                "Permission required to export cookies",
                false,
            ));
        }
        let now = now_epoch_secs();
        let jars = self.jars.read().map_err(|_| lock_err())?;
        Ok(jars
            .get(source_instance_id)
            .map(|jar| {
                jar.iter()
                    .filter(|c| c.expires.map(|exp| exp > now).unwrap_or(true))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    fn matching_cookies(
        &self,
        source_instance_id: &str,
        url_str: &str,
        now: i64,
    ) -> Result<Vec<Cookie>, AuthenticationError> {
        let parsed = parse_url(url_str)?;
        let req_host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        let req_path = parsed.path();
        let is_https = parsed.scheme().eq_ignore_ascii_case("https");

        let jars = self.jars.read().map_err(|_| lock_err())?;
        let Some(jar) = jars.get(source_instance_id) else {
            return Ok(Vec::new());
        };

        Ok(jar
            .iter()
            .filter(|c| c.expires.map(|exp| exp > now).unwrap_or(true))
            .filter(|c| !c.secure || is_https)
            .filter(|c| domain_matches(&req_host, &c.domain, c.host_only))
            .filter(|c| path_matches(req_path, &c.path))
            .cloned()
            .collect())
    }
}

fn parse_url(raw: &str) -> Result<Url, AuthenticationError> {
    Url::parse(raw).map_err(|e| {
        AuthenticationError::new(
            AuthenticationErrorCode::InvalidCredentials,
            format!("Invalid cookie URL: {e}"),
            false,
        )
    })
}

fn domain_matches(req_host: &str, cookie_domain: &str, host_only: bool) -> bool {
    let cd = cookie_domain.trim_start_matches('.').to_ascii_lowercase();
    if req_host == cd {
        return true;
    }
    if host_only {
        return false;
    }
    req_host.ends_with(&format!(".{cd}"))
}

fn path_matches(req_path: &str, cookie_path: &str) -> bool {
    if cookie_path == "/" {
        return true;
    }
    if !req_path.starts_with(cookie_path) {
        return false;
    }
    req_path.len() == cookie_path.len()
        || cookie_path.ends_with('/')
        || req_path.as_bytes().get(cookie_path.len()) == Some(&b'/')
}

fn lock_err() -> AuthenticationError {
    AuthenticationError::new(
        AuthenticationErrorCode::CredentialStorageError,
        "Cookie jar lock poisoned",
        false,
    )
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
