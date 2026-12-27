# ADR-019 — Configuration Management and Extension Settings Architecture

**Project:** Universal Extension Engine (UEE)  
**Version:** 1.0.0  
**Status:** Proposed  
**Decision Area:** Configuration Infrastructure

---

## 1. Context and Problem Statement

UEE menjalankan extension melalui berbagai runtime dan platform. Setiap extension dapat memiliki konfigurasi berbeda, seperti:

- Base URL.
- Bahasa dan locale.
- Preferensi konten.
- Authentication settings.
- API endpoint.
- Network timeout.
- Proxy selection.
- Feature flags.
- Source-specific preferences.
- Account-specific settings.

Selain konfigurasi extension, engine juga memiliki konfigurasi global dan platform-specific.

Jika konfigurasi disimpan secara terpisah oleh setiap runtime atau extension, akan muncul beberapa masalah:

- Konfigurasi yang sama dapat terduplikasi.
- Perubahan konfigurasi sulit disinkronkan.
- Validasi tidak konsisten.
- Secret berpotensi disimpan dalam plaintext.
- Konfigurasi global dapat tertimpa oleh konfigurasi lokal.
- Update extension berisiko merusak konfigurasi lama.
- Host application tidak memiliki mekanisme konfigurasi yang konsisten.

UEE membutuhkan centralized configuration management dengan scope, schema, inheritance, migration, dan security policy yang jelas.

## 2. Decision

UEE akan menggunakan **Hierarchical Configuration Management Architecture**.

Seluruh konfigurasi dikelola oleh Rust Core melalui Configuration Manager.

Konfigurasi dibagi menjadi beberapa scope:

1. Engine Configuration.
2. Host Application Configuration.
3. Runtime Configuration.
4. Extension Configuration.
5. Source Configuration.
6. Source Instance Configuration.
7. Account Configuration.
8. Session Configuration.

Setiap scope memiliki namespace dan ownership yang jelas.

Konfigurasi sensitif tidak disimpan langsung dalam konfigurasi biasa. Sistem menggunakan Secret Reference yang terhubung dengan Credential Vault ADR-009.

Extension hanya dapat mengakses konfigurasi miliknya sendiri melalui Host API.

## 3. Architectural Components

Komponen utama:

| Component | Responsibility |
|---|---|
| Configuration Manager | Mengelola konfigurasi seluruh scope |
| Configuration Registry | Mendaftarkan schema dan metadata |
| Configuration Resolver | Menggabungkan konfigurasi berdasarkan scope |
| Schema Validator | Validasi tipe dan batas nilai |
| Configuration Store | Penyimpanan konfigurasi |
| Secret Reference Manager | Mengelola referensi credential |
| Migration Manager | Migrasi konfigurasi antarversi |
| Configuration Watcher | Mendeteksi perubahan |
| Configuration Event Dispatcher | Menerbitkan perubahan melalui ADR-018 |
| Configuration API | API untuk runtime dan host |

### 3.1 Architecture Overview

```text
                 Host Application
                        |
                        v
               Configuration API
                        |
                        v
               Configuration Manager
                        |
          +-------------+-------------+
          |             |             |
          v             v             v
      Registry       Resolver       Validator
          |             |             |
          +-------------+-------------+
                        |
                        v
                Configuration Store
                        |
             +----------+----------+
             |                     |
             v                     v
       SQLite / Filesystem    Secret References
                                   |
                                   v
                             Credential Vault
                                   |
                                   v
                             ADR-009
```

## 4. Configuration Scope

Setiap konfigurasi memiliki scope yang menentukan ownership, visibility, dan lifecycle.

### 4.1 Engine Configuration

Konfigurasi global milik UEE.

Contoh:

- Default request timeout.
- Global resource limits.
- Storage paths.
- Default runtime settings.
- Repository configuration.
- Logging configuration.

Hanya host administrator atau aplikasi pemilik engine yang dapat mengubah konfigurasi ini.

