# UEE Compatibility Test Plan & Fixture Architecture

> **Phase 0 Deliverable (INV-06 — QA Lead)**
> **Reference Repository:** `references/DartotsuExtensionBridge`
> **Pinned Commit SHA:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (branch `master`, `2026-11-25 11:22:46 +0000`)
> **Governing Specification:** `nativeplugins/SCRAPPERPERSONAL.md` (§15, §16, §17, §19, §20)

---

## 1. Evidence Classification & Audit Metadata

Every technical claim in this document is classified according to `SCRAPPERPERSONAL.md` §17:

| Tag | Meaning |
|---|---|
| `VERIFIED` | Directly observed in inspected source files, test files, or workspace manifests at the pinned commit. |
| `DOCUMENTED` | Stated in `SCRAPPERPERSONAL.md` or inline code/spec documentation. |
| `INFERRED` | Logically deduced from verified structures; requires confirmation during Research Gate (§19). |
| `UNKNOWN` | Cannot be confirmed from the inspected files (`UNKNOWN — further investigation required`). |
| `NOT_SUPPORTED` | Explicitly unsupported by UEE architecture or reference implementation. |

### Source Paths Inspected
- `references/DartotsuExtensionBridge/test/` (all 10 `*_test.dart` files and `test/fixtures/`):
  - `dash_test.dart`, `downloads_test.dart`, `fitted_render_size_test.dart`, `hls_audio_test.dart`, `lnreader_html_stream_test.dart`, `mpv_catalog_test.dart`, `page_proxy_test.dart`, `player_playback_test.dart`, `toolkit_test.dart`, `video_stream_test.dart`
  - `test/fixtures/dash_bbb.mpd`, `test/fixtures/dash_envivio.mpd`, `test/fixtures/dash_shaka.mpd`, `test/fixtures/tone.wav`
- `references/DartotsuExtensionBridge/.github/workflows/build.yml`
- `references/DartotsuExtensionBridge/pubspec.yaml`
- `references/DartotsuExtensionBridge/lib/Services/` (directory & file inventory across all 11 ecosystems + `Shared/`)
- `nativeplugins/Cargo.toml`
- `nativeplugins/tests/conformance/Cargo.toml`, `nativeplugins/tests/conformance/src/lib.rs`
- `nativeplugins/tests/fixtures/*.json` (`auth.json`, `chapters.json`, `content_*.json`, `details.json`, `error.json`, `manifest.json`, `search.json`)
- `nativeplugins/tests/integration/src/lib.rs`
- `nativeplugins/tests/security/src/lib.rs`

### Symbols & APIs Inspected
- **Reference Repo (`DartotsuExtensionBridge`):** `HtmlStream`, `AniyomiSourceMethods`, `SourceMethods`, `ExtensionBridge`, `PageProxy`, `MpvAddon.catalog`, `fetchFile`, `readText`, `safeName`, `parseMpd`, `parseMaster`, `parseAudios`, `pickAudios`, `downloadHls`, `downloadDash`, `fittedRenderSize`, `MediaKit`.
- **UEE (`nativeplugins`):** `TestStatus`, `TestCaseResult`, `TestReport`, `TestReportGenerator`, `PluginManifest`, `Media`, `MediaDetail`, `Chapter`, `Content`, `JsonRpcResponse`, `BrokerErrorCode`, `AuthenticationResult`, `RuntimeManager`, `QuickJsRuntime`, `WasmRuntime`, `CapabilityBroker`.

---

## 2. Confirmed Behavior: Existing Reference & UEE Test Infrastructure

### 2.1 Reference Repository (`DartotsuExtensionBridge`) — `VERIFIED`
1. **Minimal Backend Coverage:** Out of 10 test files in `references/DartotsuExtensionBridge/test/`, 8 test media/player/download utilities (`dash_test.dart`, `downloads_test.dart`, `fitted_render_size_test.dart`, `hls_audio_test.dart`, `mpv_catalog_test.dart`, `page_proxy_test.dart`, `player_playback_test.dart`, `toolkit_test.dart`).
2. **Only Two Ecosystem-Adjacent Unit Tests:**
   - `lnreader_html_stream_test.dart` tests `HtmlStream` tag/entity/streaming parsing in isolation.
   - `video_stream_test.dart` tests `AniyomiSourceMethods.getVideoStream` / `getVideoList` using an in-memory `_FakeBridge` mock rather than a real JVM/Android runtime.
