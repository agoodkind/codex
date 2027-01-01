"""Parse complete diff3 hunks and validate Rust source before resolving edits."""

from __future__ import annotations

import re
from collections.abc import Iterator

import tree_sitter_rust
from pydantic import BaseModel
from tree_sitter import Language, Node, Parser

RUST = Language(tree_sitter_rust.language())
DIFF3_MARKERS = (b"<<<<<<<", b"|||||||", b"=======", b">>>>>>>")
MARKERS_PER_CONFLICT = len(DIFF3_MARKERS)
NUL = b"\0"
MARKER = re.compile(rb"^(<{7}|\|{7}|={7}|>{7})(?: [^\n]*)?\n", re.MULTILINE)


class Conflict(BaseModel):
    start: int
    end: int
    ours: bytes
    base: bytes
    theirs: bytes


def clean_source(content: bytes) -> bool:
    return NUL not in content and not MARKER.search(content)


def parse_candidate(content: bytes) -> Node | None:
    if not clean_source(content):
        return None
    root = Parser(RUST).parse(content).root_node
    if root.has_error:
        return None
    return root


def valid_rust(content: bytes) -> bool:
    return parse_candidate(content) is not None


def capture_group(match: re.Match[bytes], index: int) -> bytes:
    """Read a required capture as bytes. The Rust patterns use only mandatory groups."""
    start, end = match.span(index)
    if start < 0:
        raise ValueError("Expected a Rust pattern to capture the requested group.")
    return match.string[start:end]


def conflicts(marked: bytes) -> Iterator[Conflict]:
    markers = list(MARKER.finditer(marked))
    if len(markers) % MARKERS_PER_CONFLICT:
        return
    for index in range(0, len(markers), MARKERS_PER_CONFLICT):
        group = markers[index : index + MARKERS_PER_CONFLICT]
        if tuple(capture_group(marker, 1) for marker in group) != DIFF3_MARKERS:
            return
        left, base, divider, right = group
        yield Conflict(
            start=left.start(),
            end=right.end(),
            ours=marked[left.end() : base.start()],
            base=marked[base.end() : divider.start()],
            theirs=marked[divider.end() : right.start()],
        )


def complete_conflicts(marked: bytes) -> list[Conflict]:
    """Reject the entire file if a malformed marker follows a valid conflict."""
    hunks = list(conflicts(marked))
    marker_count = sum(1 for _ in MARKER.finditer(marked))
    if len(hunks) * MARKERS_PER_CONFLICT != marker_count:
        return []
    return hunks
