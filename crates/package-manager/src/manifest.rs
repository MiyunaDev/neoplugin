//! ADR-011 Dependency Manifest & Parser.
//!
//! Supports `dependencies.host`, `dependencies.runtime`, `dependencies.libraries`,
//! and `dependencies.optional` with SemVer constraints, `integrity`, `platforms`, and `license`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uee_core::{is_safe_relative_path, UeeError};

/// Classification of a declared dependency per ADR-011 Section 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyCategory {
    Host,
    Runtime,
    Library,
    Optional,
}

/// Runtime requirement block from an extension manifest (ADR-011 Section 7.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeRequirement {
    #[serde(rename = "type")]
    pub runtime_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_constraint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
}

/// Normalized dependency declaration per ADR-011 Section 4.2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyDeclaration {
    pub name: String,
    pub version: String,
    pub category: DependencyCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integrity: Option<String>,
    #[serde(default)]
    pub optional: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

impl DependencyDeclaration {
    /// Returns `true` if this dependency is compatible with `target_platform`.
    /// An empty `platforms` list means platform-independent.
    pub fn supports_platform(&self, target_platform: &str) -> bool {
        if self.platforms.is_empty() {
            return true;
        }
        let target_lower = target_platform.trim().to_ascii_lowercase();
        self.platforms
            .iter()
            .any(|p| p.trim().eq_ignore_ascii_case(&target_lower) || p.trim() == "*")
    }

    /// Checks whether `version` satisfies this dependency's SemVer constraint.
    pub fn matches_version(&self, version: &str) -> Result<bool, UeeError> {
        let ver = semver::Version::parse(version.trim()).map_err(|e| {
            UeeError::Validation(format!(
                "Invalid semantic version '{version}' for dependency '{}': {e}",
                self.name
            ))
        })?;
        let req = parse_semver_req(&self.version, &self.name)?;
        Ok(req.matches(&ver))
    }
}

/// Parsed ADR-011 dependency manifest for an extension.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyManifest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RuntimeRequirement>,
    #[serde(default)]
    pub host: BTreeMap<String, DependencyDeclaration>,
    #[serde(default)]
    pub runtime_deps: BTreeMap<String, DependencyDeclaration>,
    #[serde(default)]
    pub libraries: BTreeMap<String, DependencyDeclaration>,
    #[serde(default)]
    pub optional: BTreeMap<String, DependencyDeclaration>,
}

impl DependencyManifest {
    /// Returns all declared dependencies across all categories in deterministic order.
    pub fn all_dependencies(&self) -> Vec<&DependencyDeclaration> {
        self.host
            .values()
            .chain(self.runtime_deps.values())
            .chain(self.libraries.values())
            .chain(self.optional.values())
            .collect()
    }

    /// Returns all non-optional dependencies (host, runtime, and required libraries).
    pub fn required_dependencies(&self) -> Vec<&DependencyDeclaration> {
        self.host
            .values()
            .chain(self.runtime_deps.values())
            .chain(self.libraries.values())
            .filter(|d| !d.optional)
            .collect()
    }

