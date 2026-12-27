# ADR-011 — Runtime Dependency Resolution

**Project:** Universal Extension Engine (UEE)  
**Document Type:** Architecture Decision Record  
**ADR Number:** 011  
**Version:** 1.0.0  
**Status:** Proposed  
**Date:** 2026-11-28  
**Depends on:** ADR-001, ADR-003, ADR-005, ADR-006, ADR-007, ADR-008, ADR-010

---

## 1. Context

Universal Extension Engine mendukung berbagai runtime dan jenis extension. Setiap runtime dapat memiliki mekanisme dependency yang berbeda.

Contoh:

- JavaScript extension membutuhkan module atau package tertentu.
- WebAssembly extension membutuhkan WASM module dan kemungkinan WASI interface.
- JVM extension membutuhkan Java runtime dan library JAR.
- Native extension membutuhkan shared library atau binary dependency.
- Extension tertentu membutuhkan host API dengan versi minimum tertentu.

Jika seluruh dependency dipasang secara global, beberapa masalah dapat muncul:

1. Dua extension membutuhkan versi library yang berbeda.
2. Update dependency dapat merusak extension lain.
3. Dependency tidak tersedia pada platform tertentu.
4. Runtime tidak kompatibel dengan versi extension.
5. Extension dapat mencoba mengunduh dan mengeksekusi dependency yang tidak diverifikasi.
6. Dependency dapat memperbesar ukuran instalasi secara signifikan.
7. Tidak semua runtime memiliki dependency resolver yang sama.

UEE membutuhkan sistem dependency management yang independen dari runtime, tetapi tetap mampu menggunakan package manager khusus ketika diperlukan.

## 2. Decision Summary

UEE akan menggunakan **Runtime Dependency Resolution System** yang dikelola oleh Rust Core.

Keputusan utama:

- Dependency dideklarasikan dalam manifest extension.
- Dependency resolution dilakukan sebelum extension diaktifkan.
- Setiap extension memiliki dependency scope sendiri secara default.
- Runtime yang sama dapat digunakan bersama selama kompatibel.
- Dependency library tidak otomatis dibagikan antar-extension.
- Runtime version dan extension API version dikelola secara terpisah.
- Dependency harus memiliki versi atau constraint yang dapat diverifikasi.
- Dependency tidak boleh diunduh atau dieksekusi tanpa validasi.
- Dependency installation menggunakan transactional process.
- Runtime dependency resolution harus mendukung offline mode.
- Native dependency dan dependency berisiko tinggi memerlukan isolation tambahan.

---

## 3. Dependency Classification

UEE membedakan dependency berdasarkan fungsi dan tempat eksekusinya.

### 3.1. Runtime Dependency

Dependency yang diperlukan untuk menjalankan extension.

Contoh:

| Runtime | Dependency |
|---|---|
| JavaScript | QuickJS engine |
| WebAssembly | Wasmtime engine |
| JVM | OpenJDK runtime |
| Native | Compatible native execution environment |

Runtime dependency dikelola oleh Runtime Manager dan bukan oleh extension secara bebas.

### 3.2. Library Dependency

Library atau package yang digunakan extension ketika berjalan.

Contoh:

- JavaScript module.
- JAR library.
- WASM module.
- Native shared library.
- Data package.

Library dependency memiliki version constraint dan ownership yang jelas.

### 3.3. Host API Dependency

Dependency terhadap kemampuan yang disediakan oleh UEE.

Contoh:

- HTTP Host Service.
- Cookie Manager.
- Storage API.
- Authentication API.
- Logger.
- Configuration Provider.

Host API dependency tidak diunduh sebagai package biasa. UEE menyediakan kemampuan tersebut melalui Extension API.

### 3.4. Platform Dependency

Dependency yang hanya tersedia pada platform tertentu.

Contoh:

- Windows DLL.
- Linux `.so`.
- macOS `.dylib`.
- Android `.so`.
- iOS framework.

