# Runtime Compatibility Report

**Reference Repository:** `DartotsuExtensionBridge`  
**Reference Commit SHA:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (`master`, `2026-11-25 11:22:46 +0000`)  
**Investigation Phase:** Phase 0 (INV-03 — Runtime Analyst)

---

## Executive Summary

`DartotsuExtensionBridge` executes 11 distinct extension ecosystems across **six runtime families**:

1. **JavaScript (QuickJS via `flutter_qjs`)** — used by **Mangayomi (JS)**, **Sora**, **LNReader**, and **Aidoku's `js` host import**.
2. **Dart (`d4rt` AST interpreter)** — used by **Mangayomi (Dart)**.
3. **JVM (Android APK/DEX + Desktop `java -jar` Sidecar + iOS Embedded OpenJDK Zero VM)** — used by **Aniyomi**, **CloudStream**, **iReader**, **Tsundoku**, **Kotatsu**, and **Shosetsu**.
4. **WASM (`wasd` interpreter)** — used by **Aidoku** (`.aix` packages).
5. **Lua (LuaJ `org.luaj.vm2` inside JVM)** — used by **Shosetsu**.
6. **Rule Engine (Pure-Dart CSS/JSOUP-style evaluator)** — used by **Legado** (JSON book-source rules).

Every technical conclusion below is classified as `VERIFIED`, `DOCUMENTED`, `INFERRED`, `UNKNOWN`, or `NOT_SUPPORTED`.

---

## 1. JavaScript Runtime (`flutter_qjs` / QuickJS)

### Source Paths Inspected
- `pubspec.yaml`
- `lib/Engines/JavaScriptEngine/JsEngine.dart`
- `lib/Services/Mangayomi/Eval/javascript/service.dart`, `http.dart`, `dom_selector.dart`, `extractors.dart`, `preferences.dart`, `utils.dart`, `js_errors.dart`
- `lib/Services/Sora/JsEngine/JsEngine.dart`, `FetchV2.dart`
- `lib/Services/LnReader/LnReaderWorker.dart`, `Js/Polyfills.dart`, `Js/HttpClient.dart`, `Js/Storage.dart`, `Js/Cheerio.dart`, `Js/HtmlParser.dart`, `Js/Libs.dart`
- `lib/Services/Aidoku/AidokuHost.dart` (`_JsContext`)

### Symbols & APIs Inspected
- `JsEngineEnv` (`QuickJsRuntime2(stackSize: 1024 * 1024 * 4)`, `enableHandlePromises()`, `dispose()`)
- `JsExtensionService` (`MProvider`, `DefaultExtension`, `getJavascriptRuntime()`, `evaluateAsync`, `handlePromise`, `dispose()`)
- `JsExtensionEngine` (`loadModule`, `call`, `sendMessage`, `fjs.bridge_call`, `FetchV2`)
- `LnReaderWorker` / `_Host` (`Isolate.spawn`, `_bootstrap`, `_require`, `JsPolyfills`, `JsHttpClient`, `JsStorage`, `JsHtmlParser`, `JsCheerio`, `JsLibs`)
- `AidokuHost._JsContext` (`QuickJsRuntime2`)

### Confirmed Behavior
- **QuickJS Binding [`VERIFIED`]:** Uses a custom fork of `flutter_qjs` (`https://github.com/aayush2622/flutter_qjs.git`, ref `dartotsu-ios-exedir-fix` in `pubspec.yaml`).
- **Runtime Creation & Ownership [`VERIFIED`]:** Three distinct ownership models exist:
  1. **Mangayomi (`JsExtensionService`):** Lazy per-source `getJavascriptRuntime()` on the caller isolate; evaluates `MProvider` base class + `source.sourceCode` + `var extention = new DefaultExtension();`.
  2. **Sora (`JsExtensionEngine`):** Shared singleton `JsEngineEnv.instance` (`QuickJsRuntime2` with 4 MiB stack + `enableHandlePromises()`). Each module is wrapped into `globalThis['<moduleName>'] = (() => { ... return __exports; })()`.
  3. **LNReader (`LnReaderWorker`):** Dedicated **per-source Dart `Isolate`** (`Isolate.spawn`) owning a `QuickJsRuntime2(stackSize: 1024 * 1024 * 4)` with `enableHandlePromises()`. Host RPCs (`http`, `persist`, `log`) cross `SendPort`/`ReceivePort`.
  4. **Aidoku (`AidokuHost._JsContext`):** On-demand `QuickJsRuntime2(stackSize: 1024 * 1024 * 4)` created when a WASM module calls `js.context_create`.
