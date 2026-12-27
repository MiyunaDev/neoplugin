export const DEFAULT_STANDALONE_URL = "http://127.0.0.1:47821";

export type UeeRnTransportMode = "native-module" | "http";

export interface UeeNativeModuleSpec {
  initialize(dataDir: string): Promise<void>;
  health(): Promise<string>;
  getConfig(scope?: string, scopeId?: string, namespace?: string, key?: string): Promise<string>;
  setConfig(
    scope: string | undefined,
    scopeId: string | undefined,
    namespace: string | undefined,
    key: string,
    valueJson: string,
  ): Promise<string>;
  invokeRpc(pluginId: string, rpcJson: string): Promise<string>;
  dispose(): Promise<void>;
}

export interface UeeReactNativeOptions {
  mode?: UeeRnTransportMode;
  baseUrl?: string;
  authToken?: string;
  nativeModule?: UeeNativeModuleSpec;
  fetchImpl?: typeof fetch;
}

export class UeeReactNativeError extends Error {
  readonly code: number | string;

  constructor(message: string, code: number | string = "UEE_RN_ERROR") {
    super(message);
    this.name = "UeeReactNativeError";
    this.code = code;
  }
}

/**
 * React Native host SDK supporting both `NativeModules.UeeNativeModule`
 * and Standalone HTTP (`http://127.0.0.1:47821`).
 */
export class UeeReactNativeBridge {
  readonly mode: UeeRnTransportMode;
  readonly baseUrl: string;
  private readonly authToken?: string;
  private readonly nativeModule?: UeeNativeModuleSpec;
  private readonly fetchImpl: typeof fetch;
  private nextId = 1;

  constructor(options: UeeReactNativeOptions = {}) {
    this.mode = options.mode ?? (options.nativeModule ? "native-module" : "http");
    this.baseUrl = (options.baseUrl ?? DEFAULT_STANDALONE_URL).replace(/\/+$/, "");
    this.authToken = options.authToken;
    this.nativeModule = options.nativeModule;
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch;
  }

  async initialize(dataDir: string): Promise<void> {
    if (this.mode === "native-module") {
      await this.requireNativeModule().initialize(dataDir);
    }
  }

  async health(): Promise<Record<string, unknown>> {
    if (this.mode === "native-module") {
      const raw = await this.requireNativeModule().health();
      return JSON.parse(raw) as Record<string, unknown>;
    }
    return this.requestHttp("GET", "/api/v1/health");
  }

  async getConfig(params: {
    scope?: string;
    scopeId?: string;
    namespace?: string;
    key?: string;
  } = {}): Promise<Record<string, unknown>> {
    if (this.mode === "native-module") {
      const raw = await this.requireNativeModule().getConfig(
        params.scope ?? "host_application",
        params.scopeId ?? "host",
        params.namespace ?? "engine",
        params.key,
      );
      return JSON.parse(raw) as Record<string, unknown>;
    }
    const query = new URLSearchParams();
    if (params.scope) query.set("scope", params.scope);
    if (params.scopeId) query.set("scopeId", params.scopeId);
    if (params.namespace) query.set("namespace", params.namespace);
    if (params.key) query.set("key", params.key);
    const qs = query.toString();
    return this.requestHttp("GET", qs ? `/api/v1/config?${qs}` : "/api/v1/config");
  }

  async setConfig(
    key: string,
    value: unknown,
    params: { scope?: string; scopeId?: string; namespace?: string } = {},
  ): Promise<Record<string, unknown>> {
    if (this.mode === "native-module") {
      const raw = await this.requireNativeModule().setConfig(
        params.scope ?? "host_application",
        params.scopeId ?? "host",
        params.namespace ?? "engine",
        key,
        JSON.stringify(value),
      );
      return JSON.parse(raw) as Record<string, unknown>;
    }
    return this.requestHttp("PUT", "/api/v1/config", {
      scope: params.scope ?? "host_application",
      scopeId: params.scopeId ?? "host",
      namespace: params.namespace ?? "engine",
      values: { [key]: value },
    });
  }

  async invokeRpc<T = unknown>(
    pluginId: string,
    method: string,
    params?: Record<string, unknown> | unknown[],
  ): Promise<T> {
    const req = {
      jsonrpc: "2.0" as const,
      id: this.nextId++,
      method,
      ...(params !== undefined ? { params } : {}),
    };
    const resp =
      this.mode === "native-module"
        ? (JSON.parse(
            await this.requireNativeModule().invokeRpc(pluginId, JSON.stringify(req)),
          ) as { result?: T; error?: { code: number; message: string } })
        : await this.requestHttp<{ result?: T; error?: { code: number; message: string } }>(
            "POST",
            "/api/v1/broker/invoke",
            { plugin_id: pluginId, request: req },
          );

    if (resp.error) {
      throw new UeeReactNativeError(resp.error.message, resp.error.code);
    }
    return resp.result as T;
  }

  async dispose(): Promise<void> {
    if (this.mode === "native-module") {
      await this.requireNativeModule().dispose();
    }
  }

  private requireNativeModule(): UeeNativeModuleSpec {
    if (!this.nativeModule) {
      throw new UeeReactNativeError(
        "UeeNativeModule is not attached; pass nativeModule or use mode='http'",
        "NO_NATIVE_MODULE",
      );
    }
    return this.nativeModule;
  }

  private async requestHttp<T = Record<string, unknown>>(
    method: "GET" | "POST" | "PUT",
    path: string,
    body?: unknown,
  ): Promise<T> {
    if (!this.fetchImpl) {
      throw new UeeReactNativeError("fetch implementation is unavailable", "NO_FETCH");
    }
    const headers: Record<string, string> = { Accept: "application/json" };
    if (this.authToken) {
      headers.Authorization = `Bearer ${this.authToken}`;
    }
    if (body !== undefined) {
      headers["Content-Type"] = "application/json";
    }
    const res = await this.fetchImpl(`${this.baseUrl}${path}`, {
      method,
      headers,
      ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
    });
    if (!res.ok) {
      throw new UeeReactNativeError(`HTTP ${method} ${path} failed with ${res.status}`, res.status);
    }
    return (await res.json()) as T;
  }
}
