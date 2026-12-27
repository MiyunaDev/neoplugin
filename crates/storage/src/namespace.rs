//! Namespace and path-traversal-safe directory isolation for UEE storage (ADR-010 Section 5).

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use uee_core::UeeError;

/// Logical storage domain within an extension's namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageDomain {
    Storage,
    Cache,
    Temp,
}

impl StorageDomain {
    pub fn as_str(self) -> &'static str {
        match self {
            StorageDomain::Storage => "storage",
            StorageDomain::Cache => "cache",
            StorageDomain::Temp => "temp",
        }
    }
}

/// Identity tuple used to isolate storage namespaces per ADR-006, ADR-009, and ADR-010.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NamespaceIdentity {
    pub extension_id: String,
    pub source_instance_id: String,
    pub account_id: Option<String>,
}

impl NamespaceIdentity {
    /// Creates a new validated namespace identity.
    pub fn new(
        extension_id: impl Into<String>,
        source_instance_id: impl Into<String>,
        account_id: Option<String>,
    ) -> Result<Self, UeeError> {
        let extension_id = extension_id.into();
        let source_instance_id = source_instance_id.into();
        validate_segment("extension_id", &extension_id)?;
        validate_segment("source_instance_id", &source_instance_id)?;
        if let Some(ref acc) = account_id {
            validate_segment("account_id", acc)?;
        }
        Ok(Self {
            extension_id,
            source_instance_id,
            account_id,
        })
    }

    /// Canonical string representation used as the `namespace` key in SQLite tables.
    pub fn key(&self) -> String {
        match &self.account_id {
            Some(acc) => format!("{}/{}/{}", self.extension_id, self.source_instance_id, acc),
            None => format!("{}/{}", self.extension_id, self.source_instance_id),
        }
    }
}

/// Manages logical and filesystem storage namespaces under a `data_root`.
#[derive(Debug, Clone)]
pub struct NamespaceManager {
    root: PathBuf,
}

impl NamespaceManager {
    /// Creates a `NamespaceManager` rooted at `data_root/uee`.
    pub fn new(data_root: impl Into<PathBuf>) -> Self {
        Self {
            root: data_root.into().join("uee"),
        }
    }

    /// Returns the base `uee` root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves `uee/extensions/{extension_id}/{storage|cache|temp}/{source_instance_id}[/{account_id}]`.
    pub fn extension_dir(
        &self,
        identity: &NamespaceIdentity,
        domain: StorageDomain,
    ) -> Result<PathBuf, UeeError> {
        validate_segment("extension_id", &identity.extension_id)?;
        validate_segment("source_instance_id", &identity.source_instance_id)?;
        if let Some(ref acc) = identity.account_id {
            validate_segment("account_id", acc)?;
        }

        let mut path = self
            .root
            .join("extensions")
            .join(&identity.extension_id)
            .join(domain.as_str())
            .join(&identity.source_instance_id);

        if let Some(ref acc) = identity.account_id {
            path = path.join(acc);
        }

        ensure_contained(&self.root, &path)?;
        Ok(path)
    }

    /// Resolves a relative sub-path inside an extension domain directory, rejecting traversal.
    pub fn resolve_extension_path(
        &self,
        identity: &NamespaceIdentity,
        domain: StorageDomain,
        relative_path: &str,
    ) -> Result<PathBuf, UeeError> {
        let base = self.extension_dir(identity, domain)?;
        let rel = validate_relative_path(relative_path)?;
        let joined = base.join(rel);
        ensure_contained(&base, &joined)?;
        Ok(joined)
    }

    /// Returns `uee/http-cache`.
    pub fn http_cache_dir(&self) -> PathBuf {
        self.root.join("http-cache")
    }

    /// Returns `uee/content-cache`.
    pub fn content_cache_dir(&self) -> PathBuf {
        self.root.join("content-cache")
    }

    /// Returns `uee/packages`.
    pub fn packages_dir(&self) -> PathBuf {
        self.root.join("packages")
    }

    /// Returns `uee/engine`.
    pub fn engine_dir(&self) -> PathBuf {
        self.root.join("engine")
    }
}

/// Validates a single path segment (no empty, `.`, `..`, separators, or null bytes).
pub fn validate_segment(label: &str, segment: &str) -> Result<(), UeeError> {
    if segment.is_empty() {
        return Err(UeeError::Validation(format!(
            "Namespace segment '{label}' must not be empty"
        )));
    }
    if segment == "." || segment == ".." {
        return Err(UeeError::Security(format!(
            "Path traversal rejected in '{label}': '{segment}'"
        )));
    }
    if segment.contains('/') || segment.contains('\\') || segment.contains('\0') || segment.contains(':')
    {
        return Err(UeeError::Security(format!(
            "Invalid characters in namespace segment '{label}': '{segment}'"
        )));
    }
    Ok(())
}

/// Validates a relative path, ensuring it only contains normal components.
pub fn validate_relative_path(rel: &str) -> Result<PathBuf, UeeError> {
    if rel.is_empty() || rel.contains('\0') {
        return Err(UeeError::Validation("Relative path must not be empty".into()));
    }
    if rel.contains('\\') && !cfg!(windows) {
        // Reject backslashes on all platforms to avoid ambiguity
    }
    if rel.contains('\\') {
        return Err(UeeError::Security(format!(
            "Backslashes not permitted in relative storage path: '{rel}'"
        )));
    }
    let path = Path::new(rel);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(UeeError::Security(format!(
                    "Path traversal rejected in relative path: '{rel}'"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(UeeError::Validation(
            "Relative path resolved to empty".into(),
        ));
    }
    Ok(clean)
}

fn ensure_contained(base: &Path, target: &Path) -> Result<(), UeeError> {
    if !target.starts_with(base) {
        return Err(UeeError::Security(format!(
            "Resolved path '{}' escapes base '{}'",
            target.display(),
            base.display()
        )));
    }
    Ok(())
}
