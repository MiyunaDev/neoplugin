//! Secure .mpk / .uee (ZIP) package unpacker compatible with @miyuna/plugin-cli and ADR-007/008,
//! plus ADR-011 Dependency Manifest, Lockfile, Transactional Installer, and Garbage Collector.

pub mod gc;
pub mod installer;
pub mod lockfile;
pub mod manifest;

pub use gc::{DependencyGarbageCollector, GcReport};
pub use installer::{
    ArtifactPayload, DependencyInstaller, InstallTransactionResult, StagedArtifact,
};
pub use lockfile::{
    DependencyScope, LockedDependency, Lockfile, LockfileRuntime, LOCKFILE_VERSION,
};
pub use manifest::{
    DependencyCategory, DependencyDeclaration, DependencyManifest, DependencyManifestParser,
    RuntimeRequirement,
};

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use uee_core::{is_safe_relative_path, PluginManifest, UeeError};
use zip::ZipArchive;

/// Default maximum number of files allowed in an extension archive (ADR-007 Section 12.1).
pub const DEFAULT_MAX_FILES: usize = 2048;
/// Default maximum total uncompressed size allowed (100 MiB, ADR-007 Section 12.1).
pub const DEFAULT_MAX_TOTAL_BYTES: u64 = 100 * 1024 * 1024;
/// Default maximum single uncompressed file size allowed (25 MiB, ADR-007 Section 12.1).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct UnpackOptions<'a> {
    pub verify_checksums: bool,
    pub public_key_bytes: Option<&'a [u8; 32]>,
    pub require_signature: bool,
    pub max_files: usize,
    pub max_total_bytes: u64,
    pub max_file_bytes: u64,
}

impl Default for UnpackOptions<'_> {
    fn default() -> Self {
        Self {
            verify_checksums: false,
            public_key_bytes: None,
            require_signature: false,
            max_files: DEFAULT_MAX_FILES,
            max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
        }
    }
}

#[derive(Debug, Clone)]
pub struct UnpackResult {
    pub manifest: PluginManifest,
    pub destination_dir: PathBuf,
    pub checksums_verified: bool,
    pub signature_verified: bool,
    pub file_count: usize,
}

