# ADR-017 — Network, HTTP Client and Proxy Architecture

**Project:** Universal Extension Engine (UEE)  
**Version:** 1.0.0  
**Status:** Proposed  
**Decision Area:** Network Infrastructure

---

## 1. Context and Problem Statement

Universal Extension Engine (UEE) akan menjalankan extension melalui beberapa runtime berbeda, seperti JavaScript, WebAssembly, JVM, dan native process.

Setiap runtime memiliki kemampuan jaringan yang berbeda. Jika masing-masing runtime mengimplementasikan HTTP client, cookie management, autentikasi, proxy, dan download sendiri, akan muncul beberapa masalah:

- Perilaku HTTP tidak konsisten.
- Cookie dan session berpotensi tercampur.
- Permission enforcement sulit diterapkan secara menyeluruh.
- Penggunaan proxy tidak konsisten.
- Logging dan monitoring terfragmentasi.
- SSRF dan kebocoran credential lebih sulit dicegah.
- Pengelolaan koneksi dan resource menjadi tidak efisien.

UEE membutuhkan satu network service terpusat yang dapat digunakan oleh semua runtime melalui Host API.

## 2. Decision

UEE akan menggunakan **Centralized Network Service** yang dikelola Rust Core.

Semua request jaringan extension secara default harus melewati layanan ini.

Implementasi awal menggunakan:

- `reqwest` sebagai HTTP client tingkat tinggi.
- `hyper` sebagai fondasi HTTP apabila dibutuhkan kontrol tingkat rendah.
- `tokio` untuk asynchronous execution.
- `rustls` sebagai pilihan TLS implementation.
- `serde` untuk serialisasi model dan konfigurasi.
- `tracing` untuk observability.

Network Service tidak bergantung pada jenis runtime. Runtime hanya berinteraksi melalui Host API atau adapter yang sesuai.

Direct socket access tidak diberikan secara default kepada extension.

## 3. Architectural Components

Komponen utama:

1. **Network Service** — pintu masuk seluruh operasi jaringan.
2. **HTTP Client Manager** — pengelolaan client, connection pool, dan request.
3. **Request Policy Engine** — pemeriksaan permission dan kebijakan domain.
4. **Proxy Manager** — konfigurasi dan pemilihan proxy.
5. **DNS Resolver** — resolusi dan validasi alamat tujuan.
6. **TLS Manager** — validasi sertifikat dan konfigurasi TLS.
7. **Cookie Integration** — integrasi dengan Cookie Manager ADR-009.
8. **Authentication Integration** — integrasi credential dan token.
9. **Network Middleware Pipeline** — interceptor dan transformasi request.
10. **WebSocket Manager** — koneksi WebSocket.
11. **Download Manager** — streaming dan pengunduhan file.
12. **Network Diagnostics** — metrics, tracing, dan logging.

### 3.1 Request Flow

```text
Extension Runtime
       |
       v
Host Network API
       |
       v
Request Context
       |
       v
Permission Validation
       |
       v
Request Policy Engine
       |
       v
Middleware Pipeline
       |
       +---- Authentication
       +---- Cookie Manager
       +---- Headers / User-Agent
       +---- Cache
       +---- Proxy Selection
       +---- Rate Limiter
       |
       v
DNS Resolution and Validation
       |
       v
TLS Validation
       |
       v
HTTP Client Manager
       |
       v
Remote Server
       |
       v
Response Processing
       |
       +---- Cookie Updates
       +---- Cache Storage
       +---- Response Validation
       +---- Metrics / Tracing
       |
       v
Extension Runtime
```

Urutan middleware harus ditentukan secara eksplisit. Komponen keamanan seperti permission validation, destination validation, dan TLS verification tidak boleh dilewati oleh middleware extension.

## 4. Network API Abstraction

Extension tidak boleh bergantung pada implementasi `reqwest` atau detail internal Rust.

Host API menyediakan abstraksi request dan response.

### 4.1 Request Model

```typescript
interface HttpRequest {
  url: string;
  method: string;

  headers?: Record<string, string>;

  body?: RequestBody;

  timeout?: number;

  redirect?: RedirectPolicy;

  responseType?: "json" | "text" | "binary" | "stream";

  credentials?: CredentialPolicy;

  cache?: CachePolicy;
}
```

### 4.2 Request Body

