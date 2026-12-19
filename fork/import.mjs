// [ag] Import stable release snapshots and preserve fork workflows.
import { execFileSync } from "node:child_process";

export function git(...args) {
  return execFileSync("git", args, { encoding: "utf8" }).trimEnd();
}

export function versionOf(ref) {
  const subject = git("show", "-s", "--format=%s", ref);
  const match = /^Import OpenAI Codex rust-v(\d+\.\d+\.\d+)$/.exec(subject);
  if (!match) throw new Error("Cannot identify the upstream snapshot at " + ref);
  return match[1];
}

export function compareVersions(left, right) {
  const leftParts = left.split(".").map(Number);
  const rightParts = right.split(".").map(Number);

  for (const [index, part] of leftParts.entries()) {
    const difference = part - rightParts[index];
    if (difference !== 0) return difference;
  }
  return 0;
}

export function newerRelease(tag, current) {
  const match = /^rust-v(\d+\.\d+\.\d+)$/.exec(tag);
  if (!match) throw new Error(`Expected a stable OpenAI Codex tag, received ${tag}`);

  const version = match[1];
  if (compareVersions(version, current) > 0) return version;
}

export function importRelease(previous, version, source) {
  const commit = git("rev-parse", source + "^{commit}");
  const tree = git("rev-parse", commit + "^{tree}");
  const snapshot = git("commit-tree", tree, "-p", previous, "-m", "Import OpenAI Codex rust-v" + version,
    "-m", "Upstream-Commit: " + commit);
  if (git("rev-parse", snapshot + "^{tree}") !== tree) throw new Error("Upstream tree mismatch");
  return snapshot;
}

// [ag] A squash merge preserves the tree but does not preserve the snapshot parent.
const marker = "fork/upstream.txt";

export function recordsSnapshot(ref, snapshot) {
  return git("ls-tree", "--name-only", ref, "--", marker) === marker &&
    git("show", ref + ":" + marker) === snapshot;
}

export function includesSnapshot(ref, snapshot) {
  return recordsSnapshot(ref, snapshot) || git("merge-base", snapshot, ref) === snapshot;
}

export function squashArguments(url, pr) {
  if (pr.state !== "OPEN" || pr.isDraft || pr.mergeable !== "MERGEABLE" || pr.autoMergeRequest) return [];
  return ["pr", "merge", url, "--squash", "--auto", "--match-head-commit", pr.headRefOid];
}

// Use the previous upstream tree as the base even after GitHub squashes an import.
export function prepareCandidate(snapshot, main) {
  git("read-tree", snapshot);
  git("restore", "--source=" + main, "--staged", "--", ".github/workflows");
  const tree = git("write-tree");
  const version = versionOf(snapshot);
  const candidate = git("commit-tree", tree, "-p", snapshot, "-m", "Retain fork workflows for Codex " + version);
  let merged;
  try {
    merged = git("merge-tree", "--write-tree", "--merge-base=" + snapshot + "^", main, candidate);
  } catch (error) {
    if (error.status !== 1) throw error;
    // Do not publish conflict markers or enable automatic merging for this candidate.
    console.error(error.stdout);
    return candidate;
  }
  git("read-tree", merged);
  const blob = execFileSync("git", ["hash-object", "-w", "--stdin"], {
    input: snapshot + "\n", encoding: "utf8"
  }).trim();
  git("update-index", "--add", "--cacheinfo", "100644," + blob + "," + marker);
  return git("commit-tree", git("write-tree"), "-p", main, "-m", "Import OpenAI Codex " + version);
}
