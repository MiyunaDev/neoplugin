# ADR-014 — Compatibility and Testing Framework

**Project:** Universal Extension Engine (UEE)  
**Document Type:** Architecture Decision Record  
**Version:** 1.0.0  
**Status:** Proposed  
**Category:** Quality Assurance, Compatibility, Testing Infrastructure

---

## 1. Context

Universal Extension Engine (UEE) memiliki beberapa komponen yang saling bergantung:

- Rust Core.
- Extension API.
- Runtime Adapters.
- JavaScript Runtime.
- WebAssembly Runtime.
- JVM Runtime.
- Host API.
- Native Bindings.
- Platform SDK.
- Repository dan Package Manager.
- Embedded dan Standalone Deployment.

Karena UEE dirancang untuk banyak bahasa dan platform, satu implementasi extension berpotensi menunjukkan perilaku berbeda ketika dijalankan pada runtime atau platform yang berbeda.

Contoh masalah:

- Extension berhasil berjalan di Windows tetapi gagal di Android.
- HTTP request menghasilkan respons berbeda karena implementasi Cookie Manager.
- JavaScript API tertentu tidak tersedia di QuickJS.
- JVM extension bergantung pada class yang tidak tersedia di Android.
- Extension menggunakan fitur filesystem yang tidak tersedia di browser.
- Native binding memiliki perilaku berbeda dalam cancellation atau error propagation.
- Extension package valid secara struktur tetapi tidak kompatibel dengan runtime target.

UEE membutuhkan sistem pengujian yang dapat memvalidasi kontrak API sekaligus perilaku aktual setiap implementasi.

## 2. Decision

UEE akan menggunakan layered testing architecture dengan pendekatan:

1. Unit Testing.
2. Integration Testing.
3. Contract Testing.
4. Runtime Conformance Testing.
5. Platform Compatibility Testing.
6. Extension Compatibility Testing.
7. Security and Sandbox Testing.
8. Performance and Stress Testing.
9. Regression Testing.
10. End-to-End Testing.

Semua pengujian harus dapat dijalankan melalui automated test pipeline.

Pengujian kompatibilitas tidak boleh hanya berdasarkan apakah extension berhasil dimuat. Sistem juga harus memvalidasi hasil, error handling, permission enforcement, lifecycle, dan konsistensi data.

---

## 3. Testing Architecture

### 3.1 Testing layers

| Layer | Scope | Objective |
|---|---|---|
| Unit | Individual module | Memvalidasi logika internal |
| Integration | Antar-komponen | Memvalidasi komunikasi |
| Contract | API boundary | Memastikan kontrak tetap konsisten |
| Runtime | Runtime adapter | Memvalidasi perilaku runtime |
| Platform | OS dan arsitektur | Memvalidasi integrasi platform |
| Compatibility | Extension ecosystem | Memvalidasi adapter eksternal |
| Security | Permission dan isolation | Memvalidasi batas keamanan |
| Performance | Resource consumption | Memvalidasi performa |
| E2E | User workflow | Memvalidasi alur lengkap |

Setiap layer memiliki test suite sendiri, tetapi dapat menggunakan fixture dan test data yang sama.

### 3.2 Test infrastructure components

UEE menyediakan komponen pengujian berikut:

- Test Runner.
- Test Orchestrator.
- Test Fixture Manager.
- Mock Host Services.
- Runtime Test Harness.
- Platform Test Harness.
- Compatibility Adapter Tests.
- Security Test Harness.
- Performance Benchmark Runner.
- Test Report Generator.

Test Runner bertanggung jawab mengeksekusi test case.

Test Orchestrator mengatur urutan pengujian, environment, dependency, dan hasil.

Test Harness menyediakan lingkungan terkontrol agar hasil pengujian dapat direproduksi.

---

## 4. Test Environment

### 4.1 Environment profiles

