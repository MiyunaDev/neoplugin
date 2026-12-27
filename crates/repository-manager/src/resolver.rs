//! Semantic version matching, compatibility checking, revocation enforcement,
//! and transitive dependency resolution (ADR-008 Section 14, 16, 18.2).

use crate::error::RepositoryError;
use crate::manager::SyncedRepositorySnapshot;
use crate::models::{
    CompatibilityInfo, ExtensionVersion, IndexExtension, RevocationEntry,
};
use semver::{Version, VersionReq};
use std::collections::{HashMap, HashSet};

/// Result of resolving a single extension version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionResolution {
    pub version: ExtensionVersion,
    pub parsed_version: Version,
    pub warnings: Vec<String>,
}

/// Stateless semantic version, compatibility, and revocation resolver.
pub struct VersionResolver;

impl VersionResolver {
    /// Parses a semver string, returning a `RepositoryError::Validation` on failure.
    pub fn parse_version(version: &str) -> Result<Version, RepositoryError> {
        Version::parse(version.trim()).map_err(|e| {
            RepositoryError::Validation(format!("Invalid semantic version '{version}': {e}"))
        })
    }

    /// Parses a semver constraint string, returning a `RepositoryError::Validation` on failure.
    pub fn parse_req(constraint: &str) -> Result<VersionReq, RepositoryError> {
        let trimmed = constraint.trim();
        if trimmed.is_empty() || trimmed == "*" {
            return Ok(VersionReq::STAR);
        }
        VersionReq::parse(trimmed).map_err(|e| {
            RepositoryError::Validation(format!("Invalid version constraint '{constraint}': {e}"))
        })
    }

    /// Checks whether `version` satisfies `constraint`.
    pub fn matches(version: &str, constraint: &str) -> Result<bool, RepositoryError> {
        let ver = Self::parse_version(version)?;
        let req = Self::parse_req(constraint)?;
        Ok(req.matches(&ver))
    }

    /// Checks whether `engine_version` satisfies optional min/max compatibility bounds.
    pub fn is_compatible(
        compat: Option<&CompatibilityInfo>,
        engine_version: &str,
    ) -> Result<bool, RepositoryError> {
        let Some(info) = compat else {
            return Ok(true);
        };
        let engine = Self::parse_version(engine_version)?;

        if let Some(ref min_ver) = info.minimum_engine_version {
            let min = Self::parse_version(min_ver)?;
            if engine < min {
                return Ok(false);
            }
        }
        if let Some(ref max_ver) = info.maximum_engine_version {
            let max = Self::parse_version(max_ver)?;
            if engine > max {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Returns a matching `RevocationEntry` if `extension_id` + `version` is revoked.
    pub fn check_revocation<'a>(
        extension_id: &str,
        version: &str,
        revocations: &'a [RevocationEntry],
    ) -> Option<&'a RevocationEntry> {
        revocations.iter().find(|rev| {
            rev.extension_id == extension_id
                && match &rev.version {
                    None => true,
                    Some(v) => v == version,
                }
        })
    }

    /// Selects the highest non-revoked, compatible `ExtensionVersion` matching `constraint`.
    pub fn resolve_best_version(
        versions: &[ExtensionVersion],
        constraint: &str,
        engine_version: Option<&str>,
        allow_prerelease: bool,
        revocations: &[RevocationEntry],
    ) -> Result<VersionResolution, RepositoryError> {
        let req = Self::parse_req(constraint)?;
        let mut valid_candidates: Vec<(Version, &ExtensionVersion)> = Vec::new();
        let mut revoked_hit: Option<&RevocationEntry> = None;

        for entry in versions {
            let parsed = match Self::parse_version(&entry.version) {
                Ok(v) => v,
                Err(_) => continue,
            };

            if !parsed.pre.is_empty() && !allow_prerelease && constraint.trim() == "*" {
                continue;
            }

            if !req.matches(&parsed) {
                continue;
            }

            if let Some(eng) = engine_version {
                if !Self::is_compatible(entry.compatibility.as_ref(), eng)? {
                    continue;
                }
            }

            if let Some(rev) = entry
                .revoked
                .as_ref()
                .or_else(|| Self::check_revocation(&entry.extension_id, &entry.version, revocations))
            {
                revoked_hit = Some(rev);
                continue;
            }

            valid_candidates.push((parsed, entry));
        }

        if let Some((parsed_version, best)) = valid_candidates
            .into_iter()
            .max_by(|(va, _), (vb, _)| va.cmp(vb))
        {
            return Ok(VersionResolution {
                version: best.clone(),
                parsed_version,
                warnings: Vec::new(),
            });
        }

        if let Some(rev) = revoked_hit {
            return Err(RepositoryError::Revoked {
                extension_id: rev.extension_id.clone(),
                version: rev.version.clone().unwrap_or_else(|| "*".to_string()),
                severity: rev.severity.to_string(),
                reason: rev.reason.clone(),
            });
        }

        let ext_id = versions
            .first()
            .map(|v| v.extension_id.clone())
            .unwrap_or_else(|| "<unknown>".to_string());

        Err(RepositoryError::VersionNotFound {
            extension_id: ext_id,
            constraint: constraint.to_string(),
        })
    }
}

/// A resolved package in topological installation order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPackage {
    pub extension_id: String,
    pub version: ExtensionVersion,
}

