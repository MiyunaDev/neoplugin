//! Host Configuration API (`host.configuration`) per ADR-006 §10.5.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};
use uee_broker::CapabilityProvider;
use uee_core::UeeError;
use uee_permissions::PermissionGrant;

const REDACTED_VALUE: &str = "[REDACTED]";

/// Supported UI/validation field types for extension configuration (ADR-006 §10.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigurationFieldType {
    String,
    Number,
    Boolean,
    Select,
    Password,
}

/// Option entry for `ConfigurationFieldType::Select`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigurationOption {
    pub label: String,
    pub value: String,
}

/// Declarative configuration field schema (ADR-006 §10.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigurationField {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub field_type: ConfigurationFieldType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<ConfigurationOption>>,
}

/// Optional host callback invoked whenever a source instance's configuration is updated.
pub type ConfigurationChangeCallback =
    Arc<dyn Fn(&str, &str, &HashMap<String, Value>) + Send + Sync>;

/// Thread-safe, per-`(plugin_id, source_instance_id)` configuration store with password redaction.
#[derive(Default)]
pub struct ConfigurationProvider {
    schemas: RwLock<HashMap<String, Vec<ConfigurationField>>>,
    values: RwLock<HashMap<(String, String), HashMap<String, Value>>>,
    on_change: RwLock<Option<ConfigurationChangeCallback>>,
}

impl ConfigurationProvider {
    /// Creates an empty `ConfigurationProvider`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Attaches a callback invoked on `update_configuration` (receives redacted values).
    pub fn with_on_change(self, callback: ConfigurationChangeCallback) -> Self {
        *self.on_change.write().expect("config callback lock poisoned") = Some(callback);
        self
    }

    /// Registers or replaces the configuration schema for `plugin_id`.
    pub fn register_schema(&self, plugin_id: &str, fields: Vec<ConfigurationField>) {
        self.schemas
            .write()
            .expect("config schema lock poisoned")
            .insert(plugin_id.to_string(), fields);
    }

    /// Returns the configuration schema for `plugin_id`.
    pub fn get_configuration_schema(&self, plugin_id: &str) -> Vec<ConfigurationField> {
        self.schemas
            .read()
            .expect("config schema lock poisoned")
            .get(plugin_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Returns the effective configuration for `(plugin_id, source_instance_id)`,
    /// merging schema `defaultValue` entries with stored overrides.
    pub fn get_configuration(
        &self,
        plugin_id: &str,
        source_instance_id: &str,
    ) -> HashMap<String, Value> {
        let mut merged = HashMap::new();
        if let Some(fields) = self
            .schemas
            .read()
            .expect("config schema lock poisoned")
            .get(plugin_id)
        {
            for field in fields {
                if let Some(default_val) = &field.default_value {
                    merged.insert(field.id.clone(), default_val.clone());
                }
            }
        }

        if let Some(stored) = self
            .values
            .read()
            .expect("config values lock poisoned")
            .get(&(plugin_id.to_string(), source_instance_id.to_string()))
        {
            for (k, v) in stored {
                merged.insert(k.clone(), v.clone());
            }
        }

        merged
    }

    /// Updates configuration values for `(plugin_id, source_instance_id)`.
    pub fn update_configuration(
        &self,
        plugin_id: &str,
        source_instance_id: &str,
        updates: HashMap<String, Value>,
    ) -> Result<(), UeeError> {
        {
            let mut guard = self.values.write().expect("config values lock poisoned");
            let entry = guard
                .entry((plugin_id.to_string(), source_instance_id.to_string()))
                .or_default();
            for (k, v) in updates {
                entry.insert(k, v);
            }
        }

        if let Some(cb) = self
            .on_change
            .read()
            .expect("config callback lock poisoned")
            .as_ref()
        {
            let redacted = self.get_redacted_configuration(plugin_id, source_instance_id);
            cb(plugin_id, source_instance_id, &redacted);
        }

        Ok(())
    }

    /// Returns a copy of the configuration safe for logging, with all `password` fields
    /// (and sensitive key names) replaced by `"[REDACTED]"`.
    pub fn get_redacted_configuration(
        &self,
        plugin_id: &str,
        source_instance_id: &str,
    ) -> HashMap<String, Value> {
        let password_ids: HashSet<String> = self
            .schemas
            .read()
            .expect("config schema lock poisoned")
            .get(plugin_id)
            .map(|fields| {
                fields
                    .iter()
                    .filter(|f| f.field_type == ConfigurationFieldType::Password)
                    .map(|f| f.id.clone())
                    .collect()
            })
            .unwrap_or_default();

        self.get_configuration(plugin_id, source_instance_id)
            .into_iter()
            .map(|(k, v)| {
                let lower = k.to_ascii_lowercase();
                let is_sensitive = password_ids.contains(&k)
                    || lower.contains("password")
                    || lower.contains("secret")
                    || lower.contains("token");
                if is_sensitive {
                    (k, Value::String(REDACTED_VALUE.to_string()))
                } else {
                    (k, v)
                }
            })
            .collect()
    }
}

#[async_trait]
impl CapabilityProvider for ConfigurationProvider {
    fn capability_id(&self) -> &str {
        "host.configuration"
    }

    fn supported_operations(&self) -> Vec<String> {
        vec![
            "getConfigurationSchema".into(),
            "getConfiguration".into(),
            "updateConfiguration".into(),
        ]
    }

    async fn invoke(
        &self,
        plugin_id: &str,
        operation: &str,
        args: Value,
        _grant: &PermissionGrant,
    ) -> Result<Value, UeeError> {
        let instance_id = args
            .get("sourceInstanceId")
            .and_then(|v| v.as_str())
            .unwrap_or("default");

        match operation {
            "getConfigurationSchema" => {
                let schema = self.get_configuration_schema(plugin_id);
                serde_json::to_value(schema)
                    .map_err(|e| UeeError::Internal(format!("Schema serialization error: {e}")))
            }
            "getConfiguration" => {
                let cfg = self.get_configuration(plugin_id, instance_id);
                serde_json::to_value(cfg)
                    .map_err(|e| UeeError::Internal(format!("Config serialization error: {e}")))
            }
            "updateConfiguration" => {
                let values_val = args
                    .get("values")
                    .cloned()
                    .ok_or_else(|| UeeError::Validation("Missing 'values' object".into()))?;
                let updates: HashMap<String, Value> = serde_json::from_value(values_val)
                    .map_err(|e| UeeError::Validation(format!("Invalid 'values' map: {e}")))?;
                self.update_configuration(plugin_id, instance_id, updates)?;
                Ok(json!({ "updated": true, "sourceInstanceId": instance_id }))
            }
            other => Err(UeeError::Validation(format!(
                "Unsupported host.configuration operation: '{other}'"
            ))),
        }
    }
}
