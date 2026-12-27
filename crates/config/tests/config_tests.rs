use serde_json::{json, Map, Value};
use std::sync::Arc;
use uee_config::{
    ConfigError, ConfigErrorCode, ConfigMigration, ConfigSchema, ConfigScope,
    ConfigurationManager, ConfigurationMigrationManager, ConfigurationProfile,
    ConfigurationRegistry, ConfigurationWatcher, ConflictStrategy, FieldPolicy,
    InMemorySecretVault, MergeStrategy, MigratableConfig, ReloadStrategy, ResolutionContext,
    SecretEntry, SecretReferenceManager, SecretVaultProvider,
};

fn build_test_manager() -> (Arc<ConfigurationRegistry>, Arc<ConfigurationWatcher>, ConfigurationManager) {
    let registry = Arc::new(ConfigurationRegistry::new());
    let watcher = Arc::new(ConfigurationWatcher::default());
    let schema = ConfigSchema::new(
        "ext.anime",
        1,
        json!({
            "type": "object",
            "properties": {
                "language": { "type": "string", "enum": ["en", "id", "ja"], "default": "en" },
                "baseUrl": { "type": "string", "format": "uri", "default": "https://example.com" },
                "pageLimit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
                "headers": { "type": "object" },
                "tags": { "type": "array", "items": { "type": "string" } },
                "mirrors": { "type": "array", "items": { "type": "string" } },
                "pinnedEndpoint": { "type": "string" },
                "apiKeyRef": { "type": "string" },
                "tlsVerification": { "type": "boolean", "default": true }
            },
            "required": ["language", "baseUrl"],
            "additionalProperties": false
        }),
    )
    .unwrap()
    .with_field_policy(
        "headers",
        FieldPolicy {
            merge_strategy: MergeStrategy::DeepMerge,
            ..Default::default()
        },
    )
    .with_field_policy(
        "tags",
        FieldPolicy {
            merge_strategy: MergeStrategy::Append,
            ..Default::default()
        },
    )
    .with_field_policy(
        "mirrors",
        FieldPolicy {
            merge_strategy: MergeStrategy::SetUnion,
            ..Default::default()
        },
    )
    .with_field_policy(
        "pinnedEndpoint",
        FieldPolicy {
            merge_strategy: MergeStrategy::Immutable,
            reload_strategy: ReloadStrategy::Immutable,
            security_locked: true,
        },
    )
    .with_field_policy(
        "pageLimit",
        FieldPolicy {
            merge_strategy: MergeStrategy::Replace,
            reload_strategy: ReloadStrategy::NextRequest,
            security_locked: false,
        },
    );

    registry.register(schema).unwrap();
    let manager = ConfigurationManager::new(registry.clone(), watcher.clone());
    (registry, watcher, manager)
}

