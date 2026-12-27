# ADR-015 — Extension Developer Experience and Tooling

**Project:** Universal Extension Engine (UEE)  
**Document Type:** Architecture Decision Record  
**Version:** 1.0.0  
**Status:** Proposed  
**Category:** Developer Experience, SDK, CLI, Extension Tooling

---

## 1. Context

Universal Extension Engine (UEE) dirancang sebagai platform extension yang mendukung berbagai runtime, bahasa pemrograman, dan sistem operasi.

Agar ekosistem ini dapat dikembangkan secara berkelanjutan, UEE membutuhkan Developer Experience (DX) yang tidak bergantung pada pemahaman internal Rust Core.

Developer harus dapat:

- Membuat project extension baru.
- Memilih runtime dan bahasa pemrograman.
- Menghasilkan manifest dan konfigurasi.
- Mengakses Extension API dan Host API.
- Menjalankan extension secara lokal.
- Melakukan debugging.
- Menguji extension menggunakan mock services.
- Memeriksa kompatibilitas.
- Mengemas extension.
- Menandatangani package.
- Mempublikasikan extension ke repository.

Tooling harus memberikan pengalaman pengembangan yang konsisten meskipun target runtime berbeda.

## 2. Decision

UEE akan menyediakan Developer Toolchain terpusat dengan komponen:

1. UEE CLI.
2. Extension SDK.
3. Project Scaffolding.
4. Extension Manifest Validator.
5. Local Development Host.
6. Runtime Simulator.
7. Debugging Interface.
8. Test Runner.
9. Compatibility Checker.
10. Package Builder.
11. Package Signer.
12. Repository Publisher.
13. Documentation Generator.

Tooling akan dibangun secara modular agar setiap fitur dapat dikembangkan dan dirilis secara independen apabila tidak memiliki ketergantungan API langsung.

---

## 3. Developer Toolchain Architecture

### 3.1 Components

| Component | Responsibility |
|---|---|
| CLI | Entry point developer commands |
| SDK | Language-specific extension interfaces |
| Scaffolder | Generate extension projects |
| Validator | Validate manifest and project |
| Dev Host | Execute extension locally |
| Simulator | Simulate platform capabilities |
| Debugger | Inspect execution |
| Test Runner | Run automated tests |
| Compatibility Checker | Validate target compatibility |
| Package Builder | Generate `.uee` packages |
| Signer | Sign extension packages |
| Publisher | Publish to repository |

### 3.2 Architecture flow

```text
Developer
    |
    v
UEE CLI / IDE Integration
    |
    +---- Project Scaffolder
    |
    +---- Manifest Validator
    |
    +---- SDK
    |
    +---- Local Development Host
    |          |
    |          +---- Runtime Adapter
    |          +---- Mock Host Services
    |          +---- Debugger
    |          +---- Test Harness
    |
    +---- Compatibility Checker
    |
    +---- Package Builder
    |
    +---- Package Signer
    |
    +---- Repository Publisher
```

CLI menjadi antarmuka utama, sedangkan komponen internal dapat digunakan kembali oleh IDE extension dan tooling lain.

---

## 4. UEE CLI

CLI bernama `uee` dan menjadi pusat interaksi developer dengan ekosistem UEE.

### 4.1 Command structure

```text
uee
├── init
├── create
├── dev
├── run
├── build
├── test
├── debug
├── validate
├── inspect
├── check
├── package
├── sign
├── publish
├── install
├── runtime
├── sdk
├── repository
└── doctor
```

### 4.2 Project initialization

```bash
uee init
```

Digunakan untuk menyiapkan environment pengembangan UEE.

Fitur:

- Memeriksa UEE CLI version.
- Memeriksa runtime availability.
- Memeriksa SDK.
- Memeriksa platform toolchain.
- Memeriksa konfigurasi repository.
- Menyiapkan local development environment.

### 4.3 Create extension

```bash
uee create my-extension
```

Interactive creation flow:

1. Extension name.
2. Extension identifier.
3. Extension type.
4. Programming language.
5. Runtime.
6. Target platform.
7. SDK version.
8. Authentication requirement.
9. Required capabilities.
10. Template selection.

