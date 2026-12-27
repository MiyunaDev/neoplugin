# Addons and Runtime Dependencies (`DartotsuExtensionBridge`)

> **Phase 0 Investigation (§5.8)**
> **Reference Repository:** `c:\Users\Ananda\Documents\Coding\Miyuna\references\DartotsuExtensionBridge`
> **Commit SHA:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (branch `master`, `2026-11-25 11:22:46 +0000`)

---

## 1. Metadata & Evidence Scope

### Source Paths Inspected
- `lib/AddonManager.dart`
- `lib/Extensions/Addon.dart`
- `lib/Extensions/DownloadablePlugin.dart`
- `lib/Extensions/InstallStep.dart`
- `lib/Services/Shared/DesktopCorePlugin.dart`
- `lib/Services/Shared/JvmBackend.dart`
- `lib/Engines/JavaEngine/JvmAddon.dart`
- `lib/Engines/JavaEngine/JavaInstaller.dart`
- `lib/Engines/Ffmpeg/FfmpegAddon.dart`
- `lib/Engines/TorrentEngine/TorrentEngine.dart`
- `lib/Engines/TorrentEngine/TorrServerAddon.dart`
- `lib/Engines/Mpv/MpvAddon.dart`
- `plugins.json`
- `pubspec.yaml`
- `README.md`
- `CLAUDE.md`

### Symbols / APIs Inspected
- `AddonManager` (`addons`, `onInit`, `get<T>`, `byId`, `checkForUpdates`, `autoUpdate`)
- `Addon` (`id`, `name`, `icon`, `installed`, `downloading`, `progress`, `hasUpdate`, `install`, `uninstall`, `update`, `checkForUpdate`, `isInstalled`)
- `InstallStep`, `StepStatus`, `PluginDependency` (`key`, `steps`, `plan`, `ensure`, `classpath`, `autoUpdate`, `cancel`)
- `DownloadablePlugin` (`dependencies`, `fetchRemote`, `_loadIndex`, `installDependencies`, `autoUpdate`, `ensure`, `cancel`)
- `DesktopPlugin`, `DesktopCorePlugin`
- `JvmAddon`, `JavaRuntimeManager`
- `FfmpegAddon`, `FfmpegCancel`, `FfmpegFailure`
- `TorrServerAddon`, `TorrServerController`, `createTorrServerController`
- `MpvAddon`, `MpvBundle`

---

## 2. Confirmed Behavior

### 2.1 `AddonManager` and the `Addon` Lifecycle
- `[VERIFIED]` `AddonManager` (`lib/AddonManager.dart`) is a `GetxService` registered during `DartotsuExtensionBridge.init()`. It manages non-source runtime/media components separately from `ExtensionManager` and `SourceMethods`.
- `[VERIFIED]` Registered addons in `AddonManager.addons`:
  1. `TorrServerAddon()` (always registered)
  2. `FfmpegAddon()` (always registered)
  3. `MpvAddon()` (registered only when `MpvAddon.downloadable` is `true` — i.e., not on iOS/macOS where libmpv is bundled)
  4. `JvmAddon.instance` (registered only when `JvmAddon.supported` is `true` — i.e., `!Platform.isAndroid`)
- `[VERIFIED]` **Addon Lifecycle (`lib/Extensions/Addon.dart`):**
  - `AddonManager.onInit()` runs `addon.isInstalled()` for every addon and updates `addon.installed.value`.
  - `DartotsuExtensionBridge.init()` triggers `unawaited(CloudflareSolver.quietly(() => Get.put(AddonManager()).checkForUpdates()))`.
  - Each `Addon` exposes reactive state (`installed`, `downloading`, `progress`, `hasUpdate`) and operations (`install()`, `uninstall()`, `update()`, `checkForUpdate()`, `isInstalled()`).

### 2.2 Plugin Dependencies, `plugins.json`, and Installation Progress
- `[VERIFIED]` JVM-based backends use `DownloadablePlugin` (`lib/Extensions/DownloadablePlugin.dart`), which implements `PluginDependency` (`lib/Extensions/InstallStep.dart`) to manage downloadable runtime plugins (APKs on Android, JARs on desktop/iOS).
- `[VERIFIED]` **Index Resolution (`plugins.json`):**
  - `DownloadablePlugin` fetches `plugins.json` (cached in-memory with a 20-second staleness window `_indexFresh`, configurable via `setIndexUrl`).
  - Platform selection (`_platformKey`): `"android"` on Android, `"desktopSplit"` on desktop and iOS.
  - `plugins.json` entries support `"requires": { "desktopCore": <minVersionCode> }`. `desktopCore` (`desktopCore-plugin.jar`, ~64.8 MB) bundles shared Kotlin, OkHttp, Jsoup, ICU, dex2jar, and the Android compat layer (`plugins.json` lines 87–98).
