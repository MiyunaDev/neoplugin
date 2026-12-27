# Unified Source Contract (§5.2)

- **Reference repository commit**: `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (`master`)
- **Investigation scope**: `SourceMethods`, `BridgeSourceMethods`, core data models, and all 11 backend implementations in `DartotsuExtensionBridge`.

---

## 1. Source Paths & Symbols Inspected

| Category | Path | Key Symbols |
| :--- | :--- | :--- |
| Contract | `lib/Extensions/SourceMethods.dart` | `SourceMethods`, `pagesWithHeaders` |
| JVM Bridge Adapter | `lib/Extensions/BridgeSourceMethods.dart` | `BridgeSourceMethods<T>`, `mapToSourcePreference`, `parseVideos`, `parsePageUrls` |
| Bridge Transport | `lib/Extensions/ExtensionBridge.dart` | `ExtensionBridge`, `MethodChannelBridge`, `JavaExtensionBridge` |
| JVM Interface | `runtimeManager/libraries/common/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/ExtensionApi.kt` | `ExtensionApi` |
| Models | `lib/Models/Source.dart` | `Source`, `ItemType` |
| Models | `lib/Models/Pages.dart` | `Pages` |
| Models | `lib/Models/DMedia.dart` | `DMedia` |
| Models | `lib/Models/DEpisode.dart` | `DEpisode` |
| Models | `lib/Models/Page.dart` | `PageUrl` |
| Models | `lib/Models/Video.dart` | `Video`, `Track`, `TimeStamp` |
| Models | `lib/Models/SourceFilter.dart` | `SourceFilter` |
| Models | `lib/Models/SourcePreference.dart` | `SourcePreference` (and 5 sub-types) |
| Backends | `lib/Services/Aidoku/AidokuSourceMethods.dart` | `AidokuSourceMethods` |
| Backends | `lib/Services/Aniyomi/AniyomiSourceMethods.dart` | `AniyomiSourceMethods<T>` |
| Backends | `lib/Services/CloudStream/CloudStreamSourceMethods.dart` | `CloudStreamSourceMethods<T>` |
| Backends | `lib/Services/IReader/IReaderSourceMethods.dart` | `IReaderSourceMethods<T>` |
| Backends | `lib/Services/Kotatsu/KotatsuSourceMethods.dart` | `KotatsuSourceMethods<T>` |
| Backends | `lib/Services/Legado/LegadoSourceMethods.dart` | `LegadoSourceMethods` |
| Backends | `lib/Services/LnReader/LnReaderSourceMethods.dart` | `LnReaderSourceMethods` |
| Backends | `lib/Services/Mangayomi/MangayomiSourceMethods.dart` | `MangayomiSourceMethods` |
| Backends | `lib/Services/Shosetsu/ShosetsuSourceMethods.dart` | `ShosetsuSourceMethods<T>` |
| Backends | `lib/Services/Sora/SoraSourceMethods.dart` | `SoraSourceMethods` |
| Backends | `lib/Services/Tsundoku/TsundokuSourceMethods.dart` | `TsundokuSourceMethods<T>` |

---

## 2. Confirmed Behavior

### 2.1. `SourceMethods` Interface (`VERIFIED`)

Defined in `lib/Extensions/SourceMethods.dart`. Every backend adapter extends `SourceMethods`:

| Method | Signature | Default / Required | Purpose |
| :--- | :--- | :--- | :--- |
| `source` | `Source get source` | Abstract | Source identity & metadata |
| `getPopular` | `Future<Pages> getPopular(int page)` | Abstract | Paginated popular/trending catalog |
| `getLatestUpdates` | `Future<Pages> getLatestUpdates(int page)` | Abstract | Paginated latest updates catalog |
| `getFilterList` | `Future<List<SourceFilter>> getFilterList()` | Default: `async => []` | Native search/filter schema with default state |
| `search` | `Future<Pages> search(String query, int page, List<dynamic> filters)` | Abstract | Paginated search with optional serialized `SourceFilter` list |
| `getDetail` | `Future<DMedia> getDetail(DMedia media)` | Abstract | Full metadata + episode/chapter list (`DMedia.episodes`) |
| `getPageList` | `Future<List<PageUrl>> getPageList(DEpisode episode)` | Abstract | Manga chapter image URLs + optional headers / byte processor |
| `getVideoList` | `Future<List<Video>> getVideoList(DEpisode episode)` | Abstract | Anime/video stream list |
| `getVideoStream` | `Stream<List<Video>> getVideoStream(DEpisode episode)` | Default: `yield await getVideoList(episode)` | Progressive video stream emission (used by JVM `getVideoList` stream) |
| `getNovelContent` | `Future<String?> getNovelContent(DEpisode episode)` | Abstract | Novel chapter text/HTML content |
| `getPreference` | `Future<List<SourcePreference>> getPreference()` | Abstract | Persistent per-source preferences |
| `setPreference` | `Future<bool> setPreference(SourcePreference pref, dynamic value)` | Abstract | Persist a single preference change |
| `openNativeSettings` | `Future<bool> openNativeSettings()` | Default: `async => false` | Optional native settings UI hook |

Helper `pagesWithHeaders(List<PageUrl> pages, {String? baseUrl, Map<String, String> headers = const {}})`:
- Merges `headers` with each page's own `page.headers` (page's own headers win).
- If `baseUrl` has a valid `scheme` and `host`, injects `Referer: <scheme>://<host>[:port]/` when no case-insensitive `referer` key is already present.

