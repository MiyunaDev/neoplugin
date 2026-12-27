# Universal Extension Engine (UEE)
## ADR-007 — Permission and Security Model

**Document Version:** 1.0.0  
**Status:** Proposed  
**Architecture:** Rust Core, Multi-Runtime  
**Scope:** Permission Management, Sandboxing, Isolation, Trust and Execution Security

---

# 1. Purpose

ADR-007 menetapkan model keamanan untuk seluruh extension yang dijalankan oleh Universal Extension Engine.

UEE harus mengasumsikan bahwa extension dapat berasal dari berbagai sumber dengan tingkat kepercayaan berbeda.

Tujuan utama:

- Membatasi akses extension terhadap host system.
- Mengontrol akses jaringan, storage, filesystem, dan authentication.
- Mencegah extension mengakses data extension lainnya.
- Menyediakan mekanisme persetujuan permission.
- Mengisolasi eksekusi extension.
- Membatasi penggunaan CPU, memori, dan resource lainnya.
- Menyediakan sistem trust level dan package verification.
- Menangani extension yang berperilaku tidak normal atau berbahaya.

Prinsip utama:

**Extension hanya mendapatkan akses yang secara eksplisit diberikan oleh engine, bukan akses yang secara otomatis tersedia dari runtime atau sistem operasi.**

# 2. Architectural Decision

UEE menggunakan kombinasi beberapa mekanisme keamanan:

1. Capability-based permission.
2. Runtime-level isolation.
3. Process-level isolation untuk runtime berisiko tinggi.
4. Per-extension data isolation.
5. Resource quotas.
6. Package integrity verification.
7. Runtime API enforcement.
8. Trust and provenance management.

Tidak ada satu mekanisme yang dianggap cukup untuk mengamankan seluruh jenis extension.

## 2.1 Security Architecture

```text
Application
    |
    v
UEE Security Gateway
    |
    +---- Extension Identity
    |
    +---- Trust Manager
    |
    +---- Permission Manager
    |
    +---- Resource Manager
    |
    +---- Runtime Supervisor
    |        |
    |        +---- JavaScript Sandbox
    |        +---- WASM Sandbox
    |        +---- JVM Process
    |        +---- Native Process
    |
    +---- Host API Gateway
             |
             +---- HTTP
             +---- Storage
             +---- Cookies
             +---- Authentication
             +---- Filesystem
             +---- Device Services
```

Seluruh akses yang dilindungi harus melewati Security Gateway atau enforcement point yang setara.

# 3. Security Principals

UEE membedakan beberapa identitas keamanan.

| Principal | Description |
|---|---|
| Application | Aplikasi yang menggunakan UEE |
| Extension | Paket extension terpasang |
| Source Instance | Instance source yang sedang digunakan |
| Runtime Process | Proses runtime yang menjalankan extension |
| User | Pemilik konfigurasi dan persetujuan permission |
| Repository | Sumber distribusi extension |
| Host Service | Layanan internal yang diberikan engine |

Setiap principal memiliki batas akses yang berbeda.

Extension tidak boleh memperoleh hak istimewa aplikasi hanya karena dijalankan melalui aplikasi tersebut.

# 4. Permission Model

## 4.1 Capability-Based Permission

UEE menggunakan permission berbasis capability.

Extension mendeklarasikan permission yang dibutuhkan di manifest. Engine kemudian memvalidasi, meminta persetujuan jika diperlukan, dan menerapkan pembatasan saat runtime.

Contoh:

```json
{
  "permissions": [
    "network.http",
    "storage.local",
    "authentication.cookies"
  ]
}
```

Deklarasi permission tidak berarti permission otomatis diberikan.

Permission yang disetujui pengguna harus tetap dibatasi oleh kebijakan engine dan sistem operasi.

## 4.2 Permission Categories

### A. Network Permissions

| Permission | Description |
|---|---|
| network.http | Melakukan HTTP request |
| network.websocket | Membuka WebSocket |
| network.download | Mengunduh resource |
| network.custom_headers | Menggunakan header HTTP khusus |
| network.cross_origin | Mengakses domain di luar kebijakan default |

Network access harus melalui HTTP Host API.

Extension tidak boleh membuat raw socket atau koneksi jaringan langsung kecuali terdapat permission khusus dan implementasi host yang secara eksplisit mendukungnya.

