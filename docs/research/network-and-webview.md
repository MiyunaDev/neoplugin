# Network and WebView Architecture (§5.5)

- **Reference repository commit**: `32ebcba39f17ce27bff2ede6b02a71827b50cb39` (`master`)
- **Investigation scope**: Host-owned `BridgeNetwork`, `MClient`, `CloudflareSolver`, `NativeNetwork`, `BridgeWebView`, `BridgeWebViewSessions`, `WebViewCookieSync`, `PageProxy`, and JVM `runtimeManager` network/WebView layers.

---

## 1. Source Paths & Symbols Inspected

| Layer | Path | Key Symbols |
| :--- | :--- | :--- |
| Host Contract | `lib/ExtensionBridge.dart` | `DartotsuExtensionBridge`, `BridgeContext`, `BridgeNetwork` |
| HTTP Client | `lib/Network/MClient.dart` | `MClient`, `_SharedClient`, `_NetworkContextInterceptor`, `bridgeUserAgent`, `defaultUserAgent`, `cookieHeaderFromStoredCookies`, `splitSetCookieHeader`, `_resolveViaDoh` |
| Cloudflare | `lib/Network/CloudflareSolver.dart` | `CloudflareSolver`, `CloudflareResult`, `CloudflareFailure`, `CloudflareChallengePage` |
| Native Bridge | `lib/Network/NativeNetwork.dart` | `NativeNetwork` |
| One-shot WebView | `lib/Network/BridgeWebView.dart` | `BridgeWebView` |
| Session WebView | `lib/Network/BridgeWebViewSessions.dart` | `BridgeWebViewSessions` |
| Cookie Sync | `lib/Network/WebViewCookieSync.dart` | `WebViewCookieSync` |
| Local Image Proxy | `lib/Network/PageProxy.dart` | `PageProxy` |
| JVM Network | `runtimeManager/libraries/commonLib/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/network/FlutterNetwork.kt` | `Network`, `DEFAULT_USER_AGENT` |
| JVM Cookies | `runtimeManager/libraries/commonLib/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/network/FlutterCookies.kt` | `FlutterCookies`, `FlutterCookieJar`, `StoredCookieDto` |
| JVM Interceptors | `runtimeManager/libraries/commonLib/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/network/CookieInterceptor.kt` | `CookieInterceptor` |
| JVM Interceptors | `runtimeManager/libraries/commonLib/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/network/CloudflareInterceptor.kt` | `CloudflareInterceptor`, `Cloudflare` |
| JVM Interceptors | `runtimeManager/libraries/commonLib/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/network/UserAgentInterceptor.kt` | `UserAgentInterceptor` |
| JVM WebView | `runtimeManager/libraries/commonLib/src/main/kotlin/com/aayush262/dartotsu_extension_bridge/network/BridgeWebView.kt` | `BridgeWebView` |
| JVM WebView | `runtimeManager/libraries/commonDesktopLib/src/main/java/xyz/nulldev/androidcompat/webkit/FlutterWebViewProvider.kt` | `FlutterWebViewProvider` |

---

## 2. Confirmed Behavior

### 2.1. Host-Owned `BridgeNetwork` Contract (`VERIFIED`)

Defined in `lib/ExtensionBridge.dart`. The host application may supply a `BridgeNetwork` implementation to `DartotsuExtensionBridge.init(network: ...)`:
- `Client get httpClient`: Normal HTTP requests.
- `Client get downloadClient`: Large downloads without total request timeout (defaults to `httpClient`).
- `String? get dns`: Optional DNS-over-HTTPS (DoH) URL.
- `String? get proxy`: Optional proxy (`host:port`, `http://host:port`, or `socks5://host:port` / `socks://host:port`).
- `String? get userAgent`: Host User-Agent; falls back to `defaultUserAgent` (`Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36`).
- `Future<String?> getCookies(String url)`: Returns JSON-encoded array `[{name, value, domain, hostOnly, path, expires, secure, httpOnly}]`.
- `Future<void> setCookies(String url, List<String> cookies)`: Persists `Set-Cookie` header strings into the host cookie jar.
- `Future<bool> presentChallenge(Widget page)`: Presents an interactive `CloudflareChallengePage` UI to the user.

### 2.2. `MClient` & Fallback HTTP Stack (`VERIFIED`)

