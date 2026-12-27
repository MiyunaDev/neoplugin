# ADR-016 — Extension Lifecycle, Scheduling and Resource Management

**Project:** Universal Extension Engine (UEE)  
**Document Type:** Architecture Decision Record  
**Version:** 1.0.0  
**Status:** Proposed  
**Category:** Runtime Management, Scheduling, Concurrency, Resource Allocation

---

## 1. Context

Universal Extension Engine (UEE) dapat menjalankan banyak extension dengan runtime dan karakteristik yang berbeda.

Satu extension dapat menyediakan beberapa source, sedangkan satu source dapat memiliki beberapa instance dengan konfigurasi, akun, atau session yang berbeda.

Dalam kondisi tersebut, UEE harus mengelola:

- Extension lifecycle.
- Source instance lifecycle.
- Concurrent requests.
- Background tasks.
- Scheduled execution.
- Runtime resource allocation.
- Request prioritization.
- Cancellation.
- Timeout.
- Runtime recovery.
- Graceful shutdown.

Tanpa pengelolaan terpusat, extension yang menjalankan operasi berat atau tidak berhenti dapat menghabiskan resource dan memengaruhi extension lain.

ADR ini memperluas lifecycle yang diperkenalkan pada ADR-003 dan mengintegrasikannya dengan permission, storage, observability, serta runtime conformance yang telah didefinisikan sebelumnya.

## 2. Decision

UEE akan menggunakan centralized lifecycle and scheduling architecture.

Komponen utama:

1. Extension Lifecycle Manager.
2. Source Instance Manager.
3. Task Scheduler.
4. Execution Queue.
5. Runtime Supervisor.
6. Resource Manager.
7. Cancellation Manager.
8. Background Task Manager.
9. Recovery Manager.
10. Shutdown Coordinator.

Scheduling dikelola oleh Rust Core, sedangkan eksekusi aktual dilakukan oleh runtime adapter yang sesuai.

Setiap extension memiliki resource budget, concurrency policy, dan execution context sendiri.

---

## 3. Lifecycle Architecture

### 3.1 Extension lifecycle

Extension lifecycle menggambarkan status package dan runtime secara keseluruhan.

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
SUSPENDED
    |
    v
UNLOADING
    |
    v
INSTALLED
```

Status tambahan:

| State | Description |
|---|---|
| FAILED | Initialization atau operation gagal |
| DISABLED | Dinonaktifkan oleh user atau policy |
| UPDATING | Sedang diperbarui |
| CRASHED | Runtime mengalami crash |
| RECOVERING | Sedang dipulihkan |
| BLOCKED | Tidak dapat dijalankan karena dependency atau policy |

Lifecycle extension harus konsisten dengan ADR-003.

### 3.2 Source instance lifecycle

Source instance memiliki lifecycle terpisah dari extension.

Contoh satu extension menyediakan tiga source dan dua akun pada salah satunya.

```text
Extension
├── Source A
│   ├── Instance A1
│   └── Instance A2
├── Source B
│   └── Instance B1
└── Source C
    └── Instance C1
```

Setiap source instance dapat memiliki:

- Configuration.
- Authentication session.
- Cookie context.
- Storage namespace.
- Permission scope.
- Runtime state.
- Request queue.

Lifecycle:

```text
CREATED
   |
   v
INITIALIZING
   |
   v
READY
   |
   +------> ACTIVE
   |           |
   |           v
   |        IDLE
   |
   v
SUSPENDING
   |
   v
SUSPENDED
   |
   v
DISPOSING
   |
   v
