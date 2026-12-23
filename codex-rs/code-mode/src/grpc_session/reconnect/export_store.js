const sent = new Set();
for (const token of TOKENS) {
  for (const key of load(`codex-stored-keys:${token}`) ?? []) {
    if (sent.has(key)) continue;
    sent.add(key);
    await tools.codex_store_transfer({ key, value: JSON.stringify(load(key)) });
  }
}
