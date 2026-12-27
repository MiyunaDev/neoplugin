# Package Compatibility & Repository Formats Report

**Task ID:** INV-02 (Repository Analyst)  
**Reference Repository:** `https://github.com/aayush2622/DartotsuExtensionBridge`  
**Reference Branch:** `master`  
**Reference Commit SHA:** `32ebcba39f17ce27bff2ede6b02a71827b50cb39`  
**Reference Commit Date:** `2026-11-25 11:22:46 +0000`  
**Scope:** §5.3 Package and Repository Architecture across all 11 extension ecosystems + bridge runtime plugin index (`plugins.json`).

---

## 1. Executive Summary & Ecosystem Matrix

`DartotsuExtensionBridge` does **not** force all external extension ecosystems into a single archive or repository format [`VERIFIED`]. Instead, it groups ecosystems by wire/storage architecture:

| Ecosystem | Supported `ItemType` | Repo Index Format | Package Format | Source Identity | Versioning & Update Detection | Storage / Install Model | Classification |
|---|---|---|---|---|---|---|---|
| **Aniyomi / Tachiyomi** | `anime`, `manga` | `index.pb` (gzipped protobuf) or `index.min.json` | `.apk` (or prebuilt `.jar` URL in index) | `sources[0].id` → `pkg` → `name` | String `version` / `versionName`; `compareVersions()` | Android: Shared APK (`InstallPlugin`) or Private APK (`bridge/aniyomi-extensions/<Type>`); Desktop/iOS: Private APK → `dex2jar` | `VERIFIED` |
| **IReader** | `novel` | `index.pb` or `index.min.json` (+ jsDelivr icon tree lookup) | `.apk` (`ireader.extension`, `source.class`) | `sources[0].id` → `pkg` → `name` | String `version`; `compareVersions()` | Android: Shared/Private APK; Desktop/iOS: Private APK → `dex2jar` | `VERIFIED` |
| **Tsundoku** | `novel` | `index.pb` or `index.min.json` (`Tsundoku: ` prefix) | `.apk` (`tachiyomi.novelextension`) | `sources[0].id` → `pkg` → `name` | String `version`; `compareVersions()` | Android: Shared/Private APK; Desktop/iOS: Private APK → `dex2jar` | `VERIFIED` |
| **CloudStream** | `anime` | JSON `{"pluginLists": [...]}` or JSON array of plugin entries | `.cs3` / `.apk` (Android) or `.cs3` / `.jar` (Desktop) with `manifest.json` | `(name ?? internalName).toLowerCase()` | String `version`; `compareVersions()` | Private file in `bridge/cloudStream/extensions/Anime/`; Desktop converts `.cs3` → `.jar` via `dex2jar` | `VERIFIED` |
| **Kotatsu** | `manga` | Single shared `.jar` (ZIP/DEX) via direct URL, GitHub Releases API, or local `.jar` import | Bundled `org.koitharu.kotatsu.parsers.*` inside shared `.jar` | Parser `id` from native scan | **No per-source versioning** (`detectUpdates` is a no-op; `updateSource` refreshes repo `.jar` via `ETag`/`If-Modified-Since`) | Whole `.jar` stored per-repo (`bridge/kotatsu/<md5>/kotatsu_<md5>.jar`); install/uninstall toggles ID in `KvStore` allow-list | `VERIFIED` |
| **Mangayomi** | `anime`, `manga`, `novel` | Single JSON array (`JsonRepoBackend`) | Raw `.dart` or `.js` source script (`sourceCodeUrl`) | `id` (stringified) | String `version`; `compareVersions()` | In-memory/JSON persisted in `KvStore` via `SimpleInstalledSourceStore` | `VERIFIED` |
| **Sora** | `anime`, `manga` | Single JSON module, JSON array, or JSON map (`JsonRepoBackend`) | Raw `.js` script (`scriptUrl` / `scriptURL`) | `'${ext['sourceName']}@$repoUrl'` | String `version`; `compareVersions()` | Persisted in `KvStore` via `SimpleInstalledSourceStore` | `VERIFIED` |
| **LNReader** | `novel` | `plugins.min.json` JSON array (`JsonRepoBackend`) | Compiled `.js` module (`url`) + optional `customCSS` | `e['id'] ?? e['name']` | String `version` (default `'1.0.0'`); `compareVersions()` | Persisted in `KvStore` via `SimpleInstalledSourceStore` | `VERIFIED` |
| **Legado** | `novel` | JSON array or object with `sources`/`data`/`bookSourceList` (`JsonRepoBackend`) | **No package binary** — JSON rule maps (`ruleSearch`, etc.) | `json['id'] ?? md5('$bookSourceUrl\|$bookSourceName')` | `version` (default `'1.0.0'`), `versionLast` / `lastUpdateTime`; `compareVersions()` | Persisted in `KvStore` via `SimpleInstalledSourceStore` | `VERIFIED` |
| **Aidoku** | `manga` | JSON array or `{"sources": [...]}` (`JsonRepoBackend`) | `.aix` (ZIP containing `*.wasm`, `settings.json`, `source.json`) | `e['id']` | String `version` (default `'0'`); `compareVersions()` | Extracted WASM (base64) + Postcard-encoded defaults persisted in `KvStore` | `VERIFIED` |
| **Shosetsu** | `novel` | `index.json` (`{authors, libraries, scripts, styles, js}`) | `<id>.lua` script + `<id>.lua.meta.json` sidecar; on-demand `<repo>/lib/<name>.lua` | `e['id']` | `ver` (default `'1.0.0'`); `compareVersions()` | Files written to `bridge/shosetsu/extensions/Novel/` + metadata in `KvStore` | `VERIFIED` |
| **Bridge Plugins** | Host runtime | `plugins.json` JSON array | `.apk` (Android) or `.jar` (Desktop/iOS) | `name` + `platform` (`android` / `desktop` / `desktopSplit`) | Integer `versionCode` + `fileSize` + ZIP CRC32 check | Downloaded to `runtimeDirectory('bridge/plugins')` with dependency resolution (`desktopCore`, `JvmAddon`) | `VERIFIED` |