```typescript
type RequestBody =
  | { type: "text"; value: string }
  | { type: "json"; value: unknown }
  | { type: "binary"; value: Uint8Array }
  | { type: "form"; value: Record<string, string> }
  | { type: "multipart"; value: MultipartPart[] };
```

### 4.3 Response Model

```typescript
interface HttpResponse<T = unknown> {
  status: number;
  statusText?: string;

  headers: Record<string, string>;

  data?: T;

  finalUrl: string;

  redirected: boolean;
}
```

Untuk response berukuran besar, API harus menyediakan streaming agar seluruh body tidak harus dimuat ke memori.

### 4.4 Host API Example

```typescript
const response = await host.http.request({
  url: "https://example.com/api/search",
  method: "GET",
  responseType: "json"
});
```

API juga menyediakan shortcut:

```typescript
host.http.get(url, options);
host.http.post(url, body, options);
host.http.download(url, options);
host.http.openStream(url, options);
```

Shortcut merupakan wrapper dari API request utama, bukan implementasi jaringan terpisah.

## 5. HTTP Client Architecture

### 5.1 Protocol Support

Dukungan protokol ditetapkan sebagai berikut:

| Protocol | Status |
|---|---|
| HTTP/1.1 | Required |
| HTTP/2 | Required |
| HTTP/3 | Optional |
| HTTPS | Required |
| WebSocket | Required |
| WebSocket Secure | Required |

HTTP/3 baru diaktifkan setelah stabilitas, kompatibilitas TLS, dan dukungan proxy diuji.

### 5.2 Connection Pooling

HTTP Client Manager harus mendukung:

- Connection pooling.
- Keep-alive.
- Reuse koneksi berdasarkan origin.
- Connection timeout.
- Idle connection timeout.
- Maximum connections per host.
- Maximum idle connections.
- DNS cache dengan kebijakan expiry.
- Connection cleanup.

Client dapat dibagi berdasarkan konfigurasi network policy, proxy, dan security context.

Jangan membuat HTTP client baru untuk setiap request apabila konfigurasi dan security context-nya sama.

### 5.3 Redirect Policy

Redirect harus diperiksa pada setiap hop.

Kebijakan:

- Maximum redirect count dapat dikonfigurasi.
- Redirect harus divalidasi ulang terhadap permission dan domain policy.
- Authorization dan credential tidak boleh otomatis diteruskan ke origin berbeda.
- Cookie mengikuti aturan domain dan path.
- Redirect menuju alamat terlarang harus diblokir.
- HTTPS ke HTTP downgrade harus ditolak secara default.

### 5.4 Retry Policy

Retry tidak boleh diterapkan secara sembarangan.

Default:

- GET dan HEAD dapat di-retry berdasarkan error dan kebijakan.
- PUT dan DELETE hanya dapat di-retry jika operasi serta implementasinya memenuhi idempotency requirements.
- POST tidak di-retry otomatis kecuali terdapat mekanisme idempotency key atau kebijakan eksplisit.
- Error autentikasi tidak boleh memicu retry tanpa batas.
- Timeout dan network interruption dapat dipertimbangkan untuk retry.
- Retry menggunakan exponential backoff dan jitter.

Retry harus menghormati `Retry-After` apabila tersedia.

## 6. Permission and Network Policy

Network Service wajib mengintegrasikan permission system ADR-007.

Permission terkait:

| Permission | Fungsi |
|---|---|
| `network.http` | HTTP dan HTTPS request |
| `network.websocket` | WebSocket connection |
| `network.download` | Download file |
| `network.custom_headers` | Custom request headers |
| `network.cross_origin` | Akses lintas origin sesuai policy |

### 6.1 Domain Restrictions

Extension dapat memiliki domain allowlist.

Contoh:

```json
{
  "networkPolicy": {
    "allowedDomains": [
      "example.com",
      "*.example.org"
    ],
    "allowSubdomains": true,
    "allowCrossOriginRedirect": false
  }
}
```

Aturan wildcard harus memiliki semantik yang jelas. `*.example.org` tidak otomatis berarti `example.org`.

### 6.2 Permission Enforcement

Pemeriksaan dilakukan pada:

- URL awal.
- DNS resolution.
- Setiap redirect.
- Perubahan origin.
- Proxy destination.
- WebSocket handshake.
- Download destination.

Extension tidak boleh mengubah policy secara langsung melalui request parameter.

## 7. DNS and SSRF Protection

