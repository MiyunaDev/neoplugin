# Universal Extension Engine
# Architecture Decision Records (ADR)

**Document Version:** 1.0.0  
**Project:** Universal Extension Engine (UEE)  
**Status:** Initial Architecture Decisions  
**Decision Scope:** Core Engine, Runtime, FFI, IPC, Extension Packaging

---

# ADR-001: Native Engine and Deployment Architecture

**Status:** Accepted

## Context

UEE harus dapat digunakan oleh aplikasi dengan teknologi berbeda, termasuk:

- Android Native.
- React Native.
- Apache Cordova.
- Electron.
- Flutter.
- Windows Desktop.
- Linux Desktop.
- macOS.
- iOS.

Setiap platform memiliki cara berbeda dalam mengintegrasikan native library dan menjalankan background process.

Membuat implementasi engine terpisah untuk setiap platform akan menyebabkan duplikasi logic, inkonsistensi perilaku, dan peningkatan biaya pemeliharaan.

## Decision

UEE menggunakan satu Rust Core Engine dengan dua deployment mode.

### 1. Embedded Mode

Engine dikompilasi sebagai native library dan dimuat oleh aplikasi host.

Target output:

| Platform | Artifact |
|---|---|
| Windows | DLL |
| Linux | SO |
| macOS | Dynamic Library / Static Library |
| Android | SO |
| iOS | Static Library / XCFramework |

Karakteristik:
- Tidak membutuhkan daemon eksternal.
- Engine berjalan dalam proses aplikasi host.
- Host bertanggung jawab terhadap lifecycle engine.
- Native API diakses melalui FFI.
- Runtime extension dikelola oleh core engine.

### 2. Standalone Mode

Engine dikompilasi menjadi executable.

Target output:

- Windows executable.
- Linux executable.
- macOS executable.

Standalone engine menyediakan:
- REST API.
- WebSocket.
- Local IPC.
- CLI management.
- Background execution.

### 3. Shared Core

Embedded dan Standalone wajib menggunakan implementasi core yang sama.

Tidak diperbolehkan membuat ulang business logic untuk masing-masing deployment mode.

## Architecture

```text
             Rust Core
                 |
       +---------+---------+
       |                   |
   Embedded            Standalone
       |                   |
   Native FFI         API Gateway
       |                   |
   Host App           Host Applications
```

## Consequences

Positive:
- Satu implementasi core.
- Mendukung berbagai framework.
- Tidak memerlukan service eksternal pada embedded mode.
- Mendukung penggunaan engine oleh banyak aplikasi pada standalone mode.

Negative:
- Lifecycle management lebih kompleks.
- Embedded dan standalone membutuhkan integration testing berbeda.
- Native library harus dibangun untuk setiap target architecture.

## Constraints

1. Core tidak boleh bergantung pada Flutter, React Native, Electron, atau Cordova.
2. UI tidak boleh ditempatkan dalam core crate.
3. Semua platform-specific behavior harus dipisahkan dalam adapter.
4. Embedded mode tidak boleh mengasumsikan tersedianya localhost server.
5. Standalone mode harus dapat berjalan tanpa UI.

---

# ADR-002: FFI and Cross-Platform Bindings

**Status:** Accepted

## Context

Rust Core perlu diakses oleh berbagai bahasa pemrograman.

Rust memiliki native interoperability melalui FFI, tetapi masing-masing bahasa memiliki mekanisme pemanggilan berbeda.

UEE harus menyediakan satu kontrak native yang stabil tanpa membuat implementasi core khusus untuk setiap framework.

## Decision

Menggunakan C ABI sebagai native interoperability baseline.

UniFFI digunakan sebagai binding generator untuk bahasa yang didukung.

Untuk Node.js digunakan N-API, sedangkan Dart dapat menggunakan Dart FFI.

### Binding Strategy

| Target | Integration |
|---|---|
| Kotlin | UniFFI / JNI |
| Swift | UniFFI / C ABI |
| React Native | Kotlin/Swift Native Module |
| Cordova | Kotlin/Swift Plugin |
| Electron | N-API atau Child Process |
| Node.js | N-API |
| Flutter | Dart FFI |
| C/C++ | C ABI |
| Browser | HTTP API / WASM client |

### Native API Design

Native interface harus menggunakan tipe data yang kompatibel dengan FFI.

Contoh konseptual:

```c
typedef struct UeeEngine UeeEngine;

typedef struct {
    int32_t code;
    char* message;
} UeeError;

UeeEngine* uee_engine_create(
    const char* config_json
);

int32_t uee_engine_initialize(
    UeeEngine* engine
);

char* uee_engine_execute(
    UeeEngine* engine,
    const char* request_json
);

void uee_string_free(char* value);

void uee_engine_destroy(
    UeeEngine* engine
);
```

