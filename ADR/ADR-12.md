# ADR-012 — Logging and Monitoring Architecture

**Project:** Universal Extension Engine (UEE)  
**Document Type:** Architecture Decision Record  
**ADR Number:** 012  
**Version:** 1.0.0  
**Status:** Proposed  
**Date:** 2026-11-28  
**Depends on:** ADR-001, ADR-003, ADR-004, ADR-006, ADR-007, ADR-008, ADR-009, ADR-010, ADR-011

---

## 1. Context

Universal Extension Engine menjalankan banyak komponen dengan karakteristik berbeda:

- Rust Core.
- Extension Manager.
- Runtime Manager.
- JavaScript Runtime.
- WebAssembly Runtime.
- JVM Runtime.
- Native Runtime Adapter.
- HTTP Host Service.
- Authentication Manager.
- Repository Manager.
- Dependency Resolver.
- Storage Service.
- IPC dan FFI Bridge.

Setiap komponen menghasilkan informasi operasional yang diperlukan untuk debugging, troubleshooting, performance analysis, dan security auditing.

Tanpa sistem observability terpusat, beberapa masalah dapat muncul:

1. Error dari extension sulit dibedakan dengan error dari Core.
2. Kegagalan runtime dapat menyebabkan informasi diagnosis hilang.
3. Request yang melewati beberapa service sulit ditelusuri.
4. Extension dapat menghasilkan log dalam jumlah tidak terkendali.
5. Credential, cookie, token, atau data pengguna dapat bocor melalui log.
6. Tidak ada cara konsisten untuk mengetahui extension mana yang mengalami timeout atau crash.
7. Embedded dan Standalone Mode memiliki mekanisme logging yang berbeda.
8. Host application membutuhkan informasi operasional tanpa harus mengakses internal Core.

UEE membutuhkan observability architecture yang konsisten untuk semua deployment dan runtime.

## 2. Decision Summary

UEE akan menggunakan centralized observability architecture dengan tiga komponen utama:

- **Logging:** Structured event dan diagnostic information.
- **Metrics:** Pengukuran performa, resource usage, dan operational state.
- **Tracing:** Penelusuran alur request lintas service dan runtime.

Selain itu, UEE akan memiliki **Security Audit Trail** yang dipisahkan dari operational logging.

Keputusan utama:

- Internal logging menggunakan Rust `tracing`.
- Structured log menggunakan format JSON sebagai format interoperabilitas.
- Setiap request memiliki correlation ID.
- Extension memiliki log namespace dan quota tersendiri.
- Runtime memiliki crash dan failure reporting.
- Sensitive information harus melalui redaction.
- Metrics menggunakan bounded labels untuk menghindari cardinality explosion.
- Trace context dapat diteruskan melalui IPC dan runtime adapters.
- Embedded Mode dapat mengirim diagnostic event melalui callback atau host API.
- Standalone Mode dapat mengekspos observability melalui REST, WebSocket, atau exporter.
- Exporter eksternal bersifat opsional.
- Observability failure tidak boleh menghentikan operasi utama UEE.

---

## 3. Observability Domains

UEE membagi observability menjadi empat domain.

### 3.1. Operational Logging

Mencatat aktivitas operasional sistem.

Contoh:

- Engine initialization.
- Extension installation.
- Runtime initialization.
- Dependency resolution.
- HTTP request failure.
- Storage operation failure.
- Extension execution error.
- Runtime shutdown.

Operational logging digunakan untuk diagnosis dan troubleshooting.

### 3.2. Metrics

Mencatat nilai numerik yang menggambarkan kondisi sistem.

Contoh:

- Active extension count.
- Runtime memory usage.
- HTTP request latency.
- Cache hit ratio.
- Extension execution duration.
- Error rate.
- Queue length.
- Storage utilization.

Metrics digunakan untuk monitoring dan performance analysis.

### 3.3. Distributed Tracing

Mencatat perjalanan sebuah operasi melewati beberapa komponen.

Contoh:

```text
Host Application
      |
      v
Extension API
      |
      v
Runtime Manager
      |
      v
JavaScript Runtime
      |
      v
HTTP Host Service
      |
      v
Remote Source
      |
      v
Storage Service
```