| Environment | Purpose |
|---|---|
| Unit | Isolated module testing |
| Mock | Testing dengan host service simulasi |
| Integration | Pengujian antar-komponen |
| Runtime Sandbox | Pengujian extension terisolasi |
| Platform Native | Pengujian pada OS sebenarnya |
| Compatibility Lab | Pengujian extension eksternal |
| Production-like | Pengujian mendekati penggunaan nyata |

Setiap environment harus memiliki konfigurasi yang dapat direproduksi.

### 4.2 Environment metadata

Setiap test execution mencatat:

- Engine version.
- Extension API version.
- Runtime version.
- Runtime adapter version.
- OS dan versi OS.
- CPU architecture.
- SDK version.
- Dependency version.
- Test suite version.
- Configuration profile.
- Test fixture version.

Metadata ini digunakan untuk membandingkan hasil pengujian lintas platform.

---

## 5. Unit Testing

Unit testing dilakukan pada setiap crate dan modul yang memiliki logika internal.

### 5.1 Core modules

Minimal mencakup:

- Extension registry.
- Extension lifecycle manager.
- Package validator.
- Dependency resolver.
- Permission manager.
- Authentication manager.
- Cookie manager.
- HTTP client.
- Storage service.
- Cache service.
- Error normalization.
- Event dispatcher.
- Logging dan metrics.
- Repository metadata parser.

### 5.2 Testing requirements

Unit test harus:

- Tidak membutuhkan jaringan eksternal.
- Tidak bergantung pada state pengguna.
- Menggunakan deterministic fixtures.
- Menguji valid dan invalid input.
- Menguji boundary conditions.
- Menguji error paths.
- Menguji concurrency apabila relevan.

Contoh:

```rust
#[test]
fn rejects_invalid_extension_id() {
    let result = validate_extension_id("../malicious");

    assert!(result.is_err());
}
```

Test di atas merupakan ilustrasi validasi identifier, bukan implementasi final API UEE.

---

## 6. Integration Testing

Integration testing memvalidasi komunikasi antar-komponen.

### 6.1 Required integration scenarios

| Scenario | Components |
|---|---|
| Install extension | Package Manager + Storage |
| Load extension | Lifecycle + Runtime |
| Invoke source | Runtime + Extension API |
| HTTP request | Runtime + HTTP Host Service |
| Cookie persistence | HTTP + Cookie Manager |
| Authentication | Auth Manager + Credential Vault |
| Storage isolation | Extension + Storage |
| Permission denial | Runtime + Permission Manager |
| Dependency installation | Resolver + Package Manager |
| Repository sync | Repository + Downloader |
| Extension update | Package Manager + Lifecycle |
| Runtime crash | Runtime Supervisor + Core |

### 6.2 Failure testing

Pengujian harus mencakup:

- Runtime crash.
- Network timeout.
- Invalid HTTP response.
- Storage unavailable.
- Dependency missing.
- Permission revoked during execution.
- Extension initialization failure.
- Cancellation during request.
- Package corruption.
- Repository unavailable.

Kegagalan extension tidak boleh menyebabkan seluruh engine berhenti beroperasi.

---

## 7. API Contract Testing

Contract testing memastikan seluruh implementasi mematuhi Extension API dan Host API.

### 7.1 Contract definition

Kontrak API menjadi sumber utama untuk:

- Request schema.
- Response schema.
- Error schema.
- Required fields.
- Optional fields.
- Nullability.
- Data type.
- Version compatibility.
- Lifecycle expectations.

Kontrak harus disimpan dalam format yang dapat digunakan oleh test generator.

Format yang dapat dipertimbangkan:

- JSON Schema.
- OpenAPI untuk REST API.
- Protobuf atau schema IDL untuk interface tertentu.
- Language-specific interface definitions.

Tidak semua internal Rust interface perlu dikonversi menjadi JSON Schema. Contract testing harus mengikuti batas komunikasi aktual.

### 7.2 Contract validation

