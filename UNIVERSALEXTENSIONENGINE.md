# Universal Extension Engine (UEE)
## Software Requirements Specification & Technical Architecture

**Document Version:** 1.0.0  
**Status:** Initial Specification  
**Project Type:** Cross-Platform Native Extension Engine  
**Primary Language:** Rust  
**Architecture:** Modular Core + Multi-Runtime + Multi-Platform Bindings

---

# 1. Project Overview

## 1.1. Introduction

Universal Extension Engine (UEE) adalah sebuah sistem pengelolaan dan eksekusi extension lintas platform yang dirancang untuk mengintegrasikan berbagai ekosistem extension ke dalam satu antarmuka pemrograman (API).

Sistem ini memungkinkan berbagai aplikasi berbasis framework dan bahasa pemrograman berbeda untuk menggunakan extension melalui satu engine yang sama.

UEE menggunakan Rust sebagai fondasi utama untuk menyediakan native engine yang dapat dikompilasi menjadi library maupun executable.

Engine harus dapat digunakan oleh:
- Android Native (Kotlin/Java).
- iOS Native (Swift).
- React Native.
- Apache Cordova.
- Ionic/Capacitor.
- Electron.
- Flutter.
- Aplikasi berbasis Node.js.
- Aplikasi desktop dan web yang memiliki akses ke bridge service.

## 1.2. Project Objectives

Tujuan utama proyek:

1. Membuat satu extension engine yang dapat digunakan berbagai aplikasi.
2. Menyediakan sistem runtime untuk menjalankan extension dengan teknologi berbeda.
3. Menyediakan API standar untuk mengakses berbagai sumber konten.
4. Mengurangi ketergantungan aplikasi terhadap implementasi extension tertentu.
5. Mendukung pengelolaan extension secara terpusat.
6. Menyediakan compatibility layer untuk ekosistem extension yang sudah ada.
7. Menyediakan sistem permission dan isolasi extension.
8. Mendukung deployment embedded dan standalone.
9. Memungkinkan penambahan runtime dan format extension baru tanpa mengubah core engine.

## 1.3. Design Principles

- Framework agnostic.
- Runtime agnostic.
- Platform independent.
- Modular architecture.
- API-first development.
- Security by default.
- Backward-compatible API.
- Independent implementation.
- Extensible architecture.

---

# 2. Scope

## 2.1. In Scope

UEE harus menyediakan:

- Extension lifecycle management.
- Extension repository management.
- Extension package management.
- Multiple runtime support.
- Unified source API.
- Unified media data models.
- Network management.
- Authentication and cookie management.
- Extension permission management.
- Local storage.
- Native platform bindings.
- HTTP and WebSocket API.
- CLI management tools.
- Extension compatibility adapters.
- Logging and diagnostics.

## 2.2. Out of Scope

Fitur berikut tidak menjadi prioritas pada tahap awal:

- Membuat aplikasi pembaca manga atau pemutar video.
- Menyediakan katalog konten sendiri.
- Menyediakan layanan hosting extension publik.
- Menyediakan akun pengguna cloud.
- Sinkronisasi extension melalui server pusat.
- Menjalankan seluruh ekosistem Android dalam emulator.
- Mengembangkan JVM atau JavaScript engine dari nol.

---

# 3. System Architecture

## 3.1. High-Level Architecture

Sistem menggunakan pendekatan modular dengan Rust sebagai core engine.

Struktur utama:

Application Layer  
↓  
Application SDK / Native Bindings  
↓  
Extension Engine API  
↓  
Core Engine  
↓  
Runtime Manager  
↓  
Runtime Adapters  
↓  
Extension Packages

## 3.2. Core Engine

Core Engine merupakan komponen utama yang bertanggung jawab atas:

- Extension lifecycle.
- Runtime orchestration.
- Extension registration.
- Source discovery.
- Permission enforcement.
- Data normalization.
- Network coordination.
- Storage management.
- Error handling.
- Event management.

Core Engine tidak boleh memiliki ketergantungan terhadap UI framework tertentu.

## 3.3. Deployment Architecture

Engine harus mendukung dua mode utama.

### A. Embedded Mode