### 2.2. Source Identity, Metadata & Core Models (`VERIFIED`)

- **`Source`** (`lib/Models/Source.dart`):
  - Fields: `id` (`String?`), `name` (`String?`), `baseUrl` (`String?`), `lang` (`String?`), `isNsfw` (`bool?`), `iconUrl` (`String?`), `version` (`String?`), `versionLast` (`String?`), `itemType` (`ItemType?`: `manga=0`, `anime=1`, `novel=2`), `repo` (`String?`), `hasUpdate` (`bool?`).
  - `placeholderPrefix = 'loading:'`; `isPlaceholder` checks `id?.startsWith('loading:')`.
  - Backend subclasses (e.g., `AidokuSource`, `MSource`, `SSource`, `LSource`, `LegadoSource`, `CloudStreamSource`) attach runtime-specific fields (WASM bytes, JS code, rule maps, APK/plugin metadata).
- **`Pages`** (`lib/Models/Pages.dart`):
  - `List<DMedia> list`, `bool hasNextPage` (defaults to `false`).
  - `_parseList` silently skips `null` or malformed `DMedia` entries so one bad item does not fail the entire page.
- **`DMedia`** (`lib/Models/DMedia.dart`):
  - `title`, `url`, `cover`, `description`, `author`, `artist`, `genre` (`List<String>?`), `episodes` (`List<DEpisode>?`).
  - Note: `BridgeSourceMethods._mediaToJson` serializes `cover` as `'thumbnail_url'` when sending to JVM, whereas `DMedia.fromJson` reads `json['cover']`.
- **`DEpisode`** (`lib/Models/DEpisode.dart`):
  - `url`, `name`, `dateUpload`, `scanlator`, `thumbnail`, `description`, `filler` (`bool?`), `episodeNumber` (`String`, required).
  - `DEpisode.fromJson` parses `episodeNumber` or `episode_number` as `double`, formatting whole numbers without `.0` (e.g. `1.0` -> `'1'`), or `''` if non-numeric/non-finite. Accepts both `dateUpload` and `date_upload`.
- **`PageUrl`** (`lib/Models/Page.dart`):
  - `url` (`String`, required; throws `FormatException` if missing in JSON), `headers` (`Map<String, String>?`), `process` (`Future<Uint8List> Function(Uint8List)?`, runtime-only, not serialized).
- **`Video`** (`lib/Models/Video.dart`):
  - `title`, `url` (required; throws `FormatException` if missing in JSON), `quality` (`String`, defaults to `''`), `headers`, `subtitles` (`List<Track>?`), `audios` (`List<Track>?`), `timeStamps` (`List<TimeStamp>?`), `hoster` (`String?`).
  - `Track`: `file`, `label`. `TimeStamp`: `name`, `startTime` (`double`), `endTime` (`double`). Malformed tracks/timestamps are individually skipped.

### 2.3. Pagination & Error Conventions (`VERIFIED`)

- **Pagination**: `1`-based `int page` passed to `getPopular(page)`, `getLatestUpdates(page)`, and `search(query, page, filters)`. Results return `Pages(list, hasNextPage)`.
  - `LegadoSourceMethods` sets `hasNextPage: results.isNotEmpty` (no lookahead).
  - `SoraSourceMethods` leaves `hasNextPage` at its default `false` (`Pages(list: list)`).