Tracing membantu mengidentifikasi komponen yang menyebabkan latency atau kegagalan.

### 3.4. Security Audit Trail

Mencatat tindakan yang memiliki konsekuensi keamanan.

Contoh:

- Permission granted.
- Permission revoked.
- Credential access.
- Extension installation.
- Package signature failure.
- Repository trust change.
- Authentication session revoked.
- Native extension execution.
- Administrative configuration change.

Audit trail berbeda dari operational logging karena memiliki kebutuhan integritas dan retensi yang lebih ketat.

---

## 4. Architecture Overview

### 4.1. Core Components

UEE menyediakan komponen:

1. **Logging Facade**
   - Interface logging yang digunakan seluruh komponen.
2. **Log Collector**
   - Mengumpulkan event dari Core dan runtime.
3. **Trace Context Manager**
   - Mengelola trace dan span identifiers.
4. **Metrics Registry**
   - Mengelola metric instruments.
5. **Runtime Diagnostic Adapter**
   - Mengambil informasi error dari runtime.
6. **Redaction Engine**
   - Menyensor informasi sensitif.
7. **Audit Logger**
   - Menyimpan security audit events.
8. **Diagnostic Buffer**
   - Menampung event sebelum dikirim atau ditulis.
9. **Exporter Manager**
   - Mengirim data ke file, host application, atau observability backend.
10. **Retention Manager**
    - Mengelola batas ukuran dan masa penyimpanan.

### 4.2. Logical Architecture

```text
Rust Core
   |
   +--------------------+
   |                    |
   v                    v
Logging Facade      Metrics Registry
   |                    |
   v                    |
Log Collector            |
   |                    |
   +----------+---------+
              |
              v
       Trace Context Manager
              |
              v
        Redaction Engine
              |
       +------+-------+
       |              |
       v              v
Operational       Audit Logger
Logging                |
       |               v
       |          Audit Storage
       |
       v
Exporter Manager
       |
 +-----+-----------+
 |                 |
 v                 v
Local Storage   External Exporter
```

Diagram ini menggambarkan alur log dan metrics secara konseptual. Implementasi internal dapat menggunakan channel, buffer, atau backend berbeda.

---

## 5. Structured Logging

### 5.1. Logging Format

UEE menggunakan structured logging.

Format internal dapat berupa typed Rust event, sedangkan format interoperabilitas menggunakan JSON.

Contoh:

```json
{
  "timestamp": "2026-11-28T14:00:00Z",
  "level": "ERROR",
  "target": "uee.runtime.javascript",
  "message": "Extension execution failed",
  "engine_instance_id": "engine-001",
  "extension_id": "com.example.extension",
  "source_instance_id": "source-001",
  "request_id": "req-001",
  "trace_id": "trace-001",
  "error_code": "EXTENSION_EXECUTION_FAILED"
}
```

Contoh tersebut hanya ilustrasi struktur. Identifier produksi harus menggunakan mekanisme unik dan tidak boleh mengandung informasi personal.

### 5.2. Required Fields

Log event dapat memiliki field berikut:

| Field | Description |
|---|---|
| `timestamp` | Event timestamp |
| `level` | Severity level |
| `target` | Component identifier |
| `message` | Human-readable message |
| `engine_instance_id` | Engine instance |
| `extension_id` | Related extension |
| `source_instance_id` | Related source instance |
| `request_id` | Request correlation |
| `trace_id` | Distributed trace |
| `span_id` | Current span |
| `error_code` | Normalized error identifier |
| `runtime` | Runtime type |
| `platform` | Platform identifier |

Field yang tidak relevan boleh dihilangkan.

### 5.3. Log Levels

UEE menggunakan severity level:

| Level | Purpose |
|---|---|
| TRACE | Detailed execution diagnostics |
| DEBUG | Development and troubleshooting |
| INFO | Normal operational events |
| WARN | Unexpected but recoverable condition |
| ERROR | Operation failure |
| FATAL | Critical process-level failure |

