# Platform Bridge Investigation Report

- **Task ID:** INV-04 (Platform Analyst)
- **Scope:** `SCRAPPERPERSONAL.md` §5.7 (Native Platform Bridge) & Part VI §12–13 (Native Core Integration & Platform-Specific Requirements)
- **Reference Repository:** `references/DartotsuExtensionBridge`
- **Reference Repository Commit:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (branch `master`, `2026-11-25 11:22:46 +0000`)

---

## Evidence Classification Legend

- `VERIFIED`: Directly observed in source code, build scripts, or configuration files in the pinned commit.
- `DOCUMENTED`: Explicitly stated in repository documentation (`runtimeManager/EMBEDDED_IOS_NOTES.md`, comments in podspec/build hooks).
- `INFERRED`: Logically deduced from observed code and platform mechanics without direct runtime execution.
- `UNKNOWN`: Cannot be confirmed from static inspection of the repository alone.
- `NOT_SUPPORTED`: Explicitly unsupported or absent in the reference repository.

---

## 1. Source Paths Inspected

### Build & Plugin Manifest
- `pubspec.yaml`
- `hook/build.dart`
- `hook/native_bundles.json`
- `hook/src/apple.dart`
- `hook/src/bundles.dart`
- `hook/src/process.dart`

### Android
- `android/build.gradle.kts`
- `android/proguard-rules.pro`
- `android/src/main/AndroidManifest.xml`
- `android/src/main/res/xml/network_security_config.xml`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/DartotsuExtensionBridgePlugin.kt`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/Handler.kt`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/CustomMethods.kt`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/Logger.kt`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/aniyomi/AniyomiBridge.kt`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/cloudStream/CloudStreamBridge.kt`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/ireader/IreaderBridge.kt`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/kotatsu/KotatsuBridge.kt`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/shosetsu/ShosetsuBridge.kt`
- `android/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/tsundoku/TsundokuBridge.kt`

### iOS
- `ios/dartotsu_extension_bridge.podspec`
- `ios/dartotsu_extension_bridge/Package.swift`
- `ios/PrepareEmbeddedRuntime.sh`
- `ios/PrepareFfmpegRuntime.sh`
- `ios/PrepareTorrServerRuntime.sh`
- `ios/dartotsu_extension_bridge/Sources/dartotsu_extension_bridge/DartotsuExtensionBridgePlugin.swift`
- `ios/dartotsu_extension_bridge/Sources/dartotsu_extension_bridge/TorrServerBridge.swift`
- `ios/dartotsu_extension_bridge/Sources/dartotsu_extension_bridge/PrivacyInfo.xcprivacy`
- `ios/dartotsu_extension_bridge/Sources/dartotsu_embedded_jvm/include/EmbeddedJvm.h`
- `ios/dartotsu_extension_bridge/Sources/dartotsu_embedded_jvm/EmbeddedJvm.mm`
- `ios/dartotsu_extension_bridge/Sources/dartotsu_embedded_jvm/ffmpeg_keep.c`
- `ios/RuntimeSources/openjdk_runtime_exports.cpp`
- `ios/RuntimeSources/openjdk_simulator_stub.cpp`
- `runtimeManager/EMBEDDED_IOS_NOTES.md`

### Linux & Windows
- `linux/CMakeLists.txt`
- `linux/dartotsu_extension_bridge_plugin.cc`
- `linux/dartotsu_extension_bridge_plugin_private.h`
- `linux/include/dartotsu_extension_bridge/dartotsu_extension_bridge_plugin.h`
- `windows/CMakeLists.txt`
- `windows/dartotsu_extension_bridge_plugin.cpp`
- `windows/dartotsu_extension_bridge_plugin.h`
- `windows/dartotsu_extension_bridge_plugin_c_api.cpp`
- `windows/include/dartotsu_extension_bridge/dartotsu_extension_bridge_plugin_c_api.h`

### Dart Platform-Specific Bridges
- `lib/Engines/JavaEngine/Bridge/EmbeddedJvmBridge.dart`
- `lib/Engines/JavaEngine/Bridge/SidecarBridge.dart`
- `lib/Engines/JavaEngine/JavaBridgeServer.dart`
- `lib/Network/NativeNetwork.dart`
- `lib/Engines/Ffmpeg/FfmpegAddon.dart`
- `lib/Engines/TorrentEngine/TorrServerControllerIos.dart`
- `lib/Engines/TorrentEngine/TorrServerControllerSubprocess.dart`
- `lib/Player/Engine/Core/NativeEventLoopBindings.dart`
- `lib/Player/Engine/Core/NativeLibrary.dart`
- `lib/Player/Engine/Utils/AndroidHelper.dart`

---

## 2. Symbols and APIs Inspected

- **Android Kotlin:** `DartotsuExtensionBridgePlugin`, `Handler`, `CustomMethods` (implements `BridgeCallbacks`), `Logger`, `LogLevel`, `AniyomiBridge`, `CloudStreamBridge`, `IreaderBridge`, `KotatsuBridge`, `ShosetsuBridge`, `TsundokuBridge`, `MediaKitAndroidHelper.setApplicationContextJava`.
- **iOS Swift / ObjC++ / C:** `DartotsuExtensionBridgePlugin`, `TorrServerBridge`, `EmbeddedJvmSetLogHandler`, `EmbeddedJvmStart`, `EmbeddedJvmLoad`, `EmbeddedJvmCall`, `EmbeddedJvmUnload`, `EmbeddedJvmPause`, `EmbeddedJvmResume`, `DartotsuEmbeddedJvmThread`, `dartotsu_ffmpeg_run`, `dartotsu_ffmpeg_cancel`, `TorrserverkitStartServer`, `TorrserverkitStopServer`, `TorrserverkitIsRunning`, `MExtensionServerOpenJDKLoadFunctions`, `JNI_CreateJavaVM`.
- **Linux / Windows C++:** `dartotsu_extension_bridge_plugin_register_with_registrar`, `DartotsuExtensionBridgePlugin::RegisterWithRegistrar`, `DartotsuExtensionBridgePluginCApiRegisterWithRegistrar`.
- **Dart FFI / Native Assets:** `NativeLibrary.ensureInitialized`, `NativeEventLoopBindings` (`media_kit_event_loop_create`, `media_kit_prepare`, `media_kit_event_loop_stop`, `media_kit_event_loop_destroy`, `media_kit_event_loop_finalize`, `media_kit_event_loop_release`, `media_kit_library_path`), `AndroidHelper` (`MediaKitAndroidHelperGetJavaVM`, `MediaKitAndroidHelperGetFilesDir`, `MediaKitAndroidHelperIsEmulator`, `MediaKitAndroidHelperGetAPILevel`, `mpv_lavc_set_java_vm`, `av_jni_set_java_vm`), `FfmpegAddon._runEmbedded` / `_cancelEmbedded`.
- **Dart IPC / Channels:** `SidecarBridge`, `EmbeddedJvmBridge`, `JavaBridgeServer`, `NativeNetwork`, `TorrServerControllerIos`, `TorrServerControllerSubprocess`.

---

## 3. Confirmed Native Platform Architecture & Boundaries

### 3.1. Flutter Method Channels Inventory (`VERIFIED`)

| Channel Name | Platform(s) | Direction | Purpose |
|---|---|---|---|
| `aniyomiExtensionBridge` | Android | Dart → Kotlin | Load Aniyomi plugin APK/classloader and invoke `ExtensionApi` methods (`getInstalledAnimeExtensions`, `getPopular`, `getDetail`, `initClient`, etc.) |
| `cloudStreamExtensionBridge` | Android | Dart → Kotlin | Load CloudStream plugin APK/classloader and invoke `ExtensionApi` methods |
| `ireaderExtensionBridge` | Android | Dart → Kotlin | Load iReader plugin APK/classloader and invoke `ExtensionApi` methods |
| `kotatsuExtensionBridge` | Android | Dart → Kotlin | Load Kotatsu plugin APK/classloader and invoke `ExtensionApi` methods |
| `shosetsuExtensionBridge` | Android | Dart → Kotlin | Load Shosetsu plugin APK/classloader and invoke `ExtensionApi` methods |
| `tsundokuExtensionBridge` | Android | Dart → Kotlin | Load Tsundoku plugin APK/classloader and invoke `ExtensionApi` methods |
| `flutterKotlinBridge.network` | Android | Kotlin → Dart | Synchronous/blocking callback bridge (`CountDownLatch` on background thread) for `getCookies`, `setCookies`, `getUserAgent`, `solveCloudflare`, `webView` |
| `flutterKotlinBridge.logger` | Android | Kotlin → Dart | Forward native/extension logs (`log`) to Dart `Logger` |
| `dartotsu_extension_bridge/embedded_jvm` | iOS | Bidirectional | Dart → Swift (`start`, `load`, `call`, `unload`); Swift → Dart (`log` batch array) |
| `dartotsu_extension_bridge/torrserver` | iOS | Dart → Swift | `startServer`, `stopServer`, `isRunning` for in-process `TorrServerKit.xcframework` |
| `dartotsu_extension_bridge` | Linux, Windows | Dart → C/C++ | **Template stub only** (`getPlatformVersion`) |
| `com.alexmercerind/media_kit_video` | Android, Desktop, iOS | Dart ↔ Native | Vendored `third_party/media_kit_video` surface/texture plugin |

---

### 3.2. Android Plugin Implementation (`VERIFIED`)

- **Plugin Entry (`DartotsuExtensionBridgePlugin.kt`):**
  - Attaches 6 ecosystem `MethodChannel` bridges (`AniyomiBridge`, `CloudStreamBridge`, `TsundokuBridge`, `IreaderBridge`, `KotatsuBridge`, `ShosetsuBridge`), plus `flutterKotlinBridge.logger` and `flutterKotlinBridge.network`.
  - Optionally initializes `MediaKitAndroidHelper.setApplicationContextJava(binding.applicationContext)` inside a `try/catch (_: Throwable)` so builds without the player engine still succeed.
- **Dynamic APK/DEX Loading (`Handler.kt`):**
  - `loadPlugin` supports `debug: true` (loads via `context.packageManager.getApplicationInfo(apiPackageName, 0).sourceDir`) or `debug: false` (copies external APK from `path` into `context.filesDir/plugins/<name>`, marks read-only, and loads it).
  - `createPluginLoader(apk)` extracts ABI-matched `.so` files (`lib/${Build.SUPPORTED_ABIS.first()}/*.so`) from the APK ZIP into `context.codeCacheDir/plugin_libs/<name>` and constructs a `DexClassLoader` with `optimizedDirectory = context.codeCacheDir/plugin_opt` and parent `context.classLoader`.
  - **OkHttp Initialization Workaround:** Because `DexClassLoader`-loaded APKs do not run `androidx.startup` `ContentProvider`s, `Handler.initializeOkHttpPlatform` reflectively invokes `okhttp3.internal.platform.PlatformInitializer.create(Context)` passing a `ContextWrapper` whose `AssetManager` has `addAssetPath(apk.absolutePath)` called on it so `assets/PublicSuffixDatabase.list` can be read.
  - Calls are dispatched on `CoroutineScope(SupervisorJob() + Dispatchers.IO)` and results returned on `Dispatchers.Main`.
- **Reverse Callbacks (`CustomMethods.kt`):**
  - Implements `BridgeCallbacks` (`common-1.0.jar` built from `runtimeManager/libraries/common`).
  - `getCookies`, `getUserAgent`, `solveCloudflare`, and `webView` post `networkChannel.invokeMethod(...)` to `Looper.getMainLooper()` and block the calling IO thread via `CountDownLatch(1)` (500 ms timeout for cookies/UA; `SLOW_TIMEOUT_MS = 6 * 60 * 1000L` for Cloudflare/WebView). Calling from the main looper returns `null` immediately to avoid deadlock.
  - `setCookies` is fire-and-forget on `mainHandler`.
- **Android Build & Manifest (`android/build.gradle.kts`, `proguard-rules.pro`, `AndroidManifest.xml`):**
  - `compileSdk = 37`, `minSdk = 21`, Java/Kotlin target 17.
  - `buildCommonJar` Gradle task invokes `../runtimeManager/gradlew :libraries:common:jar` if `common-1.0.jar` is missing.
  - `AndroidManifest.xml` sets `android:usesCleartextTraffic="true"` and `android:networkSecurityConfig="@xml/network_security_config"` (allows cleartext and user-installed certificates).
  - `proguard-rules.pro` keeps `kotlinx.serialization`, `uy.kohesive.injekt`, `com.lagradost.**`, `eu.kanade.tachiyomi.**`, `okhttp3.**`, `retrofit2.**`, `org.mozilla.**`, `app.cash.quickjs.**`, `org.jsoup.**`, `MediaKitAndroidHelper`, etc.
- **Android Subprocess Execution for Addons (`FfmpegAddon.dart`, `TorrServerControllerSubprocess.dart`):**
  - Downloaded ELF binaries in app-private storage cannot be `exec`ed directly on modern Android due to W^X / `noexec` app data restrictions; Dart works around this by invoking `/system/bin/linker64` (or `/system/bin/linker` on 32-bit `androidArm`/`androidIA32`) with `[binaryPath, ...args]`.
  - `FfmpegAddon` restricts Android support to `Abi.current() == Abi.androidArm64`.

---

### 3.3. iOS Native Implementation (`VERIFIED` / `DOCUMENTED`)

iOS cannot spawn arbitrary subprocesses and forbids runtime JIT. `DartotsuExtensionBridge` solves this by embedding three native runtimes in-process:

1. **Embedded OpenJDK Zero JVM (`EmbeddedJvm.mm`, `PrepareEmbeddedRuntime.sh`, `EMBEDDED_IOS_NOTES.md`):**
   - `PrepareEmbeddedRuntime.sh` (run via CocoaPods `s.prepare_command`) downloads checksum-pinned `OpenJDK.xcframework.zip` (`libdevice.a` + headers) and `java_bundle-device.zip` (`lib/modules`, `conf`, `lib/security`, `tzdb.dat`) from `1Selxo/Mangatan` (`embedded-openjdk-ios13-v16`), compiles `ios_jul_shim` (`java.util.logging` stub) into `java-logging-shim.jar`, links `OpenJDKRuntime.framework` as a dynamic library (`-Wl,-all_load` + `openjdk_runtime_exports.cpp` exporting `MExtensionServerOpenJDKLoadFunctions`), and stages `embedded-bridge.jar` (from `runtimeManager/libraries/commonDesktopLib`).
   - **Physical Device vs Simulator:** `#if !TARGET_OS_SIMULATOR` runs the real VM; simulator builds link `openjdk_simulator_stub.cpp` and return `UnsupportedSimulatorError` ("The embedded Java runtime supports physical iOS devices only.").
   - **Lazy `dlopen` & Bootstrap Thread:** `LoadOpenJDKRuntime` calls `dlopen(".../Frameworks/OpenJDKRuntime.framework/OpenJDKRuntime", RTLD_NOW | RTLD_GLOBAL)` (`RTLD_GLOBAL` is required so the static VM resolves `JDK_Canonicalize`, `JIMAGE_*`, `VerifyClassForMajorVersion` via `dlsym(RTLD_DEFAULT, ...)`).
   - **Threading & Stack:** VM creation, `load`, `unload`, `pause`, `resume` run on a dedicated `DartotsuEmbeddedJvmThread` (`NSThread` with `stackSize = 8 * 1024 * 1024`), because OpenJDK Zero splits the native stack between the Java operand stack and C calls. `EmbeddedJvmCall` runs on a concurrent GCD queue (`DISPATCH_QUEUE_CONCURRENT`) using `AttachCurrentThread` / `DetachCurrentThread`.
   - **JVM Options & Signal Handling:** `-Ddartotsu.runtime=ios`, `-XX:+UseSerialGC`, `-Xms128m -Xmx512m`, `-Xss8m` (for Java-created threads), no `-Xrs` (HotSpot must own `SIGSEGV`/`SIGBUS`).
   - **JNI & Encoding:** Strings cross JNI as UTF-16 (`NewString` / `GetStringChars`) to avoid modified UTF-8 corruption of non-BMP characters (e.g., emoji).
   - **ClassLoader Isolation:** `EmbeddedBridge.load` puts each backend's `core.jar:plugin.jar` in its own `URLClassLoader` parented to `ClassLoader.getPlatformClassLoader()`.
   - **Native Logging & Crash Guard:** `vfprintf`, `exit`, `abort` JNI hooks + `RegisterNatives` (`nativeLog`) write synchronously to `<bridge>/logs/jvm.log` and batch lines to Dart via `EmbeddedJvmSetLogHandler`. `EmbeddedJvmBridge.dart` maintains an `embedded_jvm_start.flag` file with a 3-day crash window to disable the JVM if a previous startup crashed the app.

2. **Embedded TorrServer (`TorrServerBridge.swift`, `PrepareTorrServerRuntime.sh`, `TorrServerControllerIos.dart`):**
   - Vendors `TorrServerKit.xcframework` (a `gomobile bind` Go library, MatriX.146.1, GPL-3.0).
   - `TorrServerBridge` exposes `startServer`, `stopServer`, `isRunning` on `dartotsu_extension_bridge/torrserver`; all torrent operations use the loopback HTTP REST API (`http://127.0.0.1:<port>`).
   - Podspec explicitly notes that statically linking `TorrServerKit.xcframework` makes the iOS app binary a GPL-3.0 combined work, unlike desktop/Android subprocess execution ("mere aggregation").

3. **Embedded FFmpeg (`PrepareFfmpegRuntime.sh`, `ffmpeg_keep.c`, `FfmpegAddon.dart`):**
   - Optional `DartotsuFfmpeg.xcframework` (no `x86_64` simulator slice; when present, podspec excludes `x86_64` from `iphonesimulator*`).
   - `ffmpeg_keep.c` retains weak-imported `dartotsu_ffmpeg_run` and `dartotsu_ffmpeg_cancel` symbols in the process image.
   - `FfmpegAddon` probes `DynamicLibrary.process().providesSymbol('dartotsu_ffmpeg_run')` and invokes it via `dart:ffi` on `Platform.isIOS`.

4. **Packaging (`dartotsu_extension_bridge.podspec` vs `Package.swift`):**
   - Supports both CocoaPods (`prepare_command` runs the 3 `Prepare*.sh` scripts) and Swift Package Manager (`ios/dartotsu_extension_bridge/Package.swift`).
   - `EMBEDDED_IOS_NOTES.md` documents a known unverified SPM ordering risk: SPM has no `prepare_command` equivalent for network downloads, relying on committed `OpenJDKRuntime.xcframework.zip` / `Runtime/` or prior `pod install`.

---

### 3.4. Desktop (Linux, Windows, macOS) Implementation (`VERIFIED`)

- **Native Flutter Plugins (`linux/`, `windows/`, `pubspec.yaml`):**
  - `linux/dartotsu_extension_bridge_plugin.cc` and `windows/dartotsu_extension_bridge_plugin.cpp` are **default Flutter plugin templates** implementing only `getPlatformVersion` on channel `dartotsu_extension_bridge`.
  - `pubspec.yaml` does **not** declare a `macos` Flutter plugin entry under `flutter.plugin.platforms` (and there is no `macos/` directory), although `hook/native_bundles.json` includes `macos_arm64` and `macos_x64` for `libmpv`, and Dart code handles `Platform.isMacOS`.
- **JVM Sidecar (`SidecarBridge.dart`):**
  - Desktop (Linux, Windows, macOS) spawns `java` as a child process (`Process.start`) with `-Xms128m -Xmx3072m`, UTF-8 encoding flags, and `-Djavax.net.ssl.trustStoreType=Windows-ROOT` on Windows.
  - Communicates over **newline-delimited JSON on `stdin`/`stdout`**:
    - Request: `{"id": <int>, "method": <string>, "args": <map>}` (plus `"stream": true` for streaming calls, or `{"id": <int>, "cancel": true}` on timeout/cancel).
    - Response: `{"id": <int>, "success": <bool>, "data": ..., "error": ..., "partial": <bool>}`.
  - Includes auto-restart on unexpected process exit with replay of `initializeDesktop` and `initClient`, and a 120s `_callTimeout` (sends `SIGQUIT` for thread dump before `kill()` on POSIX).
- **Reverse Callback Server (`JavaBridgeServer.dart`, `NativeNetwork.dart`):**
  - On non-Android platforms (Desktop & iOS), `NativeNetwork.start()` binds an `HttpServer` on `127.0.0.1:4567` (`JavaBridgeServer`).
  - JVM backends/sidecars POST JSON `{"method": ..., "args": {...}}` to `http://127.0.0.1:4567` for `logger`, `getCookies`, `setCookies`, `getUserAgent`, `solveCloudflare`, `webView`, and `wv*` session methods.

---

### 3.5. Dart Native Assets & FFI (`hook/build.dart`, `lib/Player/`) (`VERIFIED`)

- `hook/build.dart` uses Dart `hooks` + `code_assets` + `native_toolchain_c`:
  - Downloads/caches/verifies `libmpv` bundles from `hook/native_bundles.json` (`android_arm64`, `android_arm`, `android_x64`, `android_ia32`, `windows_arm64`, `windows_x64`, `linux_x64`, `linux_arm64`, `ios_arm64`, `ios_x64`, `macos_arm64`, `macos_x64`).
  - Supports `source` user-define modes: `bundled` (default), `external` (runtime download via `MpvAddon` on Android/Linux/Windows, while Android still bundles `libmediakitandroidhelper.so`), `system` (Linux/Windows loader), and `local` (`library-directory`).
  - On Apple targets (`hook/src/apple.dart`), extracts `.xcframework` slices via `xcrun lipo`, rewrites install names to `@loader_path/<name>` with `install_name_tool`, and ad-hoc signs with `codesign --force --sign -`.
  - Compiles `native/mpv/native_event_loop.c` and `native/mpv/native_library.c` into `dartotsu_mpv_loop` bound via `@Native` in `NativeEventLoopBindings.dart` and `NativeLibrary.dart`.
- **Windows FFI (`lib/Player/Ffi/Src/Allocation.dart`):** Opens `kernel32.dll` on Windows (or `DynamicLibrary.process()` elsewhere) for native memory helpers.

---

## 4. Unverified Assumptions & Unknowns

1. **`UNKNOWN — further investigation required` (iOS Runtime Execution & SPM Build Ordering):**
   - **What is unknown:** Whether Xcode resolves the SwiftPM package graph before `pod install` runs `PrepareEmbeddedRuntime.sh` in a fresh build, and actual runtime stability/performance of OpenJDK Zero on physical iOS devices (documented as unverified in `EMBEDDED_IOS_NOTES.md` due to lack of macOS in the author's environment).
   - **Why it matters:** Affects UEE's iOS build pipeline if UEE adopts SPM or embeds a JVM/runtime.
   - **Where to investigate:** macOS Xcode CI runner building the example app with SwiftPM enabled.
   - **Evidence that resolves it:** Successful `flutter build ios` with SPM and on-device execution logs.
   - **Can implementation continue without it?** Yes — UEE's Rust Core will compile as a standard static/dynamic `XCFramework` without requiring OpenJDK Zero for non-JVM backends.

2. **`UNKNOWN — further investigation required` (macOS Host Integration Completeness):**
   - **What is unknown:** Why `pubspec.yaml` omits `macos` under `flutter.plugin.platforms` and lacks a `macos/` directory despite `hook/native_bundles.json` and Dart `Platform.isMacOS` branches.
   - **Why it matters:** Clarifies whether macOS is used purely via Dart FFI/subprocesses without Flutter MethodChannels, or was left incomplete.
   - **Where to investigate:** `third_party/media_kit_video/macos/` and Dart callers of `DartotsuExtensionBridgePlugin`.
   - **Evidence that resolves it:** Checking whether any macOS-specific method channel is invoked in Dart.
   - **Can implementation continue without it?** Yes — UEE treats macOS as a first-class Desktop target via Rust `cdylib` + Swift/Flutter FFI.

3. **`UNKNOWN — further investigation required` (`common-1.0.jar` and `embedded-bridge.jar` Internal Contract Details):**
   - **What is unknown:** Exact internal implementation of `JavaBridgeServer` client calls inside `runtimeManager/libraries/common` and `commonDesktopLib` (e.g., whether port `4567` is hardcoded or configurable, and exact retry/timeout behavior on the Kotlin side).
   - **Why it matters:** Needed only if UEE maintains compatibility with existing `DartotsuExtensionBridge` JARs during Stage E (JVM Integration).
   - **Where to investigate:** `runtimeManager/libraries/common/` and `runtimeManager/libraries/commonDesktopLib/`.
   - **Evidence that resolves it:** Inspecting `EmbeddedBridge.kt` and `Network.kt` in `runtimeManager/`.
   - **Can implementation continue without it?** Yes — Stage A–D (Rust Core, JS, Dart, Lua, Rule Engine, WASM) do not depend on JVM sidecars.

---

## 5. Known Limitations of the Reference Bridge

1. **Android `CountDownLatch` Deadlock Guard:** `CustomMethods.invokeBlocking` returns `null` if called on `Looper.getMainLooper()`, and relies on fixed timeouts (500 ms for cookies/UA, 6 min for Cloudflare/WebView).
2. **Android W^X / `/system/bin/linker64` Fragility:** Spawning downloaded binaries via `/system/bin/linker64` is a workaround for app-data `noexec` policies and may break on stricter SELinux / targetSdk / Android OEM policies.
3. **iOS Simulator Incompatibility:** Embedded OpenJDK Zero explicitly fails on `TARGET_OS_SIMULATOR`.
4. **iOS Global State & Memory Leaks (`EMBEDDED_IOS_NOTES.md`):** `CookieHandler.setDefault(...)` is process-global (last backend wins); `PlatformInit.initializeDesktop` starts non-daemon `Looper` threads per backend; no global VM shutdown hook exists on iOS.
5. **iOS GPL-3.0 Static Linking:** Statically linking `TorrServerKit.xcframework` into the iOS binary triggers GPL-3.0 combined-work obligations for the host app.
6. **Hardcoded Loopback Callback Port (`4567`):** `JavaBridgeServer` binds `127.0.0.1:4567` by default, which can collide if multiple instances or apps run concurrently on desktop.
7. **Rolling `latest` Tag for `embedded-bridge.jar`:** `PrepareEmbeddedRuntime.sh` fetches from a mutable `latest` GitHub release tag.

---

## 6. Part VI (§12–13) Analysis & Implementation Implications for UEE (`nativeplugins/`)

### 6.1. §12 Native Core Integration (Embedded vs Standalone Mode)

- **Embedded Mode (UEE Rust Core as native library):**
  - Unlike `DartotsuExtensionBridge` (which splits business logic across Dart, 6 Android Kotlin channels, an iOS ObjC++/JNI bridge, and desktop Java subprocesses), UEE should compile a single Rust Core (`libuee_core`) exposing a C ABI / UniFFI / Dart FFI boundary.
  - **No mandatory localhost HTTP server (`4567`):** Host callbacks (cookies, HTTP/WebView delegation, logging, storage) should cross the FFI/callback boundary directly (e.g., function pointers, UniFFI callback interfaces, or async job handles + event streams), eliminating port collisions and cleartext localhost traffic.
  - **Async Execution:** Expose non-blocking job handles / futures / event streams from Rust (Tokio) rather than blocking OS threads with `CountDownLatch`.
- **Standalone Mode (UEE Daemon / Executable):**
  - For JVM sidecars, CLI tools, or remote/browser hosts, wrap the exact same Rust Core in a standalone executable exposing authenticated REST / WebSocket / UDS / Named Pipe IPC.

### 6.2. §13 Platform-Specific Requirements Mapping

| Target | Reference Repo Status | UEE (`nativeplugins/`) Implementation Implications |
|---|---|---|
| **Android** | `VERIFIED`: Kotlin `FlutterPlugin` + 6 `MethodChannel`s + `DexClassLoader` + `AssetManager` hack + `/system/bin/linker64` | Load Rust Core `.so` (`arm64-v8a`, `armeabi-v7a`, `x86_64`) via UniFFI (Kotlin/JNI) or Dart FFI. Keep Android APK/DEX extension loading strictly isolated in an optional JVM/Android adapter module (`Stage E`) — **never** assume APK/DEX loading works on desktop/iOS. Use app-private storage (`filesDir`/`codeCacheDir`) and avoid `/system/bin/linker64` hacks in core. |
| **iOS** | `VERIFIED`: `XCFramework` + Swift `FlutterPlugin` + in-process OpenJDK Zero (`dlopen`) + `TorrServerKit` + `DartotsuFfmpeg` | Package Rust Core as an `XCFramework` (device `arm64` + simulator `arm64`/`x86_64`) with Swift bindings (UniFFI) and `PrivacyInfo.xcprivacy`. Respect App Sandbox, no arbitrary subprocesses, and no JIT (use interpreter/AOT-safe JS/Lua/WASM engines). Keep optional GPL components (like TorrServer) out of the core static binary. |
| **Desktop (Linux, Windows, macOS)** | `VERIFIED`: Linux/Windows C++ plugins are empty templates; Dart uses `SidecarBridge` (`Process.start`) + `JavaBridgeServer` (`127.0.0.1:4567`) + `hook/build.dart` | Ship Rust Core as `libuee_core.so` / `uee_core.dll` / `libuee_core.dylib`. For optional JVM sidecar (`Stage E`), supervise child processes cleanly and prefer Unix Domain Sockets (Linux/macOS) or Named Pipes (Windows) over fixed TCP port `4567`. Add explicit macOS support alongside Linux/Windows. |
| **Flutter** | `VERIFIED`: Primary and only host in reference repo (`MethodChannel` + `dart:ffi` + `hooks`) | Provide a thin Dart FFI + Flutter plugin wrapper (`nativeplugins/`), keeping Flutter as **one host integration**, not the architectural center. |
| **React Native** | `NOT_SUPPORTED` in reference repo | Design Rust Core C ABI / UniFFI so a TurboModule / JSI C++ wrapper can bind directly to `libuee_core` without Dart/Flutter dependencies. |
| **Cordova & Capacitor** | `NOT_SUPPORTED` in reference repo | Wrap the same Android (`.aar`/JNI) and iOS (`.xcframework`/Swift) native SDKs in Capacitor/Cordova plugin shims. |
| **Electron & Node.js** | `NOT_SUPPORTED` in reference repo | Expose an N-API (`napi-rs`) addon or supervised standalone process bridge; never expose raw Rust pointers/structs to JS. |
| **Browser** | `NOT_SUPPORTED` in reference repo | Support Standalone Mode remote API (REST/WS) or a strictly scoped `wasm32-unknown-unknown` subset (no native filesystem/socket claims). |
