# License, Provenance, and Security Boundary Register

**Document ID:** `INV-07`  
**Phase:** Phase 0 — Mandatory Repository Investigation (`SCRAPPERPERSONAL.md` §3, §14)  
**Reference Repository:** `https://github.com/aayush2622/DartotsuExtensionBridge`  
**Reference Branch:** `master`  
**Reference Commit SHA:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39`  
**Commit Date:** `2026-11-25 11:22:46 +0000`  

---

## 1. Evidence Classification Legend

Every technical conclusion in this document is classified per `SCRAPPERPERSONAL.md` §4:

- **VERIFIED:** Directly confirmed in repository source, build configuration, or asset manifests.
- **DOCUMENTED:** Stated in repository documentation (`README.md`, `EMBEDDED_IOS_NOTES.md`, `THIRD_PARTY_NOTICES.md`, comments) without independent binary/upstream verification.
- **INFERRED:** Plausible architectural or legal/security interpretation derived from verified code/config.
- **UNKNOWN:** Insufficient information in the repository; requires further investigation.
- **NOT_SUPPORTED:** Capability explicitly absent or unsupported in the reference implementation.

---

## 2. Source Paths & Symbols Inspected

### 2.1. Source Paths Inspected
- `LICENSE`, `README.md`, `pubspec.yaml`, `pubspec.lock`, `plugins.json`
- `hook/build.dart`, `hook/native_bundles.json`
- `ffmpeg/` (`ffmpeg-android-arm64`, `ffmpeg-linux-arm64`, `ffmpeg-linux-x64`, `ffmpeg-macos-arm64`, `ffmpeg-macos-x64`, `ffmpeg-windows-x64.exe`)
- `native/mpv/native_library.c`
- `third_party/media_kit_video/LICENSE`, `third_party/media_kit_video/pubspec.yaml`
- `ios/dartotsu_extension_bridge.podspec`, `ios/PrepareEmbeddedRuntime.sh`, `ios/PrepareFfmpegRuntime.sh`, `ios/PrepareTorrServerRuntime.sh`
- `ios/RuntimeSources/THIRD_PARTY_NOTICES.md`, `ios/RuntimeSources/OpenJDKRuntime-Info.plist`, `ios/RuntimeSources/openjdk_runtime_exports.cpp`
- `android/build.gradle.kts`, `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/Handler.kt`, `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/aniyomi/AniyomiBridge.kt`
- `runtimeManager/build.gradle.kts`, `runtimeManager/settings.gradle.kts`, `runtimeManager/gradle/libs.version.toml`, `runtimeManager/EMBEDDED_IOS_NOTES.md`
- `runtimeManager/libraries/commonLib/libs/common-lib.toml`
- `runtimeManager/libraries/commonDesktopLib/libs/commonDesktop-lib.toml`
- `runtimeManager/libraries/commonDesktopLib/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/util/PackageTools.kt`
- `runtimeManager/libraries/commonDesktopLib/src/main/java/xyz/nulldev/androidcompat/webkit/CefHelper.kt`
- `runtimeManager/aniyomi/aniyomiCommon/libs/aniyomiCommon-lib.toml`, `runtimeManager/aniyomi/aniyomiCommon/libs/aniyomiAndroid-lib.toml`
- `runtimeManager/cloudStream/cloudStreamCommon/libs/cloudStreamCommon-lib.toml`
- `runtimeManager/ireader/ireaderCommon/libs/ireaderCommon-lib.toml`
- `runtimeManager/kotatsu/kotatsuCommon/build.gradle.kts`
- `runtimeManager/shosetsu/shosetsuCommon/build.gradle.kts`, `runtimeManager/shosetsu/shosetsuCommon/src/commonMain/kotlin/app/shosetsu/lib/lua/Globals.kt`
- `runtimeManager/tsundoku/tsundokuCommon/build.gradle.kts`
- `lib/Engines/Ffmpeg/FfmpegAddon.dart`, `lib/Engines/Mpv/MpvAddon.dart`, `lib/Engines/TorrentEngine/TorrServerAddon.dart`
- `lib/Engines/JavaScriptEngine/JsEngine.dart`, `lib/Engines/WasmEngine/WasmEngine.dart`
- `lib/Services/Mangayomi/Eval/dart/service.dart`
- `lib/Network/MClient.dart`, `lib/Network/BridgeWebView.dart`

### 2.2. Key Symbols / APIs Inspected
- `FfmpegAddon` (`install`, `_installFull`, `launch`, `_runEmbedded`)
- `MpvAddon` (`_bundles`, `MpvBundle`, `downloadable`, `bundled`)
- `TorrServerAddon` (`ensureStarted`, `startStream`, `_matchesCpu`)
- `JsEngineEnv` (`QuickJsRuntime2`), `WasmEngine` (`Module`, `Instance`), `DartExtensionService` (`D4rt`, `RegistrerBridge`)
- `MClient` (`init`, `download`, `_findProxy`, `_dnsAwareConnect`), `BridgeWebView` (`run`, `OffscreenWebViewSession`, `JavaScriptMode.unrestricted`)
- `Handler` (`loadPlugin`, `loadApiFromPath`, `createPluginLoader`), `PackageTools` (`dex2jar`, `needsConversion`), `CefHelper` (`createClient`, `ensureInitialized`)
- `shosetsuGlobals` (`LuajavaLib`, `Globals`)

---

## 3. Licensing & Provenance Register

### 3.1. Repository License
| Component | Path | License | Classification | Notes |
|---|---|---|---|---|
| `dartotsu_extension_bridge` | `LICENSE`, `README.md` | **Unabandon Public License (UPL)** (incorporates **GPLv3** + mandatory public source availability) | **VERIFIED** | `LICENSE` lines 1–21 explicitly incorporate GPLv3 and mandate public source availability without access restrictions or fees for all derivative works. |

### 3.2. Backend Compatibility Adapters & Upstream Provenance
| Backend / Addon | Upstream Source / Provenance | Declared License | Classification | Notes |
|---|---|---|---|---|
| **Aniyomi** | `aniyomiorg/aniyomi` (`README.md` line 275) | Apache-2.0 | **DOCUMENTED** | Source vendored/adapted in `runtimeManager/aniyomi/` and `plugins.json` (`aniyomiAndroid`, `aniyomiDesktop`). |
| **CloudStream** | `recloudstream/cloudstream` (`README.md` line 276) | **GPL-3.0** | **DOCUMENTED** | Copyleft; `runtimeManager/cloudStream/`. |
| **Tsundoku** | `tsundoku-otaku/tsundoku` (`README.md` line 277) | Apache-2.0 | **DOCUMENTED** | `runtimeManager/tsundoku/`, depends on `:aniyomi:aniyomiCommon`. |
| **Kotatsu** | `KotatsuApp/Kotatsu` (`README.md` line 278) + `UsagiApp/Tsuki:1.0.5` (`kotatsuCommon/build.gradle.kts`) | **GPL-3.0** (Kotatsu) / **UNKNOWN** (Tsuki) | **DOCUMENTED** / **VERIFIED** | `kotatsuCommon/build.gradle.kts` strips `org/koitharu/**` from `Tsuki:1.0.5` to avoid duplicate dex classes. |
| **Legado** | `RyanYuuki/AnymeXExtensionRuntimeBridge` (`README.md` line 279) | **UPL (GPLv3)** | **DOCUMENTED** | Pure-Dart rule engine in `lib/Services/Legado/`. |
| **Mangayomi** | `kodjodevf/mangayomi` (`README.md` line 280) | Apache-2.0 | **DOCUMENTED** | `lib/Services/Mangayomi/` (Dart `d4rt` + QuickJS eval). |
| **Sora** | Original implementation (`README.md` line 283) | **UPL (GPLv3)** (repo license) | **DOCUMENTED** | `lib/Services/Sora/` (QuickJS). |
| **iReader** | Original implementation of public format (`README.md` line 283); uses `io.github.ireaderorg:source-api:1.5.1` (`ireaderCommon-lib.toml`) | **UPL (GPLv3)** (repo) / **UNKNOWN** (`source-api`) | **DOCUMENTED** / **VERIFIED** | `runtimeManager/ireader/` + `plugins.json`. |
| **LnReader** | Original implementation of public format (`README.md` line 283) | **UPL (GPLv3)** (repo license) | **DOCUMENTED** | `lib/Services/LnReader/` (QuickJS). |
| **Aidoku** | Original implementation using `wasd` + `flutter_qjs` (`lib/Services/Aidoku/AidokuHost.dart`) | **UPL (GPLv3)** (repo license) | **VERIFIED** | Not listed in `README.md` credits table, but present in `lib/Services/Aidoku/`. |
| **Shosetsu** | `runtimeManager/shosetsu/` (`org.luaj:luaj-jse:3.0.1`, `app.shosetsu.lib.lua`) | **UPL (GPLv3)** (repo) / Shosetsu Kotlin lib provenance **UNKNOWN** | **VERIFIED** | Uses `app.shosetsu.lib.lua` package namespace (`Globals.kt`, `LuaExtension.kt`). |
| **TorrServerAddon** | `ayman708-UX/torrserver_flutter` architecture + `YouROK/TorrServer` (`MatriX.146.1`) | **GPL-3.0** | **VERIFIED** | `README.md` lines 155, 281; `ios/dartotsu_extension_bridge.podspec` lines 11–17; `TorrServerAddon.dart` line 294. |

### 3.3. Direct Dart / Flutter Dependencies (`pubspec.yaml` & `third_party/`)
| Package | Version / Ref | Source | Purpose in Bridge | License | Classification |
|---|---|---|---|---|---|
| `media_kit_video` | `1.2.5` (`path: third_party/media_kit_video`) | Vendored in `third_party/` | Native video surface/texture plugin | **MIT** (`third_party/media_kit_video/LICENSE`) | **VERIFIED** |
| `flutter_qjs` | `git` (`aayush2622/flutter_qjs.git`, ref `dartotsu-ios-exedir-fix`) | Git fork | QuickJS runtime for Mangayomi JS, Sora, LnReader, Aidoku | **UNKNOWN** (not in repo; upstream QuickJS is MIT) | **VERIFIED** (dep) / **UNKNOWN** (fork license) |
| `d4rt` | `^0.2.6` | `pub.dev` | Dart interpreter for Mangayomi Dart extensions | **UNKNOWN** (pub.dev metadata not in repo) | **VERIFIED** (dep) |
| `wasd` | `^0.6.2` | `pub.dev` | Pure-Dart WebAssembly interpreter for Aidoku | **UNKNOWN** (pub.dev metadata not in repo) | **VERIFIED** (dep) |
| `epubx` | `git` (`kodjodevf/epubx.dart.git`, ref `dev`, `c8203a489fae5683001556b1d323e35f356294fb`) | Git fork | EPUB parsing (`Eval/javascript/utils.dart`) | **UNKNOWN** | **VERIFIED** (dep) |
| `webview_all` | `^1.4.11` | `pub.dev` | Cross-platform WebView & `OffscreenWebViewSession` | **UNKNOWN** | **VERIFIED** (dep) |
| `isar_community` / `isar_community_flutter_libs` | `^3.4.1` | `pub.dev` | Local Isar database | **UNKNOWN** | **VERIFIED** (dep) |
| `hooks` / `code_assets` / `native_toolchain_c` | `>=2.0.2` / `>=1.2.1` / `>=0.19.1` | `pub.dev` | Native assets build hook (`hook/build.dart`) | **UNKNOWN** | **VERIFIED** (dep) |
| `http`, `http_interceptor`, `html`, `xml`, `xpath_selector_html_parser`, `js_packer`, `encrypt`, `crypto`, `archive`, `image`, `ffi`, `get`, `install_plugin`, `installed_apps`, `safe_local_storage`, `uri_parser`, `pseudom`, `synchronized`, `uuid`, `meta`, `collection`, `convert`, `path`, `path_provider`, `plugin_platform_interface`, `intl` | Various (`pubspec.lock`) | `pub.dev` | Networking, HTML/XML/XPath, crypto, archives, FFI, Android APK install/query | **UNKNOWN** (per-package licenses not vendored in repo) | **VERIFIED** (dep) |

### 3.4. JVM / Kotlin / Android Dependencies (`runtimeManager/` & `android/`)
| Module / Catalog | Key Dependencies | Purpose | License | Classification |
|---|---|---|---|---|
| `common-lib.toml` | `kotlinx-coroutines-core:1.11.0`, `okhttp:5.5.0` (+ `logging-interceptor`, `dnsoverhttps`, `brotli`, `zstd`), `okio:3.18.2`, `gson:2.14.0`, `jsoup:1.23.2` | Shared HTTP, JSON, HTML parsing | Apache-2.0 / MIT (standard Maven artifacts; not vendored) | **VERIFIED** (deps) |
| `commonDesktop-lib.toml` | `de.femtopedia.dex2jar:dex-translator:2.4.38`, `dex-tools:2.4.38`, `net.dongliu:apk-parser:2.6.10`, `org.ow2.asm:asm:9.10.1`, `org.graalvm.polyglot:polyglot:25.1.3`, `org.jetbrains.intellij.deps.jcef:jcef:144.0.15-...`, `com.ibm.icu:icu4j:78.3`, `io.insert-koin:koin-core:4.2.2`, `com.github.null2264:injekt-koin`, `io.reactivex:rxjava:1.3.8`, `org.apache.commons:commons-compress:1.28.0`, `com.russhwolf:multiplatform-settings-jvm:1.3.0`, `xmlutil:1.0.1`, `xmlpull:1.1.3.4a` | APK-to-JAR conversion, AndroidCompat layer, JCEF WebView | Mixed (Apache-2.0, BSD, ICU, EPL/GPL/etc. — not audited per-artifact in repo) | **VERIFIED** (deps) |
| `aniyomiCommon-lib.toml` / `aniyomiAndroid-lib.toml` | `kotlinx-serialization-*`, `rxjava:1.3.8`, `com.dampcake:bencode:1.4.2`, `org.nanohttpd:nanohttpd:2.3.1`, `app.cash.quickjs:quickjs-android:0.9.2`, `uy.kohesive.injekt:injekt-core:1.16.1` | Aniyomi/Tachiyomi extension host | Mixed (Apache-2.0, BSD-3-Clause for NanoHTTPD, MIT) | **VERIFIED** (deps) |
| `cloudStreamCommon-lib.toml` | `com.github.TeamNewPipe:NewPipeExtractor:v0.26.3` (**GPL-3.0**), `org.mozilla:rhino:1.8.1` (MPL-2.0), `com.github.Blatzar:NiceHttp:0.4.18`, `me.xdrop:fuzzywuzzy:1.4.0` (**GPL-2.0**), `com.uwetrottmann.tmdb2:tmdb-java:2.10.0`, `retrofit:2.11.0`, `ktor-http:3.5.0`, `ksoup:0.2.6`, `dev.whyoleg.cryptography:*:0.6.0` | CloudStream extension runtime | Includes **GPL-3.0** (`NewPipeExtractor`) and **GPL-2.0** (`fuzzywuzzy`) | **VERIFIED** (deps) |
| `ireaderCommon-lib.toml` | `io.github.ireaderorg:source-api:1.5.1`, `io.github.ireaderorg:ksoup:0.2.6`, `ktor-client-core/cio:3.3.2`, `androidx.datastore:datastore-preferences:1.2.1` | iReader extension runtime | **UNKNOWN** | **VERIFIED** (deps) |
| `kotatsuCommon/build.gradle.kts` | `com.github.UsagiApp:Tsuki:1.0.5` (stripped of `org/koitharu/**`), `org.jsoup:jsoup:1.17.2`, `androidx.collection:collection:1.6.0` | Kotatsu parser host | **UNKNOWN** (`Tsuki`) | **VERIFIED** (deps) |
| `shosetsuCommon/build.gradle.kts` | `org.luaj:luaj-jse:3.0.1` (MIT), `com.google.guava:guava:33.5.0-jre` (Apache-2.0) | Shosetsu Lua runtime | MIT / Apache-2.0 | **VERIFIED** (deps) |
| `android/build.gradle.kts` | `kotlinx-serialization-*`, `kotlin-reflect:2.2.0`, `okio:3.18.2`, `androidx.appcompat:1.7.1`, `material:1.12.0`, `flutter_embedding_debug` | Android Flutter plugin host | Apache-2.0 | **VERIFIED** (deps) |

### 3.5. Binary Assets & Native Runtime Artifacts
| Asset / Artifact | Location / URL | Integrity Check | License / Provenance | Classification |
|---|---|---|---|---|
| **FFmpeg binaries (committed)** | `ffmpeg/ffmpeg-{android-arm64,linux-arm64,linux-x64,macos-arm64,macos-x64,windows-x64.exe}` (~3.9–5.2 MB each) | None in repo | **UNKNOWN** (custom mini-7.1.1 builds; no `LICENSE` or configure flags in `ffmpeg/`) | **VERIFIED** (files) / **UNKNOWN** (license/config) |
| **FFmpeg full fallback** | `BtbN/FFmpeg-Builds` (`*-gpl.zip`/`.tar.xz`), `evermeet.cx/ffmpeg/getrelease/zip` (`FfmpegAddon.dart` lines 100–175) | **None** (no SHA-256 check) | **GPL** (`-gpl` builds) | **VERIFIED** |
| **FFmpeg iOS XCFramework** | `ios/dartotsu_extension_bridge/Frameworks/ffmpeg-v1/DartotsuFfmpeg.xcframework.zip` (optional, `PrepareFfmpegRuntime.sh`) | None | **UNKNOWN** (not committed in repo) | **VERIFIED** (script) |
| **libmpv bundles** | `hook/native_bundles.json` & `MpvAddon.dart` (`Predidit/libmpv-*-build`) | **SHA-256 pinned** per platform/ABI | LGPL-2.1+ / GPL (depending on Predidit build flags) | **VERIFIED** |
| **mpv C wrapper** | `native/mpv/native_event_loop.c`, `native/mpv/native_library.c` | Compiled via `native_toolchain_c` (`hook/build.dart`) | Repo license (**UPL / GPLv3**) | **VERIFIED** |
| **OpenJDK Zero iOS** | `ios/PrepareEmbeddedRuntime.sh` (`1Selxo/Mangatan` `embedded-openjdk-ios13-v16`, `OpenJDK.xcframework.zip`, `java_bundle-device.zip`) | **SHA-256 pinned** | **GPLv2 with Classpath Exception** (`THIRD_PARTY_NOTICES.md`) | **VERIFIED** |
| **iOS OpenJDK loader** | `ios/RuntimeSources/openjdk_runtime_exports.cpp`, `ios_jul_shim/` | Local build in `PrepareEmbeddedRuntime.sh` | Adapted from `kodjodevf/m_extension_server` (**MPL-2.0**, `THIRD_PARTY_NOTICES.md`) | **VERIFIED** |
| **`embedded-bridge.jar`** | `https://github.com/aayush2622/DartotsuExtensionBridge/releases/download/latest/embedded-bridge.jar` | **None** (rolling `latest` tag, conditional curl) | Repo license (**UPL / GPLv3**) | **VERIFIED** |
| **TorrServer iOS XCFramework** | `YouROK/TorrServer` `MatriX.146.1` (`TorrServer-ios-TorrServerKit.xcframework.zip` via `PrepareTorrServerRuntime.sh`) | **SHA-256 pinned** | **GPL-3.0** (statically linked on iOS -> combined work) | **VERIFIED** |
| **TorrServer binaries (non-iOS)** | `YouROK/TorrServer` `MatriX.146.1` (`TorrServerAddon.dart`) | ELF CPU header check (`_matchesCpu`); **no SHA-256 check** | **GPL-3.0** (invoked as subprocess -> mere aggregation) | **VERIFIED** |
| **JCEF / JetBrains Runtime** | Downloaded at runtime by `CefHelper.kt` (`JBR_VERSION = 25.0.4`, `JBR_BUILD = b508.27`) | Version marker file only | **GPLv2+CPE** / **BSD** (CEF) | **VERIFIED** |
| **Backend Plugin APKs/JARs** | `plugins.json` (`releases/download/latest/*-plugin.{apk,jar}` & `*-split.jar`, `desktopCore-plugin.jar`) | **None** (no SHA-256 or signature in `plugins.json`) | Repo (**UPL / GPLv3**) + bundled backend deps (incl. **GPL-3.0**) | **VERIFIED** |

---

## 4. Clean-Room Independence Boundaries (`SCRAPPERPERSONAL.md` §3)

Because `DartotsuExtensionBridge` is licensed under **UPL (GPLv3 + mandatory public source)** and vendors **GPL-3.0** code (`CloudStream`, `Kotatsu`, `TorrServer`), UEE (`nativeplugins/`) **cannot** copy source code from `DartotsuExtensionBridge` without inheriting UPL/GPLv3 copyleft obligations.

### 4.1. Allowed in UEE
1. Studying public architecture, `SourceMethods` contracts, repository index schemas, and package formats.
2. Designing and implementing original Rust traits, structs, and adapters from scratch.
3. Reimplementing publicly documented wire protocols (e.g., TorrServer HTTP API, Legado JSON book-source rules, Aidoku WASM ABI, LNReader/Sora JS host APIs).
4. Invoking external copyleft tools (e.g., `ffmpeg`, `torrserver`, `java` JVM sidecar) as **separate OS subprocesses** over IPC/stdio/HTTP ("mere aggregation" where legally applicable, avoiding static/dynamic linking into the Rust core).
5. Creating original compatibility tests and deterministic fixtures.

### 4.2. Prohibited in UEE
1. Copying Dart, Kotlin, C, C++, Swift, or Shell source files from `DartotsuExtensionBridge` into `nativeplugins/`.
2. Translating `DartotsuExtensionBridge` internal implementation code line-by-line into Rust (derivative work risk).
3. Statically linking GPL-3.0 libraries (such as `TorrServerKit.xcframework` or GPL-built `ffmpeg`/`libmpv`) into the UEE binary without complying with GPL-3.0 source-disclosure terms for the entire combined binary.
4. Shipping `plugins.json` fat JARs/APKs or `ffmpeg/` binaries without independent license review and attribution.
5. Assuming `pub.dev` or Maven dependencies are permissive without verifying each crate/artifact license.

---

## 5. Security Boundary & Threat Assessment

Every extension runtime in `DartotsuExtensionBridge` executes **untrusted third-party code or rules** fetched from external repositories. Below is the verified threat surface.

| Surface | Mechanism in Reference Repo | Threat / Risk | Severity | Classification |
|---|---|---|---|---|
| **Android APK/DEX Loading** | `Handler.kt` (`loadApiFromPath`, `createPluginLoader`) copies APKs to `filesDir/plugins`, extracts `.so` libs with `setExecutable(true)`, and loads via `DexClassLoader`. Extensions are installed via `REQUEST_INSTALL_PACKAGES` (`README.md`). | **Arbitrary native & Dalvik code execution** in the host app's Android UID/process. No APK signature pinning or verification in `Handler.kt`. | **CRITICAL** | **VERIFIED** |
| **Desktop / iOS JVM Loading** | `PackageTools.kt` converts APKs via `dex2jar` + `BytecodeEditor` and loads them in `ChildFirstURLClassLoader`. Desktop runs as a `java -jar` subprocess; iOS runs **in-process** via OpenJDK Zero (`EmbeddedJvm.mm`) with `URLClassLoader` isolation only (no `SecurityManager`, shared process memory & `System.out`/`CookieHandler`). | **Arbitrary JVM bytecode execution** (full filesystem, network, and process-spawn access on desktop; full in-process memory access on iOS). | **CRITICAL** | **VERIFIED** |
| **Lua (`luaj-jse`)** | `shosetsuCommon/.../Globals.kt` line 96 calls `load(LuajavaLib())` inside `shosetsuGlobals()`. | **Arbitrary Java reflection / RCE** (`luajava.bindClass` / `newInstance` allows Lua scripts to invoke `java.lang.Runtime.getRuntime().exec(...)` or access files). | **CRITICAL** | **VERIFIED** |
| **JavaScript (QuickJS & Rhino)** | `JsEngineEnv` (`flutter_qjs` `QuickJsRuntime2`), `LnReaderWorker`, `Sora`, `Mangayomi` JS, `AidokuHost`; CloudStream uses `org.mozilla:rhino:1.8.1`. | **Host bridge abuse / DoS** (infinite loops, memory exhaustion). Rhino on JVM can reflectively access Java classes unless `ClassShutter` is configured (**UNKNOWN** if CloudStream restricts Rhino). QuickJS is sandboxed to registered Dart host functions (`http`, `storage`, `dom`). | **HIGH** | **VERIFIED** (QuickJS/Rhino presence) / **UNKNOWN** (Rhino `ClassShutter`) |
| **Dart (`d4rt`)** | `DartExtensionService` (`d4rt` interpreter + `RegistrerBridge.registerBridge`). | **Sandbox escape / DoS** if `d4rt` exposes unsafe Dart APIs or lacks execution timeouts/memory caps; bounded by registered bridges. | **MEDIUM** | **VERIFIED** |
| **WASM (`wasd`)** | `WasmEngine` (`package:wasd/wasm.dart`) + `AidokuHost`. | **Memory-safe sandboxing** (pure-Dart WASM interpreter, only explicit `Imports` exposed), but **CPU/memory DoS** possible without fuel/metering or memory limits. | **MEDIUM** | **VERIFIED** |
| **WebView & Cloudflare Solver** | `BridgeWebView.dart` (`OffscreenWebViewSession`, `JavaScriptMode.unrestricted`, `addJavaScriptChannel('DartotsuResolver')`, `runJavaScriptReturningResult`) and `CefHelper.kt` (JCEF). | **XSS / arbitrary JS execution in WebView**, cookie exfiltration (`WebViewCookieSync`), and **unrestricted URL navigation** (no scheme allowlist blocking `file://`, `content://`, or `localhost` in `BridgeWebView.run`). | **HIGH** | **VERIFIED** |
| **SSRF & Local Network** | `MClient.dart` (uses app `HttpClient` with custom DoH/proxy, no private-IP blocklist); `Aniyomi` (`NanoHTTPD`); `TorrServerAddon` (local HTTP server). | **SSRF** against `127.0.0.1` / LAN services (including local `TorrServer` or `NanoHTTPD` ports) from malicious extensions making HTTP requests. | **HIGH** | **VERIFIED** |
| **Binary Supply Chain** | `MpvAddon`, `OpenJDK`, `TorrServerKit.xcframework` verify **SHA-256**. However, `FfmpegAddon`, `TorrServerAddon` (non-iOS), `embedded-bridge.jar` (`latest` tag), and `plugins.json` (`latest` tag) have **no SHA-256 or signature verification**. | **Supply-chain / MITM binary substitution** (mitigated only by HTTPS/TLS, vulnerable to compromised rolling `latest` releases). | **HIGH** | **VERIFIED** |

---

## 6. Unverified Assumptions & `UNKNOWN` Items

1. **FFmpeg committed binary provenance & configure flags (`UNKNOWN — further investigation required`)**
   - **What is unknown:** Exact FFmpeg version, source commit, and `./configure` flags (LGPL vs GPL/nonfree codecs) used to build `ffmpeg/ffmpeg-*` (`mini-7.1.1`).
   - **Why it matters:** Determines whether `mini-7.1.1` binaries are LGPL or GPL-encumbered.
   - **Where to investigate:** Git history of `ffmpeg/` or upstream build scripts in `aayush2622/DartotsuExtensionBridge` / `.github/workflows/`.
   - **Resolving evidence:** Build script or `ffmpeg -buildconf` output from the committed binaries.
   - **Safe to continue?** **Yes** — UEE should not redistribute these binaries; UEE should use a clean, documented FFmpeg build or external user-provided binary.

2. **Transitive license audit of `pubspec.lock` and Gradle catalogs (`UNKNOWN — further investigation required`)**
   - **What is unknown:** Exact SPDX licenses of all 100+ transitive packages in `pubspec.lock` and Maven/JitPack artifacts in `runtimeManager/`.
   - **Why it matters:** UEE will use Rust crates (`Cargo.toml`), not Dart/Gradle packages, except where a JVM sidecar is invoked.
   - **Where to investigate:** `pub.dev` and Maven Central POMs for any runtime retained as an external sidecar.
   - **Resolving evidence:** Automated license scan (e.g., `cargo-deny` for Rust, Gradle license plugin for any JVM sidecar).
   - **Safe to continue?** **Yes** for Rust core design.

3. **Rhino `ClassShutter` / sandboxing in CloudStream (`UNKNOWN — further investigation required`)**
   - **What is unknown:** Whether `cloudStreamCommon` configures a `ClassShutter` on `org.mozilla:rhino:1.8.1` or allows arbitrary Java reflection from JS.
   - **Where to investigate:** `runtimeManager/cloudStream/` Kotlin sources referencing `org.mozilla.javascript`.
   - **Safe to continue?** **Yes** for Phase 0; must be resolved before running untrusted CloudStream extensions.

---

## 7. Confirmed Behavior, Known Limitations & UEE Implementation Implications

### Confirmed Behavior
- The reference repo is **UPL (GPLv3 + public source)** and explicitly mixes **GPL-3.0** (`CloudStream`, `Kotatsu`, `TorrServer`), **GPLv2+CPE** (`OpenJDK Zero`), **Apache-2.0** (`Aniyomi`, `Tsundoku`, `Mangayomi`), and **MIT** (`media_kit_video`, `luaj-jse`) components.
- Android/Desktop/iOS JVM backends execute untrusted extension code with **no cryptographic signature verification** and **no OS-level sandbox** (and iOS runs OpenJDK Zero in-process).
- Shosetsu's LuaJ runtime loads `LuajavaLib`, granting Lua scripts full Java reflection.

### Known Limitations
- Rolling `latest` GitHub releases (`plugins.json`, `embedded-bridge.jar`) and `FfmpegAddon` lack SHA-256 pinning.
- `BridgeWebView` and `MClient` lack SSRF protections (private IP / `localhost` / `file://` blocking).

### Implementation Implications for UEE (`nativeplugins/`)
1. **License Isolation:** UEE's Rust core must be written from scratch (permissive or chosen project license) with **zero copied code** from `DartotsuExtensionBridge`. Copyleft runtimes (`TorrServer`, `FFmpeg` GPL builds, JVM sidecars) must remain **out-of-process** via IPC/stdio/HTTP, never statically linked into the UEE core (especially on iOS).
2. **Integrity Pinning:** Every downloadable runtime or sidecar binary in UEE must enforce **SHA-256 (or Ed25519 signature) verification** before execution—never rely on unpinned rolling `latest` URLs.
3. **Runtime Sandboxing:**
   - **Lua:** Use `mlua` with a stripped sandbox (remove `os`, `io`, `package.loadlib`, `debug`, and never expose `Luajava`-style reflection).
   - **WASM:** Use `wasmtime` / `wasmi` with **fuel metering** and memory limits.
   - **JS:** Use `rquickjs` / `boa` with strict memory/stack/execution-time limits and capability-scoped host functions.
   - **Network / WebView:** Implement an SSRF guard in UEE's Rust HTTP layer (`reqwest`) blocking loopback (`127.0.0.0/8`, `::1`), link-local (`169.254.0.0/16`), RFC1918 private ranges, and non-`http(s)` schemes by default.
4. **APK/DEX Warning:** Executing third-party Android DEX/APK extensions natively requires a JVM/Android runtime and carries inherent RCE risk; UEE must clearly isolate any JVM sidecar process and document trust boundaries to host applications.