Test harus memastikan:

- Field wajib selalu tersedia.
- Field optional memiliki perilaku yang konsisten.
- Enum tidak menghasilkan nilai tidak dikenal tanpa kebijakan fallback.
- Error code konsisten.
- Response sesuai schema.
- API tidak mengubah semantik tanpa versioning yang sesuai.

### 7.3 API compatibility

Setiap perubahan API harus melewati:

1. Schema comparison.
2. Breaking change detection.
3. Compatibility test.
4. Migration test.
5. SDK compatibility validation.

---

## 8. Runtime Conformance Testing

Setiap runtime adapter harus mengikuti perilaku minimum yang sama.

### 8.1 Runtime conformance requirements

| Capability | Expected behavior |
|---|---|
| Load | Extension dapat dimuat |
| Initialize | Lifecycle initialization konsisten |
| Invoke | API invocation berjalan |
| Context | RequestContext tersedia |
| HTTP | Host HTTP API dapat digunakan sesuai permission |
| Storage | Storage namespace terisolasi |
| Logging | Log dapat diteruskan ke host |
| Cancellation | Request dapat dibatalkan |
| Timeout | Batas waktu diterapkan |
| Error | Error dinormalisasi |
| Unload | Resource dibersihkan |
| Permission | Akses ilegal ditolak |

### 8.2 JavaScript runtime

QuickJS conformance suite mencakup:

- Module loading.
- Export resolution.
- Async function.
- Promise handling.
- Host API invocation.
- JSON serialization.
- Error propagation.
- Execution interruption.
- Memory limit.
- Timeout.
- Module isolation.

QuickJS tidak boleh dianggap kompatibel penuh dengan Node.js.

Test suite harus mengidentifikasi API yang tidak didukung, misalnya Node-specific modules atau browser-specific globals.

### 8.3 WebAssembly runtime

Wasmtime conformance suite mencakup:

- WASM module validation.
- Import/export resolution.
- WASI capability.
- Memory limits.
- Fuel consumption.
- Host function invocation.
- Execution interruption.
- Invalid module handling.
- Resource cleanup.

### 8.4 JVM runtime

JVM conformance suite mencakup:

- JAR loading.
- Classpath resolution.
- Classloader isolation.
- Dependency resolution.
- Method invocation.
- Exception propagation.
- Process termination.
- Resource limits.
- Runtime compatibility.

Android-specific JVM behavior harus memiliki test suite terpisah.

### 8.5 Cross-runtime consistency

Satu test fixture dapat dijalankan pada beberapa runtime untuk memvalidasi perilaku API yang sama.

Namun, test hanya berlaku pada fitur yang termasuk dalam capability profile bersama.

Fitur yang tidak didukung suatu runtime harus dilaporkan sebagai unsupported, bukan dianggap sebagai kegagalan implementasi tanpa melihat kontraknya.

---

## 9. Platform Compatibility Testing

### 9.1 Platform matrix

| Platform | Primary test |
|---|---|
| Windows x64 | Native library, IPC, filesystem |
| Windows ARM64 | ABI dan runtime validation |
| Linux x64 | Native library, permissions, IPC |
| Linux ARM64 | Architecture compatibility |
| Linux musl | Linking dan dependency compatibility |
| macOS Intel | Native library dan packaging |
| macOS ARM64 | Native library dan Apple Silicon |
| Android ARM64 | JNI, lifecycle, storage |
| Android ARMv7 | ABI compatibility jika didukung |
| iOS ARM64 | FFI, lifecycle, sandbox |
| iOS Simulator | Binding dan integration test |

Target platform yang belum memiliki native test runner tidak boleh diberi status fully supported hanya karena proses kompilasinya berhasil.

### 9.2 Platform-specific test cases

**Windows**
- DLL loading.
- Dynamic dependency resolution.
- Windows path handling.
- Named Pipe IPC.
- Credential storage.
- Process isolation.