3. **No Compatibility Suite for 9+ Ecosystems:** There are zero automated tests in `test/` for `Aidoku`, `CloudStream`, `IReader`, `Kotatsu`, `Legado`, `Mangayomi`, `Shosetsu`, `Sora`, or `Tsundoku`, and zero repository/package/manifest fixture tests.
4. **No CI Test Gate:** `.github/workflows/build.yml` runs `./gradlew buildEverything`, `prepare_release.py`, and GitHub release uploads on `master` pushes. It does **not** run `flutter test` or any compatibility verification suite.
5. **Local HTTP Testing Precedent:** `downloads_test.dart` and `page_proxy_test.dart` use `dart:io` `HttpServer.bind(InternetAddress.loopbackIPv4, 0)` for deterministic local HTTP range/error/MIME tests.

### 2.2 UEE Workspace (`nativeplugins/tests/`) — `VERIFIED`
1. **Conformance Crate (`uee-conformance-tests`):**
   - Implements `TestStatus` (`Pass`, `Fail`, `Error`, `Skipped`, `Unsupported`) where `Unsupported` and `Skipped` are **never** counted as `Pass` (`has_no_failures()`, `is_fully_compatible()`).
   - Implements `TestReportGenerator` producing machine-readable JSON (`to_json()`) and JUnit XML (`to_junit_xml()`).
   - Validates 11 golden JSON fixtures (`tests/fixtures/*.json`) against `uee-core` and `uee-cap-source` models (`validates_all_golden_fixtures_against_core_and_cap_source_models`).
   - Executes real runtime conformance suites for `QuickJsRuntime` (`quickjs_runtime_conformance_suite`) and `WasmRuntime` (`wasmtime_runtime_conformance_suite`), including unsupported-API reporting and invalid-binary rejection.
2. **Integration Crate (`tests/integration/src/lib.rs`):**
   - Covers cross-category reference plugins, ADR-06 config/auth/log password redaction, ADR-07 permission revocation, decompression-bomb and duplicate-entry rejection in `package-manager`, ADR-08 repository sync/discovery/dependency resolution/revocation, and `api-http` serving.
3. **Security Crate (`tests/security/src/lib.rs`):**
   - Covers Ed25519 signature verification/tampering, QuickJS infinite-loop timeout (`UEE_ERROR_TIMEOUT`), WASM fuel exhaustion, HTTP/WS unauthorized rejection, and `api-ffi` full install/enable/invoke/disable lifecycle.
4. **Current Gap:** All existing UEE tests target generic UEE-native plugins (`quickjs-module`, `wasm-module`) and golden fixtures. There are **no** ecosystem-specific compatibility fixtures or adapter test suites yet for the 11 reference ecosystems.

---

## 3. Fixture Architecture & Per-Backend Inventory (§15)

### 3.1 Standardized Fixture Directory Layout (`DOCUMENTED` / `INFERRED`)
To keep `nativeplugins/tests/fixtures/` clean and deterministic, ecosystem compatibility fixtures will live under:

```text
nativeplugins/tests/fixtures/
├── *.json                          # Existing UEE golden core/cap-source fixtures (VERIFIED)
└── compat/
    └── <ecosystem>/                # One directory per ecosystem (11 total)
        ├── package/                # Valid package + corrupt/tampered/bomb/missing-entry packages
        ├── repo/                   # Deterministic repository index + invalid/empty/revoked indices
        ├── manifest/               # Valid manifest + malformed/missing-field/incompatible-version
        ├── runtime/                # Minimal deterministic extension artifact runnable offline
        ├── source_api/             # Golden request/response pairs for source methods
        ├── host_api/               # Mock HTTP payloads, cookies, headers, DOM/WebView/pref fixtures
        └── error/                  # Malformed responses, HTTP 4xx/5xx, timeout, unsupported API cases
```

