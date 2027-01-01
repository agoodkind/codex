"""[ag] Count fork edits in upstream Rust files and list reverse merge conflicts."""

from __future__ import annotations

import os
import re
from pathlib import Path
from tempfile import TemporaryDirectory

from releases import (
    MARKER,
    REGULAR_MODE,
    REVERSE_PATCH,
    REVERSE_ROOT,
    conflict_files,
    git,
    is_generated,
)

HEAD = "HEAD"
INDEX_FILE = "GIT_INDEX_FILE"
RESULT = re.compile(r"Result: ([0-9a-f]{40})")
INPUT = re.compile(
    rf"{REGULAR_MODE} blob [0-9a-f]{{40}}\t(codex-rs/[\w./-]+\.rs)", re.ASCII
)
PATCH_SEPARATOR = "\n\n"
RUST_DIFF = ("diff", "--unified=0", "--no-renames", "--diff-filter=M")
RUST_PATH = "codex-rs/*.rs"
FILE_HEADER = re.compile(r"^diff --git ", re.MULTILINE)
EDIT_HEADER = re.compile(r"^@@ ", re.MULTILINE)
FILE_LABEL = "Upstream Rust files edited by the fork"
EDIT_LABEL = "Edit locations in those files"
CONFLICT_LABEL = "Files that conflict with the last upstream release"


def replay_reverse(ref: str, source: str, record: str) -> bool:
    """Check a reverse patch in an isolated index containing only its inputs."""
    header, separator, patch = record.partition(PATCH_SEPARATOR)
    result, _, listing = header.partition("\n")
    expected = RESULT.fullmatch(result)
    if not separator or not expected or not patch:
        raise ValueError(f"Invalid reverse patch for {source}")
    paths = input_paths(listing, source)
    if git("ls-tree", ref, "--", *paths) != listing:
        return False

    with TemporaryDirectory() as directory:
        env = {**os.environ, INDEX_FILE: str(Path(directory) / "index")}
        git("update-index", "--index-info", stdin=listing + "\n", env=env)
        original = git("write-tree", env=env)
        git("apply", "--cached", "--unidiff-zero", "-", stdin=patch + "\n", env=env)
        actual = git("write-tree", env=env)
        if actual == original or actual != expected.group(1):
            raise ValueError(f"Review the reverse patch result for {source}")
        if input_paths(git("ls-tree", "-r", actual), source) != paths:
            raise ValueError(f"Reverse patch changed the file list for {source}")
    return True


def input_paths(listing: str, source: str) -> list[str]:
    """Require regular Rust files and preserve the order Git uses for a tree."""
    paths: list[str] = []
    for entry in listing.splitlines():
        match = INPUT.fullmatch(entry)
        if not match:
            raise ValueError(f"Invalid reverse input for {source}")
        paths.append(match.group(1))
    if source not in paths:
        raise ValueError(f"Missing reverse input for {source}")
    return paths


def reverse_matches(ref: str, snapshot: str, conflicts: set[str]) -> set[str]:
    """Match the upstream version and all files involved in each extraction."""
    matched: set[str] = set()
    directory = f"{REVERSE_ROOT}/{snapshot}"
    for entry in git("ls-tree", "-r", ref, "--", directory).splitlines():
        metadata, path = entry.split("\t", 1)
        match = REVERSE_PATCH.fullmatch(path)
        if not metadata.startswith(f"{REGULAR_MODE} blob ") or not match:
            raise ValueError(f"Invalid reverse patch path: {path}")
        source = match.group("source")
        if source not in conflicts:
            continue
        record = git("show", f"{ref}:{path}")
        if replay_reverse(ref, source, record):
            matched.add(source)
    return matched


def main() -> None:
    snapshot = git("show", f"{HEAD}:{MARKER}")
    diff = git(*RUST_DIFF, snapshot, HEAD, "--", RUST_PATH)
    file_count = sum(1 for _ in FILE_HEADER.finditer(diff))
    edit_count = sum(1 for _ in EDIT_HEADER.finditer(diff))

    # Reversing the last release tests how its changes overlap current fork edits.
    paths = conflict_files(snapshot, HEAD, f"{snapshot}^")
    conflicts = [path for path in paths if not is_generated(path)]

    print(f"{FILE_LABEL}: {file_count}")
    print(f"{EDIT_LABEL}: {edit_count}")
    print(f"{CONFLICT_LABEL}: {len(conflicts)}")
    matched = reverse_matches(HEAD, snapshot, set(conflicts))
    print(f"Verified reverse patch replays: {len(matched)}")
    print(f"Reverse conflicts without a verified patch: {len(conflicts) - len(matched)}")
    for path in conflicts:
        if path in matched:
            print(f"  {path} (verified reverse patch)")
        else:
            print(f"  {path}")


if __name__ == "__main__":
    main()
