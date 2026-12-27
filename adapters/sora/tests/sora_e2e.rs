use axum::{extract::Query, extract::State, routing::get, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::tempdir;
use tokio::net::TcpListener;
use uee_adapter_api::{CompatibilityLevel, EcosystemAdapter, ExecutionModel, ItemType};
use uee_adapter_sora::{QuickJsRuntime, SoraAdapter};
use uee_broker::CapabilityBroker;
use uee_cap_source::{Chapter, Content, Media, MediaDetail, MediaType};
use uee_core::PluginState;
use uee_network::NetworkClientManager;
use uee_permissions::{PermissionConstraints, PermissionGrant, PermissionStatus, PermissionStore};
use uee_runtime_manager::RuntimeManager;
use uee_storage::UeeStorage;

#[derive(Clone)]
struct MockServerState {
    base_url: String,
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
}

fn sora_module_js(base_url: &str) -> String {
    format!(
        r#"
const BASE_URL = "{base_url}";

function searchResults(keyword) {{
  const res = fetchv2(BASE_URL + "/search?q=" + encodeURIComponent(keyword || ""));
  if (!res.ok) {{
    throw new Error("searchResults HTTP " + res.status);
  }}
  return JSON.stringify(res.json());
}}

function getPopular(page) {{
  const res = fetch(BASE_URL + "/popular?page=" + (page || 1));
  return res.json();
}}

function getLatestUpdates(page) {{
  const res = fetch(BASE_URL + "/latest?page=" + (page || 1));
  return res.json();
}}

function extractDetails(url) {{
  const res = fetchv2(url);
  return res.json();
}}

function extractEpisodes(url) {{
  const res = fetchv2(url + "/episodes");
  return res.json();
}}

function extractStreamUrl(url) {{
  const res = fetchv2(url);
  return res.json();
}}
"#
    )
}

async fn spawn_mock_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let state = MockServerState {
        base_url: base_url.clone(),
    };

    let app = Router::new()
        .route(
            "/module.json",
            get(|State(st): State<MockServerState>| async move {
                Json(json!({
                    "sourceName": "MockSoraAnime",
                    "author": { "name": "Miyuna" },
                    "version": "1.0.0",
                    "scriptUrl": format!("{}/module.js", st.base_url),
                    "type": "anime",
                    "asyncJS": true,
                    "streamAsyncJS": true,
                    "baseUrl": st.base_url,
                    "language": "en"
                }))
            }),
        )
        .route(
            "/module.js",
            get(|State(st): State<MockServerState>| async move { sora_module_js(&st.base_url) }),
        )
        .route(
            "/search",
            get(|State(st): State<MockServerState>, Query(q): Query<SearchQuery>| async move {
                let term = q.q.unwrap_or_default();
                Json(json!([
                    {
                        "title": format!("Sora Hit: {term}"),
                        "image": "/posters/sora.jpg",
                        "href": format!("{}/anime/1", st.base_url)
                    }
                ]))
            }),
        )
        .route(
            "/popular",
            get(|State(st): State<MockServerState>| async move {
                Json(json!([
                    {
                        "title": "Popular Sora Anime",
                        "image": "/posters/pop.jpg",
                        "href": format!("{}/anime/1", st.base_url)
                    }
                ]))
            }),
        )
        .route(
            "/latest",
            get(|State(st): State<MockServerState>| async move {
                Json(json!([
                    {
                        "title": "Latest Sora Anime",
                        "image": "/posters/latest.jpg",
                        "href": format!("{}/anime/1", st.base_url)
                    }
                ]))
            }),
        )
        .route(
            "/anime/1",
            get(|State(st): State<MockServerState>| async move {
                Json(json!([
                    {
                        "title": "Popular Sora Anime",
                        "image": "/posters/pop.jpg",
                        "href": format!("{}/anime/1", st.base_url),
                        "description": "A controlled Sora E2E anime.",
                        "aliases": "Sora Alt 1, Sora Alt 2",
                        "airdate": "2026-01-15",
                        "genres": ["Action", "Sci-Fi"],
                        "status": "Ongoing"
                    }
                ]))
            }),
        )
        .route(
            "/anime/1/episodes",
            get(|State(st): State<MockServerState>| async move {
                Json(json!([
                    {
                        "number": 1,
                        "title": "Episode 1: Launch",
                        "href": format!("{}/watch/1", st.base_url)
                    }
                ]))
            }),
        )
        .route(
            "/watch/1",
            get(|| async {
                Json(json!({
                    "stream": "https://cdn.example.com/sora/ep1.m3u8",
                    "quality": "1080p",
                    "headers": {
                        "Referer": "https://cdn.example.com/"
                    },
                    "subtitles": [
                        {
                            "language": "en",
                            "url": "https://cdn.example.com/sora/ep1.vtt",
                            "format": "vtt",
                            "label": "English"
                        }
                    ]
                }))
            }),
        )
        .with_state(state);

    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    base_url
}

