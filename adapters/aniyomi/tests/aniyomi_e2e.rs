//! End-to-end tests for `AniyomiAdapter` with `index.pb` + `JvmRuntime` mock NDJSON sidecar.

use serde_json::json;
use std::sync::Arc;
use tempfile::tempdir;
use uee_adapter_aniyomi::proto::test_wire::*;
use uee_adapter_aniyomi::AniyomiAdapter;
use uee_adapter_api::{EcosystemAdapter, ItemType};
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
            pkg = $req.args.pkg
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
    printf '{"id":%s,"success":true,"data":{"method":"%s","sourceId":"777"}}\n' "$id" "$method"
done
"#;
        JvmSidecarConfig::custom("sh", vec!["-c".into(), script.into()])
    }
}

fn build_gzipped_index_pb() -> Vec<u8> {
    let mut ext = Vec::new();
    push_string_field(&mut ext, 1, "Aniyomi: MockStream");
    push_string_field(&mut ext, 2, "eu.kanade.tachiyomi.animeextension.en.mockstream");

    let mut res = Vec::new();
    push_string_field(&mut res, 1, "aniyomi-en.mockstream-v1.0.0.apk");
    push_string_field(&mut res, 2, "https://repo.example/icon/mockstream.png");
    push_bytes_field(&mut ext, 3, &res);

    push_varint_field(&mut ext, 5, 1);
    push_string_field(&mut ext, 6, "1.0.0");
    push_varint_field(&mut ext, 7, 0);

    let mut src = Vec::new();
    push_varint_field(&mut src, 1, 777);
    push_string_field(&mut src, 2, "MockStream");
    push_string_field(&mut src, 3, "en");
    push_bytes_field(&mut ext, 8, &src);

    let mut list = Vec::new();
    push_bytes_field(&mut list, 1, &ext);

    let mut root = Vec::new();
    push_bytes_field(&mut root, 101, &list);

    gzip_bytes(&root)
}

#[tokio::test]
async fn aniyomi_pb_parse_and_jvm_sidecar_methods_e2e() {
    let dir = tempdir().unwrap();
    let storage = Arc::new(
        UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
            .await
            .unwrap(),
    );
    let broker = Arc::new(CapabilityBroker::new(Arc::new(PermissionStore::new())));
    let adapter =
        AniyomiAdapter::with_jvm_config(broker, storage, mock_ndjson_sidecar_config()).unwrap();

    let pb_bytes = build_gzipped_index_pb();
    let parsed = adapter
        .parse_repository(Some("https://repo.example/index.pb"), &pb_bytes)
        .await
        .unwrap();
    assert_eq!(parsed.repo_format, "index.pb");
    assert_eq!(parsed.sources.len(), 1);

    let desc = parsed.sources.into_iter().next().unwrap();
    assert_eq!(desc.id, "777");
    assert_eq!(desc.item_types, vec![ItemType::Anime]);

    adapter.register_source(desc.clone()).await.unwrap();
    let state = adapter.initialize_runtime(&desc.id).await.unwrap();
    assert_eq!(state, PluginState::Active);

    for op in [
        "getPopular",
        "getLatestUpdates",
        "search",
        "getDetail",
        "getPageList",
        "getVideoList",
    ] {
        let out = adapter
            .invoke_source_method(&desc.id, op, json!({ "page": 1 }))
            .await
            .unwrap();
        assert_eq!(out["method"], op);
    }

    assert!(adapter
        .invoke_source_method(&desc.id, "unsupportedMethod", json!({}))
        .await
        .is_err());

    let diag = adapter.diagnostics(Some(&desc.id)).await.unwrap();
    assert!(diag.healthy);
    assert_eq!(diag.active_sources, 1);

    adapter.dispose_runtime(&desc.id).await.unwrap();
    adapter.unregister_source(&desc.id).await.unwrap();
}
