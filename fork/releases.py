"""[ag] Import stable release snapshots and preserve fork workflows."""

from __future__ import annotations

import re
import subprocess
from collections import defaultdict
from pathlib import Path
from typing import TYPE_CHECKING

from keymap_snapshots import SNAPSHOTS, valid_snapshot

if TYPE_CHECKING:
    from reviewed import FileResolution, Registry

MARKER = "fork/upstream.txt"
RESOLUTIONS = "fork/resolutions"
RESOLUTION_FILE = re.compile(
    rf"{RESOLUTIONS}/[\w.-]+/(?P<source>[\w./-]+\.(?:rs|snap))\.(?:\d{{3,}}|file)\.json",
    re.ASCII,
)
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

WHOLE_FILE_SUFFIX = ".file.json"
REGULAR_MODE = "100644"
DIFF3 = "merge.conflictStyle=diff3"
RUST_PATH = re.compile(r"[\w./-]+\.rs", re.ASCII)
RELEASE_PREFIX = "rust-v"
IMPORT_PREFIX = f"Import OpenAI Codex {RELEASE_PREFIX}"
VERSION_PATTERN = r"(\d+\.\d+\.\d+)"
BLOB_TYPE = b"blob"
BLOB_HEADER_FIELDS = 3
STAGE_BASE = 1
STAGE_FORK = 2
STAGE_UPSTREAM = 3
NUL = "\0"
GIT_ENCODING = "utf-8"
MERGE_OPTIONS = ("merge-tree", "--write-tree")
UNMERGED_ENTRIES = ("ls-files", "--unmerged", "-z")
LITERAL_PATHS = "--literal-pathspecs"

Version = tuple[int, int, int]
StageEntries = dict[str, dict[int, str]]
FileContents = dict[str, bytes]
MergeResult = tuple[str, FileContents, list[str]]


