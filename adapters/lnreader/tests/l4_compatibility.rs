use axum::{
    extract::{Query, State},
    response::Html,
    routing::get,
    Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::tempdir;
use tokio::net::TcpListener;
use uee_adapter_api::{CompatibilityLevel, EcosystemAdapter, SourceDescriptor, ItemType};
use uee_adapter_lnreader::LnReaderPocAdapter;
use uee_broker::CapabilityBroker;
use uee_cap_source::{Chapter, Content, Media, MediaDetail};
use uee_network::NetworkClientManager;
use uee_permissions::{PermissionConstraints, PermissionGrant, PermissionStatus, PermissionStore};
use uee_runtime_manager::RuntimeManager;
use uee_runtime_quickjs::QuickJsRuntime;
use uee_storage::UeeStorage;

#[derive(Clone)]
struct MockSiteState {
    base_url: String,
}

#[derive(Deserialize)]
struct ListQuery {
    page: Option<u32>,
    sort: Option<String>,
    q: Option<String>,
    genre: Option<String>,
}

fn realistic_lnreader_plugin_js(base_url: &str) -> String {
    format!(
        r##"
const {{ fetchApi, fetchText, fetchProto }} = require("@libs/fetch");
const {{ storage }} = require("@libs/storage");
const {{ NovelStatus }} = require("@libs/novelStatus");
const {{ FilterTypes }} = require("@libs/filterInputs");
const cheerio = require("cheerio");

const BASE_URL = "{base_url}";

const filters = {{
  sort: {{
    type: FilterTypes.Picker,
    label: "Sort By",
    value: "popular",
    options: [
      {{ label: "Popular", value: "popular" }},
      {{ label: "Rating", value: "rating" }}
    ]
  }},
  genre: {{
    type: FilterTypes.TextInput,
    label: "Genre",
    value: ""
  }},
  completedOnly: {{
    type: FilterTypes.Switch,
    label: "Completed Only",
    value: false
  }}
}};

function parseNovelCards(html) {{
  const $ = cheerio.load(html);
  const novels = [];
  $("#novel-list > article.novel-card").each(function(idx, el) {{
    const card = $(el);
    const link = card.find("h3.title > a");
    const name = link.text().trim();
    const path = link.attr("href");
    const cover = card.find("img.cover").attr("data-src") || card.find("img.cover").attr("src");
    if (name && path) {{
      novels.push({{ name: name, path: path, cover: cover }});
    }}
  }});
  return novels;
}}

module.exports = {{
  id: "real-lnreader-fixture",
  name: "Real LNReader Fixture",
  site: BASE_URL,
  version: "2.1.0",
  filters: filters,

  popularNovels: function(page, options) {{
    const opts = options || {{}};
    const url = new URL(opts.showLatestNovels ? "/latest" : "/popular", BASE_URL);
    url.searchParams.set("page", String(page || 1));
    if (opts.filters && opts.filters.sort && opts.filters.sort.value) {{
      url.searchParams.set("sort", opts.filters.sort.value);
    }}
    const html = fetchText(url.toString());
    return parseNovelCards(html);
  }},

  searchNovels: function(searchTerm, page, activeFilters) {{
    const url = new URL("/search", BASE_URL);
    url.searchParams.set("q", searchTerm || "");
    url.searchParams.set("page", String(page || 1));
    if (activeFilters && activeFilters.genre && activeFilters.genre.value) {{
      url.searchParams.set("genre", activeFilters.genre.value);
    }}
    const res = fetchApi(url.toString());
    if (!res.ok) {{
      throw new Error("Search HTTP " + res.status);
    }}
    return parseNovelCards(res.text());
  }},

  parseNovel: function(novelPath) {{
    const url = new URL(novelPath, BASE_URL);
    const html = fetchText(url.toString());
    const $ = cheerio.load(html);

    const header = $("div.novel-header");
    const title = header.find("h1").first().text().trim();
    const cover = header.find("img.poster").attr("src");
    const author = header.find(".meta .author").text().trim();
    const rawStatus = header.find(".meta .status").text().trim();
    const status = rawStatus === "Completed"
      ? NovelStatus.Completed
      : (rawStatus === "Ongoing" ? NovelStatus.Ongoing : NovelStatus.Unknown);

    const genres = header.find("ul.genres > li").map(function(_i, el) {{
      return $(el).text().trim();
    }}).get();

    const summary = $("section.synopsis p").eq(0).text().trim();

    // Exercise parent(), children(), last(), hasClass(), and attribute selectors
    const chapterList = $("ul#chapters");
    const hasVip = chapterList.children("li").last().hasClass("vip");

    const chapters = chapterList.children("li").map(function(idx, el) {{
      const li = $(el);
      const a = li.find("a[href^='/novel/']");
      return {{
        name: a.text().trim(),
        path: a.attr("href"),
        releaseTime: li.find("span.date").text().trim(),
        chapterNumber: idx + 1
      }};
    }}).get();

    // Persist state via @libs/storage
    storage.set("lastNovelTitle", title);
    storage.set("hasVipLastChapter", hasVip);
    storage.set("tempKey", "to-be-deleted");
    storage.delete("tempKey");

    // Verify fetchProto exists as a callable helper
    const protoCheck = fetchProto(new URL("/health", BASE_URL).toString());
    if (!protoCheck.ok) {{
      throw new Error("fetchProto failed");
    }}

    return {{
      path: novelPath,
      name: title,
      cover: cover,
      author: author,
      status: status,
      genres: genres,
      summary: summary,
      chapters: chapters
    }};
  }},

  parseChapter: function(chapterPath) {{
    const url = new URL(chapterPath, BASE_URL);
    const html = fetchText(url.toString());
    const $ = cheerio.load(html);

    const content = $("#chapter-body");
    // Strip ads and scripts just like real LNReader plugins do
    content.find("script, .ad-banner").remove();

    // Exercise storage.get across separate QuickJS invocations
    const prevReads = storage.get("readCount") || 0;
    storage.set("readCount", prevReads + 1);

    return content.html();
  }}
}};
"##
    )
}

async fn spawn_fixture_server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let state = MockSiteState {
        base_url: base_url.clone(),
    };

    let app = Router::new()
        .route(
            "/plugins/real-lnreader.js",
            get(|State(st): State<MockSiteState>| async move {
                realistic_lnreader_plugin_js(&st.base_url)
            }),
        )
        .route("/health", get(|| async { "ok" }))
        .route(
            "/popular",
            get(|Query(q): Query<ListQuery>| async move {
                let page = q.page.unwrap_or(1);
                let sort = q.sort.unwrap_or_else(|| "popular".into());
                Html(format!(
                    r#"<!DOCTYPE html>
                    <html><body>
                      <div id="novel-list" data-page="{page}" data-sort="{sort}">
                        <article class="novel-card">
                          <img class="cover" data-src="/covers/astral.webp" src="/placeholder.png" />
                          <h3 class="title"><a href="/novel/1">Astral &amp; Abyss</a></h3>
                        </article>
                        <article class="novel-card">
                          <img class="cover" src="/covers/crimson.jpg" />
                          <h3 class="title"><a href="/novel/2">Crimson Blade</a></h3>
                        </article>
                      </div>
                    </body></html>"#
                ))
            }),
        )
        .route(
            "/latest",
            get(|Query(q): Query<ListQuery>| async move {
                let page = q.page.unwrap_or(1);
                Html(format!(
                    r#"<html><body>
                      <div id="novel-list" data-page="{page}">
                        <article class="novel-card">
                          <img class="cover" src="/covers/latest.jpg" />
                          <h3 class="title"><a href="/novel/3">Latest Dawn</a></h3>
                        </article>
                      </div>
                    </body></html>"#
                ))
            }),
        )
        .route(
            "/search",
            get(|Query(q): Query<ListQuery>| async move {
                let term = q.q.unwrap_or_default();
                let genre = q.genre.unwrap_or_default();
                Html(format!(
                    r#"<html><body>
                      <div id="novel-list">
                        <article class="novel-card">
                          <img class="cover" src="/covers/search.jpg" />
                          <h3 class="title"><a href="/novel/99">{term} [{genre}]</a></h3>
                        </article>
                      </div>
                    </body></html>"#
                ))
            }),
        )
        .route(
            "/novel/1",
            get(|| async {
                Html(
                    r#"<html><body>
                      <div class="novel-header">
                        <h1>Astral &amp; Abyss</h1>
                        <img class="poster" src="/covers/astral.webp" />
                        <div class="meta">
                          <span class="author">A. Author</span>
                          <span class="status">Ongoing</span>
                        </div>
                        <ul class="genres">
                          <li>Fantasy</li>
                          <li>Sci-Fi</li>
                          <li>Progression</li>
                        </ul>
                      </div>
                      <section class="synopsis">
                        <p>A journey through the astral sea &mdash; beyond the abyss.</p>
                        <p>Ignored second paragraph.</p>
                      </section>
                      <ul id="chapters">
                        <li class="free"><a href="/novel/1/ch-1">Chapter 1: Departure</a><span class="date">2026-01-10</span></li>
                        <li class="free"><a href="/novel/1/ch-2">Chapter 2: The Gate</a><span class="date">2026-01-11</span></li>
                        <li class="vip"><a href="/novel/1/ch-3">Chapter 3: Starlight</a><span class="date">2026-01-12</span></li>
                      </ul>
                    </body></html>"#,
                )
            }),
        )
        .route(
            "/novel/1/ch-1",
            get(|| async {
                Html(
                    r#"<html><body>
                      <div id="chapter-body">
                        <div class="ad-banner">BUY NOW</div>
                        <script>window.evil = true;</script>
                        <p>Paragraph one of chapter 1.</p>
                        <p>Paragraph two of chapter 1.</p>
                      </div>
                    </body></html>"#,
                )
            }),
        )
        .with_state(state);

    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    base_url
}

