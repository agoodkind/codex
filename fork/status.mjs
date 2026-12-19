// [ag] Record integration and release status for Codex.
import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

const repository = "agoodkind/codex";
const repositoryUrl = `https://github.com/${repository}/`;
const statusPath = "contents/status.json";
const states = new Set([
  "integrating",
  "blocked",
  "published",
]);

function request(path, fields) {
  const args = [
    "api",
    `repos/${repository}/${path}`,
  ];
  if (fields) {
    args.push("--method", "PUT");
    for (const [key, value] of Object.entries(fields)) {
      args.push("--raw-field", `${key}=${value}`);
    }
  }

  const response = execFileSync("gh", args, { encoding: "utf8" });
  return JSON.parse(response);
}

function versionParts(version) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) {
    throw new Error("Expected a stable Codex version");
  }

  return version.split(".").map(Number);
}

export function compareVersions(left, right) {
  const leftParts = versionParts(left);
  const rightParts = versionParts(right);

  for (const [index, part] of leftParts.entries()) {
    const difference = part - rightParts[index];
    if (difference !== 0) return difference;
  }
  return 0;
}

export function readStatus() {
  const file = request(`${statusPath}?ref=status`);
  const content = Buffer.from(file.content, "base64");
  return {
    sha: file.sha,
    value: JSON.parse(content.toString()),
  };
}

function isIntegration(pr, upstream) {
  return (
    pr.user.type === "Bot" &&
    pr.base.ref === "main" &&
    pr.head.repo?.full_name === repository &&
    pr.head.ref === `integrate/${upstream}`
  );
}

function integrationPullRequest(upstream, url) {
  const path = url.slice(repositoryUrl.length);
  const match = path.match(/^pull\/(\d+)$/);
  if (match) {
    const pr = request(`pulls/${match[1]}`);
    if (pr.state !== "open") return;
    if (!isIntegration(pr, upstream)) return;
    return pr.number;
  }

  const commit = process.env.RELEASE_COMMIT;
  if (!commit) return;
  if (!/^[0-9a-f]{40}$/.test(commit)) {
    throw new Error("Expected a release commit");
  }

  const pulls = request(`commits/${commit}/pulls`);
  const merged = pulls.find(pr =>
    isIntegration(pr, upstream) &&
    pr.merged_at &&
    pr.merge_commit_sha === commit
  );
  return merged?.number;
}

function writeStatus(sha, status) {
  const json = JSON.stringify(status) + "\n";
  const content = Buffer.from(json).toString("base64");
  request(statusPath, {
    branch: "status",
    sha,
    message: `Record ${status.state} status for Codex ${status.upstream}`,
    content,
  });
}

export function updateStatus(upstream, state, detail, url) {
  if (
    !states.has(state) ||
    !detail ||
    !url?.startsWith(repositoryUrl)
  ) {
    throw new Error("Invalid integration status");
  }

  const { sha, value } = readStatus();
  if (compareVersions(upstream, value.upstream) < 0) return;

  // A later release can start while GitHub schedules an earlier report.
  const releaseRun = process.env.RELEASE_RUN_ID;
  if (
    releaseRun &&
    value.run !== releaseRun &&
    Date.parse(value.updated_at) > Date.parse(process.env.RELEASE_STARTED_AT)
  ) {
    return;
  }

  let integration_pr;
  if (state !== "published") {
    integration_pr = integrationPullRequest(upstream, url);
  }

  writeStatus(sha, {
    upstream,
    state,
    detail,
    url,
    integration_pr,
    run: releaseRun ?? process.env.GITHUB_RUN_ID,
    updated_at: new Date().toISOString(),
  });
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  updateStatus(...process.argv.slice(2));
}