`FATAL` merupakan klasifikasi konseptual. Implementasi tidak boleh menganggap setiap fatal extension error sebagai alasan menghentikan host process.

### 5.4. Logging Targets

Target logging menggunakan hierarchical naming.

Contoh:

```text
uee.core
uee.extension.manager
uee.runtime
uee.runtime.javascript
uee.runtime.wasm
uee.runtime.jvm
uee.http
uee.auth
uee.repository
uee.dependency
uee.storage
uee.security
uee.ipc
```

Host application dapat mengatur log level per target.

---

## 6. Extension Logging API

Extension dapat menghasilkan log melalui Host API.

### 6.1. API Specification

```typescript
type LogLevel =
  | "trace"
  | "debug"
  | "info"
  | "warn"
  | "error";

interface ExtensionLogger {
  trace(message: string, fields?: Record<string, unknown>): void;

  debug(message: string, fields?: Record<string, unknown>): void;

  info(message: string, fields?: Record<string, unknown>): void;

  warn(message: string, fields?: Record<string, unknown>): void;

  error(message: string, fields?: Record<string, unknown>): void;
}
```

### 6.2. Logging Rules

- Extension hanya dapat menghasilkan log dalam namespace sendiri.
- Extension tidak dapat mengubah log level Core.
- Extension tidak dapat membaca log extension lain.
- Extension tidak dapat menulis ke security audit trail.
- Log fields harus divalidasi dan dibatasi.
- Log message tidak boleh digunakan untuk mengirim data arbitrer tanpa batas.
- Runtime harus menerapkan quota terhadap log output.

### 6.3. Log Rate Limiting

UEE harus membatasi jumlah log dari masing-masing extension.

Jika extension menghasilkan log secara berlebihan:

1. Log tetap diproses sampai batas tertentu.
2. Excess log dapat di-drop atau di-sample.
3. UEE mencatat event `logging.rate_limited`.
4. Host application dapat menerima diagnostic warning.

Log flood tidak boleh menghabiskan memory atau storage engine.

---

## 7. Correlation and Trace Context

### 7.1. Request ID

Setiap operasi yang dimulai dari host application atau external API memiliki `request_id`.

Contoh:

```text
request_id = req-unique-identifier
```

Request ID digunakan untuk menghubungkan log dari satu operasi.

### 7.2. Trace ID and Span ID

UEE menggunakan konsep distributed tracing:

- `trace_id`: Identitas satu rangkaian operasi.
- `span_id`: Identitas satu unit pekerjaan.
- `parent_span_id`: Hubungan dengan span sebelumnya.

Contoh:

```text
Trace: Search Media
|
+-- Span: Extension Invocation
|   |
|   +-- Span: JavaScript Execution
|       |
|       +-- Span: HTTP Request
|       |
|       +-- Span: Response Parsing
|
+-- Span: Result Normalization
|
+-- Span: Cache Write
```

### 7.3. Context Propagation

Trace context harus dapat diteruskan melalui:

- Internal Rust service calls.
- Tokio task boundaries.
- FFI invocation.
- Runtime adapters.
- IPC.
- HTTP Host Service.
- Background task.

Context propagation tidak boleh bergantung pada global mutable state.

### 7.4. Cross-Process Tracing

Untuk JVM dan native runtime yang berjalan dalam subprocess, trace context diteruskan melalui IPC metadata.

External HTTP tracing menggunakan standar W3C Trace Context apabila sesuai.

UEE tidak boleh mengirim internal identifiers ke server eksternal secara otomatis. Outbound propagation harus dikontrol oleh policy dan konfigurasi.

---

## 8. Metrics Architecture

### 8.1. Metrics Categories

Metrics dibagi menjadi:

**Engine Metrics**
- Engine uptime.
- Active extensions.
- Active runtimes.
- Engine memory usage.
- Background task count.

**Extension Metrics**
- Execution count.
- Execution duration.
- Error count.
- Timeout count.
- Active source instance count.

**Runtime Metrics**
- Runtime initialization duration.
- Runtime memory usage.
- Runtime crash count.
- Runtime restart count.
- Active execution count.

