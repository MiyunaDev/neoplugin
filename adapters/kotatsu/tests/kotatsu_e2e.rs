//! End-to-end tests for `KotatsuAdapter` with allow-list enforcement and `JvmRuntime` mock NDJSON sidecar.

use serde_json::json;
use std::sync::Arc;
use tempfile::tempdir;
use uee_adapter_api::{EcosystemAdapter, ItemType, SourceDescriptor};
use uee_adapter_kotatsu::{KotatsuAdapter, ACTIVE_SOURCES_KV_KEY, KOTATSU_STORAGE_NAMESPACE};
use uee_broker::CapabilityBroker;
use uee_core::PluginState;
use uee_permissions::PermissionStore;
use uee_runtime_jvm::JvmSidecarConfig;
use uee_storage::UeeStorage;

fn mock_ndjson_sidecar_config() -> JvmSidecarConfig {
    #[cfg(windows)]
    {
        let script = r#"
$ErrorActionPreference = 'Stop'
while ($null -ne ($line = [Console]::In.ReadLine())) {
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    $req = $line | ConvertFrom-Json
    $resp = @{
        id = $req.id
        success = $true
        data = @{
            method = $req.method
            sourceId = $req.args.sourceId
        }
    } | ConvertTo-Json -Compress -Depth 10
    [Console]::Out.WriteLine($resp)
    [Console]::Out.Flush()
}
"#;
        JvmSidecarConfig::custom(
            "powershell",
            vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                script.into(),
            ],
        )
    }
    #[cfg(not(windows))]
    {
        let script = r#"
while IFS= read -r line; do
    [ -z "$line" ] && continue
    id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    method=$(printf '%s\n' "$line" | sed -n 's/.*"method":"\([^"]*\)".*/\1/p')
    printf '{"id":%s,"success":true,"data":{"method":"%s","sourceId":"en.mangadex"}}\n' "$id" "$method"
done
"#;
        JvmSidecarConfig::custom("sh", vec!["-c".into(), script.into()])
    }
}

#[tokio::test]
async fn kotatsu_allow_list_and_jvm_sidecar_e2e() {
    let dir = tempdir().unwrap();
    let storage = Arc::new(
        UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap(),
    );
    let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
    let adapter =
        KotatsuAdapter::with_jvm_config(broker, storage.clone(), mock_ndjson_sidecar_config())
            .unwrap();

    let desc = SourceDescriptor {
        id: "en.mangadex".into(),
        ecosystem_id: "kotatsu".into(),
        name: "MangaDex".into(),
        version: "1.0.0".into(),
        base_url: Some("https://mangadex.org".into()),
        language: Some("en".into()),
        item_types: vec![ItemType::Manga],
        package_url: Some("https://example.com/kotatsu-parsers.jar".into()),
        icon_url: None,
        nsfw: false,
        metadata: json!({}),
    };

    // Unregistered source must be rejected by allow-list
    assert!(adapter
        .invoke_source_method("en.mangadex", "getPopular", json!({ "page": 1 }))
        .await
        .is_err());

    adapter.register_source(desc.clone()).await.unwrap();

    // Verify persisted in UeeStorage under `kotatsu:active_sources`
    let stored = storage
        .kv_get(KOTATSU_STORAGE_NAMESPACE, ACTIVE_SOURCES_KV_KEY)
        .await
        .unwrap()
        .expect("kotatsu:active_sources should be persisted");
    assert!(stored
        .as_array()
        .is_some_and(|arr| arr.iter().any(|v| v == "en.mangadex")));

    let state = adapter.initialize_runtime(&desc.id).await.unwrap();
    assert_eq!(state, PluginState::Active);

    for op in ["getPopular", "getLatestUpdates", "search", "getDetail", "getPageList"] {
        let out = adapter
            .invoke_source_method(&desc.id, op, json!({ "page": 1 }))
            .await
            .unwrap();
        assert_eq!(out["method"], op);
        assert_eq!(out["sourceId"], "en.mangadex");
    }

    // Unregistering removes from allow-list and blocks subsequent invocations
    adapter.unregister_source(&desc.id).await.unwrap();
    assert!(adapter.active_sources().await.unwrap().is_empty());
    assert!(adapter
        .invoke_source_method(&desc.id, "search", json!({ "query": "test" }))
        .await
        .is_err());
}