- **Module Loading & Resolution [`VERIFIED`]:**
  - **Mangayomi:** Single-file script defining `DefaultExtension extends MProvider` (no `require()`).
  - **Sora:** Single-file script wrapped in an IIFE exporting `searchResults`, `extractDetails`, `extractEpisodes`, `extractStreamUrl`, `extractChapters`, `extractImages`.
  - **LNReader:** CommonJS-style `_bootstrap` (`module`, `exports`) plus a **static `require(package)` switch** (`_require`) supporting: `htmlparser2`, `cheerio`, `dayjs`, `urlencode`, `@libs/fetch`, `@libs/novelStatus`, `@libs/isAbsoluteUrl`, `@libs/filterInputs`, `@libs/defaultCover`, `@libs/storage`, `@libs/aes` (throws unsupported error), `@libs/utils`. Arbitrary filesystem/npm `require()` is `NOT_SUPPORTED`.
- **Polyfills [`VERIFIED`]:**
  - **LNReader (`JsPolyfills`):** `TextEncoder`, `TextDecoder`, `btoa`, `atob`, `Intl.DateTimeFormat` (stubbed to UTC), `FormData`, plus `Headers`/`Response` in `JsHttpClient`.
  - **Mangayomi (`JsUtils`):** `console.log`/`warn`/`error`, crypto helpers (`cryptoHandler`, `encryptAESCryptoJS`, `decryptAESCryptoJS`, `decryptAESGCM`, `deobfuscateJsPassword`), `unpackJs`, `unpackJsAndCombine`, `parseEpub`, `parseEpubChapter`, `evaluateJavascriptViaWebview`.
  - **Sora:** `fetchv2` / `fetch` via `fjs.bridge_call` -> `sendMessage("bridge", ...)`.
- **HTTP Integration & Cookies [`VERIFIED`]:**
  - All JS engines delegate HTTP to Dart's `MClient.init()` (`http_interceptor` `InterceptedClient`), **not** a JS-native network stack.
  - **LNReader:** `fetchApi` / `fetchText` / `fetchProto` bridge over `sendMessage("http_*")` -> `SendPort` -> main-isolate `MClient`.
  - **Mangayomi:** `Client` JS class calls `sendMessage("http_head|get|post|put|delete|patch", ...)`.
  - **Sora:** `FetchV2` injects desktop Chrome `User-Agent` and `Accept` defaults and calls `MClient`.
  - Cookie handling is owned by the host `MClient` / `WebViewCookieSync` layer, not QuickJS.
- **DOM Support [`VERIFIED`]:**
  - **Mangayomi (`JsDomSelector`):** Bridges `package:html` (`Document`/`Element`) into JS via integer handles (`_elements[key]`).
  - **LNReader (`JsHtmlParser`, `JsCheerio`):** Implements `htmlparser2` (`Parser`) and `cheerio.load()` backed by `package:html`.
  - **Sora:** No host DOM bridge injected; scripts rely on regex or pure JS.
- **Storage & Preferences [`VERIFIED`]:**
  - **Mangayomi (`JsPreferences`):** `SharedPreferences` JS class (`get`, `getString`, `setString`) backed by Isar `KvStore` via `extension_preferences_providers.dart`.
  - **LNReader (`JsStorage`):** `@libs/storage` (`storage.get/set/delete/clearAll/getAllKeys`) persisted to `KvStore` under `lnreader-storage-<sourceId>`; `localStorage` and `sessionStorage` are read-only stubs returning `null`.
  - **Sora:** No persistent JS storage bridge observed.
- **Async Execution, Cancellation & Disposal [`VERIFIED`]:**
  - Async calls use `evaluateAsync` + `handlePromise` (`QuickJsRuntime2.enableHandlePromises()`).
  - **Cancellation:** No per-call JS interruption/abort token is wired in `JsEngineEnv`, `JsExtensionService`, or `LnReaderWorker`.
  - **Disposal:** `JsExtensionService.dispose()` calls `runtime.dispose()`; `JsEngineEnv.dispose()` calls `_runtime.dispose()`; `LnReaderWorker.dispose()` sends `'dispose'` with a 1s timeout, closes `ReceivePort`, and calls `_isolate.kill(priority: Isolate.immediate)`.