DESTROYED
```

Status tambahan meliputi `FAILED`, `DISABLED`, dan `RECOVERING`.

Source instance tidak boleh otomatis berbagi session atau credential dengan instance lain.

---

## 4. Execution Context

Setiap invocation harus berjalan dalam execution context yang jelas.

### 4.1 Context identity

Minimal memiliki:

- Engine Instance ID.
- Extension ID.
- Source ID.
- Source Instance ID.
- Request ID.
- Task ID.
- Runtime ID.
- Trace ID.
- Parent Task ID jika berasal dari task lain.

Identitas tersebut digunakan untuk isolation, cancellation, observability, dan debugging.

### 4.2 Execution context data

```text
ExecutionContext
├── Identity
├── RuntimeHandle
├── RequestContext
├── PermissionContext
├── ResourceBudget
├── CancellationToken
├── Deadline
├── Priority
├── TraceContext
└── ConfigurationSnapshot
```

Configuration snapshot memastikan satu invocation memiliki konfigurasi yang konsisten meskipun pengguna mengubah konfigurasi selama request berlangsung.

Perubahan konfigurasi dapat diterapkan pada invocation berikutnya atau melalui mekanisme reconfiguration yang eksplisit.

### 4.3 Context ownership

Rust Core bertanggung jawab atas lifecycle context.

Runtime adapter hanya menerima context yang diperlukan untuk mengeksekusi extension.

Extension tidak boleh mengubah internal scheduler state secara langsung.

---

## 5. Task Scheduling Architecture

### 5.1 Scheduler responsibilities

Task Scheduler bertugas:

- Menerima execution request.
- Memvalidasi permission.
- Memeriksa runtime availability.
- Memeriksa resource budget.
- Menentukan priority.
- Menempatkan task ke execution queue.
- Menjadwalkan eksekusi.
- Mengelola cancellation.
- Memantau deadline.
- Menghasilkan execution result.

Scheduler tidak menjalankan seluruh business logic extension. Ia mengatur kapan dan dalam kondisi apa runtime adapter menerima invocation.

### 5.2 Task types

| Task Type | Purpose |
|---|---|
| Interactive | Search, details, chapter retrieval |
| Content Retrieval | Pages, video, text, audio |
| Authentication | Login, refresh session |
| Background | Periodic maintenance |
| Dependency | Dependency resolution |
| Lifecycle | Initialize, suspend, unload |
| Maintenance | Cache cleanup dan housekeeping |
| Diagnostic | Health checks dan runtime inspection |

### 5.3 Task priority

Gunakan beberapa tingkat prioritas:

| Priority | Description |
|---|---|
| Critical | Internal recovery dan shutdown |
| High | User-triggered interactive operations |
| Normal | Regular source requests |
| Low | Background synchronization |
| Maintenance | Cleanup dan housekeeping |

Prioritas tidak boleh menjadi mekanisme untuk melewati permission enforcement.

Critical priority hanya berlaku bagi pekerjaan internal yang telah diotorisasi.

### 5.4 Fair scheduling

Scheduler harus mencegah satu extension mendominasi seluruh execution capacity.

Gunakan kombinasi:

- Per-extension concurrency limit.
- Per-runtime concurrency limit.
- Global execution limit.
- Queue fairness.
- Priority aging.
- Request deadline.

Priority aging menaikkan prioritas task yang terlalu lama menunggu untuk mengurangi starvation.

---

## 6. Execution Queue

### 6.1 Queue structure

UEE menggunakan logical queue dengan pemisahan berdasarkan kategori task.

```text
Task Scheduler
├── Interactive Queue
├── Content Queue
├── Authentication Queue
├── Background Queue
├── Dependency Queue
└── Maintenance Queue
```

Implementasi internal dapat menggunakan Tokio channels, semaphores, dan scheduler data structures.

Tidak semua queue harus memiliki worker pool terpisah. Pemisahan logical queue cukup selama fairness dan isolation dapat dipertahankan.

### 6.2 Queue policy

Setiap queue harus mendukung:

- Maximum pending tasks.
- Priority.
- Deadline.
- Cancellation.
- Queue timeout.
- Duplicate request policy.
- Backpressure.

Apabila queue penuh, scheduler harus mengembalikan error yang jelas, misalnya `QUEUE_FULL`, bukan menerima task tanpa batas.

### 6.3 Request deduplication

Deduplication dapat digunakan untuk operasi read-only yang identik.

Contoh:

Dua client meminta metadata source yang sama pada waktu bersamaan. Scheduler dapat menggabungkan request apabila seluruh konteks relevan identik.

Deduplication key harus mempertimbangkan:

- Extension.
- Source instance.
- Operation.
- Request parameters.
- Authentication/session context.
- Relevant configuration.
- Cache policy.

Request yang menggunakan akun berbeda tidak boleh digabung.

Deduplication harus bersifat opt-in berdasarkan karakteristik operasi, bukan diterapkan secara universal.

---

## 7. Concurrency Management

### 7.1 Concurrency scopes

UEE mengelola concurrency pada beberapa tingkat:

1. Global engine.
2. Runtime.
3. Extension.
4. Source.
5. Source instance.
6. Request.

Setiap tingkat dapat memiliki limit sendiri.

### 7.2 Initial configuration

Nilai berikut merupakan starting configuration untuk implementasi awal, bukan batas universal.

| Resource | Initial Limit |
|---|---:|
| Concurrent requests per extension | 5 |
| Concurrent requests per source instance | 3 |
| Global interactive tasks | 32 |
| Pending tasks per extension | 100 |
| Pending tasks globally | 1,000 |
| Background tasks per extension | 2 |
| Maximum task queue wait | 60 seconds |

Nilai aktual harus dapat dikonfigurasi dan disesuaikan dengan kapasitas platform.

### 7.3 Runtime-specific concurrency

Tidak semua runtime memiliki model concurrency yang sama.

**QuickJS**
- Event-loop-oriented execution.
- Promise scheduling.
- Host-managed asynchronous operations.
- Controlled execution interruption.

**Wasmtime**
- Per-instance execution.
- Resource-limited execution.
- Fuel-based execution limits.
- Controlled WASM instance lifecycle.

**JVM**
- Thread-based atau asynchronous execution sesuai host integration.
- Process-level isolation apabila diperlukan.
- Classloader lifecycle management.

**Native process**
- IPC-based invocation.
- Process supervision.
- OS-level resource control apabila tersedia.

Scheduler harus memahami kemampuan runtime adapter sebelum menentukan concurrency strategy.

---

## 8. Resource Management

### 8.1 Resource categories

UEE memantau:

- Memory.
- CPU time.
- Runtime instances.
- Threads atau workers.
- File handles.
- Network requests.
- Open connections.
- Storage consumption.
- Temporary files.
- Pending tasks.

### 8.2 Resource budgets

Setiap extension memiliki resource budget.

```text
ResourceBudget
├── MemoryLimit
├── CpuTimeLimit
├── ExecutionTimeout
├── ConcurrentRequests
├── PendingTasks
├── NetworkConcurrency
├── StorageQuota
└── TemporaryStorageQuota
```

Resource budget mengikuti konfigurasi platform dan security policy ADR-007 serta storage quota ADR-010.

### 8.3 Resource accounting

Resource Manager harus membedakan:

- Measured resource usage.
- Estimated resource usage.
- Configured resource limit.
- Enforcement capability.

Jika runtime tidak menyediakan pengukuran CPU atau memory per extension secara akurat, UEE harus melaporkan metrik sebagai estimasi atau process-level measurement.

Jangan menampilkan estimasi sebagai pengukuran presisi.

### 8.4 Resource exhaustion

Ketika resource limit tercapai:

1. Scheduler menolak task baru jika diperlukan.
2. Task yang dapat dibatalkan dihentikan.
3. Runtime mendapatkan kesempatan melakukan cleanup.
4. Resource Manager mencatat kejadian.
5. Extension ditandai degraded atau suspended.
6. Recovery dijalankan sesuai policy.

Satu extension yang kehabisan resource tidak boleh menyebabkan seluruh engine kehabisan kapasitas tanpa mekanisme backpressure.

---

## 9. Background Task Management

### 9.1 Background task use cases

- Periodic source metadata refresh.
- Repository synchronization.
- Dependency maintenance.
- Cache cleanup.
- Authentication refresh.
- Scheduled extension maintenance.
- Optional background indexing.

Background task harus dideklarasikan dan memiliki permission serta resource budget yang sesuai.

### 9.2 Scheduling modes

| Mode | Description |
|---|---|
| One-shot | Berjalan sekali |
| Fixed Delay | Jeda dihitung setelah task selesai |
| Fixed Rate | Mengikuti interval waktu terjadwal |
| Calendar | Berdasarkan waktu kalender |
| Event-driven | Dipicu oleh event |
| Manual | Dipicu secara eksplisit |

### 9.3 Scheduling policy

Untuk fixed-rate task, UEE harus menentukan perilaku apabila task sebelumnya belum selesai.

Pilihan:

- Skip overlapping execution.
- Queue next execution.
- Coalesce multiple pending executions.

Default policy adalah `skip overlapping` untuk mencegah penumpukan task periodik.

### 9.4 Background execution limitations

Background execution bergantung pada platform.

**Desktop dan server**
- Dapat berjalan selama host aktif.
- Dapat menggunakan scheduler internal.
- Dapat memanfaatkan OS service.

**Android**
- Mengikuti background execution restrictions.
- WorkManager dapat digunakan untuk pekerjaan yang dapat ditunda.
- Foreground service hanya digunakan ketika memenuhi persyaratan platform.

**iOS**
- Mengikuti background execution policy Apple.
- Tidak boleh menjanjikan arbitrary persistent background execution.
- Scheduled work dapat ditunda atau tidak dijalankan oleh sistem.

**Browser**
- Mengikuti lifecycle browser dan service worker.
- Tidak menjamin proses berjalan terus-menerus.

UEE harus mengekspos capability yang benar-benar tersedia pada platform.

---

## 10. Cancellation and Timeout

### 10.1 Cancellation sources

Task dapat dibatalkan oleh:

- User.
- Application host.
- Source instance disposal.
- Extension unload.
- Deadline expiration.
- Runtime supervisor.
- Resource manager.
- Engine shutdown.

### 10.2 Cancellation propagation

Cancellation harus diteruskan dari Core ke runtime adapter dan host services.

Contoh:

```text
User Cancellation
       |
       v