API di atas merupakan ilustrasi kontrak, bukan ABI final.

### FFI Requirements

1. Semua pointer harus memiliki ownership rules yang jelas.
2. Setiap alokasi harus mempunyai mekanisme pelepasan.
3. Error tidak boleh menyebabkan panic melewati batas FFI.
4. Setiap operasi harus memiliki hasil yang dapat diidentifikasi.
5. Native calls harus mendukung lifecycle initialization dan shutdown.
6. ABI harus diberi versioning.
7. Operasi asynchronous tidak boleh memblokir UI thread.

### Async Execution

Operasi asynchronous menggunakan job-based execution.

Contoh:

```text
submit operation
       |
       v
return operation_id
       |
       v
background execution
       |
       v
event / result retrieval
```

Host dapat:
- Menunggu hasil.
- Menerima event.
- Membatalkan pekerjaan.
- Mengambil status pekerjaan.

### Binding Architecture

```text
              Rust Core
                  |
               C ABI
                  |
       +----------+----------+
       |          |          |
     UniFFI     N-API     Dart FFI
       |          |          |
    Kotlin      Node       Dart
    Swift
```

React Native dan Cordova menggunakan native module/plugin yang membungkus interface tersebut.

## Consequences

Positive:
- Kontrak native lebih stabil.
- Tidak perlu mengimplementasikan ulang core.
- Bisa menghasilkan SDK untuk banyak bahasa.

Negative:
- Binding membutuhkan pemeliharaan tambahan.
- Ownership dan memory management perlu diperhatikan.
- Tidak semua bahasa bisa langsung menggunakan UniFFI.

## Constraints

Jangan membuat satu binding generator sebagai solusi universal. Setiap bahasa harus menggunakan integration mechanism yang sesuai.

---

# ADR-003: Runtime Lifecycle and Isolation

**Status:** Accepted

## Context

UEE akan menjalankan extension dari berbagai runtime.

Runtime JavaScript, JVM, dan WASM memiliki karakteristik eksekusi dan kebutuhan resource berbeda.

Menjalankan semua extension secara langsung dalam proses utama berisiko menyebabkan:
- Memory leak.
- Runtime crash.
- Resource contention.
- Deadlock.
- Gangguan terhadap aplikasi host.
- Akses tidak terkontrol terhadap resource internal.

## Decision

Menggunakan Runtime Manager dengan adapter architecture dan lifecycle supervisor.

Setiap runtime mempunyai implementasi terpisah tetapi menggunakan kontrak internal yang seragam.

### Runtime Strategy

| Runtime | Execution Model |
|---|---|
| JavaScript | Embedded QuickJS |
| JVM | Isolated subprocess |
| WASM | Embedded Wasmtime |
| Native Extension | Isolated process by default |

### Why This Strategy?

JavaScript:

QuickJS relatif ringan dan dapat di-embed dalam Rust.

JVM:

JVM memiliki kebutuhan runtime dan class-loading tersendiri. Penggunaan subprocess memberikan isolasi lebih baik serta mempermudah pengelolaan dependency.

WASM:

Wasmtime menyediakan mekanisme resource limiting dan sandboxing.

Native:

Native extension tidak boleh dianggap aman hanya karena menggunakan format package internal.

## Extension Lifecycle

Setiap extension harus memiliki lifecycle state.

```text
UNINSTALLED
     |
     v
  INSTALLED
     |
     v
  REGISTERED
     |
     v
 INITIALIZING
     |
     v
   READY
     |
     v
  EXECUTING
     |
     v
   READY
     |
     v
  UNLOADING
     |
     v
  DISABLED
```

Additional states:

- FAILED.
- SUSPENDED.
- CRASHED.
- UPDATING.

State transition harus dikelola oleh Runtime Supervisor.

## Runtime Supervisor Responsibilities

- Initialize runtime.
- Load extension.
- Track execution.
- Manage resource allocation.
- Handle cancellation.
- Detect runtime failure.
- Recover failed runtime where possible.
- Unload extension.
- Release resources.

## Execution Model

Setiap extension mempunyai execution context sendiri.

Execution context mencakup:

- Extension ID.
- Runtime instance.
- Permission context.
- Storage namespace.
- Network configuration.
- Execution limits.
- Logging context.

Runtime dapat berbagi engine process, tetapi tidak boleh berbagi state extension secara sembarangan.

## Resource Management

Setiap runtime harus mendukung:

- Execution timeout.
- Memory limits where supported.
- Task cancellation.
- Maximum concurrent operations.
- Runtime shutdown.
- Resource cleanup.

Untuk runtime yang tidak dapat dibatasi secara aman di dalam proses, gunakan process isolation.

## Consequences

Positive:
- Runtime failure lebih mudah ditangani.
- Mendukung berbagai runtime.
- Resource management lebih terstruktur.
- Ekstensi tidak harus mengontrol lifecycle sendiri.

Negative:
- Runtime supervisor lebih kompleks.
- JVM subprocess memerlukan IPC.
- Runtime isolation dapat menambah overhead.

## Security Constraints

1. JavaScript tidak mendapatkan akses filesystem langsung.
2. Network hanya melalui host API yang diizinkan.
3. Storage harus terisolasi per extension.
4. Permission harus diverifikasi sebelum operasi.
5. Extension tidak boleh mengakses internal engine secara langsung.
6. Runtime failure tidak boleh menghentikan keseluruhan engine.

---

# ADR-004: Internal Communication and API Protocol

**Status:** Accepted

## Context

UEE memiliki beberapa komponen yang perlu berkomunikasi:

- Application SDK.
- Native bindings.
- Runtime adapters.
- Extension Manager.
- Repository Manager.
- Network Manager.
- Standalone API.

Komunikasi harus mendukung request-response dan asynchronous events.

Menggunakan HTTP untuk seluruh komunikasi internal akan menambah overhead yang tidak diperlukan dalam embedded mode.

## Decision

Menggunakan communication protocol berdasarkan deployment mode.

### 1. Internal Core Communication

Komunikasi antar-komponen internal menggunakan typed Rust interfaces.

Tidak semua komunikasi harus melalui JSON atau network.

Gunakan:
- Rust traits.
- Async interfaces.
- Tokio channels.
- Structured events.

### 2. Native Embedded Communication

Menggunakan FFI.

Data lintas bahasa menggunakan serialized JSON untuk operasi kompleks dan tipe native untuk operasi sederhana.

### 3. Standalone Communication

Menggunakan:
- HTTP REST untuk request-response.
- WebSocket untuk event streaming.
- Local IPC untuk komunikasi lokal jika diperlukan.

### 4. Protocol Format

JSON menjadi format komunikasi standar versi awal.

Protocol menggunakan versioning.

Contoh:

```json
{
  "protocolVersion": "1.0",
  "requestId": "req-001",
  "method": "source.search",
  "params": {
    "sourceId": "com.example.source",
    "query": "One Piece",
    "page": 1
  }
}
```

Response:

```json
{
  "protocolVersion": "1.0",
  "requestId": "req-001",
  "success": true,
  "result": []
}
```

### 5. Event Protocol

Event menggunakan struktur standar.

```json
{
  "eventId": "evt-001",
  "event": "extension.install.progress",
  "timestamp": "2026-11-28T00:00:00Z",
  "data": {
    "extensionId": "com.example.source",
    "progress": 50
  }
}
```

### 6. IPC Transport

Desktop:
- Unix Domain Socket pada Linux/macOS.
- Named Pipe pada Windows.
- Localhost HTTP sebagai alternatif.

Mobile:
- Embedded FFI sebagai pilihan utama.
- Platform channels untuk komunikasi native host.
- Tidak mengandalkan localhost server sebagai requirement.

## API Versioning

REST API:

`/api/v1/`

Native ABI:

`uee_abi_version()`

Extension API:

`apiVersion` dalam manifest.

Protocol version:

`protocolVersion` dalam setiap protocol envelope.

## Security Requirements

- Standalone API tidak boleh membuka akses tanpa autentikasi secara default.
- Local IPC harus memvalidasi client.
- Localhost API harus memiliki authentication token.
- CORS tidak boleh digunakan sebagai pengganti autentikasi.
- Remote API harus menggunakan TLS.
- Request harus memiliki batas ukuran dan timeout.

## Consequences

Positive:
- Embedded mode lebih efisien.
- Standalone mode mudah diintegrasikan.
- Event dapat dikirim secara asynchronous.
- API dapat digunakan oleh berbagai bahasa.

Negative:
- Harus memelihara beberapa transport adapter.
- Protocol compatibility perlu dijaga.
- IPC memerlukan platform-specific implementation.

---

# ADR-005: Extension Package and Compatibility Architecture

**Status:** Accepted

## Context

UEE harus mampu menjalankan extension native dan berpotensi mendukung extension dari ekosistem lain.

Mengadopsi seluruh format extension eksternal sebagai format internal akan membuat core terlalu bergantung pada implementasi pihak lain.

