//! Aniyomi / Tachiyomi repository parser supporting `index.pb` (gzipped protobuf) and `index.min.json`.

use crate::proto::{decode_index_pb, is_gzip, ProtoExtensionRecord};
use serde::Deserialize;
use serde_json::{json, Value};
use uee_adapter_api::{AdapterError, ItemType, RepositoryParseResult, SourceDescriptor};
use uee_core::UeeError;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexMinSourceEntry {
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexMinEntry {
    name: String,
    pkg: String,
    apk: String,
    #[serde(default)]
    lang: Option<String>,
    #[serde(default)]
    code: Option<u64>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    nsfw: Option<Value>,
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    jar_url: Option<String>,
    #[serde(default)]
    sources: Vec<IndexMinSourceEntry>,
}

fn value_to_id_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn value_to_nsfw(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => s == "1" || s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn repo_base_url(repo_url: Option<&str>) -> Option<String> {
    let raw = repo_url?.trim().trim_end_matches('/');
    if raw.is_empty() {
        return None;
    }
    for suffix in ["/index.min.json", "/index.pb", "/repo.json"] {
        if let Some(stripped) = raw.strip_suffix(suffix) {
            return Some(stripped.to_string());
        }
    }
    Some(raw.to_string())
}

fn detect_item_types(name: &str, pkg: &str) -> Vec<ItemType> {
    if name.starts_with("Aniyomi:") || pkg.contains(".animeextension.") {
        vec![ItemType::Anime]
    } else if name.starts_with("Tachiyomi:") || pkg.contains(".extension.") {
        vec![ItemType::Manga]
    } else {
        vec![ItemType::Manga]
    }
}

fn resolve_apk_url(base: Option<&str>, apk: &str) -> Option<String> {
    if apk.is_empty() {
        return None;
    }
    if apk.starts_with("http://") || apk.starts_with("https://") {
        Some(apk.to_string())
    } else if let Some(b) = base {
        Some(format!("{b}/apk/{apk}"))
    } else {
        Some(apk.to_string())
    }
}

fn proto_to_descriptor(rec: ProtoExtensionRecord, base: Option<&str>) -> SourceDescriptor {
    let source_id = rec
        .sources
        .first()
        .map(|s| s.id.to_string())
        .filter(|id| id != "0")
        .or_else(|| (!rec.pkg.is_empty()).then(|| rec.pkg.clone()))
        .unwrap_or_else(|| rec.name.clone());

    let base_url = rec
        .sources
        .first()
        .map(|s| s.base_url.clone())
        .filter(|s| !s.is_empty());

    let package_url = resolve_apk_url(base, &rec.apk);
    let icon_url = rec
        .icon_url
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| base.map(|b| format!("{b}/icon/{}.png", rec.pkg)));

    let sources_meta: Vec<Value> = rec
        .sources
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "name": s.name,
                "lang": s.lang,
                "baseUrl": s.base_url,
            })
        })
        .collect();

    SourceDescriptor {
        id: source_id,
        ecosystem_id: "aniyomi".to_string(),
        name: rec.name.clone(),
        version: if rec.version.is_empty() {
            "1.0.0".to_string()
        } else {
            rec.version.clone()
        },
        base_url,
        language: rec.lang.clone(),
        item_types: detect_item_types(&rec.name, &rec.pkg),
        package_url,
        icon_url,
        nsfw: rec.nsfw,
        metadata: json!({
            "pkg": rec.pkg,
            "apk": rec.apk,
            "code": rec.code,
            "jarUrl": rec.jar_url,
            "sources": sources_meta,
        }),
    }
}