- **Error behavior**: Not uniform across backends:
  - `Aidoku`, `Aniyomi`, `CloudStream`, `IReader`, `Kotatsu`, `Shosetsu`, `Tsundoku`: throw `UnimplementedError` for unsupported media-type methods (except `Kotatsu`, `IReader`, `Shosetsu` which return `const []` or `null` for some unsupported methods—see §2.5).
  - `Legado`: catches all exceptions in `search`, `getPopular`, `getLatestUpdates`, `getDetail`, `getNovelContent` and logs via `Logger.log`, returning empty `Pages`, original `media`, or `null`.
  - `Sora`: `_call()` logs JS errors and returns `null`; `getDetail` catches and returns original `media`; `search` rethrows wrapped `Exception`; `_isErrorPayload` detects sentinel strings (`"Error"`, `"Not Found"`, `"Failed"`) in `title`/`id`/`href`.
  - `Mangayomi`: `getFilterList`, `getNovelContent`, `getPreference` catch errors and return `[]` / `null`; other methods propagate exceptions.
  - `BridgeSourceMethods`: `parseVideos`, `parsePageUrls`, `Pages.fromJson`, `DMedia._parseEpisodes` all skip individual malformed entries rather than failing the whole list.

### 2.4. `BridgeSourceMethods` (Shared JVM/Native Bridge Adapter) (`VERIFIED`)

Used by **Aniyomi**, **CloudStream**, **IReader**, **Kotatsu**, **Shosetsu**, and **Tsundoku** (`lib/Extensions/BridgeSourceMethods.dart`).
- Wraps `ExtensionBridge.call<T>(method, args)` and `ExtensionBridge.stream(method, args)` (which maps to `MethodChannelBridge` on Android or `JavaExtensionBridge` -> `JavaBridgeServer` on Desktop/iOS).
- Passes `sourceId: source.id`, `isAnime: source.itemType == ItemType.anime`, and JSON-encoded `media`, `episode`, `filters`, or `value`.
- **`getPageList` + `PageProxy` (`_serveFetched`)**: If raw JSON entries from the bridge contain a non-null `'fetch'` field, `BridgeSourceMethods` replaces `page.url` with a local loopback URL from `PageProxy.serve(...)` that invokes `bridge.call('getPageImage', {'sourceId', 'isAnime', 'page': jsonEncode(fetch)})` and returns `base64Decode(result['data'])`, clearing `page.headers = null`.
- **`getVideoStream`**: Streams batches from `bridge.stream('getVideoList', args)` (matching Kotlin `ExtensionApi.getVideoListStream`).
- **`getNovelContent`**: Calls `bridge.call<List<dynamic>>('getNovelContent', ...)` and joins elements with `'\n'`.

### 2.5. Backend Comparison Matrix (`VERIFIED`)

| Backend | Base Class | `ItemType`s | `getPopular` / `getLatest` | `getFilterList` / `search(filters)` | `getDetail` | `getPageList` | `getVideoList` / `Stream` | `getNovelContent` | `getPreference` / `setPreference` |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Aidoku** | `SourceMethods` | `manga` | WASM worker | `getFilterList` default `[]`; `search` ignores `filters` | WASM worker | WASM + `pagesWithHeaders` | `UnimplementedError` | `UnimplementedError` | `.aix` `settings.json` + `KvStore` + `basicLogin`/`notify` |
| **Aniyomi** | `BridgeSourceMethods` | `anime`, `manga` | Bridge | Bridge | Bridge | Bridge + `pagesWithHeaders` + `PageProxy` | Bridge (`call` + `stream`) | `UnimplementedError` | Bridge (`getPreference` / `saveSourcePreference`) |
| **CloudStream** | `BridgeSourceMethods` | `anime` | Bridge | Bridge | Bridge | `UnimplementedError` | Bridge (`call` + `stream`) | `UnimplementedError` | Bridge (`PreferenceRecorder` / `ScreenSettings`) |
| **IReader** | `BridgeSourceMethods` | `novel` | Bridge | Bridge | Bridge | `UnimplementedError` | `UnimplementedError` | Bridge (`join('\n')`) | Returns `[]` / `false` |
| **Kotatsu** | `BridgeSourceMethods` | `manga` | Bridge | Bridge | Bridge | Bridge + `pagesWithHeaders` + `PageProxy` | Returns `const []` | Returns `null` | Bridge |
| **Legado** | `SourceMethods` | `novel` (also `getPageList` stub) | `exploreUrl` (`Hot`/`Latest`) | `getFilterList` default `[]`; `search` ignores `filters` | HTML + `ruleBookInfo` + `ruleToc` (`tocUrl` fallback) | Returns `[PageUrl(episode.url)]` + headers | Returns `const []` | `ruleContent` + `nextContentUrl` (max 30 pages) + `replaceRegex` | Returns `[]` / `true` |
| **LnReader** | `SourceMethods` | `novel` | QuickJS `popular` (`latest: false/true`) | `getFilterList` default `[]`; `search` ignores `filters` | QuickJS `detail` (20s in-memory reuse cache) | Returns `const []` | Returns `const []` | QuickJS `content` (HTML string) | QuickJS `settings()` / `setPreference()` |
| **Mangayomi** | `SourceMethods` | `manga`, `anime`, `novel` | Dart/JS eval | Full `SourceFilter` <-> Mangayomi filter mapping | Dart/JS eval + `ChapterRecognition` | Dart/JS eval + `pagesWithHeaders` + `source.headers` | Dart/JS eval | `getHtmlContent(name, url)` | `KvStore` (`sourcePrefs_<id>`) |
| **Shosetsu** | `BridgeSourceMethods` | `novel` | Bridge | Bridge | Bridge | Returns `const []` | Returns `const []` | Bridge (`join('\n')`) | Bridge |
| **Sora** | `SourceMethods` | `anime`, `manga` | **Stub**: calls `search("One Piece", page, [])` | `getFilterList` default `[]`; `searchResults` JS | `extractEpisodes` / `extractChapters` (reversed) | `extractImages` + `pagesWithHeaders` | `extractStreamUrl` + M3U8 expansion + quality sort | `UnimplementedError` | Returns `[]` / `setPreference` throws `UnimplementedError` |
| **Tsundoku** | `BridgeSourceMethods` | `novel` | Bridge | Bridge | Bridge | `UnimplementedError` | `UnimplementedError` | Bridge (`join('\n')`) | Bridge |

