use axum::{extract::Query, extract::State, routing::get, Json, Router};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use tempfile::tempdir;
use tokio::net::TcpListener;
use uee_adapter_api::{
    CompatibilityLevel, EcosystemAdapter, ExecutionModel, ItemType,
};
use uee_adapter_shosetsu::{LuaRuntime, ShosetsuAdapter};
use uee_broker::CapabilityBroker;
use uee_cap_source::{Content, Media, MediaDetail, MediaType};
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

const HELPER_LUA: &str = r#"
local M = {}

function M.extractAttr(html, tag, attr)
    local pattern = "<" .. tag .. "[^>]-" .. attr .. '="([^"]+)"'
    return string.match(html, pattern)
end

function M.extractTagText(html, class_name)
    local pattern = 'class="' .. class_name .. '"[^>]*>(.-)</'
    return string.match(html, pattern)
end

function M.extractNovelCards(html)
    local items = {}
    for link, img, title in string.gmatch(
        html,
        '<div class="novel%-card"><a href="([^"]+)"><img src="([^"]+)"[^>]*/><span>([^<]+)</span></a></div>'
    ) do
        table.insert(items, NovelInfo {
            title = title,
            link = link,
            imageURL = img,
        })
    end
    return items
end

return M
"#;

fn demo_lua(base_url: &str) -> String {
    format!(
        r#"
local helper = Require("helper")

local BASE_URL = "{base_url}"

local function shrinkURL(url)
    if type(url) ~= "string" then return "" end
    local prefix = BASE_URL
    if string.sub(url, 1, #prefix) == prefix then
        return string.sub(url, #prefix + 1)
    end
    return url
end

local function expandURL(url)
    if type(url) ~= "string" then return BASE_URL end
    if string.match(url, "^https?://") then
        return url
    end
    if string.sub(url, 1, 1) ~= "/" then
        return BASE_URL .. "/" .. url
    end
    return BASE_URL .. url
end

return {{
    name = "Demo Shosetsu Source",
    baseURL = BASE_URL,
    imageURL = BASE_URL .. "/icon.png",
    hasSearch = true,
    chapterType = ChapterType.HTML,
    shrinkURL = shrinkURL,
    expandURL = expandURL,
    settingsModel = {{
        {{ key = "mirror", title = "Mirror", kind = "text", default = "primary" }}
    }},
    listings = {{
        Listing("Popular", true, function(data)
            local page = data.PAGE or 1
            local html = GET(BASE_URL .. "/popular?page=" .. tostring(page))
            return helper.extractNovelCards(html)
        end)
    }},
    search = function(data)
        local q = data.QUERY or ""
        local html = GET(BASE_URL .. "/search?q=" .. q)
        return helper.extractNovelCards(html)
    end,
    parseNovel = function(novelURL, loadChapters)
        local fullUrl = expandURL(novelURL)
        local html = GET(fullUrl)
        local title = helper.extractTagText(html, "novel%-title") or "Untitled"
        local author = helper.extractTagText(html, "novel%-author") or "Unknown"
        local summary = helper.extractTagText(html, "novel%-summary") or ""
        local cover = helper.extractAttr(html, "img", "src")
        local chapters = {{}}
        if loadChapters then
            local idx = 1
            for ch_link, ch_title in string.gmatch(
                html,
                '<li class="chapter"><a href="([^"]+)">([^<]+)</a></li>'
            ) do
                table.insert(chapters, NovelChapter {{
                    title = ch_title,
                    link = ch_link,
                    order = idx,
                    releaseDate = "2026-01-01",
                }})
                idx = idx + 1
            end
        end
        storage.set("lastParsedNovel", novelURL)
        return NovelInfo {{
            title = title,
            link = novelURL,
            imageURL = cover,
            description = summary,
            status = NovelStatus.PUBLISHING,
            authors = {{ author }},
            genres = {{ "Fantasy", "Adventure" }},
            chapters = chapters,
        }}
    end,
    getPassage = function(chapterURL)
        local fullUrl = expandURL(chapterURL)
        return GET(fullUrl)
    end,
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
                Json(json!({
                    "libraries": [
                        {
                            "name": "helper",
                            "ver": "1.0.0",
                            "url": format!("{}/lib/helper.lua", st.base_url)
                        }
                    ],
                    "scripts": [
                        {
                            "id": "demo-shosetsu",
                            "name": "Demo Shosetsu Source",
                            "fileName": "demo",
                            "lang": "en",
                            "ver": "1.0.0",
                            "imageURL": format!("{}/icon.png", st.base_url),
                            "type": "LuaScript",
                            "url": format!("{}/src/demo.lua", st.base_url)
                        },
                        {
                            "id": "ignored-non-lua",
                            "name": "Ignored Source",
                            "fileName": "ignored",
                            "lang": "en",
                            "ver": "1.0.0",
                            "type": "KotlinScript"
                        }
                    ],
                    "styles": []
                }))
            }),
        )
        .route("/lib/helper.lua", get(|| async { HELPER_LUA }))
        .route(
            "/src/demo.lua",
            get(|State(st): State<MockServerState>| async move { demo_lua(&st.base_url) }),
        )
        .route(
            "/popular",
            get(|| async {
                r#"<div class="list"><div class="novel-card"><a href="/novel/starlight"><img src="/covers/starlight.jpg" /><span>Starlight Chronicles</span></a></div></div>"#
            }),
        )
        .route(
            "/search",
            get(|Query(q): Query<SearchQuery>| async move {
                let term = q.q.unwrap_or_default();
                format!(
                    r#"<div class="list"><div class="novel-card"><a href="/novel/starlight"><img src="/covers/starlight.jpg" /><span>Search Hit: {term}</span></a></div></div>"#
                )
            }),
        )
        .route(
            "/novel/starlight",
            get(|| async {
                r#"<div class="novel">
                    <h1 class="novel-title">Starlight Chronicles</h1>
                    <img src="/covers/starlight.jpg" />
                    <span class="novel-author">Miyuna Lua Tester</span>
                    <p class="novel-summary">A controlled Shosetsu Lua novel.</p>
                    <ul class="chapters">
                        <li class="chapter"><a href="/novel/starlight/ch1">Chapter 1: Awakening</a></li>
                    </ul>
                </div>"#
            }),
        )
        .route(
            "/novel/starlight/ch1",
            get(|| async { r#"<div class="chapter"><p>Once upon a Lua bridge.</p></div>"# }),
        )
        .with_state(state);

    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    base_url
}

#[tokio::test(flavor = "multi_thread")]
async fn shosetsu_end_to_end_via_lua_broker_network_and_storage() {
    let base_url = spawn_mock_server().await;
    let dir = tempdir().unwrap();

    let storage = Arc::new(
        UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap(),
    );
    let permissions = Arc::new(PermissionStore::new());
    let network = Arc::new(NetworkClientManager::new());

    let plugin_id = ShosetsuAdapter::plugin_id_for_source("demo-shosetsu");
    assert_eq!(plugin_id, "org.shosetsu.demo-shosetsu");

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
        .register_runtime(Arc::new(LuaRuntime::new()))
        .await
        .unwrap();

    let adapter = ShosetsuAdapter::new(
        broker,
        runtime_manager,
        storage.clone(),
        dir.path().to_path_buf(),
    );

    // 1. Metadata & execution model checks
    let info = adapter.ecosystem_info();
    assert_eq!(info.ecosystem_id, "shosetsu");
    assert_eq!(info.item_types, vec![ItemType::Novel]);
    assert_eq!(info.compatibility_level, CompatibilityLevel::L4);

    match adapter.execution_model() {
        ExecutionModel::LuaScript {
            runtime,
            requires_stdlib,
        } => {
            assert_eq!(runtime, "mlua-lua54");
            assert!(requires_stdlib);
        }
        other => panic!("Unexpected execution model: {other:?}"),
    }

    // 2. Fetch index.json from local mock server & parse_repository
    let index_url = format!("{base_url}/index.json");
    let repo_resp = network
        .fetch(
            "host.repo",
            uee_network::NetworkFetchRequest {
                url: index_url.clone(),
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

    assert!(adapter.can_handle_repository(Some(&index_url), repo_resp.body.as_bytes()));
    let parsed = adapter
        .parse_repository(Some(&index_url), repo_resp.body.as_bytes())
        .await
        .unwrap();
    assert_eq!(parsed.ecosystem_id, "shosetsu");
    assert_eq!(parsed.repo_format, "shosetsu-index-json");
    assert_eq!(parsed.sources.len(), 1);
    let descriptor = parsed.sources.into_iter().next().unwrap();
    assert_eq!(descriptor.id, "demo-shosetsu");

    // 3. inspect_package & resolve_dependencies
    let lua_script = demo_lua(&base_url);
    let inspection = adapter
        .inspect_package(lua_script.as_bytes(), Some("demo.lua"))
        .await
        .unwrap();
    assert!(inspection.valid);
    assert_eq!(inspection.format, "shosetsu-lua");
    assert_eq!(inspection.checksum_sha256.len(), 64);

    let dep_plan = adapter.resolve_dependencies(&descriptor).await.unwrap();
    assert!(dep_plan.satisfied);

    // 4. register_source -> initialize_runtime
    adapter.register_source(descriptor).await.unwrap();
    let state = adapter.initialize_runtime("demo-shosetsu").await.unwrap();
    assert_eq!(state, PluginState::Active);

    // 5. getPopular -> Vec<Media>
    let popular_val = adapter
        .invoke_source_method("demo-shosetsu", "getPopular", json!({ "page": 1 }))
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

    // 6. search -> Vec<Media>
    let search_val = adapter
        .invoke_source_method(
            "demo-shosetsu",
            "search",
            json!({ "query": "Starlight", "page": 1 }),
        )
        .await
        .unwrap();
    let search_results: Vec<Media> = serde_json::from_value(search_val).unwrap();
    assert_eq!(search_results.len(), 1);
    assert_eq!(search_results[0].title, "Search Hit: Starlight");

    // 7. getDetail -> MediaDetail + Chapters
    let detail_val = adapter
        .invoke_source_method(
            "demo-shosetsu",
            "getDetail",
            json!({ "url": "/novel/starlight" }),
        )
        .await
        .unwrap();
    let detail: MediaDetail = serde_json::from_value(detail_val).unwrap();
    assert_eq!(detail.media.title, "Starlight Chronicles");
    assert_eq!(
        detail.media.authors.as_deref(),
        Some(&["Miyuna Lua Tester".to_string()][..])
    );
    let chapters = detail.chapters.unwrap();
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].title, "Chapter 1: Awakening");
    assert_eq!(chapters[0].id, "/novel/starlight/ch1");

    // Verify plugin-scoped storage.local worked from inside Lua
    let stored_last = storage
        .kv_get(&plugin_id, "lastParsedNovel")
        .await
        .unwrap();
    assert_eq!(stored_last, Some(json!("/novel/starlight")));

    // 8. getNovelContent -> Content::Html
    let content_val = adapter
        .invoke_source_method(
            "demo-shosetsu",
            "getNovelContent",
            json!({ "url": "/novel/starlight/ch1" }),
        )
        .await
        .unwrap();
    let content: Content = serde_json::from_value(content_val).unwrap();
    match content {
        Content::Html(html_content) => {
            assert!(html_content.html.contains("Once upon a Lua bridge."));
            assert_eq!(html_content.base_url.as_deref(), Some(base_url.as_str()));
        }
        other => panic!("Expected Content::Html, got {other:?}"),
    }

    // 9. Preferences roundtrip backed by UeeStorage
    adapter
        .set_preference("demo-shosetsu", "mirror", json!("eu-1"))
        .await
        .unwrap();
    let prefs = adapter.get_preferences("demo-shosetsu").await.unwrap();
    assert_eq!(prefs.len(), 1);
    assert_eq!(prefs[0].key, "mirror");
    assert_eq!(prefs[0].value, json!("eu-1"));

    // 10. Diagnostics & dispose_runtime
    let diag = adapter.diagnostics(Some("demo-shosetsu")).await.unwrap();
    assert!(diag.healthy);
    assert_eq!(diag.active_sources, 1);

    adapter.dispose_runtime("demo-shosetsu").await.unwrap();
    let diag_after = adapter.diagnostics(Some("demo-shosetsu")).await.unwrap();
    assert_eq!(diag_after.active_sources, 0);
}