    /// Returns library and optional dependencies filtered for `target_platform`.
    pub fn platform_libraries(&self, target_platform: &str) -> Vec<&DependencyDeclaration> {
        self.libraries
            .values()
            .chain(self.optional.values())
            .filter(|d| d.supports_platform(target_platform))
            .collect()
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum DependencyEntryInput {
    VersionOnly(String),
    Detailed(DependencyDetailInput),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DependencyDetailInput {
    version: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    integrity: Option<String>,
    #[serde(default)]
    optional: Option<bool>,
    #[serde(default)]
    runtime: Option<String>,
    #[serde(default)]
    platforms: Vec<String>,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    license: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawDependenciesSection {
    #[serde(default)]
    host: BTreeMap<String, DependencyEntryInput>,
    #[serde(default)]
    runtime: BTreeMap<String, DependencyEntryInput>,
    #[serde(default)]
    libraries: BTreeMap<String, DependencyEntryInput>,
    #[serde(default)]
    optional: BTreeMap<String, DependencyEntryInput>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawManifestInput {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    api_version: Option<String>,
    #[serde(default)]
    runtime: Option<RuntimeRequirement>,
    #[serde(default)]
    dependencies: Option<RawDependenciesSection>,
}

/// Parser and validator for ADR-011 dependency manifests.
pub struct DependencyManifestParser;

impl DependencyManifestParser {
    /// Parses a full extension manifest JSON (or a standalone `{ "dependencies": { ... } }` JSON)
    /// into a validated `DependencyManifest`.
    pub fn parse_json(json_str: &str) -> Result<DependencyManifest, UeeError> {
        let raw: RawManifestInput = serde_json::from_str(json_str)
            .map_err(|e| UeeError::Validation(format!("Invalid dependency manifest JSON: {e}")))?;

        if let Some(ref ext_ver) = raw.version {
            semver::Version::parse(ext_ver.trim()).map_err(|e| {
                UeeError::Validation(format!("Invalid extension version '{ext_ver}': {e}"))
            })?;
        }
        if let Some(ref api_ver) = raw.api_version {
            parse_semver_req(api_ver, "apiVersion")?;
        }
        if let Some(ref rt) = raw.runtime {
            if rt.runtime_type.trim().is_empty() {
                return Err(UeeError::Validation(
                    "Manifest runtime.type cannot be empty".into(),
                ));
            }
            if let Some(ref rt_ver) = rt.version {
                parse_semver_req(rt_ver, "runtime.version")?;
            }
            if let Some(ref eng) = rt.engine_constraint {
                parse_semver_req(eng, "runtime.engineConstraint")?;
            }
        }

        let deps = raw.dependencies.unwrap_or_default();

        let host = convert_section(deps.host, DependencyCategory::Host, false)?;
        let runtime_deps = convert_section(deps.runtime, DependencyCategory::Runtime, false)?;
        let libraries = convert_section(deps.libraries, DependencyCategory::Library, false)?;
        let optional = convert_section(deps.optional, DependencyCategory::Optional, true)?;

        Ok(DependencyManifest {
            extension_id: raw.id,
            extension_version: raw.version,
            api_version: raw.api_version,
            runtime: raw.runtime,
            host,
            runtime_deps,
            libraries,
            optional,
        })
    }
}

fn convert_section(
    entries: BTreeMap<String, DependencyEntryInput>,
    category: DependencyCategory,
    default_optional: bool,
) -> Result<BTreeMap<String, DependencyDeclaration>, UeeError> {
    let mut out = BTreeMap::new();
    for (name, entry) in entries {
        validate_dependency_name(&name)?;
        let decl = match entry {
            DependencyEntryInput::VersionOnly(version) => {
                parse_semver_req(&version, &name)?;
                DependencyDeclaration {
                    name: name.clone(),
                    version,
                    category,
                    source: None,
                    integrity: None,
                    optional: default_optional,
                    runtime: None,
                    platforms: Vec::new(),
                    features: Vec::new(),
                    license: None,
                }
            }
            DependencyEntryInput::Detailed(detail) => {
                parse_semver_req(&detail.version, &name)?;
                if let Some(ref integrity) = detail.integrity {
                    validate_integrity_format(integrity, &name)?;
                }
                if let Some(ref lic) = detail.license {
                    if lic.trim().is_empty() {
                        return Err(UeeError::Validation(format!(
                            "Dependency '{name}' has an empty license string"
                        )));
                    }
                }
                DependencyDeclaration {
                    name: name.clone(),
                    version: detail.version,
                    category,
                    source: detail.source,
                    integrity: detail.integrity,
                    optional: detail.optional.unwrap_or(default_optional),
                    runtime: detail.runtime,
                    platforms: detail.platforms,
                    features: detail.features,
                    license: detail.license,
                }
            }
        };
        out.insert(name, decl);
    }
    Ok(out)
}

/// Validates a dependency identifier to prevent path traversal or injection.
pub fn validate_dependency_name(name: &str) -> Result<(), UeeError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed != name {
        return Err(UeeError::Validation(format!(
            "Dependency name '{name}' must be non-empty without leading/trailing whitespace"
        )));
    }
    if trimmed.contains('\0') || trimmed.contains('\\') || !is_safe_relative_path(trimmed) {
        return Err(UeeError::Security(format!(
            "Unsafe dependency identifier: '{name}'"
        )));
    }
    Ok(())
}

/// Validates a SemVer constraint string (allowing `*` as wildcard).
pub fn parse_semver_req(constraint: &str, name: &str) -> Result<semver::VersionReq, UeeError> {
    let trimmed = constraint.trim();
    if trimmed.is_empty() {
        return Err(UeeError::Validation(format!(
            "Empty SemVer constraint for '{name}'"
        )));
    }
    if trimmed == "*" {
        return Ok(semver::VersionReq::STAR);
    }
    semver::VersionReq::parse(trimmed).map_err(|e| {
        UeeError::Validation(format!(
            "Invalid SemVer constraint '{constraint}' for '{name}': {e}"
        ))
    })
}

/// Validates an integrity hash string (`sha256-<hex/b64>` or `sha512-<hex/b64>` or 64-char hex).
pub fn validate_integrity_format(integrity: &str, name: &str) -> Result<(), UeeError> {
    let trimmed = integrity.trim();
    if let Some(rest) = trimmed.strip_prefix("sha256-") {
        if rest.is_empty() {
            return Err(UeeError::Integrity(format!(
                "Empty sha256 digest for '{name}'"
            )));
        }
        return Ok(());
    }
    if let Some(rest) = trimmed.strip_prefix("sha512-") {
        if rest.is_empty() {
            return Err(UeeError::Integrity(format!(
                "Empty sha512 digest for '{name}'"
            )));
        }
        return Ok(());
    }
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(());
    }
    Err(UeeError::Integrity(format!(
        "Unsupported integrity format '{integrity}' for '{name}' (expected 'sha256-...', 'sha512-...', or 64-char hex)"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_adr011_manifest_with_all_dependency_categories() {
        let json = r#"{
            "id": "com.example.extension",
            "name": "Example Extension",
            "version": "1.0.0",
            "apiVersion": "^1.0.0",
            "runtime": {
                "type": "javascript",
                "version": ">=1.0.0",
                "features": ["async", "modules"]
            },
            "dependencies": {
                "host": {
                    "uee.extension-api": "^1.0.0"
                },
                "runtime": {
                    "quickjs": ">=2024.0.0"
                },
                "libraries": {
                    "example-parser": {
                        "version": "^2.1.0",
                        "source": "official-registry",
                        "integrity": "sha256-abcdef0123456789",
                        "platforms": ["windows", "linux"],
                        "license": "MIT"
                    }
                },
                "optional": {
                    "image-processor": "^1.0.0"
                }
            }
        }"#;

        let manifest = DependencyManifestParser::parse_json(json).expect("should parse");
        assert_eq!(manifest.extension_id.as_deref(), Some("com.example.extension"));
        assert_eq!(manifest.host.len(), 1);
        assert_eq!(manifest.runtime_deps.len(), 1);
        assert_eq!(manifest.libraries.len(), 1);
        assert_eq!(manifest.optional.len(), 1);

        let parser_dep = &manifest.libraries["example-parser"];
        assert!(!parser_dep.optional);
        assert_eq!(parser_dep.license.as_deref(), Some("MIT"));
        assert!(parser_dep.supports_platform("windows"));
        assert!(!parser_dep.supports_platform("ios"));
        assert!(parser_dep.matches_version("2.1.4").unwrap());
        assert!(!parser_dep.matches_version("3.0.0").unwrap());

        assert!(manifest.optional["image-processor"].optional);
        assert_eq!(manifest.required_dependencies().len(), 3);
        assert_eq!(manifest.all_dependencies().len(), 4);
    }

    #[test]
    fn rejects_invalid_semver_and_traversal_name() {
        let bad_semver = r#"{
            "dependencies": {
                "libraries": {
                    "bad-pkg": "not-a-semver"
                }
            }
        }"#;
        assert!(matches!(
            DependencyManifestParser::parse_json(bad_semver),
            Err(UeeError::Validation(_))
        ));

        let bad_name = r#"{
            "dependencies": {
                "libraries": {
                    "../evil": "^1.0.0"
                }
            }
        }"#;
        assert!(matches!(
            DependencyManifestParser::parse_json(bad_name),
            Err(UeeError::Security(_))
        ));
    }
}