### B. Storage Permissions

| Permission | Description |
|---|---|
| storage.local | Membaca dan menulis storage extension |
| storage.cache | Mengelola cache extension |
| storage.persistent | Menyimpan data persisten |
| storage.export | Mengekspor data extension |
| storage.import | Mengimpor data extension |

Storage harus terisolasi berdasarkan extension dan source instance.

### C. Authentication Permissions

| Permission | Description |
|---|---|
| authentication.cookies | Mengakses cookie jar milik source |
| authentication.credentials | Menggunakan credential melalui host |
| authentication.oauth | Memulai OAuth flow |
| authentication.token | Mengelola token melalui host |

Credential tidak boleh dikembalikan kepada extension dalam bentuk yang tidak diperlukan.

### D. Filesystem Permissions

| Permission | Description |
|---|---|
| filesystem.read | Membaca file melalui host |
| filesystem.write | Menulis file melalui host |
| filesystem.export | Mengekspor file |
| filesystem.import | Mengimpor file |

Filesystem access harus menggunakan scoped path atau file handle yang diberikan oleh host.

Akses filesystem tidak boleh otomatis memberikan akses ke seluruh direktori pengguna.

### E. Media Permissions

| Permission | Description |
|---|---|
| media.search | Menjalankan pencarian |
| media.details | Mengambil detail media |
| media.chapters | Mengambil daftar chapter |
| media.content | Mengambil konten |
| media.download | Mengunduh konten |

Permission media dapat digunakan untuk mengontrol kemampuan aplikasi dan extension secara terpisah.

### F. System Permissions

Permission sistem bersifat sangat sensitif dan tidak diberikan kepada extension biasa.

Contoh kemungkinan permission:

- `system.process`
- `system.environment`
- `system.native_library`
- `system.device_info`

Permission ini hanya dapat tersedia melalui konfigurasi khusus dan implementasi host yang secara eksplisit mendukungnya.

UEE tidak boleh memberikan akses sistem hanya karena runtime tertentu secara teknis mampu melakukannya.

# 5. Permission Lifecycle

Permission memiliki siklus hidup:

```text
Manifest Declaration
        |
        v
Permission Validation
        |
        v
Risk Classification
        |
        v
User / Policy Approval
        |
        v
Permission Grant
        |
        v
Runtime Enforcement
        |
        v
Audit and Monitoring
        |
        v
Revocation
```

## 5.1 Permission States

| State | Description |
|---|---|
| DECLARED | Diminta oleh extension |
| PENDING | Menunggu persetujuan |
| GRANTED | Diberikan |
| DENIED | Ditolak |
| REVOKED | Dicabut |
| RESTRICTED | Dibatasi oleh kebijakan engine |

## 5.2 Permission Request

Contoh struktur permintaan:

```typescript
interface PermissionRequest {
  extensionId: string;

  permissions: Permission[];

  reason?: string;

  required: boolean;
}
```

Permission dapat dibedakan menjadi:

- Required: fitur utama extension tidak dapat berfungsi tanpa permission.
- Optional: fitur tertentu dinonaktifkan apabila permission tidak diberikan.

## 5.3 Permission Revocation

Pengguna atau administrator dapat mencabut permission kapan saja.

Ketika permission dicabut:

1. Engine memperbarui permission state.
2. Request baru yang membutuhkan permission tersebut ditolak.
3. Operasi aktif dihentikan jika memungkinkan.
4. Extension menerima error `PERMISSION_REVOKED`.
5. Event audit dibuat.

Extension tidak boleh tetap menggunakan akses yang sudah dicabut melalui cache permission lama.

# 6. Permission Scope

Permission tidak boleh hanya diberikan secara global.

UEE mendukung beberapa tingkat scope.

| Scope | Description |
|---|---|
| Extension | Berlaku untuk seluruh extension |
| Source | Berlaku untuk source tertentu |
| Source Instance | Berlaku untuk instance tertentu |
| Session | Berlaku selama sesi tertentu |
| Request | Berlaku untuk satu operasi tertentu |

Contoh:

Extension dapat memiliki akses HTTP secara umum, tetapi hanya source instance tertentu yang mendapatkan akses ke cookie authentication.

## 6.1 Domain Restriction