**Linux**
- Shared library loading.
- glibc/musl compatibility.
- Unix Domain Socket.
- Filesystem permission.
- Process isolation.
- Secret service integration.

**macOS**
- dylib loading.
- Apple Silicon compatibility.
- Keychain integration.
- Sandbox behavior.
- Code signing dan notarization validation.

**Android**
- JNI lifecycle.
- Android storage restrictions.
- App lifecycle interruption.
- Background execution restrictions.
- Android Keystore integration.
- Native ABI loading.

**iOS**
- Swift binding.
- Native library loading.
- App lifecycle interruption.
- Keychain integration.
- Sandbox filesystem.
- Background execution restrictions.

---

## 10. Extension Compatibility Testing

UEE harus mendukung dua kategori extension:

1. Native UEE extensions.
2. Extensions dari ekosistem eksternal melalui compatibility adapter.

Pengujian kedua kategori tersebut tidak boleh disamakan.

### 10.1 Native extension tests

Memvalidasi:

- Manifest.
- API version.
- Runtime requirement.
- Dependencies.
- Permissions.
- Source metadata.
- Source methods.
- Content model.
- Error behavior.
- Lifecycle.

### 10.2 External ecosystem compatibility

Ekosistem yang dapat dievaluasi:

- Aniyomi.
- Tachiyomi-derived extensions.
- Mangayomi.
- CloudStream.
- Legado.
- Kotatsu.
- Sora.
- Ekosistem extension lain yang memiliki format atau host API terdokumentasi.

Nama tersebut merupakan target evaluasi, bukan klaim bahwa UEE sudah kompatibel.

Setiap ekosistem membutuhkan adapter dan test fixture masing-masing.

### 10.3 Compatibility levels

Gunakan klasifikasi berikut:

| Level | Meaning | Validation |
|---|---|---|
| L0 | Unsupported | Tidak dapat diproses |
| L1 | Package Compatible | Format package dapat dibaca |
| L2 | Runtime Compatible | Kode dapat dieksekusi |
| L3 | Host API Compatible | Host API utama tersedia |
| L4 | Functional Compatible | Fungsi utama berjalan |
| L5 | Platform Compatible | Teruji pada target platform |

Compatibility level harus diberikan per extension, adapter, runtime, dan platform.

Contoh:

```text
Extension: Example Source

Package: L1
Runtime: L2
Host API: L3
Functional: L4
Platform:
  Windows: L5
  Linux: L5
  Android: L4
  iOS: L2
```

Contoh di atas hanya menunjukkan format pelaporan.

### 10.4 Compatibility reports

Setiap compatibility test menghasilkan:

- Extension identity.
- Ecosystem identity.
- Adapter version.
- Runtime.
- Platform.
- Passed tests.
- Failed tests.
- Unsupported features.
- Known limitations.
- Compatibility level.
- Last tested version.

Compatibility report harus dapat dihasilkan dalam JSON dan format manusia yang mudah dibaca.

---

## 11. Golden Test Fixtures

UEE menggunakan golden fixtures untuk menjaga konsistensi hasil.

Fixture mencakup:

- Extension manifest.
- Metadata response.
- Search response.
- Popular list.
- Latest list.
- Media details.
- Chapter list.
- Page content.
- Video content.
- Text content.
- HTML content.
- Audio content.
- Error response.
- Authentication response.

Golden test membandingkan hasil aktual dengan expected result.

Perubahan hasil harus melalui review apabila mengubah perilaku kontrak.

Data fixture tidak boleh bergantung pada website eksternal yang sewaktu-waktu berubah.

Untuk HTTP integration test, gunakan mock server dan dataset lokal.

---

## 12. Security and Sandbox Testing

Pengujian keamanan mengikuti ADR-007.

### 12.1 Permission tests

Wajib memvalidasi:

- Permission granted.
- Permission denied.
- Permission revoked.
- Permission scope.
- Source isolation.
- Source instance isolation.
- Account isolation.
- Session-scoped permission.
- Permission escalation attempt.

