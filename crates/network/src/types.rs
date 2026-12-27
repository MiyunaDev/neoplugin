//! Domain-neutral HTTP request and response abstractions (ADR-017 Section 4).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Supported HTTP response body decoding modes (ADR-017 Section 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ResponseType {
    Json,
    #[default]
    Text,
    Binary,
    Stream,
}

/// Request body variants (ADR-017 Section 4.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "lowercase")]
pub enum RequestBody {
    Text(String),
    Json(serde_json::Value),
    Binary(Vec<u8>),
    Form(HashMap<String, String>),
}

impl RequestBody {
    /// Approximate byte size for request body quota enforcement.
    pub fn byte_len(&self) -> usize {
        match self {
            Self::Text(s) => s.len(),
            Self::Json(v) => v.to_string().len(),
            Self::Binary(b) => b.len(),
            Self::Form(m) => m.iter().map(|(k, v)| k.len() + v.len() + 2).sum(),
        }
    }
}

/// Normalized HTTP request model (ADR-017 Section 4.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpRequest {
    pub url: String,
    pub method: String,
    pub headers: HashMap<String, String>,
    pub body: Option<RequestBody>,
    pub timeout_ms: Option<u64>,
    pub response_type: ResponseType,
}

impl HttpRequest {
    pub fn new(method: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            method: method.into().to_ascii_uppercase(),
            headers: HashMap::new(),
            body: None,
            timeout_ms: None,
            response_type: ResponseType::Text,
        }
    }

    pub fn get(url: impl Into<String>) -> Self {
        Self::new("GET", url)
    }

    pub fn post(url: impl Into<String>, body: RequestBody) -> Self {
        let mut req = Self::new("POST", url);
        req.body = Some(body);
        req
    }
}

/// Normalized HTTP response model (ADR-017 Section 4.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub final_url: String,
    pub redirected: bool,
}

impl HttpResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        serde_json::from_slice(&self.body)
    }
}
