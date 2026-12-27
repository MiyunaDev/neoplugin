# Panduan Arsitektur & Integrasi Universal Extension Engine (UEE)

Dokumen ini menjelaskan cara kerja **Universal Extension Engine (UEE)** dan cara mengintegrasikannya ke aplikasi lintas framework (Flutter, React Native, Cordova/Capacitor, Electron/Tauri/Node/Bun, Android Kotlin, iOS/macOS Swift) dan lintas platform (Windows, macOS, Linux, Android, iOS).

---

## 1. Cara Kerja Sistem (Arsitektur Inti)

UEE memisahkan sistem ekstensi menjadi **tiga lapisan (Tripartite Separation)**:

1. **Artifact & Runtime (`crates/runtime-*`):**
   - `uee-runtime-quickjs`: Menjalankan ekstensi JS (`LNReader`, `Mangayomi`, `Sora`, dan plugin QuickJS) dengan memory limit & timeout.
   - `uee-runtime-wasm`: Menjalankan modul WASM (`Aidoku` `.aix`, plugin WASM) dengan fuel metering & memory limiter (`wasmtime`).
   - `uee-runtime-lua`: Menjalankan skrip Lua 5.4 (`Shosetsu`) dengan wrapper Jsoup/HTTP.
   - `uee-rule-engine`: Mengevaluasi rule CSS/JSoup/Regex (`Legado`) secara pure-Rust.
   - `uee-runtime-jvm`: Menjembatani ekstensi JVM (`Aniyomi`, `Kotatsu`) via protokol NDJSON UEE mandiri (`java` + bridge/parser JAR).
2. **Adapter Ekosistem (`adapters/*` & `crates/adapter-api`):**
   - Setiap ekosistem mengimplementasikan trait `EcosystemAdapter` (12 surface: deteksi repo, inspeksi paket, registrasi, lifecycle runtime, `invoke_source_method`, preferensi, diagnostik, dispose).
   - Output dinormalisasi ke kontrak `source.media` (`crates/cap-source`).
3. **Capability Broker & Keamanan (`crates/broker`, `crates/permissions`, `crates/network`, `crates/storage`):**
   - Semua panggilan I/O dari ekstensi melewati `CapabilityBroker` (`network.fetch`, `storage.local`, `auth.secureKeyring`, `theme.tokens`, `source.media`).
   - `uee-network` menegakkan anti-SSRF (blokir loopback/private IP kecuali opt-in eksplisit) dan cookie jar terisolasi per `plugin_id`.
   - `uee-storage` mengisolasi SQLite KV & direktori data per `plugin_id`.

---

## 2. Dua Mode Deployment

| Mode | Crate Utama | Jalur Komunikasi | Platform Target | Dukungan Fitur Saat Ini |
|---|---|---|---|---|
| **Mode 2A: Embedded Native (FFI)** | `crates/api-ffi` (`cdylib` / `staticlib`) | C ABI (`bindings/c/uee.h`) | Android (JNA), iOS/macOS (Swift), Flutter (`dart:ffi`), Desktop | **Penuh:** Native `.mpk` (`quickjs`, `wasm`, `theme`) + seluruh 8 `EcosystemAdapter` & manajemen paket melalui `uee_engine_invoke_rpc` (`adapter.*`, `package.*`). |
| **Mode 2B: Standalone Sidecar** | `crates/api-http` + `hosts/daemon` | HTTP REST + WebSocket (`/api/v1/*`) + Bearer Auth | Desktop (Tauri, Electron, Node/Bun), Web/Mobile lokal | **Penuh:** Native `.mpk` + seluruh 8 `EcosystemAdapter` (`/api/v1/sources/*`, `/api/v1/repositories/*`, `/api/v1/broker/invoke`, `/api/v1/ws`). |

> **Catatan Store Compliance (Mobile):** `crates/api-ffi/Cargo.toml` mengaktifkan fitur `store-compliant` secara default (tanpa dynamic binary download) untuk kepatuhan App Store / Play Store.

---

## 3. Cara Kerja Integrasi Universal (Pola 4 Langkah)

Aplikasi host di framework apa pun selalu mengikuti alur yang sama:

1. **Inisialisasi Engine / Koneksi:**
   - *Mode 2A (FFI):* Panggil `uee_engine_create(data_dir)` (verifikasi `uee_abi_version() == 0x00010000`).
   - *Mode 2B (Sidecar):* Jalankan `uee-daemon` lalu konek ke `http://127.0.0.1:<port>/api/v1/...` dengan header `Authorization: Bearer <token>`.
2. **Sinkronisasi Repo & Registrasi Sumber (Mode 2B):**
   - `POST /api/v1/repositories` / `/api/v1/repositories/:id/sync` atau langsung parse indeks repositori.
   - `GET /api/v1/sources` untuk melihat sumber yang tersedia.