async fn setup_adapter(source_id: &str, base_url: &str) -> (LnReaderPocAdapter, Arc<UeeStorage>, String, tempfile::TempDir) {
    let dir = tempdir().unwrap();
    let storage = Arc::new(
        UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap(),
    );
    let permissions = Arc::new(PermissionStore::new());
    let network = Arc::new(NetworkClientManager::new());

    let plugin_id = LnReaderPocAdapter::plugin_id_for_source(source_id);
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
        network,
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

    let descriptor = SourceDescriptor {
        id: source_id.to_string(),
        ecosystem_id: "lnreader".into(),
        name: "Real LNReader Fixture".into(),
        version: "2.1.0".into(),
        base_url: Some(base_url.to_string()),
        language: Some("en".into()),
        item_types: vec![ItemType::Novel],
        package_url: Some(format!("{base_url}/plugins/real-lnreader.js")),
        icon_url: None,
        nsfw: false,
        metadata: Value::Null,
    };

    adapter.register_source(descriptor).await.unwrap();
    adapter.initialize_runtime(source_id).await.unwrap();

    (adapter, storage, plugin_id, dir)
}

#[tokio::test]
async fn l4_compatibility_cheerio_filters_latest_chapters_and_storage() {
    let base_url = spawn_fixture_server().await;
    let source_id = "real-lnreader-fixture";
    let (adapter, storage, plugin_id, _dir) = setup_adapter(source_id, &base_url).await;

    // 1. L4 compatibility level check
    let info = adapter.ecosystem_info();
    assert_eq!(info.compatibility_level, CompatibilityLevel::L4);

    // 2. getFilterList returns @libs/filterInputs schema
    let filters_val = adapter
        .invoke_source_method(source_id, "getFilterList", json!({}))
        .await
        .unwrap();
    assert_eq!(filters_val["sort"]["type"], "Picker");
    assert_eq!(filters_val["genre"]["type"], "Text");
    assert_eq!(filters_val["completedOnly"]["type"], "Switch");

    // 3. getPopular parses real HTML with cheerio (#novel-list > article.novel-card, entities, data-src)
    let popular_val = adapter
        .invoke_source_method(source_id, "getPopular", json!({ "page": 1 }))
        .await
        .unwrap();
    let popular: Vec<Media> = serde_json::from_value(popular_val).unwrap();
    assert_eq!(popular.len(), 2);
    assert_eq!(popular[0].title, "Astral & Abyss");
    assert_eq!(popular[0].id, "/novel/1");
    assert_eq!(
        popular[0].cover.as_deref(),
        Some(format!("{base_url}/covers/astral.webp").as_str())
    );
    assert_eq!(popular[1].title, "Crimson Blade");

    // 4. getLatestUpdates routes showLatestNovels: true
    let latest_val = adapter
        .invoke_source_method(source_id, "getLatestUpdates", json!({ "page": 2 }))
        .await
        .unwrap();
    let latest: Vec<Media> = serde_json::from_value(latest_val).unwrap();
    assert_eq!(latest.len(), 1);
    assert_eq!(latest[0].title, "Latest Dawn");
    assert_eq!(latest[0].id, "/novel/3");

    // 5. search with filters & URLSearchParams
    let search_val = adapter
        .invoke_source_method(
            source_id,
            "search",
            json!({
                "query": "Astral",
                "page": 1,
                "filters": {
                    "genre": { "value": "Fantasy" }
                }
            }),
        )
        .await
        .unwrap();
    let hits: Vec<Media> = serde_json::from_value(search_val).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Astral [Fantasy]");

    // 6. getDetail with multi-chapter HTML, .map().get(), .eq(), .hasClass(), @libs/novelStatus
    let detail_val = adapter
        .invoke_source_method(source_id, "getDetail", json!({ "novelPath": "/novel/1" }))
        .await
        .unwrap();
    let detail: MediaDetail = serde_json::from_value(detail_val).unwrap();
    assert_eq!(detail.media.title, "Astral & Abyss");
    assert_eq!(detail.media.authors, Some(vec!["A. Author".to_string()]));
    assert_eq!(detail.media.status.as_deref(), Some("Ongoing"));
    assert_eq!(
        detail.media.genres,
        Some(vec![
            "Fantasy".to_string(),
            "Sci-Fi".to_string(),
            "Progression".to_string()
        ])
    );
    assert_eq!(
        detail.media.description.as_deref(),
        Some("A journey through the astral sea \u{2014} beyond the abyss.")
    );
    let chapters = detail.chapters.unwrap();
    assert_eq!(chapters.len(), 3);
    assert_eq!(chapters[0].title, "Chapter 1: Departure");
    assert_eq!(chapters[1].title, "Chapter 2: The Gate");
    assert_eq!(chapters[2].title, "Chapter 3: Starlight");
    assert_eq!(chapters[2].number, Some(3.0));

    // 7. getChapters alias
    let ch_val = adapter
        .invoke_source_method(source_id, "getChapters", json!({ "novelPath": "/novel/1" }))
        .await
        .unwrap();
    let ch_only: Vec<Chapter> = serde_json::from_value(ch_val).unwrap();
    assert_eq!(ch_only.len(), 3);

    // Verify @libs/storage set & delete persisted in UeeStorage
    assert_eq!(
        storage.kv_get(&plugin_id, "lastNovelTitle").await.unwrap(),
        Some(json!("Astral & Abyss"))
    );
    assert_eq!(
        storage.kv_get(&plugin_id, "hasVipLastChapter").await.unwrap(),
        Some(json!(true))
    );
    assert_eq!(storage.kv_get(&plugin_id, "tempKey").await.unwrap(), None);

    // 8. getNovelContent & getContent alias strip <script> and .ad-banner via .remove()
    // and increment persistent readCount via storage.get + storage.set across invocations
    let content_val = adapter
        .invoke_source_method(
            source_id,
            "getNovelContent",
            json!({ "chapterPath": "/novel/1/ch-1" }),
        )
        .await
        .unwrap();
    let content: Content = serde_json::from_value(content_val).unwrap();
    match content {
        Content::Html(html) => {
            assert!(html.html.contains("Paragraph one of chapter 1."));
            assert!(html.html.contains("Paragraph two of chapter 1."));
            assert!(!html.html.contains("BUY NOW"));
            assert!(!html.html.contains("window.evil"));
        }
        other => panic!("Expected Content::Html, got {other:?}"),
    }

    let content_alias_val = adapter
        .invoke_source_method(
            source_id,
            "getContent",
            json!({ "chapterPath": "/novel/1/ch-1" }),
        )
        .await
        .unwrap();
    assert!(matches!(
        serde_json::from_value::<Content>(content_alias_val).unwrap(),
        Content::Html(_)
    ));

    assert_eq!(
        storage.kv_get(&plugin_id, "readCount").await.unwrap(),
        Some(json!(2))
    );
}

