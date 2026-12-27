//! ADR-014 Compatibility & Runtime Conformance Testing Framework for UEE.

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

/// Classification of an individual test outcome (ADR-014 §18.4).
///
/// `Unsupported` and `Skipped` are NEVER counted as `Pass`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TestStatus {
    Pass,
    Fail,
    Error,
    Skipped,
    Unsupported,
}

/// Individual test case record included in a conformance report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestCaseResult {
    pub name: String,
    pub suite: String,
    pub status: TestStatus,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Summary counts and metadata for a conformance test run (ADR-014 §19).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    pub execution_id: String,
    pub engine_version: String,
    pub api_version: String,
    pub runtime: String,
    pub platform: String,
    pub architecture: String,
    pub suite: String,
    pub passed_count: usize,
    pub failed_count: usize,
    pub error_count: usize,
    pub skipped_count: usize,
    pub unsupported_count: usize,
    pub duration_ms: u64,
    pub cases: Vec<TestCaseResult>,
}

impl TestReport {
    /// Returns true only if there are zero failures and zero execution errors.
    /// Note: `unsupported_count` is tracked separately and never folded into `passed_count`.
    pub fn has_no_failures(&self) -> bool {
        self.failed_count == 0 && self.error_count == 0
    }

    /// Returns true only when every test passed and nothing was unsupported, failed, or errored.
    pub fn is_fully_compatible(&self) -> bool {
        self.has_no_failures() && self.unsupported_count == 0 && self.passed_count > 0
    }
}

/// Builder and serializer for ADR-014 JSON and JUnit XML test reports.
#[derive(Debug, Clone)]
pub struct TestReportGenerator {
    execution_id: String,
    engine_version: String,
    api_version: String,
    runtime: String,
    suite: String,
    cases: Vec<TestCaseResult>,
}

impl TestReportGenerator {
    pub fn new(
        suite: impl Into<String>,
        runtime: impl Into<String>,
        engine_version: impl Into<String>,
        api_version: impl Into<String>,
    ) -> Self {
        Self {
            execution_id: uuid::Uuid::new_v4().to_string(),
            engine_version: engine_version.into(),
            api_version: api_version.into(),
            runtime: runtime.into(),
            suite: suite.into(),
            cases: Vec::new(),
        }
    }

    pub fn record(&mut self, case: TestCaseResult) {
        self.cases.push(case);
    }

    pub fn build(&self) -> TestReport {
        let mut passed_count = 0;
        let mut failed_count = 0;
        let mut error_count = 0;
        let mut skipped_count = 0;
        let mut unsupported_count = 0;
        let mut duration_ms = 0;

        for c in &self.cases {
            duration_ms += c.duration_ms;
            match c.status {
                TestStatus::Pass => passed_count += 1,
                TestStatus::Fail => failed_count += 1,
                TestStatus::Error => error_count += 1,
                TestStatus::Skipped => skipped_count += 1,
                TestStatus::Unsupported => unsupported_count += 1,
            }
        }

        TestReport {
            execution_id: self.execution_id.clone(),
            engine_version: self.engine_version.clone(),
            api_version: self.api_version.clone(),
            runtime: self.runtime.clone(),
            platform: std::env::consts::OS.to_string(),
            architecture: std::env::consts::ARCH.to_string(),
            suite: self.suite.clone(),
            passed_count,
            failed_count,
            error_count,
            skipped_count,
            unsupported_count,
            duration_ms,
            cases: self.cases.clone(),
        }
    }

