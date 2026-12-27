# ADR-018 — Event System and Inter-Extension Communication

**Project:** Universal Extension Engine (UEE)  
**Version:** 1.0.0  
**Status:** Proposed  
**Decision Area:** Event Infrastructure and Messaging

---

## 1. Context and Problem Statement

UEE memiliki banyak komponen yang bekerja secara asynchronous:

- Extension Lifecycle Manager.
- Runtime Supervisor.
- Task Scheduler.
- Network Service.
- Download Manager.
- Repository Manager.
- Authentication Manager.
- Storage Manager.
- Permission Manager.
- Application Host.
- Extension Runtime.

Komponen-komponen tersebut perlu bertukar informasi tanpa harus mengetahui implementasi internal satu sama lain.

Contohnya:

- Download Manager perlu melaporkan progress download.
- Lifecycle Manager perlu mengumumkan perubahan status extension.
- Authentication Manager perlu mengumumkan perubahan session.
- Repository Manager perlu mengumumkan extension update.
- Host application perlu menerima event agar dapat memperbarui UI.
- Extension tertentu mungkin membutuhkan informasi perubahan konfigurasi atau status source.

Komunikasi langsung antarkomponen akan menghasilkan coupling tinggi dan menyulitkan pengembangan adapter lintas platform.

UEE membutuhkan centralized event infrastructure dengan model subscription, delivery, permission enforcement, dan lifecycle management.

## 2. Decision

UEE akan menggunakan **Hybrid Event Architecture** yang terdiri dari:

1. Internal Typed Event Bus.
2. Extension Event API.
3. Host Event Bridge.
4. Inter-Extension Messaging.
5. Event Dispatcher.
6. Event Subscription Manager.
7. Event Policy and Permission Manager.
8. Optional Persistent Event Journal.

Komunikasi internal Rust Core menggunakan typed event dan asynchronous channels.

Komunikasi lintas runtime menggunakan event envelope yang terdefinisi.

REST dan WebSocket hanya menjadi transport adapter untuk standalone deployment, bukan fondasi internal event system.

Event delivery secara default menggunakan semantik **at-most-once** untuk event biasa. Event yang membutuhkan ketahanan terhadap kehilangan event harus menggunakan persistent journal dan mekanisme acknowledgement.

UEE tidak menjanjikan exactly-once delivery.

## 3. Architectural Components

### 3.1 Event Architecture

```text
                   UEE Core
                      |
              Event Dispatcher
                      |
        +-------------+-------------+
        |             |             |
        v             v             v
   Lifecycle      Network       Repository
     Events        Events         Events
        |             |             |
        +-------------+-------------+
                      |
                Internal Bus
                      |
          Event Policy / Filtering
                      |
        +-------------+-------------+
        |             |             |
        v             v             v
   Extension      Host Bridge   Persistent
   Subscribers    Subscribers   Journal
        |
        v
  Runtime Event API
        |
        v
  Extension Handlers
```

### 3.2 Component Responsibilities

| Component | Responsibility |
|---|---|
| Event Dispatcher | Menerima dan mendistribusikan event |
| Internal Event Bus | Komunikasi asynchronous internal |
| Subscription Manager | Mengelola subscriber dan subscription |
| Event Policy Manager | Permission dan visibility validation |
| Event Serializer | Serialisasi event lintas runtime |
| Host Event Bridge | Mengirim event ke aplikasi host |
| Extension Event API | API event untuk extension |
| Inter-Extension Broker | Komunikasi antar-extension |
| Persistent Event Journal | Penyimpanan event tertentu |
| Event Monitor | Metrics, tracing, dan diagnostics |

## 4. Event Model

Setiap event memiliki metadata standar.

### 4.1 Event Envelope

```typescript
interface UeeEvent<T = unknown> {
  eventId: string;

  eventType: string;
  eventVersion: number;

  timestamp: string;

  source: {
    component: string;
    extensionId?: string;
    sourceId?: string;
    sourceInstanceId?: string;
  };

  target?: {
    extensionId?: string;
    sourceInstanceId?: string;
  };

  correlationId?: string;
  causationId?: string;

  payload: T;

  delivery?: {
    mode: "ephemeral" | "persistent";
    sequence?: number;
  };
}
```

### 4.2 Event Naming Convention

Event menggunakan format:

```text
<domain>.<resource>.<action>
```

Contoh:

```text
engine.started
engine.stopped

extension.installed
extension.initialized
extension.failed
extension.updated

source.created
source.activated
source.disposed

network.request.completed
network.request.failed

download.started
download.progress
download.completed
download.failed

authentication.session.created
authentication.session.expired

repository.synced
repository.extension.discovered

permission.granted
permission.revoked

storage.quota.exceeded
runtime.crashed
```

Event name bersifat lowercase dan menggunakan dot notation.

Event name tidak boleh bergantung pada nama class atau implementasi internal Rust.

## 5. Event Categories

UEE membagi event berdasarkan domain dan tingkat visibilitas.

### 5.1 Engine Events

Event terkait engine:

- Engine initialization.
- Engine shutdown.
- Engine health.
- Configuration changes.
- Platform capability changes.

### 5.2 Extension Events

Event terkait lifecycle extension:

- Installation.
- Registration.
- Initialization.
- Suspension.
- Recovery.
- Update.
- Uninstallation.
- Runtime failure.

### 5.3 Source Events

Event terkait source instance:

- Source creation.
- Source activation.
- Source deactivation.
- Source configuration changes.
- Source disposal.

### 5.4 Network Events

Event terkait networking:

- Request started.
- Request completed.
- Request failed.
- Connection state changed.
- WebSocket connected.
- WebSocket disconnected.

Event network tidak boleh secara default mengandung raw headers, cookies, atau request body.

### 5.5 Download Events

Event terkait download:

- Download queued.
- Download started.
- Download progress.
- Download paused.
- Download resumed.
- Download completed.
- Download cancelled.
- Download failed.

### 5.6 Authentication Events

Event terkait autentikasi:

- Authentication required.
- Authentication started.
- Authentication completed.
- Session refreshed.
- Session expired.
- Session revoked.

Event hanya menyampaikan status dan identifier yang aman, bukan credential.

### 5.7 Repository and Package Events

Event terkait repository:

- Repository added.
- Repository removed.
- Repository synchronized.
- Package discovered.
- Package installed.
- Package update available.
- Package signature rejected.

### 5.8 Security Events

Event keamanan:

- Permission requested.
- Permission granted.
- Permission denied.
- Permission revoked.
- Extension blocked.
- Runtime isolation violation.
- Network destination blocked.

Security audit trail tetap dikelola melalui sistem audit ADR-012. Event bus bukan pengganti audit log.

## 6. Internal Event Bus

Internal Event Bus menggunakan asynchronous Rust architecture.

Teknologi yang digunakan:

- Tokio broadcast channels.
- Tokio mpsc channels.
- Tokio watch channels.
- Typed Rust event structures.
- Optional bounded queues.

Pemilihan channel disesuaikan dengan kebutuhan:

| Channel | Use Case |
|---|---|
| `mpsc` | Single-consumer task queue |
| `broadcast` | Multi-subscriber event notification |
| `watch` | Latest state observation |
| Typed direct channel | Request-response internal communication |

Jangan menggunakan satu broadcast channel global untuk seluruh traffic.

Setiap domain dapat memiliki channel atau topic tersendiri agar backpressure, lifecycle, dan resource management dapat dikendalikan.

### 6.1 Typed Internal Events

Contoh konseptual:

```rust
pub enum EngineEvent {
    Started,
    Stopping,
    Stopped,
    HealthChanged(EngineHealth),
}

pub enum ExtensionEvent {
    Installed(ExtensionId),
    Initialized(ExtensionId),
    Failed(ExtensionFailure),
    Updated(ExtensionId),
}
```

Event internal tidak harus diserialisasi menjadi JSON.

Serialisasi hanya diperlukan ketika event melewati runtime boundary, IPC, atau public API.

### 6.2 Backpressure

Semua event queue harus memiliki batas kapasitas.

Ketika subscriber tidak mampu mengikuti producer:

- Ephemeral event dapat di-drop sesuai policy.
- Progress event dapat digabungkan atau di-coalesce.
- State event dapat diganti dengan snapshot terbaru.
- Persistent event tidak boleh dianggap terkirim sebelum disimpan.
- Subscriber yang terus tertinggal dapat diisolasi atau dihentikan.

Satu subscriber yang lambat tidak boleh memblokir seluruh Event Bus.