### Unverified Assumptions & Known Limitations
- **UNKNOWN — further investigation required:** Whether `flutter_qjs` fork `dartotsu-ios-exedir-fix` patches QuickJS memory limits or GC thresholds beyond `stackSize: 4 MiB`. *Why it matters:* Determines OOM behavior on iOS/mobile. *Where to investigate:* Upstream `aayush2622/flutter_qjs` branch `dartotsu-ios-exedir-fix`. *Resolution:* Inspect C/CMake sources in that fork. *Can implementation continue without it?* Yes — Rust `rquickjs` has explicit `Runtime::set_memory_limit` and `set_max_stack_size`.
- **Known Limitation:** `@libs/aes` (`gcm`) in LNReader explicitly throws `"@libs/aes is not supported"` (`LnReaderWorker.dart:173`).

### Implementation Implications for UEE (`nativeplugins/`)
- `uee-runtime-js` should use `rquickjs` (or `boa_engine`, though `rquickjs` matches QuickJS ES2023 semantics and `flutter_qjs` behavior).
- **Critical:** Each JS ecosystem expects **different host globals** (`MProvider` + `Client` + `JsDomSelector` for Mangayomi; `fetchv2` + `globalThis[mod]` for Sora; CommonJS `require()` + `cheerio`/`htmlparser2`/`@libs/*` for LNReader). `uee-runtime-js` must provide a core QuickJS sandbox with pluggable **adapter host profiles** rather than a single global namespace.
- Per-source runtime isolation (matching `LnReaderWorker` / `JsExtensionService`) is strongly preferred over Sora's shared `globalThis` singleton to prevent cross-plugin state pollution and enable clean cancellation (`qjs::Runtime::set_interrupt_handler`).

---

## 2. Dart Runtime (`d4rt`)

### Source Paths Inspected
- `pubspec.yaml` (`d4rt: ^0.2.6`)
- `lib/Services/Mangayomi/Eval/dart/service.dart`
- `lib/Services/Mangayomi/Eval/dart/bridge/registrer.dart`
- `lib/Services/Mangayomi/Eval/dart/bridge/m_provider.dart`, `http.dart`, `bridge_cast.dart`

### Symbols & APIs Inspected
- `DartExtensionService` (`_executeLib`, `D4rt()`, `interpreter.execute`, `interpreter.invoke`)
- `RegistrerBridge.registerBridge(D4rt)`
- `MProviderBridged`, `HttpBridge`, `asBridgedList`, `asBridgedMap`

### Confirmed Behavior
- **Interpreter Integration [`VERIFIED`]:** `DartExtensionService` instantiates `D4rt()` (`d4rt: ^0.2.6`), an AST-level Dart interpreter running in-process, **not** a Dart VM or isolate. Before execution, `source.sourceCode` undergoes string rewriting: `.replaceAll('Client(source)', 'Client()')` (`service.dart:32`).
- **Interpreter-Visible Classes (`package:mangayomi/bridge_lib.dart`) [`VERIFIED`]:** `RegistrerBridge.registerBridge` registers 13 bridge modules: `MDocumentBridge`, `MElementBridge`, `FilterBridge`, `HttpBridge` (`Client`/`InterceptedClient`, `BaseRequest`, `Response`), `MMangaBridge`, `MChapterBridge`, `MPagesBridge`, `MProviderBridged`, `MSourceBridge`, `MStatusBridge` (enum), `MTrackBridge`, `MVideoBridge`, `SourcePreferenceBridge`.
- **Registered Host Top-Level Functions [`VERIFIED`]:** `MProviderBridged` registers top-level functions including `getPreferenceValue`, `getPrefStringValue`, `cryptoHandler`, `encryptAESCryptoJS`, `decryptAESCryptoJS`, `decryptAESGCM`, `deobfuscateJsPassword`, `sibnetExtractor`, and other video extractors.
- **Model Conversion & Async [`VERIFIED`]:** `interpreter.invoke(method, args)` returns native Dart objects or `BridgedInstance` wrappers (unwrapped manually in `_toValueList` for filters). Async methods (`getPopular`, `search`, etc.) return `Future`s awaited by `DartExtensionService`.
- **Error Handling [`VERIFIED`]:** `bridge_cast.dart` documents that `d4rt` type-cast errors inside callbacks misattribute failures to the outer bridged method (e.g., `forEach` on `List`), requiring custom `asBridgedList` / `asBridgedMap` guards.
- **Unsupported / Missing Features [`VERIFIED`]:**
  - No `dispose()` lifecycle on `DartExtensionService`.
  - No arbitrary `dart:io` / `dart:ffi` / `dart:isolate` access — only explicitly bridged classes and top-level functions are visible.

