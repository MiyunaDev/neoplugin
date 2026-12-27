# ADR-010 — Cache and Storage Architecture

**Project:** Universal Extension Engine (UEE)  
**Document Type:** Architecture Decision Record  
**ADR Number:** 010  
**Version:** 1.0.0  
**Status:** Proposed  
**Date:** 2026-11-28  
**Depends on:** ADR-001, ADR-003, ADR-004, ADR-006, ADR-007, ADR-008, ADR-009

---

## 1. Context

Universal Extension Engine (UEE) membutuhkan sistem penyimpanan yang dapat menangani berbagai jenis data dari extension dan runtime tanpa mencampurkan data sensitif, konfigurasi, cache jaringan, maupun konten media.

Sistem harus mendukung beberapa mode deployment:

- **Embedded Mode:** Engine berjalan sebagai bagian dari aplikasi host.
- **Standalone Mode:** Engine berjalan sebagai proses atau service terpisah.
- **Multi-platform:** Windows, Linux, macOS, Android, iOS, dan lingkungan server.
- **Multi-runtime:** JavaScript, WebAssembly, JVM, dan runtime tambahan pada masa mendatang.

Penyimpanan tidak boleh bergantung pada framework aplikasi host. Rust Core bertanggung jawab menyediakan abstraksi penyimpanan dan mengelola akses berdasarkan identitas extension, source, source instance, dan account.

### 1.1. Problem Statement

Beberapa kategori data memiliki kebutuhan yang berbeda:

1. Data konfigurasi extension harus tetap tersedia setelah aplikasi ditutup.
2. HTTP response membutuhkan cache dengan validasi dan kebijakan HTTP yang benar.
3. Konten media membutuhkan penyimpanan file atau blob berukuran besar.
4. Metadata repository membutuhkan sinkronisasi dan retensi tersendiri.
5. Runtime membutuhkan ruang sementara untuk proses eksekusi.
6. Data autentikasi dan credential tidak boleh disimpan melalui penyimpanan biasa.
7. Cache dari satu extension tidak boleh dapat diakses oleh extension lain tanpa izin.

Menyatukan semua kebutuhan tersebut ke dalam satu tabel SQLite atau satu direktori filesystem akan menyulitkan pengelolaan, isolasi, invalidasi, dan optimasi performa.

---

## 2. Decision Summary

UEE akan menggunakan **Layered Storage Architecture** dengan beberapa jenis storage yang memiliki tanggung jawab terpisah.

Keputusan utama:

- SQLite menjadi metadata database dan transactional storage utama.
- Filesystem menjadi backend untuk blob, media, package, dan data berukuran besar.
- Cache HTTP dikelola oleh HTTP Host Service.
- Persistent extension storage disediakan melalui Host API.
- Runtime temporary storage memiliki lifecycle terpisah.
- Credential dan secret tetap dikelola oleh Credential Vault dari ADR-009.
- Repository metadata tetap dikelola oleh Repository Manager dari ADR-008.
- Seluruh storage wajib menggunakan namespace dan access control.
- Storage backend dapat diganti sesuai platform tanpa mengubah Extension API.
- Embedded dan Standalone Mode menggunakan abstraksi storage yang sama.

---

## 3. Storage Domain Classification

UEE membagi penyimpanan menjadi beberapa domain.

### 3.1. Persistent Extension Storage

Digunakan untuk menyimpan data yang dibuat atau dikelola oleh extension.

Contoh:

- Preferensi extension.
- Riwayat pencarian.
- Bookmark internal.
- Informasi konfigurasi source.
- Data sinkronisasi lokal.
- Status atau metadata yang diperlukan extension.

Karakteristik:

- Persistent.
- Terisolasi per extension dan source instance.
- Memiliki quota.
- Mendukung operasi key-value.
- Tidak dapat membaca data extension lain secara langsung.
- Dapat diekspor jika mendapatkan permission yang sesuai.

### 3.2. HTTP Cache

Digunakan oleh HTTP Host Service untuk menyimpan response dari server eksternal.

Contoh:

- Response API.
- Metadata halaman.
- Daftar chapter.
- Daftar episode.
- Response pencarian.
- Thumbnail atau resource HTTP yang memenuhi kebijakan cache.

Karakteristik:

- Mematuhi semantik HTTP caching.
- Mendukung ETag dan Last-Modified.
- Memiliki expiration dan invalidation policy.
- Memisahkan cache berdasarkan konteks autentikasi.
- Tidak menyimpan response sensitif secara default.

HTTP Cache tidak boleh disamakan dengan persistent extension storage karena lifecycle dan validitas datanya berbeda.

### 3.3. Content Cache

Digunakan untuk menyimpan konten berukuran besar atau konten yang berpotensi diakses berulang.

Contoh:

- Gambar halaman manga atau komik.
- Thumbnail.
- Video.
- Audio.
- Subtitle.
- Dokumen dan file teks.
- Resource hasil download extension.

Karakteristik:

- Menggunakan filesystem atau blob backend.
- Mendukung partial download apabila memungkinkan.
- Memiliki content hash.
- Mendukung eviction berdasarkan quota dan kebijakan cache.
- Metadata disimpan dalam SQLite.

### 3.4. Metadata and Index Cache

Digunakan untuk menyimpan metadata yang membantu proses pencarian dan akses data.

Contoh:

- Source metadata.
- Informasi media.
- Metadata chapter.
- Mapping source ID.
- Index pencarian lokal.
- Metadata pagination atau cursor.

Data ini tidak selalu harus disimpan permanen. Retensi ditentukan oleh domain dan kebutuhan aplikasi.

### 3.5. Runtime Temporary Storage

Digunakan selama proses eksekusi extension.

Contoh:

- Temporary file.
- Intermediate response.
- Data hasil transformasi.
- Temporary download.
- Runtime scratch data.

Karakteristik:

- Memiliki lifecycle terbatas.
- Dapat dibersihkan ketika runtime dihentikan.
- Memiliki quota.
- Tidak digunakan sebagai penyimpanan data permanen.
- Tidak boleh menjadi tempat penyimpanan credential.

### 3.6. Package Cache

Digunakan untuk menyimpan package extension yang telah diunduh atau sedang diproses.

Contoh:

- File `.uee`.
- Package hasil download.
- Package versi sebelumnya.
- Temporary extraction.
- Package yang menunggu validasi.

Package cache terintegrasi dengan Extension Package Manager dari ADR-005 dan Repository Manager dari ADR-008.

### 3.7. Repository Metadata Storage

Digunakan oleh Repository Manager untuk menyimpan:

- Repository configuration.
- Repository index.
- Signed metadata.
- Snapshot dan timestamp.
- Extension version metadata.
- Synchronization state.

Penyimpanan ini tetap menjadi tanggung jawab Repository Manager. ADR-010 hanya menentukan bagaimana domain tersebut menggunakan storage infrastructure.

### 3.8. Credential and Secret Storage

Credential tidak menjadi bagian dari general storage.

Penyimpanan ini tetap mengikuti ADR-009:

- Windows Credential Manager atau DPAPI.
- macOS Keychain.
- Linux Secret Service atau encrypted fallback.
- Android Keystore.
- iOS Keychain.
- Native secure storage pada lingkungan server.

SQLite hanya boleh menyimpan reference atau identifier credential, bukan secret dalam bentuk plaintext.

### 3.9. Application-Level Storage

Data milik aplikasi host berada di luar namespace extension.

Contoh:

- Preferensi aplikasi.
- Konfigurasi engine.
- UI state.
- Pengaturan integrasi aplikasi.
- Konfigurasi deployment.

UEE tidak boleh memberikan akses application-level storage kepada extension secara otomatis.

---

## 4. Storage Architecture

### 4.1. Layered Architecture

Arsitektur penyimpanan dibagi menjadi beberapa layer:

1. **Storage API Layer**
   - Menyediakan interface untuk internal Rust Core dan runtime.
2. **Storage Policy Layer**
   - Memeriksa permission, namespace, quota, retention, dan encryption policy.
3. **Storage Service Layer**
   - Menangani operasi berdasarkan domain penyimpanan.
4. **Storage Backend Layer**
   - Menghubungkan layanan dengan SQLite, filesystem, secure storage, atau backend alternatif.
5. **Platform Storage Adapter**
   - Mengimplementasikan perbedaan filesystem dan native storage antarplatform.

### 4.2. Logical Architecture