Task Scheduler
       |
       v
Cancellation Manager
       |
       +---- Runtime Invocation
       |
       +---- HTTP Request
       |
       +---- Storage Operation
       |
       +---- Child Task
```

Child task yang memiliki hubungan lifecycle dengan parent harus ikut dibatalkan sesuai cancellation policy.

### 10.3 Timeout types

- Queue timeout.
- Initialization timeout.
- Invocation timeout.
- HTTP timeout.
- Background task deadline.
- Shutdown timeout.

Timeout harus dibedakan agar error report dapat menjelaskan tahap yang gagal.

### 10.4 Cancellation limitations

Cancellation bersifat cooperative apabila runtime atau operation tidak mendukung interruption langsung.

Jika runtime tidak berhenti setelah grace period, Runtime Supervisor dapat menghentikan proses terisolasi.

Jangan mematikan seluruh engine hanya untuk menghentikan satu extension.

---

## 11. Runtime Supervisor

Runtime Supervisor bertanggung jawab menjaga runtime tetap berada dalam kondisi yang valid.

### 11.1 Responsibilities

- Monitor runtime health.
- Track active invocations.
- Detect runtime crash.
- Detect unresponsive execution.
- Manage restart.
- Coordinate unload.
- Release runtime resources.
- Report diagnostics.

### 11.2 Health states

| State | Meaning |
|---|---|
| HEALTHY | Berjalan normal |
| DEGRADED | Ada masalah tetapi masih beroperasi |
| UNRESPONSIVE | Tidak memberikan respons |
| CRASHED | Runtime berhenti secara abnormal |
| RESTARTING | Sedang dimulai ulang |
| STOPPED | Tidak aktif |

### 11.3 Health checks

Health checks harus disesuaikan dengan runtime.

Contoh:

- Runtime heartbeat.
- Worker response.
- IPC responsiveness.
- Event loop responsiveness.
- Process liveness.
- Memory pressure.
- Pending invocation duration.

Health check tidak boleh menjalankan extension business method secara otomatis tanpa alasan dan permission yang sesuai.

---

## 12. Recovery and Restart Policy

### 12.1 Recovery workflow

```text
Runtime Failure
      |
      v