### Unverified Assumptions & Known Limitations
- **Known Limitation:** `d4rt` is a Dart-in-Dart interpreter. There is **no** Rust-native `d4rt` implementation.

### Implementation Implications for UEE (`nativeplugins/`)
- **Pure-Rust UEE (`NOT_SUPPORTED` natively):** Executing Dart-language Mangayomi extensions in pure Rust without a Dart host is `NOT_SUPPORTED` unless UEE either:
  1. Delegates Dart-source Mangayomi extensions back to a Dart host callback (via FFI/channel when embedded in Flutter), or
  2. Bundles a Dart AOT/kernel runner (heavyweight).
- Note that Mangayomi supports **both** JS (`JsExtensionService`) and Dart (`DartExtensionService`) sources; `uee-adapter-mangayomi` can support JS Mangayomi extensions natively via `uee-runtime-js` and explicitly mark Dart-lang Mangayomi extensions as host-delegated or unsupported in headless Rust.

---

## 3. JVM Runtime (Android APK/DEX, Desktop Sidecar, iOS Embedded JVM)

### Source Paths Inspected
- `lib/Engines/JavaEngine/Bridge/JavaBridge.dart`, `JavaBridgeFactory.dart`, `SidecarBridge.dart`, `EmbeddedJvmBridge.dart`
- `lib/Engines/JavaEngine/JavaInstaller.dart`, `JavaBridgeServer.dart`, `RuntimePaths.dart`
- `lib/Services/Shared/JvmBackend.dart`, `AndroidApkInstallMixin.dart`, `DesktopCorePlugin.dart`
- `runtimeManager/EMBEDDED_IOS_NOTES.md`, `ANIYOMI_UPDATE_NOTES.md`, `KOTATSU_NOTES.md`
- `ios/RuntimeSources/openjdk_runtime_exports.cpp`, `openjdk_simulator_stub.cpp`, `OpenJDKRuntime-Info.plist`

### Symbols & APIs Inspected
- `JavaBridge` (`init`, `call`, `callStream`, `dispose`, `disposeAndAwaitExit`)
- `createJavaBridge()` (`Platform.isIOS ? EmbeddedJvmBridge() : SidecarBridge()`)
- `SidecarBridge` (`_start`, `_handleLine`, `_handleStreamLine`, `call`, `callStream`, `_restart`, `_killAfterDump`)
- `EmbeddedJvmBridge` (`_startVm`, `init`, `call`, `dispose`, `MethodChannel('dartotsu_extension_bridge/embedded_jvm')`)
- `JavaRuntimeManager` (`_minJavaMajorVersion = 21`)
- `JvmBackend`, `AndroidJvmBackend`, `DesktopJvmBackend`

### Confirmed Behavior
- **Three Execution Topologies [`VERIFIED`]:**
  1. **Android (`AndroidJvmBackend`):** In-process ART/Dalvik VM via Flutter `MethodChannel` (`loadPlugin`, `initClient`). Extensions are installed as Android APKs (`AndroidApkInstallMixin` + `install_plugin`) or loaded via `DexClassLoader` (Kotatsu shared jar).
  2. **Desktop (`SidecarBridge` on Windows/Linux/macOS):** Spawns **one `java` subprocess per backend** (`-Dfile.encoding=UTF-8 -Xms128m -Xmx3072m`, plus `-Djavax.net.ssl.trustStoreType=Windows-ROOT` on Windows). Uses `-jar <pluginJar>` or `-cp <desktopCore>;<pluginJar> com.aayush262.dartotsu_extension_bridge.Main`. Requires **Java >= 21** (`JavaRuntimeManager._minJavaMajorVersion = 21` because `ireader-core` is compiled at class file version 65).
  3. **iOS (`EmbeddedJvmBridge`):** Because iOS forbids `fork`/`exec` and JIT, embeds an **interpreter-only OpenJDK Zero VM** (`OpenJDKRuntime.framework`, `EmbeddedJvm.mm`) in-process, `dlopen`ed with `RTLD_NOW|RTLD_GLOBAL`, Serial GC (`-XX:+UseSerialGC -Xms128m -Xmx512m -Xss8m`), and a dedicated 8 MiB bootstrap `NSThread`.