CLI juga mendukung non-interactive mode:

```bash
uee create my-extension \
  --runtime javascript \
  --template source \
  --language typescript
```

### 4.4 Development

```bash
uee dev
```

Menjalankan extension dalam local development host.

Fitur:

- Local runtime initialization.
- Manifest validation.
- Mock HTTP service.
- Test repository.
- Live logs.
- Runtime diagnostics.
- Optional hot reload.

### 4.5 Execution

```bash
uee run
```

Menjalankan extension dengan konfigurasi tertentu.

Contoh:

```bash
uee run \
  --runtime javascript \
  --source example-source
```

### 4.6 Validation

```bash
uee validate
```

Memeriksa:

- Manifest.
- Project structure.
- SDK compatibility.
- Runtime compatibility.
- Permission declaration.
- Dependency availability.
- API implementation.
- Package integrity.

### 4.7 Testing

```bash
uee test
```

Mendukung:

```bash
uee test --unit
uee test --integration
uee test --contract
uee test --runtime
uee test --compatibility
uee test --security
```

### 4.8 Build and package

```bash
uee build
uee package
```

Package builder menghasilkan file `.uee` sesuai ADR-005.

### 4.9 Signing and publishing

```bash
uee sign ./dist/my-extension.uee
uee publish ./dist/my-extension.uee
```

Signing dan publishing harus mengikuti permission serta trust policy ADR-007 dan ADR-008.

### 4.10 Environment diagnosis

```bash
uee doctor
```

Menampilkan:

- CLI version.
- Engine version.
- SDK version.
- Available runtimes.
- Installed toolchains.
- Environment variables.
- Platform support.
- Dependency problems.
- Configuration issues.

---

## 5. Extension Project Structure

UEE menyediakan struktur project standar.

Contoh JavaScript/TypeScript:

```text
my-extension/
├── uee.json
├── package.json
├── tsconfig.json
├── src/
│   ├── index.ts
│   ├── source.ts
│   ├── models/
│   ├── services/
│   ├── authentication/
│   └── utils/
├── tests/
│   ├── unit/
│   ├── integration/
│   └── fixtures/
├── resources/
│   ├── icon.png
│   └── assets/
├── scripts/
├── dist/
└── README.md
```

Struktur tersebut adalah struktur project developer, bukan struktur final package.

Package builder bertanggung jawab memetakan file yang diperlukan ke format distribusi `.uee`.

### 5.1 Project configuration

Project configuration menyimpan:

- Extension identity.
- Runtime.
- SDK version.
- Build entrypoint.
- Source definitions.
- Development settings.
- Test configuration.
- Package metadata.

### 5.2 Configuration separation

Pisahkan:

1. Extension manifest.
2. Development configuration.
3. Build configuration.
4. Test configuration.
5. Signing configuration.

Secret dan credential tidak boleh disimpan dalam manifest atau source code.

---

## 6. Extension Templates

UEE menyediakan template berdasarkan kebutuhan extension.

### 6.1 Template categories

| Template | Purpose |
|---|---|
| Basic Extension | Minimal extension |
| Content Source | Search dan content retrieval |
| Manga Source | Manga dan comic source |
| Anime Source | Anime dan video source |
| Novel Source | Text dan chapter source |
| Generic Media Source | Generic media provider |
| Authenticated Source | Source dengan authentication |
| Multi-Source Extension | Banyak source dalam satu package |
| Utility Extension | Utility dan host service integration |
| WASM Extension | WebAssembly extension |
| JVM Extension | JVM-based extension |

Template merupakan starting point, bukan pembatas API.

Developer tetap dapat mengimplementasikan custom behavior selama mengikuti kontrak UEE.

### 6.2 Runtime templates

Template harus dipisahkan dari extension category.

Contohnya:

```text
templates/
├── javascript/
│   ├── basic/
│   ├── source/
│   └── authenticated-source/
├── typescript/
│   ├── basic/
│   └── source/
├── wasm/
│   └── basic/
├── jvm/
│   └── basic/
└── native/
    └── basic/
```

Tidak semua kombinasi template harus tersedia pada tahap awal.

---

## 7. Extension SDK

SDK menjadi interface resmi antara extension dan UEE.

