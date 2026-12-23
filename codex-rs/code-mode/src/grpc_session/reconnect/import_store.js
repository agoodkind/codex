for (let entries; (entries = await tools.codex_store_transfer({})); ) {
  for (const [key, value] of entries) store(key, JSON.parse(value));
}