### 12.2 Malicious extension tests

Test suite harus mencakup:

- Filesystem traversal.
- ZIP Slip.
- Decompression bomb.
- Symlink abuse.
- Unauthorized network access.
- SSRF attempt.
- Redirect credential leakage.
- Cookie leakage.
- Storage namespace escape.
- Excessive memory allocation.
- Infinite execution.
- Excessive concurrency.
- Malformed manifest.
- Invalid runtime module.
- Host API abuse.

### 12.3 Runtime isolation

QuickJS dan Wasmtime harus diuji terhadap batas resource masing-masing.

JVM dan native extension harus diuji melalui process isolation apabila dijalankan sebagai proses terpisah.

Test harus memastikan bahwa extension yang gagal tidak dapat merusak state extension lain atau host process.

Tidak ada runtime embedding yang boleh dianggap sebagai OS-grade security sandbox tanpa mekanisme isolasi tambahan.

---

## 13. Performance and Stress Testing

### 13.1 Performance metrics

Minimal mengukur:

- Engine initialization time.
- Runtime initialization time.
- Extension loading time.
- Source invocation latency.
- HTTP request overhead.
- Serialization overhead.
- Memory usage.
- CPU usage.
- Storage throughput.
- Concurrent extension capacity.
- Runtime cleanup time.

### 13.2 Benchmark scenarios

| Scenario | Measurement |
|---|---|
| Cold startup | Initial engine startup |
| Warm startup | Reused engine startup |
| Extension load | Load latency |
| JS invocation | Function call overhead |
| WASM invocation | Execution overhead |
| HTTP request | Request processing latency |
| Storage read/write | Storage performance |
| Concurrent sources | Parallel execution |
| Large content | Memory and serialization |
| Runtime churn | Repeated load/unload |

### 13.3 Stress testing

Stress test mencakup:

- Banyak extension aktif.
- Banyak source instance.
- Concurrent HTTP requests.
- Large response payload.
- Repeated initialization.
- Repeated cancellation.
- Repeated runtime crash.
- Long-running execution.
- Cache pressure.
- Storage quota exhaustion.

Performance threshold ditetapkan berdasarkan baseline pengukuran awal. Jangan menentukan angka target produksi sebelum tersedia benchmark pada hardware dan platform representatif.

---

## 14. Regression Testing

Setiap perubahan Core, API, runtime, atau binding harus memicu regression test yang relevan.

Regression suite mencakup:

- Previously fixed bugs.
- API behavior.
- Runtime lifecycle.
- Authentication.
- Cookie handling.
- Storage isolation.
- Package installation.
- Repository synchronization.
- Extension update.
- Permission enforcement.
- Platform bindings.

Bug yang pernah terjadi harus memiliki test case permanen apabila dapat direproduksi.

Regression tests tidak boleh dihapus hanya karena implementasi telah berubah.

---

## 15. End-to-End Testing

E2E testing mensimulasikan alur pengguna dari awal hingga akhir.

### 15.1 Installation workflow

```text
Add Repository
      |
Sync Repository
      |
Find Extension
      |
Download Package
      |
Verify Signature
      |
Install Extension
      |
Resolve Dependencies
      |
Initialize Runtime
      |
Register Sources
```

### 15.2 Source execution workflow

```text
Select Source
      |
Create Source Instance
      |
Check Permissions
      |
Invoke Search
      |
Receive Result
      |
Get Media Details
      |
Get Chapters
      |
Get Content
      |
Normalize Response
```

### 15.3 Failure workflow

E2E test harus memvalidasi:

- Repository offline.
- Invalid signature.
- Dependency missing.
- Runtime unavailable.
- Permission denied.
- Extension crash.
- Request cancellation.
- Update failure.
- Rollback.

Setiap workflow harus diuji pada standalone deployment dan minimal satu embedded deployment.

