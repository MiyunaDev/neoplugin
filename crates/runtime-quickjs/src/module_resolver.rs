//! ADR-011 QuickJS Isolated Module & Bare Specifier Resolver.
//!
//! Resolves relative (`./`, `../`) and bare (`pkg`, `pkg/subpath`) module specifiers
//! strictly within an extension's isolated directory and lockfile-declared dependencies,
//! preventing arbitrary filesystem traversal.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use uee_core::{is_safe_relative_path, UeeError};
use uee_package_manager::Lockfile;

/// Per-extension isolated module resolver for QuickJS (ADR-011 Section 11.1).
#[derive(Debug, Clone)]
pub struct QuickJsModuleResolver {
    extension_id: String,
    extension_root: PathBuf,
    dependencies_dir: PathBuf,
    /// Maps bare package specifier (e.g. `"example-parser"`) -> package root or entry path.
    bare_specifiers: HashMap<String, PathBuf>,
}

impl QuickJsModuleResolver {
    /// Builds a resolver with no bare dependencies (only relative imports inside `extension_root`).
    pub fn isolated(
        extension_id: impl Into<String>,
        extension_root: &Path,
    ) -> Result<Self, UeeError> {
        let canonical_root = fs::canonicalize(extension_root).map_err(|e| {
            UeeError::NotFound(format!(
                "Failed canonicalizing extension root '{}': {e}",
                extension_root.display()
            ))
        })?;
        let deps_dir = canonical_root.join("dependencies");
        Ok(Self {
            extension_id: extension_id.into(),
            extension_root: canonical_root,
            dependencies_dir: deps_dir,
            bare_specifiers: HashMap::new(),
        })
    }

    /// Builds a resolver from a validated `Lockfile` and its `deps_dir` (e.g. `dependencies/installed`).
    pub fn from_lockfile(
        extension_root: &Path,
        deps_dir: &Path,
        lockfile: &Lockfile,
    ) -> Result<Self, UeeError> {
        lockfile.validate()?;
        let canonical_root = fs::canonicalize(extension_root).map_err(|e| {
            UeeError::NotFound(format!(
                "Failed canonicalizing extension root '{}': {e}",
                extension_root.display()
            ))
        })?;
        let canonical_deps = if deps_dir.exists() {
            fs::canonicalize(deps_dir).map_err(|e| {
                UeeError::NotFound(format!(
                    "Failed canonicalizing dependencies dir '{}': {e}",
                    deps_dir.display()
                ))
            })?
        } else {
            deps_dir.to_path_buf()
        };

        let mut bare_specifiers = HashMap::new();
        for dep in &lockfile.dependencies {
            let folder = canonical_deps.join(format!("{}-{}", dep.name, dep.version));
            let entry_rel = dep.entry.as_deref().unwrap_or("index.js");
            if !is_safe_relative_path(entry_rel) {
                return Err(UeeError::Security(format!(
                    "Unsafe entry path '{entry_rel}' for dependency '{}'",
                    dep.name
                )));
            }
            let resolved = folder.join(entry_rel);
            bare_specifiers.insert(dep.name.clone(), resolved);
        }

        Ok(Self {
            extension_id: lockfile.extension_id.clone(),
            extension_root: canonical_root,
            dependencies_dir: canonical_deps,
            bare_specifiers,
        })
    }

    pub fn extension_id(&self) -> &str {
        &self.extension_id
    }

    pub fn bare_specifiers(&self) -> &HashMap<String, PathBuf> {
        &self.bare_specifiers
    }

    /// Resolves a module `specifier` (relative or bare) relative to `importer`.
    /// Enforces strict isolation within `extension_root` and `dependencies_dir`.
    pub fn resolve_specifier(
        &self,
        importer: Option<&Path>,
        specifier: &str,
    ) -> Result<PathBuf, UeeError> {
        let trimmed = specifier.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return Err(UeeError::Validation(
                "Module specifier cannot be empty or contain null bytes".into(),
            ));
        }
        if trimmed.contains("://") || trimmed.starts_with("data:") {
            return Err(UeeError::Security(format!(
                "Remote or URI module specifiers are forbidden: '{specifier}'"
            )));
        }
        if trimmed.starts_with('/')
            || trimmed.starts_with('\\')
            || (trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':')
        {
            return Err(UeeError::Security(format!(
                "Absolute module paths are forbidden: '{specifier}'"
            )));
        }

        if trimmed.starts_with("./") || trimmed.starts_with("../") || trimmed == "." || trimmed == ".." {
            return self.resolve_relative(importer, trimmed);
        }