DNS resolution merupakan bagian dari security boundary.

Network Service harus mencegah extension mengakses layanan internal atau alamat sensitif tanpa izin.

### 7.1 Blocked Destinations

Default policy memblokir:

- Loopback addresses.
- Private IPv4 ranges.
- IPv6 unique-local addresses.
- Link-local addresses.
- Cloud metadata endpoints.
- Internal hostnames.
- Multicast dan reserved addresses.

Pengecualian hanya diberikan melalui explicit trusted policy.

### 7.2 DNS Rebinding Protection

Network Service harus:

1. Resolve hostname.
2. Memeriksa seluruh hasil alamat IP.
3. Memastikan alamat sesuai destination policy.
4. Mengikat koneksi ke hasil resolusi yang telah divalidasi apabila memungkinkan.
5. Mengulangi pemeriksaan ketika DNS diperbarui.
6. Memvalidasi kembali setiap redirect.

Jangan hanya memvalidasi hostname lalu mempercayai hasil resolusi berikutnya.

### 7.3 IPv4 and IPv6

Network Service wajib mendukung keduanya.

Validasi alamat harus menggunakan parser dan klasifikasi IP yang benar, bukan pemeriksaan string sederhana.

## 8. TLS and Certificate Management

TLS verification harus aktif secara default.

Kebijakan:

- Sertifikat harus diverifikasi.
- Hostname verification wajib.
- Expired certificate ditolak.
- Invalid certificate chain ditolak.
- Insecure TLS mode tidak tersedia bagi extension production.
- Custom CA hanya dapat ditambahkan melalui konfigurasi host yang tepercaya.
- Certificate pinning bersifat opsional dan dikelola host.

Certificate pinning tidak boleh diterapkan secara sembarangan karena dapat menyebabkan extension gagal ketika sertifikat atau infrastruktur server berubah.

Tidak boleh ada opsi extension yang dapat mematikan TLS verification.

## 9. Proxy Architecture

Proxy Manager menyediakan konfigurasi proxy yang konsisten untuk semua runtime.

### 9.1 Supported Proxy Types

| Proxy | Status |
|---|---|
| HTTP Proxy | Required |
| HTTPS Proxy | Required |
| SOCKS5 | Planned / Optional |
| System Proxy | Platform-dependent |
| Custom Proxy | Supported through host configuration |

### 9.2 Proxy Scope

Proxy dapat dikonfigurasi pada beberapa tingkat:

1. Engine-wide.
2. Extension-wide.
3. Source-wide.
4. Source-instance-wide.

Prioritas konfigurasi:

```text
Source Instance
      |
      v
Source
      |
      v
Extension
      |
      v
Engine Default
```

Konfigurasi yang lebih spesifik dapat menggantikan konfigurasi yang lebih umum apabila policy mengizinkan.

### 9.3 Proxy Credentials

Credential proxy harus disimpan melalui Credential Vault ADR-009.

Ketentuan:

- Tidak disimpan dalam manifest.
- Tidak ditampilkan di log.
- Tidak diteruskan kepada extension tanpa permission khusus.
- Tidak digunakan untuk proxy lain secara otomatis.
- Tidak boleh menjadi open proxy.

### 9.4 Proxy DNS

Network Service harus memperhatikan perbedaan DNS resolution lokal dan remote melalui proxy.

Untuk SOCKS5, konfigurasi remote DNS harus didukung jika implementasi proxy menyediakan kemampuan tersebut. Validasi SSRF tetap wajib dan harus mempertimbangkan apakah destination dapat diverifikasi secara lokal atau melalui trusted proxy.

## 10. Cookie and Authentication Integration

Network Service tidak mengimplementasikan cookie store sendiri.

Seluruh cookie dikelola Cookie Manager ADR-009.

Request akan memperoleh cookie berdasarkan:

- Extension ID.
- Source ID.
- Source Instance ID.
- Account ID.
- Session ID.
- Domain dan path.
- Cookie security attributes.

Authentication Manager bertanggung jawab atas:

- Bearer token.
- API key.
- OAuth2 token.
- Credential reference.
- Session refresh.

### 10.1 Cross-Origin Protection

Ketika request berpindah origin:

- Authorization header harus dihapus secara default.
- Proxy credentials tidak boleh diteruskan ke remote server.
- Cookie harus mengikuti domain matching.
- Token hanya boleh digunakan sesuai authentication policy.
- Custom headers sensitif harus dievaluasi ulang.

