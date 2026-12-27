//! Extension discovery, search, and multi-repository conflict resolution (ADR-008 Section 10, 11).

use crate::error::RepositoryError;
use crate::manager::{RepositoryManager, SyncedRepositorySnapshot};
use crate::models::{
    Category, ExtensionListing, ExtensionVersion, IndexExtension, SearchOptions, TrustLevel,
};
use crate::resolver::{to_extension_version, VersionResolver};
use semver::Version;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Discovers extensions across synced repositories with ADR-008 Section 11 conflict resolution.
pub struct ExtensionDiscovery {
    manager: Arc<RepositoryManager>,
}

impl ExtensionDiscovery {
    pub fn new(manager: Arc<RepositoryManager>) -> Self {
        Self { manager }
    }

    /// Searches enabled repositories, preserving `repository_id` provenance and resolving
    /// multi-repository conflicts by: explicit repo -> trust -> signature -> compatibility -> semver -> priority.
    pub async fn search(
        &self,
        query: &str,
        options: &SearchOptions,
    ) -> Result<Vec<ExtensionListing>, RepositoryError> {
        let snapshots = self.manager.synced_snapshots().await;
        Ok(search_snapshots(&snapshots, query, options))
    }

    /// Returns details for a specific extension ID, optionally pinned to `repository_id`.
    pub async fn get_details(
        &self,
        extension_id: &str,
        repository_id: Option<&str>,
    ) -> Result<ExtensionListing, RepositoryError> {
        let snapshots = self.manager.synced_snapshots().await;
        let options = SearchOptions {
            repository_id: repository_id.map(ToString::to_string),
            include_unverified: true,
            ..Default::default()
        };

        let results = search_snapshots(&snapshots, "", &options);
        results
            .into_iter()
            .find(|l| l.id == extension_id)
            .ok_or_else(|| RepositoryError::ExtensionNotFound(extension_id.to_string()))
    }

    /// Returns all available versions for `extension_id` (optionally filtered by `repository_id`),
    /// sorted by semantic version descending, with revocation metadata attached.
    pub async fn get_versions(
        &self,
        extension_id: &str,
        repository_id: Option<&str>,
    ) -> Result<Vec<ExtensionVersion>, RepositoryError> {
        let snapshots = self.manager.synced_snapshots().await;
        let mut versions = Vec::new();

        for snap in &snapshots {
            if let Some(target_repo) = repository_id {
                if snap.config.id != target_repo {
                    continue;
                }
            }
            if let Some(ext) = snap.index.extensions.iter().find(|e| e.id == extension_id) {
                for v in &ext.versions {
                    let revoked = VersionResolver::check_revocation(
                        extension_id,
                        &v.version,
                        &snap.index.revocations,
                    )
                    .cloned();
                    versions.push(to_extension_version(ext, v, &snap.config.id, revoked));
                }
            }
        }

        if versions.is_empty() {
            return Err(RepositoryError::ExtensionNotFound(extension_id.to_string()));
        }

        versions.sort_by(|a, b| {
            let va = Version::parse(&a.version).ok();
            let vb = Version::parse(&b.version).ok();
            vb.cmp(&va)
        });

        Ok(versions)
    }

    /// Aggregates all categories across enabled repositories.
    pub async fn get_categories(&self) -> Result<Vec<Category>, RepositoryError> {
        let snapshots = self.manager.synced_snapshots().await;
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();

        for snap in &snapshots {
            for ext in &snap.index.extensions {
                for cat in &ext.categories {
                    *counts.entry(cat.clone()).or_insert(0) += 1;
                }
            }
        }

        Ok(counts
            .into_iter()
            .map(|(id, count)| Category {
                name: id.clone(),
                id,
                count,
            })
            .collect())
    }
}

struct Candidate<'a> {
    snap: &'a SyncedRepositorySnapshot,
    ext: &'a IndexExtension,
    compatible: bool,
    parsed_latest: Option<Version>,
}