        self.resolve_bare(trimmed)
    }

    fn resolve_relative(&self, importer: Option<&Path>, specifier: &str) -> Result<PathBuf, UeeError> {
        let base_dir = match importer {
            Some(path) => path.parent().unwrap_or(&self.extension_root),
            None => &self.extension_root,
        };
        let candidate = base_dir.join(specifier);
        let canonical = fs::canonicalize(&candidate).map_err(|_| {
            UeeError::NotFound(format!(
                "Relative module '{specifier}' not found for extension '{}'",
                self.extension_id
            ))
        })?;

        if !canonical.starts_with(&self.extension_root)
            && !canonical.starts_with(&self.dependencies_dir)
        {
            return Err(UeeError::Security(format!(
                "Module specifier '{specifier}' escapes isolated directory of extension '{}'",
                self.extension_id
            )));
        }
        Ok(canonical)
    }

    fn resolve_bare(&self, specifier: &str) -> Result<PathBuf, UeeError> {
        let (pkg_name, subpath) = split_bare_specifier(specifier);
        let entry_or_root = self.bare_specifiers.get(pkg_name).ok_or_else(|| {
            UeeError::Security(format!(
                "Undeclared bare module specifier '{specifier}' for extension '{}'",
                self.extension_id
            ))
        })?;

        let candidate = match subpath {
            None => entry_or_root.clone(),
            Some(sub) => {
                if !is_safe_relative_path(sub) {
                    return Err(UeeError::Security(format!(
                        "Unsafe module subpath in specifier '{specifier}'"
                    )));
                }
                let pkg_root = entry_or_root.parent().unwrap_or(entry_or_root);
                pkg_root.join(sub)
            }
        };

        let canonical = fs::canonicalize(&candidate).map_err(|_| {
            UeeError::NotFound(format!(
                "Resolved module file for '{specifier}' does not exist"
            ))
        })?;

        if !canonical.starts_with(&self.dependencies_dir)
            && !canonical.starts_with(&self.extension_root)
        {
            return Err(UeeError::Security(format!(
                "Resolved bare specifier '{specifier}' escapes dependency isolation boundary"
            )));
        }

        Ok(canonical)
    }

    /// Resolves `specifier` and reads its UTF-8 source code.
    pub fn load_module_source(
        &self,
        importer: Option<&Path>,
        specifier: &str,
    ) -> Result<(PathBuf, String), UeeError> {
        let resolved = self.resolve_specifier(importer, specifier)?;
        let source = fs::read_to_string(&resolved).map_err(|e| {
            UeeError::NotFound(format!(
                "Failed reading resolved module '{}': {e}",
                resolved.display()
            ))
        })?;
        Ok((resolved, source))
    }
}

fn split_bare_specifier(specifier: &str) -> (&str, Option<&str>) {
    // Support scoped packages like `@scope/pkg` or `@scope/pkg/subpath` as well as `pkg/subpath`.
    if let Some(after_at) = specifier.strip_prefix('@') {
        if let Some(first_slash) = after_at.find('/') {
            let rest = &after_at[first_slash + 1..];
            if let Some(second_slash) = rest.find('/') {
                let pkg_len = 1 + first_slash + 1 + second_slash;
                return (&specifier[..pkg_len], Some(&specifier[pkg_len + 1..]));
            }
        }
        return (specifier, None);
    }
    match specifier.split_once('/') {
        Some((pkg, sub)) => (pkg, Some(sub)),
        None => (specifier, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use uee_package_manager::{DependencyScope, LockedDependency, Lockfile};

    #[test]
    fn resolves_lockfile_bare_and_relative_specifiers_within_sandbox() {
        let dir = tempdir().unwrap();
        let ext_a = dir.path().join("ext-a");
        let ext_b = dir.path().join("ext-b");
        let deps_installed = ext_a.join("dependencies/installed");
        let parser_dir = deps_installed.join("example-parser-2.1.4");
        fs::create_dir_all(ext_a.join("dist")).unwrap();
        fs::create_dir_all(&ext_b).unwrap();
        fs::create_dir_all(&parser_dir).unwrap();

        fs::write(ext_a.join("dist/worker.js"), "const p = require('example-parser');").unwrap();
        fs::write(ext_a.join("dist/helper.js"), "module.exports = { ok: true };").unwrap();
        fs::write(parser_dir.join("index.js"), "module.exports = { parse: x => x };").unwrap();
        fs::write(parser_dir.join("utils.js"), "module.exports = { trim: s => s.trim() };").unwrap();
        fs::write(ext_b.join("secret.js"), "module.exports = 'secret';").unwrap();

        let lockfile = Lockfile::new(
            "com.example.a",
            "1.0.0",
            None,
            vec![LockedDependency {
                name: "example-parser".into(),
                version: "2.1.4".into(),
                source: "official-registry".into(),
                integrity: "sha256-0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
                scope: DependencyScope::Extension,
                entry: Some("index.js".into()),
                license: Some("MIT".into()),
            }],
        );

        let resolver =
            QuickJsModuleResolver::from_lockfile(&ext_a, &deps_installed, &lockfile).unwrap();

        // Bare specifier resolves to lockfile-mapped dependency.
        let resolved_bare = resolver.resolve_specifier(None, "example-parser").unwrap();
        assert_eq!(resolved_bare, fs::canonicalize(parser_dir.join("index.js")).unwrap());

        // Bare specifier with subpath resolves inside package dir.
        let resolved_sub = resolver
            .resolve_specifier(None, "example-parser/utils.js")
            .unwrap();
        assert_eq!(resolved_sub, fs::canonicalize(parser_dir.join("utils.js")).unwrap());

        // Relative specifier resolves inside extension root.
        let importer = ext_a.join("dist/worker.js");
        let resolved_rel = resolver
            .resolve_specifier(Some(&importer), "./helper.js")
            .unwrap();
        assert_eq!(resolved_rel, fs::canonicalize(ext_a.join("dist/helper.js")).unwrap());

        // Undeclared bare specifier is rejected.
        assert!(matches!(
            resolver.resolve_specifier(None, "undeclared-pkg"),
            Err(UeeError::Security(_))
        ));

        // Traversal escaping extension-a into extension-b is rejected.
        assert!(matches!(
            resolver.resolve_specifier(Some(&importer), "../../ext-b/secret.js"),
            Err(UeeError::Security(_))
        ));

        // Absolute path is rejected.
        assert!(matches!(
            resolver.resolve_specifier(None, "/etc/passwd"),
            Err(UeeError::Security(_))
        ));
    }
}
