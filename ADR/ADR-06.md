# Universal Extension Engine (UEE)
## ADR-006 — Extension API Specification

**Document Version:** 1.0.0  
**Status:** Proposed  
**Architecture:** Rust Core, Multi-Runtime  
**Scope:** Extension Contract, Data Models, Host API, Versioning

---

# 1. Purpose

ADR-006 menetapkan standar komunikasi antara Universal Extension Engine (UEE) dengan extension yang dijalankan di dalamnya.

Spesifikasi ini bertujuan untuk:

- Menyediakan kontrak API yang konsisten lintas runtime.
- Memisahkan implementasi extension dari detail internal engine.
- Menstandarkan metadata, media, chapter, content, dan authentication.
- Mendukung berbagai jenis sumber konten.
- Memungkinkan satu extension menyediakan lebih dari satu source.
- Mempermudah implementasi SDK untuk JavaScript, Kotlin, Swift, Dart, dan bahasa lainnya.
- Memungkinkan penambahan runtime tanpa mengubah kontrak utama.

Prinsip utama: **extension tidak boleh bergantung pada implementasi internal Rust Core.**

# 2. Architectural Decision

UEE menggunakan pendekatan dua lapisan API.

## 2.1 Extension API

Extension API merupakan kontrak yang diimplementasikan oleh developer extension.

Contoh:

- `getMetadata()`
- `search()`
- `getPopular()`
- `getLatest()`
- `getDetails()`
- `getChapters()`
- `getContent()`

API ini berorientasi pada domain sumber konten, bukan pada runtime tertentu.

## 2.2 Host API

Host API merupakan layanan yang diberikan UEE kepada extension.

Contoh:

- HTTP client
- Cookie management
- Authentication
- Local storage
- Logging
- Permission checking
- Cancellation
- Progress reporting
- Configuration

Extension tidak diperbolehkan mengakses sistem operasi secara langsung kecuali melalui capability yang diberikan.

## 2.3 Communication Model

```text
Application
    |
    v
UEE SDK / Binding
    |
    v
Rust Core
    |
    +---- Extension Manager
    |
    +---- API Dispatcher
    |
    +---- Permission Manager
    |
    +---- Runtime Manager
    |        |
    |        +---- JavaScript Runtime
    |        +---- JVM Runtime
    |        +---- WASM Runtime
    |
    +---- Host Services
             |
             +---- HTTP
             +---- Cookies
             +---- Storage
             +---- Authentication
             +---- Logging
    |
    v
Extension API Implementation
```

# 3. Extension Identity

## 3.1 Extension ID

Setiap extension wajib mempunyai identifier unik.

Format yang direkomendasikan:

`com.publisher.extension-name`

Contoh:

- `com.example.manga-source`
- `org.community.anime-source`
- `dev.provider.novel-source`

Extension ID bersifat permanen dan tidak boleh berubah hanya karena perubahan nama atau versi.

## 3.2 Source ID

Satu extension dapat menyediakan beberapa source.

Contoh:

```text
Extension: com.example.content-provider

Sources:
  - example-manga
  - example-comics
  - example-novel
```

Setiap source harus mempunyai ID unik dalam ruang lingkup engine.

Source ID tidak harus sama dengan Extension ID.

## 3.3 Source Instance

Source instance merupakan konfigurasi aktif dari sebuah source.

Satu source dapat memiliki beberapa instance apabila extension mendukung konfigurasi multi-account atau multi-profile.

Engine harus membedakan:

- Extension identity
- Source identity
- Source instance identity

# 4. Extension Manifest

Setiap extension wajib menyediakan manifest.

Contoh:

```json
{
  "id": "com.example.manga-source",
  "name": "Example Manga",
  "version": "1.0.0",
  "apiVersion": "1.0",
  "runtime": "javascript",
  "entrypoint": "runtime/index.js",
  "description": "Example manga source",
  "authors": [
    {
      "name": "Example Developer"
    }
  ],
  "capabilities": [
    "network.http",
    "storage.local",
    "media.search",
    "media.details",
    "media.chapters",
    "media.content"
  ],
  "permissions": [
    "network.http",
    "storage.local"
  ]
}
```

## 4.1 Manifest Requirements