Mark CRASHED
      |
      v
Stop New Invocations
      |
      v
Cancel Active Tasks
      |
      v
Collect Diagnostics
      |
      v
Cleanup Resources
      |
      v
Evaluate Restart Policy
      |
      +---- Restart Allowed
      |          |
      |          v
      |       Restart Runtime
      |          |
      |          v
      |       Reinitialize
      |
      +---- Restart Denied
                 |
                 v
             Mark FAILED
```

### 12.2 Restart policies

| Policy | Behavior |
|---|---|
| Never | Tidak otomatis restart |
| On Failure | Restart ketika terjadi kegagalan |
| Always | Restart ketika runtime berhenti |
| Manual | Membutuhkan intervensi |

Default untuk extension runtime adalah `On Failure` dengan restart limit dan backoff.

### 12.3 Backoff

Gunakan exponential backoff dengan jitter.

Contoh konfigurasi awal:

- Initial delay: 1 second.
- Multiplier: 2.
- Maximum delay: 60 seconds.
- Maximum automatic restart attempts: 5.

Setelah restart limit tercapai, extension masuk ke status `FAILED` atau `DISABLED` sesuai policy.

Restart tidak boleh menyebabkan infinite crash loop.

### 12.4 State restoration

State yang boleh dipulihkan:

- Persistent extension storage.
- Source instance configuration.
- Non-secret runtime configuration.
- Explicitly persisted task metadata.

State yang tidak boleh dipulihkan secara sembarangan:

- In-memory objects.
- Active execution stack.
- Uncommitted transactions.
- Temporary credentials.
- Sensitive data yang tidak memiliki persistence policy.

---

## 13. Extension Isolation and Resource Fairness

### 13.1 Isolation model

Setiap extension memiliki:

- Independent execution context.
- Permission context.
- Storage namespace.
- Resource budget.
- Task quota.
- Runtime state.

Untuk runtime yang berbagi proses, host API harus tetap menerapkan isolation pada tingkat extension.

Untuk extension dengan kebutuhan isolasi lebih tinggi, gunakan process isolation sesuai ADR-003 dan ADR-007.

### 13.2 Noisy neighbor protection

UEE harus mencegah satu extension mendominasi:

- CPU.
- Memory.
- Network concurrency.
- Task queue.
- Runtime worker.
- Storage I/O.

Mekanisme yang digunakan:

- Per-extension quotas.
- Fair scheduling.
- Backpressure.
- Request admission control.
- Background task throttling.
- Runtime isolation.

---

## 14. Lifecycle Coordination

### 14.1 Disable extension

Ketika extension dinonaktifkan:

1. Reject new invocations.
2. Cancel background scheduling.
3. Cancel pending tasks.
4. Handle active invocations.
5. Unregister source instances.
6. Release runtime resources.
7. Persist permitted state.
8. Update lifecycle status.

### 14.2 Update extension

Update extension harus menggunakan transactional lifecycle:

1. Mark extension as updating.
2. Stop admission of new tasks.
3. Drain atau cancel active tasks.
4. Prepare new package.
5. Validate package.
6. Update dependency environment.
7. Replace runtime registration.
8. Initialize new version.
9. Run health validation.
10. Commit update.
11. Roll back apabila initialization gagal.

Tidak boleh ada kondisi ketika dua versi extension menulis ke namespace yang sama tanpa update coordination.

### 14.3 Uninstall extension

Uninstall harus memeriksa:

- Active source instances.
- Pending tasks.
- Background tasks.
- Dependency references.
- Storage references.
- Runtime resources.

Penghapusan persistent data mengikuti kebijakan ADR-010 dan tidak boleh dilakukan diam-diam.

---

## 15. Graceful Shutdown

Engine shutdown harus dikoordinasikan oleh Shutdown Coordinator.

### 15.1 Shutdown sequence

```text
Shutdown Requested
       |
       v