---

## 2. Source Paths & Symbols Inspected

- **Core Extension & Repo Infrastructure:**
  - `lib/Models/Source.dart`: `Source`, `ItemType`
  - `lib/Extensions/Extensions.dart`: `Extension`, `ExtensionState`, `Repo`, `progressStream`, `ExtensionUpdateConflict`, `compareVersions`, `addRepoTask`, `downloadRepoIndex`, `invalidRepo`, `commitRepo`
  - `lib/Extensions/RepoGuard.dart`: `RepoException`, `RepoFormat`, `normalizeRepoUrl`, `looksLikeWebPage`, `detectRepoFormat`
  - `lib/Extensions/ArchiveCheck.dart`: `zipIsIntact`
  - `lib/Extensions/DownloadablePlugin.dart`: `DownloadablePlugin`
- **Shared Repo & Install Backends:**
  - `lib/Services/Shared/TachiyomiRepo.dart`: `tachiyomiIndexUrl`, `tachiyomiFallbackRepoUrl`, `downloadPackageFile`, `TachiyomiRepoEntry`, `parseTachiyomiRepoIndex`, `detectTachiyomiUpdates`, `RepoIndexFormat`, `tachiyomiIndexFormat`, `parseTachiyomiIndexBytes`, `tachiyomiPbExtensionListUrl`, `parseTachiyomiPbIndex`, `tachiyomiIndexCandidates`, `fetchTachiyomiRepoIndex`, `TachiyomiRepoBackend`
  - `lib/Services/Shared/ProtoReader.dart`: `ProtoMessage`
  - `lib/Services/Shared/JsonRepoBackend.dart`: `JsonRepoBackend`
  - `lib/Services/Shared/SimpleInstalledSourceStore.dart`: `SimpleInstalledSourceStore`
  - `lib/Services/Shared/PackagedSource.dart`: `PackagedSource`
  - `lib/Services/Shared/AndroidApkInstallMixin.dart`: `AndroidApkInstallMixin`
  - `lib/Services/Shared/TachiyomiJavaDesktopExtension.dart`: `TachiyomiJavaDesktopExtension`
  - `lib/Services/Shared/CloudStreamRepoBackend.dart`: `CloudStreamRepoEntry`, `parseCloudStreamRepoBody`, `CloudStreamRepoBackend`
  - `lib/Services/Shared/KotatsuRepoBackend.dart`: `KotatsuRepoBackend`
  - `lib/Services/Shared/ShosetsuRepoBackend.dart`: `ShosetsuRepoBackend`
  - `lib/Services/Shared/ZipValidation.dart`: `hasZipSignature`
  - `lib/Services/Shared/JvmBackend.dart`: `JvmBackend`, `AndroidJvmBackend`, `DesktopJvmBackend`
  - `lib/Services/Shared/DesktopCorePlugin.dart`: `DesktopPlugin`, `DesktopCorePlugin`