- **Classpath & Classloader Isolation [`VERIFIED`]:**
  - **Desktop:** Process-level isolation (one JVM per backend) + `ChildFirstURLClassLoader` for individual extension JARs (converted from APK `classes.dex` via `dex2jar` + `BytecodeEditor` + `PackageTools`).
  - **iOS Embedded:** Single shared JVM; each backend JAR (`desktopCore-plugin.jar:<backend>-plugin.jar`) is loaded in its own `URLClassLoader` parented to `ClassLoader.getPlatformClassLoader()`. `ChildFirstURLClassLoader` delegates to `ChildFirstURLClassLoader::class.java.classLoader` so extension classes resolve against the backend's loader rather than the tiny `embedded-bridge.jar` system classpath.
  - **Android Compatibility Shims (`libraries/commonDesktopLib`):** Provides `androidcompat` + `android-jar` stubs + `ChildFirstURLClassLoader` so Android-targeted DEX/APK bytecode runs on standard desktop/iOS JVMs.
- **Native-to-JVM IPC [`VERIFIED`]:**
  - **Sidecar:** Newline-delimited JSON over `stdin`/`stdout`:
    - Request: `{"id": <int>, "method": <str>, "args": <map>, ["stream": true]}` or `{"id": <int>, "cancel": true}`.
    - Response: `{"id": <int>, "success": true, "data": ...}` or `{"id": <int>, "success": false, "error": ...}` or `{"id": <int>, "partial": true, "data": "<json>"}`.
  - **iOS Embedded:** `MethodChannel('dartotsu_extension_bridge/embedded_jvm')` (`start`, `load`, `unload`, `call`) forwarding `{method, args}` -> `{success, data|error, trace}` via JNI (`AttachInvokeDetach` on a concurrent `dispatch_queue`, serialized per-source via `withSourceLock`).
  - **Note on `JavaBridgeServer.dart` [`VERIFIED`]:** A loopback HTTP server (`HttpServer.bind(127.0.0.1, 4567)`) exists in `lib/Engines/JavaEngine/JavaBridgeServer.dart` for Dart-side callbacks, distinct from `SidecarBridge` stdio.
- **Shutdown & Crash Handling [`VERIFIED`]:**
  - **Sidecar:** 120s `_callTimeout`; on timeout (when `!CloudflareSolver.busy`), sends `SIGQUIT` (non-Windows) for a thread dump then kills the process. On unexpected exit (`_SidecarExited`), rejects pending calls, restarts the JVM once, and replays `initializeDesktop` and `initClient`.
  - **iOS Embedded:** Uses `embedded_jvm_start.flag` with a 3-day crash window; if a previous VM boot crashed the app (`hs_err.log` / `jvm.previous.log`), embedded JVM is disabled on subsequent launches.

### Unverified Assumptions & Known Limitations
- **Known Limitation (Aniyomi `extensions-lib 17`):** `HttpServer` (`NanoHTTPD`) is `NOT_SUPPORTED` (`ANIYOMI_UPDATE_NOTES.md:83-87`); extensions subclassing `HttpServer` fail to load.
- **Known Limitation (iOS):** `EmbeddedJvmBridge` has no global VM shutdown (`JavaVM` cannot be cleanly unloaded/restarted in-process on iOS), and `CookieHandler.setDefault` is process-global across backends (`EMBEDDED_IOS_NOTES.md:72,84`).
- **Known Limitation (Kotatsu):** `DexClassLoader` cannot run on plain JVM; desktop/iOS must run `PackageTools.dex2jar` on the shared `classes.dex` jar first (`KOTATSU_NOTES.md:75-100`).

### Implementation Implications for UEE (`nativeplugins/`)
- `uee-runtime-jvm` should adopt the **stdio JSON sidecar protocol** on desktop (`std::process::Command` with `stdin`/`stdout` NDJSON framing, timeout + crash replay), **JNI / Android native bridge** on Android, and **optional embedded OpenJDK Zero** FFI/JNI adapter on iOS.
- Keep `uee-runtime-jvm` backend-agnostic (`init(plugin_jar, library_jars)`, `call`, `call_stream`, `cancel`, `dispose`) so all 6 JVM ecosystems share one transport layer.

---

## 4. WASM Runtime (Aidoku `.aix`)

### Source Paths Inspected
- `pubspec.yaml` (`wasd: ^0.6.2`)
- `lib/Engines/WasmEngine/WasmEngine.dart`
- `lib/Services/Aidoku/AidokuRuntime.dart`, `AidokuHost.dart`, `AidokuWorker.dart`, `AidokuIo.dart`, `Postcard.dart`, `AidokuModels.dart`, `AidokuDates.dart`, `AidokuImages.dart`, `AidokuSelector.dart`, `AidokuSettings.dart`

