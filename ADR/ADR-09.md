# Universal Extension Engine (UEE)
## ADR-009 — Authentication and Cookie Architecture

**Document Version:** 1.0.0  
**Status:** Proposed  
**Architecture:** Rust Core, Multi-Runtime  
**Scope:** Authentication, Cookie Management, Token Storage, OAuth2, Session Isolation and HTTP Integration

---

# 1. Purpose

ADR-009 menetapkan arsitektur autentikasi dan manajemen session untuk seluruh extension di Universal Extension Engine.

Tujuannya:

- Menyediakan sistem autentikasi lintas runtime.
- Mendukung cookie-based authentication.
- Mendukung username/password authentication.
- Mendukung bearer token dan API key.
- Mendukung OAuth2.
- Menyediakan secure credential storage.
- Mengisolasi session antar-extension dan source instance.
- Mengintegrasikan authentication dengan HTTP Host API.
- Mendukung ekspor dan impor session secara terkontrol.
- Menyediakan mekanisme refresh, expiry, dan revocation.

UEE tidak boleh mengasumsikan bahwa seluruh source menggunakan mekanisme autentikasi yang sama.

# 2. Architectural Decision

UEE menggunakan pendekatan **Host-Managed Authentication**.

Authentication dikelola oleh Host Service di Rust Core. Extension hanya mendeklarasikan kebutuhan autentikasi dan memanggil API yang disediakan.

Extension tidak mendapatkan akses langsung terhadap sistem credential host.

## 2.1 Architecture

```text
Application
    |
    v
UEE Core
    |
    +---- Authentication Manager
    |       |
    |       +---- Authentication Provider
    |       +---- OAuth Manager
    |       +---- Token Manager
    |       +---- Session Manager
    |
    +---- Credential Vault
    |
    +---- Cookie Manager
    |
    +---- HTTP Host Service
    |
    +---- Permission Manager
             |
             v
       Extension Runtime
             |
             v
       Extension API
```

## 2.2 Separation of Responsibilities

| Component | Responsibility |
|---|---|
| Authentication Manager | Mengelola authentication lifecycle |
| Credential Vault | Menyimpan secret secara aman |
| Cookie Manager | Mengelola HTTP cookies |
| Token Manager | Mengelola token dan refresh |
| OAuth Manager | Menangani OAuth flow |
| Session Manager | Mengelola session per instance |
| HTTP Host Service | Mengintegrasikan session ke request |
| Permission Manager | Mengontrol akses extension |

# 3. Authentication Identity

UEE harus membedakan beberapa identitas.

| Identity | Description |
|---|---|
| Extension ID | Identitas paket extension |
| Source ID | Identitas source |
| Source Instance ID | Identitas instance source |
| Account ID | Identitas akun pengguna pada source |
| Session ID | Identitas session aktif |
| Credential ID | Referensi credential yang tersimpan |

Contoh:

```text
Extension:
  com.example.manga-source

Source:
  example-manga

Source Instance:
  example-manga-personal

Account:
  account-001

Session:
  session-001
```

Satu source instance dapat memiliki beberapa account apabila extension mendukung multi-account.

Sebaliknya, satu account dapat memiliki beberapa session apabila pengguna menggunakan beberapa perangkat atau profil.

# 4. Authentication Methods

UEE harus mendukung beberapa metode autentikasi.

```typescript
type AuthenticationMethod =
  | "none"
  | "username_password"
  | "cookie"
  | "bearer_token"
  | "api_key"
  | "oauth2"
  | "custom";
```

## 4.1 No Authentication

Source yang tidak membutuhkan login.

```typescript
interface NoAuthentication {
  method: "none";
}
```

## 4.2 Username and Password

Digunakan untuk source yang menggunakan form login.

```typescript
interface UsernamePasswordAuthentication {
  method: "username_password";

  fields: {
    username: string;
    password: string;
  };
}
```

Password harus diteruskan melalui secure credential flow.

Engine tidak boleh mencatat password ke application log atau extension log.

## 4.3 Cookie Authentication

Digunakan untuk source yang mengandalkan session cookie.

Contoh:

- Session cookie.
- Authentication cookie.
- CSRF-related cookie.
- Website login session.

Cookie dikelola melalui Cookie Manager.

## 4.4 Bearer Token

Digunakan untuk API yang membutuhkan token pada HTTP Authorization header.