## 7. Extension Event API

Extension memperoleh akses event melalui Host API.

### 7.1 Subscribe

```typescript
const subscription = host.events.subscribe(
  "download.completed",
  async (event) => {
    console.log(event.payload);
  }
);
```

### 7.2 Unsubscribe

```typescript
subscription.unsubscribe();
```

Subscription otomatis dibersihkan ketika:

- Extension di-unload.
- Source instance di-dispose.
- Runtime dihentikan.
- Permission dicabut.
- Host membatalkan subscription.

### 7.3 Event API

```typescript
interface ExtensionEventAPI {
  subscribe<T>(
    eventType: string,
    handler: (event: UeeEvent<T>) => void | Promise<void>
  ): EventSubscription;

  publish<T>(
    eventType: string,
    payload: T,
    options?: PublishOptions
  ): Promise<void>;

  once<T>(
    eventType: string,
    handler: (event: UeeEvent<T>) => void | Promise<void>
  ): EventSubscription;
}
```

Extension tidak diberikan akses langsung ke internal Event Bus.

## 8. Subscription Model

Subscription memiliki beberapa atribut:

```typescript
interface EventSubscription {
  subscriptionId: string;

  eventType: string;

  owner: {
    extensionId?: string;
    sourceInstanceId?: string;
    hostId?: string;
  };

  filter?: Record<string, unknown>;

  deliveryMode: "ephemeral" | "persistent";

  active: boolean;
}
```

### 8.1 Subscription Scope

UEE mendukung beberapa scope:

1. Engine scope.
2. Extension scope.
3. Source scope.
4. Source instance scope.
5. Host application scope.
6. Session scope.

Subscription scope menentukan visibility dan lifecycle.

Contoh: source instance yang dihentikan tidak boleh meninggalkan subscription aktif yang menerima event berikutnya.

### 8.2 Event Filtering

Filtering dapat berdasarkan:

- Event type.
- Extension ID.
- Source ID.
- Source instance ID.
- Event category.
- Metadata yang diizinkan.

Filter harus dievaluasi Core, bukan diserahkan sepenuhnya kepada extension.

## 9. Event Delivery Semantics

UEE menggunakan beberapa delivery mode.

### 9.1 Ephemeral Delivery

Untuk event yang tidak perlu dipulihkan ketika subscriber offline.

Contoh:

- Download progress.
- Runtime diagnostics.
- Network request completed.
- Temporary status changes.

Karakteristik:

- Tidak wajib disimpan.
- Dapat di-drop ketika queue penuh sesuai policy.
- Tidak ada jaminan replay.
- Cocok untuk high-frequency events.

### 9.2 Persistent Delivery

Untuk event yang harus dapat dipulihkan setelah restart atau subscriber terputus.

Contoh:

- Package update available.
- Repository synchronization completed.
- Important lifecycle transitions.
- Administrative actions.
- Pending host notifications.

Karakteristik:

- Disimpan dalam Persistent Event Journal.
- Memiliki sequence number.
- Memiliki acknowledgement.
- Mendukung replay.
- Memiliki retention policy.

### 9.3 Delivery Guarantees

| Delivery Mode | Guarantee |
|---|---|
| Ephemeral | At-most-once attempt |
| Persistent | At-least-once delivery |
| Exactly-once | Not guaranteed |

Persistent event dapat diterima lebih dari sekali ketika acknowledgement hilang.

Consumer harus mendukung idempotency melalui `eventId`.

## 10. Persistent Event Journal

Persistent Event Journal menggunakan SQLite melalui SQLx.

Tabel konseptual:

```sql
CREATE TABLE event_journal (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT UNIQUE NOT NULL,
    event_type TEXT NOT NULL,
    event_version INTEGER NOT NULL,
    payload TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT
);

CREATE TABLE event_acknowledgements (
    subscriber_id TEXT NOT NULL,
    event_id TEXT NOT NULL,
    acknowledged_at TEXT NOT NULL,
    PRIMARY KEY (subscriber_id, event_id)
);
```

Implementasi final dapat menambahkan indeks berdasarkan event type, subscriber, dan expiration.

### 10.1 Retention

Persistent event tidak disimpan selamanya.

Kebijakan retention dapat berbeda berdasarkan domain.