Platform dependency harus memiliki target architecture dan operating system yang jelas.

### 3.5. Tooling Dependency

Dependency yang diperlukan saat proses development atau build, bukan saat runtime.

Contoh:

- TypeScript compiler.
- Build tools.
- Code generators.
- Packaging tools.
- Test framework.

Tooling dependency tidak harus disertakan dalam package produksi.

### 3.6. Optional Dependency

Dependency yang tidak wajib untuk fungsi dasar extension.

Contoh:

- Optional image processing library.
- Optional subtitle parser.
- Optional compression module.

Extension harus mampu menangani kondisi ketika optional dependency tidak tersedia.

---

## 4. Dependency Manifest Specification

Manifest extension dari ADR-005 dan ADR-006 diperluas dengan bagian `dependencies`.

### 4.1. Manifest Example

```json
{
  "id": "com.example.extension",
  "name": "Example Extension",
  "version": "1.0.0",
  "apiVersion": "^1.0.0",
  "runtime": {
    "type": "javascript",
    "version": ">=1.0.0"
  },
  "entrypoint": "runtime/source.js",
  "dependencies": {
    "host": {
      "uee.extension-api": "^1.0.0"
    },
    "runtime": {
      "quickjs": ">=2024.0.0"
    },
    "libraries": {
      "example-parser": "^2.1.0"
    },
    "optional": {
      "image-processor": "^1.0.0"
    }
  }
}
```

Contoh tersebut bersifat konseptual. Nama runtime dan host capability harus menggunakan identifier resmi yang terdaftar dalam UEE.

### 4.2. Dependency Fields

Setiap dependency dapat memiliki:

| Field | Description |
|---|---|
| `name` | Dependency identifier |
| `version` | Version constraint |
| `source` | Registry atau package source |
| `integrity` | Expected content hash |
| `optional` | Whether dependency is optional |
| `runtime` | Runtime compatibility |
| `platforms` | Supported target platforms |
| `features` | Optional dependency features |
| `license` | Declared license information |

### 4.3. Version Constraints

UEE menggunakan Semantic Versioning sebagai format standar apabila dependency mengikuti SemVer.

Contoh:

| Constraint | Meaning |
|---|---|
| `1.2.3` | Exact version |
| `^1.2.3` | Compatible major version |
| `~1.2.3` | Compatible patch updates |
| `>=1.2.0` | Minimum version |
| `1.2.x` | Compatible minor line |
| `*` | Any version, discouraged |

Dependency yang tidak menggunakan SemVer harus menyatakan version scheme secara eksplisit.

---

## 5. Dependency Resolution Architecture

### 5.1. Core Components

UEE menyediakan komponen berikut:

1. **Dependency Manifest Parser**
   - Membaca dependency declaration.
2. **Dependency Resolver**
   - Menentukan versi dependency yang memenuhi constraint.
3. **Runtime Compatibility Checker**
   - Memastikan runtime dan dependency dapat digunakan.
4. **Package Downloader**
   - Mengunduh dependency dari sumber yang diizinkan.
5. **Integrity Validator**
   - Memeriksa hash, signature, dan provenance.
6. **Dependency Installer**
   - Memasang dependency ke environment yang sesuai.
7. **Dependency Registry**
   - Mengelola metadata dependency.
8. **Dependency Graph Manager**
   - Menyimpan hubungan dependency.
9. **Environment Manager**
   - Mengelola dependency scope dan runtime environment.
10. **Dependency Garbage Collector**
    - Membersihkan dependency yang tidak lagi digunakan.

### 5.2. Logical Architecture

```text
Extension Manifest
        |
        v
Manifest Parser
        |
        v
Dependency Resolver
        |
        +---------------------+
        |                     |
        v                     v
Runtime Compatibility   Dependency Registry
        |                     |
        +----------+----------+
                   |
                   v
             Dependency Graph
                   |
                   v
             Package Downloader
                   |
                   v
             Integrity Validator
                   |
                   v
             Dependency Installer
                   |
                   v
             Environment Manager
                   |
                   v
             Runtime Manager
```

