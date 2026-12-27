# Initialization and Lifecycle (`DartotsuExtensionBridge`)

> **Phase 0 Investigation (§5.1)**
> **Reference Repository:** `c:\Users\Ananda\Documents\Coding\Miyuna\references\DartotsuExtensionBridge`
> **Commit SHA:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (branch `master`, `2026-11-25 11:22:46 +0000`)

---

## 1. Metadata & Evidence Scope

### Source Paths Inspected
- `lib/dartotsu_extension_bridge.dart`
- `lib/ExtensionBridge.dart`
- `lib/Extensions/ExtensionBridge.dart`
- `lib/ExtensionManager.dart`
- `lib/AddonManager.dart`
- `lib/Extensions/Extensions.dart`
- `lib/Extensions/SourceMethods.dart`
- `lib/Settings/KvStore.dart`
- `lib/Services/Shared/JvmBackend.dart`
- `CLAUDE.md`
- `REFACTOR_NOTES.md`

### Symbols / APIs Inspected
- `DartotsuExtensionBridge` (`init`, `defaultDirectory`, `extensions`, `isar`, `isarSchema`, `networkChanged`, `dispose`, `onLog`)
- `BridgeContext`, `BridgeNetwork`, `GetDirectory`
- `ExtensionBridge` (`MethodChannelBridge`, `JavaExtensionBridge`)
- `ExtensionManager` (`onInit`, `dispose`, `switchManager`, `initializeAvailable`, `createSourceMethods`, `find`, `get`, `SourceExecution` extension)
- `AddonManager` (`onInit`, `get`, `byId`, `checkForUpdates`, `autoUpdate`)
- `Extension` (`initialize`, `ensureInitialized`, `onInitialize`, `initializeInstalled`, `runIfReady`, `dispose`, `InitState`, `ExtensionState`)
- `Source`, `SourceMethods`
- `KvStore`, `KvEntry`, `KvEntrySchema`, `getVal`, `setVal`
- `JvmBackend`, `AndroidJvmBackend`, `DesktopJvmBackend`

---

## 2. Confirmed Behavior

### 2.1 Public Package Entry Point (`lib/dartotsu_extension_bridge.dart`)
- `[VERIFIED]` `lib/dartotsu_extension_bridge.dart` is a pure barrel file (`library;` + `export` directives). It re-exports `ExtensionBridge.dart`, `ExtensionManager.dart`, `AddonManager.dart`, `Extensions/Extensions.dart`, `Extensions/SourceMethods.dart`, `Extensions/Addon.dart`, `Extensions/RepoGuard.dart`, data models (`DEpisode`, `DMedia`, `Page`, `Pages`, `Source`, `SourcePreference`, `Video`), `Network/` (`CloudflareSolver`, `WebViewCookieSync`), addon engines (`FfmpegAddon`, `Mpv`, `MpvAddon`, `TorrentEngine`), and selected backend `Source` subtypes (`Mangayomi`, `LnReader`, `Legado`, `KotatsuAndroid`, `KotatsuDesktop`).
- `[VERIFIED]` `lib/player.dart` is intentionally kept out of the main barrel because `Video` and `PlayerState` (`MpvPlayerState`) collide with bridge model names (`DOCUMENTED` in `CLAUDE.md`).

### 2.2 Critical Distinction: `lib/ExtensionBridge.dart` vs `lib/Extensions/ExtensionBridge.dart`
- `[VERIFIED]` Despite having identical file basenames, these two files serve completely different architectural roles:
  1. **`lib/ExtensionBridge.dart`** defines the **top-level host entry point and service locator**: `DartotsuExtensionBridge`, `BridgeContext`, `BridgeNetwork`, `GetDirectory`, and top-level `isar` getter.
  2. **`lib/Extensions/ExtensionBridge.dart`** defines the **RPC/transport abstraction** (`abstract class ExtensionBridge`) used by native/JVM-backed backends to invoke methods across process/platform boundaries:
     - `MethodChannelBridge(MethodChannel)`: calls Flutter `MethodChannel.invokeMethod` on Android and JSON-decodes `String` results.
     - `JavaExtensionBridge(JavaBridge)`: delegates `call` and `stream` to a `JavaBridge` (desktop JVM sidecar or iOS embedded OpenJDK Zero VM).