- **Ecosystem Implementations:**
  - `lib/Services/Mangayomi/MangayomiExtensions.dart`, `lib/Services/Mangayomi/Models/Source.dart` (`MSource`, `SourceCodeLanguage`)
  - `lib/Services/Sora/SoraExtensions.dart`, `lib/Services/Sora/Models/Source.dart` (`SSource`)
  - `lib/Services/LnReader/LnReaderExtensions.dart`, `lib/Services/LnReader/Manifest.dart` (`parseLnReaderManifest`), `lib/Services/LnReader/Models/Source.dart` (`LSource`)
  - `lib/Services/Legado/LegadoExtensions.dart`, `lib/Services/Legado/Models/LegadoSource.dart` (`LegadoSource`)
  - `lib/Services/Aidoku/AidokuExtensions.dart`, `lib/Services/Aidoku/Manifest.dart` (`parseAidokuManifest`), `lib/Services/Aidoku/AidokuDefaults.dart` (`extractAidokuDefaults`), `lib/Services/Aidoku/Models/Source.dart` (`AidokuSource`)
  - `lib/Services/Shosetsu/ShosetsuExtensions.dart`, `lib/Services/Shosetsu/ShosetsuDesktopExtensions.dart`, `lib/Services/Shosetsu/Manifest.dart` (`parseShosetsuRepoIndex`), `lib/Services/Shosetsu/Models/Source.dart` (`SsSource`)
  - `lib/Services/Aniyomi/AniyomiAndroid/AniyomiExtensions.dart`, `lib/Services/Aniyomi/AniyomiDesktop/AniyomiDesktopExtensions.dart`
  - `lib/Services/IReader/IReaderAndroid/IReaderExtensions.dart`, `lib/Services/IReader/IReaderDesktop/IReaderDesktopExtensions.dart`, `lib/Services/IReader/IReaderIcons.dart` (`withIreaderIcons`, `applyIreaderIcons`)
  - `lib/Services/Tsundoku/TsundokuAndroid/TsundokuExtensions.dart`, `lib/Services/Tsundoku/TsundokuDesktop/TsundokuDesktopExtensions.dart`
  - `lib/Services/CloudStream/CloudStreamAndroid/CloudStreamExtensions.dart`, `lib/Services/CloudStream/CloudStreamDesktop/CloudStreamDesktopExtensions.dart`
  - `lib/Services/Kotatsu/KotatsuAndroid/KotatsuExtensions.dart`, `lib/Services/Kotatsu/KotatsuDesktop/KotatsuDesktopExtensions.dart`
- **Runtime & Packaging (`plugins.json` & `runtimeManager/`):**
  - `plugins.json`
  - `runtimeManager/ANIYOMI_UPDATE_NOTES.md`, `runtimeManager/KOTATSU_NOTES.md`, `runtimeManager/EMBEDDED_IOS_NOTES.md`
  - `runtimeManager/aniyomi/aniyomiCommon/src/androidMain/.../MangaExtensionLoader.android.kt`
  - `runtimeManager/aniyomi/aniyomiCommon/src/desktopMain/.../MangaExtensionLoader.desktop.kt`
  - `runtimeManager/ireader/ireaderCommon/src/desktopMain/.../ExtensionLoader.desktop.kt`
  - `runtimeManager/tsundoku/tsundokuCommon/src/desktopMain/.../ExtensionLoader.desktop.kt`
  - `runtimeManager/cloudStream/cloudStreamCommon/src/androidMain/.../ExtensionLoader.android.kt`
  - `runtimeManager/cloudStream/cloudStreamCommon/src/desktopMain/.../ExtensionLoader.desktop.kt`
  - `runtimeManager/shosetsu/shosetsuCommon/src/commonMain/kotlin/app/shosetsu/lib/json/RepoIndex.kt`, `RepoData.kt`, `ShosetsuExtensionApi.kt`

---

## 3. Cross-Cutting Repository & Lifecycle Mechanics

### 3.1. URL Normalization & Repository Validation (`RepoGuard.dart`, `Extensions.dart`)
- **URL Normalization (`normalizeRepoUrl`):** Trims whitespace and surrounding quotes/angle brackets; prepends `https://` to bare hostnames; converts GitHub `github.com/<owner>/<repo>/blob/<branch>/<path>` URLs into `raw.githubusercontent.com/<owner>/<repo>/<branch>/<path>`; strips trailing slashes [`VERIFIED`].
- **Format Fingerprinting (`detectRepoFormat`, `looksLikeWebPage`):**
  - Detects HTML web pages (`<!doctype html`, `<html`, `<...<body`) and surfaces an actionable `RepoException` [`VERIFIED`].
  - Detects ZIP magic bytes (`PK\x03\x04`) as `RepoFormat.kotatsu` [`VERIFIED`].
  - Detects GZIP magic bytes (`0x1f 0x8b`) or `.pb` suffix as `RepoFormat.tachiyomi` [`VERIFIED`].
  - Decodes JSON and inspects top-level keys (`pluginLists`, `sourceName`, `scripts`+`libraries`, `sources`/`data`/`bookSourceList`) or first entry keys (`pkg`+`apk`, `internalName`, `bookSourceUrl`, `downloadURL`/`iconURL`, `sourceCodeUrl`/`isManga`, `site`+`.js`) to identify mismatched repo managers [`VERIFIED`].