Reject New Tasks
       |
       v
Stop Background Scheduling
       |
       v
Drain or Cancel Active Tasks
       |
       v
Unload Extensions
       |
       v
Terminate Runtime Processes
       |
       v
Flush Storage and Logs
       |
       v
Release Resources
       |
       v
Engine Stopped
```

### 15.2 Shutdown modes

| Mode | Behavior |
|---|---|
| Graceful | Tunggu operasi yang diperbolehkan selesai |
| Bounded | Beri waktu terbatas, lalu cancel |
| Immediate | Hentikan secepat mungkin |
| Forced | Terminate isolated processes |

Default shutdown adalah `Bounded`.

Durasi grace period dapat dikonfigurasi berdasarkan platform dan deployment mode.

### 15.3 Persistence

Sebelum shutdown selesai, UEE harus:

- Menyelesaikan transaksi yang dapat diselesaikan.
- Membatalkan transaksi yang tidak aman untuk dilanjutkan.
- Menyimpan state yang diizinkan.
- Flush log.
- Menutup database connection.
- Menutup IPC channels.

---

## 16. Internal Rust Interfaces

Komponen lifecycle dan scheduling harus berkomunikasi melalui typed Rust interfaces.

Contoh konseptual:

```rust
#[async_trait::async_trait]
pub trait TaskScheduler: Send + Sync {
    async fn submit(
        &self,
        request: ExecutionRequest,
    ) -> Result<TaskHandle, SchedulerError>;

