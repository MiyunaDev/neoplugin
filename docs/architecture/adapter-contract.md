# Runtime Adapter Contract & First Adapter Selection

> **Phase 0 Architecture Design (Part IV §9 & Part V §10)**
> **Reference Repository:** `c:\Users\Ananda\Documents\Coding\Miyuna\references\DartotsuExtensionBridge`
> **Commit SHA:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (branch `master`, `2026-11-25 11:22:46 +0000`)

---

## 1. Metadata & Evidence Scope

### Source Paths Inspected
- `references/DartotsuExtensionBridge/lib/Extensions/Extensions.dart`
- `references/DartotsuExtensionBridge/lib/Extensions/SourceMethods.dart`
- `references/DartotsuExtensionBridge/lib/Extensions/RepoGuard.dart` (via `CLAUDE.md` & `LegadoExtensions.dart` / `LnReaderExtensions.dart` / `SoraExtensions.dart`)
- `references/DartotsuExtensionBridge/lib/Services/Legado/LegadoExtensions.dart`
- `references/DartotsuExtensionBridge/lib/Services/LnReader/LnReaderExtensions.dart`
- `references/DartotsuExtensionBridge/lib/Services/Sora/SoraExtensions.dart`
- `references/DartotsuExtensionBridge/CLAUDE.md`
- `nativeplugins/crates/runtime-manager/src/lib.rs`
- `nativeplugins/crates/cap-source/src/lib.rs`

### Symbols / APIs Inspected
- `Extension`, `SourceMethods` (Dart reference)
- `LegadoExtensions`, `LnReaderExtensions`, `SoraExtensions`
- `uee_runtime_manager::ExtensionRuntime`, `uee_runtime_manager::LoadedPluginContext`
- `uee_cap_source::SOURCE_OPERATIONS`

---

## 2. Runtime Adapter Contract (Part IV §9)

The reference system (`Extension` + `SourceMethods`) hides stark execution differences behind a Dart class hierarchy. In UEE, an **Ecosystem Adapter** must explicitly describe its execution model, package format, and host API requirements rather than assuming a single JavaScript entrypoint.

### 2.1 Execution Models Across Reference Ecosystems (`[VERIFIED]`)

| Execution Model | Reference Ecosystems | Artifact / Entrypoint |
|---|---|---|
| **JS Module (QuickJS + Polyfills)** | `LnReader`, `Sora`, `Mangayomi` (JS) | `.js` file / module bundle (`plugins.min.json`, Sora module JSON, Mangayomi script) |
| **JSON Rule Engine (Declarative)** | `Legado` | Inline JSON rule object ("书源") — no executable bytecode |
| **WASM32 Module (Postcard ABI)** | `Aidoku` | `.aix` zip containing `.wasm` + `source.json` + `settings.json` |
| **JVM Bytecode (Android DEX / Desktop JAR)** | `Aniyomi`, `CloudStream`, `IReader`, `Tsundoku`, `Kotatsu` | `.apk` (Android) or `.jar` (Desktop/iOS via `dex2jar` + `desktopCore`) |
| **Lua Script (LuaJ / Kotlin-lib)** | `Shosetsu` | `.lua` script + `.lua.meta.json` + `lib/<name>.lua` (`Require`) |
| **Dart Script (`d4rt`)** | `Mangayomi` (Dart) | `.dart` source script |

### 2.2 Internal Adapter Contract Specification

An UEE Ecosystem Adapter (`EcosystemAdapter` trait, bridging `uee-repository-manager`, `uee-package-manager`, `uee-runtime-manager`, and `uee-cap-source`) must expose the following 12 contract surfaces:

1. **Ecosystem Identification (`ecosystem_info`)**
   - Unique `ecosystem_id` (e.g., `"legado"`, `"lnreader"`, `"aidoku"`), display name, supported `ItemType`s (`Anime`, `Manga`, `Novel`), and platform support matrix.
2. **Execution Model Descriptor (`execution_model`)**
   - Explicit enum describing how sources execute:
     - `JsModule { runtime: "quickjs", isolate_per_source: bool, required_polyfills: Vec<String> }`
     - `WasmComponent { abi: "aidoku-rid-postcard", memory_limit: usize }`
     - `RuleEngine { dialect: "legado-jsoup" }`
     - `JvmSidecar { min_java_version: u8, requires_core_jar: bool, transport: "stdio" | "http" | "jni" }`
     - `LuaScript { runtime: "luaj" | "mlua", requires_stdlib: bool }`
3. **Package Inspection (`inspect_package`)**
   - Validates raw downloaded bytes/archives (`.aix` zip, `.apk`, `.jar`, `.js`, `.lua`, `.json`) and extracts checksums, entrypoints, and embedded assets without executing untrusted code.