- **Duplicate & Refresh Behaviour:**
  - `addRepoTask` skips adding if `hasRepo(url, type)` is already true [`VERIFIED`].
  - `commitRepo` primes `_primedRepos` so the initial UI render reuses the already-parsed `List<Source>` without re-downloading [`VERIFIED`].
  - `Extension.fetchExtensions` fetches only the **active** repo (`loadActiveRepo(type) ?? repos.first`), not all added repos simultaneously [`VERIFIED`].
  - `Extension.compareVersions` splits on `.`, parses segments with `int.tryParse` (defaulting non-numeric/missing segments to `0`), and compares numerically [`VERIFIED`].

### 3.2. Shared JSON Repository Backend (`JsonRepoBackend.dart` + `SimpleInstalledSourceStore.dart`)
Used by **Mangayomi, Sora, LNReader, Legado, Aidoku** [`VERIFIED`]:
- **Add/Refresh:** `JsonRepoBackend.addRepo` downloads the JSON index (15s timeout, 20s for Legado), parses it in a worker isolate (`compute`), and throws `invalidRepo` if the parsed list for the requested `ItemType` is empty [`VERIFIED`]. `fetchRepo` re-downloads the index and updates `Repo.extensions` count [`VERIFIED`].
- **Installed Persistence:** `SimpleInstalledSourceStore` stores installed sources as a `List<String>` of JSON-encoded `Source` objects in `KvStore` under key `'$id-Installed-${type.name}'` [`VERIFIED`].

---

## 4. Per-Ecosystem Analysis

### 4.1. Aniyomi / Tachiyomi-Style (`Aniyomi`, `IReader`, `Tsundoku`)
- **Index Format:**
  - `tachiyomiIndexCandidates` tries `<base>/index.pb` first (unless URL already ends in `.json` or `.pb`), then `<base>/index.min.json` [`VERIFIED`]. Strips `/repo.json` if pasted [`VERIFIED`].
  - **Mirror Fallback:** `tachiyomiFallbackRepoUrl` rewrites `raw.githubusercontent.com/<owner>/<repo>/<branch>/<path>` or `github.com/<owner>/<repo>/raw/<branch>/<path>` to `https://gcore.jsdelivr.net/gh/<owner>/<repo>@<branch>/<path>` [`VERIFIED`].
  - **`index.pb` (Gzipped Protobuf):** Decoded via custom wire reader `ProtoMessage` (`ProtoReader.dart`) [`VERIFIED`].
    - Root store: field `101` (`extensionList`, nested message) or field `102` (`extensionListUrl` string — `tachiyomiPbExtensionListUrl` helper exists, though `parseTachiyomiPbIndex` itself only reads field `101` directly) [`VERIFIED`].
    - `extensionList` repeated field `1`: `name` (1), `pkgName` (2), `resources` (3), `extensionLib` (4, unused), `versionCode` (5), `versionName` (6), `contentWarning` (7; `>= 2` = NSFW), `sources` (8) [`VERIFIED`].
    - `resources`: `apkUrl` (1), `iconUrl` (2), `jarUrl` (501, keiyoushi prebuilt desktop JAR extension) [`VERIFIED`].
    - `sources`: `id` (1, int), `language` (3, string; collapses to `'all'` if multiple distinct languages) [`VERIFIED`].
    - ItemType detection in `.pb`: `.animeextension.` in `pkgName` → `anime`, `.extension.` → `manga`, else falls back to `targetType` [`VERIFIED`].
  - **`index.min.json`:** Flat JSON array of `{name, pkg, apk, lang, version, nsfw, id?, sources?: [{id}]}` [`VERIFIED`].
    - ItemType detection via display-name prefix: Aniyomi (`'Aniyomi: '` → `anime`, `'Tachiyomi: '` → `manga`), Tsundoku (`'Tsundoku: '` → `novel`), IReader (`'ireader: '` → `novel`, with `unprefixedType: ItemType.novel`) [`VERIFIED`].
    - Derived URLs: `iconUrl = '$baseIconUrl/icon/${pkg}.png'`, `apkUrl = '$baseIconUrl/apk/${apk}'`, and for unprefixed entries `jarUrl = '$baseIconUrl/jar/${apkWithoutExt}.jar'` [`VERIFIED`].
    - **IReader Icon Resolution (`IReaderIcons.dart`):** For `raw.githubusercontent.com` repos, `withIreaderIcons` queries `https://data.jsdelivr.com/v1/packages/gh/$owner/$repo@$ref?structure=flat`, maps `/icon/*.png` by version-stripped stem, and overrides `iconUrl` [`VERIFIED`].