---

## 3. Unverified Assumptions & Unknowns

- **Runtime-internal `openNativeSettings` overrides**: `SourceMethods.openNativeSettings()` is defined in `lib/Extensions/SourceMethods.dart` with default `false`, and no `*SourceMethods.dart` file in `lib/Services/` overrides it (`VERIFIED` via repository search). Whether any external host app subclasses `*SourceMethods` to override it is `UNKNOWN — further investigation required` (outside repo scope; does not block implementation).
- **Exact Kotlin-side `getDetail` `thumbnail_url` vs `cover` mapping**: `BridgeSourceMethods._mediaToJson` sends `'thumbnail_url': media.cover`, while `DMedia.fromJson` reads `json['cover']`. Verified in `BridgeSourceMethods.dart` and `DMedia.dart`; individual Kotlin `ExtensionApi` implementations are in `runtimeManager/*` (not all inspected line-by-line here).

---

## 4. Known Limitations

1. **Sora catalog browsing**: `SoraSourceMethods.getPopular` and `getLatestUpdates` hardcode `search("One Piece", page, [])` and `Pages.hasNextPage` is always `false`.
2. **Filter passthrough gaps**: `AidokuSourceMethods`, `LegadoSourceMethods`, and `LnReaderSourceMethods` accept `List<dynamic> filters` in `search()` to satisfy `SourceMethods`, but ignore `filters` and do not override `getFilterList()`.
3. **Inconsistent unsupported-method semantics**: Some backends throw `UnimplementedError` (`Aidoku`, `Aniyomi`, `CloudStream`, `IReader`, `Sora`, `Tsundoku`), while others return `const []` or `null` (`Kotatsu`, `LnReader`, `Shosetsu`, `Legado`).
4. **Legado pagination**: `hasNextPage` is inferred solely from `results.isNotEmpty`, which causes an extra trailing request at the end of results.

---

## 5. Implementation Implications for UEE (`nativeplugins/`)

1. **Capability flags on `Source` / `SourceRuntime`**: Rather than relying on `UnimplementedError` vs empty returns, UEE's Rust trait/contract should expose explicit capability flags (`supports_popular`, `supports_latest`, `supports_filters`, `supports_pages`, `supports_video`, `supports_video_stream`, `supports_novel`, `supports_preferences`) alongside typed `Result<T, BridgeError>` errors.
2. **Preserve `DEpisode.episodeNumber` normalization & `DMedia`/`Video`/`PageUrl` resilience**: Skipping individual malformed items in list parsers (`Pages`, `DMedia.episodes`, `Video.subtitles/audios/timeStamps`, `parseVideos`, `parsePageUrls`) prevents single-item schema quirks from failing entire pages.
3. **Local proxy / byte-fetch abstraction**: `PageUrl` needs an optional host-local HTTP proxy or byte-provider hook (equivalent to `PageProxy` + `PageUrl.process`) for sources whose images are fetched/unscrambled inside the runtime rather than via plain HTTP URLs.
4. **`Referer` injection**: `pagesWithHeaders` behavior (injecting `Referer` from `baseUrl` origin when absent) must be preserved in the Rust core's page-resolution layer.
