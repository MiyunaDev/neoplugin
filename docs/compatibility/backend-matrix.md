# Backend Compatibility Matrix

**Reference Repository:** `DartotsuExtensionBridge`  
**Reference Commit SHA:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (`master`, `2026-11-25 11:22:46 +0000`)  
**Investigation Phase:** Phase 0 (INV-03 — Runtime Analyst, Part III §6)

---

## Source Paths & Symbols Inspected

- `lib/ExtensionManager.dart` (`ExtensionManager._extensionFactories`)
- `lib/Extensions/Extensions.dart`, `SourceMethods.dart`, `BridgeSourceMethods.dart`
- `lib/Services/Shared/` (`JvmBackend.dart`, `AndroidApkInstallMixin.dart`, `DesktopCorePlugin.dart`, `TachiyomiRepo.dart`, `ProtoReader.dart`, `JsonRepoBackend.dart`, `CloudStreamRepoBackend.dart`, `KotatsuRepoBackend.dart`, `ShosetsuRepoBackend.dart`)
- `lib/Services/Mangayomi/` (`MangayomiExtensions.dart`, `MangayomiSourceMethods.dart`, `Eval/javascript/`, `Eval/dart/`)
- `lib/Services/Sora/` (`SoraExtensions.dart`, `SoraSourceMethods.dart`, `JsEngine/`)
- `lib/Services/LnReader/` (`LnReaderExtensions.dart`, `LnReaderSourceMethods.dart`, `LnReaderWorker.dart`)
- `lib/Services/Legado/` (`LegadoExtensions.dart`, `LegadoSourceMethods.dart`, `RuleEngine/LegadoRuleEngine.dart`)
- `lib/Services/Aidoku/` (`AidokuExtensions.dart`, `AidokuSourceMethods.dart`, `AidokuRuntime.dart`, `AidokuHost.dart`)
- `lib/Services/Aniyomi/` (`AniyomiExtensions.dart`, `AniyomiDesktopExtensions.dart`, `AniyomiSourceMethods.dart`)
- `lib/Services/CloudStream/` (`CloudStreamExtensions.dart`, `CloudStreamDesktopExtensions.dart`, `CloudStreamSourceMethods.dart`)
- `lib/Services/IReader/` (`IReaderExtensions.dart`, `IReaderDesktopExtensions.dart`, `IReaderSourceMethods.dart`)
- `lib/Services/Tsundoku/` (`TsundokuExtensions.dart`, `TsundokuDesktopExtensions.dart`, `TsundokuSourceMethods.dart`)
- `lib/Services/Kotatsu/` (`KotatsuExtensions.dart`, `KotatsuDesktopExtensions.dart`, `KotatsuSourceMethods.dart`)
- `lib/Services/Shosetsu/` (`ShosetsuExtensions.dart`, `ShosetsuDesktopExtensions.dart`, `ShosetsuSourceMethods.dart`)
- `runtimeManager/` (`ANIYOMI_UPDATE_NOTES.md`, `EMBEDDED_IOS_NOTES.md`, `KOTATSU_NOTES.md`, `shosetsu/`)
- `test/` (`lnreader_html_stream_test.dart`, etc.)

---

## 1. High-Level Inventory (`VERIFIED`)