- **Package Format & Extraction:**
  - **Aniyomi / Tachiyomi:** Android `.apk` with `uses-feature` `tachiyomi.extension` and `<meta-data>`: `tachiyomi.extension.class`, `tachiyomi.extension.factory`, `tachiyomi.extension.nsfw`, `tachiyomi.extension.hasReadme`, `tachiyomi.extension.hasChangelog`; lib version `1.3..1.6` (desktop) / `1.4..1.6` (Android) [`VERIFIED`].
  - **Tsundoku:** Android `.apk` with `tachiyomi.novelextension`, `tachiyomi.novelextension.class`, `tachiyomi.novelextension.factory`, `tachiyomi.novelextension.nsfw` [`VERIFIED`].
  - **IReader:** Android `.apk` with `ireader.extension` and `<meta-data>` `source.class` [`VERIFIED`].
  - **Desktop / iOS Extraction (`TachiyomiJavaDesktopExtension` + `PackageTools`):** Downloads `.apk` via `downloadPackageFile` (atomic `.tmp` rename) to `bridge/<javaDataDir>/extensions/<Type>/`. Native side converts `classes.dex` → `.jar` via `dex2jar` + `BytecodeEditor` + `extractAssetsFromApk` into `jar/<name>.jar` [`VERIFIED`]. Note: even when `jarUrl` is parsed into `PackagedSource.jarUrl`, `TachiyomiJavaDesktopExtension.installSource` downloads `s.apkUrl` (`.apk`), not `jarUrl` [`VERIFIED`].
  - **Android Install (`AndroidApkInstallMixin`):**
    - *Private mode* (`<id>InstallPrivate == true`): downloads `<pkgName>.apk` into `bridge/<androidExtensionsDirName>/<Type>/`; native `MangaExtensionLoader.android.kt` copies it to `context.filesDir` and loads via `ChildFirstPathClassLoader` / `PathClassLoader` [`VERIFIED`].
    - *Shared mode* (`false`): downloads to temp dir, invokes `InstallPlugin.installApk`, observes app lifecycle return + polls `InstalledApps.getAppInfo(pkgName)` versionCode to detect signature/update conflicts (`ExtensionUpdateConflict`) [`VERIFIED`].
- **Uninstallation:**
  - Private / Desktop: deletes the `.apk` file and refreshes installed list [`VERIFIED`].
  - Shared Android: invokes `InstalledApps.uninstallApp(pkgName)` and polls up to 10s [`VERIFIED`].
- **Update Detection (`detectTachiyomiUpdates`):** Matches by `Source.id`, compares `repo.version` vs `inst.version` with `compareVersions`, and copies fresh `apkName`, `apkUrlOverride`, `jarUrl`, `pkgName`, `iconUrl`, `versionLast` [`VERIFIED`].

### 4.2. CloudStream (`CloudStreamExtensions`, `CloudStreamDesktopExtensions`)
- **Index Format:**
  - Either a repository manifest JSON `{"pluginLists": ["https://...", ...]}` (recursively resolved and added as individual list repos) or a JSON array of plugin objects: `{name, internalName, url, language, iconUrl, isNsfw, version}` [`VERIFIED`].
- **Package Format & Extraction:**
  - `.cs3` or `.apk` (Android) / `.cs3` or `.jar` (Desktop) [`VERIFIED`].
  - Contains `manifest.json` (`BasePlugin.Manifest`: `name`, `version`, `pluginClassName`, `requiresResources`) + compiled code (`classes.dex` in `.cs3`/`.apk` or JVM classes in `.jar`) + optional Android resources [`VERIFIED`].
  - Desktop `ExtensionLoader.desktop.kt` converts `.cs3` → `jar/<name>.jar` via `PackageTools.cloudStreamToJar` (`dex2jar`) + `extractAssetsFromApk`, or copies `.jar` directly, then loads via `PackageTools.getClassLoader` [`VERIFIED`].
  - Android `ExtensionLoader.android.kt` copies `.apk`/`.cs3` to `context.filesDir/cloudstream-plugins` (marked read-only) and loads via `PathClassLoader` [`VERIFIED`].
- **Source Identity & Versioning:**
  - `id = (json['name'] ?? json['internalName']).toString().toLowerCase()` [`VERIFIED`].
  - `detectUpdates` matches case-insensitively on `id.toLowerCase()` and compares `version` via `compareVersions` [`VERIFIED`].
- **Install / Uninstall / Refresh:**
  - `downloadPackageFile` writes `<safeName><ext>` into `bridge/cloudStream/extensions/Anime/` [`VERIFIED`].
  - Desktop uses long-polling (`extensionChanges` + `scanExtensions`) to track async conversion/loading states (`queued`, `converting`, `loading`, `ready`, `failed`, `removed`) [`VERIFIED`].
  - Uninstall deletes the plugin file (matched by `sourcePlugin` basename or `expectedBaseName`) and calls `unloadRemovedPlugins()` [`VERIFIED`].

