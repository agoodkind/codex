"""[ag] Resolve an upstream import in a local worktree.

Run `start` on the integration branch. Resolve the files that it lists, then run `finish`.
"""

from __future__ import annotations

import argparse
import subprocess
import sys
from enum import StrEnum
from pathlib import Path

from pydantic import BaseModel

from releases import (
    DIFF3,
    GIT_ENCODING,
    LITERAL_PATHS,
    MARKER,
    MERGE_CONFLICT_EXIT_CODE,
    REGULAR_MODE,
    RESOLUTIONS,
    STAGE_UPSTREAM,
    UNMERGED_ENTRIES,
    WORKFLOWS,
    FileContents,
    git,
    is_generated,
    merge_files,
    protect_resolutions,
    read_blobs,
    records_snapshot,
    resolve_files,
    reviewed_records,
    version_of,
)
from reviewed import Resolution, capture

HEAD = "HEAD"
DEFAULT_SNAPSHOT = "origin/upstream"
PICK_SNAPSHOT = (
    "git",
    "-c",
    DIFF3,
    "-c",
    "rerere.enabled=false",
    "cherry-pick",
    "--no-commit",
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


class Command(StrEnum):
    START = "start"
    FINISH = "finish"


class Arguments(BaseModel):
    command: Command
    snapshot: str = DEFAULT_SNAPSHOT


def unmerged_files() -> list[str]:
    output = git("diff", "--name-only", "--diff-filter=U")
    return output.splitlines()


def use_incoming(file: str) -> None:
    """Accept the upstream version. `finish` writes the file again."""
    stages = git("ls-files", "--unmerged", "--", file)
    if f" {STAGE_UPSTREAM}\t{file}" in stages:
        git("checkout", "--theirs", "--", file)
        git("add", "--", file)
    else:
        git("rm", "--quiet", "--force", "--", file)


def start(snapshot_ref: str) -> None:
    if git("status", "--porcelain"):
        raise SystemExit("Commit or discard the changes in this worktree first.")
    snapshot = git("rev-parse", snapshot_ref)
    protect_resolutions(snapshot)
    previous = git("rev-parse", f"{snapshot}^")
    if not records_snapshot(HEAD, previous):
        raise SystemExit(f"{MARKER} must contain {previous}. Start from the latest main.")
    pick = subprocess.run(
        [*PICK_SNAPSHOT, snapshot],
        cwd=ROOT,
        capture_output=True,
        check=False,
    )
    stages = git(*UNMERGED_ENTRIES)
    if pick.returncode and (pick.returncode != MERGE_CONFLICT_EXIT_CODE or not stages):
        raise SystemExit(pick.stderr.decode().strip())
    resolved, _ = resolve_files(stages, HEAD, snapshot)
    for path, content in resolved.items():
        (ROOT / path).write_bytes(content)
        git(LITERAL_PATHS, "add", "--", path)
    git("restore", "--source=HEAD", "--staged", "--worktree", "--", WORKFLOWS)
    (ROOT / MARKER).write_text(f"{snapshot}\n", encoding=GIT_ENCODING)
    git("add", "--", MARKER)
    for file in unmerged_files():
        if is_generated(file):
            use_incoming(file)
    remaining = unmerged_files()
    print(f"Resolve and stage {len(remaining)} files, then run `finish`.")
    for file in remaining:
        print(f"  {file}")


def staged_file(path: str) -> bytes | None:
    """Skip deletions, links and mode changes when recording reviewed text."""
    entry = git(LITERAL_PATHS, "ls-files", "--stage", "--", path)
    if not entry.startswith(REGULAR_MODE + " "):
        return None
    ref = f":{path}"
    return read_blobs([ref])[ref]


def stage_records(records: dict[str, Resolution]) -> None:
    """Check every destination before creating or staging any record."""
    additions: list[str] = []
    for path, record in records.items():
        output = ROOT / path
        if output.is_symlink() or output.parent.resolve() != output.parent:
            raise SystemExit(f"Remove the symbolic link in {path} before finishing.")
        if not output.exists() and staged_file(path) is None:
            additions.append(path)
            continue
        # A second finish may find its own staged output. Preserve any other edits.
        if staged_file(path) != record.encode() or git("diff", "--name-only", "--", path):
            raise SystemExit(f"Review local edits to {path} before finishing.")
    for path in additions:
        output = ROOT / path
        output.parent.mkdir(parents=True, exist_ok=True)
        with output.open("xb") as stream:
            stream.write(records[path].encode())
    if additions:
        git(LITERAL_PATHS, "add", "--", *additions)


def record_resolutions() -> None:
    snapshot = git("show", f":{MARKER}")
    if not records_snapshot(HEAD, git("rev-parse", f"{snapshot}^")):
        raise SystemExit("Stage the snapshot from the current import before finishing.")
    protect_resolutions(snapshot)
    # Recreate the conflicts from Git history after staging removed the markers.
    manual: FileContents = {}
    merge_files(snapshot, HEAD, snapshot, manual=manual)
    release = version_of(snapshot)
    known = {item.conflict: item.replacement for item in reviewed_records(HEAD).conflicts}
    additions: dict[str, Resolution] = {}
    for path, marked in sorted(manual.items()):
        accepted = staged_file(path)
        if accepted is None:
            continue
        edits = capture(snapshot, path, marked, accepted)
        for ordinal, record in enumerate(edits, start=1):
            if record.conflict not in known:
                additions[record.filename(release, ordinal)] = record
                known[record.conflict] = record.replacement
            elif known[record.conflict] != record.replacement:
                print(f"Review the existing resolution for {path}. The edits differ.")
    if additions:
        stage_records(additions)
        print(f"Review {len(additions)} new conflict resolutions in {RESOLUTIONS}.")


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
    record_resolutions()
    print(f"Updated {len(files)} generated files. Review and commit the staged changes.")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    start_parser = commands.add_parser(Command.START, help="apply the release snapshot")
    start_parser.add_argument("snapshot", nargs="?", default=DEFAULT_SNAPSHOT)
    commands.add_parser(Command.FINISH, help="write the generated files again")
    arguments = Arguments.model_validate(parser.parse_args(), from_attributes=True)
    if arguments.command == Command.START:
        start(arguments.snapshot)
    else:
        finish()


if __name__ == "__main__":
    main()