- Lifecycle notification: configurable.
- Repository notifications: configurable.
- Administrative events: mengikuti audit retention apabila perlu.
- Download progress: tidak perlu persistent journal.
- Security audit: tetap berada pada audit subsystem ADR-012.

Event Journal tidak boleh menjadi pengganti authoritative database state.

Ketika event sudah kedaluwarsa, subscriber dapat melakukan state reconciliation melalui API terkait.

## 11. Event Ordering

Event ordering perlu ditentukan secara eksplisit.

UEE menjamin ordering hanya dalam scope yang dapat didefinisikan, misalnya:

- Per extension.
- Per source instance.
- Per publisher.
- Per persistent journal sequence.

UEE tidak menjanjikan global ordering antarsemua event.

Contoh:

```text
extension.initialized
extension.failed
extension.recovering
extension.initialized
```

Event dengan `correlationId` dan `causationId` dapat membantu consumer memahami hubungan sebab-akibat.

Timestamp tidak dapat digunakan sebagai satu-satunya dasar ordering.

## 12. Event Versioning

Event payload dapat berubah seiring perkembangan API.

Setiap event memiliki `eventVersion`.

Ketentuan:

- Penambahan field optional umumnya backward-compatible.
- Perubahan tipe field harus meningkatkan versi.
- Penghapusan field harus melalui deprecation.
- Perubahan semantik harus didokumentasikan.
- Consumer harus dapat menangani event version yang tidak didukung.

Core dapat menyediakan event schema registry untuk mendokumentasikan payload dan kompatibilitasnya.

## 13. Inter-Extension Communication

Komunikasi antar-extension diperbolehkan, tetapi tidak boleh dilakukan dengan mengakses internal runtime atau storage extension lain.

UEE menyediakan **Inter-Extension Message Broker**.

### 13.1 Communication Model

```text
Extension A
     |
     v
Extension Message API
     |
     v
Inter-Extension Broker
     |
     v
Permission Validation
     |
     v
Target Resolution
     |
     v
Message Delivery
     |
     v
Extension B
```

### 13.2 Message API

```typescript
interface ExtensionMessageAPI {
  send(
    targetExtensionId: string,
    messageType: string,
    payload: unknown,
    options?: MessageOptions
  ): Promise<MessageResult>;

  request<T>(
    targetExtensionId: string,
    messageType: string,
    payload: unknown,
    options?: MessageOptions
  ): Promise<T>;
}
```

### 13.3 Message Types

Dua jenis komunikasi utama:

**Fire-and-forget**

Mengirim pesan tanpa menunggu hasil pemrosesan.

**Request-response**

Mengirim pesan dan menunggu response hingga deadline tertentu.

Request-response harus memiliki:

- Correlation ID.
- Request timeout.
- Cancellation support.
- Response size limit.
- Target availability check.

### 13.4 Permission Model

Inter-extension communication tidak otomatis diizinkan.

Permission yang disarankan:

- `extension.messaging.send`
- `extension.messaging.receive`
- `extension.messaging.request`
- `extension.messaging.broadcast`

Permission harus memiliki target scope.

Contoh:

```json
{
  "permissions": {
    "extensionMessaging": {
      "send": [
        "com.example.metadata-provider"
      ],
      "receive": true,
      "request": [
        "com.example.metadata-provider"
      ]
    }
  }
}
```

Target yang tidak dikenal atau tidak diizinkan harus ditolak.

### 13.5 Broadcast Restrictions

Broadcast tidak boleh menjadi mekanisme default.

Broadcast hanya tersedia dengan permission khusus dan target group yang ditentukan.

Broadcast tidak boleh mengirim data sensitif ke semua extension yang terpasang.

## 14. Extension Discovery and Service Registration

Extension dapat mendaftarkan service interface agar extension lain dapat menemukan kemampuannya.

Contoh:

```typescript
interface ExtensionServiceDescriptor {
  serviceId: string;
  serviceVersion: string;

  capabilities: string[];

  description?: string;
}
```

Extension dapat mendaftarkan kemampuan seperti:

- Metadata provider.
- Image resolver.
- Translation provider.
- Content parser.
- Authentication helper.

Service discovery hanya menyediakan informasi capability dan metadata yang telah diizinkan.

Discovery tidak otomatis memberikan permission untuk menggunakan service.

Broker tetap melakukan authorization pada setiap komunikasi.