### 4.3. Kotatsu (`KotatsuRepoBackend`, `KotatsuExtensions`, `KotatsuDesktopExtensions`)
- **Index & Package Format:**
  - **No separate JSON/protobuf index.** A Kotatsu repository is a single shared `.jar` (ZIP containing `classes.dex` + `org.koitharu.kotatsu.parsers.*`) [`VERIFIED`].
  - `resolveJarUrl` accepts direct `.jar` URLs or resolves GitHub repo/release/tag URLs via GitHub REST API (`/releases/latest` or `/releases/tags/<tag>`), preferring assets not matching `raw|source|javadoc` [`VERIFIED`].
  - Also supports local `.jar` file import (`importExtensions = ['jar']`, stored with `local:<fileName>` URL) [`VERIFIED`].
  - Validates ZIP magic bytes (`hasZipSignature`: `PK\x03\x04`, `PK\x05\x06`, `PK\x07\x08`) [`VERIFIED`].
- **Storage, Extraction & Platform Loading:**
  - Stored per-repo as `bridge/kotatsu/<md5(repoUrl)>/kotatsu_<md5(repoUrl)>.jar` [`VERIFIED`].
  - Native `getInstalledMangaExtensions` enumerates **all** parsers in the active repo's JAR (`DexClassLoader` on Android; `dex2jar` + parent-first `URLClassLoader` on Desktop) [`VERIFIED`].
- **Source Identity, Allow-List, & Updates:**
  - Installing/uninstalling a source does **not** download or delete files; it adds/removes `source.id` in `KvStore` (`kotatsu_active_sources` / `kotatsu_desktop_active_sources`) [`VERIFIED`].
  - `detectUpdates` is a no-op (`{}`) [`VERIFIED`]. `updateSource` calls `_refreshJars`, which sends `If-None-Match` (`ETag`) or `If-Modified-Since` (`Last-Modified`) headers and only re-downloads if the server does not return `304 Not Modified` [`VERIFIED`].

### 4.4. Mangayomi (`MangayomiExtensions`)
- **Index Format:** JSON array of `MSource` objects (`id`, `name`, `baseUrl`, `lang`, `isNsfw`, `iconUrl`, `version`, `itemType`, `sourceCodeUrl`, `sourceCodeLanguage` [0=dart, 1=javascript]) [`VERIFIED`].
- **Package Format & Install:**
  - `installSource` fetches `sourceCodeUrl` via HTTP GET, stores `sourceCode` string on `MSource`, instantiates the runtime service (`getExtensionService`) to extract initial `headers` JSON, and saves to `KvStore` [`VERIFIED`].
  - `updateSource` re-fetches `sourceCodeUrl` and updates `sourceCode` and `version` in `KvStore` [`VERIFIED`].
  - `uninstallSource` invalidates cached runtime (`MangayomiSourceMethods.invalidate`) and removes from `KvStore` [`VERIFIED`].
- **URL Schemes:** `dar`, `anymex`, `sugoireads`, `mangayomi` (`add-repo` with `manga_url`, `novel_url`, `repo_url`/`url`/`anime_url`) [`VERIFIED`].

### 4.5. Sora (`SoraExtensions`)
- **Index Format:** Supports three JSON shapes: a JSON array of module objects, a single module object (with `sourceName`), or a JSON map whose values are module objects [`VERIFIED`].
  - Fields: `sourceName`, `type` (`'anime'` / `'movie'` → `ItemType.anime`; `'mangas'` → `ItemType.manga`), `language`, `version`, `iconUrl`/`iconURL`, `baseUrl`, `scriptUrl`/`scriptURL`, `author: {name, icon}` (used by `repoFor` to name the `Repo`) [`VERIFIED`].
- **Source Identity & Package:**
  - `id = '${ext['sourceName']}@$repoUrl'` [`VERIFIED`].
  - `installSource` / `updateSource` downloads raw JS from `sourceCodeUrl` and persists `sourceCode` in `KvStore` [`VERIFIED`].

### 4.6. LNReader (`LnReaderExtensions`, `Manifest.dart`)
- **Index Format:** `plugins.min.json` — flat JSON array of `{id, name, site, lang, version, url, iconUrl, customCSS?}`. Entries without `url` are skipped [`VERIFIED`].
- **Package Format & Install:**
  - `installSource` downloads the compiled `.js` module from `sourceCodeUrl` (`url`), optionally downloads `customCSS` from `customCssUrl`, and persists both in `KvStore` [`VERIFIED`].
  - Note: `updateSource` re-downloads `sourceCodeUrl` but does not re-fetch `customCssUrl` [`VERIFIED`].
- **URL Scheme:** `lnreader` (`?url=...`) [`VERIFIED`].