### 7.1 SDK responsibilities

SDK menyediakan:

- Extension API definitions.
- Host API wrappers.
- Type definitions.
- Data models.
- Error models.
- Request context.
- Cancellation support.
- Event interfaces.
- Runtime capability detection.
- Testing utilities.

SDK tidak boleh mengimplementasikan ulang permission enforcement atau security boundary. Enforcement tetap berada pada Core.

### 7.2 TypeScript SDK example

Ilustrasi konseptual:

```typescript
import {
  ExtensionSource,
  SearchRequest,
  Media,
  SourceMetadata,
} from "@uee/sdk";

export default class ExampleSource implements ExtensionSource {
  async getMetadata(): Promise<SourceMetadata> {
    return {
      id: "example",
      name: "Example Source",
      mediaTypes: ["manga"],
    };
  }

  async search(
    request: SearchRequest
  ): Promise<Media[]> {
    // Implement source-specific logic.
    return [];
  }
}
```

Contoh ini menunjukkan bentuk penggunaan SDK. Nama tipe dan signature final mengikuti spesifikasi Extension API ADR-006.

### 7.3 SDK version compatibility

SDK harus mendeklarasikan:

- Supported Extension API version.
- Minimum Engine version.
- Required runtime features.
- Optional runtime features.
- Deprecated interfaces.

---

## 8. Local Development Host

Local Development Host adalah komponen penting dalam DX.

Tujuannya adalah memungkinkan developer menjalankan extension tanpa harus mengintegrasikannya terlebih dahulu ke aplikasi konsumen.

### 8.1 Responsibilities

Local Development Host menyediakan:

- Runtime execution.
- Host API implementation.
- Mock services.
- Permission simulation.
- Storage namespace.
- Authentication simulation.
- HTTP testing.
- Event monitoring.
- Runtime diagnostics.

Local host harus menggunakan implementasi Core yang sama dengan production sebanyak mungkin.

Mock hanya digunakan untuk service yang memang perlu disimulasikan.

### 8.2 Embedded and standalone testing

Developer dapat memilih:

**Embedded simulation**

Menjalankan extension menggunakan Core library secara langsung.

**Standalone simulation**

Menjalankan extension melalui standalone UEE server.

Kedua mode harus memiliki semantik Extension API yang konsisten.

### 8.3 Configuration profiles

```text
profiles/
├── development.json
├── testing.json
├── staging.json
└── production-like.json
```

Profile menentukan konfigurasi runtime, permissions, mock services, storage, dan environment.

Credential produksi tidak boleh disalin ke development profile secara otomatis.

---

## 9. Hot Reload

Hot reload meningkatkan kecepatan iterasi developer.

### 9.1 Supported behavior

Hot reload dapat memantau:

- Extension source files.
- Runtime module.
- Configuration.
- Manifest.
- Local resources.

Ketika terjadi perubahan:

1. File watcher mendeteksi perubahan.
2. Build atau transpilation dijalankan jika diperlukan.
3. Extension module di-unload.
4. Runtime state dibersihkan.
5. Extension dimuat ulang.
6. Source registry diperbarui.
7. Developer menerima hasil reload.

### 9.2 State preservation

Hot reload tidak boleh menjamin seluruh runtime state tetap tersedia.

State yang dapat dipertahankan hanya state yang memang disimpan melalui mekanisme persistence yang terdokumentasi.

Credential, cookie, dan data sensitif tidak boleh disalin ke runtime baru tanpa validasi permission.

### 9.3 Runtime limitations

Hot reload dapat memiliki keterbatasan pada:

- JVM classloader.
- Native extension.
- Runtime yang memiliki native dependency.
- Extension yang sedang menjalankan operasi non-cancellable.

Untuk kondisi tersebut, restart runtime atau development host diperbolehkan.

---

## 10. Debugging Architecture

UEE harus menyediakan debugging tanpa mengekspos implementasi internal Core secara berlebihan.

### 10.1 Debugging capabilities

- Breakpoints.
- Stack traces.
- Variable inspection.
- Execution logs.
- Runtime state inspection.
- Request inspection.
- HTTP diagnostics.
- Permission diagnostics.
- Source invocation tracing.