### 5.3. Resolution Lifecycle

```text
DECLARED
    |
    v
RESOLVING
    |
    v
RESOLVED
    |
    v
DOWNLOADING
    |
    v
VERIFYING
    |
    v
INSTALLING
    |
    v
READY
```

Additional states:

- `FAILED`
- `INCOMPATIBLE`
- `MISSING`
- `CANCELLED`
- `BLOCKED`
- `UPDATE_AVAILABLE`

---

## 6. Dependency Scope and Isolation

### 6.1. Extension-Scoped Dependency

Default dependency scope adalah per-extension.

Contoh:

```text
extensions/
├── extension-a/
│   └── dependencies/
│       └── parser@1.0.0/
│
└── extension-b/
    └── dependencies/
        └── parser@2.0.0/
```

Kedua extension dapat menggunakan dependency dengan nama yang sama tetapi versi berbeda.

Dependency satu extension tidak boleh mengganti dependency extension lainnya.

### 6.2. Runtime-Scoped Dependency

Beberapa dependency dapat dikelola pada tingkat runtime.

Contoh:

- QuickJS engine.
- Wasmtime engine.
- JVM installation.

Runtime yang sama dapat digunakan bersama apabila:

- Versinya kompatibel.
- Tidak memiliki konfigurasi yang saling bertentangan.
- Tidak membuka akses ke state extension lain.
- Isolation boundary tetap terjaga.

### 6.3. Shared Dependency

UEE dapat menyediakan shared dependency cache untuk menghindari download berulang.

Namun, shared cache bukan shared execution environment.

Aturan:

- Dependency harus immutable setelah diverifikasi.
- Dependency harus diidentifikasi berdasarkan versi dan integrity hash.
- Setiap extension tetap memiliki dependency reference sendiri.
- Runtime tidak boleh mengubah shared dependency.
- Dependency yang berbeda hash tidak boleh dianggap identik hanya karena nama dan versinya sama.

### 6.4. Dependency Isolation

Setiap extension memiliki environment resolution sendiri.

Contoh:

```text
UEE
├── Runtime Environments
│   ├── JavaScript
│   ├── WebAssembly
│   └── JVM
│
├── Extensions
│   ├── Extension A
│   │   └── Dependencies
│   ├── Extension B
│   │   └── Dependencies
│   └── Extension C
│       └── Dependencies
│
└── Shared Artifact Cache
```

Shared Artifact Cache hanya menyimpan artefak immutable. Hak akses dan dependency resolution tetap dikelola per-extension.

---

## 7. Runtime Compatibility Management

### 7.1. Runtime Version

Runtime version harus dipisahkan dari:

- Extension version.
- Extension API version.
- Host engine version.
- Library dependency version.

Contoh:

```json
{
  "runtime": {
    "type": "javascript",
    "version": "1.0.0",
    "engineConstraint": ">=1.0.0",
    "features": [
      "async",
      "modules",
      "abort-controller"
    ]
  }
}
```

### 7.2. Runtime Compatibility Matrix

UEE harus memiliki compatibility matrix.

| Runtime | Extension Format | Platform |
|---|---|---|
| QuickJS | JavaScript package | Desktop, Android, iOS, Server |
| Wasmtime | WASM package | Desktop, Server; mobile subject to target support |
| JVM | JAR package | Desktop, Server, Android adapter where supported |
| Native | Platform-specific package | Matching OS and architecture |

Tabel ini merupakan target arsitektur, bukan jaminan seluruh kombinasi telah tersedia pada MVP.

### 7.3. Runtime Feature Detection

Extension tidak boleh mengasumsikan seluruh fitur runtime tersedia.

UEE menyediakan capability discovery.