pub fn unpack_mpk_bytes(
    archive_bytes: &[u8],
    destination_dir: &Path,
    options: &UnpackOptions<'_>,
) -> Result<UnpackResult, UeeError> {
    let cursor = Cursor::new(archive_bytes);
    let mut archive = ZipArchive::new(cursor)
        .map_err(|e| UeeError::Validation(format!("Invalid .mpk ZIP archive: {e}")))?;

    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut total_bytes: u64 = 0;

    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .map_err(|e| UeeError::Validation(format!("Failed reading ZIP entry #{idx}: {e}")))?;

        let raw_name = entry.name().replace('\\', "/");
        if raw_name.ends_with('/') {
            continue;
        }
        if !is_safe_relative_path(&raw_name) {
            return Err(UeeError::Security(format!(
                "Directory traversal attempt detected (Zip Slip): '{raw_name}'"
            )));
        }
        let normalized_name = raw_name
            .split('/')
            .filter(|seg| !seg.is_empty() && *seg != ".")
            .collect::<Vec<_>>()
            .join("/");
        if normalized_name.is_empty() {
            continue;
        }

        // Reject symbolic links (Unix S_IFLNK = 0o120000).
        if entry.is_symlink() || entry.unix_mode().is_some_and(|m| (m & 0o170000) == 0o120000) {
            return Err(UeeError::Security(format!(
                "Symbolic link entry is not permitted in archive: '{raw_name}'"
            )));
        }

        if files.contains_key(&normalized_name) {
            return Err(UeeError::Security(format!(
                "Duplicate ZIP entry detected: '{normalized_name}'"
            )));
        }

        if files.len() >= options.max_files {
            return Err(UeeError::Security(format!(
                "Archive exceeds maximum file count limit ({})",
                options.max_files
            )));
        }

        if entry.size() > options.max_file_bytes {
            return Err(UeeError::Security(format!(
                "Archive entry '{raw_name}' exceeds maximum file size ({} > {} bytes)",
                entry.size(),
                options.max_file_bytes
            )));
        }

        // Read bounded by max_file_bytes + 1 to defend against lying ZIP headers (decompression bomb).
        let mut buf = Vec::new();
        entry
            .take(options.max_file_bytes.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|e| UeeError::Validation(format!("Failed decompressing '{raw_name}': {e}")))?;

        if (buf.len() as u64) > options.max_file_bytes {
            return Err(UeeError::Security(format!(
                "Decompressed entry '{raw_name}' exceeds maximum file size ({} bytes)",
                options.max_file_bytes
            )));
        }

        total_bytes = total_bytes.saturating_add(buf.len() as u64);
        if total_bytes > options.max_total_bytes {
            return Err(UeeError::Security(format!(
                "Archive total decompressed size exceeds limit ({} > {} bytes)",
                total_bytes, options.max_total_bytes
            )));
        }

        files.insert(normalized_name, buf);
    }

    let (manifest_name, manifest_bytes) = if let Some(b) = files.get("plugin.json") {
        ("plugin.json", b)
    } else if let Some(b) = files.get("manifest.json") {
        ("manifest.json", b)
    } else {
        return Err(UeeError::Validation(
            "Package missing mandatory 'plugin.json' or 'manifest.json'".into(),
        ));
    };

    let manifest_str = std::str::from_utf8(manifest_bytes)
        .map_err(|e| UeeError::Validation(format!("{manifest_name} is not valid UTF-8: {e}")))?;
    let manifest = PluginManifest::parse_json(manifest_str)?;

    let mut checksums_verified = false;
    let checksums_bytes = files.get("checksums.json");

    if options.verify_checksums {
        let cs_bytes = checksums_bytes.ok_or_else(|| {
            UeeError::Integrity("Checksum verification enabled but 'checksums.json' is missing".into())
        })?;
        let checksums: HashMap<String, String> = serde_json::from_slice(cs_bytes)
            .map_err(|e| UeeError::Integrity(format!("Invalid checksums.json: {e}")))?;

        for (name, data) in &files {
            if name == "checksums.json" || name == "signature.sig" {
                continue;
            }
            if let Some(expected_hex) = checksums.get(name) {
                let actual_hex = hex::encode(Sha256::digest(data));
                if &actual_hex != expected_hex {
                    return Err(UeeError::Integrity(format!(
                        "SHA-256 mismatch for '{name}': expected {expected_hex}, got {actual_hex}"
                    )));
                }
            }
        }
        checksums_verified = true;
    }

    let mut signature_verified = false;
    let sig_bytes = files.get("signature.sig");
    if options.require_signature && sig_bytes.is_none() {
        return Err(UeeError::Security(
            "Signature verification required, but 'signature.sig' is missing".into(),
        ));
    }

    if let (Some(sig_raw), Some(pk_bytes)) = (sig_bytes, options.public_key_bytes) {
        let cs_bytes = checksums_bytes.ok_or_else(|| {
            UeeError::Integrity("Cannot verify signature: 'checksums.json' is missing".into())
        })?;
        let verifying_key = VerifyingKey::from_bytes(pk_bytes)
            .map_err(|e| UeeError::Security(format!("Invalid Ed25519 public key: {e}")))?;
        let signature = Signature::from_slice(sig_raw)
            .map_err(|e| UeeError::Integrity(format!("Invalid Ed25519 signature bytes: {e}")))?;
        verifying_key
            .verify(cs_bytes, &signature)
            .map_err(|_| UeeError::Integrity("Ed25519 signature verification failed".into()))?;
        signature_verified = true;
    }

    fs::create_dir_all(destination_dir)
        .map_err(|e| UeeError::Internal(format!("Failed creating destination dir: {e}")))?;
    let canonical_dest = fs::canonicalize(destination_dir)
        .map_err(|e| UeeError::Internal(format!("Failed canonicalizing destination dir: {e}")))?;

    for (rel_path, data) in &files {
        let target = destination_dir.join(rel_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| UeeError::Internal(format!("Failed creating parent dir: {e}")))?;
            let canonical_parent = fs::canonicalize(parent).map_err(|e| {
                UeeError::Internal(format!("Failed canonicalizing parent dir: {e}"))
            })?;
            if !canonical_parent.starts_with(&canonical_dest) {
                return Err(UeeError::Security(format!(
                    "Resolved path escapes plugin directory: '{rel_path}'"
                )));
            }
        }
        fs::write(&target, data)
            .map_err(|e| UeeError::Internal(format!("Failed writing '{rel_path}': {e}")))?;
    }

    Ok(UnpackResult {
        manifest,
        destination_dir: destination_dir.to_path_buf(),
        checksums_verified,
        signature_verified,
        file_count: files.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn sample_manifest() -> &'static [u8] {
        br#"{
            "id": "org.miyunadev.demo",
            "name": "Demo Plugin",
            "version": "1.0.0",
            "engines": { "miyuna": ">=1.0.0" },
            "artifact": { "type": "quickjs-module", "entry": "dist/worker.js" }
        }"#
    }

    fn build_test_mpk(entries: Vec<(&str, &[u8])>, include_checksums: bool) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            let mut checksums = HashMap::new();
            for (name, content) in &entries {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(content).unwrap();
                checksums.insert((*name).to_string(), hex::encode(Sha256::digest(content)));
            }
            if include_checksums {
                let cs_json = serde_json::to_vec(&checksums).unwrap();
                zip.start_file("checksums.json", opts).unwrap();
                zip.write_all(&cs_json).unwrap();
            }
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn unpacks_valid_mpk_and_verifies_checksums() {
        let mpk = build_test_mpk(
            vec![
                ("plugin.json", sample_manifest()),
                ("dist/worker.js", b"console.log('ok');"),
            ],
            true,
        );
        let dir = tempdir().unwrap();
        let res = unpack_mpk_bytes(
            &mpk,
            dir.path(),
            &UnpackOptions {
                verify_checksums: true,
                ..Default::default()
            },
        )
        .expect("should unpack valid .mpk");

        assert!(res.checksums_verified);
        assert_eq!(res.manifest.id, "org.miyunadev.demo");
        assert!(dir.path().join("dist/worker.js").exists());
    }

    #[test]
    fn unpacks_uee_manifest_json_when_plugin_json_absent() {
        let mpk = build_test_mpk(
            vec![
                ("manifest.json", sample_manifest()),
                ("dist/worker.js", b"console.log('uee');"),
            ],
            false,
        );
        let dir = tempdir().unwrap();
        let res = unpack_mpk_bytes(&mpk, dir.path(), &UnpackOptions::default())
            .expect("should unpack archive with manifest.json");
        assert_eq!(res.manifest.id, "org.miyunadev.demo");
    }

    #[test]
    fn blocks_zip_slip_traversal() {
        let mpk = build_test_mpk(vec![("../../evil.js", b"pwned")], false);
        let dir = tempdir().unwrap();
        let err = unpack_mpk_bytes(&mpk, dir.path(), &UnpackOptions::default()).unwrap_err();
        assert!(matches!(err, UeeError::Security(_)));
    }

    #[test]
    fn rejects_duplicate_zip_entries() {
        let mpk = build_test_mpk(
            vec![
                ("plugin.json", sample_manifest()),
                ("dist/worker.js", b"console.log('first');"),
                ("./dist/worker.js", b"console.log('second');"),
            ],
            false,
        );
        let dir = tempdir().unwrap();
        let err = unpack_mpk_bytes(&mpk, dir.path(), &UnpackOptions::default()).unwrap_err();
        assert!(matches!(err, UeeError::Security(_)));
        assert!(err.to_string().contains("Duplicate ZIP entry"));
    }

    #[test]
    fn rejects_decompression_bomb_limits() {
        let big_payload = vec![b'A'; 4096];
        let mpk = build_test_mpk(
            vec![
                ("plugin.json", sample_manifest()),
                ("dist/worker.js", &big_payload),
            ],
            false,
        );
        let dir = tempdir().unwrap();

        // Exceeds max_file_bytes
        let err_file = unpack_mpk_bytes(
            &mpk,
            dir.path(),
            &UnpackOptions {
                max_file_bytes: 1024,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(matches!(err_file, UeeError::Security(_)));

        // Exceeds max_total_bytes
        let err_total = unpack_mpk_bytes(
            &mpk,
            dir.path(),
            &UnpackOptions {
                max_file_bytes: 10_000,
                max_total_bytes: 2048,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(matches!(err_total, UeeError::Security(_)));

        // Exceeds max_files
        let err_count = unpack_mpk_bytes(
            &mpk,
            dir.path(),
            &UnpackOptions {
                max_files: 1,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(matches!(err_count, UeeError::Security(_)));
    }
}