### 3.2 Per-Backend Fixture Inventory (All 11 Ecosystems)

All 11 ecosystem directories are `VERIFIED` in `references/DartotsuExtensionBridge/lib/Services/`. Exact internal binary/archive schemas and host-API signatures not directly inspected in this QA pass are marked `UNKNOWN — further investigation required` and must be finalized in each ecosystem's §19 Research Gate report before adapter coding begins.

| Ecosystem | Verified Reference Paths (`lib/Services/...`) | Package Fixtures | Repo Fixtures | Manifest Fixtures | Runtime Fixtures | Source API Fixtures | Host API Fixtures | Error Fixtures |
|---|---|---|---|---|---|---|---|---|
| **Mangayomi** | `Mangayomi/` (`Eval/dart/`, `Eval/javascript/`, `Models/Source.dart`, `Util/`) | Valid script/package; corrupt/truncated package [`INFERRED`] | `index.json` (anime/manga/novel entries) [`INFERRED`] | `Source` metadata JSON (valid & missing `apiUrl`/lang) [`INFERRED`] | Minimal JS (`flutter_qjs` parity) & Dart (`d4rt` parity) source scripts [`VERIFIED` dual runtime] | `getPopular`, `getLatestUpdates`, `search`, `getDetail`, `getVideoList`/`getPageList`/`getHtmlContent`, `getFilterList` [`INFERRED`] | Mock HTTP GET/POST, `Client` headers, `Document`/`XPath` HTML snippets, `getSourcePreferences` [`INFERRED`] | JS syntax/runtime throw, HTTP 404/500, malformed JSON/HTML, timeout |
| **Sora** | `Sora/` (`SoraExtensions.dart`, `SoraSourceMethods.dart`, `JsEngine/JsEngine.dart`, `JsEngine/FetchV2.dart`, `Models/Source.dart`) | Module script bundle + invalid/empty bundle [`INFERRED`] | Module repository JSON index [`INFERRED`] | Sora module JSON manifest (valid & missing entry/baseUrl) [`INFERRED`] | Minimal JS module using `fetchv2` contract [`VERIFIED` `FetchV2.dart`] | `search`, `getDetail`, `getEpisodeList`/`getVideoList` [`INFERRED`] | Mock `fetchv2` HTTP responses, custom headers, redirect responses [`INFERRED`] | `fetchv2` network error, non-200 status, JS exception, timeout |
| **LNReader** | `LnReader/` (`LnReaderExtensions.dart`, `LnReaderSourceMethods.dart`, `Js/HtmlStream.dart`, `Models/Source.dart`) | Plugin JS + metadata package [`VERIFIED` `LnReader/`] | LNReader plugin repository JSON [`INFERRED`] | Plugin manifest JSON (valid & invalid version/id) [`INFERRED`] | Minimal JS novel plugin exercising `HtmlStream`/cheerio-like HTML parsing [`VERIFIED` `HtmlStream.dart`] | `popularNovels`, `latestNovels`, `searchNovels`, `parseNovel`, `parseChapter` [`INFERRED`] | Mock HTML novel/chapter pages, entity/void-tag edge cases, `fetchApi` responses [`VERIFIED` `lnreader_html_stream_test.dart`] | Malformed HTML, HTTP 403/500, missing chapter selector, JS throw |
| **Aidoku** | `Aidoku/` (`AidokuExtensions.dart`, `AidokuRuntime.dart`, `AidokuHost.dart`, `Manifest.dart`, `Postcard.dart`, `AidokuDefaults.dart`, `AidokuIo.dart`, `AidokuSourceMethods.dart`) | Valid `.aix` archive + corrupt zip / missing `Payload` [`DOCUMENTED` `.aix`; `VERIFIED` `Aidoku/`] | Aidoku source list index JSON [`INFERRED`] | `Manifest.dart` schema JSON (valid & invalid min/max version) [`VERIFIED` `Manifest.dart`] | Minimal compiled `.wasm` module speaking Aidoku ABI + Postcard serialization [`VERIFIED` `Postcard.dart`, `AidokuRuntime.dart`] | Manga list, search, manga details, chapter list, page list, filters [`INFERRED`] | `AidokuHost` imports: HTTP requests, `AidokuDefaults` read/write, HTML/JSON parsing, `AidokuDates` [`VERIFIED`] | Invalid WASM magic, WASM trap/fuel exhaustion, Postcard decode error, HTTP error |
| **Legado** | `Legado/` (`LegadoExtensions.dart`, `LegadoSourceMethods.dart`, `LegadoRuleEngine.dart` / `Legado/` files) | JSON book-source bundle (single & array) [`DOCUMENTED` JSON rules] | Book-source repository JSON array [`INFERRED`] | Legado book-source JSON (valid & missing `bookSourceUrl`/`ruleSearch`) [`INFERRED`] | Deterministic JSON rule-engine fixture (CSS/XPath/JSONPath/Regex rules) [`VERIFIED` `Legado/`] | Search, book info, TOC/chapters, chapter content [`INFERRED`] | Mock HTML/JSON book pages, GBK/UTF-8 encoding headers, pagination [`INFERRED`] | Invalid regex/XPath rule, empty selector match, HTTP 502, infinite redirect |
| **Aniyomi** | `Aniyomi/` (`AniyomiSourceMethods.dart`, `AniyomiAndroid/`, `AniyomiDesktop/`), `Shared/TachiyomiRepo.dart`, `Shared/JvmBackend.dart` | Valid `.apk` / desktop `.jar` + tampered/corrupt archive [`DOCUMENTED`; `VERIFIED` `Aniyomi/`] | `index.min.json` (Tachiyomi/Aniyomi repo format) [`VERIFIED` `TachiyomiRepo.dart`] | APK `AndroidManifest.xml` / desktop plugin descriptor [`INFERRED`] | Minimal JVM test extension JAR/DEX implementing Aniyomi `AnimeHttpSource`/`HttpSource` [`INFERRED`] | `fetchPopularAnime`/`Manga`, `fetchSearchAnime`/`Manga`, `fetchVideoList`/`fetchPageList` [`VERIFIED` `video_stream_test.dart`] | Mock OkHttp responses, WebView/Cloudflare header/cookie injection, `SharedPreferences` [`INFERRED`] | Missing main class, JVM `ClassNotFoundException`, malformed video object (per `video_stream_test.dart`), HTTP 503 |
| **CloudStream** | `CloudStream/` (`CloudStreamSourceMethods.dart`, `CloudStreamAndroid/`, `CloudStreamDesktop/`), `Shared/CloudStreamRepoBackend.dart` | Valid `.cs3`/`.apk`/`.jar` plugin + corrupt archive [`VERIFIED` `CloudStream/`] | CloudStream repo JSON (`plugins.json` / repo manifest) [`VERIFIED` `CloudStreamRepoBackend.dart`] | `manifest.json` inside plugin package [`INFERRED`] | Minimal JVM plugin implementing `MainAPI` [`INFERRED`] | `getMainPage`, `search`, `load`, `loadLinks` [`INFERRED`] | Mock HTTP client, extractor URL resolution, subtitle/referer headers [`INFERRED`] | Unsupported extractor, HTTP 404, JVM exception, timeout |
| **iReader** | `IReader/` (`IReaderSourceMethods.dart`, `IreaderAndroid/`, `IreaderDesktop/`) | Valid `.apk`/`.jar` + corrupt archive [`DOCUMENTED`; `VERIFIED` `IReader/`] | iReader repo index JSON [`INFERRED`] | Extension manifest/metadata [`INFERRED`] | Minimal JVM novel source implementing iReader `HttpSource` [`INFERRED`] | Novel popular/search/details/chapters/content [`INFERRED`] | Mock HTML novel pages, HTTP client, preferences [`INFERRED`] | Corrupt JAR/APK, missing dependency, HTTP error, parse failure |
| **Tsundoku** | `Tsundoku/` (`TsundokuSourceMethods.dart`, `TsundokuAndroid/`, `TsundokuDesktop/`) | Valid `.apk`/`.jar` + corrupt archive [`DOCUMENTED`; `VERIFIED` `Tsundoku/`] | Tsundoku repo index JSON [`INFERRED`] | Extension manifest/metadata [`INFERRED`] | Minimal JVM multi-domain (anime/manga/novel) test plugin [`INFERRED`] | Search, details, chapters/episodes, content/video [`INFERRED`] | Mock HTTP responses, preferences, cookies [`INFERRED`] | Incompatible API version, HTTP error, JVM crash/restart |
| **Kotatsu** | `Kotatsu/` (`KotatsuSourceMethods.dart`, `KotatsuAndroid/`, `KotatsuDesktop/`), `Shared/KotatsuRepoBackend.dart` | Shared parser library / `.jar`/`.apk` artifact [`DOCUMENTED`; `VERIFIED` `Kotatsu/`] | `KotatsuRepoBackend` index [`VERIFIED` `KotatsuRepoBackend.dart`] | Parser descriptor / version metadata [`INFERRED`] | Minimal JVM `MangaParser` fixture [`INFERRED`] | `getList`, `getDetails`, `getPages`, `getPageUrl` [`INFERRED`] | Mock HTTP responses, `MangaLoaderContext` cookies/headers [`INFERRED`] | Missing parser class, HTTP 429/500, malformed page URL |
| **Shosetsu** | `Shosetsu/` (`ShosetsuExtensions.dart`, `ShosetsuDesktopExtensions.dart`, `ShosetsuSourceMethods.dart`, `Manifest.dart`), `Shared/ShosetsuRepoBackend.dart` | `.lua` script + shared Lua library bundle [`DOCUMENTED`; `VERIFIED` `Shosetsu/`] | `ShosetsuRepoBackend` `index.json` [`VERIFIED` `ShosetsuRepoBackend.dart`] | `Manifest.dart` / Lua header metadata (`id`, `ver`, `libVer`) [`VERIFIED` `Manifest.dart`] | Minimal `.lua` novel extension + `dkjson`/shared lib fixture [`INFERRED`] | `listings`, `search`, `parseNovel`, `getPassage` [`INFERRED`] | Mock HTTP responses, Lua `Require` library resolution, settings/filters [`INFERRED`] | Missing Lua library dependency, Lua syntax/runtime error, infinite loop/timeout |

