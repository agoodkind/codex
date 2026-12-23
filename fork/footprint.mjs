// [ag] Measure how much the fork edits upstream files and how often imports conflict.
import { execFileSync } from "node:child_process";
import { conflictFiles, git } from "./import.mjs";

const snapshot = git("show", "HEAD:fork/upstream.txt");
const diff = execFileSync(
  "git",
  ["diff", "--unified=0", "--no-renames", "--diff-filter=M", snapshot, "HEAD", "--", "codex-rs/*.rs"],
  { encoding: "utf8", maxBuffer: 256 * 1024 * 1024 },
);
const files = diff.match(/^diff --git /gm) ?? [];
const edits = diff.match(/^@@ /gm) ?? [];

// Merge the last release in reverse. Its changes meet the same fork edits.
const conflicts = conflictFiles(snapshot, "HEAD", snapshot + "^");

console.log(`Upstream Rust files edited by the fork: ${files.length}`);
console.log(`Edit locations in those files: ${edits.length}`);
console.log(`Files that conflict with the last upstream release: ${conflicts.length}`);
for (const file of conflicts) console.log(`  ${file}`);