| Field | Required | Description |
|---|---|---|
| id | Yes | Unique extension identifier |
| name | Yes | Display name |
| version | Yes | Extension version |
| apiVersion | Yes | Supported Extension API version |
| runtime | Yes | Required runtime |
| entrypoint | Yes | Main entrypoint |
| description | No | Extension description |
| authors | No | Developer information |
| capabilities | Yes | Declared functionality |
| permissions | Yes | Requested permissions |

Manifest validation dilakukan sebelum extension dijalankan.

# 5. Core Data Models

Seluruh runtime harus menggunakan model data yang ekuivalen.

Representasi internal menggunakan Rust types, sedangkan SDK dapat menggunakan TypeScript interfaces, Kotlin data classes, Swift structs, atau Dart classes.

## 5.1 SourceMetadata

Menyimpan informasi source.

```typescript
interface SourceMetadata {
  id: string;
  name: string;
  version?: string;
  description?: string;
  baseUrl?: string;
  language?: string;
  icon?: string;

  mediaTypes: MediaType[];

  capabilities: SourceCapabilities;

  status?: "active" | "maintenance" | "deprecated";
}
```

## 5.2 MediaType

```typescript
type MediaType =
  | "manga"
  | "manhwa"
  | "manhua"
  | "comic"
  | "novel"
  | "anime"
  | "movie"
  | "tv"
  | "video"
  | "audio"
  | "other";
```

MediaType digunakan untuk klasifikasi konten. Engine tidak boleh mengasumsikan bahwa seluruh source hanya menyediakan manga atau anime.

## 5.3 Media

Representasi dasar sebuah konten.

```typescript
interface Media {
  id: string;
  sourceId: string;

  title: string;
  alternativeTitles?: string[];

  cover?: string;
  description?: string;

  mediaType: MediaType;

  url?: string;

  status?: string;
  genres?: string[];
  authors?: string[];

  metadata?: Record<string, unknown>;
}
```

`id` harus stabil dalam konteks source. Engine tidak boleh menganggap ID dari dua source berbeda sebagai identitas konten yang sama.

## 5.4 MediaDetail

Representasi detail konten.

```typescript
interface MediaDetail extends Media {
  chapters?: ChapterSummary[];

  alternativeTitles?: string[];

  releaseYear?: number;
  rating?: number;

  artists?: string[];
  publishers?: string[];

  tags?: string[];

  metadata?: Record<string, unknown>;
}
```

Data detail dapat diperluas tanpa harus mengubah struktur inti.

## 5.5 Chapter

```typescript
interface Chapter {
  id: string;
  mediaId: string;
  sourceId: string;

  title: string;
  number?: number;

  volume?: number;
  language?: string;

  url?: string;
  publishedAt?: string;

  scanlator?: string;

  metadata?: Record<string, unknown>;
}
```

Chapter tidak dibatasi hanya untuk manga. Model ini dapat digunakan untuk episode, bagian novel, atau unit konten lain yang memiliki urutan.

Untuk media yang tidak menggunakan chapter, extension dapat mengembalikan daftar kosong.

## 5.6 Content

Content merupakan hasil utama dari proses pengambilan isi chapter, episode, atau unit konten lainnya.

```typescript
type Content =
  | PageContent
  | VideoContent
  | TextContent
  | HtmlContent
  | AudioContent;
```

### PageContent

```typescript
interface PageContent {
  type: "pages";
  pages: ContentPage[];
}

interface ContentPage {
  index: number;
  url: string;

  headers?: Record<string, string>;
  metadata?: Record<string, unknown>;
}
```

Digunakan untuk manga, komik, dan format berbasis halaman.

### VideoContent

```typescript
interface VideoContent {
  type: "video";

  streams: VideoStream[];
  subtitles?: Subtitle[];
}

interface VideoStream {
  id: string;

  url: string;
  quality?: string;

  format?: string;
  mimeType?: string;

  headers?: Record<string, string>;
  isDefault?: boolean;
}

interface Subtitle {
  language: string;
  url: string;

  format?: "srt" | "vtt" | "ass" | "other";
  label?: string;
}
```

Engine hanya menormalisasi informasi stream. Proses decoding dan playback merupakan tanggung jawab aplikasi pemakai.

### TextContent