/// Complete dependency resolution plan for an extension installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolutionPlan {
    pub root_id: String,
    /// Packages ordered so dependencies appear before their dependents.
    pub install_order: Vec<ResolvedPackage>,
    pub warnings: Vec<String>,
}

/// Resolves transitive dependencies, version constraints, conflicts, cycles, and revocations.
pub struct DependencyResolver<'a> {
    snapshots: &'a [SyncedRepositorySnapshot],
    engine_version: Option<&'a str>,
    allow_prerelease: bool,
}

impl<'a> DependencyResolver<'a> {
    pub fn new(
        snapshots: &'a [SyncedRepositorySnapshot],
        engine_version: Option<&'a str>,
        allow_prerelease: bool,
    ) -> Self {
        Self {
            snapshots,
            engine_version,
            allow_prerelease,
        }
    }

    /// Resolves `root_id` matching `root_constraint` and all required transitive dependencies.
    pub fn resolve(
        &self,
        root_id: &str,
        root_constraint: &str,
    ) -> Result<ResolutionPlan, RepositoryError> {
        let mut visiting: Vec<String> = Vec::new();
        let mut resolved_map: HashMap<String, ExtensionVersion> = HashMap::new();
        let mut constraints_map: HashMap<String, Vec<String>> = HashMap::new();
        let mut install_order: Vec<ResolvedPackage> = Vec::new();
        let mut emitted: HashSet<String> = HashSet::new();
        let mut warnings: Vec<String> = Vec::new();

        self.visit(
            root_id,
            root_constraint,
            None,
            false,
            &mut visiting,
            &mut resolved_map,
            &mut constraints_map,
            &mut install_order,
            &mut emitted,
            &mut warnings,
        )?;

        Ok(ResolutionPlan {
            root_id: root_id.to_string(),
            install_order,
            warnings,
        })
    }

