//! HTTP Cache Store with ETag, Last-Modified, Cache-Control, Vary, stale-while-revalidate,
//! auth-context digest isolation, and tag/session/extension invalidation (ADR-010 Section 8).

use crate::quota::{QuotaDomain, QuotaManager};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uee_core::UeeError;
use uuid::Uuid;

/// Parsed `Cache-Control` directives relevant to UEE HTTP caching.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CacheControlDirectives {
    pub no_store: bool,
    pub no_cache: bool,
    pub private: bool,
    pub public: bool,
    pub must_revalidate: bool,
    pub max_age_secs: Option<u64>,
    pub stale_while_revalidate_secs: Option<u64>,
}

impl CacheControlDirectives {
    pub fn parse(header: &str) -> Self {
        let mut out = Self::default();
        for raw_part in header.split(',') {
            let part = raw_part.trim().to_ascii_lowercase();
            if part.is_empty() {
                continue;
            }
            if part == "no-store" {
                out.no_store = true;
            } else if part == "no-cache" {
                out.no_cache = true;
            } else if part == "private" {
                out.private = true;
            } else if part == "public" {
                out.public = true;
            } else if part == "must-revalidate" {
                out.must_revalidate = true;
            } else if let Some(val) = part.strip_prefix("max-age=") {
                if let Ok(secs) = val.trim_matches('"').parse::<u64>() {
                    out.max_age_secs = Some(secs);
                }
            } else if let Some(val) = part.strip_prefix("stale-while-revalidate=") {
                if let Ok(secs) = val.trim_matches('"').parse::<u64>() {
                    out.stale_while_revalidate_secs = Some(secs);
                }
            }
        }
        out
    }
}

/// Request descriptor for HTTP cache lookup and storage.
#[derive(Debug, Clone)]
pub struct HttpCacheRequest {
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    /// Opaque authentication context (e.g. session ID or token); hashed before storage.
    pub auth_context: Option<String>,
}

/// Response descriptor to store in HTTP cache.
#[derive(Debug, Clone)]
pub struct HttpCacheResponse {
    pub status_code: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// Cached response returned on a cache hit or stale-while-revalidate hit.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedHttpResponse {
    pub cache_key: String,
    pub status_code: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub expires_at: Option<i64>,
}

/// Result of an HTTP cache lookup.
#[derive(Debug, Clone)]
pub enum HttpCacheLookup {
    Miss,
    Fresh(CachedHttpResponse),
    StaleWhileRevalidate(CachedHttpResponse),
    Revalidate {
        cached: CachedHttpResponse,
        etag: Option<String>,
        last_modified: Option<String>,
    },
}

/// HTTP cache store backed by SQLite (`cache_entries`) and filesystem (`http-cache/`).
#[derive(Clone)]
pub struct HttpCacheStore {
    pool: SqlitePool,
    cache_dir: PathBuf,
    quotas: QuotaManager,
}

impl HttpCacheStore {
    pub fn new(pool: SqlitePool, http_cache_dir: impl Into<PathBuf>, quotas: QuotaManager) -> Self {
        Self {
            pool,
            cache_dir: http_cache_dir.into(),
            quotas,
        }
    }

    /// Computes a keyed SHA-256 digest of the authentication context so secrets are never stored.
    pub fn auth_context_digest(auth_context: Option<&str>) -> String {
        match auth_context {
            Some(ctx) if !ctx.is_empty() => {
                let mut hasher = Sha256::new();
                hasher.update(b"uee-http-auth-ctx:");
                hasher.update(ctx.as_bytes());
                hex::encode(hasher.finalize())
            }
            _ => "anonymous".to_string(),
        }
    }

    /// Computes a deterministic cache key from method, URL, and auth-context digest.
    pub fn compute_cache_key(req: &HttpCacheRequest) -> String {
        let auth_digest = Self::auth_context_digest(req.auth_context.as_deref());
        let mut hasher = Sha256::new();
        hasher.update(req.method.to_ascii_uppercase().as_bytes());
        hasher.update(b"|");
        hasher.update(req.url.as_bytes());
        hasher.update(b"|");
        hasher.update(auth_digest.as_bytes());
        hex::encode(hasher.finalize())
    }