### 3.3 `UNKNOWN` Items Requiring §19 Research Gate Resolution
`UNKNOWN — further investigation required.`
1. **What is unknown:** Exact binary/JSON schemas for each ecosystem's repository index, manifest fields, package layout, and host-API method signatures (e.g., `AidokuHost` import table, `Legado` rule-engine operators, `Sora` `fetchv2` options, `Shosetsu` Lua library API, `Aniyomi`/`CloudStream`/`IReader`/`Tsundoku`/`Kotatsu` JVM bridge protocol).
2. **Why it matters:** Per §17 (No Fabrication Policy), test fixtures cannot be authored with invented manifest fields, fake package layouts, or assumed host APIs.
3. **Where to investigate:** Each respective `references/DartotsuExtensionBridge/lib/Services/<Ecosystem>/` and `Shared/` implementation, plus `runtimeManager/` for JVM plugins.
4. **What evidence resolves it:** Completed §19 Research Gate reports (items 1–8) from the assigned Backend/Runtime investigators, reviewed by Architecture and QA.
5. **Can implementation safely continue without it?** Generic UEE core/QuickJS/WASM conformance tests can continue, but **no ecosystem-specific compatibility adapter or fixture** may be coded until its Research Gate report is approved.

---

## 4. Required Test Categories & Mock HTTP Architecture (§15)

