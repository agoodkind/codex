import assert from "node:assert/strict";

export function identity(row) {
  const [pid, start, bin] = row.split("\t");
  assert(start && bin, "Missing process identity");
  return { pid: Number(pid), start, bin };
}

export function checkIdentity(installed, selected) {
  assert.equal(installed.dev, selected.dev);
  assert.equal(
    installed.ino,
    selected.ino,
    "CLI and daemon must share one file",
  );
}

export function checkVersions(status, version, legacy) {
  assert.equal(status.status, "running");
  assert.equal(status.managedCodexVersion, version);
  if (!legacy) {
    assert.equal(status.cliVersion, version);
    assert.equal(status.appServerVersion, version);
  }
  assert(!status.handoff);
}

export function cutoverDuration(result, previous, replacement, exitMs) {
  assert.equal(result.sourcePid, previous.pid);
  assert.equal(result.successorPid, replacement.pid);
  assert.equal(result.outcome, "completed");
  assert.notEqual(previous.pid, replacement.pid);
  assert(
    Number.isSafeInteger(result.cutoverStartedMs),
    "Missing verified cutover time",
  );
  return exitMs - result.cutoverStartedMs;
}