| # | Ecosystem | Content Domain (`supports*`) | Runtime Family | Package Format | Platform Availability |
|---|---|---|---|---|---|
| 1 | **Mangayomi** | Anime, Manga, Novel | QuickJS (`flutter_qjs`) **or** Dart (`d4rt`) | JS or Dart source text (stored in Isar) | Android, iOS, Windows, Linux, macOS |
| 2 | **Sora** | Anime, Manga (Novel = `false`) | QuickJS (`flutter_qjs` singleton) | JSON module + JS script | Android, iOS, Windows, Linux, macOS |
| 3 | **LNReader** | Novel only | QuickJS (`flutter_qjs` per-source `Isolate`) | JS plugin script (`exports.default`) | Android, iOS, Windows, Linux, macOS |
| 4 | **Legado** | Novel only | Pure-Dart Rule Engine (`LegadoRuleEngine`) | JSON book-source rules (`书源`) | Android, iOS, Windows, Linux, macOS |
| 5 | **Aidoku** | Manga only | WASM (`wasd` per-source `Isolate`) + QuickJS | `.aix` ZIP (`Payload/main.wasm` + JSON) | Android, iOS, Windows, Linux, macOS |
| 6 | **Aniyomi** | Anime, Manga (Novel = `false`) | JVM (Android ART / Desktop Sidecar / iOS Zero) | `.apk` (Android) / `.apk`->`dex2jar` (Desktop/iOS) | Android, iOS (Embedded), Win/Linux/macOS |
| 7 | **CloudStream** | Anime/Video only (`supportsManga/Novel = false`) | JVM (Android ART / Desktop Sidecar / iOS Zero) | `.cs3` / `.apk` plugin artifacts | Android, iOS (Embedded), Win/Linux/macOS |
| 8 | **iReader** | Novel only | JVM (Android ART / Desktop Sidecar / iOS Zero) | `.apk` / `.jar` | Android, iOS (Embedded), Win/Linux/macOS |
| 9 | **Tsundoku** | Novel only (`supportsAnime/Manga = false` in repo) | JVM (Android ART / Desktop Sidecar / iOS Zero) | `.apk` / `.jar` | Android, iOS (Embedded), Win/Linux/macOS |
| 10 | **Kotatsu** | Manga only | JVM (Android `DexClassLoader` / Desktop `dex2jar`) | Shared `plugin.jar` (`classes.dex`) + allow-list | Android, iOS (Embedded), Win/Linux/macOS |
| 11 | **Shosetsu** | Novel only | LuaJ (`org.luaj.vm2`) inside JVM | `.lua` scripts + `.lua` libraries | Android, iOS (Embedded), Win/Linux/macOS |

> **Verified Correction vs. Initial Assumptions:** In `DartotsuExtensionBridge` (`TsundokuExtensions.dart:41-44`, `TsundokuDesktopExtensions.dart:38-41`), **Tsundoku** sets `supportsAnime => false` and `supportsManga => false` (it is **Novel-only** in this revision).

---

## 2. Detailed Backend Matrix

### 2.1. Non-JVM Backends (Cross-Platform Native/Script)

