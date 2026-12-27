//! ADR-008 Repository and Registry System for the Universal Extension Engine (UEE).
//!
//! Provides decentralized repository management, metadata synchronization (local & remote HTTP),
//! Ed25519 manifest signature verification, extension discovery with multi-repository conflict
//! resolution, semantic version & dependency resolution, revocation enforcement, and event emission.

pub mod discovery;
pub mod error;
pub mod manager;
pub mod models;
pub mod resolver;
pub mod signature;
pub mod time;

pub use discovery::ExtensionDiscovery;
pub use error::RepositoryError;
pub use manager::{
    CredentialProvider, NoopCredentialProvider, RepositoryManager, RepositoryManagerConfig,
    SyncedRepositorySnapshot,
};
pub use models::{
    AuthType, Category, CompatibilityInfo, DependencySpec, ExtensionListing, ExtensionVersion,
    IndexExtension, IndexRef, IndexVersionEntry, PackageChecksum, RegistryIndex, RepositoryAuth,
    RepositoryConfig, RepositoryEvent, RepositoryInfo, RepositoryManifest, RepositorySignature,
    RepositoryState, RepositoryType, RevocationEntry, RevocationSeverity,
    SearchOptions, SyncResult, SyncStatus, TrustLevel, TrustPolicy, UpdateChannel,
};
pub use resolver::{
    DependencyEdge, DependencyGraphManager, DependencyResolver, ResolutionPlan, ResolvedPackage,
    RuntimeCompatibilityChecker, RuntimeCompatibilityReport, RuntimeMatrixEntry, VersionResolution,
    VersionResolver,
};
pub use signature::{
    canonical_manifest_bytes, decode_public_key, sign_manifest, verify_manifest_signatures,
    verify_sha256, SignatureVerification,
};

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
    use ed25519_dalek::SigningKey;
    use std::collections::HashMap;
    use std::sync::Arc;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn make_manifest(id: &str, name: &str, expires_at: Option<&str>) -> RepositoryManifest {
        RepositoryManifest {
            schema_version: "1.0".to_string(),
            repository: RepositoryInfo {
                id: id.to_string(),
                name: name.to_string(),
                description: Some("Test repository".to_string()),
                publisher: Some("UEE Test".to_string()),
            },
            generated_at: "2026-11-28T00:00:00Z".to_string(),
            expires_at: expires_at.map(ToString::to_string),
            index: IndexRef {
                url: "index.json".to_string(),
                format: "json".to_string(),
            },
            signatures: Vec::new(),
        }
    }

    fn make_ext(
        id: &str,
        name: &str,
        version: &str,
        deps: Vec<DependencySpec>,
        compat: Option<CompatibilityInfo>,
    ) -> IndexExtension {
        IndexExtension {
            id: id.to_string(),
            name: name.to_string(),
            description: Some(format!("Description for {name}")),
            publisher: Some("Example Publisher".to_string()),
            icon: None,
            latest_version: version.to_string(),
            runtime: Some("quickjs".to_string()),
            platforms: vec!["windows".to_string(), "linux".to_string()],
            categories: vec!["manga".to_string()],
            media_types: vec!["manga".to_string()],
            versions: vec![IndexVersionEntry {
                version: version.to_string(),
                manifest: None,
                package: format!("packages/{id}/{version}/extension.uee"),
                published_at: Some("2026-11-20T00:00:00Z".to_string()),
                checksum: None,
                size: Some(1024),
                api_version: Some("1.0".to_string()),
                runtime: Some("quickjs".to_string()),
                platforms: vec!["windows".to_string(), "linux".to_string()],
                compatibility: compat,
                dependencies: deps,
                permissions: vec!["network.http".to_string()],
                channel: Some(UpdateChannel::Stable),
                yanked: false,
            }],
        }
    }

    fn write_local_repo(
        dir: &TempDir,
        manifest: &RepositoryManifest,
        index: &RegistryIndex,
    ) {
        std::fs::write(
            dir.path().join("repository.json"),
            serde_json::to_vec_pretty(manifest).unwrap(),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("index.json"),
            serde_json::to_vec_pretty(index).unwrap(),
        )
        .unwrap();
    }

    #[tokio::test]
    async fn local_repository_sync_and_search() {
        let dir = TempDir::new().unwrap();
        let manifest = make_manifest("local-dev", "Local Dev Repo", Some("2099-01-01T00:00:00Z"));
        let index = RegistryIndex {
            schema_version: "1.0".to_string(),
            extensions: vec![make_ext(
                "com.example.manga",
                "Example Manga",
                "1.2.0",
                vec![],
                None,
            )],
            revocations: vec![],
        };
        write_local_repo(&dir, &manifest, &index);

        let manager = Arc::new(RepositoryManager::new(RepositoryManagerConfig::default()).unwrap());
        let mut rx = manager.subscribe();

        manager
            .add_repository(RepositoryConfig {
                id: "local-dev".to_string(),
                name: "Local Dev Repo".to_string(),
                description: None,
                url: dir.path().to_string_lossy().to_string(),
                repo_type: RepositoryType::Local,
                enabled: true,
                priority: 10,
                auth: None,
                trust_policy: TrustPolicy::AllowUnverified,
                trusted_keys: HashMap::new(),
            })
            .await
            .unwrap();

        let sync = manager.sync_repository("local-dev").await.unwrap();
        assert_eq!(sync.status, SyncStatus::Updated);
        assert_eq!(sync.extension_count, 1);
        assert!(!sync.expired);

        let ev1 = rx.recv().await.unwrap();
        let ev2 = rx.recv().await.unwrap();
        assert!(matches!(ev1, RepositoryEvent::SyncStarted { .. }));
        assert!(matches!(ev2, RepositoryEvent::SyncCompleted { .. }));

        let discovery = ExtensionDiscovery::new(manager.clone());
        let results = discovery.search("manga", &SearchOptions::default()).await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "com.example.manga");
        assert_eq!(results[0].repository_id, "local-dev");

        let details = discovery.get_details("com.example.manga", None).await.unwrap();
        assert_eq!(details.latest_version, "1.2.0");

        let versions = discovery.get_versions("com.example.manga", None).await.unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].version, "1.2.0");

        let categories = discovery.get_categories().await.unwrap();
        assert_eq!(categories.len(), 1);
        assert_eq!(categories[0].id, "manga");
        assert_eq!(categories[0].count, 1);
    }

    #[tokio::test]
    async fn multi_repository_priority_and_conflict_resolution() {
        let dir_verified = TempDir::new().unwrap();
        let dir_unverified = TempDir::new().unwrap();

        let signing_key = SigningKey::from_bytes(&[7u8; 32]);
        let verifying_key_b64 = BASE64.encode(signing_key.verifying_key().to_bytes());

        let mut manifest_verified = make_manifest("official", "Official", Some("2099-01-01T00:00:00Z"));
        sign_manifest(&mut manifest_verified, "official-key-1", &signing_key).unwrap();

        // Official has 1.0.0 (verified), community has 2.0.0 (unverified, higher priority number).
        // Per ADR-008 Section 11: Trust & signature validity take precedence over higher version/priority.
        let index_verified = RegistryIndex {
            schema_version: "1.0".to_string(),
            extensions: vec![make_ext("com.shared.ext", "Shared Ext", "1.0.0", vec![], None)],
            revocations: vec![],
        };
        let manifest_unverified = make_manifest("community", "Community", Some("2099-01-01T00:00:00Z"));
        let index_unverified = RegistryIndex {
            schema_version: "1.0".to_string(),
            extensions: vec![make_ext("com.shared.ext", "Shared Ext", "2.0.0", vec![], None)],
            revocations: vec![],
        };

        write_local_repo(&dir_verified, &manifest_verified, &index_verified);
        write_local_repo(&dir_unverified, &manifest_unverified, &index_unverified);

        let manager = Arc::new(RepositoryManager::new(RepositoryManagerConfig::default()).unwrap());
        let mut keys = HashMap::new();
        keys.insert("official-key-1".to_string(), verifying_key_b64);

        manager
            .add_repository(RepositoryConfig {
                id: "official".to_string(),
                name: "Official".to_string(),
                description: None,
                url: dir_verified.path().to_string_lossy().to_string(),
                repo_type: RepositoryType::Local,
                enabled: true,
                priority: 50,
                auth: None,
                trust_policy: TrustPolicy::RequireVerified,
                trusted_keys: keys,
            })
            .await
            .unwrap();

        manager
            .add_repository(RepositoryConfig {
                id: "community".to_string(),
                name: "Community".to_string(),
                description: None,
                url: dir_unverified.path().to_string_lossy().to_string(),
                repo_type: RepositoryType::Local,
                enabled: true,
                priority: 100,
                auth: None,
                trust_policy: TrustPolicy::AllowUnverified,
                trusted_keys: HashMap::new(),
            })
            .await
            .unwrap();

        manager.sync_all().await;

        let discovery = ExtensionDiscovery::new(manager);
        let listings = discovery.search("shared", &SearchOptions::default()).await.unwrap();
        assert_eq!(listings.len(), 1);
        assert_eq!(listings[0].repository_id, "official");
        assert_eq!(listings[0].latest_version, "1.0.0");
        assert!(listings[0].signature_verified);
        assert_eq!(listings[0].conflicts, vec!["community".to_string()]);

        // Explicit repository selection overrides conflict resolution.
        let explicit = discovery
            .search(
                "shared",
                &SearchOptions {
                    repository_id: Some("community".to_string()),
                    include_unverified: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(explicit[0].repository_id, "community");
        assert_eq!(explicit[0].latest_version, "2.0.0");
    }

    #[tokio::test]
    async fn semver_dependency_resolution_and_circular_detection() {
        let dir = TempDir::new().unwrap();
        let manifest = make_manifest("deps", "Deps Repo", None);
        let index = RegistryIndex {
            schema_version: "1.0".to_string(),
            extensions: vec![
                make_ext(
                    "app.root",
                    "Root App",
                    "1.0.0",
                    vec![
                        DependencySpec {
                            id: "lib.core".to_string(),
                            version: "^1.0.0".to_string(),
                            optional: false,
                        },
                        DependencySpec {
                            id: "lib.missing_opt".to_string(),
                            version: "^1.0.0".to_string(),
                            optional: true,
                        },
                    ],
                    None,
                ),
                make_ext("lib.core", "Core Lib", "1.4.2", vec![], None),
                make_ext(
                    "cycle.a",
                    "Cycle A",
                    "1.0.0",
                    vec![DependencySpec {
                        id: "cycle.b".to_string(),
                        version: "^1.0.0".to_string(),
                        optional: false,
                    }],
                    None,
                ),
                make_ext(
                    "cycle.b",
                    "Cycle B",
                    "1.0.0",
                    vec![DependencySpec {
                        id: "cycle.a".to_string(),
                        version: "^1.0.0".to_string(),
                        optional: false,
                    }],
                    None,
                ),
            ],
            revocations: vec![],
        };
        write_local_repo(&dir, &manifest, &index);

        let manager = RepositoryManager::new(RepositoryManagerConfig::default()).unwrap();
        manager
            .add_repository(RepositoryConfig {
                id: "deps".to_string(),
                name: "Deps Repo".to_string(),
                description: None,
                url: dir.path().to_string_lossy().to_string(),
                repo_type: RepositoryType::Local,
                enabled: true,
                priority: 10,
                auth: None,
                trust_policy: TrustPolicy::AllowUnverified,
                trusted_keys: HashMap::new(),
            })
            .await
            .unwrap();
        manager.sync_repository("deps").await.unwrap();

        let snapshots = manager.synced_snapshots().await;
        let resolver = DependencyResolver::new(&snapshots, Some("1.0.0"), false);

        let plan = resolver.resolve("app.root", "^1.0.0").unwrap();
        assert_eq!(plan.install_order.len(), 2);
        // Dependency comes before root.
        assert_eq!(plan.install_order[0].extension_id, "lib.core");
        assert_eq!(plan.install_order[1].extension_id, "app.root");
        assert_eq!(plan.warnings.len(), 1);

        let cycle_err = resolver.resolve("cycle.a", "^1.0.0").unwrap_err();
        assert!(matches!(cycle_err, RepositoryError::CircularDependency(_)));
    }

    #[tokio::test]
    async fn revocation_blocks_installation() {
        let dir = TempDir::new().unwrap();
        let manifest = make_manifest("sec", "Security Repo", None);
        let index = RegistryIndex {
            schema_version: "1.0".to_string(),
            extensions: vec![make_ext("com.bad.ext", "Bad Ext", "1.0.0", vec![], None)],
            revocations: vec![RevocationEntry {
                extension_id: "com.bad.ext".to_string(),
                version: Some("1.0.0".to_string()),
                reason: "Critical vulnerability".to_string(),
                severity: RevocationSeverity::Critical,
                recommended_version: Some("1.0.1".to_string()),
            }],
        };
        write_local_repo(&dir, &manifest, &index);

        let manager = RepositoryManager::new(RepositoryManagerConfig::default()).unwrap();
        manager
            .add_repository(RepositoryConfig {
                id: "sec".to_string(),
                name: "Security Repo".to_string(),
                description: None,
                url: dir.path().to_string_lossy().to_string(),
                repo_type: RepositoryType::Local,
                enabled: true,
                priority: 10,
                auth: None,
                trust_policy: TrustPolicy::AllowUnverified,
                trusted_keys: HashMap::new(),
            })
            .await
            .unwrap();
        manager.sync_repository("sec").await.unwrap();

        let snapshots = manager.synced_snapshots().await;
        let resolver = DependencyResolver::new(&snapshots, None, false);
        let err = resolver.resolve("com.bad.ext", "*").unwrap_err();
        assert!(matches!(err, RepositoryError::Revoked { .. }));
    }

    #[tokio::test]
    async fn ed25519_tamper_detection_and_offline_http_cache_fallback() {
        let signing_key = SigningKey::from_bytes(&[42u8; 32]);
        let verifying_key_b64 = BASE64.encode(signing_key.verifying_key().to_bytes());

        let mut manifest = make_manifest("remote-repo", "Remote Repo", Some("2099-01-01T00:00:00Z"));
        sign_manifest(&mut manifest, "key-1", &signing_key).unwrap();

        // Tampering with manifest must fail signature verification.
        let mut tampered = manifest.clone();
        tampered.repository.name = "Tampered Name".to_string();
        let mut key_map = HashMap::new();
        key_map.insert("key-1".to_string(), signing_key.verifying_key().to_bytes());
        assert!(matches!(
            verify_manifest_signatures(&tampered, &key_map, TrustPolicy::RequireVerified),
            Err(RepositoryError::SignatureVerification(_))
        ));

        let index = RegistryIndex {
            schema_version: "1.0".to_string(),
            extensions: vec![make_ext("com.remote.ext", "Remote Ext", "1.0.0", vec![], None)],
            revocations: vec![],
        };
        let manifest_json = serde_json::to_string(&manifest).unwrap();
        let index_json = serde_json::to_string(&index).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // 1. Serve repository.json (200 OK with ETag)
            // 2. Serve index.json (200 OK)
            // 3. Serve repository.json (304 Not Modified on If-None-Match)
            // Then drop listener so next sync fails and triggers offline cache fallback.
            for step in 0..3 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = socket.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);

                let resp = match step {
                    0 => format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        manifest_json.len(),
                        manifest_json
                    ),
                    1 => format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        index_json.len(),
                        index_json
                    ),
                    _ => {
                        assert!(req.contains("if-none-match: \"v1\"") || req.contains("If-None-Match: \"v1\""));
                        "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n".to_string()
                    }
                };
                socket.write_all(resp.as_bytes()).await.unwrap();
            }
        });

        let manager = RepositoryManager::new(RepositoryManagerConfig {
            allow_insecure_http: true,
            max_retries: 0,
            ..Default::default()
        })
        .unwrap();

        let mut trusted_keys = HashMap::new();
        trusted_keys.insert("key-1".to_string(), verifying_key_b64);

        manager
            .add_repository(RepositoryConfig {
                id: "remote-repo".to_string(),
                name: "Remote Repo".to_string(),
                description: None,
                url: format!("http://{addr}/repository.json"),
                repo_type: RepositoryType::Remote,
                enabled: true,
                priority: 100,
                auth: None,
                trust_policy: TrustPolicy::RequireVerified,
                trusted_keys,
            })
            .await
            .unwrap();

        // 1st sync: 200 OK
        let s1 = manager.sync_repository("remote-repo").await.unwrap();
        assert_eq!(s1.status, SyncStatus::Updated);
        assert!(s1.signature_verified);
        assert_eq!(s1.trust_level, TrustLevel::Verified);

        // 2nd sync: 304 Not Modified
        let s2 = manager.sync_repository("remote-repo").await.unwrap();
        assert_eq!(s2.status, SyncStatus::NotModified);

        server.await.unwrap();

        // 3rd sync: Server offline -> CachedFallback preserves last valid metadata
        let s3 = manager.sync_repository("remote-repo").await.unwrap();
        assert_eq!(s3.status, SyncStatus::CachedFallback);
        assert_eq!(s3.extension_count, 1);
        assert!(s3.warning.is_some());
    }

    #[tokio::test]
    async fn sync_external_index_stores_unverified_metadata_and_emits_event() {
        let manager = Arc::new(RepositoryManager::new(RepositoryManagerConfig::default()).unwrap());
        let mut rx = manager.subscribe();

        manager
            .add_repository(RepositoryConfig {
                id: "ext-repo".to_string(),
                name: "External Repo".to_string(),
                description: None,
                url: "https://example.com/plugins.min.json".to_string(),
                repo_type: RepositoryType::Remote,
                enabled: true,
                priority: 10,
                auth: None,
                trust_policy: TrustPolicy::AllowUnverified,
                trusted_keys: HashMap::new(),
            })
            .await
            .unwrap();

        let manifest = make_manifest("ext-repo", "External Repo", None);
        let index = RegistryIndex {
            schema_version: "1.0".to_string(),
            extensions: vec![make_ext("ext.lnreader.sample", "Sample Novel", "1.0.0", vec![], None)],
            revocations: Vec::new(),
        };

        let result = manager
            .sync_external_index("ext-repo", manifest, index)
            .await
            .unwrap();
        assert_eq!(result.status, SyncStatus::Updated);
        assert_eq!(result.trust_level, TrustLevel::Unverified);
        assert!(!result.signature_verified);
        assert!(!result.expired);
        assert_eq!(result.extension_count, 1);
        assert!(result.synced_at.is_some());

        let state = manager.get_repository("ext-repo").await.unwrap();
        assert_eq!(state.trust_level, TrustLevel::Unverified);
        assert!(!state.signature_verified);
        assert!(state.has_cached_metadata);

        let event = rx.recv().await.unwrap();
        assert_eq!(
            event,
            RepositoryEvent::SyncCompleted {
                repository_id: "ext-repo".to_string()
            }
        );

        let discovery = ExtensionDiscovery::new(manager);
        let found = discovery.search("Sample", &SearchOptions::default()).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "ext.lnreader.sample");
    }
}
