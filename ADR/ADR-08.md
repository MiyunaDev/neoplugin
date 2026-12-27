# Universal Extension Engine (UEE)
## ADR-008 — Repository and Registry System

**Document Version:** 1.0.0  
**Status:** Proposed  
**Architecture:** Rust Core, Multi-Runtime  
**Scope:** Repository Management, Package Discovery, Distribution, Verification and Updates

---

# 1. Purpose

ADR-008 menetapkan arsitektur repository dan registry untuk mendistribusikan extension kepada aplikasi yang menggunakan UEE.

Sistem harus mendukung:

- Repository remote dan lokal.
- Multiple repository.
- Extension discovery.
- Package metadata.
- Package installation.
- Version management.
- Package updates.
- Repository synchronization.
- Signature verification.
- Repository trust management.
- Offline package installation.
- Repository prioritization.
- Dependency metadata.
- Extension compatibility information.

UEE tidak boleh bergantung pada satu repository resmi.

Developer dapat membuat repository sendiri selama mengikuti spesifikasi registry UEE.

# 2. Architectural Decision

UEE menggunakan model **decentralized repository architecture**.

Setiap repository merupakan sumber metadata dan distribusi paket extension yang terpisah.

Registry digunakan untuk mengindeks extension yang tersedia, sedangkan repository menyimpan metadata dan menyediakan package artifact.

## 2.1 Architecture

```text
Application
    |
    v
UEE Core
    |
    +---- Repository Manager
    |       |
    |       +---- Repository Registry
    |       +---- Repository Synchronizer
    |       +---- Trust Manager
    |
    +---- Package Manager
    |       |
    |       +---- Package Resolver
    |       +---- Package Downloader
    |       +---- Package Validator
    |       +---- Installer
    |
    +---- Extension Manager
            |
            +---- Installed Extensions
            +---- Runtime Registration

Remote Repositories
    |
    +---- Official Repository
    +---- Community Repository
    +---- Private Repository
    +---- Self-hosted Repository

Local Sources
    |
    +---- Local Directory
    +---- ZIP Package
    +---- Imported Package
```

## 2.2 Separation of Responsibilities

| Component | Responsibility |
|---|---|
| Repository Manager | Mengelola daftar repository |
| Registry Client | Mengambil metadata repository |
| Synchronizer | Sinkronisasi metadata |
| Package Resolver | Menentukan versi dan dependency |
| Downloader | Mengunduh package |
| Validator | Memverifikasi package |
| Installer | Memasang package |
| Extension Manager | Mendaftarkan extension ke runtime |

Repository tidak bertanggung jawab menjalankan extension.

# 3. Repository Types

UEE mendukung beberapa jenis repository.

## 3.1 Remote Public Repository

Repository yang dapat diakses melalui internet.

Contoh:

- Official UEE Repository.
- Community Repository.
- Third-party Repository.

## 3.2 Private Repository

Repository yang memerlukan authentication.

Contoh penggunaan:

- Organisasi.
- Tim pengembangan.
- Distribusi extension internal.
- Repository berbayar atau terbatas.

Authentication repository harus dikelola secara terpisah dari authentication source extension.

## 3.3 Local Repository

Repository yang menggunakan direktori lokal sebagai sumber paket.

Contoh:

```text
extensions/
    repository.json
    packages/
        extension-a.uee
        extension-b.uee
```

## 3.4 Direct Package Source

Pengguna dapat menginstal package langsung dari file atau URL.

Direct package tidak otomatis dianggap tepercaya hanya karena berasal dari URL HTTPS.

Package tetap harus melalui validasi dan verifikasi.

# 4. Repository Identity

Setiap repository memiliki ID unik.

Contoh:

```json
{
  "id": "community",
  "name": "UEE Community Repository",
  "description": "Community maintained extensions",
  "url": "https://example.org/uee/repository.json",
  "type": "remote",
  "enabled": true
}
```

Repository ID tidak boleh berubah hanya karena nama atau URL repository berubah.

Apabila repository berpindah domain, identitas dan kepemilikan harus diverifikasi melalui mekanisme trust dan signature.

# 5. Repository Manifest

Setiap repository menyediakan manifest yang menjelaskan metadata dan struktur registry.

Contoh:

```json
{
  "schemaVersion": "1.0",
  "repository": {
    "id": "community",
    "name": "UEE Community Repository",
    "description": "Community maintained extensions",
    "publisher": "UEE Community"
  },
  "generatedAt": "2026-11-28T00:00:00Z",
  "expiresAt": "2026-11-29T00:00:00Z",
  "index": {
    "url": "index.json",
    "format": "json"
  },
  "signatures": [
    {
      "algorithm": "Ed25519",
      "keyId": "community-key-01",
      "value": "BASE64_SIGNATURE"
    }
  ]
}
```