- `[VERIFIED]` **Dependency Graph & Hot-Reload Coordination:**
  - `DesktopPlugin` (`lib/Services/Shared/DesktopCorePlugin.dart`) declares `dependencies => [JvmAddon.instance]` (and `DesktopCorePlugin.instance` as a dependency of split plugins).
  - `DesktopCorePlugin.instance` tracks all active JVM backends (`_users`). Before replacing `desktopCore-plugin.jar` on update (`beforeSwap`), it calls `releaseRuntimeFile()` (`java.disposeAndAwaitExit()`) on every attached backend; after replacement (`onUpdated`), it calls `reloadRuntime()` on each.
- `[VERIFIED]` **Installation Progress (`InstallStep`):**
  - `InstallStep` models granular multi-step installation (`id`: `'jre'`, `'core'`, `'plugin'`; `StepStatus`: `waiting`, `checking`, `downloading`, `installing`, `done`, `upToDate`, `skipped`, `failed`; `progress`, `receivedBytes`, `totalBytes`, `speed`, `version`, `replaces`, `detail`, `error`).
  - `plan({minimum, refresh})` computes steps without downloading; `ensure({minimum, latest})` deduplicates concurrent callers.
- `[VERIFIED]` **Update Behavior:**
  - `DownloadablePlugin._needsUpdate` compares `remote["versionCode"] > localVersion` (persisted in `KvStore` as `<name>_version`), checks `fileSize`, and verifies ZIP/JAR integrity (`zipIsIntact`).
  - Resumable downloads only append (`FileMode.append`) on HTTP `206` responses; HTTP `200` truncates and restarts.

### 2.3 Runtime Dependencies (JVM / JRE)
- `[VERIFIED]` `JvmAddon` (`lib/Engines/JavaEngine/JvmAddon.dart`) + `JavaRuntimeManager` (`lib/Engines/JavaEngine/JavaInstaller.dart`):
  - **Minimum Java version:** Java 21 (`_minJavaMajorVersion = 21`, required by `ireader-core` class file version 65).
  - **Discovery order on desktop (Windows/Linux/macOS):** Probes system `java -version` (cached for 30s); if `< 21` or missing, downloads/extracts Temurin 21 into `bridge/jre-21`.
  - **iOS:** `_bundlesJava` is `false`; iOS embeds an interpreter-only OpenJDK Zero VM in-process (`EmbeddedJvmBridge`) and still uses `DesktopCorePlugin` (`desktopSplit` JARs).

### 2.4 Torrent Components (`TorrServerAddon`)
- `[VERIFIED]` `TorrServerAddon` (`lib/Engines/TorrentEngine/TorrServerAddon.dart`) wraps a local TorrServer HTTP streaming server (`TorrServerController`), **not** `SourceMethods`.
- `[VERIFIED]` **Platform Strategy:**
  - Windows/Linux/macOS/Android: Downloads the per-ABI TorrServer binary at runtime and runs `TorrServerControllerSubprocess` (exposed via `startStream(url)` returning a local HTTP stream URL).
  - iOS: Uses `TorrServerControllerIos` backed by a statically linked `TorrServerKit.xcframework` (`README.md` line 154).
- `[DOCUMENTED]` **Licensing Note (`README.md` line 155):** TorrServer is **GPL-3.0**. Static linking on iOS creates a combined work under FSF guidance, whereas subprocess execution on desktop/Android remains mere aggregation.