```text
Extension Runtime
       |
       v
Host Storage API
       |
       v
Storage Access Controller
       |
       +-------------------+
       |                   |
       v                   v
Storage Policy       Namespace Manager
       |                   |
       +---------+---------+
                 |
                 v
          Storage Services
                 |
       +---------+----------+----------------+
       |         |          |                |
       v         v          v                v
   KV Store   HTTP Cache  Content Cache   Temp Storage
       |         |          |                |
       +---------+----------+----------------+
                 |
                 v
          Storage Backend
                 |
       +---------+----------+
       |         |          |
       v         v          v
    SQLite   Filesystem  Secure Backend
```

Diagram ini menunjukkan pembagian tanggung jawab secara logis. Implementasi internal tidak harus memaksa setiap service menggunakan backend yang sama.

### 4.3. Storage Backend Selection

| Storage Type | Primary Backend | Secondary Option |
|---|---|---|
| Extension KV | SQLite | Embedded alternative |
| HTTP Cache Metadata | SQLite | Memory |
| HTTP Response Body | Filesystem | Blob backend |
| Content Cache | Filesystem | Object storage |
| Package Cache | Filesystem | Memory for temporary data |
| Repository Metadata | SQLite | Filesystem for signed metadata |
| Runtime Temporary | Temporary filesystem | Memory |
| Credentials | Native secure storage | Encrypted vault |
| Application Config | Host-managed storage | SQLite |

Backend selection ditentukan oleh platform adapter dan deployment configuration.

---

## 5. Namespace and Data Isolation

### 5.1. Namespace Structure

Setiap data extension wajib memiliki namespace.

Logical namespace:

```text
uee/
├── engine/
│   ├── config/
│   ├── database/
│   └── logs/
│
├── extensions/
│   └── {extension_id}/
│       ├── storage/
│       │   └── {source_instance_id}/
│       │       └── {account_id}/
│       ├── cache/
│       │   └── {source_instance_id}/
│       └── temp/
│
├── http-cache/
├── content-cache/
├── packages/
├── repositories/
└── backups/
```

Struktur tersebut merupakan logical layout. Implementasi dapat menggunakan struktur database, filesystem, atau kombinasi keduanya.

### 5.2. Isolation Rules

- Extension hanya dapat mengakses namespace miliknya.
- Source instance memiliki namespace terpisah.
- Account memiliki pemisahan data apabila extension mendukung multi-account.
- HTTP cache harus memperhatikan authentication context.
- Temporary storage tidak dapat diakses oleh extension lain.
- Engine internal dapat mengakses namespace sesuai tanggung jawab service.
- Host application tidak otomatis mendapatkan akses terhadap seluruh data extension.

### 5.3. Identity Model

Namespace menggunakan identitas yang telah ditentukan oleh ADR-006 dan ADR-009:

- `extension_id`
- `source_id`
- `source_instance_id`
- `account_id`

`account_id` dapat bernilai null untuk data yang tidak terkait akun tertentu.

Perubahan identitas tidak boleh dilakukan dengan sekadar mengganti path atau namespace tanpa proses migrasi dan validasi kepemilikan data.

---

## 6. SQLite and Filesystem Strategy

### 6.1. SQLite Responsibilities

SQLite menjadi sumber metadata dan transactional state utama.

Contoh tabel:

**extension_storage**

| Column | Type | Description |
|---|---|---|
| id | TEXT | Unique record ID |
| extension_id | TEXT | Extension owner |
| source_instance_id | TEXT | Source instance |
| account_id | TEXT | Optional account |
| key | TEXT | Storage key |
| value | BLOB | Serialized value |
| schema_version | INTEGER | Data schema version |
| created_at | INTEGER | Creation timestamp |
| updated_at | INTEGER | Last update |

**cache_entries**

| Column | Type | Description |
|---|---|---|
| id | TEXT | Cache ID |
| namespace | TEXT | Cache namespace |
| cache_key | TEXT | Normalized cache key |
| content_hash | TEXT | Body identifier |
| content_length | INTEGER | Body size |
| expires_at | INTEGER | Expiration timestamp |
| last_accessed_at | INTEGER | Last access |
| created_at | INTEGER | Creation timestamp |

**content_objects**

