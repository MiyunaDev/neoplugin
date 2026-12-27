use crate::error::RuleEngineError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use url::Url;

/// Parsed Legado HTTP request specification (`url` or `url,{method,body,headers}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegadoUrlSpec {
    pub url: String,
    pub method: String,
    pub body: Option<String>,
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct RawUrlOptions {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    body: Option<serde_json::Value>,
    #[serde(default)]
    headers: Option<HashMap<String, String>>,
}

/// Percent-encodes a search key for URL query/path substitution (RFC 3986 unreserved set).
pub fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let ch = *byte as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

/// Expands Legado URL template placeholders:
/// - `<...{{page}}...>` conditional page segments (stripped when `page <= 1`, unwrapped when `page > 1`)
/// - `{{key}}` and `{{searchKey}}` (URI-encoded)
/// - `{{page}}`
/// - `{{baseUrl}}`
pub fn expand_url_template(
    template: &str,
    key: Option<&str>,
    page: u32,
    base_url: Option<&str>,
) -> String {
    let mut result = expand_conditional_page_blocks(template, page);
    let encoded_key = key.map(encode_uri_component).unwrap_or_default();
    result = result
        .replace("{{key}}", &encoded_key)
        .replace("{{searchKey}}", &encoded_key)
        .replace("{{page}}", &page.to_string())
        .replace("{{baseUrl}}", base_url.unwrap_or(""));
    result
}

fn expand_conditional_page_blocks(input: &str, page: u32) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 1..];
        if let Some(end) = after_open.find('>') {
            let inner = &after_open[..end];
            if inner.contains("{{page}}") {
                if page > 1 {
                    out.push_str(inner);
                }
            } else {
                // Not a conditional page block; preserve verbatim.
                out.push('<');
                out.push_str(inner);
                out.push('>');
            }
            rest = &after_open[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Parses a Legado `url` or `url,{"method":"POST","body":"...","headers":{...}}` string
/// and expands template variables.
pub fn build_url_spec(
    template: &str,
    key: Option<&str>,
    page: u32,
    base_url: Option<&str>,
) -> Result<LegadoUrlSpec, RuleEngineError> {
    let trimmed = template.trim();
    let (raw_url, options_json) = split_url_and_options(trimmed);
    let expanded_url = expand_url_template(raw_url.trim(), key, page, base_url);
    let resolved_url = resolve_url(base_url, &expanded_url).unwrap_or(expanded_url);

    let mut method = "GET".to_string();
    let mut body: Option<String> = None;
    let mut headers = HashMap::new();

    if let Some(opt_str) = options_json {
        let expanded_opt = expand_url_template(opt_str, key, page, base_url);
        let opts: RawUrlOptions =
            serde_json::from_str(&expanded_opt).map_err(|e| RuleEngineError::InvalidRule(
                format!("Invalid URL options JSON: {e}"),
            ))?;
        if let Some(m) = opts.method {
            let m_upper = m.trim().to_ascii_uppercase();
            if !m_upper.is_empty() {
                method = m_upper;
            }
        }
        if let Some(b) = opts.body {
            body = Some(match b {
                serde_json::Value::String(s) => s,
                other => other.to_string(),
            });
        }
        if let Some(h) = opts.headers {
            headers = h;
        }
    }

    Ok(LegadoUrlSpec {
        url: resolved_url,
        method,
        body,
        headers,
    })
}

fn split_url_and_options(input: &str) -> (&str, Option<&str>) {
    // Legado appends `,{"method":...}` after the URL.
    if let Some(idx) = input.find(",{") {
        let (url_part, opt_part) = input.split_at(idx);
        (url_part, Some(&opt_part[1..]))
    } else if let Some(idx) = input.find(", {") {
        let (url_part, opt_part) = input.split_at(idx);
        (url_part, Some(opt_part[1..].trim_start()))
    } else {
        (input, None)
    }
}

/// Resolves a potentially relative `target` URL against `base_url`.
pub fn resolve_url(base_url: Option<&str>, target: &str) -> Option<String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    if let Some(base) = base_url.map(str::trim).filter(|b| !b.is_empty()) {
        if let Ok(base_parsed) = Url::parse(base) {
            if let Ok(joined) = base_parsed.join(trimmed) {
                return Some(joined.to_string());
            }
        }
    }
    Some(trimmed.to_string())
}