---

## 16. SDK Conformance Testing

Setiap SDK harus menjalankan test suite yang sama untuk API publiknya.

Contoh:

| SDK | Test Focus |
|---|---|
| C | Memory ownership dan ABI |
| Kotlin | JNI lifecycle dan coroutine integration |
| Swift | ARC dan async integration |
| Node.js | N-API lifecycle |
| Electron | Native loading dan IPC |
| Dart | FFI memory management |
| React Native | Native module lifecycle |
| Cordova | Plugin lifecycle |
| Capacitor | Plugin bridge |

### 16.1 Memory safety

Pengujian harus memastikan:

- Tidak terjadi double free.
- Tidak terjadi use-after-free.
- String ownership jelas.
- Callback tidak dipanggil setelah engine dihancurkan.
- Async task tidak menggunakan pointer yang sudah tidak valid.
- Cancellation membersihkan resource.
- Error tidak menyebabkan memory leak.

### 16.2 Async behavior

Semua SDK harus konsisten dalam:

- Request lifecycle.
- Completion callback.
- Cancellation.
- Timeout.
- Error mapping.
- Event subscription.
- Engine shutdown.

Perbedaan model async antarbahasa boleh dipertahankan selama semantik API-nya konsisten.

---

## 17. Test Data and Mock Services

UEE menyediakan mock services untuk:

- HTTP.
- Repository.
- Authentication provider.
- Cookie service.
- Storage.
- Credential vault.
- Runtime host API.
- Clock dan timezone.
- Platform capabilities.

Test fixture harus mendukung:

- Deterministic responses.
- Simulated latency.
- Network failures.
- Invalid responses.
- Redirect chains.
- Authentication expiration.
- Permission changes.

Pengujian yang menggunakan website sungguhan hanya digunakan sebagai optional external smoke test. Hasilnya tidak boleh menjadi satu-satunya dasar keberhasilan release.

---

## 18. Test Automation and CI Integration

Test pipeline mengikuti ADR-013.

### 18.1 Pull request pipeline

Wajib menjalankan:

- Formatting.
- Lint.
- Unit tests.
- Core integration tests.
- Contract tests.
- Security static checks.
- API compatibility checks.

### 18.2 Main branch pipeline

Tambahan:

- Cross-platform compilation.
- Runtime conformance.
- SDK build.
- Integration tests.
- Regression tests.
- Artifact validation.

### 18.3 Release candidate pipeline

Tambahan:

- Platform native tests.
- Full compatibility suite.
- Security sandbox tests.
- Performance benchmarks.
- E2E tests.
- SDK conformance.
- Release artifact verification.

### 18.4 Test result classification

| Status | Meaning |
|---|---|
| PASS | Seluruh assertion berhasil |
| FAIL | Assertion gagal |
| ERROR | Test tidak dapat dieksekusi |
| SKIPPED | Tidak dijalankan berdasarkan kebijakan |
| UNSUPPORTED | Capability memang tidak tersedia |
| FLAKY | Hasil tidak konsisten |

`UNSUPPORTED` dan `SKIPPED` tidak boleh otomatis dihitung sebagai `PASS`.

---

## 19. Test Reporting

Setiap test run harus menghasilkan:

- Test execution ID.
- Engine version.
- API version.
- Runtime version.
- Platform.
- Architecture.
- Test suite.
- Passed count.
- Failed count.
- Error count.
- Skipped count.
- Unsupported count.
- Execution duration.
- Failure details.
- Diagnostic logs.

Format output:

- JSON sebagai machine-readable result.
- JUnit XML untuk CI integration.
- HTML sebagai human-readable report.
- Optional SARIF untuk security/static analysis findings.

Test report dapat diintegrasikan dengan observability architecture ADR-012.

---

## 20. Compatibility Certification

UEE dapat menyediakan compatibility certification untuk adapter dan extension tertentu.

### 20.1 Certification status

