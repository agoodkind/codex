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

function monitor(version) {
  const snapshot = process.env.SNAPSHOT;
  const pull = Number(process.env.PULL_NUMBER);
  const url = `https://github.com/${process.env.GITHUB_REPOSITORY}/pull/${pull}`;
  const fields = [
    "mergeable",
    "mergeStateStatus",
    "headRefOid",
    "autoMergeRequest",
    "state",
    "isDraft",
    "statusCheckRollup",
  ];
  const response = execFileSync("gh", [
    "pr", "view", url,
    "--json", fields.join(","),
  ], {
    encoding: "utf8",
    env: { ...process.env, GH_TOKEN: process.env.CHECKS_TOKEN },
  });
  const pr = JSON.parse(response);
  if (pr.state === "MERGED") return;
  if (pr.state === "CLOSED") throw new Error(`Check closed integration request ${url}`);
  const resolved = recordsSnapshot(pr.headRefOid, snapshot);
  if (resolved && pr.mergeStateStatus === "BEHIND" && pr.mergeable === "MERGEABLE") {
    gh("pr", "update-branch", url, "--rebase");
    queueStatus({
      upstream: version,
      state: "integrating",
      detail: "Checking the updated branch",
      url,
      pull,
    });
    return;
  }
  const rules = JSON.parse(process.env.MAIN_RULES);
  const required = new Set();
  for (const rule of rules) {
    if (rule.type !== "required_status_checks") continue;
    for (const check of rule.parameters.required_status_checks) {
      required.add(check.context);
    }
  }
  const failures = ["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED"];
  const failed = pr.statusCheckRollup.some(item =>
    required.has(item.name ?? item.context) &&
    failures.includes(item.conclusion ?? item.state)
  );

  let state = "integrating";
  let detail = "Checking the update";
  if (!resolved || pr.mergeable === "CONFLICTING" || failed) {
    state = "blocked";
    detail = failed ? "A required check failed" : "Git found a merge conflict";
  }
  const args = squashArguments(url, pr);
  if (state === "integrating" && args.length) gh(...args);

  queueStatus({
    upstream: version,
    state,
    detail,
    url,
    pull,
    skipUnchanged: true,
  });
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
