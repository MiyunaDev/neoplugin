#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::io::{Cursor, Write};
    use std::path::PathBuf;
    use std::sync::Arc;
    use tempfile::tempdir;
    use tokio::net::TcpListener;
    use uee_api_http::{build_router, EngineContext};
    use uee_broker::{JsonRpcRequest, RequestId};
    use uee_cap_connector::{ConfigurationField, ConfigurationFieldType};
    use uee_cap_source::{
        Content, ContentPage, Media, MediaType, PageContent, SourceCapabilities,
        SourceCapabilityProvider, SourceMetadata, SourceStatus,
    };
    use uee_core::{LogEntry, LogLevel, PluginManifest, UeeError};
    use uee_package_manager::{unpack_mpk_bytes, UnpackOptions};
    use uee_permissions::{
        PermissionConstraints, PermissionGrant, PermissionStatus, SecurityAuditEvent,
        SecurityAuditEventType, SecurityAuditResult,
    };
    use uee_repository_manager::{
        CompatibilityInfo, DependencyResolver, DependencySpec, ExtensionDiscovery, IndexExtension,
        IndexRef, IndexVersionEntry, RegistryIndex, RepositoryConfig, RepositoryError,
        RepositoryInfo, RepositoryManager, RepositoryManagerConfig, RepositoryManifest,
        RepositoryType, RevocationEntry, RevocationSeverity, SearchOptions, TrustPolicy,
        UpdateChannel,
    };
    use uee_storage::PluginRecord;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    #[tokio::test]
    async fn runs_all_three_reference_plugins_cross_category() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "test-token".into())
            .await
            .unwrap();

        let examples_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples");

        for folder in ["theme-midnight", "connector-worker", "sample-source"] {
            let plugin_dir = examples_root.join(folder);
            let manifest_raw = std::fs::read_to_string(plugin_dir.join("plugin.json")).unwrap();
            let manifest = PluginManifest::parse_json(&manifest_raw).unwrap();
            ctx.permissions.grant_from_manifest(&manifest, false);
            ctx.runtime_manager
                .activate(manifest, plugin_dir)
                .await
                .unwrap();
        }

        // 1. Theme Pack via Broker
        let theme_resp = ctx
            .broker
            .handle_rpc(
                "org.miyunadev.theme-midnight",
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: RequestId::String("t1".into()),
                    method: "broker.invoke".into(),
                    params: Some(json!({
                        "capability": "theme.tokens",
                        "operation": "getTokens",
                        "args": {}
                    })),
                },
            )
            .await;
        assert!(theme_resp.error.is_none());
        assert_eq!(theme_resp.result.unwrap()["name"], "Midnight Dark");

        // 2. Connector Worker via RuntimeManager (uses storage.local via miyuna.broker)
        let worker_res = ctx
            .runtime_manager
            .invoke(
                "org.miyunadev.connector-worker",
                "sync",
                json!({ "target": "jellyfin" }),
            )
            .await
            .unwrap();
        assert_eq!(worker_res["synced"], true);
        assert_eq!(worker_res["count"], 1);

        // 3. Media Source Provider via Broker (`source.media`)
        let source_resp = ctx
            .broker
            .handle_rpc(
                "org.miyunadev.sample-source",
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: RequestId::String("s1".into()),
                    method: "broker.invoke".into(),
                    params: Some(json!({
                        "capability": "source.media",
                        "operation": "search",
                        "args": { "query": "Kiirohana" }
                    })),
                },
            )
            .await;
        assert!(source_resp.error.is_none());
        let items = source_resp.result.unwrap();
        assert_eq!(items["items"][0]["title"], "Miyuna Chronicles: Kiirohana");
    }

    // -------------------------------------------------------------------------
    // ADR-06 Integration Tests
    // -------------------------------------------------------------------------

    #[tokio::test]
    async fn adr06_source_models_serialization_and_provider() {
        let meta = SourceMetadata {
            id: "org.miyunadev.sample-source".into(),
            name: "Sample Source".into(),
            version: Some("1.0.0".into()),
            description: Some("Sample manga source".into()),
            base_url: Some("https://example.org".into()),
            language: Some("en".into()),
            icon: None,
            media_types: vec![MediaType::Manga, MediaType::Manhwa],
            capabilities: SourceCapabilities {
                search: true,
                popular: true,
                latest: true,
                details: true,
                chapters: true,
                content: true,
                filters: Some(true),
                ..Default::default()
            },
            status: Some(SourceStatus::Active),
        };
        let meta_json = serde_json::to_value(&meta).unwrap();
        assert_eq!(meta_json["mediaTypes"][0], "manga");
        assert_eq!(meta_json["status"], "active");
        let meta_roundtrip: SourceMetadata = serde_json::from_value(meta_json).unwrap();
        assert_eq!(meta_roundtrip, meta);

        let media = Media {
            id: "m1".into(),
            source_id: "org.miyunadev.sample-source".into(),
            title: "Kiirohana".into(),
            alternative_titles: Some(vec!["Yellow Flower".into()]),
            cover: Some("https://example.org/cover.jpg".into()),
            description: Some("Test description".into()),
            media_type: MediaType::Manga,
            url: Some("https://example.org/m1".into()),
            status: Some("ongoing".into()),
            genres: Some(vec!["Action".into()]),
            authors: Some(vec!["Author".into()]),
            metadata: None,
        };
        let media_json = serde_json::to_value(&media).unwrap();
        assert_eq!(media_json["sourceId"], "org.miyunadev.sample-source");
        let media_roundtrip: Media = serde_json::from_value(media_json).unwrap();
        assert_eq!(media_roundtrip, media);

        let content = Content::Pages(PageContent {
            pages: vec![ContentPage {
                index: 0,
                url: "https://example.org/p1.png".into(),
                headers: None,
                metadata: None,
            }],
        });
        let content_json = serde_json::to_value(&content).unwrap();
        assert_eq!(content_json["type"], "pages");
        let content_roundtrip: Content = serde_json::from_value(content_json).unwrap();
        assert_eq!(content_roundtrip, content);

        // Exercise SourceCapabilityProvider with activated sample-source plugin.
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "test-token".into())
            .await
            .unwrap();
        let plugin_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("sample-source");
        let manifest_raw = std::fs::read_to_string(plugin_dir.join("plugin.json")).unwrap();
        let manifest = PluginManifest::parse_json(&manifest_raw).unwrap();
        ctx.permissions.grant_from_manifest(&manifest, false);
        ctx.runtime_manager
            .activate(manifest, plugin_dir)
            .await
            .unwrap();

        let provider = SourceCapabilityProvider::new(ctx.runtime_manager.clone());
        let grant = PermissionGrant {
            plugin_id: "org.miyunadev.sample-source".into(),
            capability: "source.media".into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints::default(),
        };
        use uee_broker::CapabilityProvider;
        let search_res = provider
            .invoke(
                "org.miyunadev.sample-source",
                "search",
                json!({ "query": "Kiirohana" }),
                &grant,
            )
            .await
            .unwrap();
        assert_eq!(search_res["items"][0]["title"], "Miyuna Chronicles: Kiirohana");
    }

    #[tokio::test]
    async fn adr06_configuration_provider_password_redaction() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "test-token".into())
            .await
            .unwrap();

        let plugin_id = "org.miyunadev.connector-test";
        ctx.configuration.register_schema(
            plugin_id,
            vec![
                ConfigurationField {
                    id: "baseUrl".into(),
                    label: "Base URL".into(),
                    field_type: ConfigurationFieldType::String,
                    default_value: Some(json!("https://default.local")),
                    options: None,
                },
                ConfigurationField {
                    id: "apiSecret".into(),
                    label: "API Secret".into(),
                    field_type: ConfigurationFieldType::Password,
                    default_value: None,
                    options: None,
                },
            ],
        );

        let mut updates = HashMap::new();
        updates.insert("baseUrl".into(), json!("https://jellyfin.local"));
        updates.insert("apiSecret".into(), json!("super-secret-value"));
        ctx.configuration
            .update_configuration(plugin_id, "inst-1", updates)
            .unwrap();

        let raw = ctx.configuration.get_configuration(plugin_id, "inst-1");
        assert_eq!(raw.get("apiSecret"), Some(&json!("super-secret-value")));
        assert_eq!(raw.get("baseUrl"), Some(&json!("https://jellyfin.local")));

        let redacted = ctx
            .configuration
            .get_redacted_configuration(plugin_id, "inst-1");
        assert_eq!(redacted.get("apiSecret"), Some(&json!("[REDACTED]")));
        assert_eq!(redacted.get("baseUrl"), Some(&json!("https://jellyfin.local")));
    }

    #[tokio::test]
    async fn adr06_auth_capability_provider_isolation() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "test-token".into())
            .await
            .unwrap();

        for pid in ["org.miyunadev.auth-a", "org.miyunadev.auth-b"] {
            ctx.permissions.grant(PermissionGrant {
                plugin_id: pid.into(),
                capability: "auth.session".into(),
                status: PermissionStatus::Granted,
                constraints: PermissionConstraints::default(),
            });
        }

        let auth_resp = ctx
            .broker
            .handle_rpc(
                "org.miyunadev.auth-a",
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: RequestId::String("auth-1".into()),
                    method: "broker.invoke".into(),
                    params: Some(json!({
                        "capability": "auth.session",
                        "operation": "authenticate",
                        "args": {
                            "sourceInstanceId": "inst-1",
                            "method": "token",
                            "accountId": "user-a",
                            "credentials": { "token": "top-secret-token" }
                        }
                    })),
                },
            )
            .await;
        assert!(auth_resp.error.is_none(), "unexpected error: {:?}", auth_resp.error);
        let auth_result = auth_resp.result.unwrap();
        assert_eq!(auth_result["authenticated"], true);
        assert!(!auth_result.to_string().contains("top-secret-token"));

        // Plugin B on the same sourceInstanceId must remain unauthenticated.
        let b_state_resp = ctx
            .broker
            .handle_rpc(
                "org.miyunadev.auth-b",
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: RequestId::String("auth-2".into()),
                    method: "broker.invoke".into(),
                    params: Some(json!({
                        "capability": "auth.session",
                        "operation": "getAuthenticationState",
                        "args": { "sourceInstanceId": "inst-1" }
                    })),
                },
            )
            .await;
        assert!(b_state_resp.error.is_none());
        assert_eq!(b_state_resp.result.unwrap()["authenticated"], false);
    }

    #[tokio::test]
    async fn adr06_log_buffer_redaction() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "test-token".into())
            .await
            .unwrap();

        ctx.log_buffer.push(LogEntry {
            timestamp_ms: 1_700_000_000_000,
            level: LogLevel::Info,
            extension_id: "org.miyunadev.logger".into(),
            request_id: Some("req-1".into()),
            message: "Attempting login".into(),
            data: Some(json!({
                "username": "alice",
                "password": "my-password",
                "nested": {
                    "apiKey": "secret-api-key",
                    "token": "bearer-xyz"
                }
            })),
        });

        let entries = ctx.log_buffer.entries("org.miyunadev.logger");
        assert_eq!(entries.len(), 1);
        let data = entries[0].data.as_ref().unwrap();
        assert_eq!(data["username"], "alice");
        assert_eq!(data["password"], "[REDACTED]");
        assert_eq!(data["nested"]["apiKey"], "[REDACTED]");
        assert_eq!(data["nested"]["token"], "[REDACTED]");
    }

    // -------------------------------------------------------------------------
    // ADR-07 Integration Tests
    // -------------------------------------------------------------------------

    #[tokio::test]
    async fn adr07_permission_revoke_capability_and_audit_log_redaction() {
        let dir = tempdir().unwrap();
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), "test-token".into())
            .await
            .unwrap();

        let plugin_id = "org.miyunadev.revokable";
        ctx.permissions.grant(PermissionGrant {
            plugin_id: plugin_id.into(),
            capability: "storage.local".into(),
            status: PermissionStatus::Granted,
            constraints: PermissionConstraints::default(),
        });

        assert!(ctx
            .permissions
            .check(plugin_id, "storage.local", Some("get"))
            .is_ok());

        ctx.permissions.revoke_capability(plugin_id, "storage.local");

        let err = ctx
            .permissions
            .check(plugin_id, "storage.local", Some("get"))
            .unwrap_err();
        match &err {
            UeeError::PermissionDenied(msg) => {
                assert!(
                    msg.contains("PERMISSION_REVOKED"),
                    "expected PERMISSION_REVOKED in '{msg}'"
                );
            }
            other => panic!("expected PermissionDenied, got {other:?}"),
        }

        let rpc_resp = ctx
            .broker
            .handle_rpc(
                plugin_id,
                JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: RequestId::String("rev-1".into()),
                    method: "broker.invoke".into(),
                    params: Some(json!({
                        "capability": "storage.local",
                        "operation": "get",
                        "args": { "key": "k" }
                    })),
                },
            )
            .await;
        let rpc_err = rpc_resp.error.expect("expected RPC error after revocation");
        assert!(rpc_err.message.contains("PERMISSION_REVOKED"));

        ctx.audit_log.record(
            SecurityAuditEvent::new(
                plugin_id,
                SecurityAuditEventType::PermissionDenied,
                SecurityAuditResult::Denied,
            )
            .with_details(json!({
                "capability": "storage.local",
                "token": "leak-me-not",
                "password": "secret-password",
                "nested": { "authorization": "Bearer abc" }
            })),
        );

        let events = ctx.audit_log.events_for_extension(plugin_id);
        assert_eq!(events.len(), 1);
        let details = events[0].details.as_ref().unwrap();
        assert_eq!(details["capability"], "storage.local");
        assert_eq!(details["token"], "[REDACTED]");
        assert_eq!(details["password"], "[REDACTED]");
        assert_eq!(details["nested"]["authorization"], "[REDACTED]");
    }

    #[test]
    fn adr07_package_manager_rejects_decompression_bomb_and_duplicate_entries() {
        let manifest_bytes = br#"{
            "id": "org.miyunadev.bomb-test",
            "name": "Bomb Test",
            "version": "1.0.0",
            "engines": { "miyuna": ">=1.0.0" },
            "artifact": { "type": "quickjs-module", "entry": "dist/worker.js" }
        }"#;

        // 1. Decompression bomb: file exceeds custom max_file_bytes limit.
        let mut bomb_buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut bomb_buf);
            let opts = SimpleFileOptions::default();
            zip.start_file("plugin.json", opts).unwrap();
            zip.write_all(manifest_bytes).unwrap();
            zip.start_file("dist/worker.js", opts).unwrap();
            zip.write_all(&vec![b'A'; 4096]).unwrap();
            zip.finish().unwrap();
        }
        let dest_bomb = tempdir().unwrap();
        let bomb_err = unpack_mpk_bytes(
            &bomb_buf.into_inner(),
            dest_bomb.path(),
            &UnpackOptions {
                max_file_bytes: 512,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(
            matches!(bomb_err, UeeError::Security(_)),
            "expected UeeError::Security for oversized entry, got {bomb_err:?}"
        );

        // 2. Duplicate entries in ZIP archive.
        let mut dup_buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut dup_buf);
            let opts = SimpleFileOptions::default();
            zip.start_file("plugin.json", opts).unwrap();
            zip.write_all(manifest_bytes).unwrap();
            zip.start_file("dist/worker.js", opts).unwrap();
            zip.write_all(b"first").unwrap();
            zip.start_file("./dist/worker.js", opts).unwrap();
            zip.write_all(b"second").unwrap();
            zip.finish().unwrap();
        }
        let dest_dup = tempdir().unwrap();
        let dup_err = unpack_mpk_bytes(
            &dup_buf.into_inner(),
            dest_dup.path(),
            &UnpackOptions::default(),
        )
        .unwrap_err();
        assert!(
            matches!(dup_err, UeeError::Security(_)),
            "expected UeeError::Security for duplicate entry, got {dup_err:?}"
        );
    }

    // -------------------------------------------------------------------------
    // ADR-08 Integration Tests
    // -------------------------------------------------------------------------

    fn build_repo_ext(
        id: &str,
        name: &str,
        version: &str,
        deps: Vec<DependencySpec>,
    ) -> IndexExtension {
        IndexExtension {
            id: id.into(),
            name: name.into(),
            description: Some(format!("Description for {name}")),
            publisher: Some("UEE QA".into()),
            icon: None,
            latest_version: version.into(),
            runtime: Some("quickjs".into()),
            platforms: vec!["windows".into(), "linux".into()],
            categories: vec!["manga".into()],
            media_types: vec!["manga".into()],
            versions: vec![IndexVersionEntry {
                version: version.into(),
                manifest: None,
                package: format!("packages/{id}/{version}/extension.uee"),
                published_at: Some("2026-11-20T00:00:00Z".into()),
                checksum: None,
                size: Some(512),
                api_version: Some("1.0".into()),
                runtime: Some("quickjs".into()),
                platforms: vec!["windows".into(), "linux".into()],
                compatibility: Some(CompatibilityInfo {
                    minimum_engine_version: Some("1.0.0".into()),
                    maximum_engine_version: None,
                }),
                dependencies: deps,
                permissions: vec!["network.http".into()],
                channel: Some(UpdateChannel::Stable),
                yanked: false,
            }],
        }
    }

    #[tokio::test]
    async fn adr08_repository_sync_discovery_dependency_resolution_and_revocation() {
        let repo_dir = tempdir().unwrap();
        let manifest = RepositoryManifest {
            schema_version: "1.0".into(),
            repository: RepositoryInfo {
                id: "local-qa".into(),
                name: "Local QA Repo".into(),
                description: Some("Local integration test repo".into()),
                publisher: Some("UEE".into()),
            },
            generated_at: "2026-11-28T00:00:00Z".into(),
            expires_at: Some("2099-01-01T00:00:00Z".into()),
            index: IndexRef {
                url: "index.json".into(),
                format: "json".into(),
            },
            signatures: Vec::new(),
        };
        let index = RegistryIndex {
            schema_version: "1.0".into(),
            extensions: vec![
                build_repo_ext("com.example.core-lib", "Core Lib", "1.2.0", vec![]),
                build_repo_ext(
                    "com.example.manga-source",
                    "Manga Source",
                    "2.0.0",
                    vec![DependencySpec {
                        id: "com.example.core-lib".into(),
                        version: "^1.0.0".into(),
                        optional: false,
                    }],
                ),
                build_repo_ext("com.example.bad-ext", "Bad Ext", "1.0.0", vec![]),
            ],
            revocations: vec![RevocationEntry {
                extension_id: "com.example.bad-ext".into(),
                version: Some("1.0.0".into()),
                reason: "Malicious behavior".into(),
                severity: RevocationSeverity::Critical,
                recommended_version: None,
            }],
        };

        std::fs::write(
            repo_dir.path().join("repository.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        std::fs::write(
            repo_dir.path().join("index.json"),
            serde_json::to_vec_pretty(&index).unwrap(),
        )
        .unwrap();

        let mgr = Arc::new(RepositoryManager::new(RepositoryManagerConfig::default()).unwrap());
        mgr.add_repository(RepositoryConfig {
            id: "local-qa".into(),
            name: "Local QA Repo".into(),
            description: None,
            url: repo_dir.path().to_string_lossy().to_string(),
            repo_type: RepositoryType::Local,
            enabled: true,
            priority: 10,
            auth: None,
            trust_policy: TrustPolicy::AllowUnverified,
            trusted_keys: HashMap::new(),
        })
        .await
        .unwrap();

        let sync_res = mgr.sync_repository("local-qa").await.unwrap();
        assert_eq!(sync_res.extension_count, 3);

        let discovery = ExtensionDiscovery::new(mgr.clone());
        let search_hits = discovery
            .search(
                "Manga",
                &SearchOptions {
                    include_unverified: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(search_hits.len(), 1);
        assert_eq!(search_hits[0].id, "com.example.manga-source");

        let snapshots = mgr.synced_snapshots().await;
        let resolver = DependencyResolver::new(&snapshots, Some("1.0.0"), false);
        let plan = resolver
            .resolve("com.example.manga-source", "^2.0.0")
            .unwrap();
        let order: Vec<&str> = plan
            .install_order
            .iter()
            .map(|p| p.extension_id.as_str())
            .collect();
        assert_eq!(
            order,
            vec!["com.example.core-lib", "com.example.manga-source"]
        );

        let revoked_err = resolver.resolve("com.example.bad-ext", "*").unwrap_err();
        assert!(
            matches!(revoked_err, RepositoryError::Revoked { .. }),
            "expected RepositoryError::Revoked, got {revoked_err:?}"
        );
    }

    #[tokio::test]
    async fn adr08_api_http_serves_repositories_and_sources() {
        let dir = tempdir().unwrap();
        let token = "integration-bearer-token";
        let ctx = EngineContext::bootstrap(dir.path().to_path_buf(), token.into())
            .await
            .unwrap();

        // Register a sample source plugin record in storage so /api/v1/sources returns it.
        let sample_manifest_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("sample-source")
            .join("plugin.json");
        let sample_manifest_json = std::fs::read_to_string(&sample_manifest_path).unwrap();
        let sample_manifest = PluginManifest::parse_json(&sample_manifest_json).unwrap();
        ctx.storage
            .upsert_plugin(&PluginRecord {
                id: sample_manifest.id.clone(),
                version: sample_manifest.version.clone(),
                manifest_json: sample_manifest_json,
                install_dir: sample_manifest_path
                    .parent()
                    .unwrap()
                    .to_string_lossy()
                    .to_string(),
                state: uee_core::PluginState::Installed,
            })
            .await
            .unwrap();

        let router = build_router(ctx.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });

        let client = reqwest::Client::new();
        let base_url = format!("http://{addr}");

        // Prepare a local repo directory for POST /api/v1/repositories.
        let repo_dir = tempdir().unwrap();
        let add_resp = client
            .post(format!("{base_url}/api/v1/repositories"))
            .bearer_auth(token)
            .json(&json!({
                "id": "http-local-repo",
                "name": "HTTP Local Repo",
                "url": repo_dir.path().to_string_lossy().to_string(),
                "type": "local",
                "enabled": true,
                "priority": 5,
                "trustPolicy": "allow_unverified"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(add_resp.status(), reqwest::StatusCode::CREATED);

        let list_repos_resp = client
            .get(format!("{base_url}/api/v1/repositories"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(list_repos_resp.status(), reqwest::StatusCode::OK);
        let repos_json: Value = list_repos_resp.json().await.unwrap();
        let repos = repos_json["repositories"].as_array().unwrap();
        assert_eq!(repos.len(), 1);
        assert_eq!(repos[0]["config"]["id"], "http-local-repo");

        let sources_resp = client
            .get(format!("{base_url}/api/v1/sources"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(sources_resp.status(), reqwest::StatusCode::OK);
        let sources_json: Value = sources_resp.json().await.unwrap();
        let sources = sources_json["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0]["id"], "org.miyunadev.sample-source");
    }
}
