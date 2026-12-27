export const DEFAULT_STANDALONE_URL = "http://127.0.0.1:47821";
export const EXPECTED_ABI_VERSION = 0x0001_0000;

export type UeeTransportMode = "http" | "ffi";

export interface JsonRpcRequest {
  jsonrpc: "2.0";
  id: string | number;
  method: string;
  params?: Record<string, unknown> | unknown[];
}

export interface JsonRpcErrorObject {
  code: number;
  message: string;
  data?: unknown;
}

export interface JsonRpcResponse<T = unknown> {
  jsonrpc: "2.0";
  id: string | number | null;
  result?: T;
  error?: JsonRpcErrorObject;
}

export interface ConfigParams {
  scope?: string;
  scopeId?: string;
  namespace?: string;
  key?: string;
}

/**
 * Adapter interface for an embedded C-ABI / N-API native UEE bridge.
 */
export interface UeeNativeBridge {
  abiVersion(): number;
  create(dataDir: string): unknown;
  health(handle: unknown): string;
  getConfig(
    handle: unknown,
    scope?: string,
    scopeId?: string,
    namespace?: string,
    key?: string,
  ): string;
  setConfig(
    handle: unknown,
    scope: string | undefined,
    scopeId: string | undefined,
    namespace: string | undefined,
    key: string,
    valueJson: string,
  ): string;
  invokeRpc(handle: unknown, pluginId: string, rpcJson: string): string;
  destroy(handle: unknown): void;
}

export interface UeeNodeOptions {
  mode?: UeeTransportMode;
  baseUrl?: string;
  authToken?: string;
  dataDir?: string;
  nativeBridge?: UeeNativeBridge;
  fetchImpl?: typeof fetch;
}

export class UeeBridgeError extends Error {
  readonly code: number | string;
  readonly details?: unknown;

  constructor(message: string, code: number | string = "UEE_BRIDGE_ERROR", details?: unknown) {
    super(message);
    this.name = "UeeBridgeError";
    this.code = code;
    this.details = details;
  }
}

export function createJsonRpcRequest(
  method: string,
  params?: Record<string, unknown> | unknown[],
  id: string | number = 1,
): JsonRpcRequest {
  const req: JsonRpcRequest = { jsonrpc: "2.0", id, method };
  if (params !== undefined) {
    req.params = params;
  }
  return req;
}

export function parseJsonRpcResponse<T = unknown>(raw: string | JsonRpcResponse<T>): T {
  const parsed: JsonRpcResponse<T> =
    typeof raw === "string" ? (JSON.parse(raw) as JsonRpcResponse<T>) : raw;
  if (parsed.error) {
    throw new UeeBridgeError(parsed.error.message, parsed.error.code, parsed.error.data);
  }
  return parsed.result as T;
}

/**
 * Node.js / Bun host SDK supporting Standalone HTTP (`http://127.0.0.1:47821`)
 * and Embedded FFI/N-API native bridge modes.
 */
export class UeeHostBridge {
  readonly mode: UeeTransportMode;
  readonly baseUrl: string;
  private readonly authToken?: string;
  private readonly fetchImpl: typeof fetch;
  private readonly nativeBridge?: UeeNativeBridge;
  private readonly dataDir?: string;
  private handle: unknown = null;
  private nextId = 1;

  constructor(options: UeeNodeOptions = {}) {
    this.mode = options.mode ?? "http";
    this.baseUrl = (options.baseUrl ?? DEFAULT_STANDALONE_URL).replace(/\/+$/, "");
    this.authToken = options.authToken;
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch;
    this.nativeBridge = options.nativeBridge;
    this.dataDir = options.dataDir;
  }

  async initialize(dataDir?: string): Promise<void> {
    if (this.mode === "http") {
      return;
    }
    if (!this.nativeBridge) {
      throw new UeeBridgeError("nativeBridge is required when mode='ffi'", "MISSING_NATIVE_BRIDGE");
    }
    const abi = this.nativeBridge.abiVersion();
    if (abi !== EXPECTED_ABI_VERSION) {
      throw new UeeBridgeError(
        `ABI version mismatch: expected ${EXPECTED_ABI_VERSION}, got ${abi}`,
        "ABI_MISMATCH",
      );
    }
    const targetDir = dataDir ?? this.dataDir;
    if (!targetDir) {
      throw new UeeBridgeError("dataDir is required to initialize embedded FFI engine", "MISSING_DATA_DIR");
    }
    const handle = this.nativeBridge.create(targetDir);
    if (!handle) {
      throw new UeeBridgeError("uee_engine_create returned null handle", "INIT_FAILED");
    }
    this.handle = handle;
  }

  async health(): Promise<Record<string, unknown>> {
    if (this.mode === "ffi") {
      const bridge = this.requireFfiBridge();
      return JSON.parse(bridge.health(this.handle)) as Record<string, unknown>;
    }
    return this.httpRequest("GET", "/api/v1/health");
  }

  async getConfig(params: ConfigParams = {}): Promise<Record<string, unknown>> {
    if (this.mode === "ffi") {
      const bridge = this.requireFfiBridge();
      const raw = bridge.getConfig(
        this.handle,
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
    return this.httpRequest("GET", qs ? `/api/v1/config?${qs}` : "/api/v1/config");
  }

  async setConfig(
    key: string,
    value: unknown,
    params: Omit<ConfigParams, "key"> = {},
  ): Promise<Record<string, unknown>> {
    if (this.mode === "ffi") {
      const bridge = this.requireFfiBridge();
      const raw = bridge.setConfig(
        this.handle,
        params.scope ?? "host_application",
        params.scopeId ?? "host",
        params.namespace ?? "engine",
        key,
        JSON.stringify(value),
      );
      return JSON.parse(raw) as Record<string, unknown>;
    }
    return this.httpRequest("PUT", "/api/v1/config", {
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
    const req = createJsonRpcRequest(method, params, this.nextId++);
    if (this.mode === "ffi") {
      const bridge = this.requireFfiBridge();
      const raw = bridge.invokeRpc(this.handle, pluginId, JSON.stringify(req));
      return parseJsonRpcResponse<T>(raw);
    }
    const resp = await this.httpRequest<JsonRpcResponse<T>>("POST", "/api/v1/broker/invoke", {
      plugin_id: pluginId,
      request: req,
    });
    return parseJsonRpcResponse<T>(resp);
  }

  dispose(): void {
    if (this.mode === "ffi" && this.nativeBridge && this.handle) {
      this.nativeBridge.destroy(this.handle);
      this.handle = null;
    }
  }

  private requireFfiBridge(): UeeNativeBridge {
    if (!this.nativeBridge || !this.handle) {
      throw new UeeBridgeError("FFI bridge is not initialized", "NOT_INITIALIZED");
    }
    return this.nativeBridge;
  }

  private async httpRequest<T = Record<string, unknown>>(
    method: "GET" | "POST" | "PUT",
    path: string,
    body?: unknown,
  ): Promise<T> {
    if (!this.fetchImpl) {
      throw new UeeBridgeError("fetch implementation is unavailable", "NO_FETCH");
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
      throw new UeeBridgeError(`HTTP ${method} ${path} failed with status ${res.status}`, res.status);
    }
    return (await res.json()) as T;
  }
}