Contoh:

```typescript
const capabilities = await host.runtime.getCapabilities();

if (capabilities.includes("streaming-response")) {
  // Use streaming implementation
}
```

Capability discovery harus mengembalikan fitur yang benar-benar tersedia, bukan sekadar fitur yang diklaim oleh manifest.

### 7.4. Runtime Upgrade Policy

Runtime upgrade harus mempertimbangkan extension yang bergantung padanya.

Aturan:

- Runtime upgrade tidak boleh dilakukan secara diam-diam jika berpotensi memutus kompatibilitas.
- Extension harus diperiksa terhadap runtime baru.
- Runtime lama dapat dipertahankan sementara.
- Rollback harus tersedia apabila upgrade gagal.
- Runtime security update dapat memiliki kebijakan prioritas khusus.

---

## 8. Dependency Resolution Algorithm

### 8.1. Resolution Inputs

Resolver menerima:

- Extension manifest.
- Runtime constraints.
- Host API version.
- Platform identifier.
- Architecture identifier.
- Available registry metadata.
- Installed dependency metadata.
- Lockfile jika tersedia.
- Trust policy.
- Permission policy.

### 8.2. Resolution Process

1. Parse seluruh dependency declaration.
2. Validasi nama dan version constraint.
3. Tentukan target runtime dan platform.
4. Ambil metadata dependency dari registry.
5. Filter versi yang tidak kompatibel.
6. Validasi integrity dan provenance metadata.
7. Bangun dependency graph.
8. Deteksi konflik versi.
9. Deteksi circular dependency.
10. Pilih kombinasi dependency yang valid.
11. Generate dependency lockfile.
12. Persiapkan installation plan.
13. Jalankan installation transaction.

### 8.3. Resolution Priority

Resolver memprioritaskan:

1. Dependency yang memenuhi exact version constraint.
2. Dependency yang tersedia pada platform target.
3. Dependency dengan integrity metadata valid.
4. Dependency dari repository yang diizinkan.
5. Dependency yang memenuhi trust policy.
6. Dependency dengan perubahan versi minimum jika beberapa solusi setara.

Resolver tidak boleh memilih versi terbaru secara otomatis jika versi tersebut melanggar constraint atau kebijakan kompatibilitas.

### 8.4. Conflict Handling

Contoh:

```text
Extension A
  parser >=1.0.0 <2.0.0

Extension B
  parser >=2.0.0 <3.0.0
```

Jika keduanya menggunakan environment terpisah, konflik dapat diselesaikan dengan memasang versi masing-masing.

Jika dependency merupakan shared runtime component yang tidak dapat diisolasi, resolver harus:

- Mencari versi bersama yang kompatibel.
- Mempertahankan runtime environment terpisah jika memungkinkan.
- Menolak installation plan jika tidak ada solusi valid.

### 8.5. Circular Dependency

Contoh:

```text
A -> B -> C -> A
```

Circular dependency harus dideteksi.

Default policy adalah menolak dependency graph yang tidak didukung oleh runtime.

Runtime tertentu dapat mengizinkan circular module import apabila implementasi module system memang mendukungnya. Hal tersebut berbeda dari circular package dependency pada installer.

---

## 9. Dependency Lockfile

### 9.1. Purpose

UEE menggunakan lockfile untuk memastikan dependency resolution dapat direproduksi.

Lockfile menyimpan hasil resolusi aktual, bukan hanya constraint dari manifest.

### 9.2. Example

```json
{
  "lockVersion": 1,
  "extensionId": "com.example.extension",
  "extensionVersion": "1.0.0",
  "runtime": {
    "type": "javascript",
    "version": "1.0.0"
  },
  "dependencies": [
    {
      "name": "example-parser",
      "version": "2.1.4",
      "source": "official-registry",
      "integrity": "sha256-...",
      "scope": "extension"
    }
  ]
}
```

### 9.3. Lockfile Rules

