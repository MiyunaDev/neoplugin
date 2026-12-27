export const DEFAULT_STANDALONE_URL = "http://127.0.0.1:47821";
export const CORDOVA_SERVICE_NAME = "UeePlugin";

export type UeeCordovaTransportMode = "cordova-exec" | "http";

export type CordovaExecFn = (
  success: (result: unknown) => void,
  error: (err: unknown) => void,
  service: string,
  action: string,
  args: unknown[],
) => void;

export interface UeeCordovaOptions {
  mode?: UeeCordovaTransportMode;
  baseUrl?: string;
  authToken?: string;
  execFn?: CordovaExecFn;
  fetchImpl?: typeof fetch;
}

export class UeeCordovaError extends Error {
  readonly code: number | string;

  constructor(message: string, code: number | string = "UEE_CORDOVA_ERROR") {
    super(message);
    this.name = "UeeCordovaError";
    this.code = code;
  }
}

/**
 * Cordova / Capacitor host SDK supporting `cordova.exec` ("UeePlugin")
 * and Standalone HTTP (`http://127.0.0.1:47821`).
 */
export class UeeCordovaBridge {
  readonly mode: UeeCordovaTransportMode;
  readonly baseUrl: string;
  private readonly authToken?: string;
  private readonly execFn?: CordovaExecFn;
  private readonly fetchImpl: typeof fetch;
  private nextId = 1;

  constructor(options: UeeCordovaOptions = {}) {
    const globalCordovaExec = (globalThis as { cordova?: { exec?: CordovaExecFn } }).cordova?.exec;
    this.execFn = options.execFn ?? globalCordovaExec;
    this.mode = options.mode ?? (this.execFn ? "cordova-exec" : "http");
    this.baseUrl = (options.baseUrl ?? DEFAULT_STANDALONE_URL).replace(/\/+$/, "");
    this.authToken = options.authToken;
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch;
  }

  async initialize(dataDir: string): Promise<void> {
    if (this.mode === "cordova-exec") {
      await this.execCordova("initialize", [dataDir]);
    }
  }

  async health(): Promise<Record<string, unknown>> {
    if (this.mode === "cordova-exec") {
      return this.parseJsonObject(await this.execCordova("health", []));
    }
    return this.requestHttp("GET", "/api/v1/health");
  }

  async getConfig(params: {
    scope?: string;
    scopeId?: string;
    namespace?: string;
    key?: string;
  } = {}): Promise<Record<string, unknown>> {
    if (this.mode === "cordova-exec") {
      return this.parseJsonObject(
        await this.execCordova("getConfig", [
          params.scope ?? "host_application",
          params.scopeId ?? "host",
          params.namespace ?? "engine",
          params.key ?? null,
        ]),
      );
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
    if (this.mode === "cordova-exec") {
      return this.parseJsonObject(
        await this.execCordova("setConfig", [
          params.scope ?? "host_application",
          params.scopeId ?? "host",
          params.namespace ?? "engine",
          key,
          JSON.stringify(value),
        ]),
      );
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
      this.mode === "cordova-exec"
        ? (this.parseJsonObject(
            await this.execCordova("invokeRpc", [pluginId, JSON.stringify(req)]),
          ) as { result?: T; error?: { code: number; message: string } })
        : await this.requestHttp<{ result?: T; error?: { code: number; message: string } }>(
            "POST",
            "/api/v1/broker/invoke",
            { plugin_id: pluginId, request: req },
          );

    if (resp.error) {
      throw new UeeCordovaError(resp.error.message, resp.error.code);
    }
    return resp.result as T;
  }

  async dispose(): Promise<void> {
    if (this.mode === "cordova-exec") {
      await this.execCordova("dispose", []);
    }
  }

  private execCordova(action: string, args: unknown[]): Promise<unknown> {
    const exec = this.execFn;
    if (!exec) {
      return Promise.reject(
        new UeeCordovaError("cordova.exec is unavailable; pass execFn or use mode='http'", "NO_CORDOVA"),
      );
    }
    return new Promise((resolve, reject) => {
      exec(resolve, (err) => reject(new UeeCordovaError(String(err))), CORDOVA_SERVICE_NAME, action, args);
    });
  }

  private parseJsonObject(raw: unknown): Record<string, unknown> {
    if (typeof raw === "string") {
      return JSON.parse(raw) as Record<string, unknown>;
    }
    if (raw && typeof raw === "object") {
      return raw as Record<string, unknown>;
    }
    throw new UeeCordovaError(`Unexpected Cordova bridge response: ${typeof raw}`);
  }

  private async requestHttp<T = Record<string, unknown>>(
    method: "GET" | "POST" | "PUT",
    path: string,
    body?: unknown,
  ): Promise<T> {
    if (!this.fetchImpl) {
      throw new UeeCordovaError("fetch implementation is unavailable", "NO_FETCH");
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
      throw new UeeCordovaError(`HTTP ${method} ${path} failed with ${res.status}`, res.status);
    }
    return (await res.json()) as T;
  }
}