### 4.1 Deterministic Mock HTTP Server Architecture (`DOCUMENTED` / `VERIFIED` baseline)
Per `SCRAPPERPERSONAL.md` §15: *"Use mock HTTP servers and deterministic test fixtures. Do not use live external websites as the only compatibility test. Live verification may supplement deterministic testing."*

- **Implementation Pattern:** Reuse the `axum` + `tokio::net::TcpListener::bind("127.0.0.1:0")` pattern already present in `nativeplugins/Cargo.toml` (`axum = "0.7"`) and `tests/integration/src/lib.rs` (`adr08_api_http_serves_repositories_and_sources`), and mirror the `HttpServer.bind(InternetAddress.loopbackIPv4, 0)` pattern from `DartotsuExtensionBridge/test/downloads_test.dart`.
- **Required Mock Server Capabilities:**
  1. **Scripted Fixture Routes:** Serve static HTML, JSON, MPD/HLS playlists, binary images/segments, and repository indices from `tests/fixtures/compat/<ecosystem>/`.
  2. **Header & Cookie Echo/Assertion:** Verify `User-Agent`, `Referer`, `Authorization`, and `Cookie` / `Set-Cookie` round-trips.
  3. **Range & Streaming Support:** Support HTTP `206 Partial Content` and chunked responses (mirroring `downloads_test.dart`).
  4. **Fault Injection:** Deterministic endpoints for `404`, `429 Retry-After`, `500`, `503`, redirect loops, slow/stalled responses (for cancellation/timeout tests), and malformed UTF-8 / invalid JSON.
  5. **Zero External Network Dependency:** All CI conformance runs must pass with outbound internet disabled.