Defined in `lib/Network/MClient.dart`:
- **`MClient.init({reqcopyWith})`**: Resolves `BridgeNetwork.httpClient` dynamically per request (so host settings changes take effect immediately), OR uses `_sharedFallbackClient` when `BridgeNetwork == null` or `reqcopyWith['useDartHttpClient'] == true`.
- **`MClient.download()`**: Wraps `BridgeNetwork.downloadClient` (or falls back to `init()`).
- **`_sharedFallbackClient()`**: `dart:io` `HttpClient` with:
  - `connectionTimeout = 15s`.
  - `_findProxy`: Parses `BridgeNetwork.proxy` (`socks5`/`socks` -> `SOCKS5 host:port; DIRECT`, otherwise `PROXY host:port; DIRECT`).
  - `_dnsAwareConnect`: Direct connections use `_resolveViaDoh(dohUrl, host)` (`Accept: application/dns-json`, `type=A`, 5s timeout, 60s in-memory cache, silent fallback to system DNS). Proxied connections delegate DNS to the proxy.
  - `_NetworkContextInterceptor`: Merges host cookies (caller's `Cookie` header wins on key collision), sets `User-Agent` to `bridgeUserAgent()` when missing or when `cf_clearance=` is present, saves `Set-Cookie` via `splitSetCookieHeader` (which preserves commas inside `Expires=` dates), and logs warnings on `200` `text/html` anti-bot challenge pages (`<= 65536` bytes).
- **`_SharedClient` Cloudflare Retry**:
  - Wraps both host and fallback clients without closing the underlying shared client.
  - Only replays `http.Request` (streamed/multipart requests cannot be replayed).
  - Detects `403`/`429`/`503` with `cf-mitigated: challenge` or `server: cloudflare*` + challenge markers in first 64KB.
  - Calls `CloudflareSolver.solve(url)` -> replays with `_withAppSession(mergeCookies: true)`. If still challenged, calls `CloudflareSolver.solve(url, retried: true)` and replays once more.
- **Redirects**: Handled by underlying `http.Request.followRedirects` / `maxRedirects` (copied on replay) and OkHttp defaults on JVM.

### 2.3. Cloudflare Challenge Solver (`VERIFIED`)

Defined in `lib/Network/CloudflareSolver.dart`:
- **Deduplication & Cooldowns**: Per-host `_inflight` map shares one attempt across concurrent requests. Failed hosts are skipped for `5 minutes` (`_skipFor`); dismissed interactive prompts have a `10 minute` cooldown (`_askAgainAfter`); recently cleared hosts reuse clearance for `20 seconds` (`_lateWindow`).
- **Background Stage (`_solveInBackground`)**: Creates `OffscreenWebViewSession`, syncs cookies in (`WebViewCookieSync.toWebView`), loads URL with `bridgeUserAgent()`, polls every `500ms` up to `30s` (or `14s` if a Turnstile widget is detected). Probes DOM via JS (`_challengeProbe`) for `open`, `challenge`, `widget` (Turnstile), or `blocked` (1020/1015/1010/1006). Verifies clearance with `_stillChallenged()` (`GET /` with `network.httpClient`).
- **Interactive Stage (`_askUser`)**: Only triggered if `interactive == true`, not inside `CloudflareSolver.quietly(...)`, and either `force == true` or the host matches `CloudflareSolver.focus(url)` (30m window, matched by 2-label domain). Presents `CloudflareChallengePage` via `BridgeNetwork.presentChallenge` sequentially via `_promptQueue`.

### 2.4. JVM Network Callbacks & Synchronization (`VERIFIED`)

Defined in `lib/Network/NativeNetwork.dart` and `runtimeManager/libraries/commonLib/.../network/`:
- **Transport**: Android uses `MethodChannel('flutterKotlinBridge.network')` + `MethodChannel('flutterKotlinBridge.logger')`; Desktop/iOS use `JavaBridgeServer`.
- **Settings Push**: `NativeNetwork.attach` and `DartotsuExtensionBridge.networkChanged()` broadcast `{dns, proxy, userAgent}` JSON to JVM `Network.configure(data)`, which bumps `Network.version`.
- **JVM OkHttp Stack (`Network.applyTo`)**:
  - DNS: `DnsOverHttps` wrapped in `FallbackDns` and optional `IPv4OnlyDns`.
  - Proxy: `Proxy(HTTP|SOCKS, InetSocketAddress(host, port))`.
  - Application Interceptors: `UserAgentInterceptor` (index 0) -> `CloudflareInterceptor` (index 1, 64KB `peekBody`, 6-minute `CompletableFuture` inflight join, 2-stage retry calling `solveCloudflare`).
  - Network Interceptors: `CookieInterceptor(mergeCookies)` (or `FlutterCookieJar` when `mergeCookies = false`) + `LogInterceptor`.
- **JVM Callbacks to Host**: `getCookies(url)`, `setCookies(url, cookies)`, `getUserAgent()` (cached 30s on JVM, invalidated on `solveCloudflare`), `solveCloudflare(url, retried)`, `webView(request)`, `wv*` WebView session commands, `logger`.

### 2.5. WebView Architecture & Interception Limitations (`VERIFIED`)

Two WebView mechanisms exist in Dart (using `package:webview_all` / `OffscreenWebViewSession`), plus `WebViewCookieSync` (which syncs cookies to/from `BridgeNetwork` with a `30-day` synthetic `Max-Age` because `WebViewCookieManager` does not expose expiry):
1. **`BridgeWebView.run`** (`lib/Network/BridgeWebView.dart`): One-shot offscreen WebView task for CloudStream `WebViewResolver` and Kotatsu `evaluateJs`.
   - Input: `{url, headers, interceptUrl, additionalUrls, script, timeoutMs (default 60000)}`.
   - Output: `{url, additional, scriptResult, userAgent}`.
2. **`BridgeWebViewSessions`** (`lib/Network/BridgeWebViewSessions.dart`): Long-lived stateful WebView sessions backing JVM `FlutterWebViewProvider` (`android.webkit.WebView` shim).
   - Commands: `wvCreate`, `wvLoad` (GET/POST + base64 body), `wvLoadHtml`, `wvEval`, `wvPoll` (20s long-poll draining events: `nav`, `start`, `finish`, `progress`, `error`, `resource`, `js`, `closed`), `wvInterface` / `wvUnInterface` (JS bridge via `DartotsuCall` channel + Promise-based `window[name][fn]`), `wvAction` (`stop`, `reload`, `back`, `forward`), `wvState`, `wvClose`.
   - Idle reaper runs every 1m, closing sessions idle for `5 minutes`.
3. **Network Interception Limitation (`VERIFIED`)**: Both `BridgeWebView` and `BridgeWebViewSessions` explicitly document that subresource requests are **not** intercepted at the network layer. Instead, `BridgeWebView.requestHook` injects JS hooks into `window.fetch`, `XMLHttpRequest.prototype.open`, `PerformanceObserver` (`resource`), and `MutationObserver` (`src` attributes) posting URLs to `DartotsuResolver`, combined with `NavigationDelegate.onNavigationRequest`. Consequently, **custom request headers of subresources are not visible**, and `FlutterWebViewResourceRequest.getRequestHeaders()` on JVM always returns `emptyMap()`.

### 2.6. Host vs Runtime Responsibility Split (`VERIFIED`)

| Responsibility | Owner |
| :--- | :--- |
| Cookie Jar persistence, UA string, DoH/Proxy config, UI challenge presentation | **Host** (`BridgeNetwork`) |
| HTTP execution, DoH/Proxy/Cookie/UA injection, Cloudflare retry, WebView sessions, `PageProxy` | **Bridge / Host Runtime** (`MClient`, `CloudflareSolver`, `BridgeWebView*`) |
| Source-level HTTP calls, JS `fetchV2`/XHR, OkHttp `Call` construction, `android.webkit.WebView` API calls | **Extension Runtime** (JVM / QuickJS / WASM / Dart) |

---

## 3. Unverified Assumptions & Unknowns

- **Host `BridgeNetwork.httpClient` internal retry/redirect policy**: `MClient` delegates directly to the host-provided `http.Client`. Any host-specific retry count, timeout, or redirect limit inside the host app's `Client` implementation is outside `DartotsuExtensionBridge` (`UNKNOWN — further investigation required` only if UEE aims to replicate a specific host app's `BridgeNetwork` implementation; does not block UEE's own host trait design).

---

## 4. Known Limitations

1. **Streamed/Multipart requests**: `_SharedClient` cannot replay `StreamedResponse`-backed non-`http.Request` requests on Cloudflare challenges.
2. **WebView subresource headers**: JS-hook-based interception cannot capture request headers or block/modify subresource requests at the network layer.
3. **Cookie expiry loss**: `WebViewCookieSync.fromWebView` assigns a hardcoded 30-day `Max-Age` because `webview_all`'s `WebViewCookieManager` does not expose cookie expiry.
4. **Loopback `PageProxy`**: `PageProxy` holds up to `600` in-memory closures in FIFO order on `127.0.0.1:<ephemeral>`.

---

## 5. Implementation Implications for UEE (`nativeplugins/`)

1. **Host Network Trait, not bare `reqwest`**: UEE's Rust core must define a `HostNetwork` trait (cookies, UA, DoH, proxy, interactive challenge callback, optional custom HTTP executor) rather than hardcoding a standalone `reqwest::Client`.
2. **Cloudflare `cf_clearance` + UA binding**: Any cookie store + HTTP client pair must enforce that `cf_clearance` is always paired with the exact User-Agent used by the WebView that solved the challenge.
3. **WebView Bridge Contract**: UEE needs both a one-shot `WebViewResolveRequest` (for CloudStream/Kotatsu) and a session-based WebView protocol (for JVM `WebView` shims) implemented by the host platform (Android/iOS/Desktop), with JS-hook fallback clearly documented where native network-layer interception is unavailable.
4. **Local Byte Proxy**: Equivalent to `PageProxy`, UEE should provide an in-process or loopback HTTP byte server for runtimes that decode/fetch manga pages internally.