| Column | Type | Description |
|---|---|---|
| hash | TEXT | Content hash |
| storage_path | TEXT | Blob location |
| content_type | TEXT | MIME type |
| size | INTEGER | Content size |
| created_at | INTEGER | Creation timestamp |
| last_accessed_at | INTEGER | Last access |

**storage_quotas**

| Column | Type | Description |
|---|---|---|
| namespace | TEXT | Storage namespace |
| storage_type | TEXT | Storage category |
| quota_bytes | INTEGER | Maximum allowed size |
| used_bytes | INTEGER | Current usage |
| updated_at | INTEGER | Last recalculation |

Implementasi dapat menambahkan tabel untuk migration, transaction journal, cache tags, download sessions, dan garbage collection.

### 6.2. Filesystem Responsibilities

Filesystem digunakan untuk:

- Media content.
- HTTP response body berukuran besar.
- Package archive.
- Temporary download.
- Export dan backup.
- Blob yang tidak efisien disimpan sebagai SQLite BLOB.

SQLite tidak digunakan sebagai tempat utama penyimpanan video, audio, atau file media besar.

### 6.3. Atomic File Operations

Penulisan file harus menggunakan mekanisme atomic write:

1. Tulis ke temporary file.
2. Flush data.
3. Validasi ukuran dan hash.
4. Rename ke lokasi final.
5. Commit metadata ke database.

Apabila operasi gagal, temporary file harus dibersihkan dan metadata tidak boleh menunjuk ke blob yang belum tersedia.

Proses penghapusan juga harus mempertimbangkan konsistensi metadata dan file fisik.

### 6.4. Content Addressable Storage

Untuk blob yang cocok, UEE menggunakan content-addressable storage berdasarkan hash.

Contoh:

```text
content-cache/
└── sha256/
    └── ab/
        └── cd/
            └── abcdef... 
```

Keuntungan:

- Menghindari duplikasi konten.
- Mempermudah integritas data.
- Mempermudah deteksi korupsi.
- Mendukung deduplication.

Namun, deduplication tidak boleh menyebabkan kebocoran antar-namespace. Metadata ownership dan access control tetap wajib diterapkan.

Hash yang sama tidak otomatis berarti extension berbeda boleh mengakses blob tersebut.

---

## 7. Persistent Extension Storage API

ADR-006 mendefinisikan Host API `Storage` dengan operasi dasar:

- `get`
- `set`
- `remove`
- `clear`
- `keys`

ADR-010 memperjelas bahwa operasi tersebut merupakan bagian dari **Persistent Extension Storage**, bukan seluruh sistem penyimpanan UEE.

### 7.1. API Specification

```typescript
interface ExtensionStorage {
  get<T>(key: string): Promise<T | null>;

  set<T>(key: string, value: T): Promise<void>;

  remove(key: string): Promise<void>;

  clear(): Promise<void>;

  keys(): Promise<string[]>;

  has(key: string): Promise<boolean>;

  getMany<T>(keys: string[]): Promise<Record<string, T | null>>;

  setMany<T>(entries: Record<string, T>): Promise<void>;

  removeMany(keys: string[]): Promise<void>;
}
```

Operasi tambahan dapat disediakan tanpa menghilangkan kompatibilitas terhadap API dasar.

### 7.2. Transaction Support

UEE harus menyediakan transactional operations untuk operasi yang membutuhkan konsistensi.

Contoh konseptual:

```typescript
await storage.transaction(async (tx) => {
  await tx.set("lastChapter", "chapter-20");
  await tx.set("lastReadAt", Date.now());
  await tx.set("progress", 20);
});
```

Ketentuan:

- Transaction harus atomic.
- Operasi yang gagal harus rollback.
- Transaction tidak boleh digunakan untuk operasi jaringan.
- Transaction memiliki batas waktu dan ukuran.
- Nested transaction hanya didukung jika backend mampu menjamin semantiknya.

### 7.3. Data Serialization

Storage API menerima nilai yang dapat diserialisasi.

Format standar:

- JSON-compatible values.
- String.
- Number.
- Boolean.
- Null.
- Array.
- Object.

Binary data harus menggunakan API blob terpisah, bukan dipaksakan ke key-value storage.

### 7.4. Storage Migration

Extension dapat mengubah struktur datanya seiring perubahan versi.