```typescript
interface TextContent {
  type: "text";
  text: string;
  format?: "plain" | "markdown";
}
```

### HtmlContent

```typescript
interface HtmlContent {
  type: "html";
  html: string;
  baseUrl?: string;
}
```

HTML dari extension harus dianggap sebagai konten tidak tepercaya. Aplikasi pemakai bertanggung jawab atas sanitasi dan kebijakan rendering.

### AudioContent

```typescript
interface AudioContent {
  type: "audio";
  tracks: AudioTrack[];
}

interface AudioTrack {
  id: string;
  url: string;

  title?: string;
  language?: string;
  format?: string;

  headers?: Record<string, string>;
}
```

# 6. Filter System

Source dapat menyediakan filter pencarian secara dinamis.

```typescript
type Filter =
  | SelectFilter
  | TextFilter
  | ToggleFilter
  | RangeFilter;

interface SelectFilter {
  type: "select";
  id: string;
  label: string;

  options: {
    label: string;
    value: string;
  }[];

  multiple?: boolean;
}

interface TextFilter {
  type: "text";
  id: string;
  label: string;
}

interface ToggleFilter {
  type: "toggle";
  id: string;
  label: string;
}

interface RangeFilter {
  type: "range";
  id: string;
  label: string;

  min: number;
  max: number;
  step?: number;
}
```

Filter harus memiliki ID stabil agar aplikasi dapat menyimpan preferensi pengguna.

# 7. Extension Interface

Ini merupakan kontrak utama yang harus diimplementasikan oleh extension.

```typescript
interface ExtensionSource {
  getMetadata(): Promise<SourceMetadata>;

  getPopular(
    page: number,
    context?: RequestContext
  ): Promise<Media[]>;

  getLatest(
    page: number,
    context?: RequestContext
  ): Promise<Media[]>;

  search(
    query: string,
    page: number,
    filters?: FilterValue[],
    context?: RequestContext
  ): Promise<Media[]>;

  getDetails(
    mediaId: string,
    context?: RequestContext
  ): Promise<MediaDetail>;

  getChapters(
    mediaId: string,
    context?: RequestContext
  ): Promise<Chapter[]>;

  getContent(
    chapterId: string,
    context?: RequestContext
  ): Promise<Content>;
}
```

## 7.1 Optional Methods

Beberapa source tidak mendukung semua fitur. Oleh karena itu, API dapat menyediakan method opsional.

```typescript
interface OptionalSourceFeatures {
  getFilters?(): Promise<Filter[]>;

  getLatestUpdates?(
    page: number
  ): Promise<Media[]>;

  getRecommendations?(
    mediaId: string
  ): Promise<Media[]>;

  getRelated?(
    mediaId: string
  ): Promise<Media[]>;

  getPopularTags?(): Promise<string[]>;

  checkAvailability?(): Promise<AvailabilityResult>;
}
```

Engine harus membedakan fitur yang tidak didukung dengan kegagalan eksekusi.

# 8. Pagination Convention

UEE menggunakan pagination berbasis halaman sebagai kontrak dasar.

Ketentuan:

- Halaman pertama menggunakan indeks `1`.
- Halaman berikutnya menggunakan indeks `2`, dan seterusnya.
- Halaman tidak tersedia harus menghasilkan array kosong.
- Extension tidak boleh mengembalikan halaman yang sama secara berulang tanpa alasan.
- Jika source menggunakan cursor, extension wajib mengelola konversinya sendiri.

Untuk kebutuhan lanjutan, engine dapat menambahkan cursor pagination sebagai API versi berikutnya.

# 9. Request Context

Setiap pemanggilan method dapat menerima konteks eksekusi.

```typescript
interface RequestContext {
  requestId: string;

  signal?: AbortSignal;

  locale?: string;
  timezone?: string;

  configuration?: Record<string, unknown>;
}
```

Context digunakan untuk:

- Cancellation.
- Identifikasi request.
- Konfigurasi source.
- Locale dan timezone.
- Korelasi log dan event.

Extension tidak boleh mengubah context yang dikelola engine.

# 10. Host API

Host API disediakan oleh UEE kepada extension.

SDK harus menyediakan antarmuka yang konsisten tanpa mengekspos detail implementasi Rust.

