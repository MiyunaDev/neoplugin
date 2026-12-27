# UEE Rust Core Architecture & Technology Baseline Validation

> **Phase 0 Architecture Design (Part IV §7–8)**
> **Reference Repository:** `c:\Users\Ananda\Documents\Coding\Miyuna\references\DartotsuExtensionBridge`
> **Commit SHA:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (branch `master`, `2026-11-25 11:22:46 +0000`)

---

## 1. Metadata & Evidence Scope

### Source Paths Inspected
- `nativeplugins/Cargo.toml`
- `nativeplugins/crates/core/src/lib.rs`
- `nativeplugins/crates/runtime-manager/src/lib.rs`
- `nativeplugins/crates/runtime-quickjs/src/lib.rs`
- `nativeplugins/crates/runtime-wasm/src/lib.rs`
- `nativeplugins/crates/cap-source/src/lib.rs`
- `references/DartotsuExtensionBridge/CLAUDE.md`
- `references/DartotsuExtensionBridge/pubspec.yaml`
- `references/DartotsuExtensionBridge/lib/ExtensionManager.dart`
- `references/DartotsuExtensionBridge/lib/Extensions/Extensions.dart`
- `references/DartotsuExtensionBridge/lib/Engines/JavaEngine/JavaInstaller.dart`

### Symbols / APIs Inspected
- `nativeplugins/Cargo.toml` workspace members (`uee-core`, `uee-permissions`, `uee-package-manager`, `uee-repository-manager`, `uee-storage`, `uee-network`, `uee-broker`, `uee-runtime-manager`, `uee-runtime-quickjs`, `uee-runtime-wasm`, `uee-cap-theme`, `uee-cap-source`, `uee-cap-connector`, `uee-api-http`, `uee-api-ffi`, `uee-auth`, `uee-config`)
- `uee_core::PluginState`, `uee_core::UeeError`, `uee_core::BrokerErrorCode`
- `uee_runtime_manager::ExtensionRuntime`, `uee_runtime_manager::RuntimeManager`, `uee_runtime_manager::LoadedPluginContext`
- `uee_runtime_quickjs::QuickJsRuntime`
- `uee_runtime_wasm::WasmRuntime`
- `uee_cap_source::SourceCapabilityProvider`, `uee_cap_source::SOURCE_OPERATIONS`

---

## 2. Responsibility-Oriented Architecture Map (Part IV §7)

UEE (`nativeplugins/`) MUST NOT translate Dart classes (`ExtensionManager`, `Extension`, `SourceMethods`, `KvStore`) 1-to-1 into Rust. Instead, it separates **domain-neutral core infrastructure**, **runtime engines**, **ecosystem adapters**, **capability providers**, and **host bindings**.

### 2.1 Existing UEE Workspace Alignment (`nativeplugins/Cargo.toml`)
`[VERIFIED]` The existing workspace in `nativeplugins/Cargo.toml` already establishes a clean responsibility-oriented crate layout:

| Responsibility Layer | Existing UEE Crate(s) | Reference Equivalent (`DartotsuExtensionBridge`) | Alignment & Gap Notes |
|---|---|---|---|
| **Core Types & State Machine** | `uee-core` | `InitState`, `Models/*`, `Logger.dart` | `VERIFIED` — `PluginState`, `PluginManifest`, `UeeError`, `BrokerErrorCode` already exist. |
| **Capability Broker & Auth/Permissions** | `uee-broker`, `uee-permissions`, `uee-auth` | Implicit in `BridgeContext` & `BridgeNetwork` | `VERIFIED` — UEE adds explicit capability-based security & permission grants. |
| **Storage & Config** | `uee-storage` (SQLite/SQLx), `uee-config` | `KvStore` (Isar), `BridgeContext.getDirectory` | `VERIFIED` — Replaces Isar singleton with SQLite/SQLx. |
| **Network & Cloudflare/WebView** | `uee-network` (Reqwest) | `MClient`, `BridgeNetwork`, `NativeNetwork`, `CloudflareSolver`, `BridgeWebView` | `INFERRED` — Needs host callback hook for WebView/CF challenge solving. |
| **Package & Repository Management** | `uee-package-manager`, `uee-repository-manager` | `RepoGuard`, `TachiyomiRepo`, `JsonRepoBackend`, `DownloadablePlugin` | `VERIFIED` — Must support multi-format repos (`index.min.json`, `index.pb`, `plugins.min.json`, Legado JSON, Shosetsu `index.json`). |
| **Runtime Orchestration** | `uee-runtime-manager` | `ExtensionManager`, `Extension` init/dispose, `DesktopCorePlugin` | `VERIFIED` — `ExtensionRuntime` trait + `RuntimeManager` + `ShutdownCoordinator` + `RuntimeSupervisor`. |
| **JS Runtime** | `uee-runtime-quickjs` (`rquickjs`) | `JsEngineEnv` (`flutter_qjs`), `LnReaderWorker` | `VERIFIED` — Needs ecosystem polyfills (Cheerio/DOM, `@libs/fetch`, Mangayomi JS bridge). |
| **WASM Runtime** | `uee-runtime-wasm` (`wasmtime`) | `WasmEngine` (`package:wasd`) | `VERIFIED` — Needs Aidoku `Rid` host ABI + Postcard codec. |
| **Missing Runtime Engines** | *(To be added)*: `uee-runtime-jvm`, `uee-runtime-lua`, `uee-rule-engine`, `uee-runtime-dart` (or ADR) | `JavaBridge` (Sidecar/Embedded), Shosetsu LuaJ, `LegadoRuleEngine`, `d4rt` | `VERIFIED` — Required for full ecosystem parity. |
| **Domain Capability (`source.media`)** | `uee-cap-source` | `SourceMethods`, `DMedia`, `DEpisode`, `Pages`, `Video` | `VERIFIED` — `SourceCapabilityProvider` defines `SOURCE_OPERATIONS` (`getPopular`, `search`, `getDetails`, `getChapters`, `getContent`, etc.). |
| **Ecosystem Adapters** | *(Proposed `adapters/*`)* | `lib/Services/<Ecosystem>/` | `VERIFIED` — Adapters implement ecosystem-specific manifest parsing, packaging, and runtime invocation on top of `uee-adapter-api` / `ExtensionRuntime`. |
| **Host APIs & Bindings** | `uee-api-http` (Axum), `uee-api-ffi` | `DartotsuExtensionBridge` Dart API, `MethodChannelBridge` | `VERIFIED` — Enables daemon/HTTP, C ABI, Dart FFI, Kotlin/Swift, Node/Electron. |

