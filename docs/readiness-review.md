# Readiness Review: Universal Extension Engine (UEE)

Dokumen ini merangkum status kesiapan (*readiness review*) penerapan UEE sebagai mesin ekstensi universal lintas framework dan lintas platform. Untuk panduan arsitektur dan cara integrasi per framework, lihat [integration-guide.md](./integration-guide.md).

---

## Ringkasan Sistem yang Dievaluasi

- **Mode 2B (Standalone Sidecar):** `crates/api-http` + `hosts/daemon` (REST `/api/v1/*`, WebSocket `/api/v1/ws`, Bearer Auth, `AdapterRegistry` dengan 8 `EcosystemAdapter`).
- **Mode 2A (Embedded Native FFI):** `crates/api-ffi` + `bindings/c/uee.h` (`dart`, `kotlin`, `swift`) + `sdks/*` (`node`, `flutter`, `react-native`, `cordova`), termasuk `AdapterRegistry` (8 adapter) & operasi `package.*` / `adapter.*` via `uee_engine_invoke_rpc`.
- **Ekosistem Adapter (`adapters/*`):** `aidoku`, `aniyomi`, `kotatsu`, `legado`, `lnreader`, `mangayomi`, `shosetsu`, `sora`.

---

## Status Temuan (Resolved)

1. **Path HTTP & Bearer Auth SDK JS/Mobile (`sdks/node`, `sdks/react-native`, `sdks/cordova`) — Selesai:**
   - Semua SDK HTTP kini memakai prefiks `/api/v1` (`/api/v1/health`, `GET/PUT /api/v1/config`, `POST /api/v1/broker/invoke`) dan mendukung opsi `authToken` (`Authorization: Bearer <token>`).
2. **`AdapterRegistry` & Siklus `.mpk` di `api-ffi` — Selesai:**
   - `ExtensionEngine::init` mendaftarkan seluruh 8 `EcosystemAdapter` ke `AdapterRegistry` dan mengekspos `package.install` / `uninstall` / `enable` / `disable` serta `adapter.list` / `parseRepository` / `registerSource` / `initializeRuntime` / `invokeSource` via `uee_engine_invoke_rpc`.
3. **Host Imports Aidoku & Memori QuickJS — Selesai:**
   - `AidokuWasmHost` dilengkapi host imports `net::send`, `net::data_len`, `net::get_data`, `net::json`, `net::html`, `html::select`, `html::attr`, `json::parse`, dan primitif `std::*`.
   - `QuickJsRuntime` menggunakan `DEFAULT_MEMORY_LIMIT_BYTES = 128 MiB` dengan teardown GC deterministik (`set_interrupt_handler(None)` + `set_memory_limit(usize::MAX)` + `drop(ctx)` + `rt.run_gc()`).
4. **Kemandirian dari `DartotsuExtensionBridge` (`crates/runtime-jvm`, `adapters/aniyomi`, `adapters/kotatsu`) — Selesai:**
   - Seluruh ketergantungan protokol `Server.kt` / `desktopCore-all.jar` / `com.aayush262.dartotsu_extension_bridge.Main` telah dihapus dan diganti dengan protokol NDJSON UEE mandiri (`find_jvm_bridge_jar`, `translate_jvm_op`, `normalize_jvm_response`).

---

## Status Pengujian Terverifikasi

- **Suite Workspace (`cargo test --workspace --no-fail-fast`):** **Lulus penuh** (exit code `0`) di seluruh 33 member workspace.
- **Node/Bun SDK (`cd sdks/node && bun test`):** **Lulus penuh** (6 pass, 0 fail).
- **Build Otomatis:** Dikonfigurasi melalui GitHub Actions di [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) dan [`.github/workflows/release.yml`](../.github/workflows/release.yml).