### 10.2 JavaScript debugging

QuickJS tidak otomatis kompatibel dengan seluruh Chrome DevTools Protocol.

UEE harus menentukan debugging protocol sendiri atau menggunakan adapter yang menerjemahkan kemampuan debugging runtime ke interface standar.

Target integrasi:

- VS Code.
- IDE lain yang mendukung Debug Adapter Protocol.
- CLI debugger.

### 10.3 Debug Adapter Protocol

UEE dapat menyediakan Debug Adapter Protocol (DAP) sebagai interface debugging eksternal.

Debugger internal menerjemahkan DAP ke kemampuan runtime yang tersedia.

Tidak semua runtime harus mendukung seluruh fitur DAP.

### 10.4 Sensitive data protection

Debugger tidak boleh secara otomatis mengekspos:

- Password.
- OAuth token.
- Cookie.
- Authorization header.
- Private key.
- Credential vault contents.

Sensitive data harus di-redact atau hanya dapat diakses melalui mekanisme eksplisit yang aman.

---

## 11. Logging and Diagnostic Integration

Tooling mengintegrasikan observability ADR-012.

Developer dapat melihat:

- Extension logs.
- Runtime logs.
- HTTP logs.
- Storage events.
- Lifecycle events.
- Permission decisions.
- Error traces.
- Performance metrics.

Contoh:

```bash
uee dev --log-level debug
uee dev --trace
uee inspect --extension my-extension
```

Log harus memiliki filter berdasarkan:

- Extension ID.
- Source ID.
- Source Instance ID.
- Request ID.
- Runtime.
- Severity.

Credential dan sensitive request data tetap mengikuti redaction policy ADR-012.

---

## 12. Manifest Validation and Project Analysis

Manifest validator memeriksa file konfigurasi sebelum package dibangun.

### 12.1 Validation categories

**Structural validation**
- Valid JSON.
- Required fields.
- Data types.
- Identifier format.
- Schema version.

**Semantic validation**
- Runtime support.
- API version.
- Entrypoint.
- Permission declaration.
- Dependency constraints.

**Security validation**
- Dangerous package paths.
- Invalid permission combination.
- Embedded secrets.
- Untrusted native dependencies.

**Compatibility validation**
- SDK compatibility.
- Runtime compatibility.
- Platform compatibility.
- Deprecated API usage.

### 12.2 Static analysis

UEE dapat menyediakan lint rules untuk menemukan:

- Unused imports.
- Invalid API usage.
- Missing cancellation handling.
- Unhandled errors.
- Unused permissions.
- Unsafe filesystem usage.
- Unsupported runtime APIs.

Language-specific analysis tetap diserahkan kepada toolchain masing-masing apabila lebih sesuai.

---

## 13. Runtime Simulator

Runtime Simulator digunakan untuk memvalidasi extension tanpa harus memiliki seluruh perangkat target.

### 13.1 Simulator capabilities

- Runtime selection.
- Platform profile.
- Capability profile.
- Permission profile.
- Network simulation.
- Storage simulation.
- Locale dan timezone.
- Authentication simulation.
- Resource limits.

### 13.2 Platform profiles

Contoh:

```text
profiles/
├── windows-x64.json
├── linux-x64.json
├── macos-arm64.json
├── android-arm64.json
├── ios-arm64.json
└── browser-client.json
```

Simulator hanya dapat memodelkan capability tertentu.

Simulator tidak menggantikan native platform testing yang diwajibkan ADR-014.

### 13.3 Capability negotiation

Extension dapat mendeteksi fitur yang tersedia melalui API capability discovery.

Contoh konseptual:

```typescript
const capabilities = await uee.getCapabilities();

if (capabilities.storage.persistent) {
  // Use persistent storage.
}
```

Extension harus memiliki fallback apabila capability tidak tersedia.

---

## 14. Testing Utilities

SDK harus menyediakan utilities untuk menguji extension.

### 14.1 Test helpers

- Mock HTTP client.
- Mock Cookie Manager.
- Mock Storage.
- Mock Authentication.
- Mock RequestContext.
- Mock Permission Manager.
- Fixture loader.
- Source test runner.
- Response validator.