    /// Looks up a cached HTTP response at the current wall-clock time.
    pub async fn lookup(
        &self,
        namespace: &str,
        req: &HttpCacheRequest,
    ) -> Result<HttpCacheLookup, UeeError> {
        self.lookup_at(namespace, req, now_epoch_secs()).await
    }

    /// Looks up a cached HTTP response at an explicit timestamp `now_secs` (useful for testing).
    pub async fn lookup_at(
        &self,
        namespace: &str,
        req: &HttpCacheRequest,
        now_secs: i64,
    ) -> Result<HttpCacheLookup, UeeError> {
        let cache_key = Self::compute_cache_key(req);
        let auth_digest = Self::auth_context_digest(req.auth_context.as_deref());

        let row = sqlx::query(
            r#"
            SELECT id, status_code, response_headers_json, etag, last_modified,
                   cache_control, vary_headers_json, content_hash, expires_at,
                   stale_while_revalidate_until
            FROM cache_entries
            WHERE namespace = ?1 AND cache_key = ?2 AND auth_context_digest = ?3
            "#,
        )
        .bind(namespace)
        .bind(&cache_key)
        .bind(&auth_digest)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("HTTP cache lookup failed: {e}")))?;

        let Some(r) = row else {
            return Ok(HttpCacheLookup::Miss);
        };

        // Verify Vary headers match
        let vary_json: Option<String> = r.get("vary_headers_json");
        if let Some(ref vj) = vary_json {
            let varied: BTreeMap<String, Option<String>> = serde_json::from_str(vj)
                .map_err(|e| UeeError::Internal(format!("Invalid vary JSON: {e}")))?;
            if varied.contains_key("*") {
                return Ok(HttpCacheLookup::Miss);
            }
            for (hdr_name, expected_val) in &varied {
                let actual = header_case_insensitive(&req.headers, hdr_name);
                if actual.as_deref() != expected_val.as_deref() {
                    return Ok(HttpCacheLookup::Miss);
                }
            }
        }

        let content_hash: Option<String> = r.get("content_hash");
        let body = match content_hash {
            Some(ref h) if !h.is_empty() => {
                let body_path = self.body_path(h);
                match tokio::fs::read(&body_path).await {
                    Ok(b) => b,
                    Err(_) => return Ok(HttpCacheLookup::Miss),
                }
            }
            _ => Vec::new(),
        };

        let headers_json: String = r.get("response_headers_json");
        let headers: BTreeMap<String, String> = serde_json::from_str(&headers_json)
            .map_err(|e| UeeError::Internal(format!("Invalid cached headers JSON: {e}")))?;
        let etag: Option<String> = r.get("etag");
        let last_modified: Option<String> = r.get("last_modified");
        let expires_at: Option<i64> = r.get("expires_at");
        let swr_until: Option<i64> = r.get("stale_while_revalidate_until");
        let cc_raw: Option<String> = r.get("cache_control");
        let cc = cc_raw
            .as_deref()
            .map(CacheControlDirectives::parse)
            .unwrap_or_default();
        let entry_id: String = r.get("id");

        let _ = sqlx::query("UPDATE cache_entries SET last_accessed_at = ?2 WHERE id = ?1")
            .bind(&entry_id)
            .bind(now_secs)
            .execute(&self.pool)
            .await;

        let cached = CachedHttpResponse {
            cache_key,
            status_code: r.get::<i64, _>("status_code") as u16,
            headers,
            body,
            etag: etag.clone(),
            last_modified: last_modified.clone(),
            expires_at,
        };

        if cc.no_cache {
            return Ok(HttpCacheLookup::Revalidate {
                cached,
                etag,
                last_modified,
            });
        }

        if let Some(exp) = expires_at {
            if now_secs <= exp {
                return Ok(HttpCacheLookup::Fresh(cached));
            }
            if !cc.must_revalidate {
                if let Some(swr_end) = swr_until {
                    if now_secs <= swr_end {
                        return Ok(HttpCacheLookup::StaleWhileRevalidate(cached));
                    }
                }
            }
            return Ok(HttpCacheLookup::Revalidate {
                cached,
                etag,
                last_modified,
            });
        }

        Ok(HttpCacheLookup::Fresh(cached))
    }

    /// Stores an HTTP response in the cache unless forbidden by `Cache-Control: no-store`.
    pub async fn store(
        &self,
        namespace: &str,
        req: &HttpCacheRequest,
        resp: &HttpCacheResponse,
        tags: &[&str],
    ) -> Result<(), UeeError> {
        self.store_at(namespace, req, resp, tags, now_epoch_secs())
            .await
    }

    /// Stores an HTTP response using an explicit timestamp `now_secs` (useful for testing).
    pub async fn store_at(
        &self,
        namespace: &str,
        req: &HttpCacheRequest,
        resp: &HttpCacheResponse,
        tags: &[&str],
        now_secs: i64,
    ) -> Result<(), UeeError> {
        let cc_header = header_case_insensitive(&resp.headers, "cache-control");
        let cc = cc_header
            .as_deref()
            .map(CacheControlDirectives::parse)
            .unwrap_or_default();

        if cc.no_store {
            return Ok(());
        }

        // If Authorization header is present and Cache-Control: public is not set, isolate by auth context
        let effective_auth = if req.auth_context.is_some() {
            req.auth_context.as_deref()
        } else {
            header_case_insensitive(&req.headers, "authorization").as_deref().map(|_| "__header_auth__")
        };
        let auth_digest = Self::auth_context_digest(effective_auth);
        let cache_key = Self::compute_cache_key(&HttpCacheRequest {
            method: req.method.clone(),
            url: req.url.clone(),
            headers: req.headers.clone(),
            auth_context: effective_auth.map(str::to_string),
        });

        let body_len = resp.body.len() as u64;
        if body_len > 0 {
            self.quotas
                .check_and_reserve(namespace, QuotaDomain::HttpCache, body_len)
                .await?;
        }

        let content_hash = if resp.body.is_empty() {
            String::new()
        } else {
            let mut hasher = Sha256::new();
            hasher.update(&resp.body);
            let hash_hex = hex::encode(hasher.finalize());
            tokio::fs::create_dir_all(&self.cache_dir)
                .await
                .map_err(|e| UeeError::Internal(format!("Failed creating http-cache dir: {e}")))?;
            let path = self.body_path(&hash_hex);
            tokio::fs::write(&path, &resp.body)
                .await
                .map_err(|e| UeeError::Internal(format!("Failed writing HTTP cache body: {e}")))?;
            hash_hex
        };

        let expires_at = cc.max_age_secs.map(|age| now_secs + age as i64);
        let swr_until = match (expires_at, cc.stale_while_revalidate_secs) {
            (Some(exp), Some(swr)) if !cc.must_revalidate => Some(exp + swr as i64),
            _ => None,
        };

        let vary_headers_json = header_case_insensitive(&resp.headers, "vary").map(|vary_raw| {
            let mut map = BTreeMap::new();
            for field in vary_raw.split(',') {
                let name = field.trim().to_ascii_lowercase();
                if name.is_empty() {
                    continue;
                }
                if name == "*" {
                    map.insert("*".to_string(), None);
                } else {
                    map.insert(name.clone(), header_case_insensitive(&req.headers, &name));
                }
            }
            serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string())
        });

        let etag = header_case_insensitive(&resp.headers, "etag");
        let last_modified = header_case_insensitive(&resp.headers, "last-modified");
        let headers_json = serde_json::to_string(&resp.headers)
            .map_err(|e| UeeError::Internal(format!("Failed serializing headers: {e}")))?;
        let tags_json = serde_json::to_string(tags)
            .map_err(|e| UeeError::Internal(format!("Failed serializing tags: {e}")))?;

        let id = Uuid::new_v4().to_string();
        sqlx::query(
            r#"
            INSERT INTO cache_entries (
                id, namespace, cache_key, method, normalized_url, status_code,
                response_headers_json, etag, last_modified, cache_control, vary_headers_json,
                auth_context_digest, tags_json, content_hash, content_length,
                expires_at, stale_while_revalidate_until, last_accessed_at, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?18)
            ON CONFLICT(namespace, cache_key) DO UPDATE SET
                status_code = excluded.status_code,
                response_headers_json = excluded.response_headers_json,
                etag = excluded.etag,
                last_modified = excluded.last_modified,
                cache_control = excluded.cache_control,
                vary_headers_json = excluded.vary_headers_json,
                auth_context_digest = excluded.auth_context_digest,
                tags_json = excluded.tags_json,
                content_hash = excluded.content_hash,
                content_length = excluded.content_length,
                expires_at = excluded.expires_at,
                stale_while_revalidate_until = excluded.stale_while_revalidate_until,
                last_accessed_at = excluded.last_accessed_at
            "#,
        )
        .bind(&id)
        .bind(namespace)
        .bind(&cache_key)
        .bind(req.method.to_ascii_uppercase())
        .bind(&req.url)
        .bind(resp.status_code as i64)
        .bind(headers_json)
        .bind(etag)
        .bind(last_modified)
        .bind(cc_header)
        .bind(vary_headers_json)
        .bind(auth_digest)
        .bind(tags_json)
        .bind(content_hash)
        .bind(body_len as i64)
        .bind(expires_at)
        .bind(swr_until)
        .bind(now_secs)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("HTTP cache store failed: {e}")))?;

        Ok(())
    }

    pub async fn invalidate_by_key(&self, namespace: &str, cache_key: &str) -> Result<u64, UeeError> {
        let res = sqlx::query("DELETE FROM cache_entries WHERE namespace = ?1 AND cache_key = ?2")
            .bind(namespace)
            .bind(cache_key)
            .execute(&self.pool)
            .await
            .map_err(|e| UeeError::Internal(format!("Cache invalidate_by_key failed: {e}")))?;
        Ok(res.rows_affected())
    }

    pub async fn invalidate_by_tag(&self, namespace: &str, tag: &str) -> Result<u64, UeeError> {
        let rows = sqlx::query("SELECT id, tags_json FROM cache_entries WHERE namespace = ?1")
            .bind(namespace)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| UeeError::Internal(format!("Cache invalidate_by_tag query failed: {e}")))?;

        let mut removed = 0u64;
        for r in rows {
            let tags_raw: String = r.get("tags_json");
            let tags: Vec<String> = serde_json::from_str(&tags_raw).unwrap_or_default();
            if tags.iter().any(|t| t == tag) {
                let id: String = r.get("id");
                sqlx::query("DELETE FROM cache_entries WHERE id = ?1")
                    .bind(&id)
                    .execute(&self.pool)
                    .await
                    .map_err(|e| UeeError::Internal(e.to_string()))?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub async fn invalidate_by_session(&self, auth_context: &str) -> Result<u64, UeeError> {
        let digest = Self::auth_context_digest(Some(auth_context));
        let res = sqlx::query("DELETE FROM cache_entries WHERE auth_context_digest = ?1")
            .bind(&digest)
            .execute(&self.pool)
            .await
            .map_err(|e| UeeError::Internal(format!("Cache invalidate_by_session failed: {e}")))?;
        Ok(res.rows_affected())
    }

    pub async fn invalidate_by_extension(&self, extension_id: &str) -> Result<u64, UeeError> {
        let prefix = format!("{extension_id}/%");
        let res = sqlx::query(
            "DELETE FROM cache_entries WHERE namespace = ?1 OR namespace LIKE ?2",
        )
        .bind(extension_id)
        .bind(prefix)
        .execute(&self.pool)
        .await
        .map_err(|e| UeeError::Internal(format!("Cache invalidate_by_extension failed: {e}")))?;
        Ok(res.rows_affected())
    }

    fn body_path(&self, hash: &str) -> PathBuf {
        Path::new(&self.cache_dir).join(hash)
    }
}

fn header_case_insensitive(headers: &BTreeMap<String, String>, name: &str) -> Option<String> {
    let target = name.to_ascii_lowercase();
    headers
        .iter()
        .find(|(k, _)| k.to_ascii_lowercase() == target)
        .map(|(_, v)| v.clone())
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
