use axum::{
    extract::{Query, State},
    response::Html,
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::tempdir;
use tokio::net::TcpListener;
use uee_adapter_api::{CompatibilityLevel, EcosystemAdapter, ExecutionModel, ItemType};
use uee_adapter_legado::LegadoAdapter;
use uee_broker::CapabilityBroker;
use uee_cap_source::{Content, Media, MediaDetail, MediaType, SourceMetadata};
use uee_core::PluginState;
use uee_network::NetworkClientManager;
use uee_permissions::{PermissionConstraints, PermissionGrant, PermissionStatus, PermissionStore};
use uee_storage::UeeStorage;

#[derive(Clone)]
struct MockState {
    base_url: String,
}

#[derive(Deserialize)]
struct SearchParams {
    q: Option<String>,
    page: Option<u32>,
}

async fn spawn_mock_legado_site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let state = MockState {
        base_url: base_url.clone(),
    };

    let app = Router::new()
        .route(
            "/booksource.json",
            get(|State(st): State<MockState>| async move {
                Json(json!([
                    {
                        "id": "controlled-legado",
                        "bookSourceName": "Controlled Legado Novel",
                        "bookSourceUrl": st.base_url,
                        "bookSourceGroup": "Test",
                        "bookSourceType": 0,
                        "version": "1.2.0",
                        "searchUrl": "{{baseUrl}}/search?q={{key}}&page={{page}}",
                        "exploreUrl": "Hot::{{baseUrl}}/popular?page={{page}}\nLatest::{{baseUrl}}/latest?page={{page}}",
                        "ruleSearch": {
                            "bookList": "ul.search-list li.book!0",
                            "name": "a.title@text##\\s*\\[Hot\\]##",
                            "author": "span.author@text",
                            "bookUrl": "a.title@href",
                            "coverUrl": "img@src",
                            "intro": "p.desc@text"
                        },
                        "ruleExplore": {
                            "bookList": "div.popular-list div.card",
                            "name": "h3@text || h4@text",
                            "author": "span.writer@text",
                            "bookUrl": "a@href",
                            "coverUrl": "img@src"
                        },
                        "ruleBookInfo": {
                            "name": "h1.book-title@ownText",
                            "author": "div.meta span:containsOwn(Author:) + span@text",
                            "intro": "div.intro@text",
                            "coverUrl": "div.cover img@src",
                            "kind": "div.tags@text",
                            "tocUrl": "{{@@div.toc-link a@href}}"
                        },
                        "ruleToc": {
                            "chapterList": "ul.chapters li a",
                            "chapterName": "@text",
                            "chapterUrl": "@href"
                        },
                        "ruleContent": {
                            "content": "div.chapter-body@html",
                            "nextContentUrl": "a.next-page@href",
                            "replaceRegex": "##\\[AD:.*?\\]##"
                        }
                    }
                ]))
            }),
        )
        .route(
            "/search",
            get(|Query(params): Query<SearchParams>| async move {
                let q = params.q.unwrap_or_default();
                let page = params.page.unwrap_or(1);
                Html(format!(
                    r#"
                    <html><body>
                      <ul class="search-list">
                        <li class="book"><a class="title" href="/skip">Header Row</a></li>
                        <li class="book">
                          <a class="title" href="/book/starlight">Starlight ({q} p{page}) [Hot]</a>
                          <img data-src="/img/starlight.jpg" />
                          <span class="author">Elena Vance</span>
                          <p class="desc">A cosmic journey.</p>
                        </li>
                      </ul>
                    </body></html>
                    "#
                ))
            }),
        )
        .route(
            "/popular",
            get(|| async {
                Html(
                    r#"
                    <html><body>
                      <div class="popular-list">
                        <div class="card">
                          <h4>Crimson Blade</h4>
                          <span class="writer">K. Sato</span>
                          <a href="/book/crimson">Read</a>
                          <img src="/img/crimson.png" />
                        </div>
                      </div>
                    </body></html>
                    "#,
                )
            }),
        )
        .route(
            "/book/starlight",
            get(|| async {
                Html(
                    r#"
                    <html><body>
                      <h1 class="book-title">Starlight <span>Complete</span></h1>
                      <div class="meta">
                        <span>Author:</span><span>Elena Vance</span>
                      </div>
                      <div class="cover"><img data-original="/img/starlight-full.jpg" /></div>
                      <div class="tags">Sci-Fi, Adventure</div>
                      <div class="intro">Across the nebula.</div>
                      <div class="toc-link"><a href="/book/starlight/toc">View TOC</a></div>
                    </body></html>
                    "#,
                )
            }),
        )
        .route(
            "/book/starlight/toc",
            get(|| async {
                Html(
                    r#"
                    <html><body>
                      <ul class="chapters">
                        <li><a href="/book/starlight/ch1">Chapter 1: Ignition</a></li>
                        <li><a href="/book/starlight/ch2">Chapter 2: Orbit</a></li>
                      </ul>
                    </body></html>
                    "#,
                )
            }),
        )
        .route(
            "/book/starlight/ch1",
            get(|Query(params): Query<SearchParams>| async move {
                if params.page == Some(2) {
                    Html(
                        r#"
                        <html><body>
                          <div class="chapter-body"><p>Page two text.</p></div>
                        </body></html>
                        "#
                        .to_string(),
                    )
                } else {
                    Html(
                        r#"
                        <html><body>
                          <div class="chapter-body"><p>Page one text. [AD:Buy Now]</p></div>
                          <a class="next-page" href="/book/starlight/ch1?page=2">Next</a>
                        </body></html>
                        "#
                        .to_string(),
                    )
                }
            }),
        )
        .with_state(state);

    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    base_url
}

