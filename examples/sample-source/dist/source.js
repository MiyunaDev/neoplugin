globalThis.__miyunaHandler = {
  invoke(operation, args) {
    switch (operation) {
      case "getMetadata":
        return { id: "org.miyunadev.sample-source", name: "Sample Media Source", lang: "en", contentType: "manga" };
      case "search":
        return {
          items: [{ id: "item-1", title: "Miyuna Chronicles: " + ((args && args.query) || ""), cover: "" }],
          hasNextPage: false
        };
      case "getPopular":
      case "getLatest":
        return { items: [{ id: "item-1", title: "Miyuna Chronicles" }], hasNextPage: false };
      case "getDetails":
        return { id: (args && args.id) || "item-1", title: "Miyuna Chronicles", status: "ongoing" };
      case "getChapters":
        return [{ id: "ch-1", title: "Chapter 1", number: 1 }];
      case "getContent":
        return { pages: ["https://api.example.com/page1.png"] };
      default:
        throw new Error("Unsupported source operation: " + operation);
    }
  }
};
