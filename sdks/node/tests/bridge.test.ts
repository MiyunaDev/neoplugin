import { describe, expect, it } from "bun:test";
import {
  DEFAULT_STANDALONE_URL,
  EXPECTED_ABI_VERSION,
  UeeBridgeError,
  UeeHostBridge,
  createJsonRpcRequest,
  parseJsonRpcResponse,
  type UeeNativeBridge,
} from "../src/index";

describe("UeeHostBridge (Node/Bun SDK)", () => {
  it("formats JSON-RPC 2.0 requests and parses responses", () => {
    const req = createJsonRpcRequest("broker.getCapabilities", { verbose: true }, 42);
    expect(req).toEqual({
      jsonrpc: "2.0",
      id: 42,
      method: "broker.getCapabilities",
      params: { verbose: true },
    });

    const result = parseJsonRpcResponse<{ capabilities: string[] }>({
      jsonrpc: "2.0",
      id: 42,
      result: { capabilities: ["storage.local", "source.media"] },
    });
    expect(result.capabilities).toEqual(["storage.local", "source.media"]);
  });

  it("throws UeeBridgeError on JSON-RPC error payloads", () => {
    expect(() =>
      parseJsonRpcResponse(
        JSON.stringify({
          jsonrpc: "2.0",
          id: 1,
          error: { code: -32601, message: "Method not found" },
        }),
      ),
    ).toThrow(UeeBridgeError);
  });

  it("uses standalone HTTP endpoint http://127.0.0.1:47821 by default", async () => {
    const calls: Array<{ url: string; method: string; headers?: HeadersInit; body?: string }> = [];
    const mockFetch = (async (input: string | URL | Request, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input.toString();
      calls.push({
        url,
        method: init?.method ?? "GET",
        headers: init?.headers,
        body: typeof init?.body === "string" ? init.body : undefined,
      });

      if (url.endsWith("/api/v1/health")) {
        return new Response(JSON.stringify({ engine: "HEALTHY" }), { status: 200 });
      }
      return new Response(
        JSON.stringify({
          jsonrpc: "2.0",
          id: 1,
          result: { ok: true },
        }),
        { status: 200 },
      );
    }) as typeof fetch;

    const bridge = new UeeHostBridge({ fetchImpl: mockFetch, authToken: "secret-token" });
    expect(bridge.baseUrl).toBe(DEFAULT_STANDALONE_URL);

    const health = await bridge.health();
    expect(health).toEqual({ engine: "HEALTHY" });

    const rpcResult = await bridge.invokeRpc<{ ok: boolean }>(
      "org.miyunadev.host",
      "broker.getCapabilities",
    );
    expect(rpcResult).toEqual({ ok: true });
    expect(calls[0]?.url).toBe("http://127.0.0.1:47821/api/v1/health");
    expect((calls[0]?.headers as Record<string, string>)?.Authorization).toBe("Bearer secret-token");
    expect(calls[1]?.url).toBe("http://127.0.0.1:47821/api/v1/broker/invoke");
    expect(JSON.parse(calls[1]?.body ?? "{}")).toEqual({
      plugin_id: "org.miyunadev.host",
      request: {
        jsonrpc: "2.0",
        id: 1,
        method: "broker.getCapabilities",
      },
    });
  });

  it("propagates HTTP status errors as UeeBridgeError", async () => {
    const mockFetch = (async () => new Response("Internal Error", { status: 500 })) as typeof fetch;
    const bridge = new UeeHostBridge({ fetchImpl: mockFetch });
    await expect(bridge.health()).rejects.toThrow(UeeBridgeError);
  });

  it("supports embedded FFI bridge lifecycle, config, and RPC", async () => {
    let destroyed = false;
    const nativeBridge: UeeNativeBridge = {
      abiVersion: () => EXPECTED_ABI_VERSION,
      create: (dir) => ({ dir }),
      health: () => JSON.stringify({ engine: "HEALTHY" }),
      getConfig: (_h, _s, _sid, _ns, key) =>
        JSON.stringify({ ok: true, value: key === "theme" ? "dark" : {} }),
      setConfig: (_h, _s, _sid, _ns, _key, _val) =>
        JSON.stringify({ ok: true, revision: 1 }),
      invokeRpc: (_h, pluginId, rpcJson) => {
        const req = JSON.parse(rpcJson);
        return JSON.stringify({
          jsonrpc: "2.0",
          id: req.id,
          result: { pluginId, method: req.method },
        });
      },
      destroy: () => {
        destroyed = true;
      },
    };

    const bridge = new UeeHostBridge({
      mode: "ffi",
      dataDir: "/tmp/uee-test",
      nativeBridge,
    });
    await bridge.initialize();

    expect(await bridge.health()).toEqual({ engine: "HEALTHY" });
    expect(await bridge.setConfig("theme", "dark")).toEqual({ ok: true, revision: 1 });
    expect(await bridge.getConfig({ key: "theme" })).toEqual({ ok: true, value: "dark" });
    expect(await bridge.invokeRpc("com.example.ext", "source.search", { query: "test" })).toEqual({
      pluginId: "com.example.ext",
      method: "source.search",
    });

    bridge.dispose();
    expect(destroyed).toBe(true);
  });

  it("rejects mismatched ABI version on embedded FFI initialize", async () => {
    const bridge = new UeeHostBridge({
      mode: "ffi",
      dataDir: "/tmp/uee-test",
      nativeBridge: {
        abiVersion: () => 0x0002_0000,
        create: () => ({}),
        health: () => "{}",
        getConfig: () => "{}",
        setConfig: () => "{}",
        invokeRpc: () => "{}",
        destroy: () => {},
      },
    });
    await expect(bridge.initialize()).rejects.toThrow(UeeBridgeError);
  });
});