### 4.2 Required Test Categories Matrix (§15)

| # | Required Category (§15) | Test Scope & Assertions | Target UEE Crate |
|---|---|---|---|
| 1 | **Package inspection** | Parse valid ecosystem package, verify extracted metadata, checksums, and artifact entry points. | `uee-package-manager` / `tests/conformance` |
| 2 | **Invalid package rejection** | Reject corrupt archives, bad magic bytes, path traversal (`../`), duplicate entries, decompression bombs, and tampered Ed25519 signatures (extending `tests/integration` & `tests/security`). | `tests/security` / `tests/conformance` |
| 3 | **Repository parsing** | Parse valid repo index, reject malformed/empty index, handle missing optional fields, and enforce revocation lists. | `uee-repository-manager` / `tests/integration` |
| 4 | **Runtime startup** | Cold-start runtime (`QuickJS`, `WASM`, and future `Dart`/`JVM`/`Lua`/`RuleEngine`), load extension artifact, verify readiness. | `uee-runtime-manager` / `tests/conformance` |
| 5 | **Runtime failure recovery** | Recover cleanly after extension crash, JS/Lua exception, WASM trap/fuel exhaustion, or timeout; verify subsequent invocations on a fresh/recovered instance succeed. | `tests/security` / `tests/conformance` |
| 6 | **Source invocation** | Invoke real extension artifact (never a mocked adapter) for `popular`, `latest`, `search`, `details`, `chapters`/`episodes`, and `content`/`video`/`pages`. | `tests/conformance` |
| 7 | **Data conversion** | Verify ecosystem-native models map losslessly to `uee-cap-source` canonical types (`Media`, `MediaDetail`, `Chapter`, `Content::{Pages,Video,Text,Html,Audio}`) and match golden fixtures. | `uee-cap-source` / `tests/conformance` |
| 8 | **HTTP request** | Extension issues GET/POST with custom headers/body to mock HTTP server; verify broker permission enforcement (`network.fetch` domain allowlist) and response delivery. | `uee-network` / `uee-broker` / `tests/conformance` |
| 9 | **Cookie handling** | Mock server sets `Set-Cookie`; verify cookie persistence across subsequent extension requests and isolation between extensions/domains. | `uee-network` / `tests/conformance` |
| 10 | **Preference read/write** | Extension reads default preferences, host writes updated preference values, extension observes new values; verify secret/password redaction in logs (per `tests/integration`). | `uee-config` / `tests/integration` |
| 11 | **Dependency resolution** | Install/resolve extension requiring shared library or runtime dependency (e.g., Shosetsu Lua libs, repo-pinned deps); reject missing/incompatible semver dependencies. | `uee-repository-manager` / `tests/integration` |
| 12 | **Cancellation** | Cancel in-flight source invocation or download mid-stream against stalled mock server; verify prompt termination, no hung tasks, and no partial `.part` artifact committed. | `uee-runtime-manager` / `tests/conformance` |
| 13 | **Runtime disposal** | Disable/unload extension and dispose runtime; verify memory/handle cleanup, no use-after-dispose panics, and subsequent invoke returns `NotFound`/lifecycle error. | `uee-runtime-manager` / `tests/conformance` |
| 14 | **Platform integration** | Execute real host-to-Core call via `api-ffi` (and `api-http`/WS where applicable) across install → enable → invoke → disable lifecycle (extending `api_ffi_full_lifecycle_install_enable_invoke_disable`). | `uee-api-ffi` / `tests/security` |