### 2.5 FFmpeg Integration (`FfmpegAddon`)
- `[VERIFIED]` `FfmpegAddon` (`lib/Engines/Ffmpeg/FfmpegAddon.dart`) provides media remuxing (e.g., HLS segment remuxing in `lib/Downloads/`, `CLAUDE.md` line 48).
- `[VERIFIED]` **Platform Strategy:**
  - Desktop & Android (`arm64` only): Downloads `ffmpeg` binary (`mini-7.1.1` from `DartotsuExtensionBridge` repo or `btbn-latest`) into `bridge/ffmpeg/`. On Android, launches via `/system/bin/linker64`.
  - iOS: Probes `DynamicLibrary.process().providesSymbol('dartotsu_ffmpeg_run')` and invokes via C FFI (`dartotsu_ffmpeg_run` / `dartotsu_ffmpeg_cancel`).

### 2.6 Optional Player Integration (`MpvAddon` & `lib/Player/`)
- `[VERIFIED]` `MpvAddon` (`lib/Engines/Mpv/MpvAddon.dart`) downloads prebuilt `libmpv` binaries (Predidit builds, verified by SHA-256) into `bridge/mpv/<version>/` on Android, Windows, and Linux; respects `LIBMPV_LIBRARY_PATH` env override. On iOS/macOS, `libmpv` is bundled via XCFramework.
- `[DOCUMENTED]` `lib/Player/` + `third_party/media_kit_video` + `native/mpv/` (`CLAUDE.md` lines 159–165) form an embedded `media_kit` fork exposed via `lib/player.dart` (separate barrel).

---

## 3. Core Plugin Bridge vs. Optional Modules Boundary

| Component | Belongs to Core UEE Bridge? | Rationale |
|---|---|---|
| **Runtime Dependency Manager** (`DownloadablePlugin`, `InstallStep`, `JvmAddon` / JRE & `desktopCore` resolution) | **YES (Core Infrastructure)** | Required by JVM adapters (`Aniyomi`, `CloudStream`, `IReader`, `Tsundoku`, `Kotatsu`, `Shosetsu`) to boot their runtime environments. |
| **`TorrServerAddon`** (Torrent streaming) | **NO (Optional Module / Separate Capability)** | Media transport/streaming concern, not a content source adapter (`SourceMethods`). Also carries GPL-3.0 licensing implications. |
| **`FfmpegAddon`** (Media remuxing) | **NO (Optional Module / Host Utility)** | Download post-processing utility, not required for source discovery/scraping. |
| **`MpvAddon` & `lib/Player/`** (Video playback) | **NO (Out of Scope / Host App Concern)** | UI/surface/audio-video playback engine; coupling a video player into a headless plugin bridge violates UEE's domain-neutral core mandate. |

---

## 4. Unverified Assumptions & Known Limitations

### Unverified Assumptions
- `[UNKNOWN — further investigation required]` **iOS native `TorrServerKit.xcframework` and `dartotsu_ffmpeg_run` symbols:** Native `ios/` sources were not inspected in INV-01; exact C signatures and build flags are unverified beyond Dart FFI lookups. (Investigate `ios/` in Phase 0 native/platform pass; non-blocking for Rust Core.)

### Known Limitations in Reference Implementation
- `[VERIFIED]` **Tightly coupled media stack:** `pubspec.yaml` and `lib/Player/` bundle `media_kit_video`, `native/mpv`, `FfmpegAddon`, and `TorrServerAddon` directly inside the extension bridge package, inflating binary size, build complexity (`hooks`, `native_toolchain_c`), and license surface (GPL-3.0 TorrServer).
- `[VERIFIED]` **No unified addon capability registry:** `AddonManager` hardcodes the 4 addon classes in a list rather than using a capability/provider interface.

---

## 5. Implementation Implications for UEE (`nativeplugins/`)

1. **Keep Player, FFmpeg, and TorrServer Out of `uee-core`:** UEE must NOT bundle `libmpv`, `ffmpeg`, or `TorrServer` in the core workspace. If torrent or media utilities are ever needed, expose them as optional host-provided capabilities or separate optional crates outside `uee-core`.
2. **Model Runtime Dependencies as First-Class Artifacts:** UEE's `uee-package-manager` / `uee-runtime-manager` should generalize `InstallStep` + `PluginDependency` (multi-step progress, SHA-256 verification, minimum version constraints, shared core JAR/runtime dependency resolution) for JVM and external runtimes.
3. **Preserve Hot-Reload Lock Coordination:** When a shared runtime dependency (like `desktopCore`) updates, `RuntimeSupervisor` in `uee-runtime-manager` must gracefully stop/detach dependent runtime instances before swapping files on disk (critical on Windows where open JARs are file-locked).
