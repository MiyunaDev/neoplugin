//! Unified Source API Capability Provider (`source.media`) separated from Agnostic Core.

pub mod models;
pub use models::*;

use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use uee_broker::CapabilityProvider;
use uee_core::UeeError;
use uee_permissions::PermissionGrant;
use uee_runtime_manager::RuntimeManager;

/// Core and optional `source.media` operations defined by ADR-006 §7 & §7.1,
/// plus UEE Source API operation aliases.
pub const SOURCE_OPERATIONS: &[&str] = &[
    // Core operations
    "getMetadata",
    "search",
    "getPopular",
    "getLatest",
    "getDetails",
    "getChapters",
    "getContent",
    // Optional ADR-006 operations
    "getFilters",
    "getLatestUpdates",
    "getRecommendations",
    "getRelated",
    "getPopularTags",
    "checkAvailability",
    // UEE Source API aliases
    "getDetail",
    "getPageList",
    "getVideoList",
    "getNovelContent",
    "getFilterList",
    "getPreference",
    "setPreference",
];

pub struct SourceCapabilityProvider {
    runtime_manager: Arc<RuntimeManager>,
}

impl SourceCapabilityProvider {
    pub fn new(runtime_manager: Arc<RuntimeManager>) -> Self {
        Self { runtime_manager }
    }
}

#[async_trait]
impl CapabilityProvider for SourceCapabilityProvider {
    fn capability_id(&self) -> &str {
        "source.media"
    }

    fn supported_operations(&self) -> Vec<String> {
        SOURCE_OPERATIONS.iter().map(|s| (*s).to_string()).collect()
    }

    async fn invoke(
        &self,
        plugin_id: &str,
        operation: &str,
        args: Value,
        _grant: &PermissionGrant,
    ) -> Result<Value, UeeError> {
        if !SOURCE_OPERATIONS.contains(&operation) {
            return Err(UeeError::Validation(format!(
                "Unsupported source.media operation: '{operation}'"
            )));
        }
        let target_plugin = args
            .get("sourcePluginId")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| plugin_id.to_string());
        self.runtime_manager
            .invoke(&target_plugin, operation, args)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use uee_broker::CapabilityBroker;
    use uee_permissions::{PermissionConstraints, PermissionStatus, PermissionStore};

    fn dummy_grant(capability: &str) -> PermissionGrant {
        PermissionGrant {
            plugin_id: "com.example.src".into(),
            capability: capability.into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints::default(),
        }
    }

    #[test]
    fn source_operations_include_core_and_optional_adr006() {
        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let rm = Arc::new(RuntimeManager::new(broker));
        let provider = SourceCapabilityProvider::new(rm);
        assert_eq!(provider.capability_id(), "source.media");
        let ops = provider.supported_operations();
        for expected in [
            "getMetadata",
            "search",
            "getPopular",
            "getLatest",
            "getDetails",
            "getChapters",
            "getContent",
            "getFilters",
            "getLatestUpdates",
            "getRecommendations",
            "getRelated",
            "getPopularTags",
            "checkAvailability",
        ] {
            assert!(ops.contains(&expected.to_string()), "missing {expected}");
        }
    }

    #[test]
    fn source_operations_include_uee_aliases() {
        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let rm = Arc::new(RuntimeManager::new(broker));
        let provider = SourceCapabilityProvider::new(rm);
        let ops = provider.supported_operations();
        for alias in [
            "getDetail",
            "getPageList",
            "getVideoList",
            "getNovelContent",
            "getFilterList",
            "getPreference",
            "setPreference",
        ] {
            assert!(ops.contains(&alias.to_string()), "missing alias {alias}");
        }
        assert_eq!(ops.len(), 20);
    }

