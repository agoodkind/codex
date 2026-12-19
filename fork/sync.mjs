// [ag] Import GitHub's latest stable Codex release and monitor integration.
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import {
  git, importRelease, includesSnapshot, newerRelease, prepareCandidate, recordsSnapshot,
  squashArguments, versionOf
} from "./import.mjs";

function gh(...args) {
  return execFileSync("gh", args, { encoding: "utf8" }).trim();
}

function output(key, value) {
  appendFileSync(process.env.GITHUB_OUTPUT, `${key}=${value}\n`);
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
    const update = { upstream: version, url, pull, state, detail, skipUnchanged };
    output("update", JSON.stringify(update));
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
  const current = versionOf(previous);
  if (!includesSnapshot("origin/main", previous)) {
    output("version", current);
    return prepareBranch(current, previous);
  }

  const tag = process.env.UPSTREAM_TAG;
  const version = newerRelease(tag, current);
  if (!version) return;

  output("version", version);
  git(
    "fetch",
    "--no-tags",
    "--depth=1",
    "https://github.com/openai/codex.git",
    `refs/tags/${tag}`,
  );
  const snapshot = importRelease(previous, version, "FETCH_HEAD");
  prepareBranch(version, snapshot);
}

if (process.argv[2] === "monitor") {
  monitor(process.env.UPSTREAM);
} else {
  prepare();
}