### 4.7. Legado (`LegadoExtensions`, `LegadoSource.dart`)
- **Index Format:** JSON array, single object, or wrapped map (`sources`, `data`, or `bookSourceList`) [`VERIFIED`].
- **Package Format:** **None.** The JSON object itself *is* the extension (`bookSourceName`, `bookSourceUrl`, `bookSourceGroup`, `bookSourceType`, `bookSourceComment`, `searchUrl`, `exploreUrl`, `header`, `ruleSearch`, `ruleExplore`, `ruleBookInfo`, `ruleToc`, `ruleContent`, `weight`) [`VERIFIED`].
- **Source Identity & Install:**
  - `id = json['id'] ?? md5('$bookSourceUrl|$bookSourceName')` [`VERIFIED`].
  - `installSource` / `updateSource` requires no additional network download (copies from parsed repo entry into `KvStore`) [`VERIFIED`].
  - `detectUpdates` compares `version` (`compareVersions`), though Legado JSON sources often use `lastUpdateTime` (mapped to `versionLast` in `fromLegadoJson`) while `version` defaults to `'1.0.0'` [`VERIFIED`].
- **URL Schemes:** `legado`, `yuedu` (`src`, `url`, or `data` query parameter) [`VERIFIED`].

### 4.8. Aidoku (`AidokuExtensions`, `Manifest.dart`, `AidokuDefaults.dart`)
- **Index Format:** JSON array or `{"sources": [...]}` of `{id, name, baseURL, languages, version, downloadURL, iconURL, contentRating, minAppVersion}` [`VERIFIED`]. Relative `downloadURL` and `iconURL` are resolved against `repoUrl` [`VERIFIED`].
- **Package Format (`.aix`):**
  - ZIP archive downloaded from `downloadUrl` [`VERIFIED`].
  - `_extractWasm` extracts the first `*.wasm` file and stores it as `wasmBytesBase64` in `KvStore` [`VERIFIED`].
  - `extractAidokuDefaults` reads `settings.json` (extracting default values encoded with `PostcardWriter` + raw `settings.json`) and `source.json` (extracting `listings` and `info.urls[0]`/`info.url` base URL) [`VERIFIED`].
- **URL Scheme:** `aidoku` (`?url=...`) [`VERIFIED`].

### 4.9. Shosetsu (`ShosetsuRepoBackend`, `ShosetsuExtensions`, `ShosetsuDesktopExtensions`)
- **Index Format:** `<repoRoot>/index.json` JSON object `{authors, libraries, scripts, styles, js}` [`VERIFIED`].
  - Only `scripts` entries where `type == null || type == "LuaScript"` and non-empty `fileName` and `lang` are parsed [`VERIFIED`].
  - Script URL is derived as `${root}src/$lang/$fileName.lua` [`VERIFIED`].
  - Note: `RepoData.kt` in `runtimeManager/shosetsu` defines `md5`, `libVersion`, `RepoLibrary` (`name`, `version`, `url`, `hash`), `RepoStyle`, `RepoJavaScript`, but the Dart parser only extracts `id`, `name`, `lang`, `ver`, `imageURL`, `fileName` [`VERIFIED`].
- **Package Format, Sidecar & Dependencies:**
  - `installSource` downloads `<id>.lua` to `bridge/shosetsu/extensions/Novel/<id>.lua` and writes `<id>.lua.meta.json` (`{"repo": <repoRoot>, "lang": <lang>}`) [`VERIFIED`].
  - **Dependencies (`Require(name)`):** At runtime, `ShosetsuExtensionManager.loadLibrary(name)` fetches `<repoRoot>/lib/<name>.lua` via HTTP GET and caches the evaluated `LuaValue` in memory [`VERIFIED`]. Note: `libraries` hashes/versions from `index.json` are not verified by `ShosetsuExtensionManager.loadLibrary` [`VERIFIED`].
- **URL Scheme:** `shosetsu` (`?url=...`) [`VERIFIED`].

---

## 5. Bridge Runtime Plugin Index (`plugins.json` & `DownloadablePlugin.dart`)

Separate from user-added extension repositories, the bridge manages its own native runtime plugins via `plugins.json` (default URL: `https://raw.githubusercontent.com/aayush2622/DartotsuExtensionBridge/refs/heads/master/plugins.json`) [`VERIFIED`]:
- **Index Schema:** JSON array of `{name, versionCode, versionName, description, author, createdAt, platform, type, fileName, fileSize, downloadUrl, requires?}` [`VERIFIED`].
- **Platforms & Split Packaging:**
  - `android` (`type: "apk"`): `aniyomiAndroid`, `cloudStreamAndroid`, `ireaderAndroid`, `kotatsuAndroid`, `shosetsuAndroid`, `tsundokuAndroid` [`VERIFIED`].
  - `desktop` (`type: "jar"`): fat JARs for desktop [`VERIFIED`].
  - `desktopSplit` (`type: "jar"`): thin JARs with `"requires": {"desktopCore": <minVersionCode>}` (`desktopCore` v11 bundles shared Kotlin, OkHttp, Jsoup, ICU, `dex2jar`, Android compat layer). Used on desktop and iOS embedded Zero JVM [`VERIFIED`].
