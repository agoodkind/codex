for (const [key, value] of await tools.codex_store_transfer({})) {
  store(key, JSON.parse(value));
}
