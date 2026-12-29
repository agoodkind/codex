"""[ag] Resolve an upstream import in a local worktree.

Run `start` on the integration branch. Resolve the files that it lists, then run `finish`.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

from releases import (
    DIFF3,
    MARKER,
    WORKFLOWS,
    git,
    is_generated,
    records_snapshot,
    resolve_files,
)

ROOT = Path(git("rev-parse", "--show-toplevel"))
RUST = ROOT / "codex-rs"
PROTOCOL_SCHEMA = "app-server-protocol/scripts/write_schema_fixtures.py"
GENERATORS = (
    ("cargo", "update", "--workspace"),
    (sys.executable, PROTOCOL_SCHEMA),
    (sys.executable, PROTOCOL_SCHEMA, "--experimental"),
    ("cargo", "run", "-p", "codex-config-schema", "--bin", "codex-write-config-schema"),
    ("cargo", "run", "-p", "codex-hooks", "--bin", "write_hooks_schema_fixtures"),
)


def unmerged_files() -> list[str]:
    output = git("diff", "--name-only", "--diff-filter=U")
    return output.split("\n") if output else []


def use_incoming(file: str) -> None:
    """Accept the upstream version. `finish` writes the file again."""
    stages = git("ls-files", "--unmerged", "--", file)
    if f" 3\t{file}" in stages:
        git("checkout", "--theirs", "--", file)
        git("add", "--", file)
    else:
        git("rm", "--quiet", "--force", "--", file)


def start(snapshot_ref: str) -> None:
    if git("status", "--porcelain"):
        raise SystemExit("Commit or discard the changes in this worktree first.")
    snapshot = git("rev-parse", snapshot_ref)
    previous = git("rev-parse", f"{snapshot}^")
    if not records_snapshot("HEAD", previous):
        raise SystemExit(f"{MARKER} must contain {previous}. Start from the latest main.")
    pick = subprocess.run(
        ["git", "-c", DIFF3, "cherry-pick", "--no-commit", snapshot],
        cwd=ROOT,
        capture_output=True,
        check=False,
    )
    stages = git("ls-files", "--unmerged", "-z")
    if pick.returncode and (pick.returncode != 1 or not stages):
        raise SystemExit(pick.stderr.decode().strip())
    resolved, _ = resolve_files(stages, "HEAD", snapshot)
    for path, content in resolved.items():
        (ROOT / path).write_bytes(content)
        git("--literal-pathspecs", "add", "--", path)
    git("restore", "--source=HEAD", "--staged", "--worktree", "--", WORKFLOWS)
    (ROOT / MARKER).write_text(f"{snapshot}\n", encoding="utf-8")
    git("add", "--", MARKER)
    for file in unmerged_files():
        if is_generated(file):
            use_incoming(file)
    remaining = unmerged_files()
    print(f"Resolve and stage {len(remaining)} files, then run `finish`.")
    for file in remaining:
        print(f"  {file}")


def finish() -> None:
    remaining = unmerged_files()
    if remaining:
        raise SystemExit("Resolve and stage these files first:\n" + "\n".join(remaining))
    for command in GENERATORS:
        print("Running", *command, flush=True)
        subprocess.run(command, cwd=RUST, check=True)
    changed = git("diff", "--name-only").split("\n")
    files = [file for file in changed if is_generated(file)]
    if files:
        git("add", "--", *files)
    print(f"Updated {len(files)} generated files. Review and commit the staged changes.")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    start_parser = commands.add_parser("start", help="apply the release snapshot")
    start_parser.add_argument("snapshot", nargs="?", default="origin/upstream")
    commands.add_parser("finish", help="write the generated files again")
    arguments = parser.parse_args()
    if arguments.command == "start":
        start(arguments.snapshot)
    else:
        finish()


if __name__ == "__main__":
    main()