### 2.3 Initialization Function & Global Context (`DartotsuExtensionBridge.init`)
- `[VERIFIED]` Signature in `lib/ExtensionBridge.dart`:
  ```dart
  static Future<void> init({
    GetDirectory? getDirectory,
    Isar? isarInstance,
    BridgeNetwork? network,
    Function(String log, bool show) onLog = onLog,
  }) async
  ```
- `[VERIFIED]` **Idempotency:** Guarded by `static bool _initialized = false;`. If `_initialized` is `true`, `init()` returns immediately.
- `[VERIFIED]` **Storage Directory Handling:** If `getDirectory` is omitted, `DartotsuExtensionBridge.defaultDirectory` is used, which resolves `<getApplicationSupportDirectory()>/dartotsu_bridge[/<subPath>]` via `path_provider` and creates it recursively.
- `[VERIFIED]` **Database Initialization:** If `isarInstance` is omitted, `_openIsar(directories)` resolves `getDirectory(subPath: 'isar', useSystemPath: true, useCustomPath: false)` and opens an Isar instance with `isarSchema = [KvEntrySchema]`. If `dir == null`, it throws `StateError('Isar directory could not be resolved')`.
- `[VERIFIED]` **Global Context (`BridgeContext`):** `DartotsuExtensionBridge.context` (`static late final BridgeContext`) stores `{ isar, getDirectory, network, onLog }`. Note: because `context` is `late final`, calling `dispose()` and then re-calling `init()` would work only if `_initialized` was false, **except** `context` cannot be reassigned if `init()` runs a second time in the same process (`[VERIFIED]` — `late final` throws `LateInitializationError` on second assignment).
- `[VERIFIED]` **Service Registration:**
  1. `Get.put(ExtensionManager())` — synchronously constructs and initializes `ExtensionManager` (via GetX `onInit()`).
  2. `unawaited(CloudflareSolver.quietly(() => Get.put(AddonManager()).checkForUpdates()))` — registers `AddonManager` as a `GetxService` and fires off non-blocking addon update checks.
  3. Sets `_initialized = true`.

### 2.4 Relationship Between Core Abstractions
- `[VERIFIED]` The object graph is structured as follows:
  - `DartotsuExtensionBridge` (static facade) → owns `BridgeContext` and registers:
    - `ExtensionManager` (`GetxController`) → owns `List<Extension> managers`, `RxMap<ItemType, Extension> current`, and `Map<Type, SourceMethods Function(Source)> _factories`.
    - `AddonManager` (`GetxService`) → owns `List<Addon> addons` (non-source runtime components).
  - `Extension` (abstract per-ecosystem manager, e.g., `MangayomiExtensions`, `AniyomiDesktopExtensions`) → owns per-`ItemType` (`manga`, `anime`, `novel`) `ExtensionState` (`installed`, `available`, `rawAvailable`, `repos`, `activeRepo`, `selectedLanguages`, `installProgress`, loading flags) and exposes `(Type, SourceMethods Function(Source)) get sourceMethodFactories`.
  - `Source` (plain JSON-serializable model) → represents an installed or available content source (`id`, `name`, `baseUrl`, `lang`, `version`, `itemType`, `repo`, `hasUpdate`).
  - `SourceMethods` (abstract uniform execution API) → bound to a `Source` instance via `ExtensionManager.createSourceMethods(source)` or the `SourceExecution` extension getter `source.methods`.

