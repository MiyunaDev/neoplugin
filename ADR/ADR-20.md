# ADR-020 — Internationalization, Localization and Content Normalization Architecture

**Project:** Universal Extension Engine (UEE)  
**Version:** 1.0.0  
**Status:** Proposed  
**Decision Area:** Internationalization, Localization and Content Data Standards

---

## 1. Context and Problem Statement

Universal Extension Engine (UEE) dirancang untuk menjalankan extension dari berbagai ekosistem, negara, bahasa, dan platform.

Setiap source dapat memiliki karakteristik regional yang berbeda:

- Bahasa metadata yang berbeda.
- Format tanggal dan waktu yang berbeda.
- Format penomoran yang berbeda.
- Sistem penulisan berbeda.
- Encoding dan normalisasi karakter berbeda.
- Format judul alternatif.
- Metadata multilingual.
- Perbedaan zona waktu.
- Perbedaan istilah dan klasifikasi konten.

Host application juga dapat memiliki preferensi bahasa sendiri yang tidak selalu sama dengan bahasa konten.

Tanpa standar internasionalisasi, setiap extension berpotensi membuat implementasi localization dan normalisasi sendiri. Hal ini dapat menyebabkan ketidakkonsistenan data, kesulitan pencarian, dan masalah interoperabilitas.

UEE membutuhkan sistem yang membedakan:

1. Internationalization (i18n).
2. Localization (l10n).
3. Language Preference.
4. Source Language.
5. Content Language.
6. Metadata Normalization.
7. Regional Formatting.
8. Text Encoding and Unicode Normalization.

## 2. Decision

UEE akan menggunakan **Centralized Internationalization and Localization Architecture** yang dikelola Rust Core dengan adapter sesuai platform.

Standar utama:

| Area | Standard |
|---|---|
| Language identification | BCP 47 |
| Language registry | IANA Language Subtag Registry |
| Unicode encoding | UTF-8 |
| Unicode normalization | Unicode NFC by default |
| Locale formatting | CLDR-compatible |
| Timezone | IANA Time Zone Database |
| Date/time representation | RFC 3339 / ISO 8601 |
| API serialization | JSON |
| Text interchange | Unicode |
| Message formatting | ICU MessageFormat-compatible approach |

Core menyediakan mekanisme standar untuk locale resolution, language negotiation, date/time handling, Unicode normalization, dan content metadata representation.

Extension tetap bertanggung jawab mengidentifikasi informasi bahasa dari source yang diaksesnya.

Core tidak boleh mengubah data asli source hanya karena preferensi bahasa host berbeda.

## 3. Architectural Components

Komponen utama:

| Component | Responsibility |
|---|---|
| I18n Manager | Mengelola konteks internasionalisasi |
| Locale Registry | Mengelola locale dan language tags |
| Locale Resolver | Menentukan locale efektif |
| Language Preference Manager | Mengelola preferensi bahasa |
| Translation Manager | Mengelola pesan terjemahan engine |
| Formatting Service | Format angka, tanggal, mata uang, dan unit |
| Timezone Manager | Konversi dan validasi timezone |
| Unicode Processor | Normalisasi dan validasi teks |
| Content Language Resolver | Menentukan informasi bahasa konten |
| Metadata Normalizer | Normalisasi struktur metadata |
| Platform I18n Adapter | Integrasi dengan platform host |

### 3.1 Architecture Overview

```text
                 Host Application
                        |
                        v
                  I18n Host API
                        |
                        v
                   I18n Manager
                        |
       +----------------+----------------+
       |                |                |
       v                v                v
 Locale Registry   Formatting       Translation
                   Service           Manager
       |                |                |
       +----------------+----------------+
                        |
                        v
                  Locale Resolver
                        |
                        v
              Language Preference
                        |
                        v
                 Configuration
                    ADR-019

        Extension Runtime
               |
               v
       Content Language Data
               |
               v
       Metadata Normalizer
               |
               v
       Normalized Content Model
```

## 4. Language and Locale Standards

UEE menggunakan BCP 47 language tags untuk merepresentasikan bahasa dan variasi regional.

Contoh:

| Language Tag | Meaning |
|---|---|
| `en` | English |
| `en-US` | English (United States) |
| `en-GB` | English (United Kingdom) |
| `id` | Indonesian |
| `id-ID` | Indonesian (Indonesia) |
| `ja` | Japanese |
| `ja-JP` | Japanese (Japan) |
| `zh-Hans` | Simplified Chinese |
| `zh-Hant` | Traditional Chinese |
| `zh-Hant-TW` | Traditional Chinese (Taiwan) |
| `pt-BR` | Portuguese (Brazil) |

Language tags harus divalidasi dan dinormalisasi berdasarkan aturan BCP 47.

UEE tidak boleh menganggap seluruh kode bahasa hanya terdiri dari dua karakter.

### 4.1 Language Tag Representation

```typescript
type LanguageTag = string;

interface LanguageInfo {
  tag: LanguageTag;

  language?: string;
  script?: string;
  region?: string;

  displayName?: string;
}
```

`displayName` merupakan label presentasi, bukan identifier bahasa.

### 4.2 Unknown Language

UEE harus mendukung kondisi bahasa yang tidak diketahui.

Nilai seperti `und` dapat digunakan untuk unspecified language sesuai konteks.

Jangan mengasumsikan bahasa konten berdasarkan lokasi server atau domain source.

## 5. Language Context Separation

UEE harus membedakan bahasa berdasarkan konteks penggunaannya.

### 5.1 UI Language

Bahasa antarmuka host application.

Contoh:

- Bahasa menu.
- Pesan error.
- Label pengaturan.
- Notifikasi.
- Informasi sistem.

UI Language dimiliki Host Application, bukan extension.

### 5.2 Preferred Language

Bahasa yang diinginkan pengguna ketika mengakses konten.

Contoh:

- Bahasa metadata.
- Bahasa subtitle.
- Bahasa terjemahan.
- Bahasa teks konten.

Preferred Language dapat memiliki beberapa nilai dengan urutan prioritas.

### 5.3 Source Language

Bahasa yang digunakan oleh website atau layanan sumber.

Contoh:

- Website Jepang.
- Website Indonesia.
- Website berbahasa Inggris.

Source Language tidak otomatis menentukan bahasa semua konten yang disediakan source tersebut.

### 5.4 Content Language

Bahasa aktual suatu konten.

Satu judul dapat memiliki beberapa versi bahasa.

Contoh:

- Manga original berbahasa Jepang.
- Terjemahan bahasa Inggris.
- Terjemahan bahasa Indonesia.

### 5.5 Metadata Language

Bahasa yang digunakan dalam informasi metadata.

Metadata dapat memiliki bahasa berbeda dari bahasa kontennya.

Contoh:

- Judul original dalam bahasa Jepang.
- Sinopsis dalam bahasa Inggris.
- Genre dalam bahasa Indonesia.

Kelima konteks ini harus direpresentasikan secara terpisah.

## 6. Locale Resolution

Locale Resolver menentukan locale efektif berdasarkan configuration hierarchy ADR-019.

Urutan prioritas untuk locale presentation:

1. Session override.
2. Account preference.
3. Host application preference.
4. Engine default.
5. Platform locale.
6. Fallback locale.

Untuk content language negotiation, gunakan urutan preferensi bahasa konten yang ditetapkan pengguna dan kebijakan source.

Jangan mencampurkan kedua proses tersebut.

### 6.1 Locale Resolution Example

```json
{
  "uiLocale": "id-ID",
  "preferredLanguages": [
    "id",
    "en",
    "ja"
  ],
  "timezone": "Asia/Jakarta",
  "numberingSystem": "latn",
  "calendar": "gregory"
}
```

### 6.2 Locale Fallback

Jika locale yang diminta tidak tersedia, resolver dapat menggunakan fallback bertahap.

Contoh:

```text
zh-Hant-TW
     |
     v
zh-Hant
     |
     v
zh
     |
     v
en
```

Fallback tidak boleh dilakukan dengan mengganti identitas bahasa asli suatu konten.

## 7. Internationalization API