Engine dikompilasi sebagai native library dan diintegrasikan langsung ke dalam aplikasi.

Karakteristik:
- Tidak memerlukan daemon eksternal.
- Mengikuti lifecycle aplikasi host.
- Menggunakan native FFI.
- Cocok untuk Android, iOS, dan aplikasi desktop.
- Mendukung pengelolaan resource secara langsung.

### B. Standalone Mode

Engine dijalankan sebagai executable atau background service.

Karakteristik:
- Menyediakan HTTP REST API.
- Menyediakan WebSocket API.
- Dapat digunakan beberapa aplikasi sekaligus.
- Memiliki konfigurasi dan lifecycle independen.
- Mendukung CLI management.

Kedua mode harus menggunakan core logic yang sama.

---

# 4. Technology Stack Requirements

| Component | Recommended Technology |
|---|---|
| Core Engine | Rust |
| Async Runtime | Tokio |
| HTTP Framework | Axum |
| HTTP Client | Reqwest |
| Serialization | Serde |
| Database | SQLite |
| Database Access | SQLx |
| JavaScript Runtime | QuickJS melalui rquickjs |
| JVM Runtime | OpenJDK |
| WASM Runtime | Wasmtime |
| Native Bindings | C ABI / UniFFI |
| IPC | JSON-RPC |
| WebSocket | Axum WebSocket |
| Logging | tracing |
| Package Archive | ZIP |
| CLI | clap |
| Configuration | TOML / JSON |

Technology selection dapat dievaluasi kembali berdasarkan compatibility testing dan performa.

## 4.1. Runtime Requirements

Runtime harus memiliki adapter interface yang seragam.

Setiap runtime adapter wajib mendukung:

- Runtime initialization.
- Extension loading.
- Extension invocation.
- Extension unloading.
- Resource cleanup.
- Error propagation.
- Execution cancellation.
- Runtime diagnostics.

Runtime awal:

1. JavaScript Runtime.
2. JVM Runtime.
3. WebAssembly Runtime.

JavaScript menjadi runtime pertama yang harus diimplementasikan.

JVM dan WASM dikembangkan pada fase lanjutan.

---

# 5. Extension System

## 5.1. Extension Package

UEE harus memiliki format package internal yang independen.

Format awal menggunakan ZIP dengan manifest terstruktur.

Contoh:

```text
example-extension.extpkg/
├── manifest.json
├── metadata.json
├── icon.png
├── runtime/
│   └── source.js
└── resources/
    └── config.json
```

## 5.2. Extension Manifest

Setiap extension wajib mempunyai manifest.

Contoh:

```json
{
  "id": "com.example.extension",
  "name": "Example Extension",
  "version": "1.0.0",
  "runtime": "javascript",
  "entrypoint": "runtime/source.js",
  "apiVersion": "1.0",
  "capabilities": [
    "network.http",
    "storage.local",
    "media.search",
    "media.details",
    "media.chapters"
  ]
}
```

Manifest harus mendukung:

- Unique extension ID.
- Name.
- Version.
- Description.
- Author.
- Runtime type.
- Entrypoint.
- API version.
- Required permissions.
- Dependencies.
- Platform compatibility.
- Package metadata.

## 5.3. Extension Lifecycle

Lifecycle minimum:

1. Discover.
2. Download.
3. Validate.
4. Verify integrity.
5. Install.
6. Register.
7. Initialize.
8. Execute.
9. Suspend.
10. Unload.
11. Update.
12. Uninstall.

Setiap tahap harus menghasilkan status dan error yang dapat diidentifikasi.

## 5.4. Extension Manager

Extension Manager wajib menyediakan:

- List installed extensions.
- Get extension details.
- Install extension.
- Uninstall extension.
- Enable extension.
- Disable extension.
- Update extension.
- Rollback extension version.
- Check extension compatibility.
- Retrieve extension logs.

---

# 6. Runtime Compatibility System

## 6.1. Runtime Adapter Interface

Semua runtime harus menggunakan kontrak internal yang konsisten.

Contoh konseptual:

```rust
#[async_trait::async_trait]
pub trait ExtensionRuntime: Send + Sync {
    async fn initialize(&self) -> Result<()>;

    async fn load(
        &self,
        package: ExtensionPackage,
    ) -> Result<LoadedExtension>;

    async fn invoke(
        &self,
        extension_id: &str,
        method: ExtensionMethod,
        args: serde_json::Value,
    ) -> Result<serde_json::Value>;

    async fn unload(
        &self,
        extension_id: &str,
    ) -> Result<()>;
}
```

Implementasi aktual harus mempertimbangkan concurrency, cancellation, resource ownership, dan runtime-specific execution constraints.

## 6.2. JavaScript Runtime

JavaScript Runtime merupakan prioritas pertama.

Requirements:

- Execute JavaScript extension.
- Module loading.
- HTTP API integration.
- Cookie management.
- Local storage.
- Extension-specific configuration.
- Promise support.
- Async execution.
- Host API injection.
- Execution timeout.
- Resource limits.

Runtime harus menyediakan compatibility API agar extension dapat menggunakan fungsi host yang diperlukan.

JavaScript compatibility tidak boleh diasumsikan hanya berdasarkan keberhasilan mengeksekusi file JavaScript.

## 6.3. JVM Runtime

JVM Runtime dikembangkan untuk mendukung extension berbasis Java/Kotlin.

Requirements:

- JVM lifecycle management.
- Java class loading.
- Dependency management.
- Extension invocation.
- Native communication.
- Error handling.
- Process isolation where applicable.

JVM adapter harus mampu menyediakan API compatibility yang diperlukan oleh ekosistem target.

Jangan menganggap menjalankan JVM secara otomatis menjamin kompatibilitas extension Android.

## 6.4. WebAssembly Runtime

WASM Runtime menjadi runtime tambahan.

Requirements:

- Execute WASM modules.
- Resource limits.
- Memory restrictions.
- Host function imports.
- Network capability integration.
- Extension sandboxing.

WASM tidak menggantikan JavaScript atau JVM runtime.

---

# 7. Unified Source API

## 7.1. Objective

Semua extension harus dapat diakses menggunakan satu API standar tanpa memperhatikan runtime internalnya.

## 7.2. Core Source Methods

API minimum:

```typescript
interface Source {
  getMetadata(): Promise<SourceMetadata>;

  search(
    query: string,
    page: number,
    filters?: Filter[]
  ): Promise<Media[]>;

  getPopular(page: number): Promise<Media[]>;

  getLatest(page: number): Promise<Media[]>;

  getDetails(id: string): Promise<MediaDetail>;

  getChapters(id: string): Promise<Chapter[]>;

  getContent(id: string): Promise<Content>;
}
```

## 7.3. Media Types

Sistem minimal mendukung:

- Manga.
- Comic.
- Anime.
- Novel.
- Movie.
- TV Series.
- Video.
- Generic Media.

## 7.4. Content Types

Content harus mendukung struktur berbeda.

```typescript
type Content =
  | {
      type: "pages";
      pages: Page[];
    }
  | {
      type: "video";
      streams: VideoStream[];
      subtitles?: Subtitle[];
    }
  | {
      type: "text";
      content: string;
    }
  | {
      type: "html";
      content: string;
    };
```

Model harus dapat dikembangkan tanpa merusak kompatibilitas API sebelumnya.

## 7.5. Source Capabilities

Setiap source harus dapat menginformasikan kemampuannya.

Contoh:

- Search.
- Popular.
- Latest.
- Filters.
- Chapters.
- Pages.
- Video streams.
- Subtitles.
- Authentication.
- Pagination.

Aplikasi host tidak boleh mengasumsikan seluruh source mempunyai fitur yang sama.

---

# 8. Network Management

Network Manager bertanggung jawab terhadap seluruh komunikasi jaringan extension.

Requirements:

- HTTP GET, POST, PUT, PATCH, DELETE.
- Custom request headers.
- Cookie management.
- Redirect handling.
- Proxy configuration.
- Timeout configuration.
- Retry policy.
- TLS verification.
- Request cancellation.
- Response handling.
- Download management.
- Cloudflare challenge integration where legally and technically supported.

Setiap extension harus memiliki network configuration dan cookie storage sendiri secara default.