## 5.1 Required Fields

| Field | Required | Description |
|---|---|---|
| schemaVersion | Yes | Registry schema version |
| repository.id | Yes | Repository identity |
| repository.name | Yes | Display name |
| generatedAt | Yes | Generation timestamp |
| index.url | Yes | Registry index location |
| signatures | Policy-based | Repository signature |

`expiresAt` digunakan untuk menghindari penggunaan metadata yang terlalu lama tanpa peringatan.

Repository tanpa signature dapat diizinkan berdasarkan policy, tetapi harus ditandai sebagai unverified.

# 6. Registry Index

Registry index berisi daftar extension yang tersedia.

Contoh:

```json
{
  "schemaVersion": "1.0",
  "extensions": [
    {
      "id": "com.example.manga-source",
      "name": "Example Manga",
      "description": "Example manga source",
      "latestVersion": "1.2.0",
      "versions": [
        {
          "version": "1.2.0",
          "manifest": "packages/com.example.manga-source/1.2.0/manifest.json",
          "package": "packages/com.example.manga-source/1.2.0/extension.uee",
          "publishedAt": "2026-11-20T00:00:00Z"
        }
      ]
    }
  ]
}
```

Registry index tidak harus menyimpan seluruh detail extension.

Detail versi dan metadata tambahan dapat diambil dari package manifest atau metadata endpoint.

# 7. Extension Package Metadata

Setiap versi extension harus mempunyai metadata sendiri.

```json
{
  "id": "com.example.manga-source",
  "name": "Example Manga",
  "version": "1.2.0",
  "apiVersion": "1.0",
  "runtime": "javascript",
  "platforms": [
    "android",
    "windows",
    "linux",
    "macos",
    "ios"
  ],
  "package": {
    "filename": "extension.uee",
    "size": 102400,
    "checksum": {
      "algorithm": "SHA-256",
      "value": "PACKAGE_HASH"
    }
  },
  "compatibility": {
    "minimumEngineVersion": "1.0.0",
    "maximumEngineVersion": null
  },
  "dependencies": [],
  "permissions": [
    "network.http",
    "storage.local"
  ]
}
```

Platform compatibility tidak hanya ditentukan oleh sistem operasi.

Engine juga harus mempertimbangkan runtime, arsitektur CPU, API version, dan host capabilities.

# 8. Package Format

UEE menggunakan format package dengan ekstensi `.uee`.

Secara internal package dapat menggunakan ZIP dengan struktur standar.

```text
example-extension.uee
    |
    +---- manifest.json
    +---- metadata.json
    +---- icon.png
    +---- runtime/
    |       |
    |       +---- index.js
    |
    +---- resources/
    |
    +---- dependencies/
    |
    +---- signatures/
```

Ketentuan:

- Manifest wajib tersedia.
- Entrypoint harus sesuai manifest.
- File harus berada dalam struktur yang valid.
- Package tidak boleh menulis keluar dari direktori instalasi.
- File yang tidak terdaftar tetap harus divalidasi.
- Package signature harus dapat diverifikasi.

Package harus menggunakan format dan struktur yang konsisten lintas platform.

# 9. Repository Manager API

Repository Manager merupakan komponen internal UEE.

Kontrak konseptual:

```typescript
interface RepositoryManager {
  addRepository(
    repository: RepositoryConfig
  ): Promise<void>;

  removeRepository(
    repositoryId: string
  ): Promise<void>;

  enableRepository(
    repositoryId: string
  ): Promise<void>;

  disableRepository(
    repositoryId: string
  ): Promise<void>;

  listRepositories(): Promise<Repository[]>;

  syncRepository(
    repositoryId: string
  ): Promise<SyncResult>;

  syncAll(): Promise<SyncResult[]>;
}
```

Repository dapat dinonaktifkan tanpa menghapus konfigurasi atau extension yang sudah diinstal.

# 10. Extension Discovery API

Aplikasi dapat mencari extension berdasarkan:

- Nama.
- Extension ID.
- Publisher.
- Category.
- Runtime.
- Media type.
- Platform.
- Repository.
- Compatibility.

Kontrak:

```typescript
interface ExtensionDiscovery {
  search(
    query: string,
    options?: SearchOptions
  ): Promise<ExtensionListing[]>;

  getDetails(
    extensionId: string
  ): Promise<ExtensionListing>;

  getVersions(
    extensionId: string
  ): Promise<ExtensionVersion[]>;

  getCategories(): Promise<Category[]>;
}
```