UEE menyediakan metadata `schema_version` dan mekanisme migration.

Contoh:

```typescript
interface StorageMigration {
  fromVersion: number;
  toVersion: number;
  migrate(context: MigrationContext): Promise<void>;
}
```

Migration harus:

- Dijalankan secara terkontrol.
- Memiliki batas waktu.
- Mendukung rollback jika memungkinkan.
- Tidak mengubah namespace extension lain.
- Tidak mengakses secret tanpa permission.
- Memiliki backup atau recovery strategy untuk perubahan berisiko.

---

## 8. HTTP Cache Architecture

### 8.1. Cache Ownership

HTTP cache dikelola oleh HTTP Host Service, bukan oleh extension secara langsung.

Extension dapat memberikan cache hint melalui request options, tetapi keputusan akhir tetap berada pada HTTP Cache Policy Engine.

### 8.2. HTTP Cache Metadata

Metadata cache sekurang-kurangnya menyimpan:

- Request method.
- Normalized URL.
- Request headers yang relevan.
- Response status.
- Response headers.
- ETag.
- Last-Modified.
- Cache-Control.
- Expires.
- Vary.
- Creation time.
- Last validation time.
- Expiration time.
- Authentication context.
- Response body reference.

### 8.3. HTTP Cache Semantics

Implementasi harus memperhatikan:

- `Cache-Control`
- `ETag`
- `If-None-Match`
- `Last-Modified`
- `If-Modified-Since`
- `Expires`
- `Vary`
- `Age`
- `no-store`
- `no-cache`
- `private`
- `public`
- `must-revalidate`

Cache tidak boleh mengabaikan aturan server hanya untuk meningkatkan cache hit rate.

### 8.4. Cache Key Normalization

Cache key harus mempertimbangkan:

- HTTP method.
- URL.
- Query parameters.
- Relevant request headers.
- Vary header.
- Authentication context.
- Cookie context.
- Source instance.

Normalisasi URL tidak boleh menghapus parameter yang memiliki pengaruh terhadap hasil response.

### 8.5. Authentication Isolation

Response yang terkait autentikasi harus dipisahkan berdasarkan session atau authentication context.

Aturan:

- Response dengan `Authorization` tidak boleh dibagikan ke cache publik secara otomatis.
- Cookie dari satu source instance tidak boleh digunakan untuk cache source instance lain.
- Response sensitif tidak disimpan secara default.
- `Cache-Control: private` harus dipatuhi.
- `Cache-Control: no-store` harus mencegah penyimpanan response.
- Logout dan session revocation harus memicu invalidation cache sensitif yang terkait.

Cache key tidak boleh menyimpan token atau cookie dalam bentuk plaintext. Gunakan identifier atau keyed digest untuk membedakan authentication context.

### 8.6. Stale-While-Revalidate

UEE dapat mendukung stale-while-revalidate ketika kebijakan response dan request mengizinkan.

Mekanisme:

1. Response cache yang masih fresh langsung dikembalikan.
2. Response stale dapat dikembalikan apabila kebijakan mengizinkan.
3. Background revalidation dilakukan.
4. Cache diperbarui setelah validasi berhasil.
5. Jika revalidation gagal, response stale hanya boleh dipertahankan sesuai kebijakan yang berlaku.

UEE tidak boleh mengabaikan `must-revalidate` atau aturan lain yang melarang penggunaan response stale.

### 8.7. Cache Invalidation

Cache dapat diinvalidasi berdasarkan:

- Cache key.
- URL.
- Source instance.
- Extension.
- Authentication session.
- Cache tag.
- Manual invalidation.
- Expiration.
- Repository atau extension update apabila relevan.

---

## 9. Content Cache Architecture

### 9.1. Supported Content

Content Cache mendukung:

- Image.
- Video.
- Audio.
- Text.
- Subtitle.
- HTML.
- Generic binary content.

Struktur metadata konten mengikuti Content Model dari ADR-006.

### 9.2. Content Lifecycle

```text
REQUESTED
    |
    v
DOWNLOADING
    |
    v
TEMPORARY
    |
    v
VALIDATING
    |
    v
COMMITTED
    |
    v
AVAILABLE
    |
    v
EXPIRED / EVICTED
```

