// [ag] Import GitHub's latest stable Codex release and monitor integration.
import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import {
  conflictFiles, git, importRelease, newerRelease, prepareCandidate, recordsSnapshot,
  squashArguments, versionOf
} from "./import.mjs";

const { CHECKS_TOKEN, GH_TOKEN } = process.env;

function gh(token, ...args) {
  return execFileSync("gh", args, {
    encoding: "utf8",
    env: { ...process.env, GH_TOKEN: token },
    stdio: "pipe",
  });
}

function output(key, value) {
  appendFileSync(process.env.GITHUB_OUTPUT, `${key}=${value}\n`);
}

function prepareBranch(version, snapshot) {
  const branch = "integrate/" + version;
  const remote = "refs/heads/" + branch;
  const existing = git("ls-remote", "origin", remote);
  if (!existing) {
    const candidate = prepareCandidate(snapshot, "origin/main", version);
    git("push", "--atomic", "origin", snapshot + ":refs/heads/upstream", candidate + ":" + remote);
  } else {
    git("fetch", "origin", remote);
  }
  output("snapshot", snapshot);
  output("branch", branch);
}

function requiredCheckFailed(url) {
  try {
    const result = gh(CHECKS_TOKEN, "pr", "checks", url, "--required", "--json", "bucket");
    const checks = JSON.parse(result);
    return checks.some(check => check.bucket === "fail" || check.bucket === "cancel");
  } catch (error) {
    // GitHub CLI exits before writing JSON when checks have yet to start.
    if (/^no (required )?checks reported on /.test(error.stderr)) return false;
    throw error;
  }
}

function reportImportConflicts(url, snapshot) {
  const files = conflictFiles(snapshot + "^", "origin/main", snapshot);
  const list = files.map(file => "- `" + file + "`").join("\n");
  const body = `Merge the verified upstream release snapshot and retain the fork workflows.

GitHub compares this branch with an older release and overstates the conflicts. Compared with the last imported release, ${files.length} files conflict.

To see only these conflicts, create a branch from \`main\` and run \`git cherry-pick ${snapshot}\`.

${list}
`;
  gh(GH_TOKEN, "pr", "edit", url, "--body", body);
  return `${files.length} files conflict with the fork`;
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
  ];
  const result = gh(CHECKS_TOKEN, "pr", "view", url, "--json", fields.join(","));
  const pr = JSON.parse(result);
  if (pr.state === "MERGED") return;
  if (pr.state === "CLOSED") throw new Error(`Check closed integration request ${url}`);

  function report(state, detail, skipUnchanged = true) {
    const update = { upstream: version, url, pull, state, detail, skipUnchanged };
    output("update", JSON.stringify(update));
  }

  if (!recordsSnapshot(pr.headRefOid, process.env.SNAPSHOT)) {
    return report("blocked", reportImportConflicts(url, process.env.SNAPSHOT));
  }

  if (pr.mergeable === "CONFLICTING") {
    return report("blocked", "Git found a merge conflict");
  }

  if (pr.mergeStateStatus === "BEHIND" && pr.mergeable === "MERGEABLE") {
    gh(GH_TOKEN, "pr", "update-branch", url, "--rebase");
    return report("integrating", "Checking the updated branch", false);
  }

  const args = squashArguments(url, pr);
  if (args.length) gh(GH_TOKEN, ...args);

  if (requiredCheckFailed(url)) return report("blocked", "A required check failed");
  report("integrating", "Checking the update");
}

function prepare() {
  const previous = git("rev-parse", "origin/upstream");
  const current = versionOf(previous);
  if (!recordsSnapshot("origin/main", previous)) {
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