- Lockfile harus memiliki version.
- Dependency harus memiliki integrity identifier.
- Lockfile tidak boleh memuat secret.
- Lockfile harus divalidasi sebelum digunakan.
- Perubahan manifest dapat mengharuskan re-resolution.
- Update lockfile harus atomic.
- Lockfile tidak boleh digunakan untuk melewati trust policy.

Lockfile merupakan bagian dari dependency state extension dan dapat disertakan dalam package atau dibuat oleh UEE setelah installation.

---

## 10. Dependency Registry Integration

### 10.1. Registry Sources

UEE mendukung beberapa sumber dependency:

- Official UEE Registry.
- Private Registry.
- Repository dependency source.
- Local package.
- Bundled dependency.
- Administrator-managed registry.

Registry dependency dapat berbeda dari extension repository.

### 10.2. Registry Metadata

Metadata dependency sekurang-kurangnya berisi:

- Package identifier.
- Version.
- Description.
- Runtime compatibility.
- Platform compatibility.
- Artifact location.
- Integrity hash.
- Signature information.
- Publisher identity.
- License.
- Dependency declaration.
- Release timestamp.

### 10.3. Registry Trust

Dependency harus mengikuti trust model ADR-008.

UEE harus memverifikasi:

- Metadata signature.
- Artifact integrity.
- Publisher identity.
- Repository provenance.
- Revocation status.

HTTPS hanya melindungi transport. HTTPS bukan pengganti signature atau integrity verification.

### 10.4. Registry Availability

Dependency resolution harus dapat bekerja dengan cache metadata yang valid.

Jika registry tidak tersedia:

- Gunakan dependency yang sudah terpasang jika memenuhi constraint.
- Gunakan lockfile yang valid jika seluruh artefak tersedia.
- Gunakan cached metadata apabila masih memenuhi freshness policy.
- Jangan menganggap dependency yang belum diverifikasi sebagai trusted.

---

## 11. Runtime-Specific Dependency Strategy

### 11.1. JavaScript / QuickJS

QuickJS tidak menyediakan ekosistem package management yang identik dengan Node.js.

UEE harus menyediakan module loader dan dependency resolver sendiri.

Persyaratan:

- Module resolution.
- Relative module import.
- Package module mapping.
- Version isolation.
- Host module registration.
- Dependency integrity.
- Restricted module access.

Contoh:

```javascript
import { parse } from "example-parser";

export class ExampleSource {
  async search(query) {
    return parse(query);
  }
}
```

UEE harus menentukan bagaimana bare module specifier seperti `example-parser` diterjemahkan ke dependency yang terpasang.

Package Node.js tidak otomatis kompatibel dengan QuickJS. Module yang membutuhkan Node native APIs atau Node-specific runtime behavior memerlukan adapter atau dinyatakan tidak kompatibel.

### 11.2. WebAssembly / Wasmtime

WASM dependency dapat berupa:

- WASM module.
- WASM component.
- WASI-compatible dependency.
- Host-provided interface.

UEE harus menentukan ABI dan interface yang didukung.

Dependency harus mematuhi:

- Memory limits.
- Fuel or execution limits.
- WASI permissions.
- Host function restrictions.
- Module integrity.

WASM module tidak boleh memperoleh filesystem atau network access tanpa capability yang diberikan.

### 11.3. JVM

JVM dependency menggunakan JAR dan mekanisme classpath atau classloader.

Persyaratan:

- Per-extension classpath.
- Dependency version isolation.
- JAR integrity validation.
- Runtime compatibility validation.
- Classloader isolation.
- Process isolation untuk extension yang tidak dipercaya.

JVM extension tidak otomatis kompatibel dengan Android extension ecosystem. Android-specific APIs dan dependencies harus memiliki adapter tersendiri.

### 11.4. Native Extension

Native dependency memiliki risiko lebih tinggi karena dapat mengeksekusi kode dengan hak akses proses.