Network API harus dapat digunakan oleh semua runtime.

---

# 9. Storage and Data Management

## 9.1. Database

SQLite menjadi database default untuk:

- Installed extensions.
- Extension metadata.
- Repository information.
- Extension configuration.
- Permissions.
- Runtime state.
- Cache metadata.

## 9.2. Extension Storage

Setiap extension memiliki namespace penyimpanan terpisah.

Contoh:

```text
data/
├── database/
├── extensions/
│   ├── com.example.extension/
│   │   ├── config/
│   │   ├── storage/
│   │   ├── cookies/
│   │   └── cache/
│   └── com.example.other/
└── repositories/
```

Extension tidak boleh mengakses direktori extension lain tanpa izin eksplisit.

---

# 10. Security and Permissions

Security merupakan requirement wajib, bukan fitur tambahan.

## 10.1. Permission System

Permission minimum:

- network.http
- storage.local
- media.search
- media.details
- media.download
- authentication
- filesystem.read
- filesystem.write

Permission harus dapat diberikan atau ditolak oleh host application.

## 10.2. Runtime Isolation

Requirements:

- Extension tidak mendapatkan akses filesystem global secara otomatis.
- Extension tidak mendapatkan akses database internal engine secara langsung.
- Extension hanya dapat menggunakan host API yang diizinkan.
- Setiap runtime memiliki resource limits.
- Extension execution harus dapat dibatalkan.
- Extension failure tidak boleh menyebabkan engine crash.
- JVM extension yang tidak terpercaya sebaiknya berjalan dalam proses terisolasi.

Embedded JavaScript sandbox tidak boleh dianggap sebagai batas keamanan OS yang sempurna.

## 10.3. Package Security

- Verify package integrity.
- Validate manifest.
- Detect malformed packages.
- Prevent path traversal.
- Support package signatures.
- Support trusted repository configuration.
- Record package provenance.

---

# 11. Repository and Package Manager

Repository Manager harus mendukung:

- Multiple repositories.
- Repository metadata.
- Extension discovery.
- Search.
- Version checking.
- Package downloading.
- Dependency resolution.
- Repository priority.
- Repository enable/disable.

Package Manager harus mendukung:

- Install.
- Update.
- Uninstall.
- Rollback.
- Version pinning.
- Integrity verification.

Repository format internal harus didokumentasikan secara publik agar dapat digunakan oleh tooling eksternal.

---

# 12. Application Integration

## 12.1. Integration Interfaces

UEE harus menyediakan tiga jenis integration interface.

### A. Native FFI

Untuk aplikasi native.

Target:
- Kotlin.
- Swift.
- C/C++.
- Dart.

### B. HTTP and WebSocket API

Untuk aplikasi yang membutuhkan komunikasi melalui service.

Target:
- Electron.
- Node.js.
- Web frontend.
- Cordova.
- React Native.
- Ionic.

### C. Framework SDK

SDK harus membungkus native API atau HTTP API.

Target SDK:
- TypeScript.
- JavaScript.
- Kotlin.
- Swift.
- Dart.

## 12.2. SDK Requirements

SDK harus menyediakan:

- Engine initialization.
- Source discovery.
- Extension management.
- Source invocation.
- Event subscription.
- Error handling.
- Type definitions.
- Cancellation.
- Configuration management.

Contoh:

```typescript
const bridge = new ExtensionBridge({
  mode: "embedded"
});

await bridge.initialize();

const sources = await bridge.sources.list();

const result = await bridge.sources.search({
  sourceId: "com.example.extension",
  query: "One Piece",
  page: 1
});
```

API yang sama harus dapat digunakan dalam standalone mode melalui konfigurasi endpoint.

---

# 13. Platform Requirements

## 13.1. Windows

- Native DLL support.
- Standalone executable.
- Background service capability.
- Electron integration.
- Native application integration.

## 13.2. Linux

- Native shared library.
- Standalone executable.
- Background daemon capability.
- Electron integration.
- Desktop application integration.

## 13.3. macOS

- Native dynamic/static library.
- Electron integration.
- Swift integration.
- Application lifecycle management.