### 14.2 Test example

```typescript
import { createSourceTest } from "@uee/testing";
import ExampleSource from "../src/source";

const test = createSourceTest(ExampleSource);

test("search returns valid media", async ({ source }) => {
  const results = await source.search({
    query: "example",
    page: 1,
  });

  expect(Array.isArray(results)).toBe(true);
});
```

Contoh tersebut menggambarkan pola testing. API final mengikuti implementasi SDK testing.

### 14.3 Test report

Setiap test run menghasilkan report yang dapat dikonsumsi ADR-014 Test Reporting.

---

## 15. Package Builder

Package builder mengubah project extension menjadi `.uee`.

### 15.1 Build workflow

```text
Project Source
      |
Project Analysis
      |
Manifest Validation
      |
Dependency Resolution
      |
Runtime Build
      |
Resource Collection
      |
Package Assembly
      |
Integrity Calculation
      |
Package Validation
      |
Output .uee
```

### 15.2 Package requirements

Package harus:

- Memiliki manifest valid.
- Memiliki entrypoint yang tersedia.
- Tidak menyertakan development-only files.
- Tidak menyertakan secret.
- Memiliki dependency metadata.
- Memiliki runtime declaration.
- Memiliki resource metadata.
- Memiliki integrity metadata.

### 15.3 Build profiles

| Profile | Purpose |
|---|---|
| Development | Fast local iteration |
| Testing | Test instrumentation |
| Release | Production package |
| Minimal | Remove unnecessary resources |

Package builder harus memastikan perbedaan build profile tidak mengubah kontrak API secara tidak sengaja.

---

## 16. Signing and Publishing

### 16.1 Signing

CLI menyediakan:

```bash
uee sign ./dist/my-extension.uee
```

Signing mengikuti ADR-008 dan ADR-013.

Private key tidak boleh dimasukkan ke project extension atau package.

Untuk developer yang menggunakan hardware-backed key, CLI dapat menyediakan integrasi signer eksternal.

### 16.2 Publishing

```bash
uee publish \
  ./dist/my-extension.uee \
  --repository my-repository \
  --channel beta
```

Publishing workflow:

1. Validate package.
2. Verify signature.
3. Validate repository authorization.
4. Check extension identity.
5. Check version conflicts.
6. Upload package.
7. Update repository metadata.
8. Verify publication.
9. Return publication result.

### 16.3 Publishing permissions

Developer harus memiliki otorisasi untuk menerbitkan extension dengan namespace atau publisher identity tertentu.

CLI tidak boleh mengizinkan developer mengambil alih extension identity milik publisher lain.

---

## 17. IDE Integration

UEE menyediakan integrasi editor melalui Language Server Protocol dan Debug Adapter Protocol apabila didukung.

### 17.1 Language Server

UEE Language Server dapat menyediakan:

- Manifest autocomplete.
- Manifest validation.
- API autocomplete.
- Type information.
- Diagnostics.
- Documentation hints.
- Go to definition.
- Symbol navigation.
- SDK version diagnostics.

### 17.2 Debug Adapter

Debug Adapter menyediakan:

- Breakpoint.
- Continue.
- Step over.
- Step into.
- Stack trace.
- Variable inspection.
- Runtime logs.

Fitur yang tersedia bergantung pada kemampuan runtime.

### 17.3 Editor compatibility

Target integrasi:

- Visual Studio Code.
- VS Code-compatible editors.
- JetBrains IDE melalui plugin atau external tooling.
- Neovim melalui LSP.
- Editor lain yang mendukung standar terkait.

UEE tidak harus mengembangkan editor sendiri untuk menyediakan DX yang baik.

---

## 18. Documentation Generation

Tooling harus mendukung dokumentasi yang dihasilkan dari source code dan metadata.

Dokumentasi meliputi:

- Extension API reference.
- Host API reference.
- Runtime capability matrix.
- SDK reference.
- Manifest reference.
- Example projects.
- Compatibility report.
- Extension package metadata.

Generated documentation harus berasal dari API schema atau source definition yang menjadi referensi resmi.

Manual documentation tetap diperlukan untuk tutorial, arsitektur, dan best practices.

---

## 19. Developer Experience Security

