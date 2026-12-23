"""[ag] Import stable release snapshots and preserve fork workflows."""

from __future__ import annotations

import re
import subprocess
import sys

MARKER = "fork/upstream.txt"
WORKFLOWS = ".github/workflows"
MERGE_CONFLICT_EXIT_CODE = 1
GENERATED = (
    "MODULE.bazel.lock",
    "codex-rs/Cargo.lock",
    "codex-rs/app-server-protocol/schema/",
    "codex-rs/core/config.schema.json",
    "codex-rs/hooks/schema/generated/",
    "sdk/python/src/openai_codex/generated/",
)

Version = tuple[int, int, int]


def git(*args: str, stdin: str | None = None) -> str:
    result = subprocess.run(
        ["git", *args],
        input=stdin,
        stdout=subprocess.PIPE,
        encoding="utf-8",
        errors="replace",
        check=True,
    )
    return result.stdout.rstrip()


def version_key(version: str) -> Version:
    major, minor, patch = version.split(".")
    return int(major), int(minor), int(patch)


def match_version(pattern: str, text: str) -> str:
    match = re.fullmatch(pattern, text)
    if match is None:
        raise ValueError(f"Expected a stable Codex release, found {text!r}")
    return match.group(1)


def version_of(ref: str) -> str:
    subject = git("show", "-s", "--format=%s", ref)
    return match_version(r"Import OpenAI Codex rust-v(\d+\.\d+\.\d+)", subject)


def newer_release(tag: str, current: str) -> str | None:
    version = match_version(r"rust-v(\d+\.\d+\.\d+)", tag)
    if version_key(version) > version_key(current):
        return version
    return None


def import_release(previous: str, version: str, source: str) -> str:
    commit = git("rev-parse", f"{source}^{{commit}}")
    tree = git("rev-parse", f"{commit}^{{tree}}")
    return git(
        "commit-tree",
        tree,
        "-p",
        previous,
        "-m",
        f"Import OpenAI Codex rust-v{version}",
        "-m",
        f"Upstream-Commit: {commit}",
    )


def records_snapshot(ref: str, snapshot: str) -> bool:
    """Compare the marker file because a squash merge drops the snapshot parent."""
    if git("ls-tree", "--name-only", ref, "--", MARKER) != MARKER:
        return False
    return git("show", f"{ref}:{MARKER}") == snapshot


def is_generated(file: str) -> bool:
    return file.startswith(GENERATED)


def conflict_files(base: str, main: str, incoming: str) -> list[str]:
    """List the files that conflict when Git merges from the recorded base.

    GitHub compares an unresolved import with an older release because squash merges
    omit snapshots from the history of main.
    """
    try:
        git(
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            f"--merge-base={base}",
            main,
            incoming,
        )
    except subprocess.CalledProcessError as error:
        if error.returncode != MERGE_CONFLICT_EXIT_CODE:
            raise
        output: str = error.stdout
        _tree, *files = output.rstrip().split("\n")
        # The importer always keeps the fork workflows.
        return [file for file in files if not file.startswith(f"{WORKFLOWS}/")]
    return []


def prepare_candidate(snapshot: str, main: str, version: str) -> str:
    """Use the previous upstream tree as the base even after GitHub squashes an import."""
    git("read-tree", snapshot)
    git("restore", f"--source={main}", "--staged", "--", WORKFLOWS)
    tree = git("write-tree")
    message = f"Retain fork workflows for Codex {version}"
    candidate = git("commit-tree", tree, "-p", snapshot, "-m", message)
    try:
        merged = git(
            "merge-tree", "--write-tree", f"--merge-base={snapshot}^", main, candidate
        )
    except subprocess.CalledProcessError as error:
        if error.returncode != MERGE_CONFLICT_EXIT_CODE:
            raise
        # Do not publish conflict markers or enable automatic merging for this candidate.
        print(error.stdout, file=sys.stderr)
        return candidate
    git("read-tree", merged)
    blob = git("hash-object", "-w", "--stdin", stdin=f"{snapshot}\n")
    git("update-index", "--add", "--cacheinfo", f"100644,{blob},{MARKER}")
    tree = git("write-tree")
    return git("commit-tree", tree, "-p", main, "-m", f"Import OpenAI Codex {version}")