Untuk permission jaringan, engine sebaiknya mendukung pembatasan domain.

Contoh policy:

```json
{
  "permission": "network.http",
  "scope": "source_instance",
  "rules": {
    "allowedDomains": [
      "example.com",
      "api.example.com"
    ],
    "allowSubdomains": true
  }
}
```

Domain restriction harus diterapkan setelah validasi URL dan pada setiap redirect.

Engine perlu mencegah akses ke alamat internal atau metadata service melalui mekanisme SSRF protection.

Validasi harus mempertimbangkan:

- DNS resolution.
- IP address privat.
- Loopback.
- Link-local address.
- Redirect lintas domain.
- Perubahan DNS.
- IPv4 dan IPv6.

Jangan hanya mengandalkan pemeriksaan string hostname.

# 7. Runtime Isolation

Setiap runtime memiliki karakteristik keamanan yang berbeda.

UEE harus menggunakan kebijakan isolasi sesuai tingkat risiko runtime.

## 7.1 JavaScript Runtime

Implementasi awal menggunakan QuickJS melalui `rquickjs`.

Kebijakan:

- Tidak memberikan akses langsung ke filesystem.
- Tidak memberikan akses langsung ke environment variables.
- Tidak memberikan raw network access.
- Tidak mengekspos Node.js API secara otomatis.
- HTTP harus melalui Host API.
- Storage harus melalui Host API.
- Menetapkan memory limit.
- Menetapkan execution timeout.
- Menetapkan interrupt handler.
- Membatasi jumlah pekerjaan bersamaan.

QuickJS merupakan embedded runtime, bukan sandbox tingkat OS.

Untuk extension tidak tepercaya dengan risiko tinggi, gunakan process isolation tambahan.

## 7.2 WASM Runtime

Implementasi menggunakan Wasmtime.

Kebijakan:

- WASI capability harus dibatasi.
- Tidak memberikan filesystem access tanpa preopened directory yang terkontrol.
- Tidak memberikan network access secara otomatis.
- Membatasi memory.
- Membatasi execution fuel.
- Mengontrol host function yang diekspos.
- Menggunakan resource limit dan timeout.

WASM isolation mengurangi akses langsung terhadap host, tetapi keamanan tetap bergantung pada konfigurasi runtime dan host functions.

## 7.3 JVM Runtime

JVM tidak boleh dianggap aman hanya karena berjalan di virtual machine.

Kebijakan:

- Menjalankan extension dalam proses terpisah.
- Menggunakan IPC terkontrol.
- Membatasi environment variables.
- Membatasi filesystem access.
- Membatasi network access.
- Menggunakan OS-level process restrictions jika tersedia.
- Membatasi memory dan CPU.
- Menghentikan proses ketika melewati batas eksekusi.

Java Security Manager tidak boleh dijadikan fondasi desain baru karena mekanisme tersebut sudah deprecated dan dihapus dari JDK modern.

## 7.4 Native Runtime

Native extension memiliki risiko paling tinggi.

Kebijakan default:

- Tidak menjalankan native library pihak ketiga di dalam proses utama.
- Menggunakan subprocess isolation.
- Menggunakan IPC yang tervalidasi.
- Membatasi akses OS melalui mekanisme platform.
- Memverifikasi integritas binary.
- Menolak binary yang tidak sesuai target platform.

Native extension yang berjalan dalam proses utama hanya boleh digunakan melalui konfigurasi trusted deployment yang eksplisit.

# 8. Process Isolation

Untuk runtime yang membutuhkan isolasi proses, UEE menggunakan model supervisor.

```text
UEE Main Process
    |
    +---- Extension Supervisor
              |
              +---- Extension Process A
              |
              +---- Extension Process B
              |
              +---- Extension Process C
```

Setiap proses extension memiliki:

- Extension identity.
- Runtime identity.
- Permission context.
- Resource quota.
- IPC endpoint.
- Execution timeout.
- Lifecycle state.

## 8.1 IPC Security

IPC harus memiliki autentikasi dan otorisasi.

Ketentuan:

- Setiap proses memiliki identitas unik.
- IPC endpoint tidak boleh dapat diakses sembarang proses.
- Setiap request harus memiliki request ID.
- Payload harus divalidasi.
- Ukuran payload dibatasi.
- Method yang dapat dipanggil harus di-allowlist.
- Proses extension tidak boleh memanggil API internal secara langsung.