#[tokio::test]
async fn sora_end_to_end_via_quickjs_and_axum() {
    let base_url = spawn_mock_server().await;
    let dir = tempdir().unwrap();

    let storage = Arc::new(
        UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap(),
    );
    let permissions = Arc::new(PermissionStore::new());
    let network = Arc::new(NetworkClientManager::new());

    let plugin_id = SoraAdapter::plugin_id_for_source("mocksoraanime");
    assert_eq!(plugin_id, "org.sora.mocksoraanime");

    permissions.grant(PermissionGrant {
        plugin_id: plugin_id.clone(),
        capability: "network.fetch".into(),
        status: PermissionStatus::Granted,
        constraints: PermissionConstraints {
            allow_local_network: true,
            ..Default::default()
        },
    });

    let broker = Arc::new(CapabilityBroker::with_core_providers(
        permissions,
        storage.clone(),
        network.clone(),
    ));
    let runtime_manager = Arc::new(RuntimeManager::new(broker.clone()));
    runtime_manager
        .register_runtime(Arc::new(QuickJsRuntime::new()))
        .await
        .unwrap();

    let adapter = SoraAdapter::new(
        broker,
        runtime_manager,
        storage.clone(),
        dir.path().to_path_buf(),
    );

    // 1. Metadata & execution model
    let info = adapter.ecosystem_info();
    assert_eq!(info.ecosystem_id, "sora");
    assert_eq!(info.item_types, vec![ItemType::Anime, ItemType::Manga]);
    assert_eq!(info.compatibility_level, CompatibilityLevel::L4);

    match adapter.execution_model() {
        ExecutionModel::JsModule {
            runtime,
            isolate_per_source,
            required_polyfills,
        } => {
            assert_eq!(runtime, "quickjs");
            assert!(!isolate_per_source);
            assert_eq!(required_polyfills, vec!["fetch", "fetchv2", "soshiki"]);
        }
        other => panic!("Unexpected execution model: {other:?}"),
    }

    // 2. Fetch module.json and parse repository + manifest
    let repo_resp = network
        .fetch(
            "host.repo",
            uee_network::NetworkFetchRequest {
                url: format!("{base_url}/module.json"),
                method: Some("GET".into()),
                headers: None,
                body: None,
                timeout_ms: None,
            },
            &[],
            true,
        )
        .await
        .unwrap();
    let repo_url = format!("{base_url}/module.json");
    assert!(adapter.can_handle_repository(Some(&repo_url), repo_resp.body.as_bytes()));
    let parsed_repo = adapter
        .parse_repository(Some(&repo_url), repo_resp.body.as_bytes())
        .await
        .unwrap();
    assert_eq!(parsed_repo.sources.len(), 1);
    let descriptor = parsed_repo.sources[0].clone();
    assert_eq!(descriptor.id, "org.sora.mocksoraanime");

    let parsed_manifest = adapter
        .parse_manifest(repo_resp.body.as_bytes())
        .await
        .unwrap();
    assert_eq!(parsed_manifest.name, "MockSoraAnime");

    // 3. Inspect package
    let js_preview = sora_module_js(&base_url);
    let inspection = adapter
        .inspect_package(js_preview.as_bytes(), Some("module.js"))
        .await
        .unwrap();
    assert!(inspection.valid);
    assert_eq!(inspection.checksum_sha256.len(), 64);

    // 4. Register & initialize
    adapter.register_source(descriptor.clone()).await.unwrap();
    let state = adapter.initialize_runtime(&descriptor.id).await.unwrap();
    assert_eq!(state, PluginState::Active);

    // 5. search
    let search_val = adapter
        .invoke_source_method(&descriptor.id, "search", json!({ "query": "star" }))
        .await
        .unwrap();
    let search_items: Vec<Media> = serde_json::from_value(search_val).unwrap();
    assert_eq!(search_items.len(), 1);
    assert_eq!(search_items[0].title, "Sora Hit: star");
    assert_eq!(search_items[0].media_type, MediaType::Anime);

    // 6. getPopular & getLatestUpdates
    let pop_val = adapter
        .invoke_source_method(&descriptor.id, "getPopular", json!({ "page": 1 }))
        .await
        .unwrap();
    let pop_items: Vec<Media> = serde_json::from_value(pop_val).unwrap();
    assert_eq!(pop_items[0].title, "Popular Sora Anime");

    let latest_val = adapter
        .invoke_source_method(&descriptor.id, "getLatestUpdates", json!({ "page": 1 }))
        .await
        .unwrap();
    let latest_items: Vec<Media> = serde_json::from_value(latest_val).unwrap();
    assert_eq!(latest_items[0].title, "Latest Sora Anime");

    // 7. getDetails
    let detail_val = adapter
        .invoke_source_method(
            &descriptor.id,
            "getDetails",
            json!({ "url": format!("{base_url}/anime/1") }),
        )
        .await
        .unwrap();
    let detail: MediaDetail = serde_json::from_value(detail_val).unwrap();
    assert_eq!(detail.media.title, "Popular Sora Anime");
    assert_eq!(detail.release_year, Some(2026));
    assert_eq!(
        detail.media.alternative_titles,
        Some(vec!["Sora Alt 1".into(), "Sora Alt 2".into()])
    );

    // 8. getChapters
    let chapters_val = adapter
        .invoke_source_method(
            &descriptor.id,
            "getChapters",
            json!({ "url": format!("{base_url}/anime/1") }),
        )
        .await
        .unwrap();
    let chapters: Vec<Chapter> = serde_json::from_value(chapters_val).unwrap();
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].title, "Episode 1: Launch");

    // 9. getContent -> Content::Video
    let content_val = adapter
        .invoke_source_method(
            &descriptor.id,
            "getContent",
            json!({ "url": chapters[0].id }),
        )
        .await
        .unwrap();
    let content: Content = serde_json::from_value(content_val).unwrap();
    match content {
        Content::Video(video) => {
            assert_eq!(video.streams.len(), 1);
            assert_eq!(
                video.streams[0].url,
                "https://cdn.example.com/sora/ep1.m3u8"
            );
            assert_eq!(video.streams[0].quality.as_deref(), Some("1080p"));
            assert_eq!(video.subtitles.as_ref().map(|s| s.len()), Some(1));
        }
        other => panic!("Expected Content::Video, got {other:?}"),
    }

    // 10. Preferences, diagnostics & dispose
    adapter
        .set_preference(&descriptor.id, "quality", Value::String("1080p".into()))
        .await
        .unwrap();
    let prefs = adapter.get_preferences(&descriptor.id).await.unwrap();
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].key, "quality");

    let diag = adapter.diagnostics(Some(&descriptor.id)).await.unwrap();
    assert!(diag.healthy);
    assert_eq!(diag.active_sources, 1);

    adapter.dispose_runtime(&descriptor.id).await.unwrap();
    let diag_after = adapter.diagnostics(Some(&descriptor.id)).await.unwrap();
    assert_eq!(diag_after.active_sources, 0);
}