### 2.5 Default Extension Manager Selection & Backend Initialization Sequence
- `[VERIFIED]` During `ExtensionManager.onInit()`:
  1. `_extensionFactories` builds the platform-gated list of `Extension` constructors:
     - Unconditional (all platforms): `MangayomiExtensions`, `SoraExtensions`, `LnReaderExtensions`, `LegadoExtensions`, `AidokuExtensions`.
     - Android only (`Platform.isAndroid`): `AniyomiExtensions`, `CloudStreamExtensions`, `IReaderExtensions`, `TsundokuExtensions`, `KotatsuExtensions`, `ShosetsuExtensions`.
     - JVM backends (`Platform.isWindows || Platform.isLinux || Platform.isMacOS || Platform.isIOS`): `AniyomiDesktopExtensions`, `CloudStreamDesktopExtensions`, `IReaderDesktopExtensions`, `TsundokuDesktopExtensions`, `KotatsuDesktopExtensions`, `ShosetsuDesktopExtensions`.
  2. Each factory is wrapped in `_tryCreate(create)` so a constructor exception logs an error and returns `null` rather than crashing `ExtensionManager.onInit()`.
  3. `Extension` constructor immediately fires two unawaited background checks if `plugin != null`: `_isInstalled()` and `_checkAvailableInRepo()`.
  4. `_factories[ext.sourceMethodFactories.$1] = ext.sourceMethodFactories.$2` registers the `Source.runtimeType -> SourceMethods` factory table for **all** constructed managers (even non-default ones).
  5. For each `ItemType` (`manga`, `anime`, `novel`), `current[type] = _resolveManager(type, getVal("${type.name}Manager"))`:
     - Looks up the persisted manager ID in `KvStore`.
     - Falls back to `managers.firstWhere((e) => e.supports(type))`, throwing `StateError` if none supports that `ItemType`.
  6. `_forEachCurrent((extension, type) => extension.initializeInstalled(type))` boots **only the active default manager** for each `ItemType` concurrently (`Future.wait`). Non-default managers remain idle until `switchManager()` or explicit `ensureInitialized()`/`initializeInstalled()` is called.
- `[VERIFIED]` **Per-Backend `Extension.initialize()` State Machine:**
  - States: `InitState { idle, success, failed }`.
  - Concurrent calls to `initialize()` share a single `_initCompleter` (`Completer<void>`).
  - Calls `@protected Future<bool> onInitialize()`.
    - If `onInitialize()` returns `true` → `_initState = InitState.success`, `initError = null`.
    - If `onInitialize()` returns `false` → `_initState = InitState.failed`, `_initCompleter = null` (allowing future retry).
    - If `onInitialize()` throws → `_initState = InitState.failed`, `initError = describeError(e)`, `_initCompleter = null`, and **rethrows**.
  - `ensureInitialized()` wraps `initialize()` in `try/catch` and returns `bool` (`_initState == InitState.success`), preventing unhandled rejections during startup.
  - `initializeInstalled(ItemType type)` calls `ensureInitialized()`, guards against repeat work per type via `s.installedInitialized = true`, and invokes `_trackInstalled(s, fetchInstalled<Type>Extensions())` while setting `s.loadingInstalled.value = true` until completion.
- `[VERIFIED]` **JVM Backend Startup (`JvmBackend.onInitialize`):**
  - Checks `plugin!.isInstalled()`; returns `false` if the plugin JAR/APK is missing.
  - Hooks `plugin.onUpdated = reloadRuntime` and `plugin.beforeSwap = releaseRuntimeFile`, and starts `unawaited(plugin.autoUpdate())`.
  - Calls `NativeNetwork.start()`, `startRuntime(pluginPath)` (on desktop/iOS: installs `desktopCore` + `JvmAddon` dependencies, boots `JavaBridge`, calls `initializeDesktop`), and `NativeNetwork.attach(this, sendNetworkSettings)`.

### 2.6 Persistence (`KvStore`)
- `[VERIFIED]` `KvStore` (`lib/Settings/KvStore.dart`) wraps Isar `KvEntry` (`id`, unique `key`, JSON-wrapped `value` with type tag `{'t': ..., 'v': ...}`).
- `[VERIFIED]` Reads (`KvStore.get<T>`) are synchronous (`findFirstSync()`) backed by an in-memory `_cache` and `_pendingWrites` map.
- `[VERIFIED]` Writes (`KvStore.set`) are serialized through a sequential `_writeQueue` future chain (`_isar.writeTxn`) with error isolation so a single failed write does not wedge subsequent writes.

### 2.7 Disposal and Shutdown Behavior
- `[VERIFIED]` `DartotsuExtensionBridge.dispose()`:
  ```dart
  static void dispose() {
    if (_initialized) {
      _initialized = false;
      Get.find<ExtensionManager>().dispose();
    }
  }
  ```
