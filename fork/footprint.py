"""[ag] Count fork edits in upstream Rust files and list reverse merge conflicts."""

from __future__ import annotations

import re

from releases import MARKER, conflict_files, git, is_generated

HEAD = "HEAD"
RUST_DIFF = ("diff", "--unified=0", "--no-renames", "--diff-filter=M")
RUST_PATH = "codex-rs/*.rs"
FILE_HEADER = re.compile(r"^diff --git ", re.MULTILINE)
EDIT_HEADER = re.compile(r"^@@ ", re.MULTILINE)
FILE_LABEL = "Upstream Rust files edited by the fork"
EDIT_LABEL = "Edit locations in those files"
CONFLICT_LABEL = "Files that conflict with the last upstream release"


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
    for path in conflicts:
        print(f"  {path}")


if __name__ == "__main__":
    main()
