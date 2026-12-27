# neoplugin (`v1.0.0`) — Universal Extension Engine (UEE)

**neoplugin** adalah mesin ekstensi universal lintas platform berbasis **Rust** yang berdiri sendiri (*standalone*), mendukung plugin native (`.mpk` QuickJS / WebAssembly / Theme) serta 8 ekosistem ekstensi media melalui satu kontrak API terpadu (`source.media`).

---

## Pilih Cara Implementasi Sesuai Kebutuhan Anda

| Kebutuhan / Stack Anda | Mode yang Dipakai | Mulai Dari Sini |
|---|---|---|
| **Desktop / Backend** (Electron, Tauri, Node.js, Bun) | **Mode 2B — Standalone Sidecar** (`neoplugin-daemon` + REST/WS `/api/v1/*`) | [Panduan Node / Desktop](docs/integration-guide.md#a-desktop--backend-js-electron-tauri-nodejs-bun) & [`sdks/node`](sdks/node/src/index.ts) |
| **Flutter** (Android, iOS, Windows, macOS, Linux) | **Mode 2A — Embedded FFI** (`uee-api-ffi` + `dart:ffi`) atau **2B** di Desktop | [Panduan Flutter](docs/integration-guide.md#b-flutter-android-ios-windows-macos-linux) & [`sdks/flutter`](sdks/flutter/lib/uee_flutter_bridge.dart) |
| **Android Native** (Kotlin / Java) | **Mode 2A — Embedded FFI** (JNA `libuee_api_ffi.so`) | [Panduan Android Kotlin](docs/integration-guide.md#c-android-native-kotlin) & [`bindings/kotlin`](bindings/kotlin/UeeEngine.kt) |
| **iOS & macOS Native** (Swift) | **Mode 2A — Embedded FFI** (`libuee_api_ffi.a` + SwiftPM) | [Panduan Swift](docs/integration-guide.md#d-ios--macos-native-swift) & [`bindings/swift`](bindings/swift/Package.swift) |
| **React Native** | **Mode 2A** (`NativeModules`) atau **Mode 2B** (`http`) | [Panduan React Native](docs/integration-guide.md#e-react-native--cordova--capacitor) & [`sdks/react-native`](sdks/react-native/src/index.ts) |
| **Cordova / Capacitor** | **Mode 2A** (`cordova.exec`) atau **Mode 2B** (`http`) | [Panduan Cordova](docs/integration-guide.md#e-react-native--cordova--capacitor) & [`sdks/cordova`](sdks/cordova/src/index.ts) |
| **Membuat Ekstensi / Plugin Baru** (`.mpk`) | JS / TypeScript / WASM | [`templates/`](templates/) & [`sdks/typescript`](sdks/typescript/src/index.ts) |

> **Ringkasnya:**
> - Gunakan **Mode 2B (`neoplugin-daemon`)** jika ingin menjalankan sidecar lokal dengan endpoint REST/WebSocket `/api/v1/*` + Bearer auth.
> - Gunakan **Mode 2A (`uee-api-ffi`)** jika ingin menanamkan mesin langsung ke proses aplikasi melalui C ABI ([`bindings/c/uee.h`](bindings/c/uee.h)). Kedua mode sudah mengekspos `AdapterRegistry` (8 ekosistem) dan siklus `.mpk`.

---

## Ekosistem & Runtime yang Didukung

| Ekosistem | Runtime | Paket / Format Indeks | Adapter |
|---|---|---|---|
| **LNReader** | QuickJS | `.js` / `plugins.min.json` | [`adapters/lnreader`](adapters/lnreader) |
| **Mangayomi** | QuickJS / Dart-JS | `.js` / `index.json` | [`adapters/mangayomi`](adapters/mangayomi) |
| **Sora** | QuickJS | `.js` / JSON manifest | [`adapters/sora`](adapters/sora) |
| **Shosetsu** | Lua 5.4 | `.lua` / `index.json` | [`adapters/shosetsu`](adapters/shosetsu) |
| **Legado** | Pure-Rust Rule Engine | JSON book source | [`adapters/legado`](adapters/legado) |
| **Aidoku** | WebAssembly (`wasmtime`) | `.aix` / `index.min.json` | [`adapters/aidoku`](adapters/aidoku) |
| **Aniyomi / Tachiyomi** | JVM Sidecar (NDJSON UEE) | `.apk` / `index.pb` / `index.min.json` | [`adapters/aniyomi`](adapters/aniyomi) |
| **Kotatsu** | JVM Sidecar (NDJSON UEE) | `.jar` (`kotatsu-parsers.jar`) | [`adapters/kotatsu`](adapters/kotatsu) |

---

## Build & Rilis Otomatis (GitHub Actions)

Anda tidak perlu mengompilasi secara manual untuk distribusi:

- **CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)):** Menjalankan `cargo test --workspace`, pengujian SDK JS/TS (`bun test`), serta mem-build artefak `neoplugin-daemon`, `neoplugin`, dan `uee-api-ffi` (+ `bindings/c/uee.h`) untuk Linux, Windows, dan macOS pada setiap push/PR.
- **Release ([`.github/workflows/release.yml`](.github/workflows/release.yml)):** Memaketkan arsip rilis lintas platform secara otomatis saat tag `v*` di-push (atau via *workflow_dispatch*).

Untuk build lokal selama pengembangan:

```bash
cargo test --workspace --no-fail-fast
cargo build --release -p uee-daemon -p uee-cli -p uee-api-ffi
```

---

## Peta Dokumentasi

- **Mulai Implementasi:** [docs/integration-guide.md](docs/integration-guide.md)
- **Status Kesiapan & Audit:** [docs/readiness-review.md](docs/readiness-review.md)
- **Arsitektur Inti & Kontrak:**
  - [docs/architecture/rust-core-design.md](docs/architecture/rust-core-design.md)
  - [docs/architecture/adapter-contract.md](docs/architecture/adapter-contract.md)
  - [UNIVERSALEXTENSIONENGINE.md](UNIVERSALEXTENSIONENGINE.md)
- **Kompatibilitas & Keamanan:**
  - [docs/compatibility/backend-matrix.md](docs/compatibility/backend-matrix.md)
  - [docs/security/license-and-provenance-register.md](docs/security/license-and-provenance-register.md)
- **ADR:** [ADR/ARCHITECTUREDECISIONRECORD.md](ADR/ARCHITECTUREDECISIONRECORD.md)
