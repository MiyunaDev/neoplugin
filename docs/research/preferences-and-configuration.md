# Preference and Configuration Bridge (§5.6)

- **Reference repository commit**: `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (`master`)
- **Investigation scope**: `SourcePreference`, `SourceFilter`, `ExtensionSetting`, `KvStore`, and per-backend preference/settings implementations across Dart and Kotlin (`runtimeManager`).

---

## 1. Source Paths & Symbols Inspected

| Category | Path | Key Symbols |
| :--- | :--- | :--- |
| Preference Model | `lib/Models/SourcePreference.dart` | `SourcePreference`, `CheckBoxPreference`, `SwitchPreferenceCompat`, `ListPreference`, `MultiSelectListPreference`, `EditTextPreference` |
| Filter Model | `lib/Models/SourceFilter.dart` | `SourceFilter` |
| Backend Settings UI | `lib/Extensions/ExtensionSettings.dart` | `ExtensionSetting`, `ExtensionSettingType` |
| Persistence | `lib/Settings/KvStore.dart` | `KvStore`, `KvEntry`, `getVal`, `setVal`, `getValsWithPrefix` |
| Bridge Mapping | `lib/Extensions/BridgeSourceMethods.dart` | `BridgeSourceMethods.getPreference`, `setPreference`, `mapToSourcePreference` |
| Aidoku | `lib/Services/Aidoku/AidokuSettings.dart` | `AidokuSetting`, `parseAidokuSettings`, `encodeAidokuValue`, `decodeAidokuValue`, `buildAidokuPreferences` |
| Aidoku | `lib/Services/Aidoku/AidokuDefaults.dart` | `extractAidokuDefaults`, `parseAidokuDefaults`, `aidokuLanguageDefault` |
| Aidoku | `lib/Services/Aidoku/AidokuSourceMethods.dart` | `AidokuSourceMethods.getPreference`, `setPreference` |
| Mangayomi | `lib/Services/Mangayomi/Util/extension_preferences_providers.dart` | `setPreferenceSetting`, `getPreferenceValue`, `getSourcePreferenceEntry`, `resolveSourcePreference`, `getSourcePreferenceStringValue`, `setSourcePreferenceStringValue` |
| Mangayomi | `lib/Services/Mangayomi/MangayomiSourceMethods.dart` | `MangayomiSourceMethods.getPreference`, `setPreference`, `getFilterList`, `search` |
| LnReader | `lib/Services/LnReader/LnReaderSourceMethods.dart` | `LnReaderSourceMethods.getPreference`, `setPreference` |
| CloudStream Desktop | `runtimeManager/cloudStream/cloudStreamCommon/src/desktopMain/kotlin/com/aayush262/dartotsu_extension_bridge/cloudStream/SourcePreferences.desktop.kt` | `SourcePreferences.get`, `save`, `screenFor` |
| CloudStream Android | `runtimeManager/cloudStream/cloudStreamCommon/src/androidMain/kotlin/com/aayush262/dartotsu_extension_bridge/cloudStream/SourcePreferences.android.kt` | `SourcePreferences.get`, `save` |
| Desktop UI Capture | `runtimeManager/libraries/commonDesktopLib/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/ui/ScreenSettings.kt` | `ScreenSettings` |

---

## 2. Confirmed Behavior

### 2.1. `SourcePreference` Schema (`VERIFIED`)

Defined in `lib/Models/SourcePreference.dart`. Represents **persistent, per-source configuration** across 5 control types (`type` string):
1. `checkbox` -> `CheckBoxPreference(title, summary, value: bool?)`
2. `switch` -> `SwitchPreferenceCompat(title, summary, value: bool?)`
3. `list` -> `ListPreference(title, summary, value: String?, valueIndex: int?, entries: List<String>?, entryValues: List<String>?)`
4. `multi_select` -> `MultiSelectListPreference(title, summary, entries: List<String>?, entryValues: List<String>?, values: List<String>?)`
5. `text` -> `EditTextPreference(title, summary, value: String?, dialogTitle, dialogMessage, text)`

Top-level fields on `SourcePreference`: `id` (`int?`), `key` (`String?`), `type` (`String?`), plus the one populated sub-object.

### 2.2. Persistent Configuration (`SourcePreference`) vs Temporary Search Filters (`SourceFilter`) vs `ExtensionSetting` (`VERIFIED`)

| Dimension | `SourcePreference` | `SourceFilter` | `ExtensionSetting` |
| :--- | :--- | :--- | :--- |
| **Scope** | Per-source | Per-search invocation | Per-backend / extension manager |
| **Persistence** | Persisted across sessions (`KvStore`, `SharedPreferences`, runtime store) | **Ephemeral** (not persisted; fetched fresh via `getFilterList()`, edited in UI, passed to `search()`) | Persisted in host/backend settings |
| **Control Types** | `checkbox`, `switch`, `list`, `multi_select`, `text` | `header`, `separator`, `text`, `checkbox`, `tri_state` (0/1/2), `select`, `sort` (index + ascending), `group` (nested) | `normal`, `switchType`, `slider`, `inputBox` |
| **Where Used** | `getPreference()` / `setPreference(pref, value)` | `getFilterList()` / `search(query, page, filters)` | `Extension.getExtensionSettings()` (Aniyomi/IReader/Tsundoku Android) |

### 2.3. `KvStore` Persistence (`VERIFIED`)

Defined in `lib/Settings/KvStore.dart`:
- Backed by Isar (`KvEntry` collection with unique `@Index()` on `key` and JSON-encoded `value`).
- `_wrap` / `_unwrap` supports typed primitives (`null`, `string`, `int`, `double`, `bool`) and `List<primitive>`.
- Uses an in-memory `_cache`, `_pendingWrites` map, and a serialized `_writeQueue` so concurrent writes to the same key do not clobber each other or wedge the queue on error.
- Exposes `getVal<T>(key, {defaultValue})`, `setVal(key, value)`, and `getValsWithPrefix(prefix)`.

### 2.4. Per-Backend Preference & Runtime Read/Write Behavior (`VERIFIED`)

- **JVM Bridge Backends (`BridgeSourceMethods`)**:
  - `getPreference()` calls `bridge.call<List?>('getPreference', {'sourceId', 'isAnime'})` and normalizes each item via `mapToSourcePreference(json)`.
  - `setPreference(pref, value)` calls `bridge.call<bool>('saveSourcePreference', {'sourceId': source.id, 'key': pref.key, 'value': jsonEncode({'value': value})})`.
- **CloudStream Preference Recording & Desktop Settings Capture (`VERIFIED`)**:
  - **Recording**: Both Android (`AndroidPreferenceRecorder`) and Desktop (`PreferenceRecorder`) intercept `SharedPreferences` reads/writes at runtime, keying them as `store::key`. Internal/ephemeral keys matching `(time|date|expir|stamp|last|cache|count|version|cookie|session|^_)` and `LONG`/`FLOAT` types are filtered out unless read from the settings screen. CloudStream's `PREFERENCES_NAME` DataStore keeps JSON values, decoded for display (boolean -> `switch`, primitive -> `text`) and re-encoded on save.
  - **Desktop Settings Capture (`ScreenSettings`)**: On Desktop, `SourcePreferences.get(provider)` first attempts `screenFor(provider)?.list()`, which invokes `plugin.openSettings(context)` off-screen using `PluginResources` and `ScreenReader` (up to `MAX_DEPTH` sheets). Controls become `ui::<sheets>::<control>` (`switch`, `text`, or `list` for multi-option action sheets). `save()` reopens the screen, mutates the `CompoundButton`/`TextView` (or presses the choice), and clicks any matching `SAVE` action. If `screenFor` returns empty/null, it falls back to `PreferenceRecorder.keysFor(loader)`.
- **Aidoku (`VERIFIED`)**:
  - `.aix` archives are inspected by `extractAidokuDefaults`: `settings.json` provides schema (`__settings`) and default values, `source.json` provides `url` and `__listings`. Values are **Postcard-encoded** (`PostcardWriter`/`PostcardReader`) and stored as base64 strings.
  - Per-source isolation in `KvStore`: `aidoku-<sourceId>-pref-<key>` and `aidoku-<sourceId>-login-<key>-<field>`.
  - `AidokuSetting` types map to `SourcePreference`: `switch` -> `switch`, `select`/`segment` -> `list`, `multi-select` -> `multi_select`, `text` -> `text`, `login` (`method == 'basic'`) -> two `text` fields (`<key>:username`, `<key>:password`).
  - Writing a `login` credential calls `worker.basicLogin(loginKey, user, password)`; writing a setting with `notification` calls `worker.notify(notification)`.
- **Mangayomi (`VERIFIED`)**:
  - `getPreference()` evaluates `service.getSourcePreferences()` for defaults, overlays stored values via `resolveSourcePreference(e, source)` in `KvStore` under `"sourcePrefs_<numericSourceId>"` (where `extractSourceId` strips `@...` suffix), and persists defaults on first read.
  - Runtime reads by Dart/JS sources use `getPreferenceValue(sourceId, key)` or `getSourcePreferenceStringValue(sourceId, key, defaultValue)` (stored under `"sourcePrefString_<sourceId>_<key>"`).
- **LnReader (`VERIFIED`)**:
  - `getPreference()` calls `worker.settings()` on the QuickJS isolate and maps `Switch` -> `switch`, `Select` -> `list`, default -> `text`.
  - `setPreference(pref, value)` calls `worker.setPreference(key, value)` inside the QuickJS worker.
- **No-Op / Unsupported Backends (`VERIFIED`)**:
  - `IReaderSourceMethods`: `getPreference()` -> `[]`, `setPreference()` -> `false`.
  - `LegadoSourceMethods`: `getPreference()` -> `[]`, `setPreference()` -> `true`.
  - `SoraSourceMethods`: `getPreference()` -> `[]`, `setPreference()` -> throws `UnimplementedError`.

---

## 3. Unverified Assumptions & Unknowns

- **Aniyomi / Kotatsu / Shosetsu / Tsundoku Kotlin-side preference persistence**: The exact `SharedPreferences` / file paths used inside `runtimeManager/{aniyomi,kotatsu,shosetsu,tsundoku}` for `getPreference` / `saveSourcePreference` were not read line-by-line in this task (`UNKNOWN — further investigation required` if UEE implements its own JVM preference store; does not block Rust core schema design).
- **Aidoku `login` non-`basic` methods**: `buildAidokuPreferences` only emits fields when `s.method == 'basic'`; other `login` methods (e.g., OAuth/WebView) are ignored.

---

## 4. Known Limitations

1. **CloudStream runtime discovery**: Without a settings screen (or on Android where `ScreenSettings` is not used), CloudStream preferences only appear in `getPreference()` *after* the extension has executed and accessed those keys.
2. **Mangayomi `extractSourceId` collision risk**: `sourcePrefs_<numericId>` strips `@...` suffixes, which assumes numeric IDs are unique across Mangayomi sources.
3. **Sora `setPreference` asymmetry**: `getPreference()` returns `[]`, but `setPreference()` throws `UnimplementedError`.
4. **Filter support asymmetry**: Only `BridgeSourceMethods` backends and `MangayomiSourceMethods` implement `getFilterList()` and `filters` in `search()`.

---

## 5. Implementation Implications for UEE (`nativeplugins/`)

1. **Separate `SourcePreference` and `SourceFilter` types**: UEE must keep persistent `SourcePreference` (5 control types + optional runtime callbacks like Aidoku `notify`/`basicLogin`) strictly separate from ephemeral `SourceFilter` (8 control types including `tri_state`, `sort`, `group`).
2. **Per-source namespaced KV store**: Replace Isar `KvStore` with a Rust key-value store (e.g., SQLite/redb/sled) strictly keyed by `(backend_id, source_id, key)` to prevent ID collisions across backends.
3. **CloudStream-style preference recording**: When supporting CloudStream plugins, UEE's JVM sidecar must retain `PreferenceRecorder` (and `ScreenSettings` on desktop) to surface implicit `SharedPreferences` settings.
4. **Postcard codec for Aidoku**: UEE's Aidoku WASM adapter must preserve Postcard binary encoding/decoding for preference defaults and runtime reads/writes.