- `[VERIFIED]` `ExtensionManager.dispose()` iterates `managers` and calls `manager.dispose()` on every registered `Extension`, then `super.dispose()`.
- `[VERIFIED]` `JvmBackend.dispose()` clears `plugin.onUpdated`/`beforeSwap`, detaches from `NativeNetwork`, and calls `stopRuntime()` (`DesktopCorePlugin.instance.detach(this)` + `java.dispose()`). `LnReaderExtensions.dispose()` calls `LnReaderSourceMethods.disposeAll()` to tear down per-source QuickJS background isolates.
- `[VERIFIED]` `AddonManager` has no `dispose()` override; `TorrServerAddon` subprocess/controller cleanup is not automatically invoked by `DartotsuExtensionBridge.dispose()`.

### 2.8 Error Propagation During Initialization
- `[VERIFIED]` `DartotsuExtensionBridge.init()` propagates synchronous/async errors from `_openIsar` (e.g., `StateError` if directory is null) and `ExtensionManager` `_resolveManager` (`StateError` if no manager supports an `ItemType`).
- `[VERIFIED]` Individual `Extension` construction errors are swallowed and logged in `_tryCreate`.
- `[VERIFIED]` Individual `Extension.onInitialize()` errors are caught by `ensureInitialized()` (logged/stored in `initError`), so a failing default backend does not crash `init()`.
- `[VERIFIED]` `AddonManager.onInit()` and `checkForUpdates()` catch and log per-addon errors without failing `init()`.

---

## 3. Unverified Assumptions & Known Limitations

### Unverified Assumptions
- `[UNKNOWN — further investigation required]` **Android `MethodChannel` initialization timing:** We did not inspect `android/src/main/kotlin/...` in this task, so whether `MethodChannelBridge` requires Android `Activity`/`Context` attachment before `ExtensionManager.onInit()` runs is unverified at the native layer. (Investigate `android/` in INV-04; non-blocking for Rust Core architecture.)
- `[INFERRED]` **Re-initialization after `dispose()`:** Because `DartotsuExtensionBridge.context` is `static late final`, calling `init()` after `dispose()` in the same Dart isolate will fail with a `LateInitializationError` unless the process restarts.

### Known Limitations in Reference Implementation
- `[VERIFIED]` **Global singleton state:** `DartotsuExtensionBridge` and `KvStore` use static singletons (`Get.put`, `static late final context`, `static final Isar _isar`), making multi-instance isolation or clean test teardown difficult.
- `[VERIFIED]` **Flutter/GetX coupling in core:** `ExtensionManager`, `AddonManager`, `ExtensionState`, and `BridgeNetwork.presentChallenge(Widget)` tie core lifecycle and state to Flutter UI and GetX observables.
- `[VERIFIED]` **Eager `Extension` constructor side effects:** `Extension()` fires `_isInstalled()` and `_checkAvailableInRepo()` before `ExtensionManager` finishes registering all managers.

---

## 4. Implementation Implications for UEE (`nativeplugins/`)

1. **Eliminate Global Singletons:** UEE (`uee-core`, `uee-runtime-manager`, `uee-storage`) must instantiate explicit, owned structs (`RuntimeManager`, `CapabilityBroker`, `Storage`) rather than `static late final` globals, enabling clean `dispose()` / restart and isolated integration tests.
2. **Preserve Lazy Backend Activation:** Mirror `DartotsuExtensionBridge`'s pattern where only active/requested backends boot their heavy runtimes (e.g., JVM sidecar, Wasmtime), while keeping manifest/factory registration lightweight.
3. **Explicit State Machine:** UEE's `PluginState` (`Installed`, `Inactive`, `Activating`, `Active`, `Deactivating`, `Error`) in `crates/core/src/lib.rs` already improves on `InitState { idle, success, failed }` by modeling `Activating`/`Deactivating` transitions explicitly.
4. **Separate Transport from Lifecycle:** Keep the `ExtensionBridge` transport concept (`MethodChannel`/IPC/FFI) strictly separated from the top-level host facade (`api-http`, `api-ffi`), avoiding the `ExtensionBridge.dart` naming collision.
5. **Deterministic Shutdown:** Ensure `ShutdownCoordinator` in `uee-runtime-manager` tears down both extension runtimes and any active optional addons/sidecars deterministically.