    async fn cancel(
        &self,
        task_id: TaskId,
    ) -> Result<(), SchedulerError>;
}

#[async_trait::async_trait]
pub trait RuntimeSupervisor: Send + Sync {
    async fn start(
        &self,
        extension_id: ExtensionId,
    ) -> Result<RuntimeHandle, RuntimeError>;

    async fn stop(
        &self,
        runtime_id: RuntimeId,
    ) -> Result<(), RuntimeError>;

    async fn health(
        &self,
        runtime_id: RuntimeId,
    ) -> Result<RuntimeHealth, RuntimeError>;
}
```

Signature final harus mengikuti desain internal crate.

Trait di atas hanya contoh batas tanggung jawab.

### 16.1 Tokio integration

Tokio dapat digunakan untuk:

- Async task execution.
- Channels.
- Cancellation tokens.
- Semaphores.
- Timers.
- Task supervision.

Hindari penggunaan `tokio::spawn` tanpa task ownership atau tracking.

Setiap task yang memiliki lifecycle harus terdaftar dalam task manager agar dapat dibatalkan dan dibersihkan.

---

## 17. Public API and Events

Standalone mode menyediakan endpoint untuk task management.

Contoh:

```text
POST   /api/v1/tasks
GET    /api/v1/tasks/{task_id}
DELETE /api/v1/tasks/{task_id}

