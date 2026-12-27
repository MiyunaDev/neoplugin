//! ADR-011 Dependency Lockfile (`lockVersion: 1`).
//!
//! Stores resolved dependency versions, sources, integrity hashes, and scopes,
//! with atomic read/write and validation against manifests and security rules.

use crate::manifest::{validate_dependency_name, validate_integrity_format, DependencyManifest};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use uee_core::{is_safe_relative_path, UeeError};

/// Current supported lockfile schema version (ADR-011 Section 9.2).
pub const LOCKFILE_VERSION: u32 = 1;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Dependency isolation scope (ADR-011 Section 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DependencyScope {
    Extension,
    Runtime,
    Host,
}

/// Runtime descriptor recorded in a lockfile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockfileRuntime {
    #[serde(rename = "type")]
    pub runtime_type: String,
    pub version: String,
}

/// A single resolved dependency entry in the lockfile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockedDependency {
    pub name: String,
    pub version: String,
    pub source: String,
    pub integrity: String,
    pub scope: DependencyScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

/// Reproducible dependency resolution lockfile (ADR-011 Section 9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lockfile {
    pub lock_version: u32,
    pub extension_id: String,
    pub extension_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<LockfileRuntime>,
    #[serde(default)]
    pub dependencies: Vec<LockedDependency>,
}

impl Lockfile {
    /// Creates a new `Lockfile` with `lock_version = 1`.
    pub fn new(
        extension_id: impl Into<String>,
        extension_version: impl Into<String>,
        runtime: Option<LockfileRuntime>,
        dependencies: Vec<LockedDependency>,
    ) -> Self {
        Self {
            lock_version: LOCKFILE_VERSION,
            extension_id: extension_id.into(),
            extension_version: extension_version.into(),
            runtime,
            dependencies,
        }
    }

    /// Validates lockfile version, SemVer versions, integrity hashes, path safety,
    /// uniqueness, and absence of embedded secrets (ADR-011 Section 9.3).
    pub fn validate(&self) -> Result<(), UeeError> {
        if self.lock_version != LOCKFILE_VERSION {
            return Err(UeeError::Validation(format!(
                "Unsupported lockVersion {} (expected {LOCKFILE_VERSION})",
                self.lock_version
            )));
        }
        if self.extension_id.trim().is_empty() {
            return Err(UeeError::Validation(
                "Lockfile extensionId cannot be empty".into(),
            ));
        }
        semver::Version::parse(self.extension_version.trim()).map_err(|e| {
            UeeError::Validation(format!(
                "Invalid extensionVersion '{}' in lockfile: {e}",
                self.extension_version
            ))
        })?;

        if let Some(ref rt) = self.runtime {
            if rt.runtime_type.trim().is_empty() {
                return Err(UeeError::Validation(
                    "Lockfile runtime.type cannot be empty".into(),
                ));
            }
            semver::Version::parse(rt.version.trim()).map_err(|e| {
                UeeError::Validation(format!(
                    "Invalid lockfile runtime version '{}': {e}",
                    rt.version
                ))
            })?;
        }

        let mut seen: HashSet<(&str, DependencyScope)> = HashSet::new();
        for dep in &self.dependencies {
            validate_dependency_name(&dep.name)?;
            semver::Version::parse(dep.version.trim()).map_err(|e| {
                UeeError::Validation(format!(
                    "Invalid locked version '{}' for '{}': {e}",
                    dep.version, dep.name
                ))
            })?;
            if dep.source.trim().is_empty() {
                return Err(UeeError::Validation(format!(
                    "Locked dependency '{}' has an empty source",
                    dep.name
                )));
            }
            if contains_embedded_secret(&dep.source) {
                return Err(UeeError::Security(format!(
                    "Lockfile source for '{}' must not contain embedded secrets or credentials",
                    dep.name
                )));
            }
            validate_integrity_format(&dep.integrity, &dep.name)?;
            if let Some(ref entry) = dep.entry {
                if !is_safe_relative_path(entry) {
                    return Err(UeeError::Security(format!(
                        "Unsafe entry path '{}' for locked dependency '{}'",
                        entry, dep.name
                    )));
                }
            }
            if !seen.insert((dep.name.as_str(), dep.scope)) {
                return Err(UeeError::Validation(format!(
                    "Duplicate locked dependency '{}' in scope {:?}",
                    dep.name, dep.scope
                )));
            }
        }
        Ok(())
    }

    /// Validates that all required library/runtime dependencies in `manifest` are present
    /// in this lockfile and satisfy the manifest's SemVer constraints.
    pub fn validate_against_manifest(&self, manifest: &DependencyManifest) -> Result<(), UeeError> {
        self.validate()?;

        for decl in manifest.libraries.values().chain(manifest.runtime_deps.values()) {
            if decl.optional {
                continue;
            }
            let locked = self
                .dependencies
                .iter()
                .find(|d| d.name == decl.name)
                .ok_or_else(|| {
                    UeeError::Validation(format!(
                        "Lockfile is missing required dependency '{}'",
                        decl.name
                    ))
                })?;

            if !decl.matches_version(&locked.version)? {
                return Err(UeeError::Validation(format!(
                    "Locked version '{}' for '{}' does not satisfy manifest constraint '{}'",
                    locked.version, decl.name, decl.version
                )));
            }
            if let Some(ref expected_integrity) = decl.integrity {
                if &locked.integrity != expected_integrity {
                    return Err(UeeError::Integrity(format!(
                        "Locked integrity '{}' for '{}' does not match manifest integrity '{}'",
                        locked.integrity, decl.name, expected_integrity
                    )));
                }
            }
        }
        Ok(())
    }