---

## 5. L0–L5 Compatibility Verification Matrix & Evidence Gate (§16, §19, §20)

### 5.1 Compatibility Level Definitions (§16)

| Level | Meaning | Mandatory Exit Criteria |
|---|---|---|
| **L0** | Not investigated | No Research Gate report; no fixtures. |
| **L1** | Package format understood and parsed | Package/manifest/repo fixtures exist; `Package inspection`, `Invalid package rejection`, and `Repository parsing` pass. |
| **L2** | Runtime can load the extension | `Runtime startup`, `Runtime failure recovery`, `Cancellation`, and `Runtime disposal` pass with a real runtime artifact. |
| **L3** | Required host API implemented | `HTTP request`, `Cookie handling`, `Preference read/write`, and `Dependency resolution` pass against mock HTTP server & broker. |
| **L4** | Source methods work correctly | `Source invocation` and `Data conversion` pass end-to-end with real extension invocation; `TestReport::has_no_failures()` is true and all unsupported features are explicitly reported as `TestStatus::Unsupported` (never `Pass`). |
| **L5** | Installation, lifecycle, and platform integration validated | `Platform integration` passes on target platform/architecture via real host-to-Core FFI/IPC call + QA Evidence Gate (§20) signed off. |

### 5.2 Initial Ecosystem Compatibility Matrix (Phase 0 Baseline)

| Ecosystem | Runtime Family (`VERIFIED` in `lib/Services/`) | UEE Runtime Availability (`VERIFIED` in `Cargo.toml`) | Current Level | Target Phase 1+ Gate |
|---|---|---|---|---|
| **Mangayomi** | JS (`flutter_qjs`) / Dart (`d4rt`) | `uee-runtime-quickjs` present; Dart runtime `NOT_SUPPORTED` yet | **L0** | L4 (JS), Dart `UNKNOWN` |
| **Sora** | JS (`JsEngine` / `FetchV2`) | `uee-runtime-quickjs` present | **L0** | L4 |
| **LNReader** | JS (`HtmlStream` / JS) | `uee-runtime-quickjs` present | **L0** | L4 |
| **Aidoku** | WASM (`AidokuRuntime` / `Postcard`) | `uee-runtime-wasm` (`wasmtime`) present | **L0** | L4 |
| **Legado** | Rule Engine (JSON rules) | Rule engine crate not yet in `Cargo.toml` | **L0** | L4 (after Rule Engine crate) |
| **Aniyomi** | JVM / Android (`APK` / `JAR`) | JVM bridge crate not yet in `Cargo.toml` | **L0** | L5 (platform-gated) |
| **CloudStream** | JVM (`Plugin` / `APK` / `JAR`) | JVM bridge crate not yet in `Cargo.toml` | **L0** | L5 (platform-gated) |
| **iReader** | JVM (`APK` / `JAR`) | JVM bridge crate not yet in `Cargo.toml` | **L0** | L4/L5 |
| **Tsundoku** | JVM (`APK` / `JAR`) | JVM bridge crate not yet in `Cargo.toml` | **L0** | L4/L5 |
| **Kotatsu** | JVM / DEX (`MangaParser`) | JVM bridge crate not yet in `Cargo.toml` | **L0** | L4/L5 |
| **Shosetsu** | LuaJ / JVM (`Lua` + libs) | Lua runtime crate not yet in `Cargo.toml` | **L0** | L4 |

