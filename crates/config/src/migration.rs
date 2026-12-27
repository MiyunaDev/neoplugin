//! Transactional Configuration Migration Manager (ADR-019 Section 11).

use crate::error::ConfigError;
use crate::schema::ConfigurationRegistry;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// A single version-to-version migration step controlled by Core.
pub trait ConfigMigration: Send + Sync {
    fn namespace(&self) -> &str;
    fn from_version(&self) -> u32;
    fn to_version(&self) -> u32;
    fn migrate(&self, data: Map<String, Value>) -> Result<Map<String, Value>, ConfigError>;
}

/// Stored configuration record used during transactional migration.
#[derive(Debug, Clone)]
pub struct MigratableConfig {
    pub namespace: String,
    pub schema_version: u32,
    pub data: Map<String, Value>,
}

/// Manages schema version upgrades with backup -> migrate -> validate -> commit/rollback.
pub struct ConfigurationMigrationManager {
    registry: Arc<ConfigurationRegistry>,
    migrations: RwLock<HashMap<(String, u32), Arc<dyn ConfigMigration>>>,
}

impl ConfigurationMigrationManager {
    pub fn new(registry: Arc<ConfigurationRegistry>) -> Self {
        Self {
            registry,
            migrations: RwLock::new(HashMap::new()),
        }
    }

    pub fn register_migration(&self, migration: Arc<dyn ConfigMigration>) -> Result<(), ConfigError> {
        if migration.to_version() <= migration.from_version() {
            return Err(ConfigError::migration_failed(
                "Target migration version must be greater than source version",
            ));
        }
        self.migrations
            .write()
            .expect("migrations lock poisoned")
            .insert(
                (migration.namespace().to_string(), migration.from_version()),
                migration,
            );
        Ok(())
    }

    /// Runs a transactional migration from `current.schema_version` to `target_version`.
    ///
    /// Lifecycle:
    /// 1. Check schema version (no-op if already at `target_version`).
    /// 2. Create backup of `current`.
    /// 3. Execute registered migration steps sequentially.
    /// 4. Validate resulting data against target schema in `ConfigurationRegistry`.
    /// 5. Commit on success, or rollback to backup and return `CONFIG_MIGRATION_FAILED` on any failure.
    pub fn migrate_transactional(
        &self,
        current: &mut MigratableConfig,
        target_version: u32,
    ) -> Result<bool, ConfigError> {
        if current.schema_version == target_version {
            return Ok(false);
        }
        if current.schema_version > target_version {
            return Err(ConfigError::migration_failed(format!(
                "Downgrade from v{} to v{} is not supported",
                current.schema_version, target_version
            )));
        }

        // Step 1: Create backup before mutating.
        let backup = current.clone();

        // Step 2: Run migration chain.
        let mut working_version = current.schema_version;
        let mut working_data = current.data.clone();

        while working_version < target_version {
            let step = {
                let guard = self.migrations.read().expect("migrations lock poisoned");
                guard
                    .get(&(current.namespace.clone(), working_version))
                    .cloned()
            };

            let Some(step) = step else {
                *current = backup;
                return Err(ConfigError::migration_failed(format!(
                    "No registered migration path from v{working_version} for namespace '{}'",
                    current.namespace
                )));
            };

            if step.to_version() > target_version {
                *current = backup;
                return Err(ConfigError::migration_failed(format!(
                    "Migration step v{}->v{} overshoots target v{}",
                    step.from_version(),
                    step.to_version(),
                    target_version
                )));
            }

            match step.migrate(working_data) {
                Ok(next_data) => {
                    working_data = next_data;
                    working_version = step.to_version();
                }
                Err(err) => {
                    *current = backup;
                    return Err(ConfigError::migration_failed(format!(
                        "Migration step failed at v{working_version}: {}",
                        err.message
                    )));
                }
            }
        }

        // Step 3: Validate result against target schema.
        let target_schema = self
            .registry
            .get(&current.namespace, target_version)
            .ok_or_else(|| {
                *current = backup.clone();
                ConfigError::migration_failed(format!(
                    "Target schema v{target_version} for '{}' not found in registry",
                    current.namespace
                ))
            })?;

        if let Err(validation_err) = target_schema.validate(&working_data) {
            *current = backup;
            return Err(ConfigError::migration_failed(format!(
                "Post-migration validation failed: {}",
                validation_err.message
            )));
        }

        // Step 4: Commit.
        current.schema_version = target_version;
        current.data = working_data;
        Ok(true)
    }
}