#[tokio::test]
async fn legado_adapter_end_to_end() {
    let base_url = spawn_mock_legado_site().await;
    let dir = tempdir().unwrap();
    let storage = Arc::new(
        UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap(),
    );
    let network = Arc::new(NetworkClientManager::new());
    let permissions = Arc::new(PermissionStore::new());

    let plugin_id = LegadoAdapter::plugin_id_for_source("controlled-legado");
    assert_eq!(plugin_id, "org.legado.controlled-legado");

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
    let adapter = LegadoAdapter::new(broker, storage);

    // 1. Metadata & execution model
    let info = adapter.ecosystem_info();
    assert_eq!(info.ecosystem_id, "legado");
    assert_eq!(info.item_types, vec![ItemType::Novel]);
    assert_eq!(info.compatibility_level, CompatibilityLevel::L4);
    assert_eq!(
        adapter.execution_model(),
        ExecutionModel::RuleEngine {
            dialect: "legado-jsoup".into()
        }
    );

    // 2. Fetch repository JSON & inspect_package + parse_repository
    let repo_resp = network
        .fetch(
            "host.repo",
            uee_network::NetworkFetchRequest {
                url: format!("{base_url}/booksource.json"),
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
    let payload = repo_resp.body.as_bytes();

    assert!(adapter.can_handle_repository(None, payload));
    let inspection = adapter
        .inspect_package(payload, Some("booksource.json"))
        .await
        .unwrap();
    assert!(inspection.valid);
    assert_eq!(inspection.ecosystem_id, "legado");
    assert_eq!(inspection.checksum_sha256.len(), 64);

    let invalid_insp = adapter.inspect_package(b"not json", None).await.unwrap();
    assert!(!invalid_insp.valid);

    let repo = adapter
        .parse_repository(Some(&format!("{base_url}/booksource.json")), payload)
        .await
        .unwrap();
    assert_eq!(repo.sources.len(), 1);
    let descriptor = repo.sources.into_iter().next().unwrap();
    assert_eq!(descriptor.id, "controlled-legado");

    // 3. Register & initialize
    adapter.register_source(descriptor.clone()).await.unwrap();
    let state = adapter.initialize_runtime(&descriptor.id).await.unwrap();
    assert_eq!(state, PluginState::Active);

    // 4. getMetadata
    let meta: SourceMetadata = serde_json::from_value(
        adapter
            .invoke_source_method(&descriptor.id, "getMetadata", Value::Null)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(meta.capabilities.search);
    assert!(meta.capabilities.popular);

    // 5. search
    let search_res: Vec<Media> = serde_json::from_value(
        adapter
            .invoke_source_method(
                &descriptor.id,
                "search",
                json!({ "query": "nebula", "page": 2 }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(search_res.len(), 1);
    assert_eq!(search_res[0].title, "Starlight (nebula p2)");
    assert_eq!(search_res[0].authors.as_deref(), Some(&["Elena Vance".to_string()][..]));
    assert_eq!(
        search_res[0].cover.as_deref(),
        Some(format!("{base_url}/img/starlight.jpg").as_str())
    );
    assert_eq!(search_res[0].media_type, MediaType::Novel);

    // 6. getPopular
    let popular_res: Vec<Media> = serde_json::from_value(
        adapter
            .invoke_source_method(&descriptor.id, "getPopular", json!({ "page": 1 }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(popular_res.len(), 1);
    assert_eq!(popular_res[0].title, "Crimson Blade");

    // 7. getDetail (with {{@@...}} tocUrl interpolation)
    let detail: MediaDetail = serde_json::from_value(
        adapter
            .invoke_source_method(&descriptor.id, "getDetail", json!({ "id": "/book/starlight" }))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(detail.media.title, "Starlight");
    assert_eq!(
        detail.media.authors.as_deref(),
        Some(&["Elena Vance".to_string()][..])
    );
    assert_eq!(
        detail.media.cover.as_deref(),
        Some(format!("{base_url}/img/starlight-full.jpg").as_str())
    );
    let chapters = detail.chapters.unwrap();
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].title, "Chapter 1: Ignition");
    assert_eq!(chapters[1].title, "Chapter 2: Orbit");

    // 8. getNovelContent (multi-page pagination + replaceRegex)
    let content: Content = serde_json::from_value(
        adapter
            .invoke_source_method(
                &descriptor.id,
                "getNovelContent",
                json!({ "id": "/book/starlight/ch1" }),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    match content {
        Content::Html(html_content) => {
            assert!(html_content.html.contains("Page one text."));
            assert!(html_content.html.contains("Page two text."));
            assert!(!html_content.html.contains("[AD:Buy Now]"));
        }
        other => panic!("Expected Content::Html, got {other:?}"),
    }

    // 9. Preferences, diagnostics, dispose, unregister
    adapter
        .set_preference(&descriptor.id, "fontSize", json!(18))
        .await
        .unwrap();
    let prefs = adapter.get_preferences(&descriptor.id).await.unwrap();
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].value, json!(18));

    let diag = adapter.diagnostics(Some(&descriptor.id)).await.unwrap();
    assert!(diag.healthy);
    assert_eq!(diag.active_sources, 1);

    adapter.dispose_runtime(&descriptor.id).await.unwrap();
    let diag_after = adapter.diagnostics(Some(&descriptor.id)).await.unwrap();
    assert_eq!(diag_after.active_sources, 0);

    adapter.unregister_source(&descriptor.id).await.unwrap();
    drop(dir);
}