**HTTP Metrics**
- Request count.
- Response status distribution.
- Request latency.
- Timeout count.
- Retry count.
- Download throughput.

**Storage Metrics**
- Storage usage.
- Cache hit ratio.
- Cache miss ratio.
- Read/write latency.
- Eviction count.
- Quota rejection count.

**Dependency Metrics**
- Resolution duration.
- Download duration.
- Installation failure count.
- Dependency conflict count.
- Cache reuse count.

### 8.2. Metric Types

UEE mendukung:

| Type | Use |
|---|---|
| Counter | Cumulative event count |
| Gauge | Current value |
| Histogram | Distribution of values |
| Observable Gauge | Value collected from external runtime |

Contoh metric names:

```text
uee_engine_uptime_seconds
uee_extension_execution_total
uee_extension_execution_duration_seconds
uee_extension_errors_total
uee_runtime_memory_bytes
uee_http_requests_total
uee_http_request_duration_seconds
uee_storage_bytes
uee_cache_hits_total
uee_cache_misses_total
uee_dependency_resolution_duration_seconds
```

### 8.3. Label Cardinality

Metric labels harus dibatasi.

Jangan menggunakan:

- Full URL.
- Request ID.
- Trace ID.
- User ID.
- Arbitrary extension-generated strings.
- Dynamic error messages.

Extension ID dapat digunakan jika jumlah extension dibatasi dan cardinality budget diperhitungkan.

Untuk deployment dengan banyak extension, metric dapat diagregasi berdasarkan runtime, platform, dan status tanpa extension-specific label.

Detailed per-extension information lebih tepat disimpan pada structured logs dan traces.

### 8.4. Metrics Collection

Metrics dapat dikumpulkan:

- On-demand.
- Periodically.
- Saat event terjadi.
- Saat runtime diagnostic request.

Metrics collection harus memiliki overhead rendah.

---

## 9. Runtime Diagnostics and Failure Reporting

### 9.1. Runtime Error Normalization

Semua runtime adapter harus menerjemahkan error runtime ke normalized error model.

Contoh:

```typescript
interface RuntimeDiagnostic {
  runtime: string;
  extensionId: string;
  errorCode: string;
  message: string;
  stackTrace?: string;
  requestId?: string;
  traceId?: string;
  recoverable: boolean;
}
```

Stack trace dapat memiliki format yang berbeda sesuai runtime.

### 9.2. Failure Categories

| Category | Example |
|---|---|
| Initialization | Runtime failed to initialize |
| Compilation | Invalid JavaScript or WASM |
| Execution | Extension method failed |
| Timeout | Execution exceeded deadline |
| Memory | Memory limit exceeded |
| IPC | Runtime process communication failed |
| Dependency | Missing dependency |
| Permission | Unauthorized host API access |
| Crash | Runtime process terminated unexpectedly |

### 9.3. Crash Reporting

Untuk runtime subprocess:

- Supervisor mendeteksi process termination.
- Exit code dan termination reason dicatat.
- Crash timestamp dicatat.
- Active request ditandai gagal.
- Runtime dapat direstart sesuai restart policy.
- Extension state harus dipulihkan atau dinyatakan failed.

Untuk embedded runtime, Engine harus menangkap error melalui runtime adapter dan interrupt mechanism yang tersedia.

Rust panic tidak boleh melewati FFI boundary.

### 9.4. Diagnostic Reports

UEE dapat membuat diagnostic report berisi:

- Engine version.
- Runtime versions.
- Platform information.
- Extension metadata.
- Dependency information.
- Relevant error codes.
- Sanitized stack traces.
- Relevant metrics.
- Trace identifiers.

Diagnostic report tidak boleh memasukkan credential, cookie, token, atau raw private content secara default.

Pengiriman report ke pihak eksternal membutuhkan tindakan atau konfigurasi yang sesuai.

---

## 10. Security Audit Trail

### 10.1. Separation from Operational Logs

Security audit trail disimpan terpisah dari operational logs.

Alasannya:

- Audit events membutuhkan retensi lebih ketat.
- Audit event tidak boleh di-drop karena log flood biasa.
- Access control lebih ketat.
- Integritas data perlu dijaga.
- Audit trail tidak boleh dapat dimodifikasi oleh extension.

### 10.2. Audit Event Categories

Contoh:

```text
security.permission.granted
security.permission.denied
security.permission.revoked

security.extension.installed
security.extension.uninstalled
security.extension.disabled

security.package.signature.valid
security.package.signature.invalid
security.package.revoked

security.authentication.created
security.authentication.revoked

security.native.execution.started
security.native.execution.blocked

security.configuration.changed
security.repository.trust.changed
```

### 10.3. Audit Record

Contoh:

```json
{
  "eventId": "audit-001",
  "timestamp": "2026-11-28T14:00:00Z",
  "eventType": "security.permission.granted",
  "actor": {
    "type": "user"
  },
  "subject": {
    "type": "extension",
    "id": "com.example.extension"
  },
  "action": "grant_permission",
  "resource": "network.http",
  "result": "success"
}
```

Audit record harus mencatat actor, subject, action, resource, result, dan timestamp jika relevan.

### 10.4. Audit Integrity

UEE dapat menggunakan append-only storage dan hash chaining untuk mendeteksi modifikasi audit records.

Contoh konseptual:

```text
H0 = Hash(Record0)

H1 = Hash(Record1 + H0)

H2 = Hash(Record2 + H1)
```

Hash chaining membantu mendeteksi perubahan pada rangkaian record, tetapi tidak memberikan perlindungan absolut apabila seluruh storage dan key dikuasai pihak yang sama.

Untuk kebutuhan audit yang lebih tinggi, audit records dapat diekspor secara berkala ke penyimpanan eksternal yang memiliki kontrol akses independen.

### 10.5. Audit Retention

Retensi audit dapat diatur berdasarkan:

- Deployment mode.
- Administrator policy.
- Security requirements.
- Available storage.

Audit record tidak boleh dihapus oleh extension atau melalui cache cleanup biasa.

---

## 11. Sensitive Data Redaction

### 11.1. Sensitive Fields

UEE harus mengidentifikasi data sensitif seperti:

- Authorization headers.
- Cookie headers.
- Set-Cookie headers.
- API keys.
- OAuth access tokens.
- OAuth refresh tokens.
- Passwords.
- Session identifiers.
- Private keys.
- Personal credentials.

### 11.2. Redaction Strategy

Redaction dilakukan sebelum data masuk ke persistent log atau exporter.

Contoh:

```text
Authorization: Bearer [REDACTED]
Cookie: session=[REDACTED]
api_key: [REDACTED]
```

### 11.3. URL Sanitization

Query parameters tertentu dapat mengandung token atau credential.

UEE harus mendukung:

- Sensitive query parameter detection.
- URL sanitization.
- Header redaction.
- Structured field redaction.

### 11.4. Extension-Generated Logs

Extension-generated log fields dianggap untrusted.

UEE harus membatasi:

- Maximum message size.
- Maximum field count.
- Maximum nesting depth.
- Allowed serialization types.

Redaction tidak boleh menjadi alasan untuk menerima log payload tanpa batas.

---

## 12. Storage and Retention

### 12.1. Operational Log Storage

Operational logs menggunakan storage backend dari ADR-010.

Pilihan:

- Rotating log files.
- SQLite diagnostic index.
- In-memory buffer.
- External exporter.

Default deployment tidak membutuhkan centralized logging server.

### 12.2. Log Rotation

Log rotation dapat berdasarkan:

- File size.
- Age.
- Total disk usage.

Contoh konfigurasi:

```toml
[observability.logging]
level = "info"
format = "json"
max_file_size_mb = 20
max_total_size_mb = 200
retention_days = 7
```

Angka tersebut merupakan contoh nilai awal yang dapat dikonfigurasi.

### 12.3. Audit Storage

Audit storage memiliki quota dan retention terpisah.

Jika audit storage mendekati kapasitas:

- Host application menerima warning.
- Administrator dapat mengekspor audit records.
- Policy dapat membatasi tindakan berisiko tinggi apabila audit tidak dapat dicatat.

