//! Postcard binary codec helpers and Aidoku `source.json` / `settings.json` / `Media` / `Chapter` / `Page` normalization.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use uee_adapter_api::{ItemType, PreferenceEntry, SourceDescriptor};
use uee_cap_source::{Chapter, Content, ContentPage, Media, MediaType, PageContent};
use uee_core::UeeError;

/// Aidoku `source.json` `info` object.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AidokuSourceInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: Value,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub urls: Vec<String>,
    #[serde(default)]
    pub content_rating: Option<u8>,
    #[serde(default)]
    pub nsfw: Option<bool>,
    #[serde(default)]
    pub icon_url: Option<String>,
}

/// Aidoku `source.json` root structure (supports both `{ "info": ... }` and flat object).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AidokuSourceJson {
    #[serde(default)]
    pub info: Option<AidokuSourceInfo>,
    #[serde(default)]
    pub listings: Vec<Value>,
    #[serde(flatten)]
    pub extra: HashMap<String, Value>,
}

/// Aidoku `settings.json` entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AidokuSettingEntry {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub values: Vec<Value>,
    #[serde(default)]
    pub titles: Vec<Value>,
    #[serde(default)]
    pub items: Vec<AidokuSettingEntry>,
}

/// Aidoku manga publication status values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum AidokuMangaStatus {
    Unknown = 0,
    Ongoing = 1,
    Completed = 2,
    Cancelled = 3,
    Hiatus = 4,
}

impl AidokuMangaStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Ongoing => "ongoing",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Hiatus => "hiatus",
        }
    }
}

/// Postcard-serializable Aidoku `Manga` model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AidokuManga {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub status: u8,
    #[serde(default)]
    pub content_rating: u8,
    #[serde(default)]
    pub viewer: u8,
}

/// Postcard-serializable Aidoku `MangaPageResult` model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AidokuMangaPageResult {
    pub entries: Vec<AidokuManga>,
    pub has_next_page: bool,
}

/// Postcard-serializable Aidoku `Chapter` model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AidokuChapter {
    pub key: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub chapter_number: Option<f32>,
    #[serde(default)]
    pub volume_number: Option<f32>,
    #[serde(default)]
    pub date_uploaded: Option<i64>,
    #[serde(default)]
    pub scanlators: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

/// Postcard-serializable Aidoku `Page` model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AidokuPage {
    #[serde(default)]
    pub index: i32,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub base64: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
}

/// Encodes `value` into Aidoku-compatible Postcard binary bytes.
pub fn encode_postcard<T: Serialize>(value: &T) -> Result<Vec<u8>, UeeError> {
    postcard::to_allocvec(value)
        .map_err(|e| UeeError::Internal(format!("Postcard encode failed: {e}")))
}

/// Decodes Postcard binary `bytes` into `T`.
pub fn decode_postcard<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, UeeError> {
    postcard::from_bytes(bytes)
        .map_err(|e| UeeError::Validation(format!("Postcard decode failed: {e}")))
}

/// Encodes a JSON default value from `settings.json` into Postcard wire bytes
/// matching Aidoku `defaults::get` expectations.
pub fn encode_default_value_postcard(value: &Value) -> Result<Vec<u8>, UeeError> {
    match value {
        Value::Bool(b) => encode_postcard(b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                encode_postcard(&(i as i32))
            } else if let Some(f) = n.as_f64() {
                encode_postcard(&(f as f32))
            } else {
                encode_postcard(&0_i32)
            }
        }
        Value::String(s) => encode_postcard(s),
        Value::Array(arr) => {
            let strings: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            encode_postcard(&strings)
        }
        Value::Null | Value::Object(_) => encode_postcard(&value.to_string()),
    }
}