    /// Finds a locked dependency by name.
    pub fn find_dependency(&self, name: &str) -> Option<&LockedDependency> {
        self.dependencies.iter().find(|d| d.name == name)
    }

    /// Reads and validates a lockfile from disk.
    pub fn read_from_file(path: &Path) -> Result<Self, UeeError> {
        let content = fs::read_to_string(path).map_err(|e| {
            UeeError::NotFound(format!("Failed reading lockfile '{}': {e}", path.display()))
        })?;
        let lockfile: Self = serde_json::from_str(&content)
            .map_err(|e| UeeError::Validation(format!("Invalid lockfile JSON: {e}")))?;
        lockfile.validate()?;
        Ok(lockfile)
    }

    /// Validates and atomically writes this lockfile to `path` using a temp file + rename.
    pub fn write_atomic(&self, path: &Path) -> Result<(), UeeError> {
        self.validate()?;
        let parent = path.parent().ok_or_else(|| {
            UeeError::Internal(format!(
                "Lockfile path '{}' has no parent directory",
                path.display()
            ))
        })?;
        fs::create_dir_all(parent).map_err(|e| {
            UeeError::Internal(format!(
                "Failed creating lockfile parent dir '{}': {e}",
                parent.display()
            ))
        })?;

        let serialized = serde_json::to_vec_pretty(self)
            .map_err(|e| UeeError::Internal(format!("Failed serializing lockfile: {e}")))?;

        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("dependencies.lock.json");
        let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

        let write_result = (|| -> Result<(), UeeError> {
            let mut file = fs::File::create(&tmp_path).map_err(|e| {
                UeeError::Internal(format!(
                    "Failed creating temp lockfile '{}': {e}",
                    tmp_path.display()
                ))
            })?;
            file.write_all(&serialized).map_err(|e| {
                UeeError::Internal(format!("Failed writing temp lockfile: {e}"))
            })?;
            file.sync_all().map_err(|e| {
                UeeError::Internal(format!("Failed syncing temp lockfile: {e}"))
            })?;
            drop(file);

            fs::rename(&tmp_path, path).map_err(|e| {
                UeeError::Internal(format!(
                    "Failed atomically committing lockfile '{}': {e}",
                    path.display()
                ))
            })?;
            Ok(())
        })();

        if write_result.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        write_result
    }
}

fn contains_embedded_secret(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    if lower.contains("token=")
        || lower.contains("secret=")
        || lower.contains("password=")
        || lower.contains("apikey=")
        || lower.contains("api_key=")
    {
        return true;
    }
    // Check for `scheme://user:pass@host`
    if let Some((_, after_scheme)) = lower.split_once("://") {
        let authority = after_scheme.split('/').next().unwrap_or("");
        if let Some((userinfo, _)) = authority.split_once('@') {
            if userinfo.contains(':') {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::DependencyManifestParser;
    use tempfile::tempdir;

    fn sample_lockfile() -> Lockfile {
        Lockfile::new(
            "com.example.extension",
            "1.0.0",
            Some(LockfileRuntime {
                runtime_type: "javascript".into(),
                version: "1.0.0".into(),
            }),
            vec![LockedDependency {
                name: "example-parser".into(),
                version: "2.1.4".into(),
                source: "official-registry".into(),
                integrity: "sha256-0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
                scope: DependencyScope::Extension,
                entry: Some("index.js".into()),
                license: Some("MIT".into()),
            }],
        )
    }

    #[test]
    fn atomic_write_read_and_manifest_validation() {
        let dir = tempdir().unwrap();
        let lock_path = dir.path().join("dependencies.lock.json");

        let lock = sample_lockfile();
        lock.write_atomic(&lock_path).expect("should write atomically");
        let loaded = Lockfile::read_from_file(&lock_path).expect("should read and validate");
        assert_eq!(loaded, lock);

        let manifest = DependencyManifestParser::parse_json(
            r#"{
                "id": "com.example.extension",
                "version": "1.0.0",
                "dependencies": {
                    "libraries": {
                        "example-parser": "^2.1.0"
                    }
                }
            }"#,
        )
        .unwrap();
        loaded
            .validate_against_manifest(&manifest)
            .expect("lockfile should satisfy manifest");
    }

    #[test]
    fn rejects_unsupported_version_and_embedded_secrets() {
        let mut bad_ver = sample_lockfile();
        bad_ver.lock_version = 99;
        assert!(matches!(bad_ver.validate(), Err(UeeError::Validation(_))));

        let mut bad_secret = sample_lockfile();
        bad_secret.dependencies[0].source = "https://user:s3cr3t@registry.example.com/pkg".into();
        assert!(matches!(bad_secret.validate(), Err(UeeError::Security(_))));
    }

    #[test]
    fn rejects_manifest_constraint_mismatch() {
        let lock = sample_lockfile();
        let manifest = DependencyManifestParser::parse_json(
            r#"{
                "dependencies": {
                    "libraries": {
                        "example-parser": "^3.0.0"
                    }
                }
            }"#,
        )
        .unwrap();
        assert!(matches!(
            lock.validate_against_manifest(&manifest),
            Err(UeeError::Validation(_))
        ));
    }
}