### 4.2 Host Application Configuration

Konfigurasi yang berasal dari aplikasi yang mengintegrasikan UEE.

Contoh:

- Preferred language.
- UI-related preferences.
- Host application identity.
- Default content preferences.
- Application-specific behavior.

Engine tidak boleh mengasumsikan semua host application memiliki kebutuhan UI yang sama.

### 4.3 Runtime Configuration

Konfigurasi untuk runtime tertentu.

Contoh:

- QuickJS memory limit.
- WASM fuel limit.
- JVM process configuration.
- Runtime concurrency.
- Runtime initialization options.

Runtime configuration dikendalikan Core dan tidak dapat dinaikkan melewati security policy.

### 4.4 Extension Configuration

Konfigurasi global milik extension.

Contoh:

- Default language.
- Preferred server.
- Default content filters.
- Extension-specific options.

### 4.5 Source Configuration

Konfigurasi milik sebuah source yang disediakan extension.

Contoh:

- Source-specific base URL.
- Content category.
- Search defaults.
- Source-specific options.

Satu extension dapat memiliki beberapa source dengan konfigurasi berbeda.

### 4.6 Source Instance Configuration

Konfigurasi untuk instance tertentu dari sebuah source.

Contoh:

- Custom headers yang diizinkan.
- Preferred server.
- Instance-specific filters.
- Network policy selection.

Setiap source instance harus memiliki konfigurasi independen.

### 4.7 Account Configuration

Konfigurasi yang terkait dengan akun tertentu.

Contoh:

- Account-specific preferences.
- Preferred content language.
- Account-specific source settings.

Credential tetap dikelola oleh Credential Vault, bukan Account Configuration biasa.

### 4.8 Session Configuration

Konfigurasi sementara selama sesi berlangsung.

Contoh:

- Temporary search filters.
- Current request preferences.
- Temporary feature overrides.

Session configuration tidak otomatis disimpan secara permanen.

## 5. Configuration Inheritance

UEE menggunakan hierarchical resolution.

Urutan prioritas konfigurasi:

```text
Session
   |
   v
Account
   |
   v
Source Instance
   |
   v
Source
   |
   v
Extension
   |
   v
Host Application
   |
   v
Engine Default
```

Runtime configuration merupakan jalur konfigurasi tersendiri yang dibatasi oleh Core.

### 5.1 Resolution Rule

Untuk sebuah configuration key, nilai paling spesifik yang tersedia akan digunakan selama tidak melanggar policy.

Contoh:

| Scope | `language` |
|---|---|
| Engine | `en` |
| Host | `id` |
| Extension | `en` |
| Source | `ja` |
| Source Instance | Not set |
| Account | `id` |
| Session | Not set |

Effective value:

`id`

Karena Account Configuration lebih spesifik daripada Source Configuration.

### 5.2 Security Override

Tidak semua konfigurasi boleh diwariskan atau ditimpa.

Contohnya:

- TLS verification tidak boleh dinonaktifkan extension.
- Maximum memory tidak boleh melewati host limit.
- Permission tidak dapat diberikan melalui configuration override.
- Network destination restrictions tidak dapat dilonggarkan extension.
- Secret references tidak boleh diwariskan secara otomatis antar-account.

Security policy selalu memiliki prioritas lebih tinggi daripada configuration inheritance.

### 5.3 Merge Strategies

Configuration Resolver mendukung beberapa strategi:

| Strategy | Behavior |
|---|---|
| Replace | Nilai child menggantikan parent |
| Deep Merge | Object digabung secara rekursif |
| Append | Array child ditambahkan |
| Set Union | Menggabungkan nilai unik |
| Override Only | Child hanya dapat mengganti key tertentu |
| Immutable | Nilai tidak dapat ditimpa child |

Setiap schema harus menentukan strategi merge untuk field yang relevan.

Jangan menerapkan deep merge secara otomatis untuk seluruh tipe data.