GET    /api/v1/extensions/{extension_id}/status
POST   /api/v1/extensions/{extension_id}/suspend
POST   /api/v1/extensions/{extension_id}/resume
POST   /api/v1/extensions/{extension_id}/restart
```

Endpoint harus mengikuti authorization policy ADR-004 dan ADR-007.

### 17.1 Lifecycle events

Contoh event:

- `extension.initializing`
- `extension.ready`
- `extension.suspended`
- `extension.failed`
- `extension.restarted`
- `source_instance.created`
- `source_instance.disposed`
- `task.queued`
- `task.started`
- `task.completed`
- `task.cancelled`
- `task.timeout`
- `runtime.crashed`
- `runtime.recovered`
- `resource.limit_reached`

Event harus memiliki timestamp, correlation ID, dan payload yang sesuai.

Sensitive data tidak boleh dimasukkan ke event secara default.

---

## 18. Observability Integration

ADR-016 mengintegrasikan lifecycle monitoring dengan ADR-012.

Metrics yang diperlukan:

### Scheduler metrics
- Queue length.
- Queue wait time.
- Task throughput.
- Task rejection count.
- Task cancellation count.
- Task timeout count.

### Runtime metrics
- Active runtime count.
- Runtime restart count.
- Runtime crash count.
- Runtime initialization duration.
- Runtime health state.

### Resource metrics
- Memory usage.
- CPU usage.
- Active invocations.
- Open connections.
- Temporary storage usage.
- Per-extension quota utilization.

### Background metrics
- Scheduled task count.
- Missed schedule count.
- Overlapping execution prevented.
- Background task duration.

Metrics harus menggunakan bounded labels dan tidak boleh menggunakan Request ID atau arbitrary user input sebagai metric label.

---

## 19. Configuration Model

Contoh konfigurasi konseptual:

```json
{
  "scheduler": {
    "maxConcurrentTasks": 32,
    "maxPendingTasks": 1000,
    "queueWaitTimeoutSeconds": 60,
    "fairScheduling": true
  },
  "extensions": {
    "maxConcurrentRequests": 5,
    "maxPendingTasks": 100,
    "restartPolicy": "on_failure",
    "maxRestartAttempts": 5
  },
  "background": {
    "enabled": true,
    "maxConcurrentTasks": 2,
    "overlapPolicy": "skip"
  },
  "shutdown": {
    "mode": "bounded",
    "gracePeriodSeconds": 30
  }
}
```

Nilai konfigurasi harus divalidasi terhadap batas minimum dan maksimum yang diizinkan.

Per-extension configuration dapat melakukan override selama tidak melampaui policy global.

---

## 20. Platform-Specific Considerations

| Platform | Scheduling and lifecycle considerations |
|---|---|
| Windows | Process supervision, Job Objects, Named Pipes |
| Linux | Process groups, signals, cgroups jika tersedia |
| macOS | Process supervision dan App Sandbox |
| Android | App lifecycle, WorkManager, foreground service policy |
| iOS | Background execution restrictions dan app suspension |
| Browser | Tab lifecycle, service workers, limited background execution |
| Server | Long-running scheduler dan process supervision |

UEE tidak boleh mengasumsikan bahwa seluruh platform mendukung persistent background execution.

Platform capability harus tersedia melalui API capability discovery.

---

## 21. Acceptance Criteria

ADR-016 dianggap terimplementasi apabila:

- [ ] Extension lifecycle dikelola oleh Core.
- [ ] Source instance memiliki lifecycle independen.
- [ ] Task Scheduler mendukung priority.
- [ ] Execution queue memiliki batas kapasitas.
- [ ] Per-extension concurrency limit diterapkan.
- [ ] Global resource limit diterapkan.
- [ ] Request cancellation dapat diteruskan ke runtime.
- [ ] Timeout memiliki kategori yang jelas.
- [ ] Background task scheduling tersedia.
- [ ] Overlapping scheduled task dapat dikendalikan.
- [ ] Runtime Supervisor dapat mendeteksi crash.
- [ ] Restart policy dan backoff tersedia.
- [ ] Runtime recovery tidak memengaruhi extension lain.
- [ ] Extension update memiliki transactional lifecycle.
- [ ] Graceful shutdown tersedia.
- [ ] Resource usage dapat dipantau.
- [ ] Lifecycle events tersedia.
- [ ] Scheduler metrics terintegrasi dengan observability.
- [ ] Platform-specific background restrictions dihormati.

---

## 22. Implementation Phases

### Phase 1 — Lifecycle Foundation

- Extension lifecycle state machine.
- Source instance manager.
- Runtime lifecycle coordination.
- State transition validation.

### Phase 2 — Scheduler

- Task scheduler.
- Execution queue.
- Priority.
- Cancellation.
- Timeout.
- Queue backpressure.

### Phase 3 — Resource Management

- Per-extension resource budgets.
- Global limits.
- Concurrency controls.
- Resource accounting.
- Noisy neighbor protection.

### Phase 4 — Background Execution

- Scheduled task manager.
- Fixed delay.
- Fixed rate.
- Calendar scheduling.
- Event-driven tasks.
- Platform capability integration.

### Phase 5 — Recovery and Shutdown

- Runtime supervisor.
- Crash detection.
- Restart policy.
- Exponential backoff.
- Graceful shutdown.
- Transactional extension update.

### Phase 6 — Observability and Optimization

- Scheduler metrics.
- Runtime health monitoring.
- Resource monitoring.
- Stress testing.
- Fairness optimization.
- Performance tuning.

---

## 23. Final Decision Summary

UEE menggunakan centralized lifecycle management dan task scheduling yang dikelola Rust Core.

Setiap extension dan source instance memiliki execution context, resource budget, serta lifecycle independen. Scheduler menerapkan concurrency limits, priority, fair scheduling, backpressure, timeout, dan cancellation.

Runtime Supervisor bertanggung jawab terhadap health monitoring dan recovery. Background execution mengikuti kemampuan serta pembatasan sistem operasi, bukan diasumsikan tersedia secara universal.

**Status:** Proposed  
**Next ADR:** ADR-017 — Network, HTTP Client and Proxy Architecture

Dokumen berikutnya akan membahas lapisan komunikasi jaringan UEE secara lebih mendalam, meliputi HTTP client, connection pooling, proxy, DNS, TLS, redirect handling, request interception, network isolation, download manager, dan integrasi dengan Host API.