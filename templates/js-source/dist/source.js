globalThis.__miyunaHandler = {
  invoke(operation, args) {
    switch (operation) {
      case "getMetadata":
        return {
          id: "example-js-source",
          name: "Example JS Source",
          version: "0.1.0",
          language: "en",
          mediaTypes: ["manga"],
          capabilities: {
            search: true,
            popular: true,
            latest: true,
            details: true,
            chapters: true,
            content: true
          }
        };
      case "search":
        return {
          items: [
            {
              id: "item-1",
              sourceId: "example-js-source",
              title: "Result for: " + ((args && args.query) || ""),
              mediaType: "manga"
            }
          ],
          hasNextPage: false
        };
      case "getPopular":
      case "getLatest":
        return { items: [], hasNextPage: false };
      case "getDetails":
        return {
          id: (args && args.id) || "item-1",
          sourceId: "example-js-source",
          title: "Example Title",
          mediaType: "manga",
          status: "ongoing"
        };
      case "getChapters":
        return [
          {
            id: "ch-1",
            mediaId: (args && args.mediaId) || "item-1",
            sourceId: "example-js-source",
            title: "Chapter 1",
            number: 1
          }
        ];
      case "getContent":
        return {
          type: "pages",
          pages: [{ index: 0, url: "https://api.example.com/pages/1.png" }]
        };
      default:
        throw new Error("Unsupported operation: " + operation);
    }
  }
};