3. **Eksekusi Operasi Media (`source.media`):**
   - Panggil operasi terstandar:
     - `GET /api/v1/sources/:id/popular?page=1`
     - `GET /api/v1/sources/:id/latest?page=1`
     - `POST /api/v1/sources/:id/search` (`{"query":"...","page":1}`)
     - `GET /api/v1/sources/:id/details/:mediaId`
     - `GET /api/v1/sources/:id/chapters/:mediaId`
     - `GET /api/v1/sources/:id/content/:chapterId`
   - Atau lewat JSON-RPC 2.0 di `POST /api/v1/broker/invoke` / WebSocket `/api/v1/ws`.
4. **Cleanup / Dispose:**
   - *Mode 2A:* Panggil `uee_engine_destroy(engine)` saat aplikasi ditutup.
   - *Mode 2B:* Hentikan proses daemon sidecar.

---

## 4. Panduan Penerapan per Framework

### A. Desktop / Backend JS (Electron, Tauri, Node.js, Bun)
- **Rekomendasi:** Gunakan **Mode 2B (Standalone Sidecar)** dengan `hosts/daemon` agar seluruh 8 adapter ekosistem tersedia.
- **Alur:**
  1. Spawn binary `uee-daemon` sebagai child process / Tauri sidecar dengan `--data-dir` dan token lokal.
  2. Gunakan `fetch` / WebSocket ke `http://127.0.0.1:<port>/api/v1/...` dengan header `Authorization: Bearer <token>`.
  3. Untuk plugin native, bisa juga memakai `@miyuna/uee-node` (`sdks/node/src/index.ts`) dengan mode `"ffi"` via N-API wrapper di atas `bindings/c/uee.h`.

### B. Flutter (Android, iOS, Windows, macOS, Linux)
- **Binding yang tersedia:** `bindings/dart/lib/uee_ffi.dart` + `sdks/flutter/lib/uee_flutter_bridge.dart`.
- **Alur (Mode 2A FFI):**
  1. Compile `uee-api-ffi` ke target platform (`libuee_api_ffi.so` / `.dylib` / `.dll` / `.a`).
  2. Inisialisasi `UeeFlutterBridge(mode: UeeTransportMode.ffi, libraryPath: ...)`, lalu panggil `await bridge.initialize(appDocDir)`.
  3. Panggil `bridge.invokeRpc(pluginId, ...)` / `bridge.getConfig(...)` / `bridge.health()`.
- **Alternatif Desktop (Mode 2B):** Di Windows/macOS/Linux, Flutter juga bisa menjalankan `uee-daemon` via `Process.start` untuk mengakses seluruh 8 adapter ekosistem lewat HTTP `/api/v1/*`.

### C. Android Native (Kotlin)
- **Binding yang tersedia:** `bindings/kotlin/UeeEngine.kt` (menggunakan JNA ke `uee_api_ffi`).
- **Alur:**
  1. Build `uee-api-ffi` untuk `aarch64-linux-android` & `x86_64-linux-android` (`cargo ndk`), sertakan `libuee_api_ffi.so` di `jniLibs/`.
  2. Panggil `UeeEngine.create(context.filesDir.absolutePath)` dan tutup dengan `.close()` (`AutoCloseable`).
  3. Panggil `engine.invokeRpc(pluginId, rpcJson)`.

### D. iOS & macOS Native (Swift)
- **Binding yang tersedia:** `bindings/swift/Package.swift` (`CUee` + `UeeEngine.swift`).
- **Alur:**
  1. Build `uee-api-ffi` sebagai `staticlib` (`libuee_api_ffi.a`) / XCFramework untuk `aarch64-apple-ios` dan `aarch64-apple-darwin`.
  2. Import modul `UeeEngine` via SwiftPM, inisialisasi `try UeeEngine(dataDir: appSupportDir.path)`.
  3. Panggil `try engine.invokeRpc(pluginId: ..., rpcJson: ...)` (`deinit` otomatis memanggil `uee_engine_destroy`).

### E. React Native & Cordova / Capacitor
- **SDK yang tersedia:** `sdks/react-native/src/index.ts` (`UeeReactNativeBridge`) dan `sdks/cordova/src/index.ts` (`UeeCordovaBridge`).
- **Alur:**
  - **Mobile (`native-module` / `cordova-exec`):** Bungkus `UeeEngine.kt` (Android) dan `UeeEngine.swift` (iOS) menjadi Native Module / Cordova Plugin bernama `UeeNativeModule` / `UeePlugin` yang mengekspos `initialize`, `health`, `getConfig`, `setConfig`, `invokeRpc`, `dispose`.
  - **Desktop / Sidecar (`http`):** Hubungkan ke `uee-daemon` via `/api/v1/*` dengan opsi `authToken` (`Authorization: Bearer <token>`).