## 13.4. Android

- Native shared library (.so).
- Kotlin/Java integration.
- JNI or UniFFI bindings.
- React Native Native Module.
- Cordova Plugin.
- Flutter integration.
- Lifecycle-aware execution.
- Persistent storage.
- Background execution where permitted by Android.

## 13.5. iOS

- Static/dynamic library integration.
- Swift bindings.
- Application lifecycle support.
- Resource management.

JVM runtime compatibility is not mandatory for the initial iOS implementation.

## 13.6. Browser

Browser support is limited to API clients.

Direct native engine execution is not required.

Browser applications may communicate with:
- Remote standalone engine.
- Locally installed desktop host through an authenticated API.
- Compatible WebAssembly runtime where applicable.

---

# 14. API Gateway

Standalone mode must provide:

## REST API

Initial endpoints:

```text
GET    /api/v1/health

GET    /api/v1/extensions
POST   /api/v1/extensions/install
DELETE /api/v1/extensions/{id}
POST   /api/v1/extensions/{id}/enable
POST   /api/v1/extensions/{id}/disable

GET    /api/v1/sources
GET    /api/v1/sources/{id}

POST   /api/v1/sources/{id}/search
GET    /api/v1/sources/{id}/popular
GET    /api/v1/sources/{id}/latest
GET    /api/v1/sources/{id}/details/{mediaId}
GET    /api/v1/sources/{id}/chapters/{mediaId}
GET    /api/v1/sources/{id}/content/{chapterId}
```

## WebSocket

WebSocket digunakan untuk:

- Runtime status.
- Extension installation progress.
- Download progress.
- Execution events.
- Logs.
- Cancellation notifications.

API versioning wajib diterapkan menggunakan `/api/v1`.

---

# 15. CLI Requirements

UEE harus memiliki CLI untuk mengelola engine tanpa membutuhkan UI.

Contoh command:

```bash
uee init

uee start

uee stop

uee status

uee extension list

uee extension install <package>

uee extension remove <id>

uee extension update <id>

uee repository add <url>

uee repository list

uee logs
```

CLI harus mendukung konfigurasi direktori data, endpoint, dan runtime.

---

# 16. Non-Functional Requirements

## Performance

- Low memory overhead.
- Efficient asynchronous execution.
- Avoid unnecessary runtime initialization.
- Support concurrent extension operations.
- Efficient caching.
- Support resource cleanup.

Target performa numerik akan ditetapkan setelah benchmark MVP.

## Reliability

- Graceful error handling.
- Extension crash isolation.
- Recoverable installation failures.
- Persistent extension state.
- Database consistency.
- Runtime lifecycle management.

## Maintainability

- Modular Rust workspace.
- Clear crate boundaries.
- Documented public APIs.
- Automated testing.
- Consistent error types.
- Semantic versioning.

## Portability

- Cross-compilation support.
- Platform-specific adapters.
- Shared core logic.
- No unnecessary UI framework dependencies in core.

---

# 17. Project Structure

Recommended Rust workspace:

```text
universal-extension-engine/
│
├── Cargo.toml
│
├── crates/
│   ├── core/
│   ├── extension-manager/
│   ├── repository-manager/
│   ├── package-manager/
│   ├── runtime-manager/
│   │
│   ├── runtime-javascript/
│   ├── runtime-jvm/
│   ├── runtime-wasm/
│   │
│   ├── source-api/
│   ├── media-model/
│   ├── network/
│   ├── storage/
│   ├── permissions/
│   │
│   ├── api-http/
│   ├── api-ipc/
│   └── api-ffi/
│
├── hosts/
│   ├── desktop-daemon/
│   ├── android/
│   └── cli/
│
├── bindings/
│   ├── kotlin/
│   ├── swift/
│   ├── node/
│   └── dart/
│
├── sdk/
│   ├── javascript/
│   ├── typescript/
│   ├── react-native/
│   ├── cordova/
│   └── flutter/
│
├── examples/
│   ├── electron/
│   ├── react-native/
│   ├── cordova/
│   └── flutter/
│
├── docs/
│   ├── architecture/
│   ├── api/
│   ├── runtime/
│   └── compatibility/
│
└── tests/
    ├── integration/
    ├── compatibility/
    └── performance/
```