## 10.1 HTTP Client

```typescript
interface HttpClient {
  request(
    request: HttpRequest
  ): Promise<HttpResponse>;

  get(
    url: string,
    options?: HttpRequestOptions
  ): Promise<HttpResponse>;

  post(
    url: string,
    body?: unknown,
    options?: HttpRequestOptions
  ): Promise<HttpResponse>;
}
```

Model request:

```typescript
interface HttpRequest {
  url: string;

  method: string;

  headers?: Record<string, string>;

  body?: string | Uint8Array;

  responseType?: "text" | "json" | "binary";
}

interface HttpResponse {
  status: number;

  headers: Record<string, string>;

  body: string | Uint8Array;
}
```

Ketentuan:

- Semua request melewati permission manager.
- Redirect harus mengikuti kebijakan keamanan engine.
- Ukuran response harus dibatasi.
- Timeout dapat dikonfigurasi.
- Header sensitif tidak boleh masuk log secara otomatis.
- Cookie harus mengikuti cookie jar yang sesuai dengan source instance.

## 10.2 Cookie Manager

```typescript
interface CookieManager {
  getCookies(url: string): Promise<Cookie[]>;

  setCookies(
    url: string,
    cookies: Cookie[]
  ): Promise<void>;

  clearCookies(): Promise<void>;
}
```

Cookie harus terisolasi berdasarkan source instance secara default.

Dukungan ekspor dan impor cookie dapat ditambahkan sebagai fitur opsional dengan kontrol permission yang jelas.

## 10.3 Storage API

```typescript
interface Storage {
  get<T>(key: string): Promise<T | null>;

  set<T>(
    key: string,
    value: T
  ): Promise<void>;

  remove(key: string): Promise<void>;

  clear(): Promise<void>;

  keys(): Promise<string[]>;
}
```

Storage bersifat terisolasi per extension dan source instance.

Extension tidak dapat membaca storage extension lain tanpa mekanisme sharing eksplisit.

## 10.4 Logger

```typescript
interface Logger {
  debug(message: string, data?: unknown): void;
  info(message: string, data?: unknown): void;
  warn(message: string, data?: unknown): void;
  error(message: string, data?: unknown): void;
}
```

Engine dapat menghubungkan logger dengan tracing dan sistem observability internal.

## 10.5 Configuration

```typescript
interface ConfigurationField {
  id: string;
  label: string;

  type:
    | "string"
    | "number"
    | "boolean"
    | "select"
    | "password";

  defaultValue?: unknown;

  options?: {
    label: string;
    value: string;
  }[];
}

interface ConfigurationProvider {
  getConfigurationSchema():
    Promise<ConfigurationField[]>;

  getConfiguration():
    Promise<Record<string, unknown>>;

  updateConfiguration(
    values: Record<string, unknown>
  ): Promise<void>;
}
```

UI konfigurasi merupakan tanggung jawab aplikasi pemakai, bukan extension engine.

Nilai bertipe password harus disimpan secara aman dan tidak boleh ditampilkan dalam log.

# 11. Authentication

Authentication harus menjadi mekanisme standar yang dapat digunakan lintas runtime.

```typescript
type AuthenticationMethod =
  | "none"
  | "username_password"
  | "cookie"
  | "token"
  | "oauth2"
  | "custom";

interface AuthenticationState {
  authenticated: boolean;

  method: AuthenticationMethod;

  accountId?: string;
  expiresAt?: string;
}
```

Extension dapat mendeklarasikan kebutuhan authentication melalui metadata.

```typescript
interface AuthenticationProvider {
  getAuthenticationState():
    Promise<AuthenticationState>;

  authenticate(
    credentials: Record<string, unknown>
  ): Promise<AuthenticationState>;

  logout(): Promise<void>;
}
```

Ketentuan:

- Credential tidak boleh disimpan sebagai plaintext.
- Token dan password tidak boleh diekspos melalui log.
- OAuth redirect dan callback dikelola oleh host application.
- Authentication state harus terisolasi per source instance.
- Extension tidak boleh mengakses credential milik extension lain.

# 12. Source Capabilities

Capabilities mendeskripsikan fitur yang benar-benar didukung oleh source.