Kegagalan audit tidak boleh menyebabkan sistem secara diam-diam melanjutkan operasi sensitif tanpa pencatatan ketika policy mensyaratkan audit.

### 12.4. In-Memory Buffer

Diagnostic buffer digunakan untuk menampung event sebelum ditulis atau diekspor.

Ketentuan:

- Memiliki ukuran maksimum.
- Memiliki backpressure policy.
- Memprioritaskan audit event sesuai kebutuhan.
- Tidak menyimpan secret.
- Tidak menghalangi request utama tanpa alasan.

---

## 13. Exporter Architecture

### 13.1. Export Targets

UEE mendukung beberapa output:

- Local JSON log files.
- Host application callback.
- REST API.
- WebSocket event stream.
- OpenTelemetry-compatible exporter.
- External observability backend.

### 13.2. OpenTelemetry Compatibility

UEE dapat mengadopsi OpenTelemetry concepts untuk interoperability.

Target integrasi:

- OpenTelemetry traces.
- OpenTelemetry metrics.
- OpenTelemetry log records.

Namun, penggunaan OpenTelemetry SDK atau exporter tidak harus menjadi dependency wajib untuk MVP.

Internal event model tetap berada di bawah kendali UEE.

### 13.3. Embedded Mode

Embedded Mode menyediakan:

- Callback untuk diagnostic event.
- Host API untuk metrics snapshot.
- Optional file logging.
- Optional telemetry exporter.

Host application dapat memilih destination dan retention.

### 13.4. Standalone Mode

Standalone Mode dapat menyediakan:

- REST metrics endpoint.
- WebSocket diagnostic events.
- Local log files.
- Optional OpenTelemetry exporter.

Endpoint observability harus memerlukan authorization yang sesuai.

---

## 14. Monitoring API

### 14.1. REST Endpoints

| Method | Endpoint | Purpose |
|---|---|---|
| GET | `/api/v1/observability/health` | Engine health |
| GET | `/api/v1/observability/metrics` | Metrics snapshot |
| GET | `/api/v1/observability/logs` | Query operational logs |
| GET | `/api/v1/observability/traces/{trace_id}` | Trace details |
| GET | `/api/v1/observability/audit` | Audit records |
| GET | `/api/v1/observability/diagnostics` | Diagnostic summary |
| POST | `/api/v1/observability/diagnostics/export` | Export diagnostic report |

Query dan filter harus dibatasi untuk menghindari resource exhaustion.

### 14.2. Health Model

UEE menyediakan beberapa health state:

| State | Meaning |
|---|---|
| HEALTHY | Core dan layanan utama beroperasi |
| DEGRADED | Sebagian layanan mengalami gangguan |
| UNHEALTHY | Operasi utama tidak dapat berjalan |
| STARTING | Engine sedang initialization |
| STOPPING | Engine sedang shutdown |

Health status Engine tidak boleh berubah menjadi `UNHEALTHY` hanya karena satu extension gagal.

### 14.3. Component Health

Setiap komponen dapat memiliki health state sendiri.

Contoh:

```json
{
  "engine": "HEALTHY",
  "components": {
    "storage": "HEALTHY",
    "http": "HEALTHY",
    "repository": "DEGRADED",
    "javascript_runtime": "HEALTHY",
    "jvm_runtime": "UNHEALTHY"
  }
}
```

Status komponen yang tidak aktif atau belum dikonfigurasi harus dapat dibedakan dari kegagalan.

---

## 15. Performance and Reliability

Observability harus memiliki overhead yang terukur.

Persyaratan:

- Asynchronous logging.
- Bounded buffers.
- Configurable sampling.
- Metric aggregation.
- Non-blocking exporters.
- Backpressure handling.
- Trace sampling.
- Log rate limiting.
- Graceful exporter shutdown.

Trace sampling dapat menggunakan:

- Always-on untuk error tertentu.
- Configurable sampling untuk operasi normal.
- Targeted sampling untuk extension tertentu.
- Diagnostic mode untuk troubleshooting.

Security audit events tidak boleh mengikuti sampling biasa.