Sebaliknya, membuat format baru tanpa compatibility layer akan mengurangi interoperabilitas.

## Decision

Menggunakan dua lapisan:

1. Native Extension Format.
2. Compatibility Adapter.

### Native Extension Format

UEE menggunakan package internal berbasis ZIP.

Format:

```text
example.extpkg
│
├── manifest.json
├── metadata.json
├── icon.png
├── runtime/
│   └── source.js
└── resources/
```

### Manifest Requirements

Wajib:

- id.
- name.
- version.
- runtime.
- entrypoint.
- apiVersion.
- capabilities.

Opsional:

- description.
- author.
- icon.
- dependencies.
- supportedPlatforms.
- homepage.
- license.
- configurationSchema.

### Compatibility Architecture

Compatibility adapter harus berada di luar core logic.

```text
External Extension
        |
        v
Compatibility Adapter
        |
        v
UEE Extension Contract
        |
        v
Runtime Manager
        |
        v
Source API
```

### Target Compatibility

Initial targets:

1. Sora JavaScript extensions.
2. Aniyomi extensions.
3. CloudStream extensions.
4. Mangayomi extensions.
5. Legado extensions.
6. Kotatsu extensions.
7. Other ecosystems when feasible.

Compatibility tidak boleh dianggap otomatis.

Setiap adapter harus memiliki compatibility test suite.

### Compatibility Levels

Level 0 — Unsupported:

Package belum dapat dibaca.

Level 1 — Package Compatibility:

Manifest dan package dapat diidentifikasi.

Level 2 — Runtime Compatibility:

Extension dapat dieksekusi.

Level 3 — Host API Compatibility:

API yang diharapkan extension tersedia.

Level 4 — Functional Compatibility:

Fungsi utama extension bekerja.

Level 5 — Platform Compatibility:

Extension telah lulus pengujian pada platform target.

### Package Security

- Validate ZIP structure.
- Prevent path traversal.
- Validate manifest.
- Verify checksums.
- Support signatures.
- Track package source.
- Maintain version history.
- Support rollback.

### Licensing

Compatibility adapter harus diimplementasikan secara independen.

Penggunaan source code, dependencies, dan dokumentasi proyek eksternal harus mengikuti lisensi masing-masing.

## Consequences

Positive:
- Core tidak terikat pada format eksternal.
- Bisa mendukung extension native.
- Compatibility dapat dikembangkan secara bertahap.
- Format internal dapat dikontrol sendiri.

Negative:
- Perlu adapter khusus untuk setiap ekosistem.
- Compatibility testing cukup kompleks.
- Tidak semua extension dapat di-porting secara langsung.

---

# 6. Consolidated Architecture Decisions

| ID | Decision | Status |
|---|---|---|
| ADR-001 | Rust Core + Embedded/Standalone | Accepted |
| ADR-002 | C ABI + Language Bindings | Accepted |
| ADR-003 | Runtime Manager + Isolation | Accepted |
| ADR-004 | Typed Internal API + JSON Protocol | Accepted |
| ADR-005 | Native Package + Compatibility Adapters | Accepted |

# 7. Implementation Constraints

Semua implementasi harus mematuhi ketentuan berikut:

1. Tidak membuat core engine khusus per framework.
2. Tidak membuat duplikasi business logic antara embedded dan standalone.
3. Tidak mengikat Source API ke runtime tertentu.
4. Tidak menganggap seluruh extension JavaScript kompatibel dengan QuickJS.
5. Tidak menganggap seluruh extension JVM kompatibel hanya dengan menyediakan OpenJDK.
6. Tidak mengekspos internal Rust types langsung melalui FFI.
7. Tidak menggunakan HTTP sebagai satu-satunya mekanisme komunikasi.
8. Tidak memberikan permission global kepada extension secara default.
9. Tidak menempatkan compatibility adapter di dalam core.
10. Tidak mengimplementasikan seluruh runtime sekaligus sebelum JavaScript MVP selesai.

# 8. Future Architecture Decisions

ADR berikutnya perlu dibuat ketika kebutuhan implementasi sudah lebih jelas:

- ADR-006: Extension API Specification.
- ADR-007: Permission and Security Model.
- ADR-008: Repository Registry Specification.
- ADR-009: Extension Authentication and Cookie Management.
- ADR-010: Caching and Storage Strategy.
- ADR-011: Runtime Dependency Resolution.
- ADR-012: Logging, Monitoring, and Diagnostics.
- ADR-013: Cross-Platform Build and Release Pipeline.
- ADR-014: Extension Compatibility Testing Framework.

---

**End of Architecture Decision Records v1.0.0**