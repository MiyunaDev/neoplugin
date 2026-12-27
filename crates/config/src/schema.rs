//! Configuration Schema Registry and JSON Schema validation (ADR-019 Section 6).

use crate::error::ConfigError;
use crate::watcher::ReloadStrategy;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::RwLock;

/// Merge strategy applied by `ConfigurationResolver` when combining parent and child scopes (ADR-019 Section 5.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MergeStrategy {
    /// Child value replaces parent value.
    #[default]
    Replace,
    /// JSON objects are merged recursively; non-objects replace.
    DeepMerge,
    /// Child array items are appended to parent array.
    Append,
    /// Child array items are unioned with parent array (deduplicated).
    SetUnion,
    /// Child may only override keys already present in parent / allowed set.
    OverrideOnly,
    /// Parent value cannot be overridden by any child scope.
    Immutable,
}

/// Per-field policy metadata attached to a schema.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldPolicy {
    pub merge_strategy: MergeStrategy,
    pub reload_strategy: ReloadStrategy,
    /// Marks security-critical settings (e.g., TLS verification) that child scopes cannot weaken.
    pub security_locked: bool,
}

/// Registered configuration schema for a namespace and schema version.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSchema {
    pub namespace: String,
    pub version: u32,
    pub schema: Value,
    #[serde(default)]
    pub field_policies: HashMap<String, FieldPolicy>,
}

impl ConfigSchema {
    /// Parses and validates a JSON Schema document.
    pub fn new(namespace: impl Into<String>, version: u32, schema: Value) -> Result<Self, ConfigError> {
        let obj = schema
            .as_object()
            .ok_or_else(|| ConfigError::invalid_schema("Schema root must be a JSON object"))?;
        if let Some(ty) = obj.get("type").and_then(|v| v.as_str()) {
            if ty != "object" {
                return Err(ConfigError::invalid_schema(
                    "Root configuration schema type must be 'object'",
                ));
            }
        }
        if let Some(props) = obj.get("properties") {
            if !props.is_object() {
                return Err(ConfigError::invalid_schema(
                    "'properties' in schema must be an object",
                ));
            }
        }
        Ok(Self {
            namespace: namespace.into(),
            version,
            schema,
            field_policies: HashMap::new(),
        })
    }

    pub fn with_field_policy(mut self, field: impl Into<String>, policy: FieldPolicy) -> Self {
        self.field_policies.insert(field.into(), policy);
        self
    }

    pub fn field_policy(&self, field: &str) -> FieldPolicy {
        self.field_policies.get(field).cloned().unwrap_or_default()
    }

    /// Extracts default values declared in `properties.<key>.default`.
    pub fn defaults(&self) -> Map<String, Value> {
        let mut out = Map::new();
        if let Some(props) = self.schema.get("properties").and_then(|v| v.as_object()) {
            for (k, prop_schema) in props {
                if let Some(def) = prop_schema.get("default") {
                    out.insert(k.clone(), def.clone());
                }
            }
        }
        out
    }

    /// Validates a configuration object against this JSON Schema.
    ///
    /// Never includes secret values in error messages.
    pub fn validate(&self, data: &Map<String, Value>) -> Result<(), ConfigError> {
        let root_obj = self
            .schema
            .as_object()
            .ok_or_else(|| ConfigError::invalid_schema("Schema root must be an object"))?;

        // Required fields.
        if let Some(required) = root_obj.get("required").and_then(|v| v.as_array()) {
            for req in required {
                if let Some(field_name) = req.as_str() {
                    if !data.contains_key(field_name) {
                        return Err(ConfigError::validation_failed(
                            field_name,
                            format!("Missing required configuration field '{field_name}'"),
                        ));
                    }
                }
            }
        }

        let props = root_obj.get("properties").and_then(|v| v.as_object());
        let additional_allowed = root_obj
            .get("additionalProperties")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        for (key, value) in data {
            if let Some(prop_map) = props {
                if let Some(prop_schema) = prop_map.get(key) {
                    validate_value(key, value, prop_schema)?;
                } else if !additional_allowed {
                    return Err(ConfigError::validation_failed(
                        key,
                        format!("Unknown configuration field '{key}' is not allowed"),
                    ));
                }
            }
        }

        Ok(())
    }

    /// Validates a single field update against its property schema (if declared).
    pub fn validate_field(&self, key: &str, value: &Value) -> Result<(), ConfigError> {
        let root_obj = self
            .schema
            .as_object()
            .ok_or_else(|| ConfigError::invalid_schema("Schema root must be an object"))?;
        let props = root_obj.get("properties").and_then(|v| v.as_object());
        let additional_allowed = root_obj
            .get("additionalProperties")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);

