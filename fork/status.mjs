// [ag] Prepare Codex status updates for GitHub Actions.
import { appendFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export function compareVersions(left, right) {
  const leftParts = left.split(".").map(Number);
  const rightParts = right.split(".").map(Number);

  for (const [index, part] of leftParts.entries()) {
    const difference = part - rightParts[index];
    if (difference !== 0) return difference;
  }
  return 0;
}

function integrationPullRequest(update, lookup) {
  if (update.state === "published") return;
  if (!update.commit) return update.pull;

  const merged = lookup.find(pr =>
    pr.merge_commit_sha === update.commit &&
    pr.head.ref === `integrate/${update.upstream}`
  );
  return merged?.number;
}

function prepareStatus() {
  const update = JSON.parse(process.env.STATUS_UPDATE);
  const content = Buffer.from(process.env.CURRENT_STATUS, "base64");
  const previous = JSON.parse(content.toString());
  const lookup = update.lookup && JSON.parse(process.env.LOOKUP_RESULT);

  if (update.state === "published") {
    if (update.recover && !previous.detail.startsWith("Import failed")) return;
    if (update.commit && lookup.target_commitish !== update.commit) return;

    const tag = lookup.tag_name;
    if (!tag.startsWith(`v${update.upstream}+ag.`)) {
      throw new Error(`Unexpected release tag ${tag}`);
    }
    update.detail = `Published ${tag}`;
    update.url ??= lookup.html_url;
  }

  const { upstream, state, detail, url } = update;
  if (compareVersions(upstream, previous.upstream) < 0) return;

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