## 6. Configuration Schema

Setiap extension dapat mendefinisikan configuration schema.

Format awal menggunakan JSON Schema.

### 6.1 Example Manifest

```json
{
  "configuration": {
    "schema": "config.schema.json",
    "defaultValues": "config.defaults.json",
    "version": 1
  }
}
```

### 6.2 Example Schema

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "properties": {
    "language": {
      "type": "string",
      "default": "en"
    },
    "baseUrl": {
      "type": "string",
      "format": "uri"
    },
    "pageLimit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100,
      "default": 20
    },
    "enableCache": {
      "type": "boolean",
      "default": true
    }
  },
  "required": [
    "language",
    "baseUrl"
  ],
  "additionalProperties": false
}
```

Schema dapat menentukan:

- Data type.
- Required fields.
- Default values.
- Minimum dan maximum.
- Enum.
- String format.
- Array constraints.
- Nested objects.
- Custom validation metadata.

Schema digunakan sebagai kontrak konfigurasi, bukan sebagai sumber permission.

### 6.3 UI Metadata

Schema dapat memiliki metadata tambahan untuk membantu host application membuat configuration interface.

Contoh:

```json
{
  "language": {
    "type": "string",
    "title": "Preferred Language",
    "description": "Select the preferred content language",
    "enum": ["en", "id", "ja"],
    "default": "en",
    "ui": {
      "widget": "select",
      "group": "general",
      "order": 1
    }
  }
}
```

UI metadata tidak memengaruhi validasi keamanan.

Host application bebas menggunakan UI sendiri.

## 7. Configuration API

Extension tidak mengakses Configuration Store secara langsung.

Akses dilakukan melalui Host API.

### 7.1 Read Configuration

```typescript
const config = await host.config.get();

const language = config.language;
```

### 7.2 Read Specific Key

```typescript
const language = await host.config.get("language");
```

### 7.3 Update Configuration

```typescript
await host.config.set("language", "id");
```

### 7.4 Batch Update

```typescript
await host.config.update({
  language: "id",
  pageLimit: 30,
  enableCache: true
});
```

### 7.5 Configuration API Contract

```typescript
interface ConfigurationAPI {
  get<T = unknown>(key?: string): Promise<T>;

  set(
    key: string,
    value: unknown
  ): Promise<void>;

  update(
    values: Record<string, unknown>
  ): Promise<void>;

  reset(key?: string): Promise<void>;

  getSchema(): Promise<ConfigurationSchema>;

  getEffective(): Promise<Record<string, unknown>>;