Exporter failure tidak boleh menyebabkan request extension gagal secara otomatis.

---

## 16. Internal Rust Interfaces

### 16.1. Logging Interface

Contoh konseptual:

```rust
pub trait DiagnosticLogger: Send + Sync {
    fn emit(&self, event: DiagnosticEvent);
}
```

Implementasi internal dapat menggunakan `tracing` subscriber dan layered subscriber architecture.

### 16.2. Trace Context

```rust
pub struct TraceContext {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub request_id: Option<String>,
}
```

Identifier dapat menggunakan type-safe representation dalam implementasi sebenarnya.

### 16.3. Metrics Interface

```rust
pub trait MetricsProvider: Send + Sync {
    fn counter(&self, name: &str, value: u64);

    fn gauge(&self, name: &str, value: f64);

    fn histogram(&self, name: &str, value: f64);
}
```

Interface ini merupakan ilustrasi. Implementasi produksi harus menggunakan typed metric instruments dan schema yang tervalidasi.

### 16.4. Audit Interface

```rust
#[async_trait]
pub trait AuditSink: Send + Sync {
    async fn append(
        &self,
        event: AuditEvent,
    ) -> Result<(), AuditError>;
}
```

Audit interface harus memiliki durability semantics yang lebih kuat dibandingkan operational log sink.

---

## 17. Security Requirements

1. Extension tidak dapat membaca operational logs extension lain.
2. Extension tidak dapat mengubah security audit records.
3. Secret harus disensor sebelum persistent logging.
4. URL dan query parameters harus diperiksa terhadap kebocoran token.
5. Trace context tidak boleh mengekspos internal information ke external service tanpa policy.
6. Log payload memiliki batas ukuran.
7. Log rate limiting harus diterapkan.
8. Metrics labels harus menggunakan bounded values.
9. Audit storage memiliki access control terpisah.
10. Observability endpoints memerlukan authorization.
11. Diagnostic export harus menyensor sensitive data.
12. Runtime crash report tidak boleh mengekspos credential.
13. Exporter tidak boleh mengeksekusi payload log.
14. Observability failure tidak boleh menyebabkan privilege escalation.
15. Audit integrity harus dapat diverifikasi sesuai tingkat perlindungan yang dikonfigurasi.

---

## 18. Acceptance Criteria

Implementasi ADR-012 dianggap memenuhi persyaratan apabila:

- [ ] Structured logging tersedia di Rust Core.
- [ ] Log format JSON tersedia.
- [ ] Log level dapat diatur.
- [ ] Logging target dapat difilter.
- [ ] Extension Logger Host API tersedia.
- [ ] Log namespace isolation berjalan.
- [ ] Log rate limiting berjalan.
- [ ] Request ID tersedia.
- [ ] Trace ID dan Span ID tersedia.
- [ ] Trace context dapat diteruskan antar-service.
- [ ] Cross-process trace context tersedia.
- [ ] Runtime error dinormalisasi.
- [ ] Runtime crash dapat dideteksi.
- [ ] Engine metrics tersedia.
- [ ] Extension metrics tersedia.
- [ ] Runtime metrics tersedia.
- [ ] HTTP dan storage metrics tersedia.
- [ ] Metrics cardinality dikontrol.
- [ ] Security audit trail terpisah.
- [ ] Sensitive data redaction berjalan.
- [ ] Log rotation dan retention tersedia.
- [ ] Diagnostic report dapat diekspor.
- [ ] Health state dapat diperiksa.
- [ ] Embedded Mode mendukung diagnostic callbacks.
- [ ] Standalone Mode mendukung observability API.
- [ ] Exporter failure tidak menjatuhkan Core.
- [ ] Observability overhead dapat diukur dan dikonfigurasi.

---

## 19. Trade-offs

### 19.1. Structured Logging

**Advantages:**
- Mudah diproses mesin.
- Memudahkan filtering.
- Mendukung diagnostic automation.
- Konsisten antar-runtime.

**Disadvantages:**
- Membutuhkan schema.
- Dapat meningkatkan storage usage.
- Memerlukan validasi terhadap extension-generated fields.

