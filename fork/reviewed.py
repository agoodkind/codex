"""[ag] Reuse reviewed Rust edits only for identical three-way conflicts."""

from __future__ import annotations

from collections import defaultdict
from itertools import pairwise
from pathlib import PurePosixPath
from typing import Annotated

from pydantic import BaseModel, ConfigDict, Field

from releases import RESOLUTIONS
from rust_syntax import Conflict, complete_conflicts, valid_rust

CONTEXT_LINES = 3
JSON_INDENT = 2
RECORD_SUFFIX = ".json"
OBJECT_ID_PATTERN = r"^[0-9a-f]{40}$"
ObjectId = Annotated[str, Field(pattern=OBJECT_ID_PATTERN)]

type SourceLines = tuple[bytes, ...]


class ConflictKey(BaseModel, frozen=True, extra="forbid"):
    path: str
    before: SourceLines
    base: SourceLines
    fork: SourceLines
    upstream: SourceLines
    after: SourceLines


class Resolution(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)

    snapshot: ObjectId
    conflict: ConflictKey
    replacement: SourceLines

    def filename(self, release: str, ordinal: int) -> str:
        """Group each import by source path and number its conflicts in file order."""
        source = PurePosixPath(self.conflict.path)
        if source.is_absolute() or ".." in source.parts:
            raise ValueError(f"Invalid conflict path: {source}")
        return f"{RESOLUTIONS}/{release}/{source}.{ordinal:03d}{RECORD_SUFFIX}"

    def encode(self) -> bytes:
        return self.model_dump_json(indent=JSON_INDENT, by_alias=True).encode() + b"\n"


class FileResolution(BaseModel, frozen=True, extra="forbid"):
    """Identify the original file versions and the result from a reviewed merge."""

    snapshot: ObjectId
    path: str
    base: ObjectId
    fork: ObjectId
    upstream: ObjectId
    merged: ObjectId
    result: ObjectId


class Registry(BaseModel):
    conflicts: list[Resolution] = Field(default_factory=list)
    files: list[FileResolution] = Field(default_factory=list)


def source_lines(text: bytes) -> SourceLines:
    """Keep the original line endings, including a missing final newline."""
    return tuple(text.splitlines(keepends=True))


class LocatedConflict(BaseModel):
    hunk: Conflict
    key: ConflictKey


def identify(path: str, marked: bytes) -> list[LocatedConflict]:
    """Match the three inputs and nearby lines without comparing Git's marker labels."""
    hunks = complete_conflicts(marked)
    found: list[LocatedConflict] = []
    seen: set[ConflictKey] = set()
    previous = 0
    for index, hunk in enumerate(hunks):
        end = len(marked)
        if index + 1 < len(hunks):
            end = hunks[index + 1].start
        left = marked[previous : hunk.start].splitlines(keepends=True)
        right = marked[hunk.end : end].splitlines(keepends=True)
        key = ConflictKey(
            path=path,
            before=tuple(left[-CONTEXT_LINES:]),
            base=source_lines(hunk.base),
            fork=source_lines(hunk.ours),
            upstream=source_lines(hunk.theirs),
            after=tuple(right[:CONTEXT_LINES]),
        )
        if key in seen:
            return []
        seen.add(key)
        found.append(LocatedConflict(hunk=hunk, key=key))
        previous = hunk.end
    return found


class Reviewed:
    def __init__(self, records: list[Resolution]) -> None:
        self.matches: dict[ConflictKey, list[bytes]] = defaultdict(list)
        for record in records:
            self.matches[record.conflict].append(b"".join(record.replacement))

    def replay(self, path: str, marked: bytes) -> bytes | None:
        edits = identify(path, marked)
        if not edits:
            return None
        result = bytearray()
        position = 0
        for edit in edits:
            hunk = edit.hunk
            choices = self.matches.get(edit.key)
            if not choices or len(choices) != 1:
                return None
            result.extend(marked[position : hunk.start])
            result.extend(choices[0])
            position = hunk.end
        result.extend(marked[position:])
        candidate = bytes(result)
        if not valid_rust(candidate):
            return None
        return candidate


def unique_replacements(text: bytes, separators: list[bytes]) -> list[bytes] | None:
    """Require the earliest and latest ordered placements to agree at every gap."""
    positions: list[int] = []
    start = 0
    for separator in separators:
        if not separator.strip():
            return None
        position = text.find(separator, start)
        if position < 0:
            return None
        positions.append(position)
        start = position + len(separator)

    # A repeated line can still have only one position between its neighbors.
    end = len(text)
    for index in reversed(range(len(separators))):
        position = text.rfind(separators[index], 0, end)
        if position != positions[index]:
            return None
        end = position

    replacements: list[bytes] = []
    start = 0
    for position, separator in zip(positions, separators, strict=True):
        replacements.append(text[start:position])
        start = position + len(separator)
    replacements.append(text[start:])
    return replacements


def capture(snapshot: str, path: str, marked: bytes, accepted: bytes) -> list[Resolution]:
    """Keep edits only if the unchanged text uniquely separates the replacements."""
    edits = identify(path, marked)
    if not edits or not valid_rust(accepted):
        return []
    prefix = marked[: edits[0].hunk.start]
    suffix = marked[edits[-1].hunk.end :]
    if not accepted.startswith(prefix) or not accepted.endswith(suffix):
        return []
    limit = len(accepted) - len(suffix)
    if limit < len(prefix):
        return []
    separators = [
        marked[left.hunk.end : right.hunk.start] for left, right in pairwise(edits)
    ]
    replacements = unique_replacements(accepted[len(prefix) : limit], separators)
    if replacements is None:
        return []

    records = [
        Resolution(snapshot=snapshot, conflict=edit.key, replacement=source_lines(part))
        for edit, part in zip(edits, replacements, strict=True)
    ]
    if Reviewed(records).replay(path, marked) != accepted:
        return []
    return records


class Recording(BaseModel):
    """Collect new resolutions and flag conflicting edits for manual review."""

    additions: dict[str, Resolution] = Field(default_factory=dict)
    differences: list[str] = Field(default_factory=list)


def select_resolutions(
    release: str, registry: Registry, candidates: dict[str, list[Resolution]]
) -> Recording:
    known = {item.conflict: item.replacement for item in registry.conflicts}
    recording = Recording()
    for path, edits in candidates.items():
        for ordinal, record in enumerate(edits, start=1):
            if record.conflict not in known:
                recording.additions[record.filename(release, ordinal)] = record
                known[record.conflict] = record.replacement
            elif known[record.conflict] != record.replacement:
                recording.differences.append(path)
    return recording
