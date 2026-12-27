# ADR-013 — Build and Release Pipeline

**Project:** Universal Extension Engine (UEE)  
**Document Type:** Architecture Decision Record  
**Version:** 1.0.0  
**Status:** Proposed  
**Category:** Build Infrastructure, Cross-Platform Distribution, CI/CD

---

## 1. Context

Universal Extension Engine (UEE) dirancang sebagai Rust-based extension engine yang dapat digunakan melalui beberapa model deployment:

1. Embedded native library.
2. Standalone executable atau service.
3. Language binding dan SDK.
4. Runtime adapter.
5. Extension package tooling.
6. CLI development tooling.

UEE harus mendukung berbagai platform dan arsitektur tanpa mengorbankan konsistensi API, keamanan distribusi, serta kompatibilitas antarversi.

Proses build tidak boleh hanya menghasilkan satu binary Rust. Pipeline harus mampu menghasilkan seluruh artefak yang diperlukan oleh aplikasi konsumen.

## 2. Decision

UEE akan menggunakan centralized build and release pipeline berbasis CI/CD dengan prinsip:

- Multi-target cross-compilation.
- Reproducible dan traceable builds.
- Artifact separation.
- Automated testing.
- ABI/API compatibility validation.
- Cryptographic signing.
- Versioned SDK distribution.
- Release channel promotion.
- Rollback dan artifact retention.

Setiap artefak harus memiliki identitas versi, target platform, arsitektur, runtime requirement, dan kompatibilitas API yang jelas.

---

## 3. Supported Build Targets

### 3.1 Desktop platforms

| Platform | Target | Architecture | Output |
|---|---|---|---|
| Windows | `x86_64-pc-windows-msvc` | x64 | DLL, EXE, LIB |
| Windows | `aarch64-pc-windows-msvc` | ARM64 | DLL, EXE, LIB |
| Linux | `x86_64-unknown-linux-gnu` | x64 | SO, executable |
| Linux | `aarch64-unknown-linux-gnu` | ARM64 | SO, executable |
| Linux | `x86_64-unknown-linux-musl` | x64 | SO, executable |
| Linux | `aarch64-unknown-linux-musl` | ARM64 | SO, executable |
| macOS | `x86_64-apple-darwin` | Intel | dylib, executable |
| macOS | `aarch64-apple-darwin` | Apple Silicon | dylib, executable |

Target di atas merupakan target yang direncanakan. Dukungan aktual tetap harus melewati validasi toolchain, dependency, dan integration test.

### 3.2 Android

| Target | Architecture | Output |
|---|---|---|
| `aarch64-linux-android` | ARM64 | `.so` |
| `armv7-linux-androideabi` | ARMv7 | `.so` |
| `i686-linux-android` | x86 | `.so` |
| `x86_64-linux-android` | x86_64 | `.so` |

Android menggunakan Android NDK dan Rust Android targets.

Artefak dapat didistribusikan melalui:

- Android native library.
- AAR package.
- Kotlin SDK.
- JNI binding.
- React Native native module.
- Cordova plugin.
- Capacitor plugin.

AAR bukan artefak yang dihasilkan Rust secara langsung. Packaging AAR menjadi tanggung jawab Android SDK packaging layer.

### 3.3 iOS

| Target | Architecture | Output |
|---|---|---|
| `aarch64-apple-ios` | ARM64 device | Static library |
| `aarch64-apple-ios-sim` | ARM64 simulator | Static library |
| `x86_64-apple-ios` | Intel simulator | Static library |

Artefak final dapat dikemas sebagai:

- XCFramework.
- Swift binding.
- C ABI library.
- Swift SDK.

Build iOS membutuhkan Apple toolchain dan SDK yang sesuai. Proses signing serta distribusi harus dijalankan melalui lingkungan macOS yang mendukung Apple Developer tooling.

---

## 4. Artifact Classification

Pipeline harus memisahkan hasil build berdasarkan tanggung jawabnya.

### 4.1 Core artifacts

Berisi implementasi utama Rust Core:

| Platform | Artifact |
|---|---|
| Windows | `.dll`, `.lib` |
| Linux | `.so`, `.a` |
| macOS | `.dylib`, `.a` |
| Android | `.so` |
| iOS | `.a`, XCFramework |

Core artifact tidak boleh memiliki ketergantungan terhadap UI framework seperti Flutter, Electron, React Native, atau Cordova.