| Attribute | Mangayomi | Sora | LNReader | Legado | Aidoku |
|---|---|---|---|---|---|
| **Runtime** | QuickJS (`JsExtensionService`) or `d4rt` (`DartExtensionService`) [`VERIFIED`] | QuickJS (`JsExtensionEngine` via `JsEngineEnv` singleton) [`VERIFIED`] | QuickJS (`LnReaderWorker` per-source `Isolate`) [`VERIFIED`] | Pure-Dart `LegadoRuleEngine` (`package:html`) [`VERIFIED`] | `wasd` WASM in `AidokuWorker` `Isolate` + `QuickJsRuntime2` [`VERIFIED`] |
| **Package Format** | Inline JS/Dart source code (`MSource.sourceCode`) [`VERIFIED`] | Module metadata JSON + JS script [`VERIFIED`] | CommonJS-wrapped JS (`exports.default`) [`VERIFIED`] | JSON book-source object (`LegadoSource`) [`VERIFIED`] | `.aix` ZIP containing `Payload/main.wasm`, `source.json`, `filters.json`, `settings.json` [`VERIFIED`] |
| **Repository Format** | JSON index (`JsonRepoBackend`) [`VERIFIED`] | JSON module index [`VERIFIED`] | JSON plugin manifest index [`VERIFIED`] | JSON array / object of book-sources [`VERIFIED`] | JSON index (`index.min.json` / Aidoku repo JSON) [`VERIFIED`] |
| **Installation Method** | Fetch & persist `MSource` in Isar [`VERIFIED`] | Fetch & store JS module in `KvStore` [`VERIFIED`] | Fetch JS code & store in `KvStore` [`VERIFIED`] | Parse JSON & store in `KvStore` [`VERIFIED`] | Download `.aix`, `ZipDecoder` extract, base64-encode WASM [`VERIFIED`] |
| **Update Mechanism** | Version comparison on repo refresh [`VERIFIED`] | Version comparison on repo refresh [`VERIFIED`] | Version comparison on repo refresh [`VERIFIED`] | Re-import/overwrite by generated MD5 `id` [`VERIFIED`] | Version comparison on repo refresh [`VERIFIED`] |
| **Source API Mapping** | Full: `getPopular`, `getLatestUpdates`, `search`, `getFilterList`, `getDetail`, `getPageList`, `getVideoList`, `getNovelContent`, `getPreference`, `setPreference` [`VERIFIED`] | `search`, `getDetail`, `getPageList` (manga), `getVideoList` (anime); `getPopular`/`getLatestUpdates` alias `search("One Piece", ...)` [`VERIFIED`] | `getPopular`, `getLatestUpdates`, `search`, `getDetail`, `getNovelContent`, `getPreference`, `setPreference`; `getPageList`/`getVideoList` stubbed `[]` [`VERIFIED`] | `getPopular`/`getLatestUpdates` (`exploreUrl`), `search`, `getDetail`, `getNovelContent`; `getVideoList` stubbed `[]`, `getPreference` `[]` [`VERIFIED`] | `getPopular`, `getLatestUpdates`, `search`, `getFilterList`, `getDetail`, `getPageList`, `getPreference`, `setPreference`; `getVideoList`/`getNovelContent` stubbed [`VERIFIED`] |
| **Host APIs Required** | `MClient`, `package:html`, `xpath_selector`, `encrypt`/`crypto`, `js_packer`, `epubx`, `WebView`, `KvStore` [`VERIFIED`] | `MClient` (`FetchV2`), `JsEngineEnv` [`VERIFIED`] | `MClient`, `package:html` (`Cheerio`/`HtmlParser`), `KvStore` (`@libs/storage`) [`VERIFIED`] | `MClient`, `package:html` [`VERIFIED`] | `MClient`, `package:html`, `image` (`canvas.*`), `QuickJsRuntime2` (`js.context_*`), `KvStore` (`defaults.*`), `Postcard` [`VERIFIED`] |
| **Dependencies** | `flutter_qjs`, `d4rt` (`^0.2.6`), `html`, `encrypt`, `js_packer`, `epubx` [`VERIFIED`] | `flutter_qjs` [`VERIFIED`] | `flutter_qjs`, `html` [`VERIFIED`] | `html`, `crypto` [`VERIFIED`] | `wasd` (`^0.6.2`), `archive`, `html`, `image`, `flutter_qjs` [`VERIFIED`] |
| **Platform Availability** | All 5 platforms [`VERIFIED`] | All 5 platforms [`VERIFIED`] | All 5 platforms [`VERIFIED`] | All 5 platforms [`VERIFIED`] | All 5 platforms [`VERIFIED`] |
| **Unsupported Functionality** | `d4rt` has no `dart:io`/`ffi`/`isolate`; `JsExtensionService` has no call cancellation [`VERIFIED`] | No native `getPopular`/`getLatestUpdates` (hardcoded `"One Piece"`), no `getPreference`, no DOM bridge [`VERIFIED`] | `@libs/aes` (`gcm`) throws unsupported; arbitrary `require()` unsupported [`VERIFIED`] | XPath, JSONPath, `<js>`/`@js:` blocks, `&&`/`%%` combinators [`VERIFIED`] | `js.webview_*` (all 10 imports return `-1`/`-2`), `env.send_partial_result` (no-op) [`VERIFIED`] |
| **Security Considerations** | Arbitrary JS/Dart execution; `evaluateJavascriptViaWebview` runs in WebView; shared `MClient` cookies [`VERIFIED`] | Shared singleton QuickJS `globalThis` across modules (cross-module state leak risk) [`VERIFIED`] | Per-source `Isolate` + QuickJS; `KvStore` namespaced per `sourceId` [`VERIFIED`] | No script execution (CSS/regex only); ReDoS risk on untrusted regexes [`INFERRED`] | Per-source `Isolate` + WASM memory sandbox; `env.abort` trapped [`VERIFIED`] |
| **Test Evidence** | `UNKNOWN` (no dedicated Mangayomi unit test in `test/`) | `UNKNOWN` (no dedicated Sora test in `test/`) | `test/lnreader_html_stream_test.dart` [`VERIFIED`] | `UNKNOWN` (no dedicated Legado test in `test/`) | `UNKNOWN` (no dedicated Aidoku test in `test/`) |