fn json_entry_to_descriptor(entry: IndexMinEntry, base: Option<&str>) -> SourceDescriptor {
    let source_id = entry
        .sources
        .first()
        .and_then(|s| s.id.as_ref().and_then(value_to_id_string))
        .or_else(|| entry.id.as_ref().and_then(value_to_id_string))
        .or_else(|| (!entry.pkg.is_empty()).then(|| entry.pkg.clone()))
        .unwrap_or_else(|| entry.name.clone());

    let base_url = entry
        .sources
        .first()
        .and_then(|s| s.base_url.clone())
        .filter(|s| !s.is_empty());

    let package_url = resolve_apk_url(base, &entry.apk);
    let icon_url = entry
        .icon_url
        .filter(|s| !s.is_empty())
        .or_else(|| base.map(|b| format!("{b}/icon/{}.png", entry.pkg)));

    let apk_stem = entry.apk.strip_suffix(".apk").unwrap_or(&entry.apk);
    let jar_url = entry
        .jar_url
        .filter(|s| !s.is_empty())
        .or_else(|| base.map(|b| format!("{b}/jar/{apk_stem}.jar")));

    let sources_meta: Vec<Value> = entry
        .sources
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "name": s.name,
                "lang": s.lang,
                "baseUrl": s.base_url,
            })
        })
        .collect();

    SourceDescriptor {
        id: source_id,
        ecosystem_id: "aniyomi".to_string(),
        name: entry.name.clone(),
        version: entry.version.unwrap_or_else(|| "1.0.0".to_string()),
        base_url,
        language: entry.lang,
        item_types: detect_item_types(&entry.name, &entry.pkg),
        package_url,
        icon_url,
        nsfw: value_to_nsfw(entry.nsfw.as_ref()),
        metadata: json!({
            "pkg": entry.pkg,
            "apk": entry.apk,
            "code": entry.code,
            "jarUrl": jar_url,
            "sources": sources_meta,
        }),
    }
}

/// Parses either `index.pb` (gzipped protobuf) or `index.min.json` into normalized [`SourceDescriptor`]s.
pub fn parse_aniyomi_repository(
    repo_url: Option<&str>,
    payload: &[u8],
) -> Result<RepositoryParseResult, UeeError> {
    if payload.is_empty() {
        return Err(AdapterError::InvalidPayload("Empty repository payload".into()).into());
    }

    let base = repo_base_url(repo_url);
    let url_is_pb = repo_url.is_some_and(|u| u.trim_end().ends_with(".pb"));

    if is_gzip(payload) || url_is_pb {
        let decoded = decode_index_pb(payload)?;
        let sources = decoded
            .extensions
            .into_iter()
            .map(|rec| proto_to_descriptor(rec, base.as_deref()))
            .collect();
        return Ok(RepositoryParseResult {
            ecosystem_id: "aniyomi".to_string(),
            repo_format: "index.pb".to_string(),
            repo_url: repo_url.map(str::to_string),
            sources,
        });
    }

    let trimmed = payload
        .iter()
        .copied()
        .find(|b| !b.is_ascii_whitespace());

    if trimmed == Some(b'[') {
        let entries: Vec<IndexMinEntry> = serde_json::from_slice(payload).map_err(|e| {
            AdapterError::InvalidPayload(format!("Invalid index.min.json payload: {e}"))
        })?;
        let sources = entries
            .into_iter()
            .map(|e| json_entry_to_descriptor(e, base.as_deref()))
            .collect();
        return Ok(RepositoryParseResult {
            ecosystem_id: "aniyomi".to_string(),
            repo_format: "index.min.json".to_string(),
            repo_url: repo_url.map(str::to_string),
            sources,
        });
    }

    // Fallback: try raw uncompressed protobuf wire format
    if let Ok(decoded) = decode_index_pb(payload) {
        if !decoded.extensions.is_empty() || decoded.external_list_url.is_some() {
            let sources = decoded
                .extensions
                .into_iter()
                .map(|rec| proto_to_descriptor(rec, base.as_deref()))
                .collect();
            return Ok(RepositoryParseResult {
                ecosystem_id: "aniyomi".to_string(),
                repo_format: "index.pb".to_string(),
                repo_url: repo_url.map(str::to_string),
                sources,
            });
        }
    }

    Err(AdapterError::InvalidPayload(
        "Unrecognized Aniyomi repository format (expected index.min.json or index.pb)".into(),
    )
    .into())
}