### 2.2 Dependency Flow
```text
Host App (Flutter / CLI / Daemon / Mobile / Desktop)
   │  via uee-api-ffi (C ABI / Dart FFI / UniFFI) or uee-api-http (Axum)
   ▼
uee-broker + uee-permissions ──► uee-cap-source (source.media)
                                      │
                                      ▼
                            uee-runtime-manager (RuntimeManager)
                                      │
        ┌─────────────────────────────┼─────────────────────────────┐
        ▼                             ▼                             ▼
Ecosystem Adapters            Runtime Engines               Shared Services
(legado, lnreader, sora,      (uee-runtime-quickjs,         (uee-network,
 aidoku, mangayomi,            uee-runtime-wasm,             uee-storage,
 aniyomi, kotatsu, etc.)       uee-runtime-jvm, etc.)        uee-package-manager,
                                                             uee-repository-manager)
```

---

## 3. Technology Baseline Validation (Part IV §8)

Each candidate technology from `SCRAPPERPERSONAL.md` §8 is validated against the requirements discovered in the `DartotsuExtensionBridge` repository:

| Concern | Candidate Tech | Validation Status | Findings from Reference Repo & Implications |
|---|---|---|---|
| **Core / Async** | Rust + Tokio | `VERIFIED` | Matches UEE's existing `Cargo.toml` (`tokio = "1.40"`). Handles concurrent repo fetches, sidecar IPC, and isolated source workers cleanly. |
| **HTTP Server / Client** | Axum + Reqwest | `VERIFIED` | Matches `axum = "0.7"` and `reqwest = "0.12"` (`rustls-tls`, `cookies`). Note: `DartotsuExtensionBridge` delegates Cloudflare challenges to a host WebView (`BridgeNetwork.presentChallenge`); UEE `uee-network` must retain a host callback/bridge for interactive WebView challenges. |
| **Serialization / DB** | Serde + SQLite (`sqlx`) | `VERIFIED` | Replaces Dart `jsonDecode` + Isar `KvStore`. Note: Aidoku WASM ABI uses **Postcard** binary serialization (`CLAUDE.md` line 92); `postcard` crate will be needed for Aidoku. |
| **JavaScript** | QuickJS / `rquickjs` | `VERIFIED` | `DartotsuExtensionBridge` uses `flutter_qjs` (QuickJS) for Mangayomi JS, Sora, LnReader, and Aidoku `context_*` (`CLAUDE.md` lines 84, 89, 92, 143). `rquickjs = "0.9"` in `uee-runtime-quickjs` is ABI-compatible with QuickJS semantics, provided `rquickjs` exposes async host callbacks (`@libs/fetch`, `http` polyfills) and DOM/Cheerio polyfills. |
| **WASM** | Wasmtime | `VERIFIED` | `DartotsuExtensionBridge` uses `package:wasd` (pure-Dart WASM32 interpreter) for Aidoku `.aix` modules (`CLAUDE.md` lines 92, 157). `wasmtime = "30"` in `uee-runtime-wasm` provides superior performance, fuel metering, and memory limits. Note: iOS App Store forbids JIT; Wasmtime on iOS requires interpreter/AOT/Pulley strategy (needs ADR/platform check). |
| **JVM** | External OpenJDK / platform embedded | `VERIFIED` (Desktop) / `INFERRED` (Mobile) | Reference repo requires **Java 21+** (`ireader-core` bytecode v65, `JavaInstaller.dart` line 17). Desktop uses `java` subprocess (`SidecarBridge`) + `desktopCore-plugin.jar` + `JavaBridgeServer` (HTTP localhost). Android uses in-process DEX (`DexClassLoader`) via JNI/MethodChannel; iOS uses embedded OpenJDK Zero interpreter (`EmbeddedJvmBridge`). Rust `uee-runtime-jvm` can manage the desktop sidecar subprocess + HTTP/stdio IPC identically, while mobile JVM requires platform-specific host delegation. |
| **Lua** | LuaJ or independent runtime | `INFERRED` | `DartotsuExtensionBridge` vendors `shosetsuorg/kotlin-lib` (LuaJ + OkHttp + Jsoup) inside `runtimeManager/shosetsu/` JVM module (`CLAUDE.md` line 93). Running Shosetsu via `mlua` (native Lua 5.2/5.4) in Rust is possible *only* if `kotlin-lib` Lua globals (`Require`, `Request`, `Document`, `ShrinkURL`) are re-implemented; alternatively, running Shosetsu through `uee-runtime-jvm` preserves 100% upstream compatibility. **Needs ADR.** |
| **Dart (`d4rt`)** | *(Not in §8 baseline)* | `NOT_SUPPORTED` (Natively in Rust) | `Mangayomi` supports Dart-based sources evaluated via `package:d4rt` (`CLAUDE.md` line 140). There is no Rust `d4rt` interpreter. UEE must either: (a) support Mangayomi JS sources first via `uee-runtime-quickjs`, and (b) delegate Dart-script Mangayomi sources to a Dart host/sidecar or mark Dart-script sources `NOT_SUPPORTED` in pure-Rust mode. **Needs ADR.** |
| **Rule Engine** | *(Not in §8 baseline)* | `VERIFIED` (Implementable in Rust) | `Legado` (`LegadoRuleEngine.dart`) is a pure-JSON + Jsoup-style CSS/XPath/Regex/JSONPath rule evaluator (`CLAUDE.md` line 90). Fully implementable in pure Rust (`uee-rule-engine`) using `scraper`/`ego-tree` + `regex` + `serde_json`. |
| **FFI / Bindings** | C ABI, UniFFI, Dart FFI, N-API | `VERIFIED` | `uee-api-ffi` already exists in `Cargo.toml` workspace. |
| **Logging / CLI** | `tracing`, `clap` | `VERIFIED` | Already present in `Cargo.toml`. |