### 4.2 Language binding artifacts

Binding merupakan lapisan integrasi antara Rust Core dan bahasa pemrograman konsumen.

| Integration | Distribution |
|---|---|
| C/C++ | Header + native library |
| Kotlin | Android library / AAR |
| Swift | XCFramework + Swift module |
| Node.js | N-API package |
| Electron | N-API package atau native subprocess |
| Dart | Dart FFI package |
| React Native | Native module package |
| Cordova | Plugin package |
| Capacitor | Capacitor plugin |
| Java | JNI wrapper |

Setiap binding harus menggunakan versi Core API yang kompatibel.

Tidak semua binding harus dibangun menggunakan UniFFI. Pemilihan mekanisme mengikuti kebutuhan target, misalnya JNI untuk integrasi JVM dan N-API untuk Node.js.

### 4.3 Standalone artifacts

Standalone mode menghasilkan aplikasi yang dapat dijalankan tanpa embedding ke aplikasi konsumen.

| Platform | Artifact |
|---|---|
| Windows | `.exe` |
| Linux | ELF executable |
| macOS | Mach-O executable / `.app` |
| Android | Optional service host |
| Server | Executable + configuration |

Standalone host dapat menyediakan REST API, WebSocket, IPC, dan CLI sesuai ADR-004.

### 4.4 Developer tooling

Developer tooling meliputi:

- `uee` CLI.
- Extension package validator.
- Extension manifest validator.
- Package signer.
- Repository index generator.
- Runtime diagnostic utility.
- Compatibility checker.
- SDK code generator.

Tooling harus dapat dirilis secara independen dari Core apabila perubahan tidak memengaruhi API kontraknya.

---

## 5. Build System

### 5.1 Rust workspace

UEE menggunakan Cargo Workspace untuk memisahkan komponen.

Struktur konseptual:

```text
uee/
├── Cargo.toml
├── Cargo.lock
├── crates/
│   ├── uee-core/
│   ├── uee-runtime/
│   ├── uee-runtime-js/
│   ├── uee-runtime-wasm/
│   ├── uee-runtime-jvm/
│   ├── uee-extension-api/
│   ├── uee-package/
│   ├── uee-repository/
│   ├── uee-security/
│   ├── uee-storage/
│   ├── uee-network/
│   ├── uee-ffi/
│   ├── uee-cli/
│   └── uee-server/
├── bindings/
│   ├── c/
│   ├── kotlin/
│   ├── swift/
│   ├── node/
│   └── dart/
├── sdks/
│   ├── typescript/
│   ├── react-native/
│   ├── cordova/
│   └── capacitor/
├── packaging/
│   ├── android/
│   ├── ios/
│   ├── windows/
│   ├── linux/
│   └── macos/
├── tools/
└── docs/
```

Struktur tersebut merupakan pemisahan logis. Implementasi dapat menyesuaikannya tanpa menggabungkan tanggung jawab Core dan binding.

### 5.2 Cargo profiles

Minimal menyediakan:

- `dev`: development build.
- `test`: test-oriented build.
- `release`: production build.
- `release-minimal`: ukuran binary dioptimalkan.
- `release-debug`: optimized build dengan debug symbols terpisah.

Contoh konfigurasi:

```toml
[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
strip = "symbols"
panic = "unwind"

[profile.release-debug]
inherits = "release"
debug = true
strip = "none"
```

Profil produksi harus divalidasi berdasarkan kebutuhan debugging dan performa. Jangan mengaktifkan stripping apabila artefak tersebut masih dibutuhkan untuk simbol diagnostik.

### 5.3 Cross-compilation

Cross-compilation menggunakan:

- Rust target triples.
- Target-specific linker.
- Platform SDK.
- C/C++ toolchain bila diperlukan.
- Environment configuration.
- Dependency compatibility validation.

Pipeline harus memeriksa bahwa dependency native mendukung target yang sedang dibangun.

Jangan menganggap semua crate Rust otomatis mendukung seluruh target.

---

## 6. Runtime Distribution

### 6.1 JavaScript Runtime

JavaScript runtime menggunakan QuickJS melalui `rquickjs`.

Distribusi dapat dilakukan dengan dua pendekatan:

1. Embedded runtime dalam native library.
2. Runtime module yang dibundel bersama standalone engine.