Host API menyediakan layanan i18n yang dapat digunakan extension dan host application sesuai permission.

### 7.1 Locale API

```typescript
interface I18nAPI {
  getLocale(): Promise<LocaleInfo>;

  getPreferredLanguages(): Promise<LanguageTag[]>;

  resolveLocale(
    availableLocales: LanguageTag[]
  ): Promise<LanguageTag>;

  getTimezone(): Promise<string>;

  normalizeLanguageTag(
    tag: string
  ): Promise<LanguageTag>;
}
```

### 7.2 Formatting API

```typescript
interface FormattingAPI {
  formatNumber(
    value: number,
    options?: NumberFormatOptions
  ): string;

  formatDate(
    value: string | number | Date,
    options?: DateFormatOptions
  ): string;

  formatRelativeTime(
    value: number,
    unit: string
  ): string;

  formatCurrency(
    value: number,
    currency: string
  ): string;
}
```

### 7.3 Translation API

```typescript
interface TranslationAPI {
  translate(
    key: string,
    params?: Record<string, unknown>
  ): Promise<string>;

  hasTranslation(
    key: string
  ): Promise<boolean>;

  getAvailableLocales(): Promise<LanguageTag[]>;
}
```

Translation API terutama digunakan untuk pesan milik engine dan extension, bukan untuk menerjemahkan konten secara otomatis.

## 8. Translation Architecture

UEE menyediakan sistem localization resource untuk engine dan extension.

### 8.1 Resource Structure

Contoh struktur:

```text
locales/
├── en/
│   └── messages.json
├── id/
│   └── messages.json
├── ja/
│   └── messages.json
└── zh-Hans/
    └── messages.json
```

Contoh resource:

```json
{
  "extension.initialized": "Extension initialized",
  "extension.failed": "Extension initialization failed",
  "network.timeout": "The request timed out",
  "permission.denied": "Permission denied"
}
```

### 8.2 Translation Fallback

Urutan pencarian:

1. Exact locale.
2. Parent language locale.
3. Extension default locale.
4. Engine default locale.
5. Stable fallback message.

Translation yang tidak tersedia tidak boleh menyebabkan runtime gagal.

### 8.3 Message Formatting

Translation harus mendukung:

- Variable interpolation.
- Plural rules.
- Gender-sensitive messages jika diperlukan.
- Number formatting.
- Date formatting.
- Locale-aware formatting.

Contoh konseptual:

```text
{count, plural,
  =0 {No chapters}
  one {# chapter}
  other {# chapters}
}
```

Jangan membangun plural handling menggunakan pemeriksaan singular/plural sederhana karena aturan setiap bahasa berbeda.

## 9. Unicode and Text Processing

Seluruh text interchange UEE menggunakan UTF-8.

Core harus mampu menangani berbagai sistem penulisan, termasuk:

- Latin.
- Cyrillic.
- Arabic.
- Hebrew.
- Devanagari.
- Japanese.
- Chinese.
- Korean.
- Thai.
- Emoji dan supplementary Unicode characters.

### 9.1 Unicode Normalization

UEE menggunakan NFC sebagai normalisasi default untuk teks yang memang membutuhkan normalisasi.

Namun:

- Data original dari source harus tetap dapat dipertahankan.
- Normalisasi tidak boleh menghapus informasi karakter.
- Normalisasi tidak boleh mengubah identifier eksternal.
- Search normalization harus terpisah dari display normalization.
- Binary content tidak boleh diproses sebagai teks.

### 9.2 Search Normalization

Untuk kebutuhan pencarian, UEE dapat menyediakan normalized search representation.

Operasi opsional:

- Unicode normalization.
- Case folding.
- Whitespace normalization.
- Punctuation normalization.
- Diacritic-insensitive matching.
- Kana normalization.
- Script-specific normalization.

Setiap operasi harus diterapkan sesuai kebijakan bahasa.

Jangan menganggap semua bahasa dapat diproses dengan lowercase dan penghapusan diacritics.

### 9.3 Original and Normalized Text

Model teks harus dapat mempertahankan:

```typescript
interface NormalizedText {
  original: string;

  normalized?: string;

  language?: LanguageTag;
}
```

