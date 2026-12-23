"""[ag] Measure how much the fork edits upstream files and how often imports conflict."""

from __future__ import annotations

import re

from releases import MARKER, conflict_files, git, is_generated


def main() -> None:
    snapshot = git("show", f"HEAD:{MARKER}")
    diff = git(
        "diff",
        "--unified=0",
        "--no-renames",
        "--diff-filter=M",
        snapshot,
        "HEAD",
        "--",
        "codex-rs/*.rs",
    )
    file_count = len(re.findall(r"^diff --git ", diff, re.MULTILINE))
    edit_count = len(re.findall(r"^@@ ", diff, re.MULTILINE))

    # Merge the last release in reverse. Its changes meet the same fork edits.
    conflicts = [
        file
        for file in conflict_files(snapshot, "HEAD", f"{snapshot}^")
        if not is_generated(file)
    ]

    print(f"Upstream Rust files edited by the fork: {file_count}")
    print(f"Edit locations in those files: {edit_count}")
    print(f"Files that conflict with the last upstream release: {len(conflicts)}")
    for file in conflicts:
        print(f"  {file}")


if __name__ == "__main__":
    main()
