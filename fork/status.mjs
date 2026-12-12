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

export function updateStatus(upstream, state, detail, url) {
  if (!["integrating", "blocked", "published"].includes(state) || !detail ||
      !url?.startsWith("https://github.com/agoodkind/codex/")) {
    throw new Error("Invalid integration status");
  }
  const { sha, value } = readStatus();
  if (compareVersions(upstream, value.upstream) < 0) return;
  const next = { upstream, state, detail, url, updated_at: new Date().toISOString() };
  const content = Buffer.from(JSON.stringify(next) + "\n").toString("base64");
  request(endpoint, "-X", "PUT", "-f", "branch=status", "-f", "sha=" + sha,
    "-f", "message=Record " + state + " status for Codex " + upstream, "-f", "content=" + content);
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) updateStatus(...process.argv.slice(2));