  subscribe(
    handler: (event: ConfigurationChangedEvent) => void
  ): EventSubscription;
}
```

`getEffective()` hanya mengembalikan konfigurasi yang memang dapat diakses oleh extension tersebut.

Secret values tidak boleh muncul dalam hasilnya.

## 8. Secret and Credential References

Configuration Store tidak menyimpan password, API key, OAuth refresh token, atau credential sensitif secara langsung.

Sebagai gantinya, gunakan reference.

Contoh:

```json
{
  "authentication": {
    "apiKeyRef": "secret://credential/cred_123"
  }
}
```

Secret Reference Manager menghubungkan konfigurasi dengan Credential Vault ADR-009.

### 8.1 Secret Rules

- Secret reference harus memiliki ownership.
- Extension tidak dapat membaca secret milik extension lain.
- Secret tidak boleh ditampilkan dalam configuration export secara default.
- Secret tidak boleh muncul dalam logs.
- Secret reference yang tidak valid harus menghasilkan error.
- Permission harus diperiksa sebelum secret digunakan.
- Secret tidak boleh diwariskan antar-account tanpa persetujuan eksplisit.

### 8.2 Secret Access

Extension tidak boleh mengakses secret vault secara langsung.

Jika extension membutuhkan API key, host dapat menyediakan mekanisme authenticated request yang menggunakan credential reference secara internal.

Dengan demikian, extension tidak perlu menerima raw credential apabila tidak diperlukan.

## 9. Configuration Persistence

Konfigurasi non-secret disimpan melalui SQLite menggunakan SQLx.

Filesystem dapat digunakan untuk konfigurasi besar atau artifact pendukung apabila diperlukan.

### 9.1 Database Model

Tabel konseptual:

```sql
CREATE TABLE configurations (
    config_id TEXT PRIMARY KEY,

    scope_type TEXT NOT NULL,
    scope_id TEXT NOT NULL,

    namespace TEXT NOT NULL,

    schema_version INTEGER NOT NULL,

    config_data TEXT NOT NULL,

    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,

    UNIQUE(scope_type, scope_id, namespace)
);
```

Tabel dapat dikembangkan dengan revision history dan optimistic concurrency metadata.

### 9.2 Configuration Isolation

Namespace harus mengisolasi konfigurasi berdasarkan:

- Engine.
- Host application.
- Runtime.
- Extension.
- Source.
- Source instance.
- Account.
- Session.

Extension tidak dapat membaca database konfigurasi secara langsung.

### 9.3 Atomic Updates

Configuration update harus bersifat atomic.

Jika salah satu field tidak valid:

- Seluruh batch update ditolak.
- Nilai lama dipertahankan.
- Error menunjukkan field yang bermasalah.
- Tidak ada partial update.

Optimistic concurrency dapat menggunakan revision number untuk mencegah lost updates.

## 10. Dynamic Configuration Updates

Konfigurasi dapat berubah ketika engine sedang berjalan.

UEE mendukung dynamic configuration updates untuk field yang ditandai sebagai hot-reloadable.

### 10.1 Configuration Change Event

Contoh event ADR-018:

```typescript
interface ConfigurationChangedEvent {
  eventType: "configuration.changed";

  scopeType: string;
  scopeId: string;

  namespace: string;

  changedKeys: string[];

  revision: number;
}
```

Event tidak membawa secret values.

### 10.2 Reload Strategies

| Strategy | Behavior |
|---|---|
| Immediate | Langsung diterapkan |
| Next Request | Diterapkan pada request berikutnya |
| Reinitialize | Runtime atau source perlu diinisialisasi ulang |
| Restart Required | Engine atau komponen harus dimulai ulang |
| Immutable | Tidak dapat diubah ketika berjalan |

Setiap schema field dapat menentukan reload strategy.

### 10.3 Configuration Snapshot

Setiap execution context dapat menggunakan configuration snapshot.

Tujuannya agar satu request tidak mendapatkan kombinasi nilai dari dua revision berbeda.

Request yang sedang berjalan umumnya menyelesaikan eksekusi menggunakan snapshot awal.

Update berikutnya berlaku untuk request baru.

## 11. Configuration Migration

Ketika extension memperbarui schema, konfigurasi lama harus dapat dimigrasikan.

Configuration Migration Manager bertanggung jawab atas proses ini.

### 11.1 Migration Lifecycle

```text
LOAD CURRENT CONFIG
        |
        v
CHECK SCHEMA VERSION
        |
        v
MIGRATION REQUIRED?
        |
       / \
      NO  YES
      |    |
      |    v
      |  CREATE BACKUP
      |    |
      |    v
      |  RUN MIGRATION
      |    |
      |    v
      |  VALIDATE RESULT
      |    |
      |    v
      |  COMMIT
      |    |
      +----+
        |
        v
  CONFIGURATION READY