`normalized` merupakan representasi untuk pencarian atau pencocokan, bukan pengganti `original`.

## 10. Multilingual Content Model

Konten dapat memiliki beberapa judul, deskripsi, dan bahasa.

UEE harus menggunakan model multilingual yang mempertahankan hubungan antara nilai dan bahasa asalnya.

### 10.1 Localized Text

```typescript
interface LocalizedText {
  value: string;

  language?: LanguageTag;

  script?: string;

  region?: string;

  source?: string;

  isOriginal?: boolean;

  isPreferred?: boolean;
}
```

### 10.2 Multilingual Field

```typescript
interface MultilingualField {
  values: LocalizedText[];

  defaultValue?: string;
}
```

### 10.3 Media Title Example

```json
{
  "titles": [
    {
      "value": "葬送のフリーレン",
      "language": "ja",
      "isOriginal": true
    },
    {
      "value": "Frieren: Beyond Journey's End",
      "language": "en"
    },
    {
      "value": "Sousou no Frieren",
      "language": "ja-Latn"
    }
  ]
}
```

### 10.4 Title Types

UEE membedakan jenis judul:

- Original title.
- Official localized title.
- Alternative title.
- Romanized title.
- Short title.
- Native script title.

Jenis judul harus dinyatakan secara eksplisit agar host application dapat menentukan representasi yang ingin ditampilkan.

Romanized title tidak boleh dianggap sebagai original title.

## 11. Content Language Identification

Extension bertanggung jawab menyediakan informasi bahasa dari source apabila tersedia.

Jika informasi tidak tersedia, Core dapat menggunakan language identification service sebagai fallback.

### 11.1 Language Detection Model

```typescript
interface LanguageDetectionResult {
  language?: LanguageTag;

  confidence?: number;

  method:
    | "source_metadata"
    | "extension"
    | "host_detection"
    | "unknown";

  isEstimated: boolean;
}
```

### 11.2 Detection Priority

1. Explicit source metadata.
2. Explicit extension metadata.
3. Trusted external metadata.
4. Host language detection.
5. Unknown.

Language detection bersifat estimasi.

Jangan mengubah estimasi menjadi informasi bahasa yang pasti tanpa bukti.

### 11.3 Mixed Language Content

Satu konten dapat memiliki beberapa bahasa.

Contoh:

- Subtitle bilingual.
- Novel dengan beberapa bahasa.
- Manga dengan teks multibahasa.
- Metadata campuran.

UEE harus mengizinkan daftar bahasa, bukan hanya satu language field.

## 12. Date and Time Architecture

UEE harus membedakan timestamp, local date, local time, dan timezone.

### 12.1 Timestamp

Timestamp yang merepresentasikan waktu absolut disimpan dalam UTC.

Format interchange menggunakan RFC 3339.

Contoh:

```text
2026-11-28T08:00:00Z
```

### 12.2 Local Date and Time

Informasi seperti jadwal rilis yang ditentukan berdasarkan waktu lokal harus mempertahankan timezone.

Contoh:

```json
{
  "localDateTime": "2026-11-28T15:00:00",
  "timezone": "Asia/Jakarta"
}
```

Jangan mengubah local date menjadi UTC tanpa mengetahui timezone sumber.

### 12.3 Timezone

UEE menggunakan IANA Time Zone Database.

Contoh:

- `Asia/Jakarta`
- `Asia/Tokyo`
- `Europe/London`
- `America/New_York`

Timezone offset saja tidak selalu cukup karena aturan daylight saving dapat berubah.

### 12.4 Date Formatting

Formatting dilakukan berdasarkan locale efektif host.

Contoh tanggal yang sama:

| Locale | Display |
|---|---|
| `en-US` | Nov 28, 2026 |
| `en-GB` | 28 Nov 2026 |
| `id-ID` | 28 Nov 2026 |
| `ja-JP` | 2026年11月28日 |

Format tampilan tidak boleh menggantikan timestamp asli.

## 13. Number, Currency and Unit Formatting

Formatting Service harus mendukung:

- Decimal separators.
- Grouping separators.
- Numbering systems.
- Percentages.
- Currency.
- Measurement units.
- Compact numbers.

Contoh:

| Locale | Number |
|---|---|
| `en-US` | 1,234.56 |
| `id-ID` | 1.234,56 |
| `de-DE` | 1.234,56 |

Currency harus memiliki currency code yang eksplisit, misalnya `IDR`, `USD`, atau `JPY`.

Jangan menyimpan nilai mata uang hanya dalam bentuk string hasil formatting.

Representasi internal sebaiknya mempertahankan nilai numerik dan currency code secara terpisah.

## 14. Text Direction and Writing Systems

UEE harus mendukung konten Right-to-Left (RTL).

Contoh bahasa:

- Arabic.
- Hebrew.
- Persian.
- Urdu.

Metadata dapat menyertakan direction hint:

```typescript
interface TextDirectionInfo {
  direction: "ltr" | "rtl" | "auto";
}
```

Host application bertanggung jawab melakukan rendering sesuai kemampuan UI framework.

Core tidak boleh memaksakan layout direction pada host.

Untuk teks campuran, host harus menggunakan mekanisme bidirectional text rendering yang sesuai.

## 15. Content Normalization Architecture

Metadata Normalizer bertanggung jawab mengubah hasil extension menjadi model konten UEE yang konsisten.

Normalisasi tidak boleh menghilangkan informasi penting dari source.

### 15.1 Normalization Pipeline

```text
Extension Response
        |
        v
Schema Validation
        |
        v
Text Encoding Validation
        |
        v
Unicode Processing
        |
        v
Language Metadata Resolution
        |
        v
Content Type Mapping
        |
        v
Field Normalization
        |
        v
Original Data Preservation
        |
        v
Normalized Content Model
        |
        v
Host Application
```

### 15.2 Normalization Rules

- Original values harus dipertahankan.
- Normalized values harus dapat dibedakan.
- Missing metadata tidak boleh dibuat-buat.
- Unknown language harus didukung.
- External identifiers harus tetap dipertahankan.
- Date/time normalization harus mempertimbangkan timezone.
- Metadata dari sumber berbeda tidak boleh digabung tanpa provenance.
- Source-specific metadata dapat disimpan sebagai extension data.

### 15.3 Provenance

Setiap nilai metadata yang berasal dari source eksternal harus dapat ditelusuri asalnya apabila provenance tersedia.

Contoh:

```typescript
interface MetadataProvenance {
  extensionId?: string;

  sourceId?: string;

  sourceInstanceId?: string;

  externalId?: string;

  retrievedAt?: string;

  language?: LanguageTag;
}
```

Provenance memungkinkan host membedakan informasi dari beberapa source yang memiliki judul atau deskripsi berbeda.

## 16. Host and Extension API Integration

### 16.1 Host API

Host application dapat:

- Mengatur UI locale.
- Mengatur preferred languages.
- Mengatur timezone.
- Melakukan formatting.
- Memilih fallback locale.
- Mengakses daftar locale yang tersedia.

### 16.2 Extension API

Extension dapat:

- Membaca preferred content languages.
- Membaca source locale.
- Melaporkan content language.
- Melaporkan multilingual metadata.
- Menggunakan text normalization helper.
- Memformat pesan internal extension.

Extension tidak boleh mengubah UI locale host secara langsung.

### 16.3 Request Context Integration

RequestContext ADR-006 harus diperluas dengan informasi:

```typescript
interface I18nRequestContext {
  uiLocale?: LanguageTag;

  preferredLanguages: LanguageTag[];

  sourceLocale?: LanguageTag;

  timezone: string;

  numberingSystem?: string;

  calendar?: string;
}
```

RequestContext harus menggunakan snapshot agar satu request memiliki konteks locale yang konsisten.

## 17. Configuration Integration

ADR-019 menjadi sumber konfigurasi internasionalisasi.

Contoh:

```json
{
  "i18n": {
    "uiLocale": "id-ID",
    "preferredLanguages": [
      "id",
      "en",
      "ja"
    ],
    "timezone": "Asia/Jakarta",
    "calendar": "gregory",
    "numberingSystem": "latn",
    "fallbackLocale": "en"
  }
}
```