#[tokio::test]
async fn l4_storage_clear_all_and_cheerio_traversal_and_url_polyfills() {
    let base_url = spawn_fixture_server().await;
    let dir = tempdir().unwrap();
    let storage = Arc::new(
        UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap(),
    );
    let permissions = Arc::new(PermissionStore::new());
    let network = Arc::new(NetworkClientManager::new());

    let source_id = "polyfill-edge-cases";
    let plugin_id = LnReaderPocAdapter::plugin_id_for_source(source_id);
    permissions.grant(PermissionGrant {
        plugin_id: plugin_id.clone(),
        capability: "storage.local".into(),
        status: PermissionStatus::Granted,
        constraints: PermissionConstraints::default(),
    });

    let broker = Arc::new(CapabilityBroker::with_core_providers(
        permissions,
        storage.clone(),
        network,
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

    let plugin_js = r##"
const { storage } = require("@libs/storage");
const cheerio = require("cheerio");

module.exports = {
  id: "polyfill-edge-cases",
  name: "Polyfill Edge Cases",
  site: "https://example.com",
  version: "1.0.0",
  popularNovels: function(page, options) {
    // Exercise URL & URLSearchParams
    const u = new URL("/books?sort=asc&tag=a&tag=b#top", "https://example.com:8443/v1/list");
    if (u.protocol !== "https:" || u.hostname !== "example.com" || u.port !== "8443") {
      throw new Error("URL host/port mismatch");
    }
    if (u.searchParams.getAll("tag").join(",") !== "a,b") {
      throw new Error("URLSearchParams getAll mismatch");
    }
    u.searchParams.set("page", String(page));
    if (!u.toString().includes("page=" + page)) {
      throw new Error("URL toString missing page");
    }

    // Exercise cheerio parent, next, prev, siblings, :nth-child, :not, :contains
    const $ = cheerio.load(
      '<div id="wrap"><ul class="items"><li class="a">First</li><li class="b">Second</li><li class="c">Third</li></ul></div>'
    );
    const second = $("ul.items > li:nth-child(2)");
    if (second.text() !== "Second") throw new Error("nth-child(2) failed");
    if (second.prev().text() !== "First") throw new Error("prev() failed");
    if (second.next().text() !== "Third") throw new Error("next() failed");
    if (second.parent().hasClass("items") !== true) throw new Error("parent().hasClass() failed");
    if (second.siblings().length !== 2) throw new Error("siblings() failed");
    if ($("ul.items > li:not(.b)").length !== 2) throw new Error(":not() failed");
    if ($("ul.items > li:contains('Thi')").text() !== "Third") throw new Error(":contains() failed");

    // Exercise storage.set, getAllKeys, clearAll
    storage.set("k1", "v1");
    storage.set("k2", { nested: true });
    if (storage.getAllKeys().length !== 2) {
      throw new Error("Expected 2 keys in storage");
    }
    if (options && options.clearAfter) {
      storage.clearAll();
    }
    return [{ name: "Verified", path: "/v/1" }];
  },
  searchNovels: function() { return []; },
  parseNovel: function() { return { name: "N", path: "/v/1", chapters: [] }; },
  parseChapter: function() { return "<p>ok</p>"; }
};
"##;

    let descriptor = SourceDescriptor {
        id: source_id.into(),
        ecosystem_id: "lnreader".into(),
        name: "Polyfill Edge Cases".into(),
        version: "1.0.0".into(),
        base_url: Some(base_url),
        language: Some("en".into()),
        item_types: vec![ItemType::Novel],
        package_url: None,
        icon_url: None,
        nsfw: false,
        metadata: json!({ "script": plugin_js }),
    };

    adapter.register_source(descriptor).await.unwrap();
    adapter.initialize_runtime(source_id).await.unwrap();

    // First call sets k1 & k2
    adapter
        .invoke_source_method(source_id, "getPopular", json!({ "page": 3 }))
        .await
        .unwrap();
    assert_eq!(storage.kv_get(&plugin_id, "k1").await.unwrap(), Some(json!("v1")));
    assert_eq!(
        storage.kv_get(&plugin_id, "k2").await.unwrap(),
        Some(json!({ "nested": true }))
    );

    // Second call triggers storage.clearAll()
    adapter
        .invoke_source_method(
            source_id,
            "getPopular",
            json!({ "page": 4, "options": { "clearAfter": true } }),
        )
        .await
        .unwrap();
    assert_eq!(storage.kv_get(&plugin_id, "k1").await.unwrap(), None);
    assert_eq!(storage.kv_get(&plugin_id, "k2").await.unwrap(), None);
}