### Symbols & APIs Inspected
- `WasmEngine` (`instantiate`, `hasExport`, `memory`, `call`, `readBytes`, `writeBytes`)
- `AidokuRuntime` (`load`, `_callExport`, `_describeFailure`, `getPopular`, `getLatestUpdates`, `search`, `getDetail`, `getPageList`, `notify`, `basicLogin`)
- `AidokuHost` (`build()`, `env`, `std`, `net`, `defaults`, `canvas`, `js`, `html`)
- `AidokuWorker` (`Isolate.spawn`, `deliverAidokuReply`)
- `PostcardReader`, `PostcardWriter`

### Confirmed Behavior
- **WASM Engine & Package [`VERIFIED`]:** Uses `wasd: ^0.6.2` (pure-Dart WASM runtime). `.aix` packages are ZIP archives containing `Payload/main.wasm` (base64-encoded in `AidokuSource`) plus `source.json` / `filters.json` / `settings.json`.
- **Execution & Async Host Imports [`VERIFIED`]:** Runs inside a per-source `Isolate` (`AidokuWorker`). Because Aidoku WASM host imports (`net.send`, `net.send_all`, `defaults.get`) are **synchronous** from the WASM guest's perspective, `AidokuWorker` bridges async HTTP/storage on the main isolate back to the worker isolate via a synchronous reply slot (`deliverAidokuReply(slot, reply)`). Calls into `AidokuRuntime` are serialized via `_serial` (`_tail` future chain).
- **Required & Optional WASM Exports [`VERIFIED`]:**
  - Lifecycle/Memory: `start` (called at load), `free_result(ptr)` (called in `finally` after every `_callExport`).
  - Core Source API: `get_search_manga_list`, `get_manga_update`, `get_page_list`.
  - Optional Exports (checked via `hasExport`): `get_listings`, `get_manga_list`, `get_home`, `handle_notification`, `handle_basic_login`, `process_page_image`, `get_image_request`.
- **Required Host Imports (`AidokuHost.build()`) [`VERIFIED`]:**
  - `env`: `print`, `sleep`, `send_partial_result` (no-op), `abort`.
  - `std`: `destroy`, `buffer_len`, `read_buffer`, `current_date`, `utc_offset`, `parse_date`.
  - `net`: `init`, `send`, `send_all`, `set_url`, `set_header`, `set_body`, `set_timeout`, `data_len`, `read_data`, `get_image`, `get_header`, `get_status_code`, `get_url`, `html`, `set_rate_limit`.
  - `defaults`: `get`, `set`.
  - `canvas`: `new_context`, `set_transform`, `copy_image`, `draw_image`, `fill`, `stroke`, `draw_text`, `get_image`, `new_font`, `system_font`, `load_font`, `new_image`, `get_image_data`, `get_image_width`, `get_image_height`.
  - `js`: `context_create`, `context_eval`, `context_eval_async`, `context_get` (backed by QuickJS `_JsContext`), plus `webview_*` (all 10 functions stubbed to `-1`/`-2`).
  - `html`: 40 DOM/CSS-selector functions (`parse`, `parse_fragment`, `select`, `select_first`, `text`, `attr`, `html`, `outer_html`, `child_nodes`, `parent`, `siblings`, `next`, `previous`, etc.) backed by `package:html` + `AidokuSelector`.
- **Memory & Serialization [`VERIFIED`]:**
  - Host-to-guest inputs are passed as integer resource IDs (`rid` in `_resources` map, read via `std.buffer_len`/`std.read_buffer`, freed via `std.destroy`).
  - Guest-to-host outputs return an `i32` pointer `ptr` into WASM linear `memory` (negative values `-2..-9` are error codes). Positive `ptr` points to `[totalLen: i32 LE]` followed by `Postcard`-encoded payload (`totalLen - 8` bytes), or `totalLen == -1` + `[totalBufLen: i32 LE]` + UTF-8 error string. Freed via `free_result(ptr)`.

### Unverified Assumptions & Known Limitations
- **Known Limitation:** All 10 `js.webview_*` Aidoku host imports return `-1`/`-2` (`NOT_SUPPORTED`). Sources requiring WebView inside WASM will fail.

