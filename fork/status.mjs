// [ag] Prepare Codex status updates for GitHub Actions.
import { appendFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export const repository = "agoodkind/codex";
const repositoryUrl = `https://github.com/${repository}/`;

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

function isIntegration(pr, upstream) {
  return (
    pr.user.type === "Bot" &&
    pr.base.ref === "main" &&
    pr.head.repo?.full_name === repository &&
    pr.head.ref === `integrate/${upstream}`
  );
}

function integrationPullRequest(update, pulls) {
  if (!pulls) return;
  if (update.recover) return;

  const { upstream, commit } = update;
  if (!commit) {
    if (pulls.state !== "open") return;
    if (!isIntegration(pulls, upstream)) return;
    return pulls.number;
  }

  const merged = pulls.find(pr =>
    isIntegration(pr, upstream) &&
    pr.merged_at &&
    pr.merge_commit_sha === commit
  );
  return merged?.number;
}

function prepareStatus() {
  const update = JSON.parse(process.env.STATUS_UPDATE);
  const content = Buffer.from(process.env.CURRENT_STATUS, "base64");
  const previous = JSON.parse(content.toString());
  const lookup = update.lookup && JSON.parse(process.env.LOOKUP_RESULT);

  if (update.recover) {
    if (!previous.detail.startsWith("Import failed")) return;
    const tag = /^v(\d+\.\d+\.\d+)\+ag\.[1-9]\d*$/.exec(lookup.tag_name);
    if (tag?.[1] !== update.upstream) throw new Error("Check current fork release");

    update.detail = `Published ${lookup.tag_name}`;
    update.url = lookup.html_url;
  }

  const { upstream, state, detail, url } = update;
  if (
    !["integrating", "blocked", "published"].includes(state) ||
    !detail ||
    !url?.startsWith(repositoryUrl)
  ) {
    throw new Error("Invalid integration status");
  }

  if (compareVersions(upstream, previous.upstream) < 0) return;

  // Automatic merging may finish before GitHub runs this step.
  if (lookup?.merged_at) return;

  if (
    update.skipUnchanged &&
    previous.state === state &&
    previous.detail === detail &&
    previous.url === url
  ) {
    return;
  }

  // A later release can start while GitHub schedules an earlier report.
  if (
    update.run &&
    previous.run !== update.run &&
    Date.parse(previous.updated_at) > Date.parse(update.startedAt)
  ) {
    return;
  }

  const next = {
    upstream,
    state,
    detail,
    url,
    integration_pr: integrationPullRequest(update, lookup),
    run: update.run ?? process.env.GITHUB_RUN_ID,
    updated_at: new Date().toISOString(),
  };
  const json = JSON.stringify(next) + "\n";
  const encoded = Buffer.from(json).toString("base64");
  appendFileSync(process.env.GITHUB_OUTPUT, `content=${encoded}\n`);
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  prepareStatus();
}