```typescript
interface SourceCapabilities {
  search: boolean;
  popular: boolean;
  latest: boolean;

  details: boolean;
  chapters: boolean;
  content: boolean;

  filters?: boolean;
  authentication?: boolean;

  recommendations?: boolean;
  related?: boolean;

  download?: boolean;
}
```

Engine harus menggunakan capabilities untuk menentukan method mana yang dapat dipanggil.

Capabilities tidak menggantikan permission. Capabilities mendeskripsikan kemampuan source, sedangkan permission menentukan akses yang diberikan engine.

# 13. Error Handling

Semua error harus menggunakan struktur yang konsisten.

```typescript
interface ExtensionError {
  code: string;

  message: string;

  category:
    | "network"
    | "authentication"
    | "permission"
    | "not_found"
    | "parsing"
    | "runtime"
    | "timeout"
    | "cancelled"
    | "unsupported"
    | "unknown";

  retryable: boolean;

  details?: Record<string, unknown>;
}
```

Contoh error code:

| Code | Meaning |
|---|---|
| NETWORK_ERROR | Request gagal |
| AUTH_REQUIRED | Authentication dibutuhkan |
| ACCESS_DENIED | Permission ditolak |
| CONTENT_NOT_FOUND | Konten tidak ditemukan |
| PARSE_ERROR | Gagal memproses response |
| TIMEOUT | Eksekusi melewati batas waktu |
| CANCELLED | Request dibatalkan |
| UNSUPPORTED | Fitur tidak didukung |
| RUNTIME_ERROR | Kesalahan runtime |

Error dari extension harus ditangkap oleh runtime adapter dan dinormalisasi sebelum dikembalikan ke aplikasi.

# 14. Events and Progress

UEE harus mendukung event untuk operasi yang membutuhkan waktu lama.

```typescript
type ExtensionEvent =
  | {
      type: "progress";
      requestId: string;
      current: number;
      total?: number;
      message?: string;
    }
  | {
      type: "status";
      requestId: string;
      status: string;
    }
  | {
      type: "warning";
      requestId: string;
      message: string;
    };
```

Event dapat digunakan untuk:

- Progress pengambilan konten.
- Proses autentikasi.
- Operasi download.
- Status eksekusi.
- Peringatan dari extension.

Event harus memiliki request ID agar aplikasi dapat menghubungkan event dengan operasi yang benar.

# 15. Cancellation

Setiap request yang berjalan harus mendukung cancellation jika runtime memungkinkan.

Ketentuan:

1. Aplikasi mengirim cancellation request.
2. Engine meneruskan cancellation ke runtime adapter.
3. Runtime adapter memberi sinyal pembatalan kepada extension.
4. Operasi HTTP dan pekerjaan yang mendukung cancellation dihentikan.
5. Engine membersihkan resource yang digunakan.
6. Hasil operasi ditandai sebagai `CANCELLED`.

Engine tetap harus menerapkan timeout sebagai perlindungan tambahan ketika extension tidak merespons cancellation.

# 16. Runtime Adapter Contract

Setiap runtime wajib menyediakan adapter yang menerjemahkan Extension API ke implementasi runtime.

Kontrak konseptual internal:

```rust
trait RuntimeAdapter {
    async fn load(
        &self,
        extension_id: &str
    ) -> Result<(), RuntimeError>;

    async fn initialize(
        &self,
        extension_id: &str
    ) -> Result<(), RuntimeError>;

    async fn invoke(
        &self,
        extension_id: &str,
        method: &str,
        params: serde_json::Value
    ) -> Result<serde_json::Value, RuntimeError>;

    async fn unload(
        &self,
        extension_id: &str
    ) -> Result<(), RuntimeError>;
}
```

Implementasi aktual dapat menggunakan typed internal interfaces dan tidak wajib menggunakan JSON untuk seluruh komunikasi internal.

JSON merupakan representasi interoperabilitas, bukan kewajiban sebagai format internal Rust Core.

# 17. API Versioning

UEE menggunakan semantic compatibility untuk Extension API.

Contoh:

- `1.0`: versi awal.
- `1.1`: penambahan method opsional atau field opsional.
- `2.0`: perubahan yang tidak kompatibel.

Aturan:

- Penambahan field opsional tidak boleh merusak extension lama.
- Method baru sebaiknya bersifat opsional.
- Perubahan tipe field wajib dianggap sebagai perubahan kompatibilitas.
- Penghapusan method hanya boleh dilakukan melalui major version.
- Engine harus memvalidasi `apiVersion` sebelum menjalankan extension.

Engine juga harus memiliki compatibility matrix untuk setiap runtime.

# 18. Compatibility Requirements

Setiap runtime harus memenuhi kontrak yang sama.

| Feature | JavaScript | JVM | WASM |
|---|---|---|---|
| Source API | Required | Required | Required |
| HTTP Host API | Required | Required | Required |
| Storage | Required | Required | Required |
| Cookie Manager | Required | Required | Required |
| Logging | Required | Required | Required |
| Cancellation | Required | Required | Required |
| Progress Events | Required | Required | Required |
| Permission Enforcement | Required | Required | Required |

Implementasi host API boleh berbeda secara teknis, tetapi hasil dan perilaku yang terlihat oleh extension harus konsisten.

# 19. Security Requirements

- Setiap extension memiliki execution context sendiri.
- Semua akses jaringan melewati host HTTP API.
- Storage terisolasi.
- Cookie terisolasi.
- Permission diverifikasi pada setiap operasi yang dilindungi.
- Extension tidak boleh mengakses credential extension lain.
- Input dan output harus divalidasi.
- Response HTTP harus dibatasi ukuran dan waktunya.
- Error tidak boleh membocorkan secret.
- Runtime harus memiliki batas resource.
- Extension yang tidak tepercaya harus dijalankan dengan isolasi sesuai tingkat risiko runtime.

QuickJS dan WASM tidak boleh otomatis dianggap sebagai sandbox tingkat OS. Pembatasan host API, resource limit, dan isolasi proses tetap harus dipertimbangkan.

# 20. Acceptance Criteria

ADR-006 dapat dianggap siap diimplementasikan ketika:

- [ ] Extension dapat mendeklarasikan metadata dan capabilities.
- [ ] Extension dapat menyediakan satu atau beberapa source.
- [ ] Source API memiliki kontrak yang konsisten.
- [ ] Media dan Content dapat direpresentasikan secara lintas runtime.
- [ ] Pagination memiliki perilaku yang terdokumentasi.
- [ ] HTTP API tersedia melalui host.
- [ ] Cookie dan storage memiliki isolasi.
- [ ] Authentication memiliki kontrak standar.
- [ ] Error dinormalisasi.
- [ ] Cancellation dan progress event tersedia.
- [ ] API versioning dapat divalidasi.
- [ ] SDK JavaScript dapat mengimplementasikan seluruh kontrak.
- [ ] Minimal satu runtime tambahan dapat mengimplementasikan kontrak yang sama.

# 21. Consequences

## Positive

- API tidak terikat pada satu bahasa pemrograman.
- Extension dapat digunakan di berbagai aplikasi.
- Runtime baru dapat ditambahkan tanpa mendesain ulang model data.
- Aplikasi pemakai tidak perlu memahami implementasi extension.
- Pengembangan SDK menjadi lebih terarah.

## Trade-offs

- Dibutuhkan proses normalisasi data.
- Extension lama membutuhkan compatibility adapter.
- API harus dirancang dengan hati-hati agar tidak terlalu spesifik terhadap manga atau anime.
- Perbedaan kemampuan runtime harus ditangani melalui compatibility matrix.

# 22. Next Architecture Decisions

Setelah ADR-006, keputusan arsitektur berikutnya adalah:

| ADR | Subject | Priority |
|---|---|---|
| ADR-007 | Permission and Security Model | Critical |
| ADR-008 | Repository and Registry System | High |
| ADR-009 | Authentication and Cookie Architecture | High |
| ADR-010 | Cache and Storage Architecture | High |
| ADR-011 | Runtime Dependency Resolution | Medium |
| ADR-012 | Logging and Monitoring | Medium |
| ADR-013 | Build and Release Pipeline | Medium |
| ADR-014 | Compatibility Testing Framework | High |

**Next step:** ADR-007 — Permission and Security Model. Ini harus diselesaikan sebelum extension mulai dijalankan secara bebas, terutama karena engine akan menerima extension dari berbagai sumber dan runtime.