### Implementation Implications for UEE (`nativeplugins/`)
- `uee-runtime-wasm` should use `wasmtime` (desktop/Android/server) or `wasmi` (portable/iOS-no-JIT!). **Critical:** iOS forbids JIT, so `uee-runtime-wasm` **must** support an interpreter backend (`wasmi` or `wasmtime` Pulley interpreter) on iOS.
- Rust can implement `Postcard` directly via the `postcard` crate (verifying exact wire-format compatibility with `Aidoku/Postcard.dart` in Phase 1) and `scraper`/`kuchiki`/`tl` for the 40 `html.*` imports, plus `uee-runtime-js` for `js.context_*`.
- Blocking host imports (`net.send`) inside synchronous WASM calls require either `tokio::runtime::Handle::block_on` on a dedicated blocking thread or `wasmtime` async-fiber support.

---

## 5. Lua Runtime (Shosetsu / LuaJ)

### Source Paths Inspected
- `lib/Services/Shosetsu/ShosetsuExtensions.dart`, `ShosetsuDesktopExtensions.dart`, `ShosetsuSourceMethods.dart`
- `runtimeManager/shosetsu/shosetsuCommon/src/commonMain/kotlin/app/shosetsu/lib/lua/LuaExtension.kt`, `ShosetsuLuaLib.kt`, `Ext.kt`, `Globals.kt`, `LuaLibrary.kt`
- `runtimeManager/shosetsu/shosetsuCommon/src/commonMain/kotlin/com/aayush262/dartotsu_extension_bridge/ShosetsuExtensionApi.kt`
- `runtimeManager/shosetsu/shosetsuCommon/src/commonMain/resources/lua/*.lua`

### Symbols & APIs Inspected
- `LuaExtension` (`hardKeys`, `softKeys`, `defaults`, `exMetaData`)
- `ShosetsuLuaLib` (`LibFunctions`, `DEFAULT_HEADERS`, `DEFAULT_BODY`, `Listing`, `Require`, `_NovelInfo`, `_NovelChapter`, `_NovelStatus`, `_ChapterType`)
- `ShosetsuExtensionApi` (`setupLuaEngine`, `getPopular`, `getLatestUpdates`, `search`, `getDetail`, `getNovelContent`)

### Confirmed Behavior
- **Runtime Architecture [`VERIFIED`]:** In `DartotsuExtensionBridge`, Shosetsu does **not** run on a native C Lua/LuaJIT VM; it runs on **LuaJ (`org.luaj.vm2.*`) inside the JVM** (`shosetsuAndroid-plugin.apk` / `shosetsuDesktop-plugin.jar`), communicating over `MethodChannel` or `JavaBridge`.
- **Script Format [`VERIFIED`]:** `.lua` files with a JSON metadata header extracted by `extractMetaDataSection(content)` (`ExtensionMetaData`), returning a Lua table (`source`) with:
  - Hard keys: `name`, `listings`, `getPassage`, `parseNovel`, `expandURL`, `shrinkURL`.
  - Soft keys: `search` (if `hasSearch == true`), `updateSetting` (if `settings` non-empty).
  - Defaults: `imageURL`, `hasCloudFlare`, `hasSearch`, `isSearchInc`, `searchFilters`, `settings`, `chapterType`, `startIndex`.
- **Library Resolution [`VERIFIED`]:** `Require(name)` invokes `ShosetsuLuaLib.libLoader` (`ShosetsuExtensionManager::loadLibrary`), resolving `.lua` libraries from the extension repository's `lib/` directory and bundled `commonMain/resources/lua/*.lua` (`GET.lua`, `POST.lua`, `NodeVisitor.lua`, `Novel.lua`, `NovelChapter.lua`, `NovelInfo.lua`, `NovelStatus.lua`, `filter.lua`, `pipeline.lua`, etc.).
- **HTTP & HTML Integration [`VERIFIED`]:** `ShosetsuLuaLib` binds `OkHttp` (`Request`, `Headers`, `RequestBody`, `FormBody`, `MediaType`, `CacheControl`, `ShosetsuSharedLib.httpClient = Network.newClient()`) and `Jsoup` (`Jsoup.parse`, `Document`, `Element`, `Node`, `NodeVisitor`) directly into Lua via `CoerceJavaToLua` / `CoerceLuaToJava`.
- **Model Conversion [`VERIFIED`]:** Lua constructors (`_NovelInfo()`, `_NovelChapter()`, `_NovelStatus(int)`, `_ChapterType(int)`, `Listing(...)`) instantiate Kotlin/Java `Novel.Info` and `Novel.Chapter` objects, coerced back via `CoerceLuaToJava.coerce` and serialized to JSON by `ShosetsuExtensionApi`.

### Unverified Assumptions & Known Limitations
- **Known Limitation:** Shosetsu scripts depend on LuaJ's Java reflection/coercion (`CoerceJavaToLua`) to call methods on `org.jsoup.nodes.Document`/`Element` and `okhttp3.Request`/`Response` directly from Lua.

