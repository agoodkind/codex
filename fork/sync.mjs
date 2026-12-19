// [ag] Open and monitor the next upstream integration PR.
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import {
  git, importRelease, includesSnapshot, nextRelease, prepareCandidate, recordsSnapshot,
  squashArguments, versionOf
} from "./import.mjs";
import { repository } from "./status.mjs";

const runUrl = `https://github.com/${repository}/actions/runs/${process.env.GITHUB_RUN_ID}`;

function gh(...args) {
  return execFileSync("gh", args, { encoding: "utf8" }).trim();
}

function queueStatus(update) {
  const pull = update.url?.match(/\/pull\/(\d+)$/);
  if (pull) update.lookup = `pulls/${pull[1]}`;

  appendFileSync(process.env.GITHUB_OUTPUT, `update=${JSON.stringify(update)}\n`);
}

function upcoming(current) {
  for (let limit = 30; ; limit *= 2) {
    const releases = JSON.parse(gh("release", "list", "--repo", "openai/codex",
      "--exclude-drafts", "--exclude-pre-releases", "--limit", String(limit), "--json", "tagName"));
    if (releases.some(item => item.tagName === "rust-v" + current)) return nextRelease(releases, current);
    if (releases.length < limit) throw new Error("Cannot locate the last imported release");
  }
}

function openRequest(version, snapshot) {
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
  const args = ["--repo", repository, "--base", "main", "--head", branch];
  const [pull] = JSON.parse(gh("pr", "list", ...args, "--state", "all", "--json", "url,state"));
  if (pull && pull.state !== "OPEN") throw new Error("Check closed integration request " + pull.url);
  return pull?.url ?? gh("pr", "create", ...args, "--title", "Import OpenAI Codex " + version,
    "--body", "Merge the verified upstream release snapshot and retain the fork workflows.");
}

function monitor(version, url, snapshot) {
  const pr = JSON.parse(gh("pr", "view", url, "--json", "mergeable,mergeStateStatus,headRefOid,autoMergeRequest,state,isDraft"));
  if (pr.state === "MERGED") return;
  const resolved = recordsSnapshot(pr.headRefOid, snapshot);
  if (resolved && pr.mergeStateStatus === "BEHIND" && pr.mergeable === "MERGEABLE") {
    gh("pr", "update-branch", url, "--rebase");
    queueStatus({
      upstream: version,
      state: "integrating",
      detail: "Checking the updated branch",
      url,
    });
    return;
  }
  const checks = execFileSync("gh", [
    "pr", "view", url,
    "--json", "statusCheckRollup",
  ], {
    encoding: "utf8",
    env: { ...process.env, GH_TOKEN: process.env.CHECKS_TOKEN },
  });
  const rules = JSON.parse(process.env.MAIN_RULES);
  const required = new Set();
  for (const rule of rules) {
    if (rule.type !== "required_status_checks") continue;
    for (const check of rule.parameters.required_status_checks) {
      required.add(check.context);
    }
  }
  const failures = ["FAILURE", "ERROR", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED"];
  const failed = JSON.parse(checks).statusCheckRollup.some(item =>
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
    skipUnchanged: true,
  });
}

if (process.env.GITHUB_REF !== "refs/heads/main") {
  throw new Error("Run synchronization on the fork default branch");
}
const previous = git("rev-parse", "origin/upstream");
let version = versionOf(previous);
try {
  const integrated = includesSnapshot("origin/main", previous);
  let snapshot = previous;
  if (integrated) {
    const next = upcoming(version);
    if (!next) {
      queueStatus({
        upstream: version,
        state: "published",
        recover: true,
        lookup: "releases/latest",
      });
      process.exit(0);
    }
    version = next;
    git("fetch", "--no-tags", "--depth=1", "https://github.com/openai/codex.git", "refs/tags/rust-v" + version);
    snapshot = importRelease(previous, version, "FETCH_HEAD");
  }
  monitor(version, openRequest(version, snapshot), snapshot);
} catch (error) {
  queueStatus({
    upstream: version,
    state: "blocked",
    detail: "Import failed. Check the synchronization run",
    url: runUrl,
  });
  throw error;
}
