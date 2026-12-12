import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { git, importRelease, nextRelease, prepareCandidate, versionOf } from "./import.mjs";

test("ag_select_the_next_stable_release_in_numeric_order", () => {
  const tags = ["rust-v0.10.0", "rust-v0.9.0", "rust-v0.8.9-alpha.2", "other"];
  const releases = tags.map(tag_name => ({ tag_name }));
  releases.push({ tag_name: "rust-v0.8.10", prerelease: true });
  assert.equal(nextRelease(releases, "0.8.9"), "0.9.0");
  assert.equal(nextRelease(releases, "0.10.0"), undefined);
});

test("ag_import_exact_snapshots_and_preserve_fork_code_without_concealing_conflicts", t => {
  const initial = process.cwd();
  const dir = mkdtempSync(join(tmpdir(), "codex-import-"));
  t.after(() => {
    process.chdir(initial);
    rmSync(dir, { recursive: true });
  });
  process.chdir(dir);
  git("init", "-q");
  if (process.env.GITHUB_ACTIONS === "true") {
    git("config", "user.name", "Integration test");
    git("config", "user.email", "test@example.invalid");
  }

  function commit(subject, ...parents) {
    git("add", ".");
    return git("commit-tree", git("write-tree"), ...parents, "-m", subject);
  }
  mkdirSync(".github/workflows", { recursive: true });
  writeFileSync(".github/workflows/release.yml", "original");
  writeFileSync("version", "1");
  writeFileSync("composer", "base");
  const previous = commit("Import OpenAI Codex rust-v1.0.0");
  writeFileSync(".github/workflows/release.yml", "custom");
  writeFileSync("composer", "suggestions");
  const main = commit("Customize the composer", "-p", previous);
  writeFileSync("composer", "base");
  writeFileSync(".github/workflows/release.yml", "new upstream");
  writeFileSync(".github/workflows/additional.yml", "unrelated workflow");
  writeFileSync("version", "2");
  const tag = commit("Publish the next release");
  const vendor = importRelease(previous, "1.0.1", tag);
  assert.equal(versionOf(vendor), "1.0.1");
  assert.equal(git("rev-parse", vendor + "^{tree}"), git("rev-parse", tag + "^{tree}"));
  assert.throws(() => importRelease(vendor, "1.0.1", tag), /advance/);
  const candidate = prepareCandidate(vendor, main);
  assert.equal(git("merge-base", main, candidate), main);
  assert.equal(git("merge-base", vendor, candidate), vendor);
  const merged = git("merge-tree", "--write-tree", main, candidate);
  assert.equal(git("show", merged + ":composer"), "suggestions");
  assert.equal(git("show", merged + ":version"), "2");
  assert.equal(git("rev-parse", merged + ":.github/workflows"), git("rev-parse", main + ":.github/workflows"));
  git("read-tree", tag);
  writeFileSync("composer", "conflict");
  const changed = commit("Change the same line upstream");
  const conflicting = prepareCandidate(importRelease(previous, "1.0.2", changed), main);
  assert.throws(() => git("merge-tree", "--write-tree", main, conflicting),
    error => error.status === 1 && error.stdout.includes("CONFLICT"));
});