/// Parses an Aidoku `source.json` payload into a normalized [`SourceDescriptor`].
pub fn parse_source_json(payload: &[u8]) -> Result<SourceDescriptor, UeeError> {
    let raw: Value = serde_json::from_slice(payload)
        .map_err(|e| UeeError::Validation(format!("Invalid Aidoku source.json: {e}")))?;

    let info_val = raw.get("info").cloned().unwrap_or_else(|| raw.clone());
    let info: AidokuSourceInfo = serde_json::from_value(info_val)
        .map_err(|e| UeeError::Validation(format!("Invalid Aidoku source info: {e}")))?;

    if info.id.trim().is_empty() {
        return Err(UeeError::Validation(
            "Aidoku source.json missing non-empty id".into(),
        ));
    }

    let version = match &info.version {
        Value::Number(n) => n.to_string(),
        Value::String(s) if !s.trim().is_empty() => s.clone(),
        _ => "0".into(),
    };

    let base_url = info.url.clone().or_else(|| info.urls.first().cloned());
    let language = info
        .lang
        .clone()
        .or_else(|| info.languages.first().cloned());
    let nsfw = info.nsfw.unwrap_or(false) || info.content_rating.unwrap_or(0) >= 2;

    let mut metadata = json!({});
    if let Some(listings) = raw.get("listings") {
        metadata["listings"] = listings.clone();
    }

    Ok(SourceDescriptor {
        id: info.id,
        ecosystem_id: "aidoku".into(),
        name: info.name,
        version,
        base_url,
        language,
        item_types: vec![ItemType::Manga],
        package_url: None,
        icon_url: info.icon_url,
        nsfw,
        metadata,
    })
}

/// Extracts flattened [`PreferenceEntry`] items from Aidoku `settings.json` JSON value.
pub fn parse_settings_entries(settings_json: &Value) -> Vec<PreferenceEntry> {
    fn collect(entries: &[AidokuSettingEntry], out: &mut Vec<PreferenceEntry>) {
        for entry in entries {
            if !entry.items.is_empty() {
                collect(&entry.items, out);
            }
            if let Some(key) = entry.key.as_ref().filter(|k| !k.trim().is_empty()) {
                let default_val = entry.default.clone();
                let value = default_val.clone().unwrap_or(Value::Null);
                let options = if !entry.values.is_empty() {
                    entry.values.clone()
                } else {
                    entry.titles.clone()
                };
                out.push(PreferenceEntry {
                    key: key.clone(),
                    title: entry.title.clone(),
                    kind: entry.kind.clone(),
                    value,
                    default_value: default_val,
                    options,
                });
            }
        }
    }

    let Ok(parsed) = serde_json::from_value::<Vec<AidokuSettingEntry>>(settings_json.clone())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect(&parsed, &mut out);
    out
}

/// Normalizes an [`AidokuManga`] into a UEE [`Media`].
pub fn aidoku_manga_to_media(source_id: &str, manga: &AidokuManga) -> Media {
    let status = match manga.status {
        1 => AidokuMangaStatus::Ongoing,
        2 => AidokuMangaStatus::Completed,
        3 => AidokuMangaStatus::Cancelled,
        4 => AidokuMangaStatus::Hiatus,
        _ => AidokuMangaStatus::Unknown,
    };

    Media {
        id: manga.key.clone(),
        source_id: source_id.to_string(),
        title: manga.title.clone(),
        alternative_titles: None,
        cover: manga.cover.clone(),
        description: manga.description.clone(),
        media_type: MediaType::Manga,
        url: manga.url.clone(),
        status: Some(status.as_str().to_string()),
        genres: if manga.tags.is_empty() {
            None
        } else {
            Some(manga.tags.clone())
        },
        authors: if manga.authors.is_empty() {
            None
        } else {
            Some(manga.authors.clone())
        },
        metadata: None,
    }
}

/// Normalizes an [`AidokuChapter`] into a UEE [`Chapter`].
pub fn aidoku_chapter_to_chapter(
    source_id: &str,
    media_id: &str,
    chapter: &AidokuChapter,
) -> Chapter {
    let title = chapter
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| match chapter.chapter_number {
            Some(n) => format!("Chapter {n}"),
            None => chapter.key.clone(),
        });

    Chapter {
        id: chapter.key.clone(),
        media_id: media_id.to_string(),
        source_id: source_id.to_string(),
        title,
        number: chapter.chapter_number.map(f64::from),
        volume: chapter.volume_number.map(|v| v.max(0.0) as u32),
        language: chapter.language.clone(),
        url: chapter.url.clone(),
        published_at: chapter.date_uploaded.map(|ts| ts.to_string()),
        scanlator: chapter.scanlators.first().cloned(),
        metadata: None,
    }
}

