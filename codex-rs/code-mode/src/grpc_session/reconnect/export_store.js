const keys = new Set();
for (let slot = 0; slot < SLOTS; slot++) {
  for (let index = 0, chunk; (chunk = load(`codex-stored-keys:${slot}:${index}`)); index++) {
    chunk.forEach((key) => keys.add(key));
  }
}
let entries = [];
let size = 0;
for (const key of keys) {
  const value = JSON.stringify(load(key));
  entries.push([key, value]);
  size += key.length + value.length;
  if (size >= 4 * 1024 * 1024) {
    await tools.codex_store_transfer({ entries });
    entries = [];
    size = 0;
  }
}
if (entries.length > 0) await tools.codex_store_transfer({ entries });
