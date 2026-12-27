//! ADR-011 Dependency Garbage Collector.
//!
//! Prunes unreferenced cached dependency artifacts while preserving anything
//! referenced by active lockfiles or explicitly protected (e.g. active runtimes / rollback).

use crate::lockfile::Lockfile;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use uee_core::UeeError;

/// Summary of a dependency garbage collection pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    pub removed: Vec<String>,
    pub kept: Vec<String>,
    pub freed_bytes: u64,
}

/// Garbage collector for shared dependency artifact caches and installed dependency directories.
#[derive(Debug, Default, Clone)]
pub struct DependencyGarbageCollector;

impl DependencyGarbageCollector {
    pub fn new() -> Self {
        Self
    }

    /// Computes the set of referenced artifact keys from `active_lockfiles`.
    /// Keys include both `<name>-<version>` and `integrity` strings.
    pub fn collect_referenced_keys(active_lockfiles: &[Lockfile]) -> HashSet<String> {
        let mut keys = HashSet::new();
        for lock in active_lockfiles {
            for dep in &lock.dependencies {
                keys.insert(format!("{}-{}", dep.name, dep.version));
                keys.insert(dep.integrity.clone());
            }
        }
        keys
    }

    /// Prunes entries inside `cache_dir` that are not referenced by `active_lockfiles`
    /// or `protected_keys`. When `dry_run` is `true`, no files are deleted.
    pub fn collect(
        &self,
        cache_dir: &Path,
        active_lockfiles: &[Lockfile],
        protected_keys: &HashSet<String>,
        dry_run: bool,
    ) -> Result<GcReport, UeeError> {
        let mut report = GcReport::default();
        if !cache_dir.exists() {
            return Ok(report);
        }

        let mut referenced = Self::collect_referenced_keys(active_lockfiles);
        referenced.extend(protected_keys.iter().cloned());

        for entry in fs::read_dir(cache_dir).map_err(|e| {
            UeeError::Internal(format!(
                "Failed reading dependency cache dir '{}': {e}",
                cache_dir.display()
            ))
        })? {
            let entry = entry.map_err(|e| UeeError::Internal(e.to_string()))?;
            let key = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();

            if referenced.contains(&key) {
                report.kept.push(key);
                continue;
            }

            let size = entry_size(&path);
            if !dry_run {
                if path.is_dir() {
                    fs::remove_dir_all(&path).map_err(|e| {
                        UeeError::Internal(format!(
                            "Failed removing unreferenced dependency dir '{}': {e}",
                            path.display()
                        ))
                    })?;
                } else {
                    fs::remove_file(&path).map_err(|e| {
                        UeeError::Internal(format!(
                            "Failed removing unreferenced dependency file '{}': {e}",
                            path.display()
                        ))
                    })?;
                }
            }
            report.removed.push(key);
            report.freed_bytes = report.freed_bytes.saturating_add(size);
        }

        report.removed.sort();
        report.kept.sort();
        Ok(report)
    }
}

fn entry_size(path: &Path) -> u64 {
    if path.is_file() {
        return fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            total = total.saturating_add(entry_size(&entry.path()));
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lockfile::{DependencyScope, LockedDependency};
    use tempfile::tempdir;

    #[test]
    fn prunes_only_unreferenced_and_unprotected_artifacts() {
        let dir = tempdir().unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir_all(cache.join("parser-1.0.0")).unwrap();
        fs::write(cache.join("parser-1.0.0/index.js"), b"v1").unwrap();
        fs::create_dir_all(cache.join("parser-0.9.0")).unwrap();
        fs::write(cache.join("parser-0.9.0/index.js"), b"old-bytes").unwrap();
        fs::write(cache.join("sha256-protected"), b"keep-me").unwrap();

        let lock = Lockfile::new(
            "com.example.ext",
            "1.0.0",
            None,
            vec![LockedDependency {
                name: "parser".into(),
                version: "1.0.0".into(),
                source: "official-registry".into(),
                integrity: "sha256-aaaa".into(),
                scope: DependencyScope::Extension,
                entry: None,
                license: None,
            }],
        );

        let mut protected = HashSet::new();
        protected.insert("sha256-protected".into());

        let gc = DependencyGarbageCollector::new();
        let report = gc.collect(&cache, &[lock], &protected, false).unwrap();

        assert_eq!(report.removed, vec!["parser-0.9.0".to_string()]);
        assert_eq!(
            report.kept,
            vec!["parser-1.0.0".to_string(), "sha256-protected".to_string()]
        );
        assert_eq!(report.freed_bytes, 9);
        assert!(!cache.join("parser-0.9.0").exists());
        assert!(cache.join("parser-1.0.0").exists());
        assert!(cache.join("sha256-protected").exists());
    }
}