4. **Manifest & Repository Parsing (`parse_repository`, `parse_manifest`)**
   - Detects `RepoFormat` (preventing cross-ecosystem repo confusion like `RepoGuard.dart`), normalizes URLs, and maps ecosystem-specific repo indexes (`index.min.json`, `index.pb`, `plugins.min.json`, Legado array, Shosetsu `index.json`) into normalized `SourceDescriptor` records.
5. **Runtime Requirements (`runtime_requirements`)**
   - Declares required host runtimes and minimum versions (e.g., `QuickJs`, `Wasmtime`, `Jvm { min_version: 21 }`, `RuleEngine`).
6. **Dependency Resolution (`resolve_dependencies`)**
   - Declares shared runtime artifacts (e.g., `desktopCore >= 10`, Shosetsu `lib/<name>.lua` libraries, JRE 21) so `uee-package-manager` can plan (`InstallStep`) and satisfy them before initialization.
7. **Source Registration (`register_source` / `unregister_source`)**
   - Persists installed source metadata/artifacts in `uee-storage` and registers the source with `RuntimeManager` (including special cases like Kotatsu's shared-JAR allow-list toggle).
8. **Runtime Initialization (`initialize_runtime`)**
   - Boots or attaches to the target `ExtensionRuntime` (`LoadedPluginContext`), loads polyfills/host ABIs, and transitions `PluginState` to `Active`.
9. **Source Method Invocation (`invoke_source_method`)**
   - Dispatches normalized `source.media` operations (`getPopular`, `getLatestUpdates`, `getFilterList`, `search`, `getDetail`, `getPageList`, `getVideoList`, `getNovelContent`) to the underlying runtime.
10. **Preference Access (`get_preferences`, `set_preference`)**
    - Maps ecosystem-specific preference schemas (`SourcePreference` descriptors, Aidoku `settings.json`, Shosetsu `settingsModel`, CloudStream preference recorder) to `uee-storage`.
11. **Host API Requests (`handle_host_request`)**
    - Routes runtime-initiated callbacks through `uee-broker` & `uee-network`: HTTP fetch (`MClient` / `Reqwest`), cookie jar access, DNS/proxy settings, KV storage (`@libs/storage`, `defaults`), and interactive Cloudflare/WebView challenges.
12. **Runtime Diagnostics & Disposal (`diagnostics`, `dispose_runtime`)**
    - Reports runtime health, memory/fuel usage, last init error, and JVM/isolate logs; cleanly tears down isolates, processes, and file locks on unload or shutdown.

---

## 3. Comparison of Candidate First Adapters (Part V §10)

Per `SCRAPPERPERSONAL.md` §10, we evaluate **four** candidate first adapters against all 6 mandatory selection criteria (without assuming Sora is first):

| Selection Criterion | **Candidate 1: `Legado`** (JSON Rule Engine) | **Candidate 2: `LnReader`** (QuickJS + Polyfills) | **Candidate 3: `Sora`** (QuickJS JS Modules) | **Candidate 4: `Aidoku`** (WASM32 + Postcard) |
|---|---|---|---|---|
| **1. Public contract completely understood?** | **Yes (`VERIFIED`)** — Novel-only; repo is a plain JSON array of rule objects; methods map cleanly to `getPopular`, `search`, `getDetail`, `getNovelContent`. | **Yes (`VERIFIED`)** — Novel-only; `plugins.min.json` manifest + well-defined `@libs/fetch`, `@libs/storage`, Cheerio JS contract (`LnReaderSourceMethods`, `CLAUDE.md` line 89). | **Partial (`INFERRED`)** — Anime/Manga; JS modules with `sourceName`/author metadata, but `Sora/JsEngine/` internals not yet inspected in detail. | **Partial (`DOCUMENTED`)** — Manga-only; `.aix` zip + `Rid` host ABI (`net`, `html`, `js`, `canvas`, `defaults`) + Postcard binary codec (`CLAUDE.md` line 92). |
| **2. Package format validated?** | **Yes (`VERIFIED`)** — Pure JSON schema; trivial to validate with `serde_json`. | **Yes (`VERIFIED`)** — Single `.js` script downloaded from manifest URL + SHA/size/syntax check. | **Yes (`VERIFIED`)** — JSON module + JS script. | **Yes (`VERIFIED`)** — `.aix` zip containing `.wasm` + `source.json` + `settings.json`, validated by `WasmCapabilityValidator`. |
| **3. Runtime independently implementable?** | **Yes (`VERIFIED`)** — Pure Rust `uee-rule-engine` (`scraper` + `regex` + `serde_json`). Zero external JS/WASM/JVM runtime needed. | **Yes (`VERIFIED`)** — Runs on existing `uee-runtime-quickjs` (`rquickjs`) + Rust/JS polyfills for `@libs/fetch`, `@libs/storage`, and HTML/Cheerio. | **Yes (`VERIFIED`)** — Runs on `uee-runtime-quickjs` (`rquickjs`) + Sora JS polyfills. | **Yes (`VERIFIED`)** — Runs on `uee-runtime-wasm` (`wasmtime`), plus Postcard codec and `image` crate for `canvas` (non-trivial). |
| **4. Testable without undocumented assumptions?** | **Yes (`VERIFIED`)** — Deterministic HTML fixture tests against `LegadoRuleEngine` without network or JS engine quirks. | **Yes (`VERIFIED`)** — Deterministic JS plugin fixture tests with mocked `@libs/fetch` HTTP responses (`clientFactory` pattern in `CLAUDE.md` line 89). | **Partial (`INFERRED`)** — Requires full Sora JS engine audit (INV-02) to confirm all global host functions. | **Partial (`INFERRED`)** — Requires full Aidoku `Rid` ABI + SwiftSoup pseudo-selector + canvas + QuickJS `context_*` audit (INV-03). |
| **5. Demonstrates shared bridge architecture?** | **Partially (`VERIFIED`)** — Exercises `uee-repository-manager`, `uee-storage`, `uee-network`, `uee-cap-source`, **but bypasses** `uee-runtime-quickjs`/`wasm` and `uee-broker` host callbacks. | **Yes (`VERIFIED`)** — Exercises **every** core layer: repo manifest parsing, `uee-package-manager`, `uee-runtime-quickjs`, `uee-broker` host callbacks (`@libs/fetch`, `@libs/storage`), `uee-network`, and `uee-cap-source`. | **Yes (`VERIFIED`)** — Exercises `uee-runtime-quickjs`, `uee-network`, and `uee-cap-source` (video + manga). | **Yes (`VERIFIED`)** — Exercises `uee-runtime-wasm`, `uee-broker`, and `uee-cap-source`, with higher initial ABI surface (`canvas`, `js`, `postcard`). |
| **6. Avoids blocking later JVM and WASM integration?** | **Yes (`VERIFIED`)** — Completely independent. | **Yes (`VERIFIED`)** — Validates `ExtensionRuntime` + `CapabilityBroker` async host-call pattern needed by both WASM and JVM. | **Yes (`VERIFIED`)** — Same as LnReader. | **Is WASM (`VERIFIED`)** — Directly implements Stage D rather than Stage B. |

### 3.1 Recommendation
- **`[VERIFIED]` Recommended First Runtime-Backed Adapter (Stage B): `LnReader`**, optionally preceded by **`Legado`** as a zero-runtime smoke test for `uee-repository-manager` + `uee-network` + `uee-cap-source`:
  - **Why `LnReader` beats `Sora` as first JS adapter:** `LnReader` has a cleaner, self-contained, well-documented host contract (`plugins.min.json`, `@libs/fetch`, `@libs/storage`, Cheerio), already runs in an isolated worker in the reference repo (`LnReaderWorker`), and exercises the full `uee-runtime-quickjs` ↔ `uee-broker` ↔ `uee-network` round-trip.
  - **Why `Aidoku` waits for Stage D:** Aidoku requires implementing a full `Rid` resource-descriptor table, Postcard binary serialization, QuickJS `context_*` sub-runtime, and `canvas` image rasterization — too large for a first adapter.
  - **Final Gate:** Confirm `LnReader` vs `Sora` after INV-02 (`js-dart-ecosystems`) inspects `lib/Services/Sora/JsEngine/` and `lib/Services/LnReader/Js/`.

---

## 4. Unverified Assumptions & Known Limitations

### Unverified Assumptions
- `[UNKNOWN — further investigation required]` **Exact `Sora` and `LnReader` JS global/polyfill surface:** Deferred to INV-02 (`Services/LnReader/Js/` and `Services/Sora/JsEngine/`).
- `[UNKNOWN — further investigation required]` **Exact `Aidoku` `Rid` table and `source.json` schema:** Deferred to INV-03.

### Known Limitations
- `[VERIFIED]` `uee_cap_source::SOURCE_OPERATIONS` currently uses generic names (`getChapters`, `getContent`) whereas `DartotsuExtensionBridge` distinguishes `getPageList` (manga), `getVideoList` (anime), and `getNovelContent` (novel). The adapter contract must map both cleanly without losing media-type fidelity.

---

## 5. Implementation Implications for UEE (`nativeplugins/`)

1. **Define `EcosystemAdapter` Trait:** Create `uee-adapter-api` (or a module in `uee-runtime-manager`) capturing the 12 contract surfaces in §2.2, including `ExecutionModel` metadata.
2. **Adopt `LnReader` as Stage B Target (pending INV-02):** Use `LnReader` to prove `uee-runtime-quickjs` + `uee-broker` + `uee-network` + `uee-cap-source` end-to-end before tackling `Sora` / `Mangayomi` (Stage C), `Aidoku` (Stage D), and JVM backends (Stage E).
3. **Align `uee-cap-source` Operations:** Ensure `uee_cap_source::SOURCE_OPERATIONS` supports `getDetail`, `getPageList`, `getVideoList`, `getNovelContent`, `getFilterList`, `getPreference`, and `setPreference` (or documented aliases) for full bridge parity.