    /// Resolves `root_id` in offline mode using only cached repository metadata snapshots
    /// and locally available `(extension_id, version)` artifacts (ADR-011 Section 10.4).
    pub fn resolve_offline(
        &self,
        root_id: &str,
        root_constraint: &str,
        cached_artifacts: &HashSet<(String, String)>,
    ) -> Result<ResolutionPlan, RepositoryError> {
        let mut visiting: Vec<String> = Vec::new();
        let mut resolved_map: HashMap<String, ExtensionVersion> = HashMap::new();
        let mut constraints_map: HashMap<String, Vec<String>> = HashMap::new();
        let mut install_order: Vec<ResolvedPackage> = Vec::new();
        let mut emitted: HashSet<String> = HashSet::new();
        let mut warnings: Vec<String> = Vec::new();

        self.visit_with_filter(
            root_id,
            root_constraint,
            None,
            false,
            Some(cached_artifacts),
            &mut visiting,
            &mut resolved_map,
            &mut constraints_map,
            &mut install_order,
            &mut emitted,
            &mut warnings,
        )?;

        Ok(ResolutionPlan {
            root_id: root_id.to_string(),
            install_order,
            warnings,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn visit(
        &self,
        ext_id: &str,
        constraint: &str,
        required_by: Option<&str>,
        optional: bool,
        visiting: &mut Vec<String>,
        resolved_map: &mut HashMap<String, ExtensionVersion>,
        constraints_map: &mut HashMap<String, Vec<String>>,
        install_order: &mut Vec<ResolvedPackage>,
        emitted: &mut HashSet<String>,
        warnings: &mut Vec<String>,
    ) -> Result<(), RepositoryError> {
        self.visit_with_filter(
            ext_id,
            constraint,
            required_by,
            optional,
            None,
            visiting,
            resolved_map,
            constraints_map,
            install_order,
            emitted,
            warnings,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_with_filter(
        &self,
        ext_id: &str,
        constraint: &str,
        required_by: Option<&str>,
        optional: bool,
        cached_artifacts: Option<&HashSet<(String, String)>>,
        visiting: &mut Vec<String>,
        resolved_map: &mut HashMap<String, ExtensionVersion>,
        constraints_map: &mut HashMap<String, Vec<String>>,
        install_order: &mut Vec<ResolvedPackage>,
        emitted: &mut HashSet<String>,
        warnings: &mut Vec<String>,
    ) -> Result<(), RepositoryError> {
        // Circular dependency detection.
        if let Some(pos) = visiting.iter().position(|id| id == ext_id) {
            let mut cycle = visiting[pos..].to_vec();
            cycle.push(ext_id.to_string());
            return Err(RepositoryError::CircularDependency(cycle));
        }

        constraints_map
            .entry(ext_id.to_string())
            .or_default()
            .push(constraint.to_string());

        // If already resolved, verify compatibility with the new constraint.
        if let Some(existing) = resolved_map.get(ext_id) {
            if VersionResolver::matches(&existing.version, constraint)? {
                return Ok(());
            }

            // Try to find a single version satisfying all accumulated constraints.
            let all_constraints = constraints_map.get(ext_id).cloned().unwrap_or_default();
            let (mut versions, revocations) = self.collect_versions(ext_id);
            if let Some(cached) = cached_artifacts {
                versions.retain(|v| cached.contains(&(v.extension_id.clone(), v.version.clone())));
            }
            let combined_req = all_constraints.join(", ");
            match VersionResolver::resolve_best_version(
                &versions,
                &combined_req,
                self.engine_version,
                self.allow_prerelease,
                &revocations,
            ) {
                Ok(new_res) => {
                    resolved_map.insert(ext_id.to_string(), new_res.version.clone());
                    if let Some(slot) = install_order
                        .iter_mut()
                        .find(|p| p.extension_id == ext_id)
                    {
                        slot.version = new_res.version;
                    }
                    return Ok(());
                }
                Err(_) => {
                    if optional {
                        warnings.push(format!(
                            "Optional dependency '{ext_id}' skipped due to version conflict ({combined_req})"
                        ));
                        return Ok(());
                    }
                    return Err(RepositoryError::DependencyConflict {
                        dependency_id: ext_id.to_string(),
                        reason: format!(
                            "Selected version '{}' does not satisfy '{constraint}' (constraints: {combined_req})",
                            existing.version
                        ),
                    });
                }
            }
        }

        let (mut versions, revocations) = self.collect_versions(ext_id);
        if let Some(cached) = cached_artifacts {
            versions.retain(|v| cached.contains(&(v.extension_id.clone(), v.version.clone())));
        }
        if versions.is_empty() {
            if optional {
                warnings.push(format!(
                    "Optional dependency '{ext_id}' ({constraint}) not found in any enabled repository"
                ));
                return Ok(());
            }
            return match required_by {
                Some(parent) => Err(RepositoryError::MissingDependency {
                    dependency_id: ext_id.to_string(),
                    constraint: constraint.to_string(),
                    required_by: parent.to_string(),
                }),
                None => Err(RepositoryError::ExtensionNotFound(ext_id.to_string())),
            };
        }

        let resolution = match VersionResolver::resolve_best_version(
            &versions,
            constraint,
            self.engine_version,
            self.allow_prerelease,
            &revocations,
        ) {
            Ok(res) => res,
            Err(err) => {
                if optional && !matches!(err, RepositoryError::Revoked { .. }) {
                    warnings.push(format!(
                        "Optional dependency '{ext_id}' ({constraint}) skipped: {err}"
                    ));
                    return Ok(());
                }
                return Err(err);
            }
        };

        visiting.push(ext_id.to_string());
        for dep in &resolution.version.dependencies {
            self.visit_with_filter(
                &dep.id,
                &dep.version,
                Some(ext_id),
                dep.optional,
                cached_artifacts,
                visiting,
                resolved_map,
                constraints_map,
                install_order,
                emitted,
                warnings,
            )?;
        }
        visiting.pop();

        resolved_map.insert(ext_id.to_string(), resolution.version.clone());
        if emitted.insert(ext_id.to_string()) {
            install_order.push(ResolvedPackage {
                extension_id: ext_id.to_string(),
                version: resolution.version,
            });
        }

        Ok(())
    }

    fn collect_versions(&self, ext_id: &str) -> (Vec<ExtensionVersion>, Vec<RevocationEntry>) {
        let mut versions = Vec::new();
        let mut revocations = Vec::new();

        // Order snapshots by repository priority descending so higher priority repos come first.
        let mut ordered: Vec<&SyncedRepositorySnapshot> = self.snapshots.iter().collect();
        ordered.sort_by(|a, b| b.config.priority.cmp(&a.config.priority));

        for snap in ordered {
            for rev in &snap.index.revocations {
                if rev.extension_id == ext_id {
                    revocations.push(rev.clone());
                }
            }
            if let Some(ext) = snap.index.extensions.iter().find(|e| e.id == ext_id) {
                for v in &ext.versions {
                    let rev_match = VersionResolver::check_revocation(
                        ext_id,
                        &v.version,
                        &snap.index.revocations,
                    )
                    .cloned();
                    versions.push(to_extension_version(ext, v, &snap.config.id, rev_match));
                }
            }
        }

        (versions, revocations)
    }
}

pub(crate) fn to_extension_version(
    ext: &IndexExtension,
    entry: &crate::models::IndexVersionEntry,
    repository_id: &str,
    revoked: Option<RevocationEntry>,
) -> ExtensionVersion {
    ExtensionVersion {
        extension_id: ext.id.clone(),
        version: entry.version.clone(),
        repository_id: repository_id.to_string(),
        package_url: entry.package.clone(),
        manifest_url: entry.manifest.clone(),
        published_at: entry.published_at.clone(),
        checksum: entry.checksum.clone(),
        size: entry.size,
        compatibility: entry.compatibility.clone(),
        dependencies: entry.dependencies.clone(),
        permissions: entry.permissions.clone(),
        channel: entry.channel,
        revoked,
    }
}

/// Entry in the ADR-011 Section 7.2 Runtime Compatibility Matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeMatrixEntry {
    pub runtime_id: String,
    pub supported_formats: Vec<String>,
    pub supported_platforms: Vec<String>,
    pub capabilities: Vec<String>,
}

/// Result of a runtime compatibility check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeCompatibilityReport {
    pub runtime_id: String,
    pub runtime_version: String,
    pub platform: String,
    pub available_capabilities: Vec<String>,
}

/// Checks runtime compatibility against the ADR-011 compatibility matrix
/// and provides `getCapabilities()` feature discovery (ADR-011 Section 7.2 & 7.3).
#[derive(Debug, Clone)]
pub struct RuntimeCompatibilityChecker {
    matrix: HashMap<String, RuntimeMatrixEntry>,
}

impl Default for RuntimeCompatibilityChecker {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeCompatibilityChecker {
    /// Creates a checker pre-populated with the ADR-011 Section 7.2 compatibility matrix.
    pub fn new() -> Self {
        let mut matrix = HashMap::new();
        matrix.insert(
            "quickjs".to_string(),
            RuntimeMatrixEntry {
                runtime_id: "quickjs".to_string(),
                supported_formats: vec!["quickjs-module".into(), "javascript".into()],
                supported_platforms: vec![
                    "windows".into(),
                    "linux".into(),
                    "macos".into(),
                    "android".into(),
                    "ios".into(),
                    "server".into(),
                ],
                capabilities: vec![
                    "async".into(),
                    "modules".into(),
                    "abort-controller".into(),
                    "broker-bridge".into(),
                ],
            },
        );
        matrix.insert(
            "wasmtime".to_string(),
            RuntimeMatrixEntry {
                runtime_id: "wasmtime".to_string(),
                supported_formats: vec!["wasm-module".into(), "wasm".into(), "wasi".into()],
                supported_platforms: vec![
                    "windows".into(),
                    "linux".into(),
                    "macos".into(),
                    "server".into(),
                    "android".into(),
                    "ios".into(),
                ],
                capabilities: vec![
                    "fuel-metering".into(),
                    "memory-limits".into(),
                    "wasi-preview1".into(),
                    "wasm-mvp".into(),
                ],
            },
        );
        matrix.insert(
            "jvm".to_string(),
            RuntimeMatrixEntry {
                runtime_id: "jvm".to_string(),
                supported_formats: vec!["jvm-module".into(), "jar".into()],
                supported_platforms: vec![
                    "windows".into(),
                    "linux".into(),
                    "macos".into(),
                    "server".into(),
                    "android".into(),
                ],
                capabilities: vec!["classpath-isolation".into(), "jar-verification".into()],
            },
        );
        matrix.insert(
            "native".to_string(),
            RuntimeMatrixEntry {
                runtime_id: "native".to_string(),
                supported_formats: vec!["native-adapter".into(), "native".into()],
                supported_platforms: vec![
                    "windows".into(),
                    "linux".into(),
                    "macos".into(),
                    "android".into(),
                    "ios".into(),
                    "server".into(),
                ],
                capabilities: vec!["process-isolation".into()],
            },
        );
        Self { matrix }
    }

    /// Registers or overrides a runtime compatibility matrix entry.
    pub fn register_runtime(&mut self, entry: RuntimeMatrixEntry) {
        self.matrix
            .insert(entry.runtime_id.to_ascii_lowercase(), entry);
    }

    /// Returns the actual capabilities supported by `runtime_id` (`getCapabilities()` discovery).
    pub fn get_capabilities(&self, runtime_id: &str) -> Vec<String> {
        self.matrix
            .get(&runtime_id.to_ascii_lowercase())
            .map(|e| e.capabilities.clone())
            .unwrap_or_default()
    }

    /// Returns `true` if `runtime_id` advertises `capability`.
    pub fn supports_capability(&self, runtime_id: &str, capability: &str) -> bool {
        self.matrix
            .get(&runtime_id.to_ascii_lowercase())
            .is_some_and(|e| e.capabilities.iter().any(|c| c == capability))
    }

    /// Validates that `runtime_id` at `runtime_version` on `target_platform` satisfies
    /// the optional version constraint, extension format, and required capabilities.
    pub fn check_compatibility(
        &self,
        runtime_id: &str,
        runtime_version: &str,
        target_platform: &str,
        required_version_constraint: Option<&str>,
        required_features: &[String],
        ext_format: Option<&str>,
    ) -> Result<RuntimeCompatibilityReport, RepositoryError> {
        let key = runtime_id.to_ascii_lowercase();
        let entry = self.matrix.get(&key).ok_or_else(|| {
            RepositoryError::Incompatible {
                extension_id: runtime_id.to_string(),
                reason: format!("Unknown runtime '{runtime_id}' in compatibility matrix"),
            }
        })?;

        let parsed_ver = VersionResolver::parse_version(runtime_version)?;
        if let Some(constraint) = required_version_constraint {
            let req = VersionResolver::parse_req(constraint)?;
            if !req.matches(&parsed_ver) {
                return Err(RepositoryError::Incompatible {
                    extension_id: runtime_id.to_string(),
                    reason: format!(
                        "Runtime '{runtime_id}' version '{runtime_version}' does not satisfy '{constraint}'"
                    ),
                });
            }
        }

        let platform_lower = target_platform.trim().to_ascii_lowercase();
        if !entry
            .supported_platforms
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&platform_lower))
        {
            return Err(RepositoryError::Incompatible {
                extension_id: runtime_id.to_string(),
                reason: format!(
                    "Runtime '{runtime_id}' is not supported on platform '{target_platform}'"
                ),
            });
        }

        if let Some(fmt) = ext_format {
            if !entry
                .supported_formats
                .iter()
                .any(|f| f.eq_ignore_ascii_case(fmt))
            {
                return Err(RepositoryError::Incompatible {
                    extension_id: runtime_id.to_string(),
                    reason: format!(
                        "Runtime '{runtime_id}' does not support extension format '{fmt}'"
                    ),
                });
            }
        }

        for feat in required_features {
            if !entry.capabilities.iter().any(|c| c == feat) {
                return Err(RepositoryError::Incompatible {
                    extension_id: runtime_id.to_string(),
                    reason: format!(
                        "Runtime '{runtime_id}' lacks required capability '{feat}'"
                    ),
                });
            }
        }

        Ok(RuntimeCompatibilityReport {
            runtime_id: entry.runtime_id.clone(),
            runtime_version: runtime_version.to_string(),
            platform: target_platform.to_string(),
            available_capabilities: entry.capabilities.clone(),
        })
    }
}

/// Directed dependency edge with SemVer constraint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyEdge {
    pub to: String,
    pub constraint: String,
    pub optional: bool,
}

/// Manages dependency graphs with cycle detection, conflict detection, and topological ordering.
#[derive(Debug, Default, Clone)]
pub struct DependencyGraphManager {
    nodes: HashMap<String, Option<String>>,
    edges: HashMap<String, Vec<DependencyEdge>>,
}

impl DependencyGraphManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a node and its optional resolved SemVer version.
    pub fn add_node(&mut self, id: impl Into<String>, version: Option<String>) {
        self.nodes.insert(id.into(), version);
    }

