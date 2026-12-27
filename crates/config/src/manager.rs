//! Centralized Configuration Manager (ADR-019 Sections 7, 9, 12, 13).

use crate::error::ConfigError;
use crate::resolver::{ConfigScope, ConfigurationResolver, ResolutionContext};
use crate::schema::{ConfigSchema, ConfigurationRegistry, MergeStrategy};
use crate::secrets::SecretReferenceManager;
use crate::watcher::{
    ConfigurationChangedEvent, ConfigurationSnapshot, ConfigurationWatcher, ReloadStrategy,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// Named configuration profile (ADR-019 Section 13).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConfigurationProfile {
    #[default]
    Default,
    Development,
    Testing,
    Production,
    Custom(String),
}

/// Conflict resolution strategy during configuration import (ADR-019 Section 12.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictStrategy {
    SkipExisting,
    ReplaceExisting,
    MergeCompatible,
    ImportAsNewProfile,
}

/// Stored configuration record matching ADR-019 Section 9.1.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigRecord {
    pub config_id: String,
    pub scope_type: ConfigScope,
    pub scope_id: String,
    pub namespace: String,
    pub profile: ConfigurationProfile,
    pub schema_version: u32,
    pub revision: u64,
    pub data: Map<String, Value>,
    pub created_at_epoch_secs: u64,
    pub updated_at_epoch_secs: u64,
}

/// Result of an atomic configuration update.
#[derive(Debug, Clone)]
pub struct UpdateResult {
    pub revision: u64,
    pub changed_keys: Vec<String>,
    pub reload_strategy: ReloadStrategy,
}

/// Portable configuration export bundle (secrets omitted by default).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportBundle {
    pub version: u32,
    pub profile: ConfigurationProfile,
    pub records: Vec<ConfigRecord>,
}

type StoreKey = (ConfigScope, String, String, ConfigurationProfile);

/// Centralized hierarchical Configuration Manager.
pub struct ConfigurationManager {
    registry: Arc<ConfigurationRegistry>,
    secrets: Option<Arc<SecretReferenceManager>>,
    watcher: Arc<ConfigurationWatcher>,
    active_profile: RwLock<ConfigurationProfile>,
    records: RwLock<HashMap<StoreKey, ConfigRecord>>,
}

impl ConfigurationManager {
    pub fn new(registry: Arc<ConfigurationRegistry>, watcher: Arc<ConfigurationWatcher>) -> Self {
        Self {
            registry,
            secrets: None,
            watcher,
            active_profile: RwLock::new(ConfigurationProfile::Default),
            records: RwLock::new(HashMap::new()),
        }
    }

    pub fn with_secrets(mut self, secrets: Arc<SecretReferenceManager>) -> Self {
        self.secrets = Some(secrets);
        self
    }

    pub fn registry(&self) -> &Arc<ConfigurationRegistry> {
        &self.registry
    }

    pub fn watcher(&self) -> &Arc<ConfigurationWatcher> {
        &self.watcher
    }

    pub fn active_profile(&self) -> ConfigurationProfile {
        self.active_profile
            .read()
            .expect("profile lock poisoned")
            .clone()
    }

    pub fn switch_profile(&self, profile: ConfigurationProfile) {
        *self.active_profile.write().expect("profile lock poisoned") = profile;
    }

    /// Reads a single key (or full object if `key` is `None`) from a specific scope.
    pub fn get(
        &self,
        scope: ConfigScope,
        scope_id: &str,
        namespace: &str,
        key: Option<&str>,
    ) -> Result<Value, ConfigError> {
        let profile = self.active_profile();
        let guard = self.records.read().expect("config records lock poisoned");
        let rec = guard
            .get(&(scope, scope_id.to_string(), namespace.to_string(), profile))
            .ok_or_else(|| {
                ConfigError::not_found(format!(
                    "No configuration found for scope {:?} ({scope_id}) in '{namespace}'",
                    scope
                ))
            })?;

        let raw = match key {
            Some(k) => rec.data.get(k).cloned().ok_or_else(|| {
                ConfigError::not_found(format!("Configuration key '{k}' not found"))
                    .with_field(k)
            })?,
            None => Value::Object(rec.data.clone()),
        };

        Ok(SecretReferenceManager::sanitize_for_external_view(&raw))
    }

    /// Sets a single configuration key atomically.
    pub fn set(
        &self,
        scope: ConfigScope,
        scope_id: &str,
        namespace: &str,
        key: impl Into<String>,
        value: Value,
        expected_revision: Option<u64>,
    ) -> Result<UpdateResult, ConfigError> {
        let mut batch = Map::new();
        batch.insert(key.into(), value);
        self.update(scope, scope_id, namespace, batch, expected_revision)
    }