Scope yang didukung:

- Engine.
- Host Application.
- Extension.
- Source.
- Source Instance.
- Account.
- Session.

Configuration inheritance tetap mengikuti ADR-019.

Security-sensitive settings tidak dapat diubah melalui locale configuration.

## 18. Storage and Cache Integration

Data multilingual harus tersimpan tanpa kehilangan bahasa dan original values.

Storage menggunakan ADR-010.

Ketentuan:

- Original content disimpan terpisah dari localized presentation.
- Cache metadata mempertahankan language information.
- Cache key harus mempertimbangkan locale apabila response source memang bergantung pada locale.
- Translated metadata tidak boleh menimpa metadata original.
- Search indexes dapat memiliki normalized representation.
- Database harus menggunakan encoding yang mendukung Unicode.

Cache yang tidak mempertimbangkan language negotiation dapat menghasilkan metadata bahasa yang salah untuk pengguna lain.

## 19. Platform Adapter

| Platform | I18n Implementation |
|---|---|
| Windows | Rust Core + platform locale adapter |
| Linux | Rust Core + locale adapter |
| macOS | Rust Core + Foundation integration |
| Android | Kotlin locale and ICU integration |
| iOS | Swift Foundation integration |
| Node.js | Rust Core / ICU-compatible adapter |
| Electron | Node.js and renderer adapters |
| Flutter | Dart intl adapter |
| React Native | Native locale adapter |
| Cordova | JavaScript and native adapter |
| Browser | Intl API |

Platform adapter harus mempertahankan kontrak API yang sama.

Perbedaan versi ICU, CLDR, atau timezone database dapat menghasilkan perbedaan formatting. Karena itu, UEE harus mendokumentasikan versi data locale yang digunakan dan menghindari ketergantungan pada output formatting yang identik byte-for-byte di seluruh platform.

## 20. Error Model

Error dinormalisasi.

| Error Code | Description |
|---|---|
| I18N_INVALID_LANGUAGE_TAG | Language tag tidak valid |
| I18N_LOCALE_NOT_FOUND | Locale tidak tersedia |
| I18N_TRANSLATION_MISSING | Translation tidak tersedia |
| I18N_INVALID_TIMEZONE | Timezone tidak valid |
| I18N_FORMATTING_FAILED | Formatting gagal |
| I18N_UNICODE_INVALID | Text encoding tidak valid |
| I18N_UNSUPPORTED_SCRIPT | Script tidak didukung oleh adapter |
| I18N_NORMALIZATION_FAILED | Normalisasi teks gagal |
| I18N_CONTENT_LANGUAGE_UNKNOWN | Bahasa konten tidak diketahui |

Kondisi bahasa tidak diketahui bukan selalu fatal error. Sistem harus dapat melanjutkan pemrosesan dengan metadata bahasa yang belum teridentifikasi.

## 21. Observability

I18n Manager terintegrasi dengan ADR-012.

Metrics minimum:

- Locale resolution count.
- Locale fallback count.
- Translation lookup failures.
- Unsupported locale requests.
- Unicode normalization failures.
- Content language detection results.
- Metadata normalization failures.
- Timezone resolution failures.

Log tidak boleh mencatat seluruh isi konten hanya untuk mendiagnosis masalah localization.

## 22. Testing Strategy

### Unit Tests

- BCP 47 validation.
- Locale resolution.
- Language fallback.
- Plural formatting.
- Date formatting.
- Number formatting.
- Currency formatting.
- Timezone conversion.
- Unicode NFC.
- Text direction metadata.

### Integration Tests

- Host locale changes.
- Extension language negotiation.
- Multilingual metadata.
- Source-specific locale.
- Configuration inheritance.
- Content normalization.
- Translation resource loading.
- Cache locale isolation.

### Compatibility Tests

- Windows.
- Linux.
- macOS.
- Android.
- iOS.
- Browser.
- Node.js.
- Flutter.
- React Native.
- Electron.
- Cordova.

### Regression Tests

Gunakan golden test fixtures untuk:

- Japanese titles.
- Simplified and Traditional Chinese.
- Arabic RTL text.
- Indonesian date and number formatting.
- Mixed-language metadata.
- Emoji and supplementary Unicode characters.
- Combining characters.
- Timezone daylight-saving transitions.

## 23. Implementation Phases

### Phase 1 — Language Foundation

- BCP 47 support.
- UTF-8 handling.
- Locale Registry.
- Language Preference Manager.
- Locale Resolver.

### Phase 2 — Formatting Services

- Number formatting.
- Date/time formatting.
- Timezone handling.
- Currency formatting.
- Plural rules.

### Phase 3 — Translation System

- Translation resources.
- Fallback resolution.
- Message formatting.
- Extension localization support.

### Phase 4 — Content Normalization

- Multilingual metadata model.
- Unicode normalization.
- Language detection metadata.
- Metadata provenance.
- Search normalization.

### Phase 5 — Platform Integration

- Native locale adapters.
- Browser Intl adapter.
- Flutter integration.
- React Native integration.
- Host API conformance tests.

## 24. Acceptance Criteria

ADR-020 dinyatakan implemented apabila:

1. UEE mendukung BCP 47 language tags.
2. Bahasa UI, preferred language, source language, content language, dan metadata language dibedakan.
3. Locale resolution mengikuti configuration hierarchy ADR-019.
4. Host API menyediakan locale dan formatting services.
5. Translation mendukung plural rules dan fallback.
6. Text interchange menggunakan UTF-8.
7. Unicode normalization tidak menghilangkan original values.
8. Multilingual metadata dapat direpresentasikan.
9. Original title dan localized title dapat dibedakan.
10. Content language dapat memiliki nilai unknown atau estimated.
11. Timestamp dan local date/time dibedakan.
12. Timezone menggunakan IANA identifiers.
13. Number dan currency disimpan secara terstruktur.
14. RTL content dapat direpresentasikan.
15. Metadata normalization mempertahankan provenance.
16. Cache dapat membedakan response yang bergantung pada locale.
17. Seluruh platform adapter mengikuti kontrak I18n API.
18. Ketidaksesuaian locale tidak menyebabkan seluruh engine gagal.

## 25. Consequences

### Positive

- Konsistensi internasionalisasi lintas platform.
- Dukungan multilingual content.
- Metadata lebih mudah diintegrasikan.
- Search normalization lebih terstruktur.
- Formatting sesuai preferensi pengguna.
- Meminimalkan kehilangan informasi bahasa asli.
- Memudahkan pengembangan host application internasional.

### Negative

- Membutuhkan pengelolaan locale dan language registry.
- Formatting dapat berbeda antarversi platform.
- Multilingual metadata lebih kompleks daripada string sederhana.
- Language detection tidak selalu akurat.
- Unicode normalization membutuhkan kebijakan yang hati-hati.

### Trade-offs

UEE memilih centralized i18n services dengan platform adapters dibandingkan membiarkan setiap extension mengimplementasikan localization sendiri.

Core bertanggung jawab atas standar representasi dan formatting, sedangkan extension bertanggung jawab menyampaikan informasi bahasa dan metadata yang berasal dari source.

Data original selalu diprioritaskan untuk dipertahankan. Localization merupakan lapisan presentasi dan negosiasi bahasa, bukan proses yang mengubah identitas konten.

---

## 26. Next Decision

**ADR-021 — Unified Content Identity, Source Mapping and Cross-Source Deduplication Architecture**

Dokumen berikutnya akan menetapkan bagaimana UEE mengenali identitas konten yang sama dari berbagai extension dan source.

Fokus pembahasan:

- Internal Content ID.
- External Source ID.
- Cross-source content mapping.
- Alternative titles and identifiers.
- Edition and translation relationships.
- Content deduplication.
- Metadata conflict resolution.
- Source provenance.
- Canonical content records.
- Relationship graph untuk manga, novel, anime, movie, dan media lainnya.

Tujuannya adalah memungkinkan beberapa extension menyediakan konten yang sama tanpa menghasilkan entitas duplikat atau kehilangan identitas asli masing-masing source.