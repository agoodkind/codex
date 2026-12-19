// [ag] Open and monitor the next upstream integration PR.
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import {
  git, importRelease, includesSnapshot, nextRelease, prepareCandidate, recordsSnapshot,
  squashArguments, versionOf
} from "./import.mjs";

function gh(...args) {
  return execFileSync("gh", args, { encoding: "utf8" }).trim();
}

function output(key, value) {
  appendFileSync(process.env.GITHUB_OUTPUT, `${key}=${value}\n`);
}

function queueStatus(update) {
  output("update", JSON.stringify(update));
}

function upcoming(current) {
  for (let limit = 30; ; limit *= 2) {
    const releases = JSON.parse(gh("release", "list", "--repo", "openai/codex",
      "--exclude-drafts", "--exclude-pre-releases", "--limit", String(limit), "--json", "tagName"));
    if (releases.some(item => item.tagName === "rust-v" + current)) return nextRelease(releases, current);
    if (releases.length < limit) throw new Error("Cannot locate the last imported release");
  }
}

function prepareBranch(version, snapshot) {
  const branch = "integrate/" + version;
  const remote = "refs/heads/" + branch;
  const existing = git("ls-remote", "origin", remote);
  if (!existing) {
    const candidate = prepareCandidate(snapshot, "origin/main");
    git("push", "--atomic", "origin", snapshot + ":refs/heads/upstream", candidate + ":" + remote);
  } else {
    git("fetch", "origin", remote);
    if (!includesSnapshot("FETCH_HEAD", snapshot)) {
      throw new Error("The integration branch does not include the expected upstream snapshot");
    }
  }
  output("snapshot", snapshot);
  output("branch", branch);
}

function readPull(command, url, ...args) {
  const result = execFileSync("gh", ["pr", command, url, ...args], {
    encoding: "utf8",
    env: { ...process.env, GH_TOKEN: process.env.CHECKS_TOKEN },
    stdio: "pipe",
  });
  return JSON.parse(result);
}

function requiredCheckFailed(url) {
  try {
    const checks = readPull("checks", url, "--required", "--json", "bucket");
    return checks.some(check => check.bucket === "fail" || check.bucket === "cancel");
  } catch (error) {
    // GitHub CLI exits before writing JSON when checks have yet to start.
    if (/^no (required )?checks reported on /.test(error.stderr)) return false;
    throw error;
  }
}

function monitor(version) {
  const pull = Number(process.env.PULL_NUMBER);
  const url = `https://github.com/${process.env.GITHUB_REPOSITORY}/pull/${pull}`;
  const fields = [
    "mergeable",
    "mergeStateStatus",
    "headRefOid",
    "autoMergeRequest",
    "state",
    "isDraft",
  ];
  const pr = readPull("view", url, "--json", fields.join(","));
  if (pr.state === "MERGED") return;
  if (pr.state === "CLOSED") throw new Error(`Check closed integration request ${url}`);

  function report(state, detail, skipUnchanged = true) {
    queueStatus({ upstream: version, url, pull, state, detail, skipUnchanged });
  }

  if (
    pr.mergeable === "CONFLICTING" ||
    !recordsSnapshot(pr.headRefOid, process.env.SNAPSHOT)
  ) {
    return report("blocked", "Git found a merge conflict");
  }

  if (pr.mergeStateStatus === "BEHIND" && pr.mergeable === "MERGEABLE") {
    gh("pr", "update-branch", url, "--rebase");
    return report("integrating", "Checking the updated branch", false);
  }

  const args = squashArguments(url, pr);
  if (args.length) gh(...args);

  if (requiredCheckFailed(url)) return report("blocked", "A required check failed");
  report("integrating", "Checking the update");
}

function prepare() {
  const previous = git("rev-parse", "origin/upstream");
  let version = versionOf(previous);
  try {
    if (!includesSnapshot("origin/main", previous)) {
      return prepareBranch(version, previous);
    }

    const next = upcoming(version);
    if (!next) {
      return queueStatus({
        upstream: version,
        state: "published",
        recover: true,
        lookup: "releases/latest",
      });
    }

    version = next;
    git(
      "fetch",
      "--no-tags",
      "--depth=1",
      "https://github.com/openai/codex.git",
      `refs/tags/rust-v${version}`,
    );
    const snapshot = importRelease(previous, version, "FETCH_HEAD");
    prepareBranch(version, snapshot);
  } finally {
    output("version", version);
  }
}

if (process.argv[2] === "monitor") {
  monitor(process.env.UPSTREAM);
} else {
  prepare();
}