QuickJS dan host API UEE harus memiliki versi kompatibilitas yang terdokumentasi.

Node.js compatibility tidak boleh diasumsikan otomatis. Ekstensi yang menggunakan Node-specific API membutuhkan compatibility layer tersendiri.

### 6.2 WebAssembly Runtime

Wasmtime digunakan untuk menjalankan WASM extension dalam native UEE.

Hal yang perlu dibedakan:

- Wasmtime: runtime WASM untuk native host.
- Browser WebAssembly: runtime di lingkungan browser.
- WASI: interface system capability untuk modul WASM.

WASM extension untuk Wasmtime tidak otomatis kompatibel dengan browser.

### 6.3 JVM Runtime

JVM runtime memiliki kebutuhan distribusi tersendiri:

- JAR dependencies.
- Java runtime requirement.
- Classpath management.
- Runtime compatibility.
- Process isolation.

Untuk Android, penggunaan JVM runtime tidak berarti seluruh extension berbasis Java desktop dapat berjalan. Android API, class library, dan platform-specific dependency harus diperiksa secara terpisah.

JVM runtime juga dapat didistribusikan sebagai optional component agar pengguna tidak perlu mengunduh runtime yang tidak digunakan.

---

## 7. SDK Packaging

Setiap SDK harus memiliki versioning dan dependency declaration sendiri.

Contoh distribusi:

```text
@uee/core
@uee/node
@uee/electron
@uee/react-native
@uee/cordova
@uee/capacitor
```

```text
uee-android
uee-kotlin
uee-swift
uee-dart
uee-c
```

Nama di atas merupakan nama paket yang diusulkan.

### 7.1 SDK responsibilities

SDK bertugas menyediakan:

- Engine initialization.
- Extension management.
- Source discovery.
- Source invocation.
- Event subscription.
- Request cancellation.
- Error normalization.
- Data model mapping.
- Platform lifecycle integration.

SDK tidak boleh menduplikasi business logic yang seharusnya berada di Rust Core.

### 7.2 Generated bindings

Binding yang dihasilkan secara otomatis harus:

- Dibangun dari definisi API yang tervalidasi.
- Menggunakan versi API yang sama.
- Memiliki generated source metadata.
- Diuji terhadap native Core artifact.
- Tidak diedit manual tanpa mekanisme regenerasi.

Perubahan kontrak binding harus memicu compatibility test.

---

## 8. Node.js and Electron Distribution

Node.js dan Electron memiliki kebutuhan ABI yang berbeda dari library native biasa.

UEE dapat menggunakan:

**Option A — N-API**

Native module menggunakan Node-API untuk mengurangi ketergantungan terhadap versi internal Node.js ABI.

**Option B — Native subprocess**

Electron atau Node.js berkomunikasi dengan standalone UEE melalui IPC.

Keputusan awal:

- N-API menjadi pilihan untuk integrasi embedded.
- Subprocess menjadi fallback untuk integrasi yang membutuhkan isolasi lebih tinggi atau menghindari persoalan native module loading.
- Electron package harus menguji target Electron runtime yang didukung.
- Binary native harus sesuai dengan OS dan arsitektur target.

Native module tidak boleh diasumsikan kompatibel hanya karena versi Node.js-nya sama.

---

## 9. Artifact Naming and Versioning

Gunakan nama artefak yang konsisten.

Contoh:

```text
uee-core-1.0.0-windows-x86_64.dll
uee-core-1.0.0-linux-x86_64.so
uee-core-1.0.0-android-aarch64.so
uee-core-1.0.0-ios-universal.xcframework
uee-server-1.0.0-linux-x86_64
uee-cli-1.0.0-windows-x86_64.exe
```

Versi harus memisahkan tiga hal:

| Version | Purpose |
|---|---|
| Engine Version | Versi implementasi UEE |
| Extension API Version | Kontrak API untuk extension |
| Runtime Version | Versi runtime seperti QuickJS adapter atau Wasmtime integration |

Contoh:

```text
Engine: 1.4.0
Extension API: 1.2
JavaScript Runtime Adapter: 1.1.0
```

Perubahan Engine Version tidak selalu berarti Extension API Version berubah.

Extension API Version hanya berubah ketika kontrak API mengalami perubahan yang relevan.

---

## 10. CI/CD Pipeline

### 10.1 Pipeline stages