```http
Authorization: Bearer ACCESS_TOKEN
```

Token disimpan dalam Credential Vault.

## 4.5 API Key

Digunakan untuk layanan yang menggunakan API key.

API key dapat ditempatkan pada:

- HTTP header.
- Query parameter, jika benar-benar diwajibkan oleh source.
- Request body, jika protokol source mengharuskannya.

Query parameter tidak direkomendasikan karena dapat bocor melalui URL log dan intermediary.

## 4.6 OAuth2

UEE mendukung OAuth2 dengan flow yang sesuai kemampuan host application.

Flow yang direkomendasikan:

- Authorization Code dengan PKCE.
- Refresh Token.
- Device Authorization Grant jika provider mendukungnya.

Implicit Grant dan Resource Owner Password Credentials Grant tidak direkomendasikan untuk implementasi baru.

# 5. Authentication Metadata

Extension harus mendeklarasikan kebutuhan authentication.

Contoh:

```typescript
interface AuthenticationMetadata {
  supportedMethods: AuthenticationMethod[];

  required: boolean;

  multiAccount?: boolean;

  loginUrl?: string;

  configuration?: AuthenticationField[];
}
```

Metadata tidak berisi credential.

Credential hanya diberikan saat pengguna menjalankan authentication flow.

# 6. Authentication Lifecycle

```text
Authentication Required
        |
        v
Check Existing Session
        |
        +---- Valid ----> Continue
        |
        v
Authentication Expired
        |
        v
Attempt Refresh
        |
        +---- Success ---> Continue
        |
        v
Request User Authentication
        |
        v
Validate Credentials
        |
        v
Create Session
        |
        v
Secure Credential Storage
        |
        v
Authenticated
```

Authentication state harus dapat dibaca tanpa mengekspos secret.

## 6.1 Authentication States

```typescript
type AuthenticationState =
  | "unauthenticated"
  | "pending"
  | "authenticated"
  | "expired"
  | "refreshing"
  | "revoked"
  | "error";
```

## 6.2 Authentication Result

```typescript
interface AuthenticationResult {
  state: AuthenticationState;

  accountId?: string;

  authenticatedAt?: string;

  expiresAt?: string;

  error?: AuthenticationError;
}
```

# 7. Credential Vault

Credential Vault merupakan penyimpanan khusus untuk secret.

Data yang dapat disimpan:

- Password.
- Access token.
- Refresh token.
- API key.
- Session secret.
- OAuth credential.
- Cookie yang bersifat sensitif.

## 7.1 Credential Storage Policy

Credential harus:

- Dienkripsi saat tersimpan.
- Tidak disimpan sebagai plaintext.
- Tidak dimasukkan ke log.
- Tidak tersedia melalui general-purpose storage.
- Terisolasi berdasarkan source instance dan account.
- Dapat dihapus ketika pengguna logout.
- Dapat dicabut atau dirotasi.

## 7.2 Platform Secure Storage

| Platform | Recommended Storage |
|---|---|
| Windows | Windows Credential Manager / DPAPI |
| macOS | Keychain |
| Linux | Secret Service API atau secure keyring |
| Android | Android Keystore |
| iOS | Keychain Services |
| Server | OS secret store atau encrypted vault |

Rust Core menggunakan abstraksi Credential Backend agar implementasi platform tidak mencemari authentication logic.

Untuk Linux tanpa keyring tersedia, engine harus menyediakan kebijakan fallback yang eksplisit. Jangan diam-diam menyimpan secret dalam plaintext.

## 7.3 Credential Reference

Extension hanya mendapatkan referensi credential.

```typescript
interface CredentialReference {
  credentialId: string;

  type: AuthenticationMethod;

  scope: "source_instance" | "account";
}
```

Credential ID bukan token dan tidak boleh dapat digunakan untuk membaca secret secara langsung.

# 8. Cookie Architecture

Cookie Manager merupakan komponen inti karena banyak source berbasis website menggunakan session cookie.

## 8.1 Cookie Model

```typescript
interface Cookie {
  name: string;
  value: string;

  domain: string;
  path: string;

  expires?: string;

  secure: boolean;
  httpOnly: boolean;

  sameSite?: "strict" | "lax" | "none";
}
```

Cookie Manager harus mengikuti semantik cookie HTTP yang relevan, termasuk:

- Domain matching.
- Path matching.
- Expiration.
- Secure attribute.
- HttpOnly attribute.
- SameSite.
- Host-only cookie.
- Max-Age.
- Cookie replacement.

Implementasi harus mengikuti standar cookie yang berlaku, bukan sekadar menyimpan pasangan key-value.

## 8.2 Cookie Isolation

Default cookie scope:

```text
Extension
    |
    +---- Source Instance A
    |       |
    |       +---- Cookie Jar A
    |
    +---- Source Instance B
            |
            +---- Cookie Jar B
```

Cookie jar tidak boleh dibagikan antar-source secara default.

Jika dua source memang harus berbagi session, mekanisme sharing harus dinyatakan secara eksplisit dan membutuhkan persetujuan pengguna.

## 8.3 Cookie API

```typescript
interface CookieManager {
  getCookies(
    url: string
  ): Promise<Cookie[]>;

  setCookies(
    url: string,
    cookies: Cookie[]
  ): Promise<void>;

  clearCookies(): Promise<void>;

  importCookies(
    cookies: Cookie[]
  ): Promise<void>;

  exportCookies(): Promise<Cookie[]>;
}
```

Import dan export cookie harus dilindungi permission tersendiri.

Cookie HttpOnly tidak boleh dianggap sebagai cookie biasa yang dapat diekspos bebas kepada extension.

Host dapat menggunakan cookie tersebut untuk request tanpa mengembalikan nilainya ke extension.

# 9. HTTP Authentication Integration

Authentication harus terintegrasi dengan HTTP Host Service.

Extension dapat mengirim request dengan authentication context.

```typescript
interface AuthenticatedRequestOptions {
  authentication?: {
    accountId?: string;
    useCookies?: boolean;
    useBearerToken?: boolean;
  };
}
```

Contoh:

```typescript
const response = await host.http.get(
  "https://example.com/api/profile",
  {
    authentication: {
      accountId: "account-001",
      useCookies: true
    }
  }
);
```

Engine akan:

1. Memeriksa permission.
2. Memvalidasi source instance.
3. Mengambil credential sesuai account.
4. Mengambil cookie yang sesuai domain.
5. Menambahkan header autentikasi yang diperlukan.
6. Menjalankan HTTP request.
7. Memperbarui cookie jika server mengirim `Set-Cookie`.
8. Mengembalikan response yang telah dinormalisasi.

Extension tidak harus menangani token atau cookie secara manual apabila Host API dapat melakukannya.

## 9.1 Header Protection

Engine harus melindungi header sensitif:

- Authorization.
- Cookie.
- Proxy-Authorization.
- Custom authentication headers.

Header sensitif tidak boleh muncul dalam log secara default.

## 9.2 Redirect Handling

Ketika terjadi redirect:

- Cookie harus dievaluasi ulang berdasarkan URL tujuan.
- Authorization header tidak boleh diteruskan sembarangan lintas origin.
- Domain restriction tetap berlaku.
- Redirect lintas origin harus mengikuti kebijakan keamanan.
- Redirect loop harus dibatasi.

# 10. OAuth2 Architecture

OAuth2 membutuhkan interaksi antara extension, engine, aplikasi pemakai, dan identity provider.

## 10.1 OAuth2 Flow

```text
Extension
    |
    v
Request OAuth Authorization
    |
    v
UEE OAuth Manager
    |
    v
Host Application
    |
    v
External Browser / System Auth Session
    |
    v
OAuth Provider
    |
    v
Authorization Callback
    |
    v
UEE OAuth Manager
    |
    v
Token Exchange
    |
    v
Credential Vault
    |
    v
Authentication Complete
```

Extension tidak boleh mengambil alih callback handler secara bebas.

## 10.2 OAuth Configuration

```typescript
interface OAuth2Configuration {
  clientId: string;

  authorizationUrl: string;

  tokenUrl: string;

  scopes: string[];

  redirectUri: string;

  usePKCE: boolean;
}
```

Client secret untuk aplikasi native atau public client tidak boleh dianggap rahasia apabila ditanamkan di dalam aplikasi.

OAuth provider dan extension developer harus mengikuti ketentuan registrasi client dari penyedia identitas.

## 10.3 OAuth2 API

