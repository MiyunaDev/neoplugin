use axum::{extract::Query, extract::State, routing::get, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::tempdir;
use tokio::net::TcpListener;
use uee_adapter_api::{CompatibilityLevel, EcosystemAdapter, ExecutionModel, ItemType};
use uee_adapter_mangayomi::{MangayomiAdapter, QuickJsRuntime};
use uee_broker::CapabilityBroker;
use uee_cap_source::{Content, Media, MediaDetail, MediaType};
use uee_core::{PluginState, UeeError};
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

fn mangayomi_js_extension(base_url: &str) -> String {
    format!(
        r#"
class DefaultExtension extends MProvider {{
  constructor() {{
    super();
    this.client = new Client();
    this.prefs = new SharedPreferences("101");
  }}

  getPopular(page) {{
    this.prefs.setString("lastPage", String(page || 1));
    const res = this.client.get("{base_url}/popular?page=" + (page || 1));
    return res.json();
  }}

  getLatestUpdates(page) {{
    const res = this.client.get("{base_url}/latest?page=" + (page || 1));
    return res.json();
  }}

  search(query, page, filters) {{
    const res = this.client.get("{base_url}/search?q=" + encodeURIComponent(query || ""));
    return res.json();
  }}

  getDetail(url) {{
    const res = this.client.get(url);
    const doc = new Document(res.body);
    const name = doc.selectFirst("h1.title").text;
    const description = doc.selectFirst("p.summary").text;
    const cover = doc.selectFirst("img.cover").getImg;
    const chapters = doc.select("ul.episodes li a").map(function(el) {{
      return {{
        name: el.text,
        url: el.getHref,
        dateUpload: "2026-02-01"
      }};
    }});
    return {{
      name: name,
      imageUrl: cover,
      description: description,
      author: "Miyuna Studio",
      status: 0,
      genre: ["Action", "Mecha"],
      chapters: chapters
    }};
  }}

  getVideoList(url) {{
    const res = this.client.get(url);
    return res.json();
  }}

  getFilterList() {{
    return [
      {{
        type_name: "SelectFilter",
        name: "Sort",
        state: 0,
        values: [
          {{ type_name: "SelectOption", name: "Popular", value: "pop" }}
        ]
      }}
    ];
  }}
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
            "/index.json",
            get(|State(st): State<MockServerState>| async move {
                Json(json!([
                    {
                        "id": 101,
                        "name": "MockMangayomiAnimeJS",
                        "baseUrl": st.base_url,
                        "lang": "en",
                        "version": "1.0.0",
                        "itemType": 1,
                        "sourceCodeUrl": format!("{}/sources/test-anime.js", st.base_url),
                        "sourceCodeLanguage": 1,
                        "iconUrl": format!("{}/icon.png", st.base_url),
                        "isNsfw": false
                    },
                    {
                        "id": 202,
                        "name": "MockMangayomiDart",
                        "baseUrl": st.base_url,
                        "lang": "en",
                        "version": "1.0.0",
                        "itemType": 0,
                        "sourceCodeUrl": format!("{}/sources/test-manga.dart", st.base_url),
                        "sourceCodeLanguage": 0,
                        "isNsfw": false
                    }
                ]))
            }),
        )
        .route(
            "/sources/test-anime.js",
            get(|State(st): State<MockServerState>| async move {
                mangayomi_js_extension(&st.base_url)
            }),
        )
        .route(
            "/popular",
            get(|State(st): State<MockServerState>| async move {
                Json(json!({
                    "list": [
                        {
                            "name": "Mecha Horizon",
                            "imageUrl": "/covers/mecha.jpg",
                            "link": format!("{}/anime/mecha", st.base_url)
                        }
                    ],
                    "hasNextPage": false
                }))
            }),
        )
        .route(
            "/latest",
            get(|State(st): State<MockServerState>| async move {
                Json(json!({
                    "list": [
                        {
                            "name": "Latest Mecha",
                            "imageUrl": "/covers/latest.jpg",
                            "link": format!("{}/anime/mecha", st.base_url)
                        }
                    ],
                    "hasNextPage": false
                }))
            }),
        )
        .route(
            "/search",
            get(|State(st): State<MockServerState>, Query(q): Query<SearchQuery>| async move {
                let term = q.q.unwrap_or_default();
                Json(json!({
                    "list": [
                        {
                            "name": format!("Search: {term}"),
                            "imageUrl": "/covers/mecha.jpg",
                            "link": format!("{}/anime/mecha", st.base_url)
                        }
                    ],
                    "hasNextPage": false
                }))
            }),
        )
        .route(
            "/anime/mecha",
            get(|State(st): State<MockServerState>| async move {
                format!(
                    r#"
                    <html>
                      <body>
                        <h1 class="title">Mecha Horizon</h1>
                        <img class="cover" src="/covers/mecha.jpg" />
                        <p class="summary">Parsed via Mangayomi Document selector.</p>
                        <ul class="episodes">
                          <li><a href="{}/watch/ep1">Episode 1</a></li>
                        </ul>
                      </body>
                    </html>
                    "#,
                    st.base_url
                )
            }),
        )
        .route(
            "/watch/ep1",
            get(|| async {
                Json(json!([
                    {
                        "url": "https://cdn.example.com/mangayomi/ep1-1080p.m3u8",
                        "originalUrl": "https://cdn.example.com/mangayomi/ep1-1080p.m3u8",
                        "quality": "1080p",
                        "headers": {
                            "Referer": "https://cdn.example.com/"
                        },
                        "subtitles": [
                            {
                                "file": "https://cdn.example.com/mangayomi/ep1.srt",
                                "label": "English",
                                "format": "srt"
                            }
                        ]
                    }
                ]))
            }),
        )
        .with_state(state);

    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    base_url
}

#[tokio::test]
async fn mangayomi_js_e2e_and_dart_not_supported() {
    let base_url = spawn_mock_server().await;
    let dir = tempdir().unwrap();

    let storage = Arc::new(
        UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap(),
    );
    let permissions = Arc::new(PermissionStore::new());
    let network = Arc::new(NetworkClientManager::new());

    let js_plugin_id = MangayomiAdapter::plugin_id_for_source("101");
    assert_eq!(js_plugin_id, "org.mangayomi.101");

    for cap in ["network.fetch", "storage.local"] {
        permissions.grant(PermissionGrant {
            plugin_id: js_plugin_id.clone(),
            capability: cap.into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints {
                allow_local_network: true,
                ..Default::default()
            },
        });
    }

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

    let adapter = MangayomiAdapter::new(
        broker,
        runtime_manager,
        storage.clone(),
        dir.path().to_path_buf(),
    );

    // 1. Metadata & execution model
    let info = adapter.ecosystem_info();
    assert_eq!(info.ecosystem_id, "mangayomi");
    assert_eq!(
        info.item_types,
        vec![ItemType::Anime, ItemType::Manga, ItemType::Novel]
    );
    assert_eq!(info.compatibility_level, CompatibilityLevel::L4);

    match adapter.execution_model() {
        ExecutionModel::JsModule {
            runtime,
            isolate_per_source,
            required_polyfills,
        } => {
            assert_eq!(runtime, "quickjs");
            assert!(isolate_per_source);
            assert_eq!(
                required_polyfills,
                vec!["Client", "Document", "SharedPreferences"]
            );
        }
        other => panic!("Unexpected execution model: {other:?}"),
    }

    // 2. Fetch index.json and parse both JS and Dart entries
    let repo_resp = network
        .fetch(
            "host.repo",
            uee_network::NetworkFetchRequest {
                url: format!("{base_url}/index.json"),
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
    let repo_url = format!("{base_url}/index.json");
    assert!(adapter.can_handle_repository(Some(&repo_url), repo_resp.body.as_bytes()));
    let parsed_repo = adapter
        .parse_repository(Some(&repo_url), repo_resp.body.as_bytes())
        .await
        .unwrap();
    assert_eq!(parsed_repo.sources.len(), 2);

    let js_desc = parsed_repo.sources[0].clone();
    let dart_desc = parsed_repo.sources[1].clone();
    assert_eq!(js_desc.id, "org.mangayomi.101");
    assert_eq!(dart_desc.id, "org.mangayomi.202");

    // 3. Explicit NOT_SUPPORTED rejection for Dart (d4rt) sourceCodeLanguage: 0
    let dart_plan = adapter.resolve_dependencies(&dart_desc).await.unwrap();
    assert!(!dart_plan.satisfied);
    assert!(dart_plan
        .notes
        .iter()
        .any(|n| n.contains("NOT_SUPPORTED")));

    let dart_inspect = adapter
        .inspect_package(b"class Test extends MProvider {}", Some("test-manga.dart"))
        .await
        .unwrap();
    assert!(!dart_inspect.valid);
    assert!(dart_inspect
        .warnings
        .iter()
        .any(|w| w.contains("NOT_SUPPORTED")));

    adapter.register_source(dart_desc.clone()).await.unwrap();
    let dart_err = adapter.initialize_runtime(&dart_desc.id).await.unwrap_err();
    match dart_err {
        UeeError::Validation(msg) => assert!(msg.contains("NOT_SUPPORTED"), "got: {msg}"),
        other => panic!("Expected UeeError::Validation(NOT_SUPPORTED), got {other:?}"),
    }

    // 4. Inspect & initialize JS source (sourceCodeLanguage: 1)
    let js_preview = mangayomi_js_extension(&base_url);
    let js_inspect = adapter
        .inspect_package(js_preview.as_bytes(), Some("test-anime.js"))
        .await
        .unwrap();
    assert!(js_inspect.valid);
    assert_eq!(js_inspect.checksum_sha256.len(), 64);

    adapter.register_source(js_desc.clone()).await.unwrap();
    let state = adapter.initialize_runtime(&js_desc.id).await.unwrap();
    assert_eq!(state, PluginState::Active);

    // 5. getPopular (also exercises SharedPreferences.setString("lastPage", ...))
    let pop_val = adapter
        .invoke_source_method(&js_desc.id, "getPopular", json!({ "page": 1 }))
        .await
        .unwrap();
    let pop_items: Vec<Media> = serde_json::from_value(pop_val).unwrap();
    assert_eq!(pop_items.len(), 1);
    assert_eq!(pop_items[0].title, "Mecha Horizon");
    assert_eq!(pop_items[0].media_type, MediaType::Anime);

    let stored_pref = storage
        .kv_get(&js_plugin_id, "sourcePrefs_101:lastPage")
        .await
        .unwrap();
    assert_eq!(stored_pref, Some(Value::String("1".into())));

    // 6. getLatestUpdates & search
    let latest_val = adapter
        .invoke_source_method(&js_desc.id, "getLatestUpdates", json!({ "page": 1 }))
        .await
        .unwrap();
    let latest_items: Vec<Media> = serde_json::from_value(latest_val).unwrap();
    assert_eq!(latest_items[0].title, "Latest Mecha");

    let search_val = adapter
        .invoke_source_method(&js_desc.id, "search", json!({ "query": "gundam" }))
        .await
        .unwrap();
    let search_items: Vec<Media> = serde_json::from_value(search_val).unwrap();
    assert_eq!(search_items[0].title, "Search: gundam");

    // 7. getDetail (exercises Document HTML selector)
    let detail_val = adapter
        .invoke_source_method(
            &js_desc.id,
            "getDetail",
            json!({ "url": format!("{base_url}/anime/mecha") }),
        )
        .await
        .unwrap();
    let detail: MediaDetail = serde_json::from_value(detail_val).unwrap();
    assert_eq!(detail.media.title, "Mecha Horizon");
    assert_eq!(
        detail.media.description.as_deref(),
        Some("Parsed via Mangayomi Document selector.")
    );
    assert_eq!(detail.media.status.as_deref(), Some("Ongoing"));
    let chapters = detail.chapters.unwrap();
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].title, "Episode 1");

    // 8. getVideoList -> Content::Video
    let video_val = adapter
        .invoke_source_method(
            &js_desc.id,
            "getVideoList",
            json!({ "url": chapters[0].id }),
        )
        .await
        .unwrap();
    let content: Content = serde_json::from_value(video_val).unwrap();
    match content {
        Content::Video(video) => {
            assert_eq!(video.streams.len(), 1);
            assert_eq!(
                video.streams[0].url,
                "https://cdn.example.com/mangayomi/ep1-1080p.m3u8"
            );
            assert_eq!(video.streams[0].quality.as_deref(), Some("1080p"));
            assert_eq!(video.subtitles.as_ref().map(|s| s.len()), Some(1));
        }
        other => panic!("Expected Content::Video, got {other:?}"),
    }

    // 9. getFilterList
    let filters = adapter
        .invoke_source_method(&js_desc.id, "getFilterList", json!({}))
        .await
        .unwrap();
    assert!(filters.is_array());
    assert_eq!(filters.as_array().unwrap().len(), 1);

    // 10. Preferences, diagnostics & dispose
    adapter
        .set_preference(&js_desc.id, "mirror", Value::String("cdn1".into()))
        .await
        .unwrap();
    let prefs = adapter.get_preferences(&js_desc.id).await.unwrap();
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].key, "mirror");

    let diag = adapter.diagnostics(Some(&js_desc.id)).await.unwrap();
    assert!(diag.healthy);
    assert_eq!(diag.active_sources, 1);

    adapter.dispose_runtime(&js_desc.id).await.unwrap();
    let diag_after = adapter.diagnostics(Some(&js_desc.id)).await.unwrap();
    assert_eq!(diag_after.active_sources, 0);
}