Persyaratan:

- Platform dan architecture validation.
- Signature atau provenance verification.
- ABI compatibility.
- Library dependency resolution.
- Process isolation secara default.
- Explicit trust policy.

Native extension tidak boleh dimuat ke dalam proses utama hanya karena dependency berhasil ditemukan.

### 11.5. Runtime Dependency Extension

UEE dapat mendukung runtime tambahan pada masa mendatang tanpa mengubah dependency model utama.

Runtime baru wajib mengimplementasikan RuntimeAdapter dan dependency resolution contract.

---

## 12. Dependency Installation and Update

### 12.1. Installation Transaction

Dependency installation menggunakan transactional process:

1. Resolve dependency graph.
2. Generate installation plan.
3. Download artifacts.
4. Verify integrity.
5. Verify signatures and provenance.
6. Extract into staging directory.
7. Validate package structure.
8. Commit dependency environment.
9. Update lockfile.
10. Mark extension as ready.

Jika salah satu tahap gagal, installation transaction harus dibatalkan tanpa merusak dependency environment yang sedang digunakan.

### 12.2. Atomic Installation

Dependency tidak boleh langsung ditulis ke environment aktif.

Gunakan staging directory dan atomic commit apabila filesystem mendukung.

Contoh:

```text
dependencies/
├── staging/
│   └── transaction-001/
└── installed/
    ├── example-parser-2.1.4/
    └── example-parser-2.2.0/
```

### 12.3. Dependency Update

Update dapat dipicu oleh:

- Extension update.
- Manual dependency update.
- Runtime update.
- Security advisory.
- Administrator policy.

UEE harus memeriksa ulang dependency graph sebelum update.

### 12.4. Rollback

Jika dependency update menyebabkan extension gagal:

- Pertahankan dependency environment sebelumnya.
- Restore lockfile sebelumnya.
- Kembalikan dependency references.
- Restart atau reload runtime sesuai kebutuhan.
- Catat rollback event.

---

## 13. Dependency Removal and Garbage Collection

Dependency dapat dihapus ketika:

- Tidak lagi digunakan oleh extension.
- Tidak menjadi bagian runtime aktif.
- Tidak memiliki reference dari lockfile aktif.
- Tidak sedang digunakan oleh proses.
- Tidak diperlukan untuk rollback retention.

Shared artifact cache dapat menggunakan reference tracking.

Dependency garbage collection tidak boleh menghapus artefak yang sedang digunakan oleh runtime.

---

## 14. Security Requirements

1. Dependency harus dideklarasikan secara eksplisit.
2. Dependency tidak boleh melakukan installation script otomatis secara default.
3. Dependency harus diverifikasi sebelum digunakan.
4. Dependency tidak boleh mengakses secret registry tanpa permission.
5. Extension tidak boleh mengubah dependency extension lain.
6. Dependency extraction harus mencegah ZIP Slip dan path traversal.
7. Dependency resolver harus mendeteksi circular dependency.
8. Dependency lockfile harus divalidasi.
9. Native dependency harus mengikuti isolation policy.
10. Dependency update harus memiliki rollback strategy.
11. Registry metadata harus mengikuti trust model ADR-008.
12. Dependency harus memiliki license metadata jika tersedia.
13. Dependency yang dicabut atau dinyatakan berbahaya harus dapat diblokir.
14. Runtime dependency tidak boleh memperoleh privilege tambahan hanya karena digunakan oleh extension.
15. Dependency resolution harus mempertimbangkan platform compatibility.

### 14.1. Installation Scripts

UEE tidak akan menjalankan post-install atau pre-install scripts secara default.

Jika suatu runtime benar-benar memerlukan proses initialization tambahan, proses tersebut harus:

- Dideklarasikan secara eksplisit.
- Memiliki izin khusus.
- Berjalan dalam isolation boundary.
- Memiliki resource limit.
- Dapat diaudit.
- Dapat dinonaktifkan oleh host application.