---

### 2.2. JVM-Hosted Backends (Android Native + Desktop Sidecar + iOS Embedded Zero)

| Attribute | Aniyomi | CloudStream | iReader | Tsundoku | Kotatsu | Shosetsu |
|---|---|---|---|---|---|---|
| **Runtime** | Android ART / Sidecar JVM (Java 21+) / iOS OpenJDK Zero [`VERIFIED`] | Android ART / Sidecar JVM (Java 21+) / iOS OpenJDK Zero [`VERIFIED`] | Android ART / Sidecar JVM (Java 21+) / iOS OpenJDK Zero [`VERIFIED`] | Android ART / Sidecar JVM (Java 21+) / iOS OpenJDK Zero [`VERIFIED`] | Android `DexClassLoader` / Sidecar JVM (`dex2jar`) / iOS OpenJDK Zero [`VERIFIED`] | LuaJ (`org.luaj.vm2`) on Android ART / Sidecar JVM / iOS OpenJDK Zero [`VERIFIED`] |
| **Package Format** | `.apk` (Android) / `.apk` converted via `dex2jar` (Desktop/iOS) [`VERIFIED`] | `.cs3` / `.apk` plugin [`VERIFIED`] | `.apk` / `.jar` [`VERIFIED`] | `.apk` / `.jar` [`VERIFIED`] | Single shared `plugin.jar` (`classes.dex`) [`VERIFIED`] | `.lua` script + `.lua` libraries [`VERIFIED`] |
| **Repository Format** | `index.min.json` or gzipped protobuf `index.pb` (`TachiyomiRepo`) [`VERIFIED`] | CloudStream repo JSON (`CloudStreamRepoBackend`) [`VERIFIED`] | `index.min.json` (`TachiyomiRepo`) [`VERIFIED`] | `index.min.json` (`TachiyomiRepo`) [`VERIFIED`] | Direct single `plugin.jar` URL (`KotatsuRepoBackend`) [`VERIFIED`] | Shosetsu repo `index.json` (`ShosetsuRepoBackend`) [`VERIFIED`] |
| **Installation Method** | Android: `install_plugin` APK; Desktop/iOS: download APK to `extensionsDir` [`VERIFIED`] | Android: `install_plugin` APK; Desktop/iOS: download plugin to `extensionsDir` [`VERIFIED`] | Android: `install_plugin` APK; Desktop/iOS: download to `extensionsDir` [`VERIFIED`] | Android: `install_plugin` APK; Desktop/iOS: download to `extensionsDir` [`VERIFIED`] | Download shared `plugin.jar`; toggle source ID in `KvStore` allow-list [`VERIFIED`] | Download `.lua` script + required `.lua` libs to `extensionsDir` [`VERIFIED`] |
| **Update Mechanism** | `versionCode` / `version` comparison; `ExtensionUpdateConflict` on signature mismatch [`VERIFIED`] | Version comparison; `DesktopPlugin.autoUpdate()` for runtime JAR [`VERIFIED`] | Version comparison; `DesktopPlugin.autoUpdate()` for runtime JAR [`VERIFIED`] | Version comparison; `DesktopPlugin.autoUpdate()` for runtime JAR [`VERIFIED`] | No per-source version check; `updateSource` re-fetches shared JAR [`VERIFIED`] | Version comparison (`ExtensionMetaData.version`) [`VERIFIED`] |
| **Source API Mapping** | `getPopular`, `getLatestUpdates`, `getFilterList`, `search`, `getDetail`, `getPageList`, `getVideoList`, `getPreference`, `setPreference`; `getNovelContent` stubbed [`VERIFIED`] | `getPopular`, `getLatestUpdates`, `getFilterList`, `search`, `getDetail`, `getVideoList` / `getVideoStream`, `getPreference`, `setPreference`; `getPageList`/`getNovelContent` stubbed [`VERIFIED`] | `getPopular`, `getLatestUpdates`, `getFilterList`, `search`, `getDetail`, `getNovelContent`; `getPageList`/`getVideoList`/`getPreference` stubbed [`VERIFIED`] | `getPopular`, `getLatestUpdates`, `getFilterList`, `search`, `getDetail`, `getNovelContent`; `getPageList`/`getVideoList` stubbed [`VERIFIED`] | `getPopular`, `getLatestUpdates`, `getFilterList`, `search`, `getDetail`, `getPageList`, `getPreference`, `setPreference`; `getVideoList`/`getNovelContent` stubbed [`VERIFIED`] | `getPopular`, `getLatestUpdates`, `getFilterList`, `search`, `getDetail`, `getNovelContent`, `getPreference`, `setPreference`; `getPageList`/`getVideoList` stubbed [`VERIFIED`] |
| **Host APIs Required** | `NativeNetwork` (`initClient`), `androidcompat`, `dex2jar`, `BytecodeEditor`, `MethodChannel` / `JavaBridge` [`VERIFIED`] | `NativeNetwork`, `androidcompat`, `MethodChannel` / `JavaBridge` [`VERIFIED`] | `NativeNetwork`, `androidcompat`, `MethodChannel` / `JavaBridge` [`VERIFIED`] | `NativeNetwork`, `androidcompat`, `MethodChannel` / `JavaBridge` [`VERIFIED`] | `NativeNetwork`, `androidcompat`, `dex2jar` (Desktop), `MethodChannel` / `JavaBridge` [`VERIFIED`] | `NativeNetwork`, `OkHttp`, `Jsoup`, `MethodChannel` / `JavaBridge` [`VERIFIED`] |
| **Dependencies** | `aniyomiAndroid-plugin.apk` / `aniyomiDesktop-plugin.jar` + `desktopCore-plugin.jar` + JRE 21+ [`VERIFIED`] | `cloudStreamAndroid-plugin.apk` / `cloudStreamDesktop-plugin.jar` + `desktopCore-plugin.jar` + JRE 21+ [`VERIFIED`] | `ireaderAndroid-plugin.apk` / `ireaderDesktop-plugin.jar` + `desktopCore-plugin.jar` + JRE 21+ [`VERIFIED`] | `tsundokuAndroid-plugin.apk` / `tsundokuDesktop-plugin.jar` + `desktopCore-plugin.jar` + JRE 21+ [`VERIFIED`] | `kotatsuAndroid-plugin.apk` / `kotatsuDesktop-plugin.jar` + `desktopCore-plugin.jar` + JRE 21+ [`VERIFIED`] | `shosetsuAndroid-plugin.apk` / `shosetsuDesktop-plugin.jar` + `desktopCore-plugin.jar` + JRE 21+ [`VERIFIED`] |
| **Platform Availability** | Android, iOS (Embedded), Win, Linux, macOS [`VERIFIED`] | Android, iOS (Embedded), Win, Linux, macOS [`VERIFIED`] | Android, iOS (Embedded), Win, Linux, macOS [`VERIFIED`] | Android, iOS (Embedded), Win, Linux, macOS [`VERIFIED`] | Android, iOS (Embedded), Win, Linux, macOS [`VERIFIED`] | Android, iOS (Embedded), Win, Linux, macOS [`VERIFIED`] |
| **Unsupported Functionality** | `extensions-lib 17` `HttpServer` (`NanoHTTPD`) & `Video.memo` `NOT_SUPPORTED` [`DOCUMENTED`] | `getPageList` / `getNovelContent` `NOT_SUPPORTED` [`VERIFIED`] | `getPreference` / `getPageList` / `getVideoList` `NOT_SUPPORTED` [`VERIFIED`] | `supportsAnime`/`supportsManga` disabled (`false`) [`VERIFIED`] | Per-source updates `NOT_SUPPORTED`; `getVideoList`/`getNovelContent` `NOT_SUPPORTED` [`VERIFIED`] | `getPageList`/`getVideoList` `NOT_SUPPORTED` [`VERIFIED`] |
| **Security Considerations** | Executes untrusted DEX/JVM bytecode; Android requires APK install permission; `ChildFirstURLClassLoader` isolates extension JARs [`VERIFIED`] | Executes untrusted DEX/JVM bytecode; `SidecarBridge` process isolation on desktop [`VERIFIED`] | Executes untrusted DEX/JVM bytecode; Java 21+ required [`VERIFIED`] | Executes untrusted DEX/JVM bytecode [`VERIFIED`] | Single shared JAR loaded into `URLClassLoader` / `DexClassLoader` [`VERIFIED`] | LuaJ `CoerceJavaToLua` exposes Java objects; `libLoader` restricts `Require` to repo/bundled libs [`VERIFIED`] |
| **Test Evidence** | `ANIYOMI_UPDATE_NOTES.md`: `./gradlew buildAllPlugins`, `index.pb` decoder tested; runtime extension calls unverified [`DOCUMENTED`] | `scripts/cloudstream_test.py` present [`VERIFIED`] | `UNKNOWN` (no Dart unit test in `test/`) | `UNKNOWN` (no Dart unit test in `test/`) | `KOTATSU_NOTES.md` mentions `test/services/kotatsu_test.dart` (not present at this commit) [`DOCUMENTED`] | `UNKNOWN` (no Dart unit test in `test/`) |

