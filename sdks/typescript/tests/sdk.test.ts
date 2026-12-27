import { describe, expect, it } from "bun:test";
import {
  defineSource,
  EXTENSION_API_VERSION,
  type Chapter,
  type Content,
  type ExtensionSource,
  type Media,
  type MediaDetail,
  type PaginatedResult,
  type SourceMetadata,
} from "../src/index.ts";
import {
  assertValidMedia,
  assertValidMetadata,
  createSourceTest,
} from "../src/testing.ts";

class DemoSource implements ExtensionSource {
  async getMetadata(): Promise<SourceMetadata> {
    return {
      id: "demo-source",
      name: "Demo Source",
      mediaTypes: ["manga"],
      capabilities: {
        search: true,
        popular: false,
        latest: false,
        details: true,
        chapters: true,
        content: true,
      },
    };
  }

  async search(req: { query: string }): Promise<PaginatedResult<Media>> {
    return {
      items: [
        {
          id: "m1",
          sourceId: "demo-source",
          title: `Result: ${req.query}`,
          mediaType: "manga",
        },
      ],
      hasNextPage: false,
    };
  }

  async getDetails(id: string): Promise<MediaDetail> {
    return {
      id,
      sourceId: "demo-source",
      title: "Demo Title",
      mediaType: "manga",
    };
  }

  async getChapters(mediaId: string): Promise<Chapter[]> {
    return [{ id: "ch1", mediaId, sourceId: "demo-source", title: "Ch 1", number: 1 }];
  }

  async getContent(): Promise<Content> {
    return { type: "pages", pages: [{ index: 0, url: "https://example.com/1.png" }] };
  }
}

describe("@uee/sdk & @uee/testing", () => {
  it("exposes API version and registers source handler via defineSource", async () => {
    expect(EXTENSION_API_VERSION).toBe("1.0.0");
    defineSource(new DemoSource());
    const handler = (globalThis as Record<string, { invoke: (op: string, args?: unknown) => Promise<unknown> }>).__miyunaHandler;
    expect(handler).toBeDefined();
    const meta = (await handler.invoke("getMetadata")) as SourceMetadata;
    expect(meta.id).toBe("demo-source");
  });

  it("runs source tests with MockHost services", async () => {
    const harness = createSourceTest(DemoSource);
    await harness.run(async ({ source, host, ctx }) => {
      host.http.stub("https://api.example.com/data", {
        status: 200,
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ ok: true }),
      });
      host.permissions.grant("network.fetch");
      host.permissions.assertGranted("network.fetch");

      const resp = await host.http.fetch("https://api.example.com/data");
      expect(resp.status).toBe(200);

      await host.storage.set("cursor", { page: 1 });
      expect(await host.storage.get<{ page: number }>("cursor")).toEqual({ page: 1 });

      const meta = await source.getMetadata(ctx);
      assertValidMetadata(meta);

      const results = await source.search({ query: "miyuna" }, ctx);
      expect(results.items.length).toBe(1);
      assertValidMedia(results.items[0]);
    });
  });
});
