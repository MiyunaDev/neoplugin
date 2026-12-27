globalThis.__miyunaHandler = {
  invoke(operation, args) {
    if (operation === "sync") {
      const last = miyuna.broker.invoke("storage.local", "getItem", { key: "syncCount" });
      const nextCount = ((last && last.value) || 0) + 1;
      miyuna.broker.invoke("storage.local", "setItem", { key: "syncCount", value: nextCount });
      return { synced: true, count: nextCount, target: (args && args.target) || "default" };
    }
    throw new Error("Unsupported worker operation: " + operation);
  }
};
