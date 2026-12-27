//! Static shared `.jar` ZIP magic-byte & SHA-256 package inspector for Kotatsu.

use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::path::{Component, Path};
use uee_adapter_api::PackageInspection;
use uee_core::UeeError;
use zip::ZipArchive;

/// Computes lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Checks standard PKZIP magic signatures (`PK\x03\x04`, `PK\x05\x06`, `PK\x07\x08`).
pub fn has_zip_signature(bytes: &[u8]) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    matches!(
        &bytes[..4],
        b"PK\x03\x04" | b"PK\x05\x06" | b"PK\x07\x08"
    )
}

fn validate_entry_path(raw_name: &str) -> Result<String, UeeError> {
    if raw_name.is_empty() || raw_name.contains('\0') {
        return Err(UeeError::Security(
            "ZIP entry path is empty or contains null byte".into(),
        ));
    }
    let normalized = raw_name.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(UeeError::Security(format!(
            "Zip Slip detected: absolute path '{raw_name}'"
        )));
    }
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(UeeError::Security(format!(
                    "Zip Slip detected in archive entry '{raw_name}'"
                )));
            }
        }
    }
    Ok(normalized)
}

/// Validates shared Kotatsu `.jar` ZIP magic bytes, archive integrity, and SHA-256.
pub fn inspect_kotatsu_package(
    bytes: &[u8],
    filename_hint: Option<&str>,
) -> Result<PackageInspection, UeeError> {
    let checksum_sha256 = sha256_hex(bytes);
    let format = filename_hint
        .and_then(|name| Path::new(name).extension().and_then(|e| e.to_str()))
        .map(|ext| ext.to_ascii_lowercase())
        .unwrap_or_else(|| "jar".to_string());

    if !has_zip_signature(bytes) {
        return Ok(PackageInspection {
            ecosystem_id: "kotatsu".to_string(),
            format,
            checksum_sha256,
            entrypoint: None,
            embedded_assets: Vec::new(),
            valid: false,
            warnings: vec!["Missing ZIP magic bytes (expected PK\\x03\\x04)".to_string()],
        });
    }

    let mut archive = match ZipArchive::new(Cursor::new(bytes)) {
        Ok(arch) => arch,
        Err(err) => {
            return Ok(PackageInspection {
                ecosystem_id: "kotatsu".to_string(),
                format,
                checksum_sha256,
                entrypoint: None,
                embedded_assets: Vec::new(),
                valid: false,
                warnings: vec![format!("Corrupt Kotatsu JAR archive: {err}")],
            });
        }
    };

    let mut embedded_assets = Vec::with_capacity(archive.len());
    let mut has_classes_dex = false;
    let mut has_jar_manifest = false;
    let mut has_kotatsu_parsers = false;

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| UeeError::Validation(format!("Failed reading ZIP entry #{i}: {e}")))?;
        let name = validate_entry_path(entry.name())?;
        if name == "classes.dex" {
            has_classes_dex = true;
        } else if name == "META-INF/MANIFEST.MF" {
            has_jar_manifest = true;
        }
        if name.starts_with("org/koitharu/kotatsu/parsers/") {
            has_kotatsu_parsers = true;
        }
        embedded_assets.push(name);
    }

    let entrypoint = if has_classes_dex {
        Some("classes.dex".to_string())
    } else if has_jar_manifest {
        Some("META-INF/MANIFEST.MF".to_string())
    } else {
        None
    };

    let mut warnings = Vec::new();
    if !has_classes_dex && !has_kotatsu_parsers && !has_jar_manifest {
        warnings.push(
            "Shared JAR does not contain classes.dex, META-INF/MANIFEST.MF, or kotatsu parsers"
                .to_string(),
        );
    }

    Ok(PackageInspection {
        ecosystem_id: "kotatsu".to_string(),
        format,
        checksum_sha256,
        entrypoint,
        embedded_assets,
        valid: true,
        warnings,
    })
}
