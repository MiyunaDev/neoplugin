use serde_json::{json, Value};
use std::sync::Arc;
use tempfile::tempdir;
use uee_adapter_aidoku::AidokuAdapter;
use uee_adapter_aniyomi::AniyomiAdapter;
use uee_adapter_api::{EcosystemAdapter, SourceDescriptor};
use uee_adapter_kotatsu::KotatsuAdapter;
use uee_adapter_legado::LegadoAdapter;
use uee_adapter_lnreader::LnReaderPocAdapter;
use uee_adapter_mangayomi::MangayomiAdapter;
use uee_adapter_shosetsu::ShosetsuAdapter;
use uee_adapter_sora::SoraAdapter;
use uee_broker::CapabilityBroker;
use uee_network::NetworkClientManager;
use uee_permissions::{PermissionConstraints, PermissionGrant, PermissionStatus, PermissionStore};
use uee_runtime_jvm::JvmSidecarConfig;
use uee_runtime_lua::LuaRuntime;
use uee_runtime_manager::RuntimeManager;
use uee_runtime_quickjs::QuickJsRuntime;
use uee_storage::UeeStorage;

struct TestEnv {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    storage: Arc<UeeStorage>,
    permissions: Arc<PermissionStore>,
    broker: Arc<CapabilityBroker>,
    runtime_manager: Arc<RuntimeManager>,
}

async fn setup_env() -> TestEnv {
    let dir = tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let storage = Arc::new(
        UeeStorage::connect(&root.join("uee.db"), &root)
            .await
            .unwrap(),
    );
    let permissions = Arc::new(PermissionStore::new());
    let network = Arc::new(NetworkClientManager::new());
    let broker = Arc::new(CapabilityBroker::with_core_providers(
        permissions.clone(),
        storage.clone(),
        network,
    ));
    let runtime_manager = Arc::new(RuntimeManager::new(broker.clone()));
    runtime_manager
        .register_runtime(Arc::new(QuickJsRuntime::with_limits(
            128 * 1024 * 1024,
            std::time::Duration::from_secs(30),
        )))
        .await
        .unwrap();
    runtime_manager
        .register_runtime(Arc::new(LuaRuntime::new()))
        .await
        .unwrap();

    TestEnv {
        _dir: dir,
        root,
        storage,
        permissions,
        broker,
        runtime_manager,
    }
}