### Implementation Implications for UEE (`nativeplugins/`)
- Two implementation paths exist for `uee`:
  1. **Short-term / 100% compatible:** Run Shosetsu through `uee-runtime-jvm` (same `shosetsuDesktop-plugin.jar` / `shosetsuAndroid-plugin.apk` as `DartotsuExtensionBridge`).
  2. **Native Rust (`uee-runtime-lua` via `mlua`):** Possible only if `uee-runtime-lua` exposes Rust userdata shims matching the exact `Jsoup` (`select`, `selectFirst`, `text`, `attr`, `ownText`, `children`, etc.) and `OkHttp` (`Request.Builder`, `GET`, `POST`, `Headers`) method surfaces expected by Shosetsu Lua scripts and `commonMain/resources/lua/*.lua`.

---

## 6. Rule Engine (Legado)

### Source Paths Inspected
- `lib/Services/Legado/LegadoExtensions.dart`
- `lib/Services/Legado/LegadoSourceMethods.dart`
- `lib/Services/Legado/Models/LegadoSource.dart`
- `lib/Services/Legado/RuleEngine/LegadoRuleEngine.dart`

### Symbols & APIs Inspected
- `LegadoSource` (`fromLegadoJson`, `generateId`)
- `LegadoRuleEngine` (`buildUrl`, `resolveUrl`, `selectElements`, `extractString`, `parseReplacements`, `parseHtml`)
- `LegadoSourceMethods` (`_fetch`, `_list`, `_explore`, `search`, `getPopular`, `getLatestUpdates`, `getDetail`, `getNovelContent`)

### Confirmed Behavior
- **Book-Source JSON Structure [`VERIFIED`]:** No binary or script; each source is a JSON object (`bookSourceName`, `bookSourceUrl`, `bookSourceGroup`, `bookSourceType`, `searchUrl`, `exploreUrl`, `header`, `ruleSearch`, `ruleExplore`, `ruleBookInfo`, `ruleToc`, `ruleContent`, `weight`). ID is `md5("$url|$name")`.
- **Selector Grammar [`VERIFIED`]:** Pure-Dart JSOUP-style CSS selector evaluator (`package:html`):
  - `selector@attr` (`text`, `html`, `href`, `src` with `data-src`/`data-original`/`data-lazy-src` fallbacks, or arbitrary attributes; `@@` literal escape).
  - `a || b` fallback alternation.
  - `sel!N` single-index element exclusion.
  - `:contains(x)` / `:containsOwn(x)` pseudo-selectors (with optional `~` / `+` sibling combinator).
- **Regex Replacement [`VERIFIED`]:** `sel##pattern##replacement###p2##r2` (and `ruleContent.replaceRegex`) using multi-line `RegExp`.
- **URL Templates [`VERIFIED`]:** `{{key}}`, `{{searchKey}}` (URI-encoded), `{{page}}`, `<...{{page}}...>` (stripped when `page <= 1`, unwrapped when `page > 1`), and `url,{"method":"POST","body":"...","headers":{...}}`.
- **Search, Detail, TOC & Content Pagination [`VERIFIED`]:**
  - `exploreUrl` supports newline-separated `Title::url` entries (matched by `hot`/`popular`/`热` or `latest`/`update`/`新`/`更`).
  - `ruleBookInfo.tocUrl` supports `{{@@selector}}` interpolation against the book detail document.
  - `ruleContent.nextContentUrl` loops up to 30 pages with cycle detection (`seen` URL set).
- **Unsupported Upstream Legado Features [`NOT_SUPPORTED`]:**
  - XPath (`//` or `@XPath:`), JSONPath (`$.` or `@Json:`), embedded JS (`<js>...</js>` or `@js:`), `&&` / `%%` combinators, and Legado `class.`/`tag.`/`id.` prefixes are **not** implemented in `LegadoRuleEngine.dart`.

### Implementation Implications for UEE (`nativeplugins/`)
- `uee-rule-engine` can implement `LegadoRuleEngine` 100% natively in Rust (`scraper` + `regex` + `serde_json` + `reqwest`/`uee-network`), with zero external runtime dependencies and full cross-platform support (Android, iOS, Windows, Linux, macOS).
- If broader upstream Legado 3.0 book-source compatibility is desired later, `uee-rule-engine` can optionally delegate `@js:`/`<js>` blocks to `uee-runtime-js` and add XPath/JSONPath evaluators.