---

## 15. Performance and Resource Management

Dependency Manager harus menyediakan:

- Dependency resolution cache.
- Artifact cache.
- Parallel download.
- Download cancellation.
- Installation progress.
- Dependency graph cache.
- Lazy dependency loading jika runtime mendukung.
- Shared immutable artifact storage.

Batas resource harus dapat dikonfigurasi.

Resolver harus menghindari pengunduhan dependency yang sudah tersedia dan tervalidasi.

Dependency installation tidak boleh memblokir operasi extension lain yang tidak memiliki hubungan dependency.

---

## 16. External API and Events

### 16.1. REST API

Standalone Mode dapat menyediakan:

| Method | Endpoint | Purpose |
|---|---|---|
| GET | `/api/v1/dependencies` | List installed dependencies |
| GET | `/api/v1/dependencies/{id}` | Dependency details |
| GET | `/api/v1/extensions/{id}/dependencies` | Extension dependency tree |
| POST | `/api/v1/extensions/{id}/dependencies/resolve` | Resolve dependencies |
| POST | `/api/v1/extensions/{id}/dependencies/install` | Install dependencies |
| POST | `/api/v1/extensions/{id}/dependencies/update` | Update dependencies |
| POST | `/api/v1/extensions/{id}/dependencies/rollback` | Rollback dependency environment |

Semua endpoint harus melewati authorization layer.

### 16.2. Events

Event minimum:

```text
dependency.resolution.started
dependency.resolution.completed
dependency.resolution.failed
dependency.download.started
dependency.download.progress
dependency.download.completed
dependency.download.failed
dependency.install.started
dependency.install.completed
dependency.install.failed
dependency.update.available
dependency.update.completed
dependency.rollback.started
dependency.rollback.completed
dependency.conflict.detected
dependency.incompatible
dependency.revoked
```

Event mengikuti protocol envelope ADR-004.

---

## 17. Acceptance Criteria

Implementasi ADR-011 dianggap memenuhi persyaratan apabila:

- [ ] Extension manifest mendukung dependency declaration.
- [ ] Dependency resolver dapat memproses version constraints.
- [ ] Dependency graph dapat dibangun.
- [ ] Circular dependency dapat dideteksi.
- [ ] Version conflict dapat ditangani.
- [ ] Dependency scope per-extension tersedia.
- [ ] Runtime dependency dapat dikelola secara terpisah.
- [ ] Shared immutable artifact cache tersedia.
- [ ] Lockfile dapat dibuat dan divalidasi.
- [ ] Dependency dapat diverifikasi berdasarkan integrity hash.
- [ ] Signature dan provenance dapat diverifikasi.
- [ ] Dependency installation bersifat transactional.
- [ ] Failed installation tidak merusak environment aktif.
- [ ] Dependency update mendukung rollback.
- [ ] Dependency garbage collection tersedia.
- [ ] JavaScript runtime memiliki module resolution mechanism.
- [ ] WASM runtime memiliki dependency dan capability validation.
- [ ] JVM runtime memiliki classpath isolation.
- [ ] Native dependency mengikuti isolation policy.
- [ ] Offline dependency resolution tersedia jika artefak sudah tersedia.
- [ ] Registry revocation dapat diterapkan.
- [ ] Dependency errors tidak menjatuhkan host process.

---

## 18. Trade-offs

### 18.1. Per-Extension Dependency Isolation

**Advantages:**
- Menghindari version conflict.
- Mengurangi risiko dependency poisoning.
- Mempermudah rollback.
- Menjaga extension independen.

**Disadvantages:**
- Dapat meningkatkan penggunaan disk.
- Membutuhkan dependency reference management.
- Memerlukan shared artifact cache untuk mengurangi duplikasi.

### 18.2. Centralized Dependency Resolver