### 19.2. Centralized Observability

**Advantages:**
- Memudahkan diagnosis.
- Memiliki correlation antar-service.
- Mendukung monitoring lintas-runtime.
- Mengurangi implementasi logging yang terpisah.

**Disadvantages:**
- Menambah komponen internal.
- Dapat meningkatkan memory dan CPU overhead.
- Membutuhkan redaction dan access control yang ketat.

### 19.3. Separate Audit Storage

**Advantages:**
- Integritas lebih mudah dijaga.
- Retensi terpisah.
- Lebih sesuai untuk security review.
- Extension tidak dapat memanipulasi audit trail.

**Disadvantages:**
- Menambah storage complexity.
- Membutuhkan durability policy.
- Membutuhkan mekanisme export dan verification.

---

## 20. Consequences

Dengan keputusan ini:

- Seluruh komponen UEE memiliki observability model yang konsisten.
- Extension failures dapat didiagnosis secara terpisah dari Core failures.
- Request dapat ditelusuri lintas runtime dan service.
- Security event memiliki audit trail tersendiri.
- Host application dapat mengintegrasikan monitoring tanpa mengakses database internal.
- UEE dapat menggunakan external observability backend secara opsional.
- Logging tidak menjadi jalur untuk membocorkan data sensitif.

Implementasi utama membutuhkan Logging Facade, Metrics Registry, Trace Context Manager, Redaction Engine, Audit Logger, dan Exporter Manager.

---

## 21. Implementation Priority

### Phase 1 — Logging Foundation
- Rust `tracing`.
- Structured logging.
- Log levels.
- Log targets.
- JSON output.
- Log rotation.
- Basic redaction.

### Phase 2 — Extension Diagnostics
- Extension Logger Host API.
- Log namespace isolation.
- Rate limiting.
- Normalized runtime diagnostics.
- Error correlation.

### Phase 3 — Metrics
- Engine metrics.
- Runtime metrics.
- Extension metrics.
- HTTP metrics.
- Storage metrics.
- Metrics snapshot API.

### Phase 4 — Distributed Tracing
- Request correlation.
- Trace and span context.
- Tokio propagation.
- IPC propagation.
- External trace exporter.

### Phase 5 — Security Audit and Advanced Monitoring
- Separate audit storage.
- Audit integrity.
- Diagnostic report.
- Health API.
- OpenTelemetry compatibility.
- Advanced sampling and retention.

---

## 22. Related Decisions

| ADR | Relationship |
|---|---|
| ADR-001 | Deployment architecture |
| ADR-003 | Runtime lifecycle and failure handling |
| ADR-004 | IPC and event communication |
| ADR-005 | Package validation and installation |
| ADR-006 | Extension Logger Host API |
| ADR-007 | Security and audit policy |
| ADR-008 | Repository trust and provenance |
| ADR-009 | Authentication and credential security |
| ADR-010 | Storage and retention |
| ADR-011 | Dependency resolution |
| ADR-012 | Logging and monitoring |

---

## 23. Future ADRs

| ADR | Title | Focus |
|---|---|---|
| ADR-013 | Build and Release Pipeline | Multi-platform builds, packaging, signing, CI/CD, and release channels |
| ADR-014 | Compatibility and Testing Framework | Runtime conformance, extension compatibility, integration testing, and regression testing |

---

## 24. Final Decision

UEE akan menggunakan centralized observability architecture berbasis structured logging, metrics, distributed tracing, dan security audit trail.

Rust `tracing` menjadi fondasi internal logging. Trace context harus dapat diteruskan antar-service dan runtime. Extension mendapatkan Logger API terbatas, sedangkan security audit trail tetap dikelola sepenuhnya oleh Core.

Operational logging, metrics, traces, dan audit records memiliki lifecycle, access control, serta retention policy masing-masing.

Seluruh observability infrastructure harus bekerja pada Embedded maupun Standalone Mode dan tidak boleh menjadi single point of failure bagi operasi utama Engine.

**Status:** Proposed  
**Version:** 1.0.0  
**Next Document:** ADR-013 — Build and Release Pipeline