Model listing:

```typescript
interface ExtensionListing {
  id: string;
  name: string;
  description?: string;

  publisher?: string;
  icon?: string;

  latestVersion: string;

  repositoryId: string;

  runtime: string;
  platforms: string[];

  categories?: string[];

  trustLevel: string;
}
```

Search harus dapat menggabungkan hasil dari beberapa repository tanpa menghilangkan asal repository masing-masing.

# 11. Multiple Repository Handling

Satu extension ID dapat ditemukan di lebih dari satu repository.

UEE harus memiliki aturan konflik.

Contoh:

```text
Repository A
    com.example.extension
    version 1.0.0

Repository B
    com.example.extension
    version 1.1.0

Repository C
    com.example.extension
    version 0.9.0
```

Engine tidak boleh langsung menganggap versi tertinggi selalu paling tepercaya.

Prioritas resolusi harus mempertimbangkan:

1. Repository yang dipilih pengguna.
2. Trust policy.
3. Signature validity.
4. Compatibility.
5. Version constraint.
6. Repository priority.

Pengguna harus dapat memilih repository asal secara eksplisit.

## 11.1 Repository Priority

Repository dapat memiliki prioritas:

```json
{
  "id": "official",
  "priority": 100
}
```

Angka yang lebih tinggi berarti prioritas lebih tinggi.

Priority hanya menjadi faktor resolusi, bukan bukti keaslian package.

## 11.2 Namespace Protection

UEE sebaiknya menyediakan namespace publisher agar repository tidak dapat secara sembarangan mengklaim extension milik publisher lain.

Registry resmi dapat menerapkan kebijakan ownership dan namespace reservation.

Repository independen tetap dapat menyediakan paket yang memiliki ID sama, tetapi engine harus menampilkan konflik dan asal paket dengan jelas.

# 12. Repository Synchronization

Repository synchronization memperbarui metadata lokal.

Alur:

```text
Start Sync
    |
    v
Fetch Repository Manifest
    |
    v
Validate Schema
    |
    v
Verify Signature
    |
    v
Check Expiration
    |
    v
Fetch Registry Index
    |
    v
Validate Index
    |
    v
Update Local Metadata
    |
    v
Complete
```

## 12.1 Synchronization Requirements

- Mendukung HTTP conditional requests.
- Menggunakan ETag atau Last-Modified jika tersedia.
- Tidak mengunduh package binary saat sinkronisasi metadata biasa.
- Memiliki timeout dan retry policy.
- Memvalidasi signature.
- Menyimpan cache metadata.
- Mempertahankan metadata terakhir yang valid jika sinkronisasi gagal.
- Mencatat waktu sinkronisasi terakhir.

## 12.2 Offline Mode

Ketika offline:

- Repository lokal tetap tersedia.
- Metadata cache tetap dapat digunakan.
- Extension yang telah diinstal tetap dapat dijalankan.
- Package yang sudah di-cache dapat diinstal.
- Sinkronisasi remote ditunda.
- Engine tidak boleh menganggap metadata lama sebagai metadata terbaru.

# 13. Package Manager Integration

Repository Manager menyediakan metadata kepada Package Manager.

Package Manager bertanggung jawab terhadap:

- Resolusi versi.
- Download package.
- Dependency resolution.
- Validasi.
- Instalasi.
- Update.
- Rollback.
- Uninstall.

## 13.1 Installation Flow

```text
Select Extension
      |
      v
Resolve Version
      |
      v
Check Compatibility
      |
      v
Resolve Dependencies
      |
      v
Check Permissions
      |
      v
Download Package
      |
      v
Verify Signature
      |
      v
Verify Checksum
      |
      v
Validate Archive
      |
      v
Install
      |
      v
Register Extension
```

Package harus diverifikasi sebelum diekstrak atau didaftarkan untuk eksekusi.

# 14. Version Management

UEE menggunakan Semantic Versioning untuk extension.

Format:

`MAJOR.MINOR.PATCH`

Contoh:

- `1.0.0`
- `1.1.0`
- `1.1.1`
- `2.0.0`

Version resolver harus mendukung constraint.

Contoh:

```json
{
  "dependencies": [
    {
      "id": "com.example.shared-library",
      "version": "^1.2.0"
    }
  ]
}
```

Ketentuan:

- Major version menunjukkan breaking changes.
- Minor version menunjukkan fitur baru yang kompatibel.
- Patch version menunjukkan perbaikan yang kompatibel.
- Prerelease dapat digunakan untuk alpha, beta, dan release candidate.
- Build metadata tidak digunakan untuk menentukan precedence versi.