#[test]
fn hierarchical_8_scope_precedence_and_merge_strategies() {
    let (_reg, _watch, mgr) = build_test_manager();

    mgr.update(
        ConfigScope::EngineDefault,
        "default",
        "ext.anime",
        serde_json::from_value(json!({
            "language": "en",
            "tlsVerification": true,
            "headers": { "User-Agent": "UEE/1.0", "Accept": "application/json" },
            "tags": ["base"],
            "mirrors": ["m1", "m2"]
        }))
        .unwrap(),
        None,
    )
    .unwrap();

    mgr.set(
        ConfigScope::HostApplication,
        "desktop",
        "ext.anime",
        "language",
        json!("id"),
        None,
    )
    .unwrap();

    mgr.set(
        ConfigScope::Source,
        "src-1",
        "ext.anime",
        "language",
        json!("ja"),
        None,
    )
    .unwrap();

    mgr.update(
        ConfigScope::Account,
        "acc-1",
        "ext.anime",
        serde_json::from_value(json!({
            "language": "id",
            "tlsVerification": false, // Child cannot weaken security_protected key!
            "headers": { "Accept": "text/html", "X-Custom": "1" },
            "tags": ["acc"],
            "mirrors": ["m2", "m3"]
        }))
        .unwrap(),
        None,
    )
    .unwrap();

    let ctx = ResolutionContext {
        namespace: "ext.anime".into(),
        host_id: Some("desktop".into()),
        source_id: Some("src-1".into()),
        account_id: Some("acc-1".into()),
        ..Default::default()
    };

    let effective = mgr.get_effective(&ctx);
    assert_eq!(effective["language"], "id");
    assert_eq!(effective["tlsVerification"], true); // Protected!
    assert_eq!(effective["headers"]["User-Agent"], "UEE/1.0");
    assert_eq!(effective["headers"]["Accept"], "text/html");
    assert_eq!(effective["headers"]["X-Custom"], "1");
    assert_eq!(effective["tags"], json!(["base", "acc"]));
    assert_eq!(effective["mirrors"], json!(["m1", "m2", "m3"]));

    // Session overrides Account.
    mgr.set(
        ConfigScope::Session,
        "sess-1",
        "ext.anime",
        "language",
        json!("en"),
        None,
    )
    .unwrap();
    let ctx_sess = ResolutionContext {
        session_id: Some("sess-1".into()),
        ..ctx
    };
    let effective_sess = mgr.get_effective(&ctx_sess);
    assert_eq!(effective_sess["language"], "en");
}

#[test]
fn atomic_updates_optimistic_concurrency_and_immutability() {
    let (_reg, watcher, mgr) = build_test_manager();
    let mut rx = watcher.subscribe();

    let res = mgr
        .update(
            ConfigScope::Extension,
            "ext.anime",
            "ext.anime",
            serde_json::from_value(json!({
                "language": "en",
                "baseUrl": "https://api.example.com",
                "pinnedEndpoint": "https://pinned.example.com",
                "pageLimit": 25
            }))
            .unwrap(),
            None,
        )
        .unwrap();
    assert_eq!(res.revision, 1);
    assert_eq!(res.reload_strategy, ReloadStrategy::Immutable);

    let ev = rx.try_recv().unwrap();
    assert_eq!(ev.revision, 1);
    assert_eq!(ev.event_type, "configuration.changed");

    // Atomic batch failure: pageLimit valid, but language invalid -> neither applied.
    let err = mgr
        .update(
            ConfigScope::Extension,
            "ext.anime",
            "ext.anime",
            serde_json::from_value(json!({
                "pageLimit": 50,
                "language": "fr"
            }))
            .unwrap(),
            Some(1),
        )
        .unwrap_err();
    assert_eq!(err.code, ConfigErrorCode::ConfigValidationFailed);
    assert_eq!(err.field.as_deref(), Some("language"));
    assert_eq!(
        mgr.get(ConfigScope::Extension, "ext.anime", "ext.anime", Some("pageLimit"))
            .unwrap(),
        25
    );

    // Revision conflict.
    let conflict = mgr
        .set(
            ConfigScope::Extension,
            "ext.anime",
            "ext.anime",
            "pageLimit",
            json!(30),
            Some(99),
        )
        .unwrap_err();
    assert_eq!(conflict.code, ConfigErrorCode::ConfigConflict);

    // Immutable field update rejected.
    let imm = mgr
        .set(
            ConfigScope::Extension,
            "ext.anime",
            "ext.anime",
            "pinnedEndpoint",
            json!("https://evil.example.com"),
            Some(1),
        )
        .unwrap_err();
    assert_eq!(imm.code, ConfigErrorCode::ConfigImmutable);
}