Untuk platform desktop:

- Windows: Named Pipes.
- Linux: Unix Domain Sockets.
- macOS: Unix Domain Sockets.

Untuk Android dan iOS, gunakan embedded runtime atau mekanisme platform yang sesuai.

# 9. Data Isolation

Data extension harus terisolasi secara default.

Struktur penyimpanan konseptual:

```text
UEE Data
    |
    +---- extensions/
    |       |
    |       +---- extension-a/
    |       |       |
    |       |       +---- metadata
    |       |       +---- storage
    |       |       +---- cache
    |       |       +---- cookies
    |       |
    |       +---- extension-b/
    |
    +---- runtime/
    |
    +---- repositories/
    |
    +---- security/
            |
            +---- permissions
            +---- trust
            +---- audit
```

Aturan:

- Extension A tidak dapat membaca storage Extension B.
- Source instance memiliki ruang data sendiri jika diperlukan.
- Cookie jar tidak dibagikan secara default.
- Cache tidak boleh mengekspos credential.
- Data sensitif harus dienkripsi sesuai kebutuhan dan platform.
- Penghapusan extension harus mengikuti kebijakan retensi data.

# 10. Resource Limits

Setiap extension harus memiliki resource quota.

Konfigurasi awal yang direkomendasikan:

| Resource | Default Policy |
|---|---|
| Memory | 64 MiB per JS/WASM instance |
| Execution timeout | 30 seconds per normal request |
| HTTP timeout | 30 seconds |
| HTTP response size | 20 MiB default |
| Concurrent requests | 5 per extension |
| Redirects | 10 per request |
| IPC payload | 10 MiB |
| Persistent storage | 50 MiB per extension |

Nilai tersebut adalah default awal, bukan batas universal.

Engine harus menyediakan konfigurasi berdasarkan platform, runtime, dan kebutuhan aplikasi.

Untuk operasi panjang seperti download, timeout harus menggunakan mekanisme terpisah dengan progress dan cancellation.

## 10.1 Resource Enforcement

Resource limit harus diterapkan pada dua tingkat:

**Runtime-level:**
- Memory limit.
- Execution timeout.
- Fuel limit untuk WASM.
- Interrupt handler untuk JavaScript.

**Process-level:**
- CPU quota jika tersedia.
- Memory limit OS.
- Process timeout.
- File descriptor limit.
- Process termination.

Tidak semua platform mendukung enforcement yang sama. Engine harus melaporkan tingkat perlindungan yang benar-benar tersedia.

# 11. Trust Model

UEE menggunakan trust classification untuk menentukan kebijakan eksekusi.

## 11.1 Trust Levels

| Level | Name | Description |
|---|---|---|
| 0 | Unknown | Asal paket tidak diketahui |
| 1 | Unverified | Paket dapat dibaca tetapi belum diverifikasi |
| 2 | Verified | Integritas paket telah diverifikasi |
| 3 | Trusted Repository | Berasal dari repository yang dipercaya |
| 4 | Administratively Trusted | Dipercaya melalui kebijakan administrator |

Trust level bukan pengganti permission.

Extension dari repository tepercaya tetap harus melewati permission enforcement.

## 11.2 Package Verification

UEE mendukung:

- SHA-256 package hash.
- Digital signature verification.
- Publisher identity.
- Repository provenance.
- Version verification.
- Manifest validation.
- Package integrity validation.

Contoh metadata provenance:

```json
{
  "publisher": "Example Developer",
  "repository": "https://example.org/uee-repository",
  "signature": {
    "algorithm": "Ed25519",
    "keyId": "publisher-key-01",
    "value": "BASE64_SIGNATURE"
  },
  "integrity": {
    "algorithm": "SHA-256",
    "value": "PACKAGE_HASH"
  }
}
```

Engine harus memverifikasi signature terhadap trusted public key yang terdaftar.

Hash hanya membuktikan integritas terhadap nilai pembanding. Hash tidak membuktikan siapa pembuat paket.

## 11.3 Signature Policy

- Signature tidak valid: paket ditolak.
- Signature tidak dikenal: paket ditandai unverified.
- Paket unsigned: dapat diizinkan melalui kebijakan instalasi manual.
- Publisher yang dicabut: paket ditolak atau dibatasi.
- Package yang berubah setelah verifikasi: wajib diverifikasi ulang.