---

## 4. Unverified Assumptions & Known Limitations

### Unverified Assumptions
- `[UNKNOWN — further investigation required]` **Wasmtime on iOS:** `wasmtime = "30"` default JIT requires executable memory (`MAP_JIT` / W^X), which iOS restricts outside entitlements. Whether `wasmtime`'s Pulley bytecode interpreter or precompiled AOT `.cwasm` meets iOS requirements must be verified before Stage D.
- `[UNKNOWN — further investigation required]` **Exact stdin/stdout & HTTP protocol of `runtimeManager` JARs:** Not inspected in INV-01 (assigned to INV-04).

### Known Limitations
- `[VERIFIED]` **Mangayomi Dart-script (`d4rt`) gap:** Rust cannot natively interpret Dart ASTs; only Mangayomi's JS-based sources can run natively in `uee-runtime-quickjs` without an external Dart runtime.
- `[VERIFIED]` **Android APK extension ecosystem:** Aniyomi/CloudStream/IReader/Tsundoku Android extensions are `.apk` files loaded via `DexClassLoader` on Android; on non-Android platforms they rely on `dex2jar` + JVM.

---

## 5. Implementation Implications for UEE (`nativeplugins/`)

1. **Reuse Existing UEE Crates:** Do not recreate `uee-core`, `uee-runtime-manager`, `uee-runtime-quickjs`, `uee-runtime-wasm`, or `uee-cap-source` — extend them with the adapter contract (`uee-adapter-api` or traits in `uee-runtime-manager`).
2. **Add `uee-rule-engine` Crate:** Legado's rule engine is pure data + DOM/Regex evaluation and does not fit `QuickJsRuntime` or `WasmRuntime`; it warrants a dedicated `uee-rule-engine` crate.
3. **Record ADRs for Baseline Deviations:**
   - **ADR needed:** Mangayomi `d4rt` (Dart script) handling strategy.
   - **ADR needed:** Shosetsu Lua execution (`mlua` + Rust polyfills vs. `uee-runtime-jvm` with `kotlin-lib`).
   - **ADR needed:** Wasmtime execution mode on iOS (Pulley interpreter vs. AOT).
4. **Normalize `source.media` Operations:** Align `uee_cap_source::SOURCE_OPERATIONS` (`getChapters`, `getContent`, `getDetails`, etc.) with `DartotsuExtensionBridge`'s `SourceMethods` (`getPageList`, `getVideoList`, `getNovelContent`, `getDetail`, `getPreference`, `setPreference`, `getFilterList`).
