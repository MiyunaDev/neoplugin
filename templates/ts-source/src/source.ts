import type {
  Chapter,
  Content,
  ExtensionSource,
  MediaDetail,
  PaginatedResult,
  RequestContext,
  SearchRequest,
  SourceMetadata,
  Media,
} from "@uee/sdk";

export default class ExampleTsSource implements ExtensionSource {
  async getMetadata(): Promise<SourceMetadata> {
    return {
      id: "example-ts-source",
      name: "Example TS Source",
      version: "0.1.0",
      language: "en",
      mediaTypes: ["manga"],
      capabilities: {
        search: true,
        popular: true,
        latest: true,
        details: true,
        chapters: true,
        content: true,
      },
    };
  }

  async search(request: SearchRequest, _ctx?: RequestContext): Promise<PaginatedResult<Media>> {
    return {
      items: [
        {
          id: "item-1",
          sourceId: "example-ts-source",
          title: `Result for: ${request.query}`,
          mediaType: "manga",
        },
      ],
      hasNextPage: false,
    };
  }

  async getPopular(page = 1): Promise<PaginatedResult<Media>> {
    return { items: [], hasNextPage: false, page };
  }

  async getLatest(page = 1): Promise<PaginatedResult<Media>> {
    return { items: [], hasNextPage: false, page };
  }

  async getDetails(mediaId: string): Promise<MediaDetail> {
    return {
      id: mediaId,
      sourceId: "example-ts-source",
      title: "Example Title",
      mediaType: "manga",
      status: "ongoing",
    };
  }

  async getChapters(mediaId: string): Promise<Chapter[]> {
    return [
      {
        id: "ch-1",
        mediaId,
        sourceId: "example-ts-source",
        title: "Chapter 1",
        number: 1,
      },
    ];
  }

  async getContent(_chapterId: string): Promise<Content> {
    return {
      type: "pages",
      pages: [{ index: 0, url: "https://api.example.com/pages/1.png" }],
    };
  }
}
