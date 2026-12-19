// [ag] Exercise the same Git operations as a sync job in a disposable repository.
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { git, includesSnapshot, newerRelease, prepareCandidate, recordsSnapshot, squashArguments } from "./import.mjs";

test("imports jump to the latest stable tag and skip current or older versions", () => {
  assert.equal(newerRelease("rust-v1.10.0", "1.7.0"), "1.10.0");
  assert.equal(newerRelease("rust-v1.10.0", "1.10.0"), undefined);
  assert.equal(newerRelease("rust-v1.9.0", "1.10.0"), undefined);
});

function commit(parent, subject, changes) {
  if (parent) git("read-tree", parent);
  for (const [path, value] of Object.entries(changes)) {
    writeFileSync(path, value + "\n");
    git("add", "--", path);
  }
  return git("commit-tree", git("write-tree"), ...parent ? ["-p", parent] : [], "-m", subject);
}

test("two squash imports use the previous vendor tree and retain fork changes", t => {
  const cwd = process.cwd();
  const dir = mkdtempSync(join(tmpdir(), "codex-sync-"));
  t.after(() => {
    process.chdir(cwd);
    rmSync(dir, { recursive: true });
  });
  process.chdir(dir);
  git("init", "--quiet");
  git("config", "user.name", "Codex sync test");
  git("config", "user.email", "sync@example.invalid");
  const workflow = ".github/workflows/check.yml";
  mkdirSync(".github/workflows", { recursive: true });
  const first = commit(null, "Import OpenAI Codex rust-v1.0.0", {
    [workflow]: "vendor", version: "1.0.0", settings: "initial"
  });
  const fork = commit(first, "Customize the fork", { [workflow]: "fork", custom: "keep" });
  assert.ok(includesSnapshot(fork, first));
  const second = commit(first, "Import OpenAI Codex rust-v1.1.0", {
    [workflow]: "vendor-2", version: "1.1.0", settings: "updated"
  });
  const proposed = prepareCandidate(second, fork);
  assert.equal(git("show", "-s", "--format=%P", proposed), fork);
  const squash = git("commit-tree", proposed + "^{tree}", "-p", fork, "-m", "Squash the first import");
  assert.notEqual(git("merge-base", squash, second), second);
  assert.ok(includesSnapshot(squash, second));
  const main = commit(squash, "Change the imported setting", { settings: "local" });
  const third = commit(second, "Import OpenAI Codex rust-v1.2.0", { version: "1.2.0" });
  assert.ok(!includesSnapshot(main, third));
  const next = prepareCandidate(third, main);
  assert.ok(recordsSnapshot(next, third));
  assert.equal(git("show", "-s", "--format=%P", next), main);
  assert.equal(git("show", next + ":settings"), "local");
  assert.equal(git("show", next + ":version"), "1.2.0");
  assert.equal(git("show", next + ":custom"), "keep");
  assert.equal(git("show", next + ":" + workflow), "fork");
  assert.equal(git("show", third + ":" + workflow), "vendor-2");
  const conflicting = commit(second, "Import OpenAI Codex rust-v1.2.1", { settings: "vendor" });
  const unresolved = prepareCandidate(conflicting, main);
  assert.ok(!recordsSnapshot(unresolved, conflicting));
  assert.ok(includesSnapshot(unresolved, conflicting));
});

test("automatic squash targets only the reviewed head of a mergeable pull request", () => {
  const pr = { state: "OPEN", mergeable: "MERGEABLE", headRefOid: "reviewed" };
  assert.deepEqual(squashArguments("url", pr),
    ["pr", "merge", "url", "--squash", "--auto", "--match-head-commit", "reviewed"]);
  for (const change of [{ mergeable: "UNKNOWN" }, { mergeable: "CONFLICTING" },
    { state: "CLOSED" }, { isDraft: true }, { autoMergeRequest: {} }]) {
    assert.deepEqual(squashArguments("url", { ...pr, ...change }), []);
  }
});