Pipeline utama:

```text
Source Checkout
      |
Dependency Validation
      |
Formatting and Lint
      |
Static Analysis
      |
Unit Tests
      |
Integration Tests
      |
ABI/API Compatibility Tests
      |
Cross-Platform Build
      |
Artifact Validation
      |
SBOM and Provenance
      |
Package and Sign
      |
Publish Candidate
      |
Release Approval
      |
Publish Release
```

### 10.2 Validation stages

| Stage | Validation |
|---|---|
| Formatting | `cargo fmt --check` |
| Lint | `cargo clippy` |
| Unit test | Cargo test |
| Integration | Core and runtime integration |
| Security | Dependency audit and secret scanning |
| ABI | C ABI compatibility |
| SDK | Binding compilation and tests |
| Package | Package integrity and metadata |
| Platform | Target-specific smoke tests |
| Release | Signature and checksum validation |

Cross-platform builds harus diuji menggunakan native runner apabila fitur atau toolchain target tidak dapat divalidasi secara memadai melalui cross-compilation saja.

### 10.3 CI platform

Pipeline dapat menggunakan:

- GitHub Actions.
- GitLab CI.
- Self-hosted runners.
- Dedicated macOS build runner.
- Dedicated Android build environment.

Build macOS dan iOS memerlukan runner macOS dengan toolchain Apple yang sesuai.

Self-hosted runner harus dipisahkan berdasarkan tingkat kepercayaan pekerjaan. Pull request dari sumber tidak tepercaya tidak boleh mendapatkan akses ke signing secrets.

---

## 11. Reproducible Builds and Supply Chain

Build harus dapat ditelusuri ke sumbernya.

Setiap release minimal menyimpan:

- Git commit hash.
- Release tag.
- Rust toolchain version.
- Cargo.lock.
- Dependency inventory.
- Target triple.
- Build configuration.
- Build timestamp.
- Build environment metadata.
- Artifact checksum.
- SBOM.
- Build provenance.

Gunakan format SBOM yang umum, seperti SPDX atau CycloneDX.

Build provenance dapat menggunakan format attestation yang kompatibel dengan ekosistem SLSA.

### 11.1 Dependency management

Persyaratan:

- Pin Rust toolchain.
- Commit `Cargo.lock` untuk aplikasi dan workspace binary.
- Audit dependency secara berkala.
- Hindari dependency yang tidak lagi dipelihara.
- Validasi lisensi dependency.
- Pisahkan dependency development dan production.
- Hindari dynamic dependency resolution saat release build.

Build cache boleh digunakan untuk mempercepat pipeline, tetapi artefak final harus dapat divalidasi secara independen dari cache tersebut.

---

## 12. Signing and Artifact Verification

### 12.1 Package signing

Extension package dan repository metadata mengikuti mekanisme trust ADR-008.

Gunakan:

- SHA-256 untuk checksum.
- Ed25519 untuk package signature.
- Publisher identity.
- Repository provenance.
- Key rotation.
- Revocation mechanism.

Checksum hanya membuktikan kesesuaian terhadap nilai checksum yang diketahui. Signature digunakan untuk memverifikasi autentisitas penandatangan.

### 12.2 Platform signing

| Platform | Signing |
|---|---|
| Windows | Authenticode |
| macOS | Developer ID + notarization |
| iOS | Apple code signing |
| Android | Android application signing |
| Linux | Package signature sesuai repository |

Signing key harus dikelola melalui secure CI secrets atau hardware-backed signing service.

Private key tidak boleh disimpan di repository.

### 12.3 Signing policy

- Development build boleh tidak ditandatangani untuk pengujian lokal.
- Alpha dan Beta harus memiliki checksum dan provenance.
- Stable release wajib melewati signing dan verification.
- Key rotation harus memiliki prosedur migrasi dan verifikasi.
- Release yang signature-nya tidak valid tidak boleh dipromosikan.

---

## 13. Release Channels

Mengikuti sistem kanal ADR-008.

| Channel | Purpose | Stability |
|---|---|---|
| Development | Build harian dan integrasi | Tidak dijamin |
| Alpha | Pengujian fitur awal | Eksperimental |
| Beta | Pengujian kandidat release | Relatif stabil |
| Stable | Penggunaan umum | Production |

### 13.1 Promotion workflow