Network Service tidak boleh mengasumsikan bahwa redirect masih berada dalam security context yang sama.

## 11. Middleware Pipeline

Network Service menyediakan middleware internal yang dapat dikomposisikan.

Urutan konseptual:

1. Request normalization.
2. Context and deadline validation.
3. Permission validation.
4. Domain and destination policy.
5. Rate limiting.
6. Authentication injection.
7. Cookie injection.
8. User-Agent and default headers.
9. Cache lookup.
10. Proxy selection.
11. DNS and TLS enforcement.
12. HTTP transport.
13. Response validation.
14. Cookie update.
15. Cache write.
16. Logging and metrics.

Middleware internal hanya dapat dimodifikasi oleh Core atau trusted host configuration.

Extension tidak diperbolehkan memasang middleware yang dapat melewati security checks.

## 12. WebSocket Architecture

WebSocket menggunakan WebSocket Manager yang terintegrasi dengan Network Service.

Fitur:

- Secure WebSocket.
- Permission validation.
- Origin and destination policy.
- Authentication policy.
- Cookie integration.
- Connection timeout.
- Idle timeout.
- Ping/pong.
- Reconnection policy.
- Message size limits.
- Connection quotas.
- Cancellation.

WebSocket harus menggunakan permission `network.websocket`.

Tidak semua proxy mendukung WebSocket secara konsisten. Ketidakcocokan harus menghasilkan error yang dapat diidentifikasi.

## 13. Download Manager

Download Manager bertanggung jawab atas pengunduhan file berukuran besar.

Fitur:

- Streaming download.
- HTTP Range.
- Resume interrupted download.
- Partial file handling.
- Checksum verification.
- Atomic finalization.
- Download cancellation.
- Progress reporting.
- Per-extension quota.
- Temporary storage management.

### 13.1 Download Lifecycle

```text
CREATED
   |
   v
QUEUED
   |
   v
CONNECTING
   |
   v
DOWNLOADING
   |
   +---- PAUSED
   |
   +---- RETRYING
   |
   v
VERIFYING
   |
   v
FINALIZING
   |
   v
COMPLETED
```

Terminal states:

- FAILED
- CANCELLED
- EXPIRED
- BLOCKED

### 13.2 Storage Integration

Download Manager menggunakan Blob Store ADR-010.

File sementara harus disimpan pada temporary namespace.

File baru dipindahkan ke lokasi final setelah validasi selesai.

Resume harus memvalidasi kembali remote resource, misalnya menggunakan ETag atau Last-Modified, agar potongan file dari versi berbeda tidak tergabung.

### 13.3 Progress API

```typescript
interface DownloadProgress {
  downloadId: string;

  receivedBytes: number;
  totalBytes?: number;

  percentage?: number;

  state: string;
}
```

Progress event dikirim melalui event system internal dan dapat diteruskan ke REST atau WebSocket pada standalone mode.

## 14. Rate Limiting and Resource Management

Network Service harus terintegrasi dengan scheduler dan resource manager ADR-016.

Batas dapat diterapkan pada:

- Engine.
- Runtime.
- Extension.
- Source.
- Source instance.
- Hostname.
- Proxy.
- Individual request.

Parameter yang dapat dikonfigurasi:

- Maximum concurrent requests.
- Maximum concurrent downloads.
- Requests per time window.
- Maximum response size.
- Maximum request body size.
- Maximum connection lifetime.
- Maximum queue length.

Nilai awal yang disarankan:

| Resource | Initial Limit |
|---|---:|
| Concurrent HTTP per extension | 5 |
| Concurrent requests per source instance | 3 |
| Concurrent downloads per extension | 2 |
| Maximum redirects | 10 |
| Default HTTP timeout | 30 seconds |
| Default connection timeout | 10 seconds |
| Maximum response body | 20 MiB |
| Maximum IPC request body | 10 MiB |

Angka tersebut merupakan baseline yang dapat dikonfigurasi, bukan batas universal untuk semua platform.

Streaming download memiliki kebijakan ukuran tersendiri berdasarkan storage quota dan host configuration.

## 15. Cache Integration

Network Service harus menggunakan Cache Architecture ADR-010.

Cache harus mempertimbangkan:

- HTTP Cache-Control.
- ETag.
- Last-Modified.
- Vary.
- Authorization context.
- Cookie context.
- Private response.
- No-store directive.

