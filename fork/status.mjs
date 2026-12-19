// [ag] Record integration and release status for the CLI.
import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

const endpoint = "repos/agoodkind/codex/contents/status.json";
const request = (...args) => JSON.parse(execFileSync("gh", ["api", ...args], { encoding: "utf8" }));

export function compareVersions(left, right) {
  for (const version of [left, right]) {
    if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error("Expected a stable Codex version");
  }
  const parts = right.split(".");
  for (const [index, value] of left.split(".").entries()) {
    const difference = Number(value) - Number(parts[index]);
    if (difference !== 0) return difference;
  }
  return 0;
}

export function readStatus() {
  const file = request(endpoint + "?ref=status");
  return { sha: file.sha, value: JSON.parse(Buffer.from(file.content, "base64").toString()) };
}

function integrationPullRequest(upstream, url) {
  const match = url.match(/^https:\/\/github\.com\/agoodkind\/codex\/pull\/(\d+)$/);
  const isIntegration = pr => pr.user.type === "Bot" && pr.base.ref === "main" &&
    pr.head.repo?.full_name === "agoodkind/codex" && pr.head.ref === "integrate/" + upstream;
  if (match) {
    const pr = request("repos/agoodkind/codex/pulls/" + match[1]);
    return pr.state === "open" && isIntegration(pr) ? pr.number : undefined;
  }
  const commit = process.env.RELEASE_COMMIT;
  if (!commit) return undefined;
  if (!/^[0-9a-f]{40}$/.test(commit)) throw new Error("Expected a release commit");
  const pulls = request("repos/agoodkind/codex/commits/" + commit + "/pulls");
  return pulls.find(pr => isIntegration(pr) && pr.merged_at && pr.merge_commit_sha === commit)?.number;
}

export function updateStatus(upstream, state, detail, url) {
  if (!["integrating", "blocked", "published"].includes(state) || !detail ||
      !url?.startsWith("https://github.com/agoodkind/codex/")) {
    throw new Error("Invalid integration status");
  }
  const { sha, value } = readStatus();
  if (compareVersions(upstream, value.upstream) < 0) return;
  const releaseRun = process.env.RELEASE_RUN_ID;
  // A later release can start while GitHub schedules the previous report.
  if (releaseRun && value.run !== releaseRun &&
      Date.parse(value.updated_at) > Date.parse(process.env.RELEASE_STARTED_AT)) return;
  const integration_pr = state === "published" ? undefined : integrationPullRequest(upstream, url);
  const next = { upstream, state, detail, url, integration_pr,
    run: releaseRun ?? process.env.GITHUB_RUN_ID, updated_at: new Date().toISOString() };
  const content = Buffer.from(JSON.stringify(next) + "\n").toString("base64");
  request(endpoint, "-X", "PUT", "-f", "branch=status", "-f", "sha=" + sha,
    "-f", "message=Record " + state + " status for Codex " + upstream, "-f", "content=" + content);
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) updateStatus(...process.argv.slice(2));