| Status | Meaning |
|---|---|
| Experimental | Belum melalui conformance test |
| Testing | Sedang diuji |
| Compatible | Memenuhi kriteria minimum |
| Verified | Telah melewati test suite yang ditentukan |
| Deprecated | Tidak lagi direkomendasikan |
| Unsupported | Tidak didukung |

### 20.2 Certification scope

Certification harus menyebutkan secara eksplisit:

- Extension version.
- Adapter version.
- Engine version.
- Extension API version.
- Runtime.
- OS.
- Architecture.
- Test suite version.
- Known limitations.

Certification tidak boleh dianggap berlaku universal untuk semua versi extension atau semua platform.

---

## 21. Acceptance Criteria

ADR-014 dianggap terimplementasi apabila:

- [ ] Unit testing tersedia untuk seluruh modul Core utama.
- [ ] Integration test tersedia untuk lifecycle dan Host API.
- [ ] API contract test tersedia.
- [ ] Runtime conformance suite tersedia.
- [ ] JavaScript runtime memiliki conformance test.
- [ ] WASM runtime memiliki conformance test.
- [ ] JVM runtime memiliki conformance test apabila runtime tersebut diaktifkan.
- [ ] Platform compatibility test tersedia untuk target yang dinyatakan supported.
- [ ] Extension compatibility report dapat dihasilkan.
- [ ] Golden fixture tersedia untuk seluruh content model utama.
- [ ] Security test mencakup permission dan isolation.
- [ ] Performance benchmark dapat dijalankan.
- [ ] Regression test terintegrasi dengan CI.
- [ ] E2E test mencakup install hingga content retrieval.
- [ ] SDK conformance test tersedia.
- [ ] Test report tersedia dalam JSON dan JUnit XML.
- [ ] Unsupported capability tidak dilaporkan sebagai successful compatibility.
- [ ] Release candidate harus melewati quality gate.

---

## 22. Implementation Phases

### Phase 1 — Core Test Foundation

- Unit test.
- Test fixtures.
- Mock services.
- Integration test.
- Error handling tests.

### Phase 2 — API and Runtime Conformance

- Contract schemas.
- Extension API conformance.
- Host API conformance.
- QuickJS tests.
- Wasmtime tests.
- JVM tests jika runtime tersedia.

### Phase 3 — Platform and SDK Testing

- Windows.
- Linux.
- macOS.
- Android.
- iOS.
- C ABI.
- Kotlin.
- Swift.
- Node.js.
- Dart.

### Phase 4 — Compatibility Lab

- Compatibility adapter test harness.
- External ecosystem fixtures.
- Compatibility scoring.
- Compatibility report.
- Certification workflow.

### Phase 5 — Security and Performance

- Sandbox testing.
- Permission testing.
- Resource exhaustion testing.
- Stress testing.
- Benchmark baseline.

### Phase 6 — Release Quality Automation

- CI quality gates.
- E2E pipeline.
- Regression automation.
- Release candidate certification.
- Historical test reporting.

---

## 23. Final Decision Summary

UEE menggunakan layered testing architecture yang memisahkan pengujian logika internal, kontrak API, runtime, platform, SDK, security, performance, dan kompatibilitas extension.

Compatibility testing harus mengukur kemampuan aktual pada kombinasi Engine, Extension API, Runtime, Adapter, dan Platform tertentu.

UEE tidak akan mengklaim kompatibilitas penuh hanya karena extension berhasil dimuat atau dikompilasi. Setiap klaim kompatibilitas harus memiliki test evidence dan batas dukungan yang terdokumentasi.

**Status:** Proposed  
**Next ADR:** ADR-015 — Extension Developer Experience and Tooling

Dokumen berikutnya akan membahas pengalaman pengembang extension: CLI, project scaffolding, SDK, template, local development server, debugging, hot reload, manifest validation, simulator, testing utilities, dan proses publikasi extension.