fn search_snapshots(
    snapshots: &[SyncedRepositorySnapshot],
    query: &str,
    options: &SearchOptions,
) -> Vec<ExtensionListing> {
    let q = query.trim().to_lowercase();
    let mut grouped: HashMap<&str, Vec<Candidate<'_>>> = HashMap::new();

    for snap in snapshots {
        if let Some(ref target_repo) = options.repository_id {
            if &snap.config.id != target_repo {
                continue;
            }
        }

        if !options.include_unverified
            && matches!(snap.trust_level, TrustLevel::Unverified | TrustLevel::Untrusted | TrustLevel::Revoked)
        {
            continue;
        }

        for ext in &snap.index.extensions {
            if !matches_query(ext, &q) || !matches_filters(ext, options) {
                continue;
            }

            let compatible = check_extension_compatibility(ext, options.engine_version.as_deref());
            if options.compatible_only && !compatible {
                continue;
            }

            let parsed_latest = Version::parse(&ext.latest_version).ok();
            grouped.entry(ext.id.as_str()).or_default().push(Candidate {
                snap,
                ext,
                compatible,
                parsed_latest,
            });
        }
    }

    let mut listings = Vec::with_capacity(grouped.len());
    for (_ext_id, mut candidates) in grouped {
        // Sort candidates according to ADR-008 Section 11 priority rules (best candidate first):
        // 1. Explicit repository selected by user
        // 2. Trust level
        // 3. Signature validity
        // 4. Compatibility
        // 5. Version (higher semver)
        // 6. Repository priority (higher value)
        candidates.sort_by(|a, b| {
            let explicit_a = options
                .repository_id
                .as_deref()
                .map(|r| r == a.snap.config.id)
                .unwrap_or(false);
            let explicit_b = options
                .repository_id
                .as_deref()
                .map(|r| r == b.snap.config.id)
                .unwrap_or(false);

            explicit_b
                .cmp(&explicit_a)
                .then_with(|| b.snap.trust_level.cmp(&a.snap.trust_level))
                .then_with(|| b.snap.signature_verified.cmp(&a.snap.signature_verified))
                .then_with(|| b.compatible.cmp(&a.compatible))
                .then_with(|| b.parsed_latest.cmp(&a.parsed_latest))
                .then_with(|| b.snap.config.priority.cmp(&a.snap.config.priority))
                .then_with(|| a.snap.config.id.cmp(&b.snap.config.id))
        });

        let winner = &candidates[0];
        let conflicts: Vec<String> = candidates[1..]
            .iter()
            .map(|c| c.snap.config.id.clone())
            .collect();

        let runtime = winner
            .ext
            .runtime
            .clone()
            .or_else(|| {
                winner
                    .ext
                    .versions
                    .first()
                    .and_then(|v| v.runtime.clone())
            })
            .unwrap_or_else(|| "unknown".to_string());

        listings.push(ExtensionListing {
            id: winner.ext.id.clone(),
            name: winner.ext.name.clone(),
            description: winner.ext.description.clone(),
            publisher: winner.ext.publisher.clone(),
            icon: winner.ext.icon.clone(),
            latest_version: winner.ext.latest_version.clone(),
            repository_id: winner.snap.config.id.clone(),
            runtime,
            platforms: winner.ext.platforms.clone(),
            categories: winner.ext.categories.clone(),
            trust_level: winner.snap.trust_level,
            signature_verified: winner.snap.signature_verified,
            repository_priority: winner.snap.config.priority,
            conflicts,
        });
    }

    listings.sort_by(|a, b| {
        b.repository_priority
            .cmp(&a.repository_priority)
            .then_with(|| a.name.cmp(&b.name))
    });
    listings
}

fn matches_query(ext: &IndexExtension, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    ext.id.to_lowercase().contains(query_lower)
        || ext.name.to_lowercase().contains(query_lower)
        || ext
            .description
            .as_deref()
            .map(|d| d.to_lowercase().contains(query_lower))
            .unwrap_or(false)
        || ext
            .publisher
            .as_deref()
            .map(|p| p.to_lowercase().contains(query_lower))
            .unwrap_or(false)
}

fn matches_filters(ext: &IndexExtension, options: &SearchOptions) -> bool {
    if let Some(ref cat) = options.category {
        if !ext.categories.iter().any(|c| c.eq_ignore_ascii_case(cat)) {
            return false;
        }
    }
    if let Some(ref rt) = options.runtime {
        let ext_rt = ext
            .runtime
            .as_deref()
            .or_else(|| ext.versions.first().and_then(|v| v.runtime.as_deref()));
        if !ext_rt.map(|r| r.eq_ignore_ascii_case(rt)).unwrap_or(false) {
            return false;
        }
    }
    if let Some(ref mt) = options.media_type {
        if !ext.media_types.iter().any(|m| m.eq_ignore_ascii_case(mt)) {
            return false;
        }
    }
    if let Some(ref plat) = options.platform {
        if !ext.platforms.iter().any(|p| p.eq_ignore_ascii_case(plat)) {
            return false;
        }
    }
    if let Some(ref pub_filter) = options.publisher {
        if !ext
            .publisher
            .as_deref()
            .map(|p| p.eq_ignore_ascii_case(pub_filter))
            .unwrap_or(false)
        {
            return false;
        }
    }
    true
}

fn check_extension_compatibility(ext: &IndexExtension, engine_version: Option<&str>) -> bool {
    let Some(eng) = engine_version else {
        return true;
    };
    if ext.versions.is_empty() {
        return true;
    }
    ext.versions.iter().any(|v| {
        VersionResolver::is_compatible(v.compatibility.as_ref(), eng).unwrap_or(false)
    })
}