    /// Atomically validates and applies a batch of key-value updates.
    ///
    /// On any validation, immutability, or revision conflict error, no partial updates are applied.
    pub fn update(
        &self,
        scope: ConfigScope,
        scope_id: &str,
        namespace: &str,
        values: Map<String, Value>,
        expected_revision: Option<u64>,
    ) -> Result<UpdateResult, ConfigError> {
        let schema = self.registry.get_latest(namespace);
        let profile = self.active_profile();
        let store_key = (
            scope,
            scope_id.to_string(),
            namespace.to_string(),
            profile.clone(),
        );

        let mut guard = self.records.write().expect("config records lock poisoned");
        let existing = guard.get(&store_key).cloned();

        if let Some(exp) = expected_revision {
            let current_rev = existing.as_ref().map(|r| r.revision).unwrap_or(0);
            if current_rev != exp {
                return Err(ConfigError::conflict(format!(
                    "Configuration revision conflict: expected {exp}, found {current_rev}"
                )));
            }
        }

        // Validate every field in the batch before mutating state.
        let mut effective_reload = ReloadStrategy::Immediate;
        let mut changed_keys = Vec::with_capacity(values.len());

        for (k, v) in &values {
            if let Some(s) = &schema {
                s.validate_field(k, v)?;
                let policy = s.field_policy(k);
                if existing.is_some() && policy.reload_strategy == ReloadStrategy::Immutable {
                    return Err(ConfigError::immutable(
                        k,
                        format!("Configuration field '{k}' is immutable while running"),
                    ));
                }
                if policy.merge_strategy == MergeStrategy::Immutable
                    && existing
                        .as_ref()
                        .is_some_and(|rec| rec.data.contains_key(k))
                {
                    return Err(ConfigError::immutable(
                        k,
                        format!("Configuration field '{k}' is immutable"),
                    ));
                }
                effective_reload = max_reload_strategy(effective_reload, policy.reload_strategy);
            }
            changed_keys.push(k.clone());
        }

        let now = epoch_secs();
        let mut merged_data = existing.as_ref().map(|r| r.data.clone()).unwrap_or_default();
        for (k, v) in values {
            merged_data.insert(k, v);
        }

        // If full schema exists and this is an extension/base record, validate required fields.
        if let Some(s) = &schema {
            if scope == ConfigScope::Extension || scope == ConfigScope::EngineDefault {
                let mut with_defaults = s.defaults();
                for (k, v) in &merged_data {
                    with_defaults.insert(k.clone(), v.clone());
                }
                s.validate(&with_defaults)?;
            }
        }

        let new_revision = existing.as_ref().map(|r| r.revision + 1).unwrap_or(1);
        let schema_version = schema.as_ref().map(|s| s.version).unwrap_or(1);
        let record = ConfigRecord {
            config_id: existing
                .as_ref()
                .map(|r| r.config_id.clone())
                .unwrap_or_else(|| Uuid::new_v4().to_string()),
            scope_type: scope,
            scope_id: scope_id.to_string(),
            namespace: namespace.to_string(),
            profile,
            schema_version,
            revision: new_revision,
            data: merged_data,
            created_at_epoch_secs: existing
                .as_ref()
                .map(|r| r.created_at_epoch_secs)
                .unwrap_or(now),
            updated_at_epoch_secs: now,
        };

        guard.insert(store_key, record);
        drop(guard);

        self.watcher.notify(ConfigurationChangedEvent::new(
            scope.as_str(),
            scope_id,
            namespace,
            changed_keys.clone(),
            new_revision,
            effective_reload,
        ));

        Ok(UpdateResult {
            revision: new_revision,
            changed_keys,
            reload_strategy: effective_reload,
        })
    }

    /// Resets a specific key (or entire scope record if `key` is `None`).
    pub fn reset(
        &self,
        scope: ConfigScope,
        scope_id: &str,
        namespace: &str,
        key: Option<&str>,
    ) -> Result<(), ConfigError> {
        let profile = self.active_profile();
        let store_key = (
            scope,
            scope_id.to_string(),
            namespace.to_string(),
            profile,
        );
        let mut guard = self.records.write().expect("config records lock poisoned");
        match key {
            None => {
                guard.remove(&store_key);
                Ok(())
            }
            Some(k) => {
                let rec = guard.get_mut(&store_key).ok_or_else(|| {
                    ConfigError::not_found(format!("No configuration found for '{namespace}'"))
                })?;
                rec.data.remove(k);
                rec.revision += 1;
                rec.updated_at_epoch_secs = epoch_secs();
                Ok(())
            }
        }
    }