Developer tooling harus mengikuti security model ADR-007.

Persyaratan:

- Local development host memiliki sandbox.
- Mock credentials tidak menggunakan credential produksi.
- Signing key tidak tersimpan di project.
- Debugger melakukan redaction.
- Package builder menolak secret yang terdeteksi.
- Dependency install tidak menjalankan script tanpa persetujuan eksplisit.
- Extension execution tetap menggunakan permission enforcement.
- Local development mode tidak otomatis menonaktifkan security boundary.

Developer mode boleh menyediakan fasilitas tambahan, tetapi harus menampilkan dengan jelas ketika konfigurasi berbeda dari production.

---

## 20. Extensibility of Developer Tooling

Tooling UEE sendiri harus dapat diperluas.

Contoh extension point:

- Custom scaffolding template.
- Custom lint rules.
- Custom package validators.
- Custom runtime adapters.
- Custom build hooks.
- Custom IDE integration.
- Custom repository publisher.

Build hooks harus memiliki permission dan execution policy.

Script build dari pihak ketiga tidak boleh dieksekusi secara otomatis hanya karena project extension dibuka.

---

## 21. Acceptance Criteria

ADR-015 dianggap terimplementasi apabila:

- [ ] UEE CLI tersedia.
- [ ] Project scaffolding dapat menghasilkan project valid.
- [ ] Minimal satu JavaScript/TypeScript template tersedia.
- [ ] SDK menyediakan Extension API dan Host API definitions.
- [ ] Local Development Host dapat menjalankan extension.
- [ ] Mock Host Services tersedia.
- [ ] Manifest validator tersedia.
- [ ] Developer dapat menjalankan test dari CLI.
- [ ] Runtime logs dan diagnostics dapat dilihat.
- [ ] Hot reload tersedia untuk runtime yang mendukung.
- [ ] Debugging interface tersedia untuk minimal satu runtime.
- [ ] Package builder menghasilkan `.uee`.
- [ ] Package signer dapat menandatangani package.
- [ ] Repository publisher mendukung private atau public repository.
- [ ] IDE integration memiliki manifest dan API diagnostics.
- [ ] Developer documentation dapat dihasilkan.
- [ ] Security boundary tetap berlaku dalam development mode.

---

## 22. Implementation Phases

### Phase 1 — CLI Foundation

- CLI architecture.
- Project initialization.
- Project scaffolding.
- Manifest validation.
- SDK installation.

### Phase 2 — Local Development

- Local Development Host.
- Runtime initialization.
- Mock Host Services.
- Local storage.
- Development profiles.
- Live logs.

### Phase 3 — Testing and Debugging

- Test runner.
- Testing utilities.
- Runtime diagnostics.
- JavaScript debugging.
- Debug Adapter Protocol.
- Hot reload.

### Phase 4 — Build and Package

- Project build.
- Package builder.
- Package validator.
- Dependency inspection.
- Signing integration.

### Phase 5 — Publishing and IDE

- Repository publisher.
- LSP.
- IDE integration.
- Documentation generator.
- Compatibility checker.

### Phase 6 — Advanced Developer Tooling

- Runtime simulator.
- Advanced debugging.
- Custom templates.
- Custom validation plugins.
- Multi-runtime development support.

---

## 23. Final Decision Summary

UEE akan menyediakan centralized Developer Toolchain melalui CLI, SDK, Local Development Host, testing utilities, debugging interface, package builder, dan repository publisher.

Developer tooling harus menggunakan Extension API dan Rust Core yang sama dengan production sehingga hasil pengujian lokal sedekat mungkin dengan perilaku deployment sesungguhnya.

CLI menjadi antarmuka utama, sedangkan LSP, DAP, SDK, dan template menyediakan integrasi dengan berbagai IDE serta bahasa pemrograman.

**Status:** Proposed  
**Next ADR:** ADR-016 — Extension Lifecycle, Scheduling and Resource Management

Dokumen berikutnya akan mendefinisikan pengelolaan lifecycle extension secara lebih mendalam, termasuk scheduling, concurrent execution, resource allocation, background tasks, cancellation, recovery, dan pengelolaan extension yang berjalan dalam jangka panjang.