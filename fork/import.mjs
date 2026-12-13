// [ag] Import stable release snapshots and preserve fork workflows.
import { execFileSync } from "node:child_process";
import { compareVersions } from "./status.mjs";

export function git(...args) {
  return execFileSync("git", args, { encoding: "utf8" }).trimEnd();
}

export function versionOf(ref) {
  const subject = git("show", "-s", "--format=%s", ref);
  const match = /^Import OpenAI Codex rust-v(\d+\.\d+\.\d+)$/.exec(subject);
  if (!match) throw new Error("Cannot identify the upstream snapshot at " + ref);
  return match[1];
}

export function nextRelease(releases, current) {
  const versions = releases
    .filter(item => /^rust-v\d+\.\d+\.\d+$/.test(item.tagName))
    .map(item => item.tagName.slice(6))
    .filter(version => compareVersions(version, current) > 0);
  return versions.sort(compareVersions)[0];
}

export function importRelease(previous, version, source) {
  if (compareVersions(version, versionOf(previous)) <= 0) throw new Error("Release must advance upstream");
  const commit = git("rev-parse", source + "^{commit}");
  const tree = git("rev-parse", commit + "^{tree}");
  const snapshot = git("commit-tree", tree, "-p", previous, "-m", "Import OpenAI Codex rust-v" + version,
    "-m", "Upstream-Commit: " + commit);
  if (git("rev-parse", snapshot + "^{tree}") !== tree) throw new Error("Upstream tree mismatch");
  return snapshot;
}

// Keep the vendor snapshot exact. Only the PR branch replaces upstream workflows.
export function prepareCandidate(snapshot, main) {
  git("read-tree", snapshot);
  git("restore", "--source=" + main, "--staged", "--", ".github/workflows");
  const tree = git("write-tree");
  const candidate = git("commit-tree", tree, "-p", snapshot, "-m", "Retain fork workflows for Codex " + versionOf(snapshot));
  let merged;
  try {
    merged = git("merge-tree", "--write-tree", main, candidate);
  } catch (error) {
    if (error.status !== 1) throw error;
    // Leave the conflict visible on the PR for manual resolution.
    console.error(error.stdout);
    return candidate;
  }
  return git("commit-tree", merged, "-p", main, "-p", candidate, "-m", "Merge Codex " + versionOf(snapshot));
}