Status tambahan seperti `FAILED`, `CANCELLED`, dan `CORRUPTED` dapat digunakan.

### 9.3. Partial Downloads

UEE harus mendukung partial download untuk resource yang memungkinkan.

Fitur:

- HTTP Range.
- Resume download.
- Download progress.
- Cancellation.
- Partial file cleanup.
- Content-Length validation.
- Content-Range validation.
- Hash validation setelah download selesai.

Resume tidak boleh dilakukan apabila validator atau resource identity menunjukkan bahwa resource telah berubah.

### 9.4. Streaming

Streaming tidak harus menunggu seluruh file selesai diunduh.

Content Service dapat menyediakan:

- Streaming response.
- Temporary blob access.
- Range-based reading.
- Progressive availability.

Jika konten hanya tersedia secara streaming dan tidak disimpan secara permanen, Engine tidak boleh mengasumsikan seluruh konten tersedia di Content Cache.

### 9.5. Content Deduplication

Content-addressable storage dapat digunakan untuk menghindari penyimpanan blob identik berulang kali.

Setiap blob memiliki metadata ownership dan reference count.

Blob baru boleh dihapus ketika tidak ada reference aktif dan tidak sedang digunakan oleh proses lain.

---

## 10. Cache Policy and Eviction

### 10.1. Policy Configuration

Setiap domain cache memiliki policy sendiri.

| Cache Domain | Default Policy | Configurable |
|---|---|---|
| HTTP Cache | HTTP semantics | Yes |
| Metadata Cache | TTL | Yes |
| Content Cache | LRU + quota | Yes |
| Package Cache | Version-aware retention | Yes |
| Runtime Temporary | Lifecycle-based | Limited |
| Repository Metadata | Signature and freshness policy | Yes |

Nilai TTL tidak boleh dipaksakan sama untuk semua extension dan source.

### 10.2. Eviction Strategy

UEE menggunakan kombinasi:

- TTL expiration.
- LRU (Least Recently Used).
- Size-based eviction.
- Explicit invalidation.
- Domain-specific cleanup.

LFU dapat menjadi strategi tambahan jika penggunaan berulang memang memberikan manfaat dan metadata frekuensi akses dapat dikelola secara efisien.

### 10.3. Eviction Priority

Prioritas cleanup:

1. Expired temporary data.
2. Abandoned partial downloads.
3. Expired cache entries.
4. Least recently used cache content.
5. Old package versions yang tidak lagi dibutuhkan.
6. Other reclaimable data sesuai policy.

Persistent extension storage dan credential tidak boleh dihapus sebagai bagian dari cache eviction biasa.

### 10.4. Quota Management

Quota diterapkan per namespace dan storage domain.

Konfigurasi awal yang disarankan:

| Domain | Suggested Default |
|---|---:|
| Extension persistent storage | 10 MiB |
| Extension cache | 100 MiB |
| Runtime temporary storage | 50 MiB |
| HTTP cache | 200 MiB |
| Content cache | 1 GiB |
| Package cache | 500 MiB |

Angka tersebut merupakan nilai awal untuk konfigurasi desktop/server, bukan batas universal.

Platform mobile dan perangkat dengan kapasitas terbatas harus dapat menggunakan quota yang lebih kecil.

Quota dapat diatur oleh host application atau administrator.

### 10.5. Quota Enforcement

Sebelum operasi storage dilakukan, Storage Policy harus:

1. Mengidentifikasi namespace.
2. Menghitung kebutuhan ruang.
3. Memeriksa quota.
4. Melakukan eviction apabila diizinkan.
5. Menolak operasi jika kapasitas tetap tidak mencukupi.

UEE harus mengembalikan error yang dapat dibedakan, seperti `STORAGE_QUOTA_EXCEEDED`.

---

## 11. Encryption and Data Protection

### 11.1. General Policy

Tidak semua data harus dienkripsi menggunakan mekanisme yang sama.

Kebijakan:

- Credential: native secure storage sesuai ADR-009.
- Sensitive persistent data: encrypted storage apabila didukung.
- General cache: mengikuti security policy host.
- Temporary files: menggunakan permission filesystem yang ketat dan dibersihkan sesuai lifecycle.
- Repository signatures: integritas diverifikasi menggunakan mekanisme ADR-008.
- Package integrity: mengikuti ADR-005 dan ADR-008.