    /// Adds a directed dependency edge `from -> to` with `constraint`.
    pub fn add_edge(
        &mut self,
        from: impl Into<String>,
        to: impl Into<String>,
        constraint: impl Into<String>,
        optional: bool,
    ) {
        let from_id = from.into();
        let to_id = to.into();
        self.nodes.entry(from_id.clone()).or_insert(None);
        self.nodes.entry(to_id.clone()).or_insert(None);
        self.edges.entry(from_id).or_default().push(DependencyEdge {
            to: to_id,
            constraint: constraint.into(),
            optional,
        });
    }

    /// Builds a `DependencyGraphManager` from a resolved `ResolutionPlan`.
    pub fn from_resolution_plan(plan: &ResolutionPlan) -> Self {
        let mut graph = Self::new();
        for pkg in &plan.install_order {
            graph.add_node(pkg.extension_id.clone(), Some(pkg.version.version.clone()));
            for dep in &pkg.version.dependencies {
                graph.add_edge(
                    pkg.extension_id.clone(),
                    dep.id.clone(),
                    dep.version.clone(),
                    dep.optional,
                );
            }
        }
        graph
    }

    /// Detects circular dependencies in the graph.
    pub fn detect_cycles(&self) -> Result<(), RepositoryError> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Color {
            White,
            Gray,
            Black,
        }