### 5.3 Compatibility Publication Schema (§16 & `TestReport`)
Compatibility results must be published per:
- `ecosystem` (e.g., `aidoku`, `mangayomi`)
- `runtime` (e.g., `quickjs`, `wasmtime`)
- `adapter_version`
- `core_version` (from `TestReport.engine_version`)
- `platform` (`TestReport.platform` — `std::env::consts::OS`)
- `architecture` (`TestReport.architecture` — `std::env::consts::ARCH`)
- `supported_capabilities` (explicit list; unsupported capabilities reported as `TestStatus::Unsupported`)
- `compatibility_level` (`L0`–`L5`)

### 5.4 Research Gate (§19) & QA Evidence Gate (§20) Checklists

**Research Gate (§19 — Required Before Coding Any Adapter):**
1. Package format report
2. Runtime report
3. Repository format report
4. Source method mapping
5. Host API requirements
6. Platform execution model
7. Known unsupported features
8. Minimal fixture plan
9. Security and licensing assessment
*(Reviewed by Architecture Engineer and QA Engineer; coding blocked while critical `UNKNOWN` items remain.)*

**QA Evidence Gate (§20 — Required Before Marking Any Adapter Task Complete):**
1. Build output (`cargo build` / platform build logs)
2. Test output (`cargo test` + `TestReport` JSON / JUnit XML from `TestReportGenerator`)
3. Test fixture references (exact paths under `tests/fixtures/compat/<ecosystem>/`)
4. Compatibility matrix update (L0–L5 level & capabilities)
5. Documentation update
6. Known limitation report (including all `TestStatus::Unsupported` items)
7. Code review approval
8. **Runtime integration proof:** Demonstrated actual extension invocation (not a mocked adapter interface)
9. **Platform integration proof:** Demonstrated actual host-to-Core call

---

## 6. Unverified Assumptions, Known Limitations & Implementation Implications

### 6.1 Unverified Assumptions
- Assumes each ecosystem's `DartotsuExtensionBridge/lib/Services/<Ecosystem>/` implementation is faithful enough to derive deterministic offline fixtures; edge cases may require inspecting upstream ecosystem specs during §19 Research Gate.
- Assumes `axum` loopback mock HTTP servers (`127.0.0.1:0`) can satisfy all HTTP/cookie/redirect behaviors required by QuickJS, WASM, and future JVM/Lua/RuleEngine adapters.

### 6.2 Known Limitations
- `DartotsuExtensionBridge` provides almost no reusable ecosystem test fixtures (only `dash_*.mpd`, `tone.wav`, and inline strings in `lnreader_html_stream_test.dart` / `video_stream_test.dart`). All compatibility fixtures must be authored fresh under `nativeplugins/tests/fixtures/compat/`.
- `nativeplugins/Cargo.toml` currently includes `uee-runtime-quickjs` and `uee-runtime-wasm` only. Adapters for **Legado** (Rule Engine), **Shosetsu** (Lua), **Mangayomi Dart** (`d4rt` equivalent), and **JVM ecosystems** (Aniyomi, CloudStream, iReader, Tsundoku, Kotatsu) cannot progress past L1/L2 until their respective runtime crates are implemented in Stages C and E (§11).

### 6.3 Implementation Implications for UEE (`nativeplugins/`)
1. **Extend `uee-conformance-tests` (`tests/conformance/src/lib.rs`):** Add a shared `MockHttpServer` helper (built on `axum` + `tokio`) and an `EcosystemConformanceHarness` that enforces all 14 §15 test categories and emits `TestReport` JSON/JUnit XML with `compatibility_level`.
2. **Enforce Strict `Unsupported` Accounting:** Never allow `TestStatus::Unsupported` or `TestStatus::Skipped` to inflate `passed_count` or L-level claims; CI gates must check `TestReport::has_no_failures()` and verify expected capability coverage.
3. **Prioritize Stage B/D Ecosystems First:** Because `uee-runtime-quickjs` and `uee-runtime-wasm` already exist in `nativeplugins/Cargo.toml`, **Sora**, **LNReader**, **Mangayomi (JS)**, and **Aidoku (WASM)** are the natural first targets for full L1–L5 fixture creation once their §19 Research Gate reports are approved.
