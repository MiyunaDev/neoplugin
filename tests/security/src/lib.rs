//! Comprehensive QA, security, and boundary tests for the Universal Extension Engine.

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::fs;
    use std::io::{Cursor, Write};
    use std::sync::Arc;
    use std::time::Duration;
    use tempfile::tempdir;
    use tokio_tungstenite::tungstenite::{Error as WsError, Message as WsMessage};
    use uee_api_ffi::ExtensionEngine;
    use uee_api_http::{build_router, EngineContext};
    use uee_broker::CapabilityBroker;
    use uee_core::{PluginManifest, UeeError};
    use uee_network::NetworkClientManager;
    use uee_package_manager::{unpack_mpk_bytes, UnpackOptions};
    use uee_permissions::{PermissionGrant, PermissionStatus, PermissionStore};
    use uee_runtime_manager::RuntimeManager;
    use uee_runtime_quickjs::QuickJsRuntime;
    use uee_runtime_wasm::WasmRuntime;
    use uee_storage::UeeStorage;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_mpk_archive(
        entries: &[(&str, &[u8])],
        signing_key: Option<&SigningKey>,
        tamper_checksums_after_sign: bool,
    ) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            let mut checksums = HashMap::new();

            for (name, content) in entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(content).unwrap();
                checksums.insert((*name).to_string(), hex::encode(Sha256::digest(content)));
            }

            let cs_json = serde_json::to_vec(&checksums).unwrap();
            if let Some(key) = signing_key {
                let sig = key.sign(&cs_json);
                zip.start_file("signature.sig", opts).unwrap();
                zip.write_all(&sig.to_bytes()).unwrap();
            }

            let final_cs = if tamper_checksums_after_sign {
                let mut tampered = cs_json;
                tampered.push(b' ');
                tampered
            } else {
                cs_json
            };

            zip.start_file("checksums.json", opts).unwrap();
            zip.write_all(&final_cs).unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    fn sample_quickjs_manifest_bytes() -> &'static [u8] {
        br#"{
            "id": "org.miyunadev.security-demo",
            "name": "Security Demo",
            "version": "1.0.0",
            "engines": { "miyuna": ">=1.0.0" },
            "artifact": { "type": "quickjs-module", "entry": "dist/worker.js" },
            "capabilities": [
                { "name": "storage.local", "quota": "1MB" },
                { "name": "source.media" }
            ]
        }"#
    }

    // -------------------------------------------------------------------------
    // 1. Ed25519 Signature Verification in uee-package-manager
    // -------------------------------------------------------------------------

    #[test]
    fn ed25519_valid_signature_passes() {
        let signing_key = SigningKey::from_bytes(&[0x11; 32]);
        let verifying_key = signing_key.verifying_key();
        let mpk = build_mpk_archive(
            &[
                ("plugin.json", sample_quickjs_manifest_bytes()),
                ("dist/worker.js", b"globalThis.__miyunaHandler = { invoke() { return null; } };"),
            ],
            Some(&signing_key),
            false,
        );

        let dir = tempdir().unwrap();
        let pk_bytes = verifying_key.to_bytes();
        let res = unpack_mpk_bytes(
            &mpk,
            dir.path(),
            &UnpackOptions {
                verify_checksums: true,
                public_key_bytes: Some(&pk_bytes),
                require_signature: true,
                ..Default::default()
            },
        )
        .expect("valid Ed25519 signature should pass");

        assert!(res.checksums_verified);
        assert!(res.signature_verified);
        assert_eq!(res.manifest.id, "org.miyunadev.security-demo");
    }

    #[test]
    fn ed25519_tampered_checksums_fails() {
        let signing_key = SigningKey::from_bytes(&[0x22; 32]);
        let verifying_key = signing_key.verifying_key();
        let mpk = build_mpk_archive(
            &[
                ("plugin.json", sample_quickjs_manifest_bytes()),
                ("dist/worker.js", b"console.log('hi');"),
            ],
            Some(&signing_key),
            true,
        );

        let dir = tempdir().unwrap();
        let pk_bytes = verifying_key.to_bytes();
        let err = unpack_mpk_bytes(
            &mpk,
            dir.path(),
            &UnpackOptions {
                verify_checksums: true,
                public_key_bytes: Some(&pk_bytes),
                require_signature: true,
                ..Default::default()
            },
        )
        .unwrap_err();

        assert!(
            matches!(err, UeeError::Integrity(_)),
            "expected UeeError::Integrity for tampered checksums.json, got {err:?}"
        );
    }

    #[test]
    fn ed25519_wrong_public_key_fails() {
        let signing_key = SigningKey::from_bytes(&[0x33; 32]);
        let wrong_key = SigningKey::from_bytes(&[0x44; 32]).verifying_key();
        let mpk = build_mpk_archive(
            &[
                ("plugin.json", sample_quickjs_manifest_bytes()),
                ("dist/worker.js", b"console.log('hi');"),
            ],
            Some(&signing_key),
            false,
        );

        let dir = tempdir().unwrap();
        let pk_bytes = wrong_key.to_bytes();
        let err = unpack_mpk_bytes(
            &mpk,
            dir.path(),
            &UnpackOptions {
                verify_checksums: true,
                public_key_bytes: Some(&pk_bytes),
                require_signature: true,
                ..Default::default()
            },
        )
        .unwrap_err();

        assert!(
            matches!(err, UeeError::Integrity(_)),
            "expected UeeError::Integrity for wrong public key, got {err:?}"
        );
    }

    #[test]
    fn ed25519_require_signature_without_sig_fails() {
        let verifying_key = SigningKey::from_bytes(&[0x55; 32]).verifying_key();
        let mpk = build_mpk_archive(
            &[
                ("plugin.json", sample_quickjs_manifest_bytes()),
                ("dist/worker.js", b"console.log('hi');"),
            ],
            None,
            false,
        );

        let dir = tempdir().unwrap();
        let pk_bytes = verifying_key.to_bytes();
        let err = unpack_mpk_bytes(
            &mpk,
            dir.path(),
            &UnpackOptions {
                verify_checksums: true,
                public_key_bytes: Some(&pk_bytes),
                require_signature: true,
                ..Default::default()
            },
        )
        .unwrap_err();

        assert!(
            matches!(err, UeeError::Security(_)),
            "expected UeeError::Security when signature.sig is missing, got {err:?}"
        );
    }

    // -------------------------------------------------------------------------
    // 2. QuickJS Infinite Loop Timeout
    // -------------------------------------------------------------------------

    #[tokio::test]
    async fn quickjs_infinite_loop_times_out_with_uee_error_timeout() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let broker = Arc::new(CapabilityBroker::with_core_providers(
            Arc::new(PermissionStore::new()),
            storage,
            Arc::new(NetworkClientManager::new()),
        ));

        let mgr = RuntimeManager::new(broker);
        mgr.register_runtime(Arc::new(QuickJsRuntime::with_limits(
            16 * 1024 * 1024,
            Duration::from_millis(100),
        )))
        .await
        .unwrap();

        let plugin_dir = dir.path().join("qjs-loop");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();
        fs::write(plugin_dir.join("dist/worker.js"), "while(true){}").unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.qjs-loop",
                "name": "QuickJS Loop",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "quickjs-module", "entry": "dist/worker.js" }
            }"#,
        )
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let err = mgr
            .invoke("org.miyunadev.qjs-loop", "ping", json!({}))
            .await
            .unwrap_err();

        assert!(
            matches!(err, UeeError::Timeout(_)),
            "expected UeeError::Timeout for QuickJS infinite loop, got {err:?}"
        );
    }

    // -------------------------------------------------------------------------
    // 3. WASM Infinite Loop Fuel Exhaustion
    // -------------------------------------------------------------------------

    #[tokio::test]
    async fn wasm_infinite_loop_exhausts_fuel_with_uee_error_timeout() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let broker = Arc::new(CapabilityBroker::with_core_providers(
            Arc::new(PermissionStore::new()),
            storage,
            Arc::new(NetworkClientManager::new()),
        ));

        let mgr = RuntimeManager::new(broker);
        mgr.register_runtime(Arc::new(WasmRuntime::new().unwrap()))
            .await
            .unwrap();

        // (module (func (export "spin") (param i32) (result i32) (loop $l (br $l)) (i32.const 0)))
        let wasm_infinite_loop: &[u8] = &[
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic + version
            0x01, 0x06, 0x01, 0x60, 0x01, 0x7f, 0x01, 0x7f, // type: (i32) -> i32
            0x03, 0x02, 0x01, 0x00, // func 0: type 0
            0x07, 0x08, 0x01, 0x04, 0x73, 0x70, 0x69, 0x6e, 0x00, 0x00, // export "spin"
            0x0a, 0x0b, 0x01, 0x09, 0x00, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x41, 0x00, 0x0b, // loop { br 0 }
        ];

        let plugin_dir = dir.path().join("wasm-loop");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();
        fs::write(plugin_dir.join("dist/loop.wasm"), wasm_infinite_loop).unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.wasm-loop",
                "name": "WASM Loop",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "wasm-module", "entry": "dist/loop.wasm" }
            }"#,
        )
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let err = mgr
            .invoke("org.miyunadev.wasm-loop", "spin", json!({ "value": 1 }))
            .await
            .unwrap_err();

        assert!(
            matches!(err, UeeError::Timeout(_)),
            "expected UeeError::Timeout for WASM fuel exhaustion, got {err:?}"
        );
    }

    // -------------------------------------------------------------------------
    // 4. uee-api-http Live TCP Listener + WebSocket /api/v1/ws
    // -------------------------------------------------------------------------

    #[tokio::test]
    async fn api_http_ws_rejects_unauthorized_and_executes_authorized_json_rpc() {
        let dir = tempdir().unwrap();
        let token = "ws-secret-token".to_string();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), token.clone())
            .await
            .unwrap();

        ctx.permissions.grant(PermissionGrant {
            plugin_id: "org.miyunadev.host".into(),
            capability: "storage.local".into(),
            status: PermissionStatus::Granted,
            constraints: Default::default(),
        });

        let app = build_router(ctx);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        // Unauthorized WebSocket upgrade (missing token) must be rejected with 401
        let unauth_res = tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/ws")).await;
        match unauth_res {
            Err(WsError::Http(resp)) => {
                assert_eq!(resp.status().as_u16(), 401);
            }
            other => panic!("expected HTTP 401 on unauthorized WS upgrade, got {other:?}"),
        }

        // Wrong token must also be rejected with 401
        let wrong_res =
            tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/ws?token=wrong")).await;
        match wrong_res {
            Err(WsError::Http(resp)) => {
                assert_eq!(resp.status().as_u16(), 401);
            }
            other => panic!("expected HTTP 401 on wrong token WS upgrade, got {other:?}"),
        }

        // Authorized WebSocket connection
        let (mut ws, _) =
            tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/ws?token={token}"))
                .await
                .expect("authorized WebSocket should connect");

        // 1) broker.getCapabilities
        let caps_req = json!({
            "jsonrpc": "2.0",
            "id": "ws-1",
            "method": "broker.getCapabilities"
        });
        ws.send(WsMessage::Text(caps_req.to_string()))
            .await
            .unwrap();
        let caps_msg = ws.next().await.unwrap().unwrap();
        let caps_json: Value = serde_json::from_str(caps_msg.to_text().unwrap()).unwrap();
        assert_eq!(caps_json["id"], "ws-1");
        let caps = caps_json["result"]["capabilities"].as_array().unwrap();
        assert!(caps.iter().any(|c| c["name"] == "storage.local"));
        assert!(caps.iter().any(|c| c["name"] == "source.media"));

        // 2) broker.invoke -> storage.local setItem + getItem
        let set_req = json!({
            "jsonrpc": "2.0",
            "id": "ws-2",
            "method": "broker.invoke",
            "params": {
                "capability": "storage.local",
                "operation": "setItem",
                "args": { "key": "wsKey", "value": "wsVal" }
            }
        });
        ws.send(WsMessage::Text(set_req.to_string()))
            .await
            .unwrap();
        let set_msg = ws.next().await.unwrap().unwrap();
        let set_json: Value = serde_json::from_str(set_msg.to_text().unwrap()).unwrap();
        assert_eq!(set_json["id"], "ws-2");
        assert!(set_json.get("error").is_none(), "unexpected error: {set_json}");

        let get_req = json!({
            "jsonrpc": "2.0",
            "id": "ws-3",
            "method": "broker.invoke",
            "params": {
                "capability": "storage.local",
                "operation": "getItem",
                "args": { "key": "wsKey" }
            }
        });
        ws.send(WsMessage::Text(get_req.to_string()))
            .await
            .unwrap();
        let get_msg = ws.next().await.unwrap().unwrap();
        let get_json: Value = serde_json::from_str(get_msg.to_text().unwrap()).unwrap();
        assert_eq!(get_json["id"], "ws-3");
        assert_eq!(get_json["result"]["value"], "wsVal");

        let _ = ws.close(None).await;
        server.abort();
    }

    // -------------------------------------------------------------------------
    // 5. uee-api-ffi Full Lifecycle Test
    // -------------------------------------------------------------------------

    #[test]
    fn api_ffi_full_lifecycle_install_enable_invoke_disable() {
        let dir = tempdir().unwrap();
        let engine = ExtensionEngine::init(dir.path().to_str().unwrap()).unwrap();

        let worker_js = br#"
            globalThis.__miyunaHandler = {
                invoke(op, args) {
                    if (op === "search") {
                        miyuna.broker.invoke("storage.local", "setItem", { key: "lastQuery", value: args.query });
                        return { items: [{ id: "1", title: "Result for " + args.query }] };
                    }
                    return null;
                }
            };
        "#;

        let mpk = build_mpk_archive(
            &[
                ("plugin.json", sample_quickjs_manifest_bytes()),
                ("dist/worker.js", worker_js),
            ],
            None,
            false,
        );

        let plugin_id = engine.install_package(&mpk, false).unwrap();
        assert_eq!(plugin_id, "org.miyunadev.security-demo");

        engine.enable(&plugin_id).unwrap();

        // Invoke source.media via JSON-RPC 2.0 (which executes the QuickJS worker and writes to storage.local)
        let rpc_search = json!({
            "jsonrpc": "2.0",
            "id": "ffi-1",
            "method": "broker.invoke",
            "params": {
                "capability": "source.media",
                "operation": "search",
                "args": { "query": "miyuna" }
            }
        });
        let search_resp_str = engine.invoke_rpc(&plugin_id, &rpc_search.to_string());
        let search_resp: Value = serde_json::from_str(&search_resp_str).unwrap();
        assert_eq!(search_resp["id"], "ffi-1");
        assert!(
            search_resp.get("error").is_none(),
            "unexpected FFI invoke_rpc error: {search_resp}"
        );
        assert_eq!(
            search_resp["result"]["items"][0]["title"],
            "Result for miyuna"
        );

        // Verify side-effect in storage.local
        let rpc_get = json!({
            "jsonrpc": "2.0",
            "id": "ffi-2",
            "method": "broker.invoke",
            "params": {
                "capability": "storage.local",
                "operation": "getItem",
                "args": { "key": "lastQuery" }
            }
        });
        let get_resp_str = engine.invoke_rpc(&plugin_id, &rpc_get.to_string());
        let get_resp: Value = serde_json::from_str(&get_resp_str).unwrap();
        assert_eq!(get_resp["result"]["value"], "miyuna");

        // Disable plugin and verify source.media invocation no longer succeeds
        engine.disable(&plugin_id).unwrap();
        let after_disable_str = engine.invoke_rpc(&plugin_id, &rpc_search.to_string());
        let after_disable: Value = serde_json::from_str(&after_disable_str).unwrap();
        assert!(
            after_disable.get("error").is_some(),
            "expected error invoking disabled plugin, got {after_disable}"
        );
    }
}