# 15. Update Management

UEE harus mendukung:

- Manual update.
- Automatic update.
- Update notification.
- Version pinning.
- Rollback.
- Update channel.

Contoh update channel:

| Channel | Purpose |
|---|---|
| Stable | Rilis produksi |
| Beta | Pengujian fitur baru |
| Alpha | Pengembangan awal |
| Development | Build pengembangan |

Pengguna harus dapat memilih channel jika repository menyediakan channel tersebut.

## 15.1 Safe Update

Update harus bersifat transactional.

```text
Current Version
      |
      v
Download New Version
      |
      v
Verify New Package
      |
      v
Prepare Installation
      |
      v
Stop Old Instance
      |
      v
Switch Version
      |
      v
Initialize New Version
      |
      +---- Success: Commit
      |
      +---- Failure: Rollback
```

Versi lama tidak boleh dihapus sebelum versi baru berhasil melewati proses validasi dan aktivasi.

# 16. Dependency Resolution

Dependency harus dideklarasikan secara eksplisit.

Contoh:

```json
{
  "dependencies": [
    {
      "id": "com.example.shared-library",
      "version": "^1.0.0",
      "optional": false
    }
  ]
}
```

UEE harus mendukung:

- Required dependencies.
- Optional dependencies.
- Version constraints.
- Dependency conflict detection.
- Circular dependency detection.
- Dependency integrity verification.

Untuk MVP, dependency hanya boleh merujuk pada extension package yang telah terdaftar.

Dynamic dependency download saat extension berjalan tidak diperbolehkan secara default.

# 17. Repository Authentication

Private repository dapat menggunakan:

- HTTP Basic Authentication.
- Bearer Token.
- API Key.
- OAuth2.
- Custom authentication provider.

Credential repository disimpan secara terpisah dari credential source extension.

```typescript
interface RepositoryAuthentication {
  type:
    | "none"
    | "basic"
    | "bearer"
    | "api_key"
    | "oauth2";

  credentialReference?: string;
}
```

`credentialReference` merupakan referensi ke secure credential storage milik host, bukan nilai token secara langsung.

# 18. Repository Security

Repository harus dianggap sebagai input eksternal yang tidak tepercaya.

UEE harus menerapkan:

- HTTPS untuk komunikasi remote.
- Signature verification.
- Package checksum verification.
- Manifest schema validation.
- Expiration checking.
- Repository identity verification.
- Redirect policy.
- Archive validation.
- Publisher ownership verification.
- Revocation support.

## 18.1 Metadata Integrity

Metadata repository harus ditandatangani agar perubahan pada registry dapat dideteksi.

Untuk implementasi lanjutan, UEE dapat menggunakan pendekatan seperti The Update Framework (TUF), khususnya untuk:

- Root of trust.
- Timestamp metadata.
- Snapshot metadata.
- Targets metadata.
- Key rotation.
- Threshold signatures.
- Rollback protection.
- Freeze attack mitigation.

UEE tidak perlu menciptakan seluruh mekanisme update trust dari nol apabila standar yang sudah matang dapat digunakan.

## 18.2 Revocation

Repository dapat mencabut package atau versi tertentu.

Contoh:

```json
{
  "revocations": [
    {
      "extensionId": "com.example.extension",
      "version": "1.0.0",
      "reason": "Security vulnerability",
      "severity": "high"
    }
  ]
}
```

Engine harus dapat:

- Memberikan peringatan.
- Memblokir instalasi baru.
- Menonaktifkan versi berbahaya berdasarkan policy.
- Merekomendasikan update.
- Mencatat alasan revocation.

Revocation harus dapat diverifikasi melalui metadata bertanda tangan.

# 19. Repository Management API

REST API untuk standalone mode:

| Method | Endpoint | Purpose |
|---|---|---|
| GET | `/api/v1/repositories` | List repositories |
| POST | `/api/v1/repositories` | Add repository |
| DELETE | `/api/v1/repositories/{id}` | Remove repository |
| POST | `/api/v1/repositories/{id}/sync` | Sync repository |
| POST | `/api/v1/repositories/{id}/enable` | Enable repository |
| POST | `/api/v1/repositories/{id}/disable` | Disable repository |
| GET | `/api/v1/extensions/search` | Search extensions |
| GET | `/api/v1/extensions/{id}` | Extension details |
| GET | `/api/v1/extensions/{id}/versions` | Available versions |
| POST | `/api/v1/extensions/{id}/install` | Install extension |
| POST | `/api/v1/extensions/{id}/update` | Update extension |