**Advantages:**
- Konsistensi antar-runtime.
- Satu tempat untuk security validation.
- Integrasi repository dan package management lebih mudah.
- Memudahkan observability.

**Disadvantages:**
- Implementasi resolver lebih kompleks.
- Setiap runtime membutuhkan adapter.
- Tidak semua package ecosystem dapat menggunakan model yang sama.

### 18.3. No Automatic Installation Scripts

**Advantages:**
- Mengurangi risiko arbitrary code execution.
- Lebih mudah diaudit.
- Instalasi lebih deterministik.

**Disadvantages:**
- Beberapa package membutuhkan proses setup khusus.
- Adapter runtime mungkin perlu menyediakan mekanisme initialization tambahan.

---

## 19. Consequences

Dengan keputusan ini:

- Extension dapat menggunakan dependency versi berbeda tanpa konflik.
- Runtime dan library dependency memiliki lifecycle terpisah.
- UEE dapat mendukung beberapa package ecosystem.
- Dependency installation menjadi bagian dari lifecycle extension.
- Runtime dapat diperbarui tanpa otomatis merusak seluruh extension.
- Registry dan dependency trust dapat dikelola secara terpusat.
- Shared artifact cache mengurangi download berulang.
- Extension memiliki environment yang lebih deterministik.

Biaya implementasi utama adalah Dependency Resolver, Dependency Graph Manager, Runtime Compatibility Checker, dan transactional installer.

---

## 20. Implementation Priority

### Phase 1 — Basic Dependency Management
- Manifest dependency declaration.
- Semantic version constraints.
- Per-extension dependency scope.
- Dependency metadata.
- Basic resolver.
- Lockfile.

### Phase 2 — Secure Installation
- Registry integration.
- Artifact downloader.
- Integrity validation.
- Signature validation.
- Staging installation.
- Rollback.

### Phase 3 — Runtime Integration
- QuickJS module resolver.
- Wasmtime module dependencies.
- JVM classpath isolation.
- Runtime compatibility checker.
- Platform dependency validation.

### Phase 4 — Advanced Resolution
- Dependency graph optimization.
- Shared artifact cache.
- Circular dependency detection.
- Conflict resolution.
- Revocation and security advisory handling.

### Phase 5 — Optimization
- Parallel download.
- Lazy loading.
- Dependency garbage collection.
- Offline mode.
- Dependency diagnostics.

---

## 21. Related Decisions

| ADR | Relationship |
|---|---|
| ADR-001 | Deployment architecture |
| ADR-003 | Runtime lifecycle and isolation |
| ADR-005 | Extension package structure |
| ADR-006 | Extension API and host capabilities |
| ADR-007 | Security and permission model |
| ADR-008 | Repository and registry trust |
| ADR-010 | Storage and artifact cache |
| ADR-011 | Runtime dependency resolution |

---

## 22. Future ADRs

| ADR | Title | Focus |
|---|---|---|
| ADR-012 | Logging and Monitoring Architecture | Structured logging, tracing, metrics, diagnostics, and audit events |
| ADR-013 | Build and Release Pipeline | Multi-platform builds, packaging, signing, CI/CD, and release channels |
| ADR-014 | Compatibility and Testing Framework | Runtime conformance, extension compatibility, integration testing, and regression testing |

---

## 23. Final Decision

UEE akan menggunakan centralized dependency resolution dengan per-extension dependency isolation.

Dependency akan dideklarasikan melalui manifest, diselesaikan sebelum extension dijalankan, diverifikasi berdasarkan integrity dan trust policy, kemudian dipasang melalui transactional installation.

Runtime engine, host API, library dependency, dan platform dependency harus diperlakukan sebagai kategori terpisah.

Shared artifact cache dapat digunakan untuk mengurangi duplikasi, tetapi tidak boleh menghilangkan isolation antar-extension.

**Status:** Proposed  
**Version:** 1.0.0  
**Next Document:** ADR-012 — Logging and Monitoring Architecture