    fn block_on_ready<F: std::future::Future>(fut: F) -> F::Output {
        use std::pin::Pin;
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        const VTABLE: RawWakerVTable = RawWakerVTable::new(
            |p| RawWaker::new(p, &VTABLE),
            |_| {},
            |_| {},
            |_| {},
        );
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut pinned = Box::pin(fut);
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(out) => out,
            Poll::Pending => panic!("future was not immediately ready"),
        }
    }

    #[test]
    fn source_provider_rejects_unknown_operation() {
        let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
        let rm = Arc::new(RuntimeManager::new(broker));
        let provider = SourceCapabilityProvider::new(rm);
        let grant = dummy_grant("source.media");
        let err = block_on_ready(provider.invoke(
            "com.example.src",
            "unknownOp",
            Value::Null,
            &grant,
        ))
        .unwrap_err();
        assert!(matches!(err, UeeError::Validation(_)));
    }

    #[test]
    fn source_metadata_supports_adr006_and_legacy_lang() {
        let legacy_json = r#"{ "id": "ex", "name": "Example", "lang": "en" }"#;
        let legacy: SourceMetadata = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy.language.as_deref(), Some("en"));
        assert!(legacy.media_types.is_empty());

        let full = SourceMetadata {
            id: "example-manga".into(),
            name: "Example Manga".into(),
            version: Some("1.0.0".into()),
            description: Some("Manga source".into()),
            base_url: Some("https://example.com".into()),
            language: Some("en".into()),
            icon: None,
            media_types: vec![MediaType::Manga, MediaType::Manhwa],
            capabilities: SourceCapabilities {
                search: true,
                popular: true,
                latest: true,
                details: true,
                chapters: true,
                content: true,
                filters: Some(true),
                authentication: Some(false),
                recommendations: Some(true),
                related: Some(false),
                download: Some(true),
            },
            status: Some(SourceStatus::Active),
        };
        let json = serde_json::to_string(&full).unwrap();
        let decoded: SourceMetadata = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, full);
    }

    #[test]
    fn media_detail_and_chapter_roundtrip() {
        let detail = MediaDetail {
            media: Media {
                id: "m-1".into(),
                source_id: "src-1".into(),
                title: "Solo Leveling".into(),
                alternative_titles: Some(vec!["Na Honjaman Level Up".into()]),
                cover: Some("https://cdn.example.com/cover.jpg".into()),
                description: Some("Action fantasy".into()),
                media_type: MediaType::Manhwa,
                url: Some("https://example.com/m-1".into()),
                status: Some("completed".into()),
                genres: Some(vec!["Action".into()]),
                authors: Some(vec!["Chugong".into()]),
                metadata: None,
            },
            chapters: Some(vec![Chapter {
                id: "ch-1".into(),
                media_id: "m-1".into(),
                source_id: "src-1".into(),
                title: "Chapter 1".into(),
                number: Some(1.0),
                volume: Some(1),
                language: Some("en".into()),
                url: None,
                published_at: Some("2020-01-01T00:00:00Z".into()),
                scanlator: None,
                metadata: None,
            }]),
            release_year: Some(2018),
            rating: Some(9.2),
            artists: Some(vec!["DUBU".into()]),
            publishers: None,
            tags: Some(vec!["Dungeon".into()]),
        };

        let json = serde_json::to_string(&detail).unwrap();
        let decoded: MediaDetail = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, detail);
    }

    #[test]
    fn content_variants_roundtrip() {
        let variants = vec![
            Content::Pages(PageContent {
                pages: vec![ContentPage {
                    index: 0,
                    url: "https://cdn.example.com/1.webp".into(),
                    headers: Some(HashMap::from([("Referer".into(), "https://example.com".into())])),
                    metadata: None,
                }],
            }),
            Content::Video(VideoContent {
                streams: vec![VideoStream {
                    id: "hd".into(),
                    url: "https://cdn.example.com/master.m3u8".into(),
                    quality: Some("1080p".into()),
                    format: Some("hls".into()),
                    mime_type: Some("application/x-mpegURL".into()),
                    headers: None,
                    is_default: Some(true),
                }],
                subtitles: Some(vec![Subtitle {
                    language: "en".into(),
                    url: "https://cdn.example.com/en.vtt".into(),
                    format: Some(SubtitleFormat::Vtt),
                    label: Some("English".into()),
                }]),
            }),
            Content::Text(TextContent {
                text: "# Chapter 1\nHello".into(),
                format: Some(TextFormat::Markdown),
            }),
            Content::Html(HtmlContent {
                html: "<p>Hello</p>".into(),
                base_url: Some("https://example.com".into()),
            }),
            Content::Audio(AudioContent {
                tracks: vec![AudioTrack {
                    id: "t-1".into(),
                    url: "https://cdn.example.com/track.mp3".into(),
                    title: Some("Track 1".into()),
                    language: Some("ja".into()),
                    format: Some("mp3".into()),
                    headers: None,
                }],
            }),
        ];

        for variant in variants {
            let json = serde_json::to_string(&variant).unwrap();
            let decoded: Content = serde_json::from_str(&json).unwrap();
            assert_eq!(decoded, variant);
        }
    }

    #[test]
    fn filters_and_request_context_roundtrip() {
        let filters = vec![
            Filter::Select(SelectFilter {
                id: "genre".into(),
                label: "Genre".into(),
                options: vec![FilterOption {
                    label: "Action".into(),
                    value: "action".into(),
                }],
                multiple: Some(true),
            }),
            Filter::Text(TextFilter {
                id: "author".into(),
                label: "Author".into(),
            }),
            Filter::Toggle(ToggleFilter {
                id: "completed".into(),
                label: "Completed Only".into(),
            }),
            Filter::Range(RangeFilter {
                id: "year".into(),
                label: "Year".into(),
                min: 1990.0,
                max: 2026.0,
                step: Some(1.0),
            }),
        ];
        let json = serde_json::to_string(&filters).unwrap();
        let decoded: Vec<Filter> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, filters);

        let fv = FilterValue {
            id: "genre".into(),
            value: serde_json::json!(["action"]),
        };
        assert_eq!(fv.id, "genre");

        let ctx = RequestContext {
            request_id: "req-99".into(),
            locale: Some("en-US".into()),
            timezone: Some("UTC".into()),
            configuration: Some(HashMap::from([("quality".into(), Value::String("high".into()))])),
        };
        let ctx_json = serde_json::to_string(&ctx).unwrap();
        let ctx_decoded: RequestContext = serde_json::from_str(&ctx_json).unwrap();
        assert_eq!(ctx_decoded, ctx);
    }
}
