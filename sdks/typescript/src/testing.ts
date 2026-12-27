/**
 * @uee/testing — Mock Host Services & Source Test Harness (ADR-014 / ADR-015).
 */

import type {
  ExtensionSource,
  HostApi,
  HostHttpClient,
  HostLogger,
  HostStorage,
  HttpRequestOptions,
  HttpResponse,
  Media,
  RequestContext,
  RuntimeCapabilities,
  SourceMetadata,
} from "./index.ts";

export class MockHttpClient implements HostHttpClient {
  private routes = new Map<string, (url: string, opts?: HttpRequestOptions) => HttpResponse>();
  public readonly requests: Array<{ url: string; options?: HttpRequestOptions }> = [];

  stub(
    urlOrPrefix: string,
    response: HttpResponse | ((url: string, opts?: HttpRequestOptions) => HttpResponse),
  ): void {
    const handler = typeof response === "function" ? response : () => response;
    this.routes.set(urlOrPrefix, handler);
  }

  async fetch(url: string, options?: HttpRequestOptions): Promise<HttpResponse> {
    this.requests.push({ url, options });
    const exact = this.routes.get(url);
    if (exact) return exact(url, options);
    for (const [prefix, handler] of this.routes.entries()) {
      if (url.startsWith(prefix)) {
        return handler(url, options);
      }
    }
    return { status: 404, headers: {}, body: JSON.stringify({ error: "Not stubbed in MockHttpClient" }) };
  }
}

export class MockStorage implements HostStorage {
  private store = new Map<string, string>();

  async get<T = unknown>(key: string): Promise<T | null> {
    const raw = this.store.get(key);
    return raw === undefined ? null : (JSON.parse(raw) as T);
  }

  async set<T = unknown>(key: string, value: T): Promise<void> {
    this.store.set(key, JSON.stringify(value));
  }

  async delete(key: string): Promise<void> {
    this.store.delete(key);
  }

  clear(): void {
    this.store.clear();
  }
}

export class MockPermissionManager {
  private granted = new Set<string>();

  grant(capability: string): void {
    this.granted.add(capability);
  }

  revoke(capability: string): void {
    this.granted.delete(capability);
  }

  has(capability: string): boolean {
    return this.granted.has(capability);
  }

  assertGranted(capability: string): void {
    if (!this.granted.has(capability)) {
      throw new Error(`Permission denied: '${capability}'`);
    }
  }
}

export class MockLogger implements HostLogger {
  public readonly entries: Array<{ level: string; message: string; fields?: Record<string, unknown> }> = [];

  debug(message: string, fields?: Record<string, unknown>): void {
    this.entries.push({ level: "debug", message, fields });
  }
  info(message: string, fields?: Record<string, unknown>): void {
    this.entries.push({ level: "info", message, fields });
  }
  warn(message: string, fields?: Record<string, unknown>): void {
    this.entries.push({ level: "warn", message, fields });
  }
  error(message: string, fields?: Record<string, unknown>): void {
    this.entries.push({ level: "error", message, fields });
  }
}

export class MockHost implements HostApi {
  public readonly http = new MockHttpClient();
  public readonly storage = new MockStorage();
  public readonly logger = new MockLogger();
  public readonly permissions = new MockPermissionManager();

  async getCapabilities(): Promise<RuntimeCapabilities> {
    return {
      runtime: "mock-host",
      apiVersion: "1.0.0",
      storage: { persistent: true },
      network: { fetch: true },
    };
  }
}

export function createMockContext(overrides: Partial<RequestContext> = {}): RequestContext {
  return {
    requestId: overrides.requestId ?? "test-req-001",
    locale: overrides.locale ?? "en-US",
    timezone: overrides.timezone ?? "UTC",
    configuration: overrides.configuration ?? {},
    signal: overrides.signal,
  };
}

export interface SourceTestHarness<T extends ExtensionSource> {
  source: T;
  host: MockHost;
  ctx: RequestContext;
  run<R>(fn: (harness: { source: T; host: MockHost; ctx: RequestContext }) => Promise<R> | R): Promise<R>;
}

/**
 * Creates a deterministic test harness for an `ExtensionSource` class or instance (ADR-015 §14.2).
 */
export function createSourceTest<T extends ExtensionSource>(
  SourceClassOrInstance: (new () => T) | T,
): SourceTestHarness<T> {
  const source =
    typeof SourceClassOrInstance === "function" ? new SourceClassOrInstance() : SourceClassOrInstance;
  const host = new MockHost();
  const ctx = createMockContext();

  return {
    source,
    host,
    ctx,
    async run(fn) {
      return fn({ source, host, ctx });
    },
  };
}

export function assertValidMetadata(meta: SourceMetadata): void {
  if (!meta.id || !meta.name) {
    throw new Error("SourceMetadata must have non-empty id and name");
  }
  if (!Array.isArray(meta.mediaTypes) || meta.mediaTypes.length === 0) {
    throw new Error("SourceMetadata must declare at least one mediaType");
  }
}

export function assertValidMedia(item: Media): void {
  if (!item.id || !item.sourceId || !item.title || !item.mediaType) {
    throw new Error(`Invalid Media item: ${JSON.stringify(item)}`);
  }
}