# 12. Installation Security

Proses instalasi extension harus mengikuti tahapan:

```text
Package Download
      |
      v
Archive Validation
      |
      v
Path Traversal Check
      |
      v
Manifest Validation
      |
      v
Signature Verification
      |
      v
Integrity Verification
      |
      v
Permission Review
      |
      v
Installation
      |
      v
Runtime Registration
```

## 12.1 Archive Protection

Engine harus mencegah:

- ZIP Slip.
- Path traversal.
- Symbolic link abuse.
- Decompression bomb.
- File overwrite di luar direktori extension.
- Duplicate file entry yang ambigu.
- File dengan ukuran tidak wajar.
- Archive yang menyebabkan penggunaan disk berlebihan.

File yang diekstrak harus tetap berada dalam direktori instalasi yang sudah ditentukan.

# 13. Runtime Behavior Monitoring

Engine harus memantau perilaku extension.

Contoh aktivitas yang dapat dicatat:

- Permission request.
- HTTP request metadata.
- Storage access.
- Authentication operation.
- Runtime exception.
- Resource limit violation.
- Process crash.
- Extension timeout.
- Permission revocation.

Monitoring harus menghindari penyimpanan data sensitif secara tidak sengaja.

Contoh:

- Jangan mencatat password.
- Jangan mencatat token.
- Jangan mencatat seluruh cookie.
- Jangan mencatat isi response secara default.

## 13.1 Anomaly Handling

Engine dapat mendeteksi:

- Repeated timeout.
- Excessive memory usage.
- Excessive HTTP requests.
- Repeated permission violations.
- Runtime crash loop.
- Suspicious filesystem activity.

Tindakan yang tersedia:

- Emit warning.
- Suspend extension.
- Terminate runtime process.
- Disable extension.
- Require manual review.

Deteksi anomali tidak boleh otomatis dianggap sebagai bukti malware. Catat alasan dan bukti teknisnya.

# 14. Audit Log

UEE menyediakan audit log yang terpisah dari application log.

Struktur:

```typescript
interface SecurityAuditEvent {
  id: string;

  timestamp: string;

  extensionId: string;

  sourceInstanceId?: string;

  eventType:
    | "permission_granted"
    | "permission_denied"
    | "permission_revoked"
    | "network_access"
    | "storage_access"
    | "runtime_violation"
    | "package_verified"
    | "extension_suspended"
    | "extension_terminated";

  result: "success" | "denied" | "failed";

  details?: Record<string, unknown>;
}
```

Audit log harus:

- Memiliki timestamp.
- Memiliki extension identity.
- Menyimpan hasil operasi.
- Tidak menyimpan secret.
- Memiliki kebijakan retensi.
- Tidak dapat dimodifikasi oleh extension yang sedang diaudit.

# 15. Extension Security Policy

UEE menyediakan policy configuration.

Contoh:

```json
{
  "security": {
    "allowUnsignedExtensions": true,
    "requireSignatureForRepositories": true,
    "allowNativeExtensions": false,
    "defaultNetworkPolicy": "restricted",
    "defaultFilesystemPolicy": "deny",
    "maxConcurrentExtensions": 10,
    "isolateUntrustedExtensions": true
  }
}
```

Kebijakan ini dapat disesuaikan oleh aplikasi pemakai atau administrator.

Extension tidak boleh mengubah security policy milik engine.

# 16. Security API

SDK menyediakan API untuk memeriksa capability yang tersedia.

```typescript
interface SecurityAPI {
  hasPermission(
    permission: Permission
  ): Promise<boolean>;

  requestPermission(
    permission: Permission
  ): Promise<boolean>;

  getGrantedPermissions():
    Promise<Permission[]>;

  getTrustInformation():
    Promise<TrustInformation>;
}
```

Catatan:

- `hasPermission()` hanya membaca status yang berlaku.
- `requestPermission()` meminta persetujuan melalui host.
- Extension tidak dapat memberikan permission kepada dirinya sendiri.
- Persetujuan harus diproses oleh aplikasi atau kebijakan administrator.

# 17. Threat Model

UEE harus mempertimbangkan ancaman berikut.