def git(*args: str, stdin: str | None = None) -> str:
    result = subprocess.run(
        ["git", *args],
        input=stdin,
        stdout=subprocess.PIPE,
        encoding=GIT_ENCODING,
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
    return match_version(IMPORT_PREFIX + VERSION_PATTERN, subject)


def newer_release(tag: str, current: str) -> str | None:
    version = match_version(RELEASE_PREFIX + VERSION_PATTERN, tag)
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
        f"{IMPORT_PREFIX}{version}",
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
            *MERGE_OPTIONS,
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


def read_blobs(refs: list[str]) -> FileContents:
    """Read exact file bytes without starting a Git process for every version."""
    if not refs:
        return {}
    data = subprocess.check_output(
        ["git", "cat-file", "--batch"], input=("\n".join(refs) + "\n").encode()
    )
    contents: FileContents = {}
    offset = 0
    for ref in refs:
        header = data.index(b"\n", offset)
        fields = data[offset:header].split()
        if len(fields) != BLOB_HEADER_FIELDS or fields[1] != BLOB_TYPE:
            raise RuntimeError(f"Cannot read Git blob {ref}.")
        size = int(fields[2])
        offset = header + 1
        contents[ref] = data[offset : offset + size]
        offset += size + 1
    return contents


def reviewed_records(main: str) -> Registry:
    """Read only regular JSON files from the trusted integration base."""
    from reviewed import FileResolution, Registry, Resolution

    listing = git("ls-tree", "-r", "-z", main, "--", RESOLUTIONS)
    sources: dict[str, str] = {}
    for entry in listing.split(NUL):
        if not entry:
            continue
        metadata, path = entry.split("\t", 1)
        match = RESOLUTION_FILE.fullmatch(path)
        if not metadata.startswith(f"{REGULAR_MODE} blob ") or not match:
            raise RuntimeError(f"Expected a regular resolution file at {path}.")
        source = match.group("source")
        if not RUST_PATH.fullmatch(source) and (
            source not in SNAPSHOTS or not path.endswith(WHOLE_FILE_SUFFIX)
        ):
            raise RuntimeError(f"Unsupported snapshot resolution at {path}.")
        sources[f"{main}:{path}"] = source
    blobs = read_blobs(list(sources))
    records = Registry()
    for ref, content in blobs.items():
        try:
            if ref.endswith(WHOLE_FILE_SUFFIX):
                whole = FileResolution.model_validate_json(content, strict=True)
                source = whole.path
                records.files.append(whole)
            else:
                edit = Resolution.model_validate_json(content, strict=True)
                source = edit.conflict.path
                records.conflicts.append(edit)
        except ValueError as error:
            raise ValueError(f"Check the resolution in {ref}: {error}") from error
        if source != sources[ref]:
            raise ValueError(f"Correct the source path in {ref}.")
    return records


def regular_entry(path: str, blob: str) -> str:
    return f"{REGULAR_MODE} blob {blob}\t{path}"


def complete_files(
    records: list[FileResolution], entries: StageEntries, eligible: set[str]
) -> FileContents:
    """Reuse edits beyond the markers only for the identical three file versions."""
    from rust_conflicts import clean_source, valid_rust

    matches: dict[str, list[FileResolution]] = defaultdict(list)
    for record in records:
        path = record.path
        if path not in eligible:
            continue
        expected = {
            STAGE_BASE: regular_entry(path, record.base),
            STAGE_FORK: regular_entry(path, record.fork),
            STAGE_UPSTREAM: regular_entry(path, record.upstream),
        }
        if entries[path] == expected:
            matches[path].append(record)

    # Git history stores the reviewed content. Never read it from the incoming tree.
    accepted: dict[str, str] = {}
    for path, candidates in matches.items():
        if len(candidates) != 1:
            continue
        record = candidates[0]
        entry = git(LITERAL_PATHS, "ls-tree", record.merged, "--", path)
        if entry != regular_entry(path, record.result):
            raise ValueError(f"Check the recorded merge and result for {path}.")
        accepted[path] = record.result
    blobs = read_blobs(list(accepted.values()))
    resolved: FileContents = {}
    for path, blob in accepted.items():
        content = blobs[blob]
        if path in SNAPSHOTS:
            if clean_source(content) and valid_snapshot(content):
                resolved[path] = content
        elif valid_rust(content):
            resolved[path] = content
    return resolved


def protect_resolutions(snapshot: str) -> None:
    if git("diff", "--name-only", f"{snapshot}^", snapshot, "--", RESOLUTIONS):
        raise RuntimeError(f"Upstream changed {RESOLUTIONS}. Review the import manually.")


def parse_stages(stages: str) -> StageEntries:
    """Group each path's index entries by Git's base, fork and upstream stages."""
    entries: StageEntries = defaultdict(dict)
    for record in stages.split(NUL):
        if not record:
            continue
        metadata, path = record.split("\t", 1)
        mode, blob, stage = metadata.split()
        entries[path][int(stage)] = f"{mode} blob {blob}\t{path}"
    return entries


def regular_sources(entries: StageEntries, refs: dict[int, str]) -> set[str]:
    """Require a regular file at the original path in all three trees."""
    paths: set[str] = set()
    for path in entries:
        if path in SNAPSHOTS or (RUST_PATH.fullmatch(path) and not is_generated(path)):
            paths.add(path)
    for stage, ref in refs.items():
        if not paths:
            break
        listing = git(LITERAL_PATHS, "ls-tree", "-z", ref, "--", *sorted(paths))
        regular: set[str] = set()
        for line in listing.split(NUL):
            if line.startswith(REGULAR_MODE + " "):
                regular.add(line)
        paths = {path for path in paths if entries[path].get(stage) in regular}
    return paths


def resolve_files(
    stages: str,
    main: str,
    snapshot: str,
    tree: str | None = None,
    *,
    manual: FileContents | None = None,
) -> tuple[FileContents, list[str]]:
    """Resolve the complete file or leave every conflict in it for review."""
    # The footprint job reads Git metadata without installing the Rust parser.
    from reviewed import Reviewed
    from rust_conflicts import clean_source, resolve_rust

    entries = parse_stages(stages)
    base = f"{snapshot}^"
    refs = {STAGE_BASE: base, STAGE_FORK: main, STAGE_UPSTREAM: snapshot}
    paths = regular_sources(entries, refs)
    versions = list(refs.values())
    if tree is not None:
        versions.append(tree)
    requests: list[str] = []
    for path in paths:
        requests.extend(f"{ref}:{path}" for ref in versions)
    blobs = read_blobs(requests)
    records = reviewed_records(main)
    reviewed = Reviewed(records.conflicts)
    complete = complete_files(records.files, entries, paths)
    resolved: FileContents = {}
    reused = 0
    for path in sorted(paths):
        # Local imports write markers to the worktree. Automation reads a Git tree.
        if tree is None:
            marked = Path(path).read_bytes()
        else:
            marked = blobs[f"{tree}:{path}"]
        original = blobs[f"{base}:{path}"]
        fork = blobs[f"{main}:{path}"]
        upstream = blobs[f"{snapshot}:{path}"]
        if not all(clean_source(blob) for blob in (original, fork, upstream)):
            continue
        if path in complete:
            resolved[path] = complete[path]
            reused += 1
            continue
        # Snapshots can only reuse a complete, approved file. Never infer a new baseline.
        if path in SNAPSHOTS:
            continue
        result = resolve_rust(original, fork, upstream, marked)
        if result is None:
            result = reviewed.replay(path, marked)
            if result is not None:
                reused += 1
        if result is not None:
            resolved[path] = result
        elif manual is not None:
            manual[path] = marked
    pending = sorted(entries.keys() - resolved.keys())
    remaining = sum(not is_generated(path) for path in pending)
    print(
        f"Rust rules resolved {len(resolved) - reused} files. "
        f"Reviewed edits resolved {reused} files. {remaining} files require review."
    )
    return resolved, pending


def merge_files(
    snapshot: str,
    main: str,
    candidate: str,
    *,
    manual: FileContents | None = None,
) -> MergeResult:
    try:
        merged = git(
            "-c",
            DIFF3,
            *MERGE_OPTIONS,
            "--no-messages",
            "-z",
            f"--merge-base={snapshot}^",
            main,
            candidate,
        ).removesuffix(NUL)
    except subprocess.CalledProcessError as error:
        if error.returncode != MERGE_CONFLICT_EXIT_CODE:
            raise
        output: str = error.stdout
        merged, stages = output.split(NUL, 1)
        if not stages.strip(NUL):
            raise RuntimeError(
                "Git reported a conflict without unmerged files."
            ) from error
        resolved, pending = resolve_files(stages, main, snapshot, merged, manual=manual)
        return merged, resolved, pending
    return merged, {}, []


def release_tree(snapshot: str, main: str, version: str) -> tuple[str | None, list[str]]:
    """Apply the stable release delta and keep the fork workflows."""
    protect_resolutions(snapshot)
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
    git("update-index", "--add", "--cacheinfo", f"{REGULAR_MODE},{marker},{MARKER}")
    return git("write-tree"), []
