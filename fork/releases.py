"""[ag] Import stable release snapshots and preserve fork workflows."""

from __future__ import annotations

import re
import subprocess
from collections import defaultdict
from pathlib import Path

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
    """Identify the stable snapshot independently of the Git merge parents."""
    if git("ls-tree", "--name-only", ref, "--", MARKER) != MARKER:
        return False
    return git("show", f"{ref}:{MARKER}") == snapshot


def is_generated(file: str) -> bool:
    return file.startswith(GENERATED)


def conflict_files(base: str, main: str, incoming: str) -> list[str]:
    """List files that conflict against the previous stable snapshot."""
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


REGULAR_MODE = "100644"
DIFF3 = "merge.conflictStyle=diff3"
RUST_PATH = re.compile(r"[\w./-]+\.rs", re.ASCII)


def read_blobs(refs: list[str]) -> dict[str, bytes]:
    """Read exact file bytes without starting a Git process for every version."""
    if not refs:
        return {}
    data = subprocess.check_output(
        ["git", "cat-file", "--batch"], input=("\n".join(refs) + "\n").encode()
    )
    contents: dict[str, bytes] = {}
    offset = 0
    for ref in refs:
        header = data.index(b"\n", offset)
        fields = data[offset:header].split()
        if len(fields) != 3 or fields[1] != b"blob":
            raise RuntimeError(f"Cannot read Git blob {ref}.")
        size = int(fields[2])
        offset = header + 1
        contents[ref] = data[offset : offset + size]
        offset += size + 1
    return contents


def resolve_files(
    stages: str, main: str, snapshot: str, tree: str | None = None
) -> tuple[dict[str, bytes], list[str]]:
    """Reject path or mode changes before attempting a content merge."""
    # Status reporting and footprint measurements run without the Rust parser.
    from rust_conflicts import resolve_rust

    entries: dict[str, dict[str, str]] = defaultdict(dict)
    for record in stages.rstrip("\0").split("\0"):
        if not record:
            continue
        metadata, path = record.split("\t", 1)
        mode, oid, stage = metadata.split()
        entries[path][stage] = f"{mode} blob {oid}\t{path}"
    paths: set[str] = {
        path for path in entries if RUST_PATH.fullmatch(path) and not is_generated(path)
    }
    refs = (f"{snapshot}^", main, snapshot)
    for number, ref in enumerate(refs, start=1):
        if not paths:
            break
        files = git("--literal-pathspecs", "ls-tree", "-z", ref, "--", *sorted(paths))
        regular = {
            line for line in files.split("\0") if line.startswith(REGULAR_MODE + " ")
        }
        paths = {path for path in paths if entries[path].get(str(number)) in regular}

    versions = list(refs)
    if tree is not None:
        versions.append(tree)
    requests: list[str] = []
    for path in paths:
        requests.extend(f"{ref}:{path}" for ref in versions)
    blobs = read_blobs(requests)
    resolved: dict[str, bytes] = {}
    for path in sorted(paths):
        if tree is None:
            marked = Path(path).read_bytes()
        else:
            marked = blobs[f"{tree}:{path}"]
        result = resolve_rust(
            blobs[f"{snapshot}^:{path}"],
            blobs[f"{main}:{path}"],
            blobs[f"{snapshot}:{path}"],
            marked,
        )
        if result is not None:
            resolved[path] = result
    return resolved, sorted(entries.keys() - resolved.keys())


def merge_files(
    snapshot: str, main: str, candidate: str
) -> tuple[str, dict[str, bytes], list[str]]:
    try:
        merged = git(
            "-c",
            DIFF3,
            "merge-tree",
            "--write-tree",
            "--no-messages",
            "-z",
            f"--merge-base={snapshot}^",
            main,
            candidate,
        ).removesuffix("\0")
    except subprocess.CalledProcessError as error:
        if error.returncode != MERGE_CONFLICT_EXIT_CODE:
            raise
        output: str = error.stdout
        merged, stages = output.split("\0", 1)
        if not stages.strip("\0"):
            raise RuntimeError(
                "Git reported a conflict without unmerged files."
            ) from error
        resolved, pending = resolve_files(stages, main, snapshot, merged)
        return merged, resolved, pending
    return merged, {}, []


def release_tree(snapshot: str, main: str, version: str) -> tuple[str | None, list[str]]:
    """Apply the stable release delta and keep the fork workflows."""
    git("read-tree", snapshot)
    git("restore", f"--source={main}", "--staged", "--", WORKFLOWS)
    tree = git("write-tree")
    message = f"Retain fork workflows for Codex {version}"
    candidate = git("commit-tree", tree, "-p", snapshot, "-m", message)
    merged, resolved, pending = merge_files(snapshot, main, candidate)
    if pending:
        return None, pending
    git("read-tree", merged)
    for path, content in resolved.items():
        oid = subprocess.check_output(
            ["git", "hash-object", "-w", "--stdin"], input=content
        )
        git("update-index", "--cacheinfo", REGULAR_MODE, oid.decode().strip(), path)
    marker = git("hash-object", "-w", "--stdin", stdin=f"{snapshot}\n")
    git("update-index", "--add", "--cacheinfo", f"100644,{marker},{MARKER}")
    return git("write-tree"), []