#[tokio::test]
async fn secret_references_never_exposed_in_effective_or_export() {
    let vault = Arc::new(InMemorySecretVault::new());
    vault
        .put_secret(
            "cred_123",
            SecretEntry {
                owner_id: "ext.anime".into(),
                value: "super-secret-api-key".into(),
            },
        )
        .await
        .unwrap();
    let secret_mgr = Arc::new(SecretReferenceManager::new(vault));

    secret_mgr
        .validate_reference("apiKeyRef", "secret://credential/cred_123", "ext.anime")
        .await
        .unwrap();

    // Cross-extension secret access denied.
    let denied = secret_mgr
        .validate_reference("apiKeyRef", "secret://credential/cred_123", "ext.other")
        .await
        .unwrap_err();
    assert_eq!(denied.code, ConfigErrorCode::ConfigPermissionDenied);

    let (_reg, _watch, mgr) = build_test_manager();
    let mgr = mgr.with_secrets(secret_mgr.clone());
    mgr.set(
        ConfigScope::Extension,
        "ext.anime",
        "ext.anime",
        "apiKeyRef",
        json!("secret://credential/cred_123"),
        None,
    )
    .unwrap();

    let eff = mgr.get_effective(&ResolutionContext {
        namespace: "ext.anime".into(),
        extension_id: Some("ext.anime".into()),
        ..Default::default()
    });
    assert_eq!(eff["apiKeyRef"], "secret://credential/cred_123");

    // Export strips secret references by default.
    let exported = mgr.export_config(false);
    assert_eq!(
        exported.records[0].data["apiKeyRef"],
        "[SECRET_REFERENCE_OMITTED]"
    );

    // Snapshot captures point-in-time revision.
    let snap = mgr.snapshot(&ResolutionContext {
        namespace: "ext.anime".into(),
        extension_id: Some("ext.anime".into()),
        ..Default::default()
    });
    assert_eq!(snap.revision, 1);

    // Import into new profile.
    let imported = mgr
        .import_config(
            exported,
            ConflictStrategy::ImportAsNewProfile,
            Some(ConfigurationProfile::Production),
        )
        .unwrap();
    assert_eq!(imported, 1);
}

struct V1ToV2Migration;
impl ConfigMigration for V1ToV2Migration {
    fn namespace(&self) -> &str {
        "ext.anime"
    }
    fn from_version(&self) -> u32 {
        1
    }
    fn to_version(&self) -> u32 {
        2
    }
    fn migrate(&self, mut data: Map<String, Value>) -> Result<Map<String, Value>, ConfigError> {
        if let Some(limit) = data.remove("pageLimit") {
            data.insert("maxItemsPerPage".into(), limit);
        }
        Ok(data)
    }
}

#[test]
fn transactional_migration_commits_or_rolls_back_on_validation_failure() {
    let registry = Arc::new(ConfigurationRegistry::new());
    registry
        .register(
            ConfigSchema::new(
                "ext.anime",
                2,
                json!({
                    "type": "object",
                    "properties": {
                        "maxItemsPerPage": { "type": "integer", "minimum": 1, "maximum": 100 }
                    },
                    "required": ["maxItemsPerPage"]
                }),
            )
            .unwrap(),
        )
        .unwrap();

    let mig_mgr = ConfigurationMigrationManager::new(registry);
    mig_mgr.register_migration(Arc::new(V1ToV2Migration)).unwrap();

    // Valid migration commits.
    let mut cfg = MigratableConfig {
        namespace: "ext.anime".into(),
        schema_version: 1,
        data: serde_json::from_value(json!({ "pageLimit": 40 })).unwrap(),
    };
    assert!(mig_mgr.migrate_transactional(&mut cfg, 2).unwrap());
    assert_eq!(cfg.schema_version, 2);
    assert_eq!(cfg.data["maxItemsPerPage"], 40);

    // Invalid post-migration value rolls back to v1 backup.
    let mut bad_cfg = MigratableConfig {
        namespace: "ext.anime".into(),
        schema_version: 1,
        data: serde_json::from_value(json!({ "pageLimit": 999 })).unwrap(),
    };
    let err = mig_mgr.migrate_transactional(&mut bad_cfg, 2).unwrap_err();
    assert_eq!(err.code, ConfigErrorCode::ConfigMigrationFailed);
    assert_eq!(bad_cfg.schema_version, 1);
    assert_eq!(bad_cfg.data["pageLimit"], 999);
}