fn grant_all_network_and_storage(permissions: &PermissionStore, plugin_id: &str) {
    for cap in ["network.fetch", "storage.local"] {
        permissions.grant(PermissionGrant {
            plugin_id: plugin_id.to_string(),
            capability: cap.to_string(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints::default(),
        });
    }
}

async fn http_get_bytes(url: &str) -> Vec<u8> {
    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .build()
        .unwrap();
    let resp = client.get(url).send().await.unwrap();
    assert!(
        resp.status().is_success(),
        "GET {url} failed with HTTP {}",
        resp.status()
    );
    resp.bytes().await.unwrap().to_vec()
}

fn as_media_array(val: &Value) -> &[Value] {
    if let Some(arr) = val.as_array() {
        arr.as_slice()
    } else if let Some(arr) = val.get("items").and_then(|v| v.as_array()) {
        arr.as_slice()
    } else {
        &[]
    }
}

fn extract_first_media_url(val: &Value) -> Option<String> {
    as_media_array(val)
        .first()
        .and_then(|item| item.get("url").or_else(|| item.get("id")))
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn extract_first_chapter_url(detail: &Value) -> Option<String> {
    detail
        .get("chapters")
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.first())
        .and_then(|ch| ch.get("url").or_else(|| ch.get("id")))
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

#[tokio::test]
#[ignore = "live network test"]
async fn live_lnreader_bakatsuki() {
    let env = setup_env().await;
    let adapter = LnReaderPocAdapter::new(
        env.broker.clone(),
        env.runtime_manager.clone(),
        env.storage.clone(),
        env.root.clone(),
    );

    let repo_url = "https://raw.githubusercontent.com/LNReader/lnreader-plugins/plugins/v3.0.0/.dist/plugins.min.json";
    let payload = http_get_bytes(repo_url).await;
    let parsed = adapter.parse_repository(Some(repo_url), &payload).await.unwrap();
    let desc = parsed
        .sources
        .into_iter()
        .find(|s| s.id.to_lowercase().contains("bakatsuki"))
        .expect("bakaTsuki not found in LNReader index");
    println!("[LNReader] Selected: {} ({})", desc.name, desc.id);

    let plugin_id = LnReaderPocAdapter::plugin_id_for_source(&desc.id);
    grant_all_network_and_storage(&env.permissions, &plugin_id);

    adapter.register_source(desc.clone()).await.unwrap();
    adapter.initialize_runtime(&desc.id).await.unwrap();

    let popular = adapter
        .invoke_source_method(&desc.id, "getPopular", json!({ "page": 1 }))
        .await
        .unwrap();
    let pop_count = as_media_array(&popular).len();
    println!("[LNReader] getPopular: {pop_count} items");
    assert!(pop_count > 0, "expected popular novels");

    let search = adapter
        .invoke_source_method(&desc.id, "search", json!({ "query": "sword art online", "page": 1 }))
        .await
        .unwrap();
    let search_arr = as_media_array(&search);
    println!("[LNReader] search ({} items) sample: {}", search_arr.len(), serde_json::to_string_pretty(&search_arr.iter().take(2).collect::<Vec<_>>()).unwrap());

    let novel_url = as_media_array(&popular)
        .first()
        .and_then(|item| item.get("id").or_else(|| item.get("url")))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    let detail = adapter
        .invoke_source_method(&desc.id, "getDetail", json!({ "url": novel_url }))
        .await
        .unwrap();
    let ch_count = detail["chapters"].as_array().map(|a| a.len()).unwrap_or(0);
    println!("[LNReader] getDetail: title={:?}, chapters={ch_count}, first_chapters={}", detail["title"], serde_json::to_string(&detail["chapters"].as_array().map(|a| a.iter().take(2).collect::<Vec<_>>()).unwrap_or_default()).unwrap());

    let ch_url = extract_first_chapter_url(&detail).unwrap();
    let content = adapter
        .invoke_source_method(&desc.id, "getContent", json!({ "url": ch_url }))
        .await
        .unwrap();
    println!("[LNReader] getContent: {}", content.to_string().chars().take(200).collect::<String>());
}

#[tokio::test]
#[ignore = "live network test"]
async fn live_mangayomi_weebcentral() {
    let env = setup_env().await;
    let adapter = MangayomiAdapter::new(
        env.broker.clone(),
        env.runtime_manager.clone(),
        env.storage.clone(),
        env.root.clone(),
    );

    let repo_url = "https://raw.githubusercontent.com/Mallyd11/mangayomi-anime-extensions/main/index.json";
    let payload = http_get_bytes(repo_url).await;
    let parsed = adapter.parse_repository(Some(repo_url), &payload).await.unwrap();
    let desc = parsed
        .sources
        .into_iter()
        .find(|s| s.name.to_lowercase().contains("weeb central") || s.name.to_lowercase().contains("mangapill"))
        .expect("no JS manga source found in Mangayomi index");
    println!("[Mangayomi] Selected: {} ({})", desc.name, desc.id);

    let plugin_id = MangayomiAdapter::plugin_id_for_source(&desc.id);
    grant_all_network_and_storage(&env.permissions, &plugin_id);

    adapter.register_source(desc.clone()).await.unwrap();
    adapter.initialize_runtime(&desc.id).await.unwrap();

    let popular = adapter
        .invoke_source_method(&desc.id, "getPopular", json!({ "page": 1 }))
        .await
        .unwrap();
    let pop_count = as_media_array(&popular).len();
    println!("[Mangayomi] getPopular: {pop_count} items");

    let search = adapter
        .invoke_source_method(&desc.id, "search", json!({ "query": "one piece", "page": 1 }))
        .await
        .unwrap();
    let search_arr = as_media_array(&search);
    println!("[Mangayomi] search ({} items) sample: {}", search_arr.len(), serde_json::to_string_pretty(&search_arr.iter().take(2).collect::<Vec<_>>()).unwrap());
    assert!(!search_arr.is_empty(), "expected search results");

    let manga_url = extract_first_media_url(&search).unwrap();
    let detail = adapter
        .invoke_source_method(&desc.id, "getDetail", json!({ "url": manga_url }))
        .await
        .unwrap();
    let ch_count = detail["chapters"].as_array().map(|a| a.len()).unwrap_or(0);
    println!("[Mangayomi] getDetail: title={:?}, chapters={ch_count}, first_chapters={}", detail["title"], serde_json::to_string(&detail["chapters"].as_array().map(|a| a.iter().take(2).collect::<Vec<_>>()).unwrap_or_default()).unwrap());
    assert!(ch_count > 0, "expected chapters");

    let ch_url = extract_first_chapter_url(&detail).unwrap();
    let pages = adapter
        .invoke_source_method(&desc.id, "getPageList", json!({ "url": ch_url }))
        .await
        .unwrap();
    println!("[Mangayomi] getPageList: {}", pages.to_string().chars().take(200).collect::<String>());
}

#[tokio::test]
#[ignore = "live network test"]
async fn live_sora_kaa() {
    let env = setup_env().await;
    let adapter = SoraAdapter::new(
        env.broker.clone(),
        env.runtime_manager.clone(),
        env.storage.clone(),
        env.root.clone(),
    );

    let manifest_url = "https://raw.githubusercontent.com/xdfkenny/Sora-Modules/main/kaa/kaa.json";
    let payload = http_get_bytes(manifest_url).await;
    let desc = adapter.parse_manifest(&payload).await.unwrap();
    println!("[Sora] Selected: {} ({})", desc.name, desc.id);

    let plugin_id = SoraAdapter::plugin_id_for_source(&desc.id);
    grant_all_network_and_storage(&env.permissions, &plugin_id);

    adapter.register_source(desc.clone()).await.unwrap();
    adapter.initialize_runtime(&desc.id).await.unwrap();

    let search = adapter
        .invoke_source_method(&desc.id, "search", json!({ "query": "frieren", "page": 1 }))
        .await
        .unwrap();
    let search_arr = as_media_array(&search);
    println!("[Sora] search ({} items) sample: {}", search_arr.len(), serde_json::to_string_pretty(&search_arr.iter().take(2).collect::<Vec<_>>()).unwrap());
    assert!(!search_arr.is_empty(), "expected search results");

    let item_url = extract_first_media_url(&search).unwrap();
    let detail = adapter
        .invoke_source_method(&desc.id, "getDetail", json!({ "url": item_url }))
        .await
        .unwrap();
    let chapters = adapter
        .invoke_source_method(&desc.id, "getChapters", json!({ "url": item_url }))
        .await
        .unwrap();
    let ep_count = chapters.as_array().map(|a| a.len()).unwrap_or(0);
    println!("[Sora] getDetail: {}, episodes={ep_count}, first_episodes={}", serde_json::to_string(&detail).unwrap(), serde_json::to_string(&chapters.as_array().map(|a| a.iter().take(2).collect::<Vec<_>>()).unwrap_or_default()).unwrap());
    assert!(ep_count > 0, "expected episodes");

    let ep_url = chapters
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|ch| ch.get("url").or_else(|| ch.get("id")))
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();
    let streams = adapter
        .invoke_source_method(&desc.id, "getVideoList", json!({ "url": ep_url }))
        .await
        .unwrap();
    println!("[Sora] getVideoList: {}", streams.to_string().chars().take(200).collect::<String>());
}

#[tokio::test]
#[ignore = "live network test"]
async fn live_shosetsu_parahumans() {
    let env = setup_env().await;
    let adapter = ShosetsuAdapter::new(
        env.broker.clone(),
        env.runtime_manager.clone(),
        env.storage.clone(),
        env.root.clone(),
    );

    let repo_url = "https://gitlab.com/shosetsuorg/extensions/-/raw/dev/index.json";
    let payload = http_get_bytes(repo_url).await;
    let parsed = adapter.parse_repository(Some(repo_url), &payload).await.unwrap();
    let desc = parsed
        .sources
        .into_iter()
        .find(|s| s.name.to_lowercase().contains("parahumans"))
        .expect("Parahumans not found in Shosetsu index");
    println!("[Shosetsu] Selected: {} ({})", desc.name, desc.id);

    let plugin_id = ShosetsuAdapter::plugin_id_for_source(&desc.id);
    grant_all_network_and_storage(&env.permissions, &plugin_id);

    adapter.register_source(desc.clone()).await.unwrap();
    adapter.initialize_runtime(&desc.id).await.unwrap();

    let popular = adapter
        .invoke_source_method(&desc.id, "getPopular", json!({ "page": 1 }))
        .await
        .unwrap();
    let pop_count = as_media_array(&popular).len();
    println!("[Shosetsu] getPopular: {pop_count} items");
    assert!(pop_count > 0, "expected popular novels");

    let novel_url = as_media_array(&popular)
        .iter()
        .find(|m| m["url"].as_str().map(|u| u.contains("parahumans.wordpress.com")).unwrap_or(false))
        .and_then(|m| m["url"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| extract_first_media_url(&popular).unwrap());
    let detail = adapter
        .invoke_source_method(&desc.id, "getDetail", json!({ "url": novel_url }))
        .await
        .unwrap();
    let ch_count = detail["chapters"].as_array().map(|a| a.len()).unwrap_or(0);
    println!("[Shosetsu] getDetail: title={:?}, chapters={ch_count}", detail["title"]);
    assert!(ch_count > 0, "expected chapters");

    let ch_url = extract_first_chapter_url(&detail).unwrap();
    let content = adapter
        .invoke_source_method(&desc.id, "getContent", json!({ "url": ch_url }))
        .await
        .unwrap();
    println!("[Shosetsu] getContent: {:?}", content.to_string().chars().take(120).collect::<String>());
}

#[tokio::test]
#[ignore = "live network test"]
async fn live_legado_gutenberg() {
    let env = setup_env().await;
    let adapter = LegadoAdapter::new(env.broker.clone(), env.storage.clone());

    let book_source = json!({
        "bookSourceUrl": "https://www.gutenberg.org",
        "bookSourceName": "Project Gutenberg (Legado Live)",
        "bookSourceType": 0,
        "enabled": true,
        "enabledExplore": true,
        "exploreUrl": "Popular::https://www.gutenberg.org/ebooks/search/?query=fiction&sort_order=downloads&start_index={{page}}",
        "searchUrl": "https://www.gutenberg.org/ebooks/search/?query={{key}}&start_index={{page}}",
        "ruleExplore": {
            "bookList": "li.booklink",
            "name": "span.title@text",
            "author": "span.subtitle@text",
            "bookUrl": "a.link@href",
            "coverUrl": "img.cover-thumb@src"
        },
        "ruleSearch": {
            "bookList": "li.booklink",
            "name": "span.title@text",
            "author": "span.subtitle@text",
            "bookUrl": "a.link@href",
            "coverUrl": "img.cover-thumb@src"
        },
        "ruleBookInfo": {
            "name": "h1@text",
            "coverUrl": "img.cover-art@src"
        },
        "ruleToc": {
            "chapterList": "a[href*=\"pg\"][href$=\".html\"]",
            "chapterName": "@text",
            "chapterUrl": "@href"
        },
        "ruleContent": {
            "content": "body@html"
        }
    });

    let payload = serde_json::to_vec(&book_source).unwrap();
    let desc = adapter.parse_manifest(&payload).await.unwrap();
    let plugin_id = LegadoAdapter::plugin_id_for_source(&desc.id);
    grant_all_network_and_storage(&env.permissions, &plugin_id);

    adapter.register_source(desc.clone()).await.unwrap();
    adapter.initialize_runtime(&desc.id).await.unwrap();

    let popular = adapter
        .invoke_source_method(&desc.id, "getPopular", json!({ "page": 1 }))
        .await
        .unwrap();
    let pop_count = as_media_array(&popular).len();
    println!("[Legado] getPopular: {pop_count} items");
    assert!(pop_count > 0, "expected popular books");

    let search = adapter
        .invoke_source_method(&desc.id, "search", json!({ "query": "pride", "page": 1 }))
        .await
        .unwrap();
    let search_arr = as_media_array(&search);
    println!("[Legado] search ({} items) sample: {}", search_arr.len(), serde_json::to_string_pretty(&search_arr.iter().take(2).collect::<Vec<_>>()).unwrap());
    assert!(!search_arr.is_empty(), "expected search results");

    let book_url = extract_first_media_url(&search).unwrap();
    let detail = adapter
        .invoke_source_method(&desc.id, "getDetail", json!({ "url": book_url }))
        .await
        .unwrap();
    let ch_count = detail["chapters"].as_array().map(|a| a.len()).unwrap_or(0);
    println!("[Legado] getDetail: title={:?}, chapters={ch_count}, first_chapters={}", detail["title"], serde_json::to_string(&detail["chapters"].as_array().map(|a| a.iter().take(2).collect::<Vec<_>>()).unwrap_or_default()).unwrap());
    assert!(ch_count > 0, "expected chapters/formats");

    let ch_url = detail["chapters"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|c| c["url"].as_str().map(|u| u.contains(".html") || u.contains(".txt")).unwrap_or(false))
                .or_else(|| arr.first())
        })
        .and_then(|c| c["url"].as_str())
        .unwrap()
        .to_string();
    let content = adapter
        .invoke_source_method(&desc.id, "getContent", json!({ "url": ch_url }))
        .await
        .unwrap();
    println!("[Legado] getContent: {}", content.to_string().chars().take(200).collect::<String>());
}