Cache tidak boleh membagikan response antar-account atau antar-source instance apabila security context berbeda.

Cache lookup dan cache write tetap melewati permission dan policy engine.

## 16. Platform Adapter

Network Service memiliki implementasi berbeda sesuai deployment target, tetapi mempertahankan kontrak Host API yang sama.

| Platform | Implementation |
|---|---|
| Windows | Rust native HTTP client |
| Linux | Rust native HTTP client |
| macOS | Rust native HTTP client |
| Android | Rust native library / platform adapter |
| iOS | Rust native library / platform adapter |
| Node.js | Native binding or daemon IPC |
| Electron | N-API or daemon IPC |
| Flutter | Dart FFI |
| React Native | Native module |
| Cordova | Native plugin |
| Browser | Browser Fetch API adapter |
| WASM Browser | Browser networking capabilities |

### 16.1 Embedded Mode

Embedded mode tidak boleh mewajibkan localhost HTTP server.

Runtime berkomunikasi dengan Network Service melalui:

- Typed Rust API.
- FFI.
- Native module.
- Runtime bridge.

### 16.2 Standalone Mode

Standalone mode dapat menyediakan:

- REST API.
- WebSocket API.
- IPC.
- CLI integration.

Remote network management API harus memiliki authentication dan authorization tersendiri.

### 16.3 Browser Limitations

Browser adapter tidak dapat menyediakan seluruh kemampuan native.

Contohnya:

- Browser CORS restrictions.
- Restricted access to cookies.
- Restricted custom headers.
- Browser-managed TLS.
- Limited proxy control.
- Browser-managed DNS.

UEE harus mendokumentasikan capability difference ini dan tidak menjanjikan parity penuh.

## 17. Offline and Network State

Network Service menyediakan status jaringan:

- ONLINE.
- OFFLINE.
- DEGRADED.
- UNKNOWN.

Status ini hanya indikator operasional, bukan jaminan bahwa server tertentu dapat diakses.

Offline mode harus tetap memungkinkan:

- Mengakses cache yang tersedia.
- Membaca extension metadata lokal.
- Mengelola extension yang telah terpasang.
- Mengakses konten yang tersimpan.
- Menjalankan operasi lokal yang tidak membutuhkan jaringan.

Request yang gagal karena offline harus menghasilkan error yang terstruktur.

## 18. Error Model

Semua network error dinormalisasi.

Contoh kategori:

| Error Code | Description |
|---|---|
| NETWORK_OFFLINE | Tidak tersedia koneksi jaringan |
| NETWORK_TIMEOUT | Request melewati deadline |
| NETWORK_DNS_FAILED | DNS resolution gagal |
| NETWORK_TLS_FAILED | TLS verification gagal |
| NETWORK_CONNECTION_FAILED | Koneksi gagal |
| NETWORK_REDIRECT_BLOCKED | Redirect melanggar policy |
| NETWORK_PERMISSION_DENIED | Permission tidak tersedia |
| NETWORK_DOMAIN_BLOCKED | Domain diblokir |
| NETWORK_DESTINATION_BLOCKED | IP atau destination diblokir |
| NETWORK_PROXY_FAILED | Proxy gagal |
| NETWORK_RATE_LIMITED | Request terkena rate limit |
| NETWORK_RESPONSE_TOO_LARGE | Response melewati batas |
| NETWORK_CANCELLED | Request dibatalkan |
| NETWORK_INVALID_RESPONSE | Response tidak valid |

Error internal tidak boleh mengekspos credential, token, cookie, atau detail jaringan sensitif.

## 19. Observability

Network Service menggunakan observability ADR-012.

Metrics minimum:

- Total HTTP requests.
- Successful requests.
- Failed requests.
- Request latency.
- Connection failures.
- DNS latency.
- TLS handshake failures.
- Redirect count.
- Retry count.
- Proxy usage.
- Active connections.
- Active downloads.
- Download throughput.
- Bytes transferred.
- Rate-limit events.

Tracing harus menghubungkan request dengan:

- Engine instance.
- Extension.
- Source instance.
- Request ID.
- Trace ID.
- Runtime.

Sensitive headers dan body tidak boleh dicatat secara default.

Header yang wajib di-redact mencakup:

- Authorization.
- Proxy-Authorization.
- Cookie.
- Set-Cookie.
- API keys.
- Token headers.