    /// Serializes the conformance report as machine-readable JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.build())
    }

    /// Serializes the conformance report as JUnit XML for CI integration.
    ///
    /// `Unsupported` and `Skipped` cases are emitted as `<skipped .../>` with explicit
    /// status types so CI systems never count them as passing tests.
    pub fn to_junit_xml(&self) -> String {
        let report = self.build();
        let total = report.cases.len();
        let skipped_total = report.skipped_count + report.unsupported_count;
        let mut xml = String::new();
        let _ = writeln!(xml, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
        let _ = writeln!(
            xml,
            r#"<testsuite name="{}" tests="{}" failures="{}" errors="{}" skipped="{}" time="{:.3}">"#,
            xml_escape(&report.suite),
            total,
            report.failed_count,
            report.error_count,
            skipped_total,
            report.duration_ms as f64 / 1000.0,
        );

        for c in &report.cases {
            let _ = write!(
                xml,
                r#"  <testcase classname="{}" name="{}" time="{:.3}">"#,
                xml_escape(&c.suite),
                xml_escape(&c.name),
                c.duration_ms as f64 / 1000.0,
            );
            match c.status {
                TestStatus::Pass => {}
                TestStatus::Fail => {
                    let msg = c.message.as_deref().unwrap_or("Assertion failed");
                    let _ = write!(xml, r#"<failure message="{}"/>"#, xml_escape(msg));
                }
                TestStatus::Error => {
                    let msg = c.message.as_deref().unwrap_or("Execution error");
                    let _ = write!(xml, r#"<error message="{}"/>"#, xml_escape(msg));
                }
                TestStatus::Skipped => {
                    let msg = c.message.as_deref().unwrap_or("SKIPPED");
                    let _ = write!(xml, r#"<skipped type="SKIPPED" message="{}"/>"#, xml_escape(msg));
                }
                TestStatus::Unsupported => {
                    let msg = c.message.as_deref().unwrap_or("UNSUPPORTED capability");
                    let _ = write!(
                        xml,
                        r#"<skipped type="UNSUPPORTED" message="{}"/>"#,
                        xml_escape(msg)
                    );
                }
            }
            let _ = writeln!(xml, "</testcase>");
        }
        let _ = writeln!(xml, "</testsuite>");
        xml
    }
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use tempfile::tempdir;
    use uee_auth::{AuthenticationResult, AuthenticationState};
    use uee_broker::{CapabilityBroker, JsonRpcResponse};
    use uee_cap_source::{Chapter, Content, Media, MediaDetail};
    use uee_core::{BrokerErrorCode, PluginManifest};
    use uee_network::NetworkClientManager;
    use uee_permissions::PermissionStore;
    use uee_runtime_manager::RuntimeManager;
    use uee_runtime_quickjs::QuickJsRuntime;
    use uee_runtime_wasm::WasmRuntime;
    use uee_storage::UeeStorage;

    fn fixtures_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("fixtures")
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct SearchFixture {
        items: Vec<Media>,
        has_next_page: bool,
    }

    #[test]
    fn report_generator_never_counts_unsupported_as_pass() {
        let mut gen = TestReportGenerator::new("runtime-conformance", "quickjs", "0.1.0", "1.0.0");
        gen.record(TestCaseResult {
            name: "loads_module".into(),
            suite: "quickjs".into(),
            status: TestStatus::Pass,
            duration_ms: 12,
            message: None,
        });
        gen.record(TestCaseResult {
            name: "nodejs_fs_require".into(),
            suite: "quickjs".into(),
            status: TestStatus::Unsupported,
            duration_ms: 2,
            message: Some("Node.js 'fs' module is not supported in QuickJS".into()),
        });
        gen.record(TestCaseResult {
            name: "optional_jvm_check".into(),
            suite: "quickjs".into(),
            status: TestStatus::Skipped,
            duration_ms: 0,
            message: Some("JVM runtime not enabled".into()),
        });

        let report = gen.build();
        assert_eq!(report.passed_count, 1);
        assert_eq!(report.unsupported_count, 1);
        assert_eq!(report.skipped_count, 1);
        assert_eq!(report.failed_count, 0);
        assert!(report.has_no_failures());
        assert!(!report.is_fully_compatible());

        let json_str = gen.to_json().unwrap();
        let parsed: Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(parsed["passedCount"], 1);
        assert_eq!(parsed["unsupportedCount"], 1);

        let xml = gen.to_junit_xml();
        assert!(xml.contains(r#"tests="3""#));
        assert!(xml.contains(r#"skipped="2""#));
        assert!(xml.contains(r#"type="UNSUPPORTED""#));
    }

    #[test]
    fn validates_all_golden_fixtures_against_core_and_cap_source_models() {
        let dir = fixtures_dir();

        // 1. manifest.json
        let manifest_raw = fs::read_to_string(dir.join("manifest.json")).unwrap();
        let manifest = PluginManifest::parse_json(&manifest_raw).unwrap();
        assert_eq!(manifest.id, "org.miyunadev.golden-source");

        // 2. search.json
        let search: SearchFixture =
            serde_json::from_str(&fs::read_to_string(dir.join("search.json")).unwrap()).unwrap();
        assert_eq!(search.items.len(), 1);
        assert!(!search.has_next_page);

        // 3. details.json
        let details: MediaDetail =
            serde_json::from_str(&fs::read_to_string(dir.join("details.json")).unwrap()).unwrap();
        assert_eq!(details.media.id, "media-001");
        assert_eq!(details.release_year, Some(2024));

        // 4. chapters.json
        let chapters: Vec<Chapter> =
            serde_json::from_str(&fs::read_to_string(dir.join("chapters.json")).unwrap()).unwrap();
        assert_eq!(chapters.len(), 2);

        // 5-9. content_*.json
        for (file, expected_kind) in [
            ("content_pages.json", "pages"),
            ("content_video.json", "video"),
            ("content_text.json", "text"),
            ("content_html.json", "html"),
            ("content_audio.json", "audio"),
        ] {
            let content: Content =
                serde_json::from_str(&fs::read_to_string(dir.join(file)).unwrap()).unwrap();
            match (expected_kind, content) {
                ("pages", Content::Pages(p)) => assert_eq!(p.pages.len(), 2),
                ("video", Content::Video(v)) => assert_eq!(v.streams.len(), 1),
                ("text", Content::Text(t)) => assert!(!t.text.is_empty()),
                ("html", Content::Html(h)) => assert!(h.html.contains("Sanitized")),
                ("audio", Content::Audio(a)) => assert_eq!(a.tracks.len(), 1),
                _ => panic!("Unexpected content variant for {file}"),
            }
        }

        // 10. error.json
        let err_resp: JsonRpcResponse =
            serde_json::from_str(&fs::read_to_string(dir.join("error.json")).unwrap()).unwrap();
        assert_eq!(
            err_resp.error.unwrap().code,
            BrokerErrorCode::PermissionDenied.as_i32()
        );

        // 11. auth.json
        let auth: AuthenticationResult =
            serde_json::from_str(&fs::read_to_string(dir.join("auth.json")).unwrap()).unwrap();
        assert_eq!(auth.state, AuthenticationState::Authenticated);
    }

    async fn setup_runtime_manager() -> (tempfile::TempDir, RuntimeManager) {
        let dir = tempdir().unwrap();
        let storage = Arc::new(
            UeeStorage::connect(&dir.path().join("uee.db"), dir.path())
                .await
                .unwrap(),
        );
        let broker = Arc::new(CapabilityBroker::with_core_providers(
            Arc::new(PermissionStore::new()),
            storage,
            Arc::new(NetworkClientManager::new()),
        ));
        let mgr = RuntimeManager::new(broker);
        mgr.register_runtime(Arc::new(QuickJsRuntime::new()))
            .await
            .unwrap();
        mgr.register_runtime(Arc::new(WasmRuntime::new().unwrap()))
            .await
            .unwrap();
        (dir, mgr)
    }

    #[tokio::test]
    async fn quickjs_runtime_conformance_suite() {
        let (dir, mgr) = setup_runtime_manager().await;
        let plugin_dir = dir.path().join("qjs-conformance");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();
        fs::write(
            plugin_dir.join("dist/source.js"),
            r#"
globalThis.__miyunaHandler = {
  invoke(op, args) {
    if (op === "getMetadata") return { id: "conformance-js", name: "JS Conformance" };
    if (op === "search") return { items: [{ id: "m1", title: args.query || "" }], hasNextPage: false };
    if (op === "useNodeFs") {
      try {
        if (typeof require === "undefined") {
          return { unsupported: true, reason: "Node require() unavailable in QuickJS" };
        }
        return { unsupported: false, data: require("fs").readFileSync("/etc/passwd") };
      } catch (e) {
        return { unsupported: true, reason: String(e) };
      }
    }
    throw new Error("Unknown op: " + op);
  }
};
"#,
        )
        .unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.qjs-conformance",
                "name": "QJS Conformance",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "quickjs-module", "entry": "dist/source.js" }
            }"#,
        )
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();

        let meta = mgr
            .invoke("org.miyunadev.qjs-conformance", "getMetadata", json!({}))
            .await
            .unwrap();
        assert_eq!(meta["id"], "conformance-js");

        let search = mgr
            .invoke(
                "org.miyunadev.qjs-conformance",
                "search",
                json!({ "query": "test" }),
            )
            .await
            .unwrap();
        assert_eq!(search["items"][0]["title"], "test");

        // Verify Node-specific API is reported as unsupported rather than silently passing
        let node_check = mgr
            .invoke("org.miyunadev.qjs-conformance", "useNodeFs", json!({}))
            .await
            .unwrap();
        assert_eq!(node_check["unsupported"], true);

        // Verify error propagation
        let err = mgr
            .invoke("org.miyunadev.qjs-conformance", "missingOp", json!({}))
            .await
            .unwrap_err();
        assert!(!err.to_string().is_empty());
    }

    #[tokio::test]
    async fn wasmtime_runtime_conformance_suite() {
        let (dir, mgr) = setup_runtime_manager().await;
        let plugin_dir = dir.path().join("wasm-conformance");
        fs::create_dir_all(plugin_dir.join("dist")).unwrap();

        // Valid minimal WASM module exporting `double(i32) -> i32`
        let wasm_bytes: &[u8] = &[
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x06, 0x01, 0x60, 0x01, 0x7f,
            0x01, 0x7f, 0x03, 0x02, 0x01, 0x00, 0x07, 0x0a, 0x01, 0x06, 0x64, 0x6f, 0x75, 0x62,
            0x6c, 0x65, 0x00, 0x00, 0x0a, 0x09, 0x01, 0x07, 0x00, 0x20, 0x00, 0x41, 0x02, 0x6c,
            0x0b,
        ];
        fs::write(plugin_dir.join("dist/mod.wasm"), wasm_bytes).unwrap();

        let manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.wasm-conformance",
                "name": "WASM Conformance",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "wasm-module", "entry": "dist/mod.wasm" }
            }"#,
        )
        .unwrap();

        mgr.activate(manifest, plugin_dir).await.unwrap();
        let res = mgr
            .invoke("org.miyunadev.wasm-conformance", "double", json!({ "value": 15 }))
            .await
            .unwrap();
        assert_eq!(res["result"], 30);

        // Missing export returns Validation error
        let missing = mgr
            .invoke("org.miyunadev.wasm-conformance", "nonexistent", json!({}))
            .await
            .unwrap_err();
        assert!(missing.to_string().contains("not found"));

        // Invalid WASM binary is rejected on load
        let bad_dir = dir.path().join("bad-wasm");
        fs::create_dir_all(bad_dir.join("dist")).unwrap();
        fs::write(bad_dir.join("dist/bad.wasm"), b"not-a-wasm-binary").unwrap();
        let bad_manifest = PluginManifest::parse_json(
            r#"{
                "id": "org.miyunadev.bad-wasm",
                "name": "Bad WASM",
                "version": "1.0.0",
                "engines": { "miyuna": ">=1.0.0" },
                "artifact": { "type": "wasm-module", "entry": "dist/bad.wasm" }
            }"#,
        )
        .unwrap();
        assert!(mgr.activate(bad_manifest, bad_dir).await.is_err());
    }
}