        if let Some(prop_map) = props {
            if let Some(prop_schema) = prop_map.get(key) {
                validate_value(key, value, prop_schema)?;
            } else if !additional_allowed {
                return Err(ConfigError::validation_failed(
                    key,
                    format!("Unknown configuration field '{key}' is not allowed"),
                ));
            }
        }
        Ok(())
    }
}

fn validate_value(field: &str, value: &Value, schema: &Value) -> Result<(), ConfigError> {
    let Some(schema_obj) = schema.as_object() else {
        return Ok(());
    };

    if let Some(expected_type) = schema_obj.get("type").and_then(|v| v.as_str()) {
        let type_ok = match expected_type {
            "string" => value.is_string(),
            "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
            "number" => value.is_number(),
            "boolean" => value.is_boolean(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            "null" => value.is_null(),
            other => {
                return Err(ConfigError::invalid_schema(format!(
                    "Unsupported schema type '{other}' for field '{field}'"
                )))
            }
        };
        if !type_ok {
            return Err(ConfigError::validation_failed(
                field,
                format!("Field '{field}' must be of type '{expected_type}'"),
            ));
        }
    }

    if let Some(enum_vals) = schema_obj.get("enum").and_then(|v| v.as_array()) {
        if !enum_vals.contains(value) {
            return Err(ConfigError::validation_failed(
                field,
                format!("Field '{field}' value is not in allowed enum set"),
            ));
        }
    }

    if let Some(num) = value.as_f64() {
        if let Some(min) = schema_obj.get("minimum").and_then(|v| v.as_f64()) {
            if num < min {
                return Err(ConfigError::validation_failed(
                    field,
                    format!("Field '{field}' must be >= {min}"),
                ));
            }
        }
        if let Some(max) = schema_obj.get("maximum").and_then(|v| v.as_f64()) {
            if num > max {
                return Err(ConfigError::validation_failed(
                    field,
                    format!("Field '{field}' must be <= {max}"),
                ));
            }
        }
    }

    if let Some(s) = value.as_str() {
        if let Some(min_len) = schema_obj.get("minLength").and_then(|v| v.as_u64()) {
            if (s.chars().count() as u64) < min_len {
                return Err(ConfigError::validation_failed(
                    field,
                    format!("Field '{field}' length must be >= {min_len}"),
                ));
            }
        }
        if let Some(max_len) = schema_obj.get("maxLength").and_then(|v| v.as_u64()) {
            if (s.chars().count() as u64) > max_len {
                return Err(ConfigError::validation_failed(
                    field,
                    format!("Field '{field}' length must be <= {max_len}"),
                ));
            }
        }
        if let Some(format) = schema_obj.get("format").and_then(|v| v.as_str()) {
            if format == "uri" && !(s.starts_with("http://") || s.starts_with("https://")) {
                return Err(ConfigError::validation_failed(
                    field,
                    format!("Field '{field}' must be a valid http/https URI"),
                ));
            }
        }
    }

    if let Some(arr) = value.as_array() {
        if let Some(item_schema) = schema_obj.get("items") {
            for (idx, item) in arr.iter().enumerate() {
                validate_value(&format!("{field}[{idx}]"), item, item_schema)?;
            }
        }
    }

    if let Some(obj) = value.as_object() {
        if let Some(nested_props) = schema_obj.get("properties").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Some(nested_schema) = nested_props.get(k) {
                    validate_value(&format!("{field}.{k}"), v, nested_schema)?;
                }
            }
        }
    }

    Ok(())
}

/// Registry storing configuration schemas by `(namespace, version)` and tracking latest versions.
#[derive(Debug, Default)]
pub struct ConfigurationRegistry {
    schemas: RwLock<HashMap<(String, u32), ConfigSchema>>,
    latest_versions: RwLock<HashMap<String, u32>>,
}

impl ConfigurationRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, schema: ConfigSchema) -> Result<(), ConfigError> {
        let ns = schema.namespace.clone();
        let ver = schema.version;
        self.schemas
            .write()
            .expect("registry schemas lock poisoned")
            .insert((ns.clone(), ver), schema);
        let mut latest = self
            .latest_versions
            .write()
            .expect("registry latest lock poisoned");
        let entry = latest.entry(ns).or_insert(ver);
        if ver > *entry {
            *entry = ver;
        }
        Ok(())
    }

    pub fn get(&self, namespace: &str, version: u32) -> Option<ConfigSchema> {
        self.schemas
            .read()
            .expect("registry schemas lock poisoned")
            .get(&(namespace.to_string(), version))
            .cloned()
    }

    pub fn get_latest(&self, namespace: &str) -> Option<ConfigSchema> {
        let ver = *self
            .latest_versions
            .read()
            .expect("registry latest lock poisoned")
            .get(namespace)?;
        self.get(namespace, ver)
    }
}