| Threat | Mitigation |
|---|---|
| Malicious extension | Sandbox, permission enforcement |
| Data theft | Storage isolation, scoped credentials |
| SSRF | URL validation, DNS/IP policy |
| ZIP Slip | Safe archive extraction |
| Resource exhaustion | Quota and timeout |
| Runtime escape | Host API restriction, process isolation |
| IPC abuse | Authenticated IPC, request validation |
| Package tampering | Hash and signature |
| Dependency compromise | Provenance and dependency verification |
| Credential leakage | Secret isolation and redacted logs |
| Cross-extension access | Per-extension isolation |
| Malicious redirect | Redirect policy enforcement |

## 17.1 Out of Scope

UEE tidak menjamin perlindungan terhadap:

- Kernel compromise.
- Root atau administrator yang berbahaya.
- Sistem operasi yang sudah terkompromi.
- Kerentanan zero-day pada runtime atau dependency.
- Extension yang memiliki akses native penuh dan berjalan dengan hak istimewa pengguna.

Untuk risiko tersebut, perlindungan harus melibatkan mekanisme keamanan sistem operasi dan deployment environment.

# 18. Platform Security Considerations

| Platform | Recommended Isolation |
|---|---|
| Windows | Restricted process, Job Objects, Named Pipes |
| Linux | Process isolation, namespaces/seccomp where available |
| macOS | Separate process, sandbox profile where applicable |
| Android | App sandbox, embedded runtime restrictions |
| iOS | App sandbox, embedded runtime restrictions |
| Browser | Browser sandbox, remote API or WASM subset |
| Server | Process/container isolation where appropriate |

Implementasi platform-specific harus mempertimbangkan kemampuan dan batasan sistem operasi.

Jangan mengklaim sandbox OS-level apabila implementasi hanya membatasi API runtime.

# 19. Acceptance Criteria

ADR-007 dianggap siap untuk implementasi ketika:

- [ ] Manifest dapat mendeklarasikan permission.
- [ ] Permission memiliki state dan lifecycle.
- [ ] Permission dapat diberikan dan dicabut.
- [ ] Setiap Host API melakukan permission check.
- [ ] Network access memiliki domain restriction.
- [ ] SSRF protection tersedia.
- [ ] Storage terisolasi per extension.
- [ ] Cookie dan authentication terisolasi.
- [ ] JavaScript runtime memiliki execution dan memory limit.
- [ ] WASM runtime memiliki fuel dan memory limit.
- [ ] JVM runtime menggunakan process isolation.
- [ ] Native extension dinonaktifkan secara default.
- [ ] Package integrity dapat diverifikasi.
- [ ] Signature verification tersedia.
- [ ] Archive extraction aman.
- [ ] Resource quota dapat dikonfigurasi.
- [ ] Security audit log tersedia.
- [ ] Extension dapat disuspend atau dihentikan.
- [ ] Security policy dapat dikendalikan oleh host application.

# 20. Consequences

## Positive

- Mengurangi risiko extension berbahaya.
- Mencegah akses data antar-extension.
- Menyediakan kontrol permission yang konsisten.
- Memungkinkan penggunaan extension dari repository berbeda.
- Mendukung berbagai runtime tanpa menyamakan model keamanan internalnya.

## Trade-offs

- Implementasi runtime adapter menjadi lebih kompleks.
- Process isolation meningkatkan penggunaan resource.
- Permission management membutuhkan UI dari host application.
- Domain restriction dapat menyebabkan extension tertentu membutuhkan konfigurasi tambahan.
- Tidak semua platform mendukung tingkat isolasi yang sama.

# 21. Next Architecture Decisions

| ADR | Subject | Priority |
|---|---|---|
| ADR-008 | Repository and Registry System | High |
| ADR-009 | Authentication and Cookie Architecture | High |
| ADR-010 | Cache and Storage Architecture | High |
| ADR-011 | Runtime Dependency Resolution | Medium |
| ADR-012 | Logging and Monitoring | Medium |
| ADR-013 | Build and Release Pipeline | Medium |
| ADR-014 | Compatibility Testing Framework | High |

**Next step:** ADR-008 — Repository and Registry System.

ADR berikutnya akan mendefinisikan bagaimana extension ditemukan, didistribusikan, diperbarui, diverifikasi, dan dikelola dari repository lokal maupun remote.