```

### 11.2 Migration Rules

- Migration harus memiliki versi asal dan tujuan.
- Migration harus dijalankan secara transactional.
- Configuration backup dibuat sebelum perubahan.
- Migration harus divalidasi dengan schema terbaru.
- Migration failure harus mempertahankan konfigurasi sebelumnya.
- Migration script tidak boleh otomatis mendapatkan akses filesystem atau network.
- Migration tidak boleh membaca raw secrets dari Credential Vault.

### 11.3 Migration Compatibility

Extension developer dapat menyediakan migration definition.

Namun Core tetap mengontrol eksekusinya.

Migration yang tidak dikenal atau tidak dipercaya harus ditolak.

## 12. Configuration Export and Import

UEE menyediakan mekanisme backup dan restore konfigurasi.

### 12.1 Export

Dapat mencakup:

- Engine configuration.
- Extension configuration.
- Source configuration.
- Source instance configuration.
- Account preferences.

Credential tidak disertakan secara default.

### 12.2 Import

Import harus melalui:

1. File validation.
2. Schema validation.
3. Scope validation.
4. Ownership validation.
5. Secret reference validation.
6. Conflict resolution.
7. Transactional commit.

### 12.3 Conflict Strategies

- Skip existing.
- Replace existing.
- Merge compatible values.
- Import as new profile.

Import tidak boleh mengganti security policy host tanpa persetujuan administrator.

## 13. Configuration Profiles

UEE dapat mendukung named configuration profiles.

Contoh:

- Default.
- Development.
- Testing.
- Production.
- Custom.

Profile dapat digunakan untuk mengganti konfigurasi yang memang aman untuk diubah.

Namun profile tidak boleh menjadi cara untuk menghindari permission enforcement atau runtime security limits.

Profile switching harus menghasilkan configuration revision baru dan event perubahan.

## 14. Configuration Validation and Error Model

Error dinormalisasi agar seluruh runtime memperoleh hasil yang konsisten.

| Error Code | Description |
|---|---|
| CONFIG_NOT_FOUND | Konfigurasi tidak ditemukan |
| CONFIG_INVALID_SCHEMA | Schema tidak valid |
| CONFIG_VALIDATION_FAILED | Nilai konfigurasi tidak valid |
| CONFIG_PERMISSION_DENIED | Tidak memiliki akses |
| CONFIG_SCOPE_MISMATCH | Scope tidak sesuai |
| CONFIG_CONFLICT | Revision mengalami konflik |
| CONFIG_MIGRATION_FAILED | Migrasi gagal |
| CONFIG_SECRET_UNAVAILABLE | Secret reference tidak tersedia |
| CONFIG_RELOAD_REQUIRED | Perlu reload atau restart |
| CONFIG_IMMUTABLE | Field tidak dapat diubah |

Validation error harus menyebutkan field yang bermasalah tanpa mengungkap secret value.

## 15. Platform and Deployment Considerations

| Platform | Configuration Backend |
|---|---|
| Windows | SQLite + secure credential backend |
| Linux | SQLite + Secret Service / secure fallback |
| macOS | SQLite + Keychain |
| Android | SQLite + Android Keystore |
| iOS | SQLite + Keychain |
| Node.js | Embedded Core or standalone IPC |
| Electron | Embedded Core or daemon |
| Flutter | Native Rust Core through FFI |
| React Native | Native module |
| Cordova | Native plugin |
| Browser | Host-managed storage adapter |

Browser deployment harus mengikuti pembatasan browser storage dan security model.

Browser adapter tidak boleh mengklaim menyediakan proteksi secret setara native secure storage.

Embedded mode tidak memerlukan localhost server.

## 16. Observability

Configuration Manager terintegrasi dengan ADR-012.

Metrics minimum:

- Configuration reads.
- Configuration writes.
- Validation failures.
- Migration failures.
- Configuration conflicts.
- Reload operations.
- Active configuration revisions.
- Secret reference resolution failures.

Logging hanya boleh mencatat metadata seperti:

- Scope type.
- Namespace.
- Changed keys.
- Revision.
- Operation status.

Configuration values dan secret values tidak boleh dicatat secara default.

## 17. Testing Strategy

### Unit Tests

- Schema validation.
- Configuration resolution.
- Inheritance.
- Merge strategy.
- Default value handling.
- Revision management.
- Secret reference validation.

### Integration Tests

- Configuration persistence.
- Multi-scope configuration.
- Concurrent updates.
- Dynamic reload.
- Migration.
- Export and import.
- Host API integration.

### Security Tests

- Cross-extension configuration access.
- Cross-account leakage.
- Secret exposure.
- Unauthorized configuration updates.
- Configuration-based permission escalation.
- Invalid migration scripts.
- Malicious imported configuration.

### Reliability Tests

- Engine crash during update.
- SQLite transaction interruption.
- Failed migration rollback.
- Concurrent configuration modification.
- Invalid schema during extension update.

## 18. Implementation Phases

### Phase 1 — Configuration Core

- Configuration Manager.
- Configuration Registry.
- SQLite persistence.
- Basic scope isolation.
- Schema validation.

### Phase 2 — Resolution Engine

- Hierarchical configuration.
- Merge strategies.
- Default values.
- Configuration snapshots.
- Revision management.

### Phase 3 — Extension API

- Host Configuration API.
- Read/write permissions.
- Configuration schema exposure.
- Configuration change events.

### Phase 4 — Security and Migration

- Secret references.
- Credential Vault integration.
- Migration Manager.
- Atomic migration.
- Configuration backup.

### Phase 5 — Advanced Management

- Export/import.
- Configuration profiles.
- Dynamic reload.
- Host UI integration.
- Platform adapter conformance.

## 19. Acceptance Criteria

ADR-019 dinyatakan implemented apabila:

1. Engine memiliki centralized Configuration Manager.
2. Setiap konfigurasi memiliki scope dan ownership.
3. Configuration Resolver mendukung hierarchical inheritance.
4. Merge strategy ditentukan berdasarkan schema.
5. Extension dapat mendefinisikan configuration schema.
6. Host API mendukung read dan update konfigurasi sesuai permission.
7. Secret tidak disimpan dalam plaintext configuration.
8. Configuration update bersifat atomic.
9. Dynamic updates menghasilkan event yang konsisten.
10. Configuration snapshot tersedia untuk execution context.
11. Migration dapat dilakukan secara transactional.
12. Export/import mengikuti ownership dan security policy.
13. Configuration tidak dapat digunakan untuk menaikkan permission.
14. Browser dan native deployment mendokumentasikan perbedaan kemampuan.
15. Kegagalan configuration tidak menyebabkan seluruh engine berhenti.

## 20. Consequences

### Positive

- Pengelolaan konfigurasi menjadi konsisten.
- Setiap source instance memiliki pengaturan independen.
- Mendukung multi-account.
- Extension dapat mendefinisikan setting sendiri.
- Host application memiliki kontrol konfigurasi yang jelas.
- Mendukung migration dan backup.
- Mengurangi risiko kebocoran credential.

### Negative

- Configuration Resolver menambah kompleksitas.
- Schema versioning perlu dikelola.
- Migration membutuhkan pengujian khusus.
- Dynamic reload tidak dapat diterapkan pada seluruh konfigurasi.
- Secret references membutuhkan integrasi erat dengan Credential Vault.

### Trade-offs

UEE memilih centralized hierarchical configuration daripada memberikan setiap runtime kebebasan menyimpan konfigurasi sendiri.

Konfigurasi tetap fleksibel pada tingkat extension, tetapi ownership, persistence, validation, dan security dikontrol oleh Core.

---

## 21. Next Decision

**ADR-020 — Internationalization, Localization and Content Normalization Architecture**

Dokumen berikutnya akan membahas dukungan multi-language, locale, timezone, encoding, regional formatting, language negotiation, serta normalisasi metadata konten lintas sumber.

Fokus pentingnya adalah membedakan bahasa antarmuka host, bahasa preferensi pengguna, bahasa konten dari sumber, dan bahasa metadata yang disediakan extension agar seluruh platform menggunakan representasi data yang konsisten.