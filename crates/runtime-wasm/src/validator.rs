//! ADR-011 WASM/WASI Dependency & Capability Validator.
//!
//! Validates memory limits, fuel limits, WASI permissions, and allowed host functions
//! before module instantiation (ADR-011 Section 11.2).

use std::collections::{HashMap, HashSet};
use uee_core::UeeError;
use wasmtime::{ExternType, Module};

const WASM_PAGE_BYTES: u64 = 65_536;

/// Security and resource policy enforced on WASM/WASI modules before instantiation.
#[derive(Debug, Clone)]
pub struct WasmSecurityPolicy {
    pub max_memory_bytes: usize,
    pub max_fuel: u64,
    pub allow_wasi: bool,
    pub allowed_host_modules: HashSet<String>,
    pub allowed_host_functions: HashMap<String, HashSet<String>>,
    pub forbidden_wasi_functions: HashSet<String>,
}

impl Default for WasmSecurityPolicy {
    fn default() -> Self {
        let forbidden_wasi_functions = [
            "path_open",
            "path_create_directory",
            "path_unlink_file",
            "path_remove_directory",
            "path_rename",
            "sock_accept",
            "sock_recv",
            "sock_send",
            "sock_shutdown",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();

        Self {
            max_memory_bytes: 16 * 1024 * 1024,
            max_fuel: 1_000_000,
            allow_wasi: false,
            allowed_host_modules: HashSet::new(),
            allowed_host_functions: HashMap::new(),
            forbidden_wasi_functions,
        }
    }
}

/// Summary of validated WASM module capabilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmCapabilityReport {
    pub initial_memory_bytes: u64,
    pub max_declared_memory_bytes: Option<u64>,
    pub imported_functions: Vec<(String, String)>,
    pub uses_wasi: bool,
}

/// Validates WASM modules against `WasmSecurityPolicy` prior to instantiation.
pub struct WasmCapabilityValidator;

