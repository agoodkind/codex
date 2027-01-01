export type Snapshot = {
  spelling: string;
  bytes: Buffer;
  mode: number;
  version: string;
} | null;

export type NameSemantics = { ignoresCase: boolean; normalizes: boolean };

// Use Unicode simple case folding so a single letter cannot expand into two.
export function sameIgnoringCase(a: string, b: string) {
  return new RegExp("^" + a.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "$", "iu").test(b);
}

export function isDirectChild(name: string) {
  return !(
    !name ||
    name === "." ||
    name === ".." ||
    /[\\/:]/.test(name) ||
    (process.platform === "win32" && /[. ]$|^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\.|$)/i.test(name))
  );
}

export function sameContents(a: Snapshot, b: Snapshot): boolean {
  return a && b
    ? a.spelling === b.spelling && a.mode === b.mode && a.bytes.equals(b.bytes)
    : a === b;
}

export function matchesCheckpoint(current: Snapshot | undefined, expected: Snapshot): boolean {
  return (
    current !== undefined &&
    current?.version === expected?.version &&
    sameContents(current, expected)
  );
}