## 15. Host Application Event Bridge

Host application membutuhkan event untuk memperbarui UI atau menjalankan workflow.

Event Bridge menyediakan adapter untuk berbagai platform.

| Platform | Event Transport |
|---|---|
| Android | Kotlin callback / Flow |
| iOS | Swift callback / AsyncStream |
| Flutter | EventChannel |
| React Native | Native event emitter |
| Cordova | Plugin event callback |
| Electron | IPC |
| Node.js | EventEmitter / AsyncIterator |
| Browser | EventTarget / WebSocket |
| Standalone | WebSocket / REST polling |

Event API harus memiliki semantik konsisten meskipun transport berbeda.

Host dapat memilih event category yang ingin diterima.

Event internal tidak boleh otomatis diekspos seluruhnya kepada host application.

## 16. Event Security

Event payload merupakan data yang melewati trust boundary.

Ketentuan:

1. Event harus divalidasi sebelum dipublikasikan.
2. Subscriber harus diotorisasi sebelum menerima event.
3. Extension tidak dapat menyamar sebagai publisher Core.
4. Extension tidak dapat mempublikasikan reserved system events.
5. Payload memiliki batas ukuran.
6. Sensitive fields harus di-redact.
7. Event tidak boleh membawa credential secara langsung.
8. Event Journal harus mengikuti storage isolation policy.
9. Replay tidak boleh melewati permission policy terkini.
10. Cross-extension messaging harus melewati broker.

Event publisher identity ditetapkan oleh Core berdasarkan execution context, bukan berdasarkan field yang dikirim extension.

### 16.1 Reserved Event Namespace

Namespace berikut hanya dapat dipublikasikan oleh Core:

```text
engine.*
extension.*
runtime.*
permission.*
security.*
repository.*
authentication.*
```

Extension dapat memiliki namespace sendiri:

```text
extension.<extension-id>.custom.*
```

Core tetap melakukan validasi namespace agar extension tidak dapat menggunakan reserved system namespace.

### 16.2 Resource Protection

Event system harus menerapkan:

- Maximum event payload size.
- Maximum subscriptions per extension.
- Maximum events per time window.
- Maximum pending delivery queue.
- Handler execution timeout.
- Maximum concurrent handlers.
- Persistent journal quota.

Handler yang mengalami kegagalan berulang dapat di-suspend atau di-disable berdasarkan policy.

## 17. Integration with Other ADRs

| ADR | Integration |
|---|---|
| ADR-003 | Runtime lifecycle and isolation |
| ADR-007 | Permission and security |
| ADR-009 | Authentication status notifications |
| ADR-010 | Persistent Event Journal storage |
| ADR-012 | Event diagnostics and audit integration |
| ADR-016 | Scheduling, cancellation, lifecycle events |
| ADR-017 | Network and download events |

Event system harus menggunakan request context, tracing context, dan resource limits dari komponen terkait.

## 18. API and CLI Integration

Standalone mode menyediakan endpoint berikut.

| Method | Endpoint | Purpose |
|---|---|---|
| GET | `/api/v1/events` | Event stream via WebSocket upgrade |
| GET | `/api/v1/events/history` | Persistent event history |
| GET | `/api/v1/events/subscriptions` | List subscriptions |
| POST | `/api/v1/events/subscriptions` | Create subscription |
| DELETE | `/api/v1/events/subscriptions/{id}` | Remove subscription |
| POST | `/api/v1/events/{id}/ack` | Acknowledge event |
| POST | `/api/v1/extensions/{id}/messages` | Send extension message |

Semua endpoint harus menerapkan authentication, authorization, payload validation, dan rate limiting.

REST endpoint tidak boleh memberikan akses langsung ke internal event channel.

## 19. Observability

Event system menggunakan ADR-012.

Metrics minimum:

- Total published events.
- Total delivered events.
- Dropped ephemeral events.
- Persistent events pending.
- Delivery latency.
- Active subscriptions.
- Handler execution time.
- Handler failures.
- Message broker requests.
- Message timeout count.
- Event journal storage usage.

Log tidak boleh mencatat seluruh payload secara otomatis.

Tracing harus menghubungkan event dengan request atau task yang menyebabkannya melalui `correlationId`, `causationId`, dan trace context.

## 20. Testing Strategy

### Unit Tests