- **Update & Integrity Verification:** Compares `remote["versionCode"] > localVersion` (in `KvStore`), checks `fileSize`, and runs `zipIsIntact` (full ZIP CRC32 verification) before accepting cached archives [`VERIFIED`].

---

## 6. Unverified Assumptions, Gaps & Known Limitations

1. **Tachiyomi `index.pb` External `extensionListUrl` (Field 102):**
   - `tachiyomiPbExtensionListUrl` is implemented in `TachiyomiRepo.dart` to read field `102`, but `parseTachiyomiPbIndex` and `fetchTachiyomiRepoIndex` never call it [`VERIFIED`]. If a repo splits metadata and list into two `.pb` files, `parseTachiyomiPbIndex` will return `[]` [`VERIFIED`].
2. **Prebuilt Desktop JARs (`jarUrl` Field 501 / `/jar/*.jar`):**
   - `TachiyomiRepo.dart` parses `jarUrl` from `index.pb` (field 501) and `index.min.json`, and `PackagedSource` stores it, **but** `TachiyomiJavaDesktopExtension.installSource` ignores `jarUrl` and always downloads `apkUrl` (`.apk`) to run through `dex2jar` [`VERIFIED`].
3. **Version Comparison Edge Cases:**
   - `Extension.compareVersions` only parses dot-separated integers (`int.tryParse`), so prerelease tags (e.g. `1.0.0-beta1`), git hashes, or Legado's `lastUpdateTime` timestamps vs `version: '1.0.0'` may not compare as intended [`VERIFIED`].
4. **Signature / Hash Verification:**
   - `repo.json` signing keys (Tachiyomi), `md5` / `sha256` hashes (Shosetsu `scripts`/`libraries`), and APK signature verification (beyond Android OS `ExtensionUpdateConflict` detection) are **not** verified by the Dart repo layer [`VERIFIED`].
5. **`iOS` Embedded JVM Cleanup:**
   - `EMBEDDED_IOS_NOTES.md` documents that temp files created during `dex2jar` / plugin loading are not cleaned up on iOS because the embedded VM never exits [`DOCUMENTED`].
6. **External Live Repo Behaviour:**
   - `UNKNOWN — further investigation required`: Exact live response formats of third-party community repositories (e.g., whether all current Aidoku/LNReader/Legado community repos conform strictly to the schemas handled in `RepoGuard.dart` and `Manifest.dart`) cannot be verified offline from this repository alone.
     - *Why it matters:* UEE parsers must handle real-world schema variations gracefully.
     - *Where to investigate:* Live community repo fixtures or integration test suites.
     - *Evidence to resolve:* Recorded HTTP responses / fixture files from representative community repos.
     - *Can implementation continue:* Yes — the reference parser contracts are fully specified in code, and UEE can build unit fixtures directly from these schemas.

---

## 7. Implementation Implications for UEE (`nativeplugins/`)

1. **Preserve Ecosystem-Specific Repo & Package Pipelines:** Do not force all 11 ecosystems into a single archive or manifest model. UEE should model at least 6 distinct repository/package strategies in Rust:
   - *Tachiyomi-style binary package repos* (`index.pb` gzipped protobuf + `index.min.json` + mirror fallback + `.apk`/`.jar`).
   - *CloudStream recursive plugin lists* (`pluginLists` manifest + `.cs3`/`.apk`/`.jar` with `manifest.json`).
   - *Kotatsu monolithic parser JAR* (direct/GitHub-release `.jar` download + `ETag`/`If-Modified-Since` conditional refresh + active-ID allow-list).
   - *Script-file JSON repos* (Mangayomi `.dart`/`.js`, Sora `.js`, LNReader `.js`+`.css`).
   - *Rule-only JSON repos* (Legado, no external package download).
   - *WASM bundle repos* (Aidoku `.aix` ZIP extraction of `.wasm`, `settings.json`, `source.json`) and *Lua script+library repos* (Shosetsu `index.json` + `.lua` + on-demand `lib/<name>.lua`).
2. **Adopt `RepoGuard` Fingerprinting & Atomic Downloads:** Rust's `reqwest` + `tokio::fs` should replicate `normalizeRepoUrl`, HTML/format mismatch detection (`RepoGuard`), ZIP magic-byte validation (`ZipValidation`), and atomic `.tmp` write-then-rename (`downloadPackageFile`) to avoid corrupt archives on disk.
3. **Wire `index.pb` External List URL & Prebuilt `jarUrl`:** UEE can improve on the reference by actually following `extensionListUrl` (field 102) when present and optionally consuming prebuilt `jarUrl` (field 501) on desktop to skip `dex2jar` overhead where supported.
4. **Pure-Rust Protobuf & ZIP/CRC32:** `index.pb` decoding (8 field numbers) and `.aix`/`.jar`/`.apk` ZIP inspection can be implemented cleanly in pure Rust (`prost` or custom wire decoder + `zip` crate) with zero Dart/Flutter dependencies.