#[tokio::test]
#[ignore = "live network test"]
async fn live_aidoku_mangadex() {
    let env = setup_env().await;
    let adapter = AidokuAdapter::new(env.broker.clone(), env.storage.clone()).unwrap();

    let repo_url = "https://aidoku-community.github.io/sources/index.min.json";
    let payload = http_get_bytes(repo_url).await;
    let parsed = adapter.parse_repository(Some(repo_url), &payload).await.unwrap();
    let desc = parsed
        .sources
        .into_iter()
        .find(|s| s.id == "multi.mangadex")
        .expect("multi.mangadex not found in Aidoku index");
    println!("[Aidoku] Selected: {} ({}) pkg={:?}", desc.name, desc.id, desc.package_url);

    let plugin_id = AidokuAdapter::plugin_id_for_source(&desc.id);
    grant_all_network_and_storage(&env.permissions, &plugin_id);

    adapter.register_source(desc.clone()).await.unwrap();
    adapter.initialize_runtime(&desc.id).await.unwrap();

    let search = adapter
        .invoke_source_method(&desc.id, "search", json!({ "query": "frieren", "page": 1 }))
        .await
        .unwrap();
    println!("[Aidoku] search: {:?}", search.to_string().chars().take(200).collect::<String>());
}

#[tokio::test]
#[ignore = "live network test (requires standalone UEE JVM bridge JAR)"]
async fn live_aniyomi_keiyoushi() {
    let env = setup_env().await;
    let bridge_jar = std::env::var("UEE_JVM_BRIDGE_JAR")
        .or_else(|_| std::env::var("UEE_ANIYOMI_BRIDGE_JAR"))
        .expect("Set UEE_JVM_BRIDGE_JAR (or UEE_ANIYOMI_BRIDGE_JAR) to a standalone UEE JVM bridge JAR");
    let cfg = JvmSidecarConfig {
        args: vec!["-Xmx2048m".into(), "-jar".into(), bridge_jar],
        use_jvm_flags: false,
        ..Default::default()
    };
    let adapter = AniyomiAdapter::with_jvm_config(env.broker.clone(), env.storage.clone(), cfg).unwrap();

    let repo_url = "https://raw.githubusercontent.com/keiyoushi/extensions/repo/index.pb";
    let payload = http_get_bytes(repo_url).await;
    let parsed = adapter.parse_repository(Some(repo_url), &payload).await.unwrap();
    let mut desc: SourceDescriptor = parsed
        .sources
        .into_iter()
        .find(|s| s.name.to_lowercase().contains("mangadex"))
        .expect("MangaDex not found in Keiyoushi index.pb");
    desc.metadata["installDir"] = json!(env.root.to_string_lossy());
    println!("[Aniyomi] Selected: {} ({})", desc.name, desc.id);

    let plugin_id = AniyomiAdapter::plugin_id_for_source(&desc.id);
    grant_all_network_and_storage(&env.permissions, &plugin_id);

    adapter.register_source(desc.clone()).await.unwrap();
    adapter.initialize_runtime(&desc.id).await.unwrap();
    let search = adapter
        .invoke_source_method(&desc.id, "search", json!({ "query": "frieren", "page": 1 }))
        .await
        .unwrap();
    println!("[Aniyomi] search: {:?}", search.to_string().chars().take(200).collect::<String>());
}