---

## 3. Unverified Assumptions & Known Limitations

- **UNKNOWN — further investigation required:** `test/services/kotatsu_test.dart` is referenced in `runtimeManager/KOTATSU_NOTES.md:60` but does not exist in `test/` at commit `32ebcba39f17ce27bff2ede6b02a71827b50cb39`. *Impact:* Low — `KotatsuSource` model serialization can be verified directly from `lib/Services/Kotatsu/*/Models/Source.dart`. *Can implementation continue without it?* Yes.
- **Known Limitation (Test Coverage):** In `test/`, only `lnreader_html_stream_test.dart` directly tests a source-ecosystem component; most backend verification in `DartotsuExtensionBridge` is documented in `runtimeManager/*.md` notes or manual app runs.

---

## 4. Implementation Implications for UEE (`nativeplugins/`)

1. **Tier 1 (Pure Rust Native):**
   - `uee-rule-engine` -> **Legado** (zero external runtime dependencies).
   - `uee-runtime-js` (`rquickjs`) -> **Mangayomi (JS)**, **Sora**, **LNReader** (with per-adapter host profiles).
   - `uee-runtime-wasm` (`wasmtime` / `wasmi` for iOS) -> **Aidoku** (plus `uee-runtime-js` for `js.context_*`).
2. **Tier 2 (JVM Sidecar / Android / iOS Embedded Bridge):**
   - `uee-runtime-jvm` -> **Aniyomi**, **CloudStream**, **iReader**, **Tsundoku**, **Kotatsu**, **Shosetsu**. All six can reuse the existing `*-plugin.jar` + `desktopCore-plugin.jar` stdio NDJSON sidecar protocol on desktop and Android/iOS native bridges.
3. **Tier 3 (Optional / Host-Delegated):**
   - **Mangayomi (Dart / `d4rt`):** `NOT_SUPPORTED` in pure Rust; requires either a Dart host callback bridge or deprecation in favor of JS Mangayomi extensions.
   - **Shosetsu (Native Lua):** Can run via `uee-runtime-jvm` immediately, or optionally via `uee-runtime-lua` (`mlua`) if `Jsoup`/`OkHttp` Lua userdata shims are implemented.