/// Normalizes a slice of [`AidokuPage`] into a UEE [`Content::Pages`].
pub fn aidoku_pages_to_content(pages: &[AidokuPage]) -> Content {
    let normalized = pages
        .iter()
        .enumerate()
        .map(|(idx, p)| {
            let url = p
                .url
                .clone()
                .or_else(|| p.base64.as_ref().map(|b| format!("data:image/png;base64,{b}")))
                .unwrap_or_default();
            let index = if p.index >= 0 {
                p.index as u32
            } else {
                idx as u32
            };
            ContentPage {
                index,
                url,
                headers: None,
                metadata: None,
            }
        })
        .collect();
    Content::Pages(PageContent { pages: normalized })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postcard_roundtrip_for_manga_chapter_and_pages() {
        let manga = AidokuManga {
            key: "manga-1".into(),
            title: "Test Manga".into(),
            cover: Some("https://cdn.example.com/cover.jpg".into()),
            artists: vec!["Artist".into()],
            authors: vec!["Author".into()],
            description: Some("A test manga".into()),
            url: Some("https://example.com/manga-1".into()),
            tags: vec!["Action".into()],
            status: 1,
            content_rating: 0,
            viewer: 0,
        };
        let encoded_manga = encode_postcard(&manga).unwrap();
        let decoded_manga: AidokuManga = decode_postcard(&encoded_manga).unwrap();
        assert_eq!(decoded_manga, manga);

        let media = aidoku_manga_to_media("en.demo", &decoded_manga);
        assert_eq!(media.id, "manga-1");
        assert_eq!(media.status.as_deref(), Some("ongoing"));
        assert_eq!(media.media_type, MediaType::Manga);

        let ch = AidokuChapter {
            key: "ch-1".into(),
            title: None,
            chapter_number: Some(1.5),
            volume_number: Some(1.0),
            date_uploaded: Some(1700000000),
            scanlators: vec!["GroupA".into()],
            url: Some("https://example.com/ch-1".into()),
            language: Some("en".into()),
        };
        let encoded_ch = encode_postcard(&ch).unwrap();
        let decoded_ch: AidokuChapter = decode_postcard(&encoded_ch).unwrap();
        assert_eq!(decoded_ch, ch);
        let norm_ch = aidoku_chapter_to_chapter("en.demo", "manga-1", &decoded_ch);
        assert_eq!(norm_ch.title, "Chapter 1.5");
        assert_eq!(norm_ch.scanlator.as_deref(), Some("GroupA"));

        let pages = vec![AidokuPage {
            index: 0,
            url: Some("https://cdn.example.com/p0.jpg".into()),
            base64: None,
            text: None,
        }];
        let encoded_pages = encode_postcard(&pages).unwrap();
        let decoded_pages: Vec<AidokuPage> = decode_postcard(&encoded_pages).unwrap();
        let content = aidoku_pages_to_content(&decoded_pages);
        match content {
            Content::Pages(pc) => {
                assert_eq!(pc.pages.len(), 1);
                assert_eq!(pc.pages[0].url, "https://cdn.example.com/p0.jpg");
            }
            _ => panic!("expected Content::Pages"),
        }
    }

    #[test]
    fn parses_source_json_and_settings_json() {
        let source_bytes = br#"{
            "info": {
                "id": "en.sample",
                "name": "Sample Source",
                "version": 3,
                "lang": "en",
                "urls": ["https://sample.example.com"],
                "contentRating": 2
            },
            "listings": [{"name": "Popular"}]
        }"#;
        let desc = parse_source_json(source_bytes).unwrap();
        assert_eq!(desc.id, "en.sample");
        assert_eq!(desc.version, "3");
        assert_eq!(desc.base_url.as_deref(), Some("https://sample.example.com"));
        assert!(desc.nsfw);

        let settings = json!([
            {
                "type": "group",
                "title": "General",
                "items": [
                    { "type": "switch", "key": "highRes", "title": "High Res", "default": true },
                    { "type": "select", "key": "quality", "title": "Quality", "default": "hd", "values": ["sd", "hd"] }
                ]
            }
        ]);
        let prefs = parse_settings_entries(&settings);
        assert_eq!(prefs.len(), 2);
        assert_eq!(prefs[0].key, "highRes");
        assert_eq!(prefs[0].default_value, Some(json!(true)));
        assert_eq!(prefs[1].options.len(), 2);
    }
}
