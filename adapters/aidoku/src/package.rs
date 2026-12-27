//! `.aix` ZIP archive inspector and extractor with anti-Zip Slip path validation.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use std::path::{Component, Path};
use uee_adapter_api::PackageInspection;
use uee_core::UeeError;
use zip::ZipArchive;

/// Extracted contents of an Aidoku `.aix` ZIP package.
#[derive(Debug, Clone)]
pub struct AixArchive {
    pub wasm_bytes: Vec<u8>,
    pub wasm_entry: String,
    pub source_json: Option<Value>,
    pub settings_json: Option<Value>,
    pub filters_json: Option<Value>,
    pub embedded_assets: Vec<String>,
    pub checksum_sha256: String,
}

/// Computes lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Validates that a ZIP archive entry path is safe against Zip Slip path traversal.
pub fn validate_zip_entry_path(raw_name: &str) -> Result<String, UeeError> {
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
    // Reject Windows drive prefixes such as `C:foo`
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(UeeError::Security(format!(
            "Zip Slip detected: drive-prefixed path '{raw_name}'"
        )));
    }

    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(_) => {}
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(UeeError::Security(format!(
                    "Zip Slip detected in archive entry '{raw_name}'"
                )));
            }
        }
    }

    Ok(normalized)
}

fn read_zip_entry_bytes<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    max_bytes: usize,
) -> Result<Vec<u8>, UeeError> {
    let mut file = archive
        .by_index(index)
        .map_err(|e| UeeError::Validation(format!("Failed reading ZIP entry #{index}: {e}")))?;
    if file.size() as usize > max_bytes {
        return Err(UeeError::QuotaExceeded(format!(
            "ZIP entry '{}' size ({} bytes) exceeds limit of {} bytes",
            file.name(),
            file.size(),
            max_bytes
        )));
    }
    let mut buf = Vec::with_capacity(file.size() as usize);
    file.read_to_end(&mut buf)
        .map_err(|e| UeeError::Validation(format!("Failed decompressing ZIP entry: {e}")))?;
    Ok(buf)
}

/// Inspects `.aix` package bytes without executing any WASM code.
pub fn inspect_aix_bytes(bytes: &[u8]) -> Result<PackageInspection, UeeError> {
    let checksum_sha256 = sha256_hex(bytes);
    let cursor = Cursor::new(bytes);
    let mut archive = match ZipArchive::new(cursor) {
        Ok(a) => a,
        Err(e) => {
            return Ok(PackageInspection {
                ecosystem_id: "aidoku".into(),
                format: "aix".into(),
                checksum_sha256,
                entrypoint: None,
                embedded_assets: Vec::new(),
                valid: false,
                warnings: vec![format!("Invalid .aix ZIP archive: {e}")],
            });
        }
    };

    let mut embedded_assets = Vec::new();
    let mut entrypoint: Option<String> = None;
    let mut has_source_json = false;
    let mut warnings = Vec::new();

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| UeeError::Validation(format!("Failed reading ZIP entry #{i}: {e}")))?;
        let raw_name = entry.name().to_string();
        let safe_name = validate_zip_entry_path(&raw_name)?;
        if entry.is_dir() {
            continue;
        }
        embedded_assets.push(safe_name.clone());

        let lower = safe_name.to_ascii_lowercase();
        if lower == "payload/main.wasm" {
            entrypoint = Some(safe_name);
        } else if lower.ends_with(".wasm") && entrypoint.is_none() {
            entrypoint = Some(safe_name);
        } else if lower == "payload/source.json" || lower == "source.json" {
            has_source_json = true;
        }
    }

    if entrypoint.is_none() {
        warnings.push("Missing Payload/*.wasm module in .aix archive".into());
    }
    if !has_source_json {
        warnings.push("Missing Payload/source.json in .aix archive".into());
    }

    Ok(PackageInspection {
        ecosystem_id: "aidoku".into(),
        format: "aix".into(),
        checksum_sha256,
        entrypoint: entrypoint.clone(),
        embedded_assets,
        valid: entrypoint.is_some(),
        warnings,
    })
}

