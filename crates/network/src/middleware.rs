//! Ordered security-first network middleware pipeline (ADR-017 Section 11 & 19).

use crate::error::NetworkError;
use crate::policy::RequestContext;
use crate::types::{HttpRequest, HttpResponse};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Arc;
use url::Url;

/// Explicit middleware execution stages (ADR-017 Section 11).
/// Security stages always execute first and cannot be bypassed by lower stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MiddlewareStage {
    Normalization = 0,
    SecurityPolicy = 1,
    AuthAndCookie = 2,
    HeadersAndUserAgent = 3,
    Cache = 4,
    Observability = 5,
}

#[async_trait]
pub trait NetworkMiddleware: Send + Sync {
    fn name(&self) -> &str;
    fn stage(&self) -> MiddlewareStage;

    async fn on_request(
        &self,
        _ctx: &RequestContext,
        _req: &mut HttpRequest,
    ) -> Result<(), NetworkError> {
        Ok(())
    }

    async fn on_response(
        &self,
        _ctx: &RequestContext,
        _resp: &mut HttpResponse,
    ) -> Result<(), NetworkError> {
        Ok(())
    }
}

#[derive(Clone)]
struct RegisteredMiddleware {
    inner: Arc<dyn NetworkMiddleware>,
}

/// Ordered middleware pipeline sorted by `MiddlewareStage`.
#[derive(Clone, Default)]
pub struct NetworkMiddlewarePipeline {
    middlewares: Vec<RegisteredMiddleware>,
}

impl NetworkMiddlewarePipeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a middleware and keeps the pipeline sorted in security-first stage order.
    pub fn add(&mut self, middleware: Arc<dyn NetworkMiddleware>) {
        self.middlewares.push(RegisteredMiddleware { inner: middleware });
        self.middlewares.sort_by_key(|m| m.inner.stage());
    }

    /// Returns the ordered list of middleware names.
    pub fn stage_names(&self) -> Vec<&str> {
        self.middlewares.iter().map(|m| m.inner.name()).collect()
    }

    pub async fn run_request(
        &self,
        ctx: &RequestContext,
        req: &mut HttpRequest,
    ) -> Result<(), NetworkError> {
        for mw in &self.middlewares {
            mw.inner.on_request(ctx, req).await?;
        }
        Ok(())
    }

    pub async fn run_response(
        &self,
        ctx: &RequestContext,
        resp: &mut HttpResponse,
    ) -> Result<(), NetworkError> {
        for mw in self.middlewares.iter().rev() {
            mw.inner.on_response(ctx, resp).await?;
        }
        Ok(())
    }
}

/// Built-in normalization middleware: uppercases HTTP method and sets default `User-Agent` if missing.
#[derive(Debug, Default)]
pub struct DefaultNormalizationMiddleware {
    pub default_user_agent: String,
}

impl DefaultNormalizationMiddleware {
    pub fn new(user_agent: impl Into<String>) -> Self {
        Self {
            default_user_agent: user_agent.into(),
        }
    }
}

#[async_trait]
impl NetworkMiddleware for DefaultNormalizationMiddleware {
    fn name(&self) -> &str {
        "default_normalization"
    }

    fn stage(&self) -> MiddlewareStage {
        MiddlewareStage::Normalization
    }

    async fn on_request(
        &self,
        _ctx: &RequestContext,
        req: &mut HttpRequest,
    ) -> Result<(), NetworkError> {
        req.method = req.method.trim().to_ascii_uppercase();
        if !self.default_user_agent.is_empty()
            && !req
                .headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case("user-agent"))
        {
            req.headers
                .insert("User-Agent".to_string(), self.default_user_agent.clone());
        }
        Ok(())
    }
}

const REDACTED_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "x-auth-token",
    "x-access-token",
];

const REDACTED_QUERY_KEYS: &[&str] = &[
    "token",
    "access_token",
    "api_key",
    "apikey",
    "secret",
    "password",
    "auth",
];

/// Redacts sensitive HTTP headers for safe observability logging (ADR-017 Section 19).
pub fn redact_headers(headers: &HashMap<String, String>) -> HashMap<String, String> {
    headers
        .iter()
        .map(|(k, v)| {
            let lower = k.to_ascii_lowercase();
            if REDACTED_HEADERS.contains(&lower.as_str()) {
                (k.clone(), "[REDACTED]".to_string())
            } else {
                (k.clone(), v.clone())
            }
        })
        .collect()
}

/// Redacts sensitive query parameters in URLs for safe logging (ADR-017 Section 19).
pub fn redact_url_query(raw_url: &str) -> String {
    let Ok(mut url) = Url::parse(raw_url) else {
        return raw_url.to_string();
    };
    if url.query().is_none() {
        return url.to_string();
    }
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| {
            let lower = k.to_ascii_lowercase();
            if REDACTED_QUERY_KEYS.contains(&lower.as_str()) {
                (k.into_owned(), "REDACTED".to_string())
            } else {
                (k.into_owned(), v.into_owned())
            }
        })
        .collect();
    {
        let mut qp = url.query_pairs_mut();
        qp.clear();
        for (k, v) in pairs {
            qp.append_pair(&k, &v);
        }
    }
    url.to_string()
}