Endpoint tersebut merupakan API untuk standalone deployment. Embedded mode harus menyediakan operasi yang ekuivalen melalui binding.

# 20. Repository Events

UEE harus mengeluarkan event untuk operasi repository.

```typescript
type RepositoryEvent =
  | {
      type: "sync_started";
      repositoryId: string;
    }
  | {
      type: "sync_completed";
      repositoryId: string;
    }
  | {
      type: "sync_failed";
      repositoryId: string;
      error: string;
    }
  | {
      type: "package_download_progress";
      extensionId: string;
      downloaded: number;
      total?: number;
    }
  | {
      type: "package_installed";
      extensionId: string;
      version: string;
    }
  | {
      type: "update_available";
      extensionId: string;
      currentVersion: string;
      latestVersion: string;
    };
```

Aplikasi dapat menggunakan event untuk memperbarui UI tanpa polling berlebihan.

# 21. Repository Storage

UEE perlu menyimpan metadata repository dan package cache.

Struktur konseptual:

```text
uee-data/
    repositories/
        official/
            manifest.json
            index.json

        community/
            manifest.json
            index.json

    packages/
        cache/
            package-a.uee
            package-b.uee

        installed/
            extension-a/
                1.0.0/
                1.1.0/

    database/
        uee.db
```

Metadata dan package binary dapat dikelola secara terpisah.

Database menyimpan:

- Repository configuration.
- Repository trust state.
- Extension listing.
- Installed version.
- Package source.
- Package integrity metadata.
- Update state.
- Dependency relationship.

SQLite menjadi pilihan awal untuk penyimpanan metadata lokal.

# 22. CLI Integration

UEE CLI harus menyediakan perintah repository.

Contoh:

```bash
uee repo list

uee repo add https://example.org/uee/repository.json

uee repo remove community

uee repo sync

uee search "manga"

uee install com.example.manga-source

uee update com.example.manga-source

uee update --all

uee uninstall com.example.manga-source
```

CLI harus menampilkan:

- Repository asal.
- Versi.
- Trust state.
- Compatibility.
- Permission yang diminta.
- Status instalasi.

# 23. Acceptance Criteria

ADR-008 dianggap siap diimplementasikan ketika:

- [ ] Repository remote dapat ditambahkan.
- [ ] Repository lokal dapat digunakan.
- [ ] Multiple repository dapat dikelola.
- [ ] Repository dapat diaktifkan dan dinonaktifkan.
- [ ] Metadata repository dapat disinkronisasi.
- [ ] Registry index dapat divalidasi.
- [ ] Extension dapat dicari berdasarkan ID dan nama.
- [ ] Versi extension dapat ditampilkan.
- [ ] Package dapat diunduh.
- [ ] Package checksum dapat diverifikasi.
- [ ] Signature verification dapat dilakukan.
- [ ] Package dapat diinstal secara offline.
- [ ] Version conflict dapat dideteksi.
- [ ] Dependency dapat di-resolve.
- [ ] Update dapat dilakukan secara transactional.
- [ ] Rollback tersedia.
- [ ] Revocation dapat diproses.
- [ ] Private repository dapat menggunakan authentication.
- [ ] Repository events tersedia.
- [ ] CLI dapat mengelola repository dan package.

# 24. Consequences

## Positive

- Tidak bergantung pada satu penyedia extension.
- Developer dapat membuat repository independen.
- Distribusi extension lebih fleksibel.
- Mendukung instalasi offline.
- Memudahkan pengelolaan versi dan update.
- Trust policy dapat diterapkan secara konsisten.

## Trade-offs

- Multiple repository meningkatkan kompleksitas resolusi versi.
- Metadata synchronization membutuhkan cache dan validasi.
- Package signing membutuhkan pengelolaan key.
- Dependency resolution menambah kompleksitas package manager.
- Sistem revocation membutuhkan mekanisme distribusi metadata yang dapat dipercaya.

# 25. Next Architecture Decisions

| ADR | Subject | Priority |
|---|---|---|
| ADR-009 | Authentication and Cookie Architecture | High |
| ADR-010 | Cache and Storage Architecture | High |
| ADR-011 | Runtime Dependency Resolution | Medium |
| ADR-012 | Logging and Monitoring | Medium |
| ADR-013 | Build and Release Pipeline | Medium |
| ADR-014 | Compatibility Testing Framework | High |

**Recommended next step:** ADR-009 — Authentication and Cookie Architecture.

ADR berikutnya akan merancang sistem authentication yang independen dari runtime, termasuk cookie jar, OAuth2, token management, credential vault, session isolation, dan integrasi authentication dengan HTTP Host API.