/// Extracts `Payload/*.wasm`, `source.json`, `settings.json`, and `filters.json` from an `.aix` archive.
pub fn extract_aix_bytes(bytes: &[u8]) -> Result<AixArchive, UeeError> {
    const MAX_WASM_BYTES: usize = 32 * 1024 * 1024;
    const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;

    let checksum_sha256 = sha256_hex(bytes);
    let cursor = Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor)
        .map_err(|e| UeeError::Validation(format!("Invalid .aix ZIP archive: {e}")))?;

    let mut embedded_assets = Vec::new();
    let mut wasm_candidates: Vec<(usize, String)> = Vec::new();
    let mut source_idx: Option<usize> = None;
    let mut settings_idx: Option<usize> = None;
    let mut filters_idx: Option<usize> = None;

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| UeeError::Validation(format!("Failed reading ZIP entry #{i}: {e}")))?;
        let raw_name = entry.name().to_string();
        let safe_name = validate_zip_entry_path(&raw_name)?;
        if entry.is_dir() {
            continue;
        }
        embedded_assets.push(safe_name.clone());

        let lower = safe_name.to_ascii_lowercase();
        if lower.ends_with(".wasm") {
            wasm_candidates.push((i, safe_name));
        } else if lower == "payload/source.json"
            || (lower == "source.json" && source_idx.is_none())
        {
            source_idx = Some(i);
        } else if lower == "payload/settings.json"
            || (lower == "settings.json" && settings_idx.is_none())
        {
            settings_idx = Some(i);
        } else if lower == "payload/filters.json"
            || (lower == "filters.json" && filters_idx.is_none())
        {
            filters_idx = Some(i);
        }
    }

    // Prefer `Payload/main.wasm`, then any `Payload/*.wasm`, then any `*.wasm`.
    let (wasm_idx, wasm_entry) = wasm_candidates
        .iter()
        .find(|(_, name)| name.eq_ignore_ascii_case("payload/main.wasm"))
        .or_else(|| {
            wasm_candidates
                .iter()
                .find(|(_, name)| name.to_ascii_lowercase().starts_with("payload/"))
        })
        .or_else(|| wasm_candidates.first())
        .cloned()
        .ok_or_else(|| UeeError::Validation("No .wasm module found in .aix archive".into()))?;

    let wasm_bytes = read_zip_entry_bytes(&mut archive, wasm_idx, MAX_WASM_BYTES)?;

    let parse_opt_json = |archive: &mut ZipArchive<Cursor<&[u8]>>,
                          idx: Option<usize>,
                          label: &str|
     -> Result<Option<Value>, UeeError> {
        let Some(i) = idx else {
            return Ok(None);
        };
        let raw = read_zip_entry_bytes(archive, i, MAX_JSON_BYTES)?;
        let val = serde_json::from_slice(&raw)
            .map_err(|e| UeeError::Validation(format!("Invalid {label} in .aix: {e}")))?;
        Ok(Some(val))
    };

    let source_json = parse_opt_json(&mut archive, source_idx, "source.json")?;
    let settings_json = parse_opt_json(&mut archive, settings_idx, "settings.json")?;
    let filters_json = parse_opt_json(&mut archive, filters_idx, "filters.json")?;

    Ok(AixArchive {
        wasm_bytes,
        wasm_entry,
        source_json,
        settings_json,
        filters_json,
        embedded_assets,
        checksum_sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut writer = ZipWriter::new(Cursor::new(&mut buf));
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                writer.start_file(*name, opts).unwrap();
                writer.write_all(data).unwrap();
            }
            writer.finish().unwrap();
        }
        buf
    }

    #[test]
    fn extracts_valid_aix_archive() {
        let wasm = b"\x00asm\x01\x00\x00\x00";
        let source = br#"{"info":{"id":"en.demo","name":"Demo","version":1,"url":"https://example.com"}}"#;
        let settings = br#"[{"type":"switch","key":"nsfw","title":"NSFW","default":false}]"#;

        let aix = build_zip(&[
            ("Payload/main.wasm", wasm),
            ("Payload/source.json", source),
            ("Payload/settings.json", settings),
        ]);

        let inspection = inspect_aix_bytes(&aix).unwrap();
        assert!(inspection.valid);
        assert_eq!(inspection.ecosystem_id, "aidoku");
        assert_eq!(inspection.format, "aix");
        assert_eq!(inspection.entrypoint.as_deref(), Some("Payload/main.wasm"));
        assert!(inspection.warnings.is_empty());

        let extracted = extract_aix_bytes(&aix).unwrap();
        assert_eq!(extracted.wasm_bytes, wasm);
        assert_eq!(extracted.wasm_entry, "Payload/main.wasm");
        assert!(extracted.source_json.is_some());
        assert!(extracted.settings_json.is_some());
        assert!(extracted.filters_json.is_none());
    }

    #[test]
    fn rejects_zip_slip_traversal() {
        let aix = build_zip(&[("../../evil.wasm", b"\x00asm\x01\x00\x00\x00")]);
        let err = extract_aix_bytes(&aix).unwrap_err();
        assert!(matches!(err, UeeError::Security(_)));

        let err2 = inspect_aix_bytes(&aix).unwrap_err();
        assert!(matches!(err2, UeeError::Security(_)));
    }

    #[test]
    fn reports_missing_wasm_as_invalid_inspection() {
        let aix = build_zip(&[("Payload/source.json", b"{}")]);
        let inspection = inspect_aix_bytes(&aix).unwrap();
        assert!(!inspection.valid);
        assert!(inspection.entrypoint.is_none());
        assert!(!inspection.warnings.is_empty());
    }
}