URL query parameters yang berpotensi memuat credential juga harus disamarkan.

## 20. Testing Strategy

Pengujian wajib mencakup:

### Unit Tests
- Request normalization.
- Header handling.
- Redirect policy.
- Retry policy.
- Domain matching.
- IP validation.
- Proxy selection.
- Rate limiter.

### Integration Tests
- HTTP/1.1.
- HTTP/2.
- TLS.
- Cookie integration.
- Authentication integration.
- Proxy authentication.
- WebSocket.
- Download resume.
- Cache integration.
- Offline mode.

### Security Tests
- SSRF.
- DNS rebinding.
- Redirect to private IP.
- IPv4 and IPv6 bypass.
- Cross-origin credential leakage.
- Cookie isolation.
- Proxy credential leakage.
- TLS downgrade.
- Invalid certificates.
- Response size exhaustion.
- Connection exhaustion.

### Platform Tests
- Windows.
- Linux.
- macOS.
- Android.
- iOS.
- Node.js.
- Electron.
- Flutter.
- React Native.
- Cordova.
- Browser adapter.

## 21. Implementation Phases

### Phase 1 — Core HTTP
- Centralized Network Service.
- HTTP/1.1 and HTTP/2.
- Request and response abstractions.
- Basic timeout and redirect handling.
- Permission integration.

### Phase 2 — Security and Sessions
- DNS and SSRF protection.
- TLS policy.
- Cookie Manager integration.
- Authentication Manager integration.
- Domain allowlist.

### Phase 3 — Proxy and Cache
- Proxy Manager.
- HTTP/HTTPS proxy.
- SOCKS5 optional support.
- Cache integration.
- Rate limiting.

### Phase 4 — Advanced Networking
- WebSocket.
- Streaming response.
- Download Manager.
- Resume and checksum verification.
- Progress events.

### Phase 5 — Cross-Platform Integration
- Native FFI.
- Node/Electron adapter.
- Dart adapter.
- React Native and Cordova adapters.
- Browser Fetch adapter.
- Platform conformance tests.

## 22. Acceptance Criteria

ADR-017 dapat dinyatakan implemented apabila:

1. Seluruh runtime utama dapat menggunakan Host Network API.
2. Embedded mode tidak membutuhkan localhost server.
3. Standalone mode dapat menyediakan network API melalui REST/IPC.
4. HTTP/1.1 dan HTTP/2 berjalan dengan benar.
5. Permission diterapkan pada setiap request.
6. DNS dan SSRF protections aktif.
7. Redirect tidak membocorkan credential lintas origin.
8. Cookie dan authentication terisolasi per source instance.
9. Proxy dapat dikonfigurasi sesuai scope.
10. TLS verification tidak dapat dimatikan oleh extension production.
11. Streaming download dan cancellation berfungsi.
12. Cache terintegrasi dengan ADR-010.
13. Request dan resource management terintegrasi dengan ADR-016.
14. Logging dan tracing terintegrasi dengan ADR-012.
15. Kegagalan network tidak menyebabkan host atau runtime lain ikut berhenti.
16. Browser adapter mendokumentasikan batasan platformnya.

## 23. Consequences

### Positive
- Satu implementasi jaringan untuk banyak runtime.
- Permission enforcement terpusat.
- Cookie dan authentication konsisten.
- Proxy lebih mudah dikelola.
- Resource usage dapat dikontrol.
- Observability lebih baik.
- Mengurangi risiko kebocoran credential.

### Negative
- Network Service menjadi komponen kritis.
- Implementasi awal lebih kompleks.
- Host API harus menangani streaming dan cancellation dengan benar.
- Browser memiliki keterbatasan yang tidak dapat dihilangkan oleh Rust Core.
- Native networking tidak boleh diasumsikan identik pada semua platform.

### Trade-offs

UEE memilih centralized networking daripada memberikan kebebasan akses socket kepada setiap extension. Fleksibilitas extension tetap tersedia melalui Host API dan permission yang dapat dikonfigurasi, tetapi security policy tetap dikendalikan oleh host.

---

## 24. Next Decision

**ADR-018 — Event System and Inter-Extension Communication**

Dokumen berikutnya akan menetapkan mekanisme event internal, komunikasi antarkomponen, komunikasi antar-source instance, subscription, event delivery, dan batasan komunikasi antar-extension agar tidak terjadi coupling langsung maupun kebocoran data.