### 11.2. Encryption at Rest

UEE menyediakan opsi encryption at rest untuk storage yang berisi data sensitif.

Kunci enkripsi:

- Tidak boleh disimpan bersama data terenkripsi.
- Harus terikat dengan instalasi atau identitas host sesuai kebijakan.
- Dikelola melalui native secure storage jika tersedia.
- Memiliki mekanisme rotasi dan recovery yang jelas.

Jika secure storage tidak tersedia, Engine harus menggunakan fallback yang eksplisit dan tidak mengklaim perlindungan setara hardware-backed storage.

### 11.3. Data Leakage Prevention

- Jangan mencatat secret ke log.
- Jangan memasukkan token atau cookie ke cache key dalam bentuk plaintext.
- Jangan menampilkan path internal kepada extension tanpa kebutuhan.
- Jangan membagikan blob lintas namespace tanpa authorization.
- Jangan mengizinkan extension membaca database SQLite secara langsung.

---

## 12. Data Retention and Uninstall Behavior

### 12.1. Uninstall Policy

Ketika extension dihapus, UEE membedakan:

- Extension package.
- Persistent extension data.
- Cache.
- Temporary data.
- Authentication data.
- Shared content blob.

Default uninstall behavior:

| Data | Default Behavior |
|---|---|
| Extension package | Delete |
| Runtime temporary data | Delete |
| Extension cache | Delete |
| HTTP cache owned by extension | Invalidate/Delete |
| Persistent extension storage | Preserve or delete according to explicit uninstall policy |
| Credentials | Revoke/delete local references according to ADR-009 |
| Shared content blob | Delete only when no active reference remains |
| Repository metadata | Preserve |

Host application dapat menentukan apakah persistent data dipertahankan atau dihapus.

### 12.2. Data Preservation

UEE menyediakan mekanisme export untuk persistent extension storage.

Export harus:

- Memerlukan permission.
- Memiliki metadata extension dan schema version.
- Memastikan data tidak tercampur dengan namespace lain.
- Tidak memasukkan credential secara default.
- Memiliki integritas file.

### 12.3. Data Import

Import harus memvalidasi:

- Extension identity.
- Schema version.
- Data format.
- File integrity.
- Namespace destination.
- Quota.
- Permission.

Import tidak boleh langsung menimpa data existing tanpa strategi conflict resolution.

---

## 13. Database Migration and Recovery

### 13.1. Schema Versioning

Database memiliki schema version tersendiri.

Setiap perubahan struktur harus memiliki migration yang dapat dijalankan secara berurutan.

Migration wajib:

- Memiliki version identifier.
- Memiliki transaction boundary.
- Memvalidasi database sebelum dan sesudah migration.
- Memiliki recovery strategy.
- Tidak menghapus data tanpa keputusan eksplisit.

### 13.2. Corruption Handling

Jika database mengalami corruption:

1. Hentikan operasi yang dapat memperburuk kondisi.
2. Jalankan integrity check.
3. Identifikasi bagian data yang terdampak.
4. Pulihkan dari backup jika tersedia.
5. Rebuild cache jika cache metadata rusak.
6. Pertahankan persistent data apabila masih dapat diselamatkan.
7. Catat recovery event.

Cache dapat direbuild karena sifatnya dapat diperoleh kembali. Persistent extension storage memerlukan perlakuan lebih hati-hati.

### 13.3. Backup Strategy

UEE dapat menyediakan backup untuk:

- Engine configuration.
- Extension persistent storage.
- Repository configuration.
- Metadata database.

Backup tidak secara otomatis mencakup credential. Credential memerlukan mekanisme export khusus yang aman dan eksplisit.

---

## 14. Cross-Platform Storage Adapter

UEE tidak boleh mengasumsikan lokasi storage yang sama di semua platform.

### 14.1. Platform Requirements

| Platform | Storage Consideration |
|---|---|
| Windows | AppData, ACL, file locking |
| Linux | XDG Base Directory, filesystem permissions |
| macOS | Application Support, sandbox, Keychain |
| Android | Internal app storage, scoped storage, Keystore |
| iOS | Application Support, sandbox, Keychain |
| Server | Configurable data directory, service permissions |

### 14.2. Storage Directory Resolution