    /// Resolves effective configuration across all 8 scopes for `context`.
    ///
    /// Secret references remain opaque (`secret://credential/...`) and are never resolved to plaintext.
    pub fn get_effective(&self, context: &ResolutionContext) -> Map<String, Value> {
        let schema: Option<ConfigSchema> = self.registry.get_latest(&context.namespace);
        let profile = self.active_profile();
        let guard = self.records.read().expect("config records lock poisoned");

        let mut layers = HashMap::new();
        for scope in [
            ConfigScope::EngineDefault,
            ConfigScope::HostApplication,
            ConfigScope::Extension,
            ConfigScope::Source,
            ConfigScope::SourceInstance,
            ConfigScope::Account,
            ConfigScope::Session,
            ConfigScope::Runtime,
        ] {
            let sid = context.scope_id(scope).to_string();
            if let Some(rec) = guard.get(&(scope, sid, context.namespace.clone(), profile.clone())) {
                layers.insert(scope, rec.data.clone());
            }
        }

        ConfigurationResolver::resolve(&layers, schema.as_ref())
    }

    /// Creates an immutable point-in-time `ConfigurationSnapshot` for an execution context.
    pub fn snapshot(&self, context: &ResolutionContext) -> ConfigurationSnapshot {
        let values = self.get_effective(context);
        let profile = self.active_profile();
        let guard = self.records.read().expect("config records lock poisoned");
        let max_rev = guard
            .iter()
            .filter(|((_, _, ns, prof), _)| ns == &context.namespace && prof == &profile)
            .map(|(_, rec)| rec.revision)
            .max()
            .unwrap_or(0);
        ConfigurationSnapshot::new(&context.namespace, max_rev, values)
    }

    /// Exports configurations for the active profile; strips secret references unless `include_secret_refs` is true.
    pub fn export_config(&self, include_secret_refs: bool) -> ExportBundle {
        let profile = self.active_profile();
        let guard = self.records.read().expect("config records lock poisoned");
        let records = guard
            .values()
            .filter(|r| r.profile == profile)
            .cloned()
            .map(|mut r| {
                let sanitized = if include_secret_refs {
                    SecretReferenceManager::sanitize_for_external_view(&Value::Object(r.data))
                } else {
                    SecretReferenceManager::strip_secret_references(&Value::Object(r.data))
                };
                r.data = sanitized.as_object().cloned().unwrap_or_default();
                r
            })
            .collect();

        ExportBundle {
            version: 1,
            profile,
            records,
        }
    }

    /// Imports an `ExportBundle` transactionally using the specified `ConflictStrategy`.
    pub fn import_config(
        &self,
        bundle: ExportBundle,
        strategy: ConflictStrategy,
        target_profile_override: Option<ConfigurationProfile>,
    ) -> Result<usize, ConfigError> {
        let target_profile = match strategy {
            ConflictStrategy::ImportAsNewProfile => target_profile_override.unwrap_or_else(|| {
                ConfigurationProfile::Custom(format!("imported-{}", epoch_secs()))
            }),
            _ => target_profile_override.unwrap_or(bundle.profile),
        };

        // Pre-validate all records against registered schemas before committing any.
        for rec in &bundle.records {
            if let Some(schema) = self.registry.get(&rec.namespace, rec.schema_version) {
                for (k, v) in &rec.data {
                    schema.validate_field(k, v)?;
                }
            }
        }

        let mut guard = self.records.write().expect("config records lock poisoned");
        let mut imported = 0usize;
        for mut rec in bundle.records {
            rec.profile = target_profile.clone();
            let key = (
                rec.scope_type,
                rec.scope_id.clone(),
                rec.namespace.clone(),
                target_profile.clone(),
            );
            match (guard.get(&key).cloned(), strategy) {
                (Some(_), ConflictStrategy::SkipExisting) => continue,
                (Some(mut existing), ConflictStrategy::MergeCompatible) => {
                    for (k, v) in rec.data {
                        existing.data.entry(k).or_insert(v);
                    }
                    existing.revision += 1;
                    existing.updated_at_epoch_secs = epoch_secs();
                    guard.insert(key, existing);
                    imported += 1;
                }
                _ => {
                    rec.revision = guard.get(&key).map(|r| r.revision + 1).unwrap_or(1);
                    rec.updated_at_epoch_secs = epoch_secs();
                    guard.insert(key, rec);
                    imported += 1;
                }
            }
        }

        Ok(imported)
    }
}

fn max_reload_strategy(a: ReloadStrategy, b: ReloadStrategy) -> ReloadStrategy {
    fn rank(s: ReloadStrategy) -> u8 {
        match s {
            ReloadStrategy::Immediate => 0,
            ReloadStrategy::NextRequest => 1,
            ReloadStrategy::Reinitialize => 2,
            ReloadStrategy::RestartRequired => 3,
            ReloadStrategy::Immutable => 4,
        }
    }
    if rank(b) > rank(a) {
        b
    } else {
        a
    }
}

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