impl WasmCapabilityValidator {
    /// Inspects `module` imports, exports, memory requirements, and `fuel_limit`
    /// against `policy` before instantiation.
    pub fn validate_module(
        module: &Module,
        policy: &WasmSecurityPolicy,
        fuel_limit: u64,
    ) -> Result<WasmCapabilityReport, UeeError> {
        if fuel_limit == 0 || fuel_limit > policy.max_fuel {
            return Err(UeeError::QuotaExceeded(format!(
                "WASM fuel limit {fuel_limit} is outside allowed range 1..={}",
                policy.max_fuel
            )));
        }

        let mut initial_memory_bytes: u64 = 0;
        let mut max_declared_memory_bytes: Option<u64> = None;

        for export in module.exports() {
            if let ExternType::Memory(mem) = export.ty() {
                let min_bytes = mem.minimum().saturating_mul(WASM_PAGE_BYTES);
                initial_memory_bytes = initial_memory_bytes.max(min_bytes);
                if let Some(max_pages) = mem.maximum() {
                    let max_b = max_pages.saturating_mul(WASM_PAGE_BYTES);
                    max_declared_memory_bytes = Some(
                        max_declared_memory_bytes
                            .map_or(max_b, |prev| prev.max(max_b)),
                    );
                }
                if min_bytes > policy.max_memory_bytes as u64 {
                    return Err(UeeError::QuotaExceeded(format!(
                        "WASM exported memory '{}' requests {} bytes, exceeding limit of {} bytes",
                        export.name(),
                        min_bytes,
                        policy.max_memory_bytes
                    )));
                }
            }
        }

        let mut imported_functions = Vec::new();
        let mut uses_wasi = false;

        for import in module.imports() {
            let mod_name = import.module();
            let field_name = import.name();

            if let ExternType::Memory(mem) = import.ty() {
                let min_bytes = mem.minimum().saturating_mul(WASM_PAGE_BYTES);
                initial_memory_bytes = initial_memory_bytes.max(min_bytes);
                if min_bytes > policy.max_memory_bytes as u64 {
                    return Err(UeeError::QuotaExceeded(format!(
                        "WASM imported memory '{mod_name}.{field_name}' requests {} bytes, exceeding limit of {} bytes",
                        min_bytes,
                        policy.max_memory_bytes
                    )));
                }
            }

            let is_wasi = mod_name.starts_with("wasi_") || mod_name.starts_with("wasi:");
            if is_wasi {
                uses_wasi = true;
                if !policy.allow_wasi {
                    return Err(UeeError::PermissionDenied(format!(
                        "WASI import '{mod_name}.{field_name}' is denied by WASM security policy"
                    )));
                }
                if policy.forbidden_wasi_functions.contains(field_name) {
                    return Err(UeeError::PermissionDenied(format!(
                        "WASI function '{mod_name}.{field_name}' is forbidden without explicit filesystem/network capability"
                    )));
                }
                if let Some(allowed) = policy.allowed_host_functions.get(mod_name) {
                    if !allowed.contains(field_name) {
                        return Err(UeeError::PermissionDenied(format!(
                            "WASI function '{mod_name}.{field_name}' is not in the allowed host function set"
                        )));
                    }
                }
            } else {
                if !policy.allowed_host_modules.contains(mod_name) {
                    return Err(UeeError::Security(format!(
                        "Unauthorized host module import '{mod_name}.{field_name}'"
                    )));
                }
                if let Some(allowed) = policy.allowed_host_functions.get(mod_name) {
                    if !allowed.contains(field_name) {
                        return Err(UeeError::PermissionDenied(format!(
                            "Host function '{mod_name}.{field_name}' is not permitted"
                        )));
                    }
                }
            }

            if matches!(import.ty(), ExternType::Func(_)) {
                imported_functions.push((mod_name.to_string(), field_name.to_string()));
            }
        }

        Ok(WasmCapabilityReport {
            initial_memory_bytes,
            max_declared_memory_bytes,
            imported_functions,
            uses_wasi,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasmtime::{Config, Engine};

    fn test_engine() -> Engine {
        let mut cfg = Config::new();
        cfg.consume_fuel(true);
        Engine::new(&cfg).unwrap()
    }

    #[test]
    fn rejects_excessive_memory_and_unauthorized_imports() {
        let engine = test_engine();

        // Module declaring 300 pages (~19.6 MiB > 16 MiB default limit).
        let big_mem_wat = r#"(module (memory (export "mem") 300))"#;
        let big_mem_mod = Module::new(&engine, big_mem_wat).unwrap();
        let err = WasmCapabilityValidator::validate_module(
            &big_mem_mod,
            &WasmSecurityPolicy::default(),
            100_000,
        )
        .unwrap_err();
        assert!(matches!(err, UeeError::QuotaExceeded(_)));

        // Module importing forbidden WASI path_open.
        let wasi_wat = r#"(module (import "wasi_snapshot_preview1" "path_open" (func (param i32) (result i32))))"#;
        let wasi_mod = Module::new(&engine, wasi_wat).unwrap();
        let err_wasi_denied = WasmCapabilityValidator::validate_module(
            &wasi_mod,
            &WasmSecurityPolicy::default(),
            100_000,
        )
        .unwrap_err();
        assert!(matches!(err_wasi_denied, UeeError::PermissionDenied(_)));

        // Even with allow_wasi=true, path_open is blocked by forbidden_wasi_functions.
        let mut policy = WasmSecurityPolicy {
            allow_wasi: true,
            ..Default::default()
        };
        let err_path_open =
            WasmCapabilityValidator::validate_module(&wasi_mod, &policy, 100_000).unwrap_err();
        assert!(matches!(err_path_open, UeeError::PermissionDenied(_)));

        // Permitted WASI clock_time_get passes when allow_wasi=true.
        let safe_wasi_wat = r#"(module (import "wasi_snapshot_preview1" "clock_time_get" (func (param i32 i64 i32) (result i32))))"#;
        let safe_wasi_mod = Module::new(&engine, safe_wasi_wat).unwrap();
        policy.allowed_host_functions.insert(
            "wasi_snapshot_preview1".into(),
            ["clock_time_get".to_string()].into_iter().collect(),
        );
        let report =
            WasmCapabilityValidator::validate_module(&safe_wasi_mod, &policy, 100_000).unwrap();
        assert!(report.uses_wasi);
        assert_eq!(report.imported_functions.len(), 1);
    }

    #[test]
    fn rejects_invalid_fuel_limit() {
        let engine = test_engine();
        let mod_minimal = Module::new(&engine, "(module)").unwrap();
        let err = WasmCapabilityValidator::validate_module(
            &mod_minimal,
            &WasmSecurityPolicy::default(),
            0,
        )
        .unwrap_err();
        assert!(matches!(err, UeeError::QuotaExceeded(_)));
    }
}