```typescript
interface OAuth2Provider {
  authorize(
    configuration: OAuth2Configuration
  ): Promise<OAuthAuthorizationResult>;

  refreshToken(
    accountId: string
  ): Promise<AuthenticationResult>;

  revokeToken(
    accountId: string
  ): Promise<void>;
}
```

PKCE menggunakan S256 jika didukung oleh provider.

State harus diverifikasi untuk mencegah callback yang tidak sesuai dengan authorization request.

# 11. Multi-Account Support

UEE harus mendukung beberapa akun dalam satu source.

Contoh:

```text
Source Instance: Example Manga
    |
    +---- Account A
    |       |
    |       +---- Session A
    |
    +---- Account B
            |
            +---- Session B
```

API:

```typescript
interface AccountManager {
  listAccounts(): Promise<Account[]>;

  addAccount(
    credentials: AuthenticationInput
  ): Promise<Account>;

  removeAccount(
    accountId: string
  ): Promise<void>;

  setActiveAccount(
    accountId: string
  ): Promise<void>;

  getActiveAccount(): Promise<Account | null>;
}
```

Account model:

```typescript
interface Account {
  id: string;

  label: string;

  authenticationMethod: AuthenticationMethod;

  state: AuthenticationState;

  createdAt: string;

  lastAuthenticatedAt?: string;
}
```

Password, token, dan cookie tidak boleh dimasukkan ke dalam Account model.

# 12. Authentication API

Host API yang disediakan kepada extension:

```typescript
interface AuthenticationAPI {
  getState(): Promise<AuthenticationResult>;

  login(
    input: AuthenticationInput
  ): Promise<AuthenticationResult>;

  logout(): Promise<void>;

  refresh(): Promise<AuthenticationResult>;

  getAccounts(): Promise<Account[]>;

  getActiveAccount(): Promise<Account | null>;
}
```

Tidak semua method harus tersedia untuk setiap extension.

Method yang tidak didukung harus menghasilkan error `UNSUPPORTED`.

# 13. Session Management

Session Manager mengelola session yang aktif.

```typescript
interface Session {
  id: string;

  extensionId: string;

  sourceInstanceId: string;

  accountId?: string;

  state: AuthenticationState;

  createdAt: string;

  expiresAt?: string;
}
```

Session harus memiliki:

- Unique ID.
- Ownership.
- Expiration.
- Lifecycle.
- Credential reference.
- Cookie jar reference.
- Revocation state.

Engine harus dapat membersihkan session yang sudah tidak digunakan.

# 14. Logout and Revocation

Logout bukan hanya menghapus status authenticated.

Prosedur logout:

1. Memanggil remote logout atau token revocation jika didukung.
2. Menghapus atau menonaktifkan access token.
3. Menghapus refresh token sesuai kebijakan.
4. Menghapus cookie terkait.
5. Menghapus session state.
6. Mengeluarkan event logout.

Jika remote logout gagal, credential lokal tetap harus dinonaktifkan.

Engine harus membedakan logout lokal dari remote token revocation.

# 15. Authentication Events

```typescript
type AuthenticationEvent =
  | {
      type: "login_started";
      accountId?: string;
    }
  | {
      type: "login_completed";
      accountId: string;
    }
  | {
      type: "login_failed";
      error: AuthenticationError;
    }
  | {
      type: "session_expired";
      accountId: string;
    }
  | {
      type: "token_refreshed";
      accountId: string;
    }
  | {
      type: "logout_completed";
      accountId: string;
    };
```

Event tidak boleh mengandung credential.

# 16. Error Handling

```typescript
interface AuthenticationError {
  code:
    | "AUTH_REQUIRED"
    | "INVALID_CREDENTIALS"
    | "SESSION_EXPIRED"
    | "TOKEN_EXPIRED"
    | "TOKEN_REFRESH_FAILED"
    | "OAUTH_CANCELLED"
    | "OAUTH_STATE_INVALID"
    | "OAUTH_PROVIDER_ERROR"
    | "CREDENTIAL_STORAGE_ERROR"
    | "SESSION_REVOKED"
    | "UNSUPPORTED";

  message: string;

  retryable: boolean;
}
```

Error harus dinormalisasi sebelum dikirim kepada extension.

Informasi sensitif dari server harus disaring sebelum dimasukkan ke error message.

# 17. Database Schema

Skema konseptual:

## accounts