#[tokio::test]
#[ignore = "live network test (requires standalone UEE Kotatsu JAR)"]
async fn live_kotatsu_bridge() {
    let env = setup_env().await;
    let bridge_jar = std::env::var("UEE_KOTATSU_BRIDGE_JAR")
        .or_else(|_| std::env::var("UEE_JVM_BRIDGE_JAR"))
        .expect("Set UEE_KOTATSU_BRIDGE_JAR (or UEE_JVM_BRIDGE_JAR) to a standalone Kotatsu JVM JAR");
    let cfg = JvmSidecarConfig {
        args: vec!["-Xmx2048m".into(), "-jar".into(), bridge_jar],
        use_jvm_flags: false,
        ..Default::default()
    };
    let adapter = KotatsuAdapter::with_jvm_config(env.broker.clone(), env.storage.clone(), cfg).unwrap();
    let desc = SourceDescriptor {
        id: "MANGADEX".to_string(),
        ecosystem_id: "kotatsu".to_string(),
        name: "MangaDex".to_string(),
        version: "1.0.0".to_string(),
        base_url: Some("https://mangadex.org".to_string()),
        language: Some("en".to_string()),
        item_types: vec![uee_adapter_api::ItemType::Manga],
        package_url: std::env::var("UEE_KOTATSU_PARSER_JAR").ok(),
        icon_url: None,
        nsfw: false,
        metadata: json!({}),
    };
    let plugin_id = KotatsuAdapter::plugin_id_for_source(&desc.id);
    grant_all_network_and_storage(&env.permissions, &plugin_id);

    adapter.register_source(desc.clone()).await.unwrap();
    adapter.initialize_runtime(&desc.id).await.unwrap();
    let search = adapter
        .invoke_source_method(&desc.id, "search", json!({ "query": "frieren", "page": 1 }))
        .await
        .unwrap();
    println!("[Kotatsu] search: {:?}", search.to_string().chars().take(200).collect::<String>());
}