        let mut colors: HashMap<&str, Color> = self
            .nodes
            .keys()
            .map(|k| (k.as_str(), Color::White))
            .collect();
        let mut stack: Vec<String> = Vec::new();

        fn dfs<'a>(
            node: &'a str,
            edges: &'a HashMap<String, Vec<DependencyEdge>>,
            colors: &mut HashMap<&'a str, Color>,
            stack: &mut Vec<String>,
        ) -> Result<(), RepositoryError> {
            colors.insert(node, Color::Gray);
            stack.push(node.to_string());

            if let Some(adj) = edges.get(node) {
                for edge in adj {
                    match colors.get(edge.to.as_str()).copied().unwrap_or(Color::White) {
                        Color::Gray => {
                            let pos = stack.iter().position(|id| id == &edge.to).unwrap_or(0);
                            let mut cycle = stack[pos..].to_vec();
                            cycle.push(edge.to.clone());
                            return Err(RepositoryError::CircularDependency(cycle));
                        }
                        Color::White => dfs(edge.to.as_str(), edges, colors, stack)?,
                        Color::Black => {}
                    }
                }
            }

            stack.pop();
            colors.insert(node, Color::Black);
            Ok(())
        }

        let mut keys: Vec<&str> = self.nodes.keys().map(String::as_str).collect();
        keys.sort_unstable();
        for key in keys {
            if colors.get(key).copied() == Some(Color::White) {
                dfs(key, &self.edges, &mut colors, &mut stack)?;
            }
        }
        Ok(())
    }

    /// Detects version conflicts across all edges targeting a resolved node.
    pub fn detect_conflicts(&self) -> Result<(), RepositoryError> {
        let mut incoming: HashMap<&str, Vec<(&str, &DependencyEdge)>> = HashMap::new();
        for (from, adj) in &self.edges {
            for edge in adj {
                incoming
                    .entry(edge.to.as_str())
                    .or_default()
                    .push((from.as_str(), edge));
            }
        }

        for (target, reqs) in incoming {
            let Some(Some(resolved_ver)) = self.nodes.get(target) else {
                continue;
            };
            for (from, edge) in reqs {
                if !edge.optional && !VersionResolver::matches(resolved_ver, &edge.constraint)? {
                    return Err(RepositoryError::DependencyConflict {
                        dependency_id: target.to_string(),
                        reason: format!(
                            "Resolved version '{resolved_ver}' does not satisfy '{}' required by '{from}'",
                            edge.constraint
                        ),
                    });
                }
            }
        }
        Ok(())
    }

    /// Returns nodes in topological order (dependencies before dependents), failing on cycles.
    pub fn topological_order(&self) -> Result<Vec<String>, RepositoryError> {
        self.detect_cycles()?;
        let mut visited: HashSet<String> = HashSet::new();
        let mut order: Vec<String> = Vec::new();

        fn post_order(
            node: &str,
            edges: &HashMap<String, Vec<DependencyEdge>>,
            visited: &mut HashSet<String>,
            order: &mut Vec<String>,
        ) {
            if !visited.insert(node.to_string()) {
                return;
            }
            if let Some(adj) = edges.get(node) {
                for edge in adj {
                    post_order(&edge.to, edges, visited, order);
                }
            }
            order.push(node.to_string());
        }

        let mut keys: Vec<&str> = self.nodes.keys().map(String::as_str).collect();
        keys.sort_unstable();
        for key in keys {
            post_order(key, &self.edges, &mut visited, &mut order);
        }
        Ok(order)
    }

    /// Returns direct dependency IDs of `id`.
    pub fn dependencies_of(&self, id: &str) -> Vec<&str> {
        self.edges
            .get(id)
            .map(|adj| adj.iter().map(|e| e.to.as_str()).collect())
            .unwrap_or_default()
    }

    /// Returns direct dependent IDs that depend on `id`.
    pub fn dependents_of(&self, id: &str) -> Vec<&str> {
        self.edges
            .iter()
            .filter_map(|(from, adj)| adj.iter().any(|e| e.to == id).then_some(from.as_str()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        DependencySpec, RegistryIndex, RepositoryConfig, RepositoryInfo, RepositoryManifest,
        RepositoryType, TrustPolicy,
    };

    #[test]
    fn runtime_compatibility_checker_validates_matrix_and_capabilities() {
        let checker = RuntimeCompatibilityChecker::new();
        let caps = checker.get_capabilities("quickjs");
        assert!(caps.contains(&"modules".to_string()));
        assert!(checker.supports_capability("wasmtime", "fuel-metering"));

        let report = checker
            .check_compatibility(
                "quickjs",
                "2024.1.0",
                "windows",
                Some(">=2024.0.0"),
                &["async".into(), "modules".into()],
                Some("quickjs-module"),
            )
            .expect("quickjs should be compatible");
        assert_eq!(report.runtime_id, "quickjs");

        let missing_cap = checker.check_compatibility(
            "quickjs",
            "2024.1.0",
            "windows",
            None,
            &["streaming-response".into()],
            None,
        );
        assert!(matches!(missing_cap, Err(RepositoryError::Incompatible { .. })));
    }

    #[test]
    fn dependency_graph_manager_detects_cycles_conflicts_and_topo_order() {
        let mut graph = DependencyGraphManager::new();
        graph.add_node("app", Some("1.0.0".into()));
        graph.add_node("lib-a", Some("1.2.0".into()));
        graph.add_node("lib-b", Some("2.0.0".into()));
        graph.add_edge("app", "lib-a", "^1.0.0", false);
        graph.add_edge("lib-a", "lib-b", "^2.0.0", false);

        graph.detect_cycles().unwrap();
        graph.detect_conflicts().unwrap();
        let order = graph.topological_order().unwrap();
        let pos_b = order.iter().position(|n| n == "lib-b").unwrap();
        let pos_a = order.iter().position(|n| n == "lib-a").unwrap();
        let pos_app = order.iter().position(|n| n == "app").unwrap();
        assert!(pos_b < pos_a && pos_a < pos_app);

        // Add conflicting edge -> detect_conflicts must fail.
        graph.add_edge("app", "lib-b", "^1.0.0", false);
        assert!(matches!(
            graph.detect_conflicts(),
            Err(RepositoryError::DependencyConflict { .. })
        ));

        // Add cycle -> detect_cycles must fail.
        graph.add_edge("lib-b", "app", "^1.0.0", false);
        assert!(matches!(
            graph.detect_cycles(),
            Err(RepositoryError::CircularDependency(_))
        ));
    }

    #[test]
    fn offline_resolution_uses_cached_metadata_and_artifacts() {
        let snap = SyncedRepositorySnapshot {
            config: RepositoryConfig {
                id: "cached".into(),
                name: "Cached".into(),
                description: None,
                url: "https://example.invalid".into(),
                repo_type: RepositoryType::Remote,
                enabled: true,
                priority: 10,
                auth: None,
                trust_policy: TrustPolicy::AllowUnverified,
                trusted_keys: HashMap::new(),
            },
            manifest: RepositoryManifest {
                schema_version: "1.0".into(),
                repository: RepositoryInfo {
                    id: "cached".into(),
                    name: "Cached".into(),
                    description: None,
                    publisher: None,
                },
                generated_at: "2026-11-28T00:00:00Z".into(),
                expires_at: None,
                index: crate::models::IndexRef {
                    url: "index.json".into(),
                    format: "json".into(),
                },
                signatures: vec![],
            },
            index: RegistryIndex {
                schema_version: "1.0".into(),
                extensions: vec![
                    IndexExtension {
                        id: "app.ext".into(),
                        name: "App".into(),
                        description: None,
                        publisher: None,
                        icon: None,
                        latest_version: "1.0.0".into(),
                        runtime: Some("quickjs".into()),
                        platforms: vec![],
                        categories: vec![],
                        media_types: vec![],
                        versions: vec![crate::models::IndexVersionEntry {
                            version: "1.0.0".into(),
                            manifest: None,
                            package: "app.uee".into(),
                            published_at: None,
                            checksum: None,
                            size: None,
                            api_version: None,
                            runtime: None,
                            platforms: vec![],
                            compatibility: None,
                            dependencies: vec![DependencySpec {
                                id: "lib.dep".into(),
                                version: "^1.0.0".into(),
                                optional: false,
                            }],
                            permissions: vec![],
                            channel: None,
                            yanked: false,
                        }],
                    },
                    IndexExtension {
                        id: "lib.dep".into(),
                        name: "Dep".into(),
                        description: None,
                        publisher: None,
                        icon: None,
                        latest_version: "1.2.0".into(),
                        runtime: Some("quickjs".into()),
                        platforms: vec![],
                        categories: vec![],
                        media_types: vec![],
                        versions: vec![crate::models::IndexVersionEntry {
                            version: "1.2.0".into(),
                            manifest: None,
                            package: "dep.uee".into(),
                            published_at: None,
                            checksum: None,
                            size: None,
                            api_version: None,
                            runtime: None,
                            platforms: vec![],
                            compatibility: None,
                            dependencies: vec![],
                            permissions: vec![],
                            channel: None,
                            yanked: false,
                        }],
                    },
                ],
                revocations: vec![],
            },
            signature_verified: false,
            trust_level: crate::models::TrustLevel::Unverified,
            base_url: "https://example.invalid".into(),
        };

        let snapshots = vec![snap];
        let resolver = DependencyResolver::new(&snapshots, None, false);

        let mut cached = HashSet::new();
        cached.insert(("app.ext".to_string(), "1.0.0".to_string()));
        // Missing lib.dep offline -> must fail
        assert!(matches!(
            resolver.resolve_offline("app.ext", "^1.0.0", &cached),
            Err(RepositoryError::MissingDependency { .. })
        ));

        // Add lib.dep to cache -> offline resolution succeeds
        cached.insert(("lib.dep".to_string(), "1.2.0".to_string()));
        let plan = resolver.resolve_offline("app.ext", "^1.0.0", &cached).unwrap();
        assert_eq!(plan.install_order.len(), 2);
        assert_eq!(plan.install_order[0].extension_id, "lib.dep");
        assert_eq!(plan.install_order[1].extension_id, "app.ext");
    }
}