| Column | Type |
|---|---|
| id | TEXT |
| source_instance_id | TEXT |
| label | TEXT |
| authentication_method | TEXT |
| state | TEXT |
| created_at | DATETIME |
| last_authenticated_at | DATETIME |

## sessions

| Column | Type |
|---|---|
| id | TEXT |
| account_id | TEXT |
| source_instance_id | TEXT |
| credential_reference | TEXT |
| state | TEXT |
| expires_at | DATETIME |
| created_at | DATETIME |

## credential_references

| Column | Type |
|---|---|
| id | TEXT |
| owner_type | TEXT |
| owner_id | TEXT |
| backend | TEXT |
| created_at | DATETIME |

Secret sebenarnya disimpan melalui Credential Vault, bukan dalam tabel SQLite.

# 18. Security Requirements

- Credential harus dienkripsi saat tersimpan.
- Secret tidak boleh masuk application log.
- Cookie harus diisolasi.
- OAuth state harus diverifikasi.
- PKCE harus digunakan untuk public OAuth clients jika didukung.
- Token refresh harus menggunakan concurrency control.
- Authorization header harus dilindungi.
- Redirect harus mematuhi kebijakan origin.
- Credential reference tidak boleh menjadi mekanisme akses secret langsung.
- Logout harus menghapus akses lokal.
- Authentication API harus mengikuti permission model ADR-007.

# 19. Platform Considerations

| Platform | OAuth Interaction | Credential Storage |
|---|---|---|
| Windows | System browser | Credential Manager / DPAPI |
| macOS | System browser | Keychain |
| Linux | System browser | Secret Service |
| Android | Custom Tabs / system browser | Android Keystore |
| iOS | Authentication session | Keychain |
| Electron | System browser | OS secure storage |
| Node.js | Configurable callback | OS secure storage / vault |
| Browser | Browser-mediated flow | Browser-managed storage |

Platform yang tidak memiliki secure storage harus menggunakan fallback yang eksplisit dan dapat dikonfigurasi.

# 20. Acceptance Criteria

ADR-009 dianggap siap diimplementasikan ketika:

- [ ] Authentication metadata dapat dideklarasikan.
- [ ] No-auth source dapat berjalan.
- [ ] Cookie authentication tersedia.
- [ ] Username/password authentication tersedia.
- [ ] Bearer token tersedia.
- [ ] API key tersedia.
- [ ] OAuth2 Authorization Code + PKCE tersedia.
- [ ] Credential Vault tersedia.
- [ ] Cookie jar terisolasi per source instance.
- [ ] Multi-account tersedia.
- [ ] Session lifecycle tersedia.
- [ ] Token refresh tersedia.
- [ ] Logout dan revocation tersedia.
- [ ] HTTP Host Service terintegrasi dengan authentication.
- [ ] Redirect mengikuti security policy.
- [ ] Secret tidak muncul dalam log.
- [ ] Platform secure storage memiliki abstraction.
- [ ] Authentication events tersedia.

# 21. Consequences

## Positive

- Authentication konsisten di seluruh runtime.
- Extension tidak perlu membuat sistem penyimpanan credential sendiri.
- Session dapat dikelola secara terpusat.
- Mendukung source dengan mekanisme autentikasi berbeda.
- Mempermudah integrasi aplikasi native dan desktop.
- Mengurangi risiko kebocoran credential.

## Trade-offs

- Credential Vault menambah kompleksitas platform integration.
- OAuth2 memerlukan integrasi host application.
- Cookie semantics perlu implementasi yang benar.
- Multi-account membutuhkan pemisahan session dan credential yang disiplin.
- Tidak semua website menyediakan API logout atau token revocation.

# 22. Next Architecture Decisions

| ADR | Subject | Priority |
|---|---|---|
| ADR-010 | Cache and Storage Architecture | High |
| ADR-011 | Runtime Dependency Resolution | Medium |
| ADR-012 | Logging and Monitoring | Medium |
| ADR-013 | Build and Release Pipeline | Medium |
| ADR-014 | Compatibility Testing Framework | High |

**Recommended next step:** ADR-010 — Cache and Storage Architecture.

ADR berikutnya akan mendefinisikan bagaimana UEE menyimpan cache HTTP, metadata, konten, konfigurasi, persistent storage, serta bagaimana data dikelola agar tidak bercampur antar-extension dan source instance.