- Event serialization.
- Event schema validation.
- Subscription matching.
- Event filtering.
- Namespace validation.
- Permission checks.
- Delivery ordering.

### Integration Tests

- Multiple subscribers.
- Slow subscriber.
- Subscriber cleanup.
- Extension lifecycle cleanup.
- Persistent journal replay.
- Acknowledgement.
- Duplicate delivery.
- Request-response messaging.
- Host bridge delivery.

### Security Tests

- Unauthorized event subscription.
- Reserved namespace spoofing.
- Cross-extension data leakage.
- Oversized event payload.
- Event flooding.
- Replay after permission revocation.
- Unauthorized broadcast.
- Malicious message payload.

### Reliability Tests

- Engine restart.
- Subscriber crash.
- Runtime crash.
- Queue overflow.
- SQLite interruption.
- Persistent event recovery.
- Handler timeout.

## 21. Implementation Phases

### Phase 1 — Internal Event Bus

- Typed Rust events.
- Tokio channels.
- Event Dispatcher.
- Subscription Manager.
- Basic lifecycle events.

### Phase 2 — Runtime Event API

- Extension subscribe/unsubscribe.
- Runtime event bridge.
- Event serialization.
- Cancellation and cleanup.
- Payload validation.

### Phase 3 — Host Event Bridge

- Kotlin.
- Swift.
- Dart.
- React Native.
- Cordova.
- Electron.
- Node.js.
- Browser adapter.

### Phase 4 — Inter-Extension Messaging

- Message Broker.
- Request-response.
- Permission enforcement.
- Service registration.
- Service discovery.

### Phase 5 — Persistent Events

- SQLite journal.
- Acknowledgement.
- Replay.
- Retention.
- Recovery and reconciliation.

## 22. Acceptance Criteria

ADR-018 dinyatakan implemented apabila:

1. Internal Rust components dapat berkomunikasi melalui typed event infrastructure.
2. Extension dapat subscribe dan unsubscribe event melalui Host API.
3. Subscription dibersihkan mengikuti lifecycle extension dan source instance.
4. Event delivery memiliki batas queue dan backpressure.
5. Event payload divalidasi.
6. Event ordering didefinisikan berdasarkan scope.
7. Persistent event mendukung acknowledgement dan replay.
8. Duplicate delivery dapat ditangani melalui idempotency.
9. Inter-extension messaging menggunakan broker.
10. Permission diperiksa pada setiap komunikasi antar-extension.
11. Host application dapat menerima event melalui platform adapter.
12. Event system terintegrasi dengan tracing dan monitoring.
13. Event yang sensitif tidak bocor melalui log atau subscriber tidak berwenang.
14. Kegagalan satu subscriber tidak menghentikan Event Bus.

## 23. Consequences

### Positive

- Mengurangi coupling antar-komponen.
- Mendukung asynchronous workflow.
- Memudahkan integrasi banyak runtime.
- Memungkinkan extension berkomunikasi secara terkontrol.
- Mendukung event-driven host application.
- Memudahkan monitoring dan debugging.
- Memiliki mekanisme recovery untuk event penting.

### Negative

- Event delivery membutuhkan pengelolaan concurrency dan backpressure.
- Persistent journal menambah kompleksitas storage.
- Event schema membutuhkan versioning.
- Permission model untuk komunikasi antar-extension membutuhkan konfigurasi tambahan.
- At-least-once delivery mengharuskan consumer menangani duplicate event.

### Trade-offs

UEE memilih hybrid event architecture dibandingkan message broker eksternal sebagai fondasi awal.

Untuk embedded deployment, komunikasi internal tetap ringan dan tidak memerlukan service tambahan. Persistent event disimpan secara lokal melalui SQLite.

Apabila kelak kebutuhan distributed deployment meningkat, transport eksternal dapat ditambahkan tanpa mengubah kontrak Event API.

---

## 24. Next Decision

**ADR-019 — Configuration Management and Extension Settings Architecture**

Dokumen berikutnya akan menentukan sistem konfigurasi terpusat untuk Engine, Extension, Source, Source Instance, Runtime, dan Host Application.

Fokus utamanya adalah configuration inheritance, schema validation, dynamic configuration updates, secret references, environment-specific settings, migration, dan konfigurasi yang dapat diakses extension melalui Host API.