This is a target structure. Components should be introduced incrementally rather than generated as empty crates at project initialization.

---

# 18. Development Roadmap

## Phase 1 — Foundation

- Rust workspace.
- Core engine.
- Media models.
- Source API.
- Extension lifecycle.
- SQLite storage.
- Permission model.

Deliverable: Core engine prototype.

## Phase 2 — JavaScript Runtime

- QuickJS integration.
- Extension loader.
- Host API.
- HTTP integration.
- Storage integration.
- Sample extension.

Deliverable: Working JavaScript extension engine.

## Phase 3 — Standalone Engine

- Axum API.
- WebSocket events.
- CLI.
- Repository manager.
- Package manager.

Deliverable: Standalone engine accessible through HTTP.

## Phase 4 — Native Integration

- C ABI / UniFFI.
- Android native integration.
- Electron integration.
- Cordova plugin.
- React Native SDK.
- Flutter SDK.

Deliverable: One engine usable by multiple application frameworks.

## Phase 5 — Runtime Expansion

- JVM adapter.
- WASM adapter.
- Runtime compatibility testing.

Deliverable: Multi-runtime engine.

## Phase 6 — Ecosystem Compatibility

- JavaScript ecosystem adapters.
- Aniyomi compatibility adapter.
- CloudStream compatibility adapter.
- Other ecosystem adapters.

Deliverable: Legacy extension compatibility.

---

# 19. Testing Requirements

Testing must cover:

- Core engine unit tests.
- Runtime adapter tests.
- Extension lifecycle tests.
- Package validation tests.
- Permission enforcement tests.
- Network tests.
- API integration tests.
- Native binding tests.
- Platform compatibility tests.
- Extension crash recovery tests.

Each runtime must have a set of reference extensions for compatibility testing.

Testing must distinguish:
1. Runtime can execute the code.
2. Runtime can provide the expected host APIs.
3. Extension can successfully perform its intended operations.

These are separate compatibility levels.

---

# 20. Initial MVP Acceptance Criteria

The MVP is considered successful when:

1. Rust core can initialize independently.
2. JavaScript extensions can be loaded and executed.
3. Extensions can expose standardized source methods.
4. Extension installation and removal work.
5. Extension data is isolated by namespace.
6. Permission checks are enforced.
7. HTTP requests can be performed through the host network API.
8. Source results are normalized into common media models.
9. Standalone mode exposes a working REST API.
10. At least one external JavaScript application can consume the API.
11. Engine errors do not terminate the host application.
12. Documentation explains how to create and integrate an extension.

Android native integration is the next major acceptance milestone after the standalone MVP.

---

# 21. Compatibility and Licensing Policy

UEE must maintain an independent implementation.

The project may study publicly documented behavior, API contracts, package formats, and interoperability requirements of existing extension ecosystems.

Requirements:

- Do not copy proprietary implementation code.
- Respect the license of every reused dependency.
- Maintain attribution where required.
- Audit GPL and other copyleft dependencies before distribution.
- Separate compatibility adapters from the core implementation.
- Document supported compatibility levels.
- Do not promise full compatibility without automated tests.

Compatibility with an ecosystem must be evaluated independently for its package format, runtime, host API, and platform requirements.

---

# 22. Final Architectural Decisions

The following decisions are established for the initial project direction:

| Decision | Selected approach |
|---|---|
| Primary language | Rust |
| Main architecture | Modular native engine |
| Execution modes | Embedded + Standalone |
| First runtime | JavaScript |
| JVM support | Later phase |
| WASM support | Later phase |
| API communication | REST + WebSocket |
| Native communication | FFI |
| Data format | JSON / Serde |
| Internal database | SQLite |
| Package format | ZIP |
| Primary integration | SDK + Native Bindings |
| Compatibility strategy | Independent implementation + adapters |

**Core architectural principle:**

One engine, multiple runtimes, multiple deployment modes, and multiple application integrations.

The engine must remain independent of every application framework. Framework-specific code should exist only in bindings, SDKs, and platform hosts.

---

**End of Document**