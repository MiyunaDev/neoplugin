use axum::{extract::Query, extract::State, routing::get, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::tempdir;
use tokio::net::TcpListener;
use uee_adapter_api::{CompatibilityLevel, EcosystemAdapter, ExecutionModel, ItemType};
use uee_adapter_lnreader::LnReaderPocAdapter;
use uee_broker::CapabilityBroker;
use uee_cap_source::{Content, Media, MediaDetail, MediaType};
use uee_core::PluginState;
use uee_network::NetworkClientManager;
use uee_permissions::{PermissionConstraints, PermissionGrant, PermissionStatus, PermissionStore};
use uee_runtime_manager::RuntimeManager;
use uee_runtime_quickjs::QuickJsRuntime;
use uee_storage::UeeStorage;

#[derive(Clone)]
struct MockServerState {
    base_url: String,
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
}

fn controlled_plugin_js(base_url: &str) -> String {
    format!(
        r#"
const {{ fetchApi }} = require("@libs/fetch");
const {{ storage }} = require("@libs/storage");
const cheerio = require("cheerio");

const BASE_URL = "{base_url}";

module.exports = {{
  id: "controlled-novel",
  name: "Controlled Novel",
  site: BASE_URL,
  version: "1.0.0",

  popularNovels: function(page, options) {{
    const res = fetchApi(BASE_URL + "/novels/popular?page=" + (page || 1));
    if (!res.ok) {{
      throw new Error("popularNovels HTTP " + res.status);
    }}
    return res.json();
  }},

  searchNovels: function(searchTerm, page) {{
    const res = fetchApi(BASE_URL + "/novels/search?q=" + encodeURIComponent(searchTerm || ""));
    if (!res.ok) {{
      throw new Error("searchNovels HTTP " + res.status);
    }}
    return res.json();
  }},

  parseNovel: function(novelPath) {{
    const res = fetchApi(BASE_URL + "/" + String(novelPath).replace(/^\/+/, ""));
    if (!res.ok) {{
      throw new Error("parseNovel HTTP " + res.status);
    }}
    const detail = res.json();
    storage.set("lastParsedNovel", detail.path);
    return detail;
  }},

  parseChapter: function(chapterPath) {{
    const res = fetchApi(BASE_URL + "/" + String(chapterPath).replace(/^\/+/, ""));
    if (!res.ok) {{
      throw new Error("parseChapter HTTP " + res.status);
    }}
    const html = res.text();
    const $ = cheerio.load(html);
    if (!$("p").text()) {{
      throw new Error("cheerio stub failed to parse chapter text");
    }}
    return html;
  }}
}};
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
            "/plugins.min.json",
            get(|State(st): State<MockServerState>| async move {
                Json(json!([
                    {
                        "id": "controlled-novel",
                        "name": "Controlled Novel",
                        "site": st.base_url,
                        "lang": "en",
                        "version": "1.0.0",
                        "url": format!("{}/plugins/controlled-novel.js", st.base_url),
                        "iconUrl": format!("{}/icon.png", st.base_url)
                    }
                ]))
            }),
        )
        .route(
            "/plugins/controlled-novel.js",
            get(|State(st): State<MockServerState>| async move {
                controlled_plugin_js(&st.base_url)
            }),
        )
        .route(
            "/novels/popular",
            get(|| async {
                Json(json!([
                    {
                        "name": "Starlight Chronicles",
                        "path": "novels/1",
                        "cover": "/covers/starlight.jpg"
                    }
                ]))
            }),
        )
        .route(
            "/novels/search",
            get(|Query(q): Query<SearchQuery>| async move {
                let term = q.q.unwrap_or_default();
                Json(json!([
                    {
                        "name": format!("Search Hit: {term}"),
                        "path": "novels/1",
                        "cover": "/covers/starlight.jpg"
                    }
                ]))
            }),
        )
        .route(
            "/novels/1",
            get(|| async {
                Json(json!({
                    "name": "Starlight Chronicles",
                    "path": "novels/1",
                    "cover": "/covers/starlight.jpg",
                    "summary": "A controlled PoC novel.",
                    "author": "Miyuna Tester",
                    "status": "Ongoing",
                    "genres": "Fantasy, Adventure",
                    "chapters": [
                        {
                            "name": "Chapter 1: Awakening",
                            "path": "novels/1/ch1",
                            "releaseTime": "2026-01-01",
                            "chapterNumber": 1
                        }
                    ]
                }))
            }),
        )
        .route(
            "/novels/1/ch1",
            get(|| async { "<div class=\"chapter\"><p>Once upon a QuickJS bridge.</p></div>" }),
        )
        .with_state(state);

    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    base_url
}

#[tokio::test]
async fn lnreader_poc_end_to_end_via_quickjs_broker_network_and_storage() {
    let base_url = spawn_mock_server().await;
    let dir = tempdir().unwrap();

    let storage = Arc::new(
        UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap(),
    );
    let permissions = Arc::new(PermissionStore::new());
    let network = Arc::new(NetworkClientManager::new());

    let plugin_id = LnReaderPocAdapter::plugin_id_for_source("controlled-novel");
    assert_eq!(plugin_id, "org.lnreader.controlled-novel");

    // Explicit local-network opt-in for the test plugin only; SSRF stays blocked by default.
    permissions.grant(PermissionGrant {
        plugin_id: plugin_id.clone(),
        capability: "network.fetch".into(),
        status: PermissionStatus::Granted,
        constraints: PermissionConstraints {
            allow_local_network: true,
            ..Default::default()
        },
    });
    permissions.grant(PermissionGrant {
        plugin_id: plugin_id.clone(),
        capability: "storage.local".into(),
        status: PermissionStatus::Granted,
        constraints: PermissionConstraints::default(),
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

    let adapter = LnReaderPocAdapter::new(
        broker,
        runtime_manager,
        storage.clone(),
        dir.path().to_path_buf(),
    );

    // 1. Metadata & execution model checks
    let info = adapter.ecosystem_info();
    assert_eq!(info.ecosystem_id, "lnreader");
    assert_eq!(info.item_types, vec![ItemType::Novel]);
    assert_eq!(info.compatibility_level, CompatibilityLevel::L4);

    match adapter.execution_model() {
        ExecutionModel::JsModule {
            runtime,
            isolate_per_source,
            required_polyfills,
        } => {
            assert_eq!(runtime, "quickjs");
            assert!(isolate_per_source);
            assert!(required_polyfills.contains(&"@libs/fetch".to_string()));
        }
        other => panic!("Unexpected execution model: {other:?}"),
    }

    // 2. Fetch plugins.min.json from local mock server & parse_repository
    let repo_resp = network
        .fetch(
            "host.repo",
            uee_network::NetworkFetchRequest {
                url: format!("{base_url}/plugins.min.json"),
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
    let repo_url = format!("{base_url}/plugins.min.json");
    assert!(adapter.can_handle_repository(Some(&repo_url), repo_resp.body.as_bytes()));
    let parsed_repo = adapter
        .parse_repository(Some(&repo_url), repo_resp.body.as_bytes())
        .await
        .unwrap();
    assert_eq!(parsed_repo.sources.len(), 1);
    let descriptor = parsed_repo.sources[0].clone();
    assert_eq!(descriptor.id, "org.lnreader.controlled-novel");

    // 3. Inspect JS package bytes
    let js_preview = controlled_plugin_js(&base_url);
    let inspection = adapter
        .inspect_package(js_preview.as_bytes(), Some("controlled-novel.js"))
        .await
        .unwrap();
    assert!(inspection.valid);
    assert_eq!(inspection.checksum_sha256.len(), 64);

    // 4. Register source & initialize QuickJS runtime (downloads JS via CapabilityBroker)
    adapter.register_source(descriptor).await.unwrap();
    let state = adapter
        .initialize_runtime("org.lnreader.controlled-novel")
        .await
        .unwrap();
    assert_eq!(state, PluginState::Active);

    // 5. Invoke getPopular -> normalized Vec<Media>
    let popular_val = adapter
        .invoke_source_method(
            "org.lnreader.controlled-novel",
            "getPopular",
            json!({ "page": 1 }),
        )
        .await
        .unwrap();
    let popular: Vec<Media> = serde_json::from_value(popular_val).unwrap();
    assert_eq!(popular.len(), 1);
    assert_eq!(popular[0].title, "Starlight Chronicles");
    assert_eq!(popular[0].media_type, MediaType::Novel);
    assert_eq!(
        popular[0].cover.as_deref(),
        Some(format!("{base_url}/covers/starlight.jpg").as_str())
    );

    // 6. Invoke search -> normalized Vec<Media>
    let search_val = adapter
        .invoke_source_method(
            "org.lnreader.controlled-novel",
            "search",
            json!({ "query": "Starlight", "page": 1 }),
        )
        .await
        .unwrap();
    let search_hits: Vec<Media> = serde_json::from_value(search_val).unwrap();
    assert_eq!(search_hits.len(), 1);
    assert_eq!(search_hits[0].title, "Search Hit: Starlight");

    // 7. Invoke getDetail -> normalized MediaDetail + Chapter list + @libs/storage write
    let detail_val = adapter
        .invoke_source_method(
            "org.lnreader.controlled-novel",
            "getDetail",
            json!({ "novelPath": "novels/1" }),
        )
        .await
        .unwrap();
    let detail: MediaDetail = serde_json::from_value(detail_val).unwrap();
    assert_eq!(detail.media.title, "Starlight Chronicles");
    assert_eq!(
        detail.media.authors,
        Some(vec!["Miyuna Tester".to_string()])
    );
    assert_eq!(
        detail.media.genres,
        Some(vec!["Fantasy".to_string(), "Adventure".to_string()])
    );
    let chapters = detail.chapters.unwrap();
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].title, "Chapter 1: Awakening");
    assert_eq!(chapters[0].id, "novels/1/ch1");

    // Verify @libs/storage persisted "lastParsedNovel" via CapabilityBroker -> UeeStorage
    let stored_last = storage.kv_get(&plugin_id, "lastParsedNovel").await.unwrap();
    assert_eq!(stored_last, Some(Value::String("novels/1".into())));

    // 8. Invoke getNovelContent -> normalized Content::Html
    let content_val = adapter
        .invoke_source_method(
            "org.lnreader.controlled-novel",
            "getNovelContent",
            json!({ "chapterPath": "novels/1/ch1" }),
        )
        .await
        .unwrap();
    let content: Content = serde_json::from_value(content_val).unwrap();
    match content {
        Content::Html(html) => {
            assert!(html.html.contains("Once upon a QuickJS bridge."));
            assert_eq!(html.base_url.as_deref(), Some(base_url.as_str()));
        }
        other => panic!("Expected Content::Html, got {other:?}"),
    }

    // 9. Preferences round-trip via UeeStorage
    adapter
        .set_preference("org.lnreader.controlled-novel", "mirror", json!("primary"))
        .await
        .unwrap();
    let prefs = adapter
        .get_preferences("org.lnreader.controlled-novel")
        .await
        .unwrap();
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].key, "mirror");
    assert_eq!(prefs[0].value, json!("primary"));

    // 10. Diagnostics & clean disposal
    let diag = adapter
        .diagnostics(Some("org.lnreader.controlled-novel"))
        .await
        .unwrap();
    assert!(diag.healthy);
    assert_eq!(diag.active_sources, 1);

    adapter
        .dispose_runtime("org.lnreader.controlled-novel")
        .await
        .unwrap();
    let diag_after = adapter
        .diagnostics(Some("org.lnreader.controlled-novel"))
        .await
        .unwrap();
    assert_eq!(diag_after.active_sources, 0);

    let err_after_dispose = adapter
        .invoke_source_method("org.lnreader.controlled-novel", "getPopular", json!({}))
        .await
        .unwrap_err();
    assert!(err_after_dispose.to_string().contains("not initialized"));
}