```text
Development
    |
    v
Alpha
    |
    v
Beta
    |
    v
Stable
```

Promosi tidak dilakukan otomatis hanya berdasarkan umur release.

Setiap tahap membutuhkan quality gate.

**Alpha gate:**
- Build berhasil.
- Unit test berhasil.
- Tidak terdapat blocker yang diketahui.

**Beta gate:**
- Integration test berhasil.
- ABI/API compatibility valid.
- Tidak terdapat critical security issue.
- Platform target utama telah divalidasi.

**Stable gate:**
- Seluruh release test wajib berhasil.
- Signing valid.
- SBOM dan provenance tersedia.
- Release notes selesai.
- Upgrade dan rollback telah diuji.
- Tidak ada unresolved critical atau high severity issue yang belum mendapat keputusan risiko formal.

### 13.2 Rollback

Pipeline harus menyimpan artefak release sebelumnya.

Rollback mencakup:

- Binary rollback.
- SDK version rollback.
- Repository metadata rollback melalui mekanisme aman.
- Database migration compatibility.
- Runtime compatibility.

Rollback tidak boleh menghapus data pengguna secara otomatis.

---

## 14. SDK and Package Publication

Distribusi dapat dilakukan melalui beberapa registry.

| Artifact | Registry |
|---|---|
| Rust crates | crates.io / private registry |
| Node SDK | npm-compatible registry |
| Kotlin SDK | Maven repository |
| Swift SDK | Swift Package Manager |
| Dart SDK | pub.dev |
| React Native | npm-compatible registry |
| Cordova plugin | npm-compatible registry |
| Standalone binaries | GitHub Releases / self-hosted repository |
| Extension packages | UEE Repository |

Tidak semua paket harus dipublikasikan secara publik.

UEE harus mendukung private registry dan self-hosted distribution.

Setiap SDK release harus menunjuk pada rentang Core API yang didukung.

---

## 15. Compatibility and Deprecation Policy

Kompatibilitas harus diperiksa pada tiga tingkat:

1. Engine ↔ Extension API.
2. SDK ↔ Engine ABI.
3. Runtime Adapter ↔ Runtime Implementation.

### 15.1 Compatibility matrix

Setiap release harus menghasilkan compatibility matrix yang memuat:

- Engine version.
- Extension API version.
- Runtime adapter version.
- SDK version.
- Supported OS.
- Supported architecture.
- Minimum OS version.
- Required runtime dependencies.

### 15.2 Deprecation

API yang akan dihapus harus:

1. Diberi status deprecated.
2. Memiliki pengganti yang terdokumentasi.
3. Memiliki masa transisi.
4. Menghasilkan warning ketika digunakan.
5. Baru dihapus pada breaking API release.

Perubahan yang merusak kompatibilitas harus meningkatkan major version Extension API.

---

## 16. Build Cache and Artifact Retention

Pipeline menggunakan cache untuk:

- Cargo registry.
- Cargo build artifacts.
- Android NDK dependencies.
- SDK build outputs.
- Generated bindings.
- Packaging intermediates.

Cache harus dipisahkan berdasarkan target, toolchain, dan konfigurasi build.

Artifact retention policy:

| Artifact | Retention |
|---|---|
| Development | Retensi terbatas |
| Alpha | Retensi menengah |
| Beta | Retensi menengah/panjang |
| Stable | Dipertahankan |
| Signed release | Dipertahankan |
| SBOM/provenance | Dipertahankan bersama release |

Artefak yang sudah dipublikasikan tidak boleh diam-diam diganti dengan binary lain menggunakan versi yang sama.

Jika ada kesalahan pada release, buat release baru atau gunakan prosedur revocation yang terdokumentasi.

---

## 17. Security Requirements

Pipeline harus menerapkan:

- Protected branches.
- Mandatory review untuk release workflow.
- Dependency audit.
- Secret scanning.
- Build provenance.
- Artifact signing.
- Isolated signing environment.
- Least-privilege CI permissions.
- Restricted release credentials.
- Untrusted pull request isolation.
- Immutable release artifacts.

Tidak boleh ada signing secret yang dapat diakses oleh workflow dari fork atau pull request yang tidak tepercaya.

---

## 18. Offline and Self-Hosted Build Support

UEE dirancang agar dapat dibangun dalam lingkungan self-hosted.

Build environment dapat menggunakan:

- Local Cargo registry mirror.
- Cached dependencies.
- Preinstalled toolchain.
- Local SDK archives.
- Internal artifact repository.
- Offline package validation.

Pipeline offline harus tetap dapat melakukan integrity validation terhadap dependency yang sudah tersedia.

Namun, validasi revocation terbaru, metadata repository eksternal, dan layanan signing eksternal mungkin memerlukan konektivitas.

Offline build tidak boleh dianggap otomatis setara dengan verified release.

---

## 19. Consequences

### Positive

- Build konsisten untuk berbagai platform.
- Distribusi Core dan SDK terpisah.
- Perubahan API dapat dideteksi lebih awal.
- Artefak release dapat diverifikasi.
- Mendukung public dan private distribution.
- Mempermudah integrasi aplikasi pihak ketiga.
- Mendukung pengembangan self-hosted.

### Negative

- Infrastruktur CI/CD lebih kompleks.
- Cross-compilation membutuhkan toolchain khusus.
- iOS membutuhkan lingkungan Apple.
- SDK release menambah beban pemeliharaan.
- Signing dan provenance menambah tahapan release.
- Tidak seluruh target dapat diuji secara identik.

---

## 20. Implementation Phases

### Phase 1 — Core Build Infrastructure

- Cargo workspace.
- Rust toolchain pinning.
- Windows x64 build.
- Linux x64 build.
- Unit test.
- Release artifact generation.

### Phase 2 — Native Library Distribution

- C ABI.
- Windows DLL.
- Linux SO.
- macOS dylib.
- Header generation.
- ABI validation.

### Phase 3 — Mobile Targets

- Android ARM64.
- Android AAR.
- Kotlin binding.
- iOS ARM64.
- XCFramework.
- Swift binding.

### Phase 4 — Language SDK

- Node N-API.
- Dart FFI.
- React Native.
- Cordova.
- Capacitor.
- SDK integration testing.

### Phase 5 — Standalone Distribution

- Windows executable.
- Linux executable.
- macOS application packaging.
- CLI.
- Server distribution.
- Installer and upgrade mechanism.

### Phase 6 — Secure Release Infrastructure

- Signing.
- SBOM.
- Build provenance.
- Release channels.
- Artifact verification.
- Automated promotion.
- Rollback validation.

---

## 21. Acceptance Criteria

ADR-013 dianggap terimplementasi apabila:

- [ ] Rust Core berhasil dibangun untuk Windows dan Linux.
- [ ] Build menghasilkan native library yang dapat dipanggil melalui C ABI.
- [ ] ABI compatibility test tersedia.
- [ ] Standalone executable berhasil dijalankan.
- [ ] Android native build berhasil.
- [ ] iOS build berhasil pada Apple toolchain yang sesuai.
- [ ] Minimal satu SDK berhasil menginisialisasi Core.
- [ ] SDK dan Core memiliki compatibility metadata.
- [ ] CI menjalankan formatting, lint, unit test, dan integration test.
- [ ] Release menghasilkan checksum dan SBOM.
- [ ] Stable release memiliki signature yang valid.
- [ ] Alpha, Beta, dan Stable memiliki promotion gate.
- [ ] Release sebelumnya dapat dipulihkan melalui mekanisme rollback.
- [ ] Build dapat direproduksi atau diverifikasikan berdasarkan provenance.
- [ ] Dependency dan signing secrets dikelola secara aman.

---

## 22. Final Decision Summary

UEE menggunakan centralized multi-platform build pipeline dengan Cargo Workspace sebagai fondasi utama.

Rust Core dibangun menjadi native library untuk embedded deployment dan executable untuk standalone deployment. Setiap bahasa atau framework menggunakan binding serta SDK yang sesuai, tanpa mengubah tanggung jawab inti Rust Core.

Release dikelola melalui kanal Development, Alpha, Beta, dan Stable. Setiap artefak wajib memiliki metadata versi, checksum, provenance, dan mekanisme verifikasi yang sesuai dengan tingkat distribusinya.

**Status:** Proposed  
**Next ADR:** ADR-014 — Compatibility and Testing Framework

Dokumen selanjutnya akan menetapkan strategi pengujian lintas runtime dan platform, compatibility test untuk berbagai ekosistem extension, conformance suite, regression testing, sandbox testing, serta pengujian integrasi antar-SDK.