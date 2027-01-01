"""[ag] Preserve a fork call at the start of a method when upstream changes parameters."""

from __future__ import annotations

import re
from typing import TYPE_CHECKING

from rust_conflicts import (
    ATTRIBUTE,
    BODY_FIELD,
    COMMENT,
    DECLARATIONS,
    FUNCTION,
    FUNCTION_START,
    IMPLEMENTATION,
    SOURCE_FILE,
    TRAIT_FIELD,
    TYPE_FIELD,
    WORD_BOUNDARY,
    appears_once,
    contains_name,
    enclosing,
)
from rust_syntax import capture_group, parse_candidate

if TYPE_CHECKING:
    from tree_sitter import Node

    from rust_syntax import Conflict

HEADER = re.compile(rb"[ \t]*fn (\w+)\(&mut self, [^{}\n#/]+\) \{\n")
CALL = re.compile(rb"(?:[ \t]*// \[ag\] [^\n]*\n)?[ \t]*(self\.\w+\.)(\w+)\(\);\n")


def replacement(hunk: Conflict) -> bytes | None:
    old = HEADER.fullmatch(hunk.base)
    new = HEADER.fullmatch(hunk.theirs)
    if not old or not new or capture_group(old, 1) != capture_group(new, 1):
        return None
    if not hunk.ours.startswith(hunk.base):
        return None
    added = hunk.ours.removeprefix(hunk.base)
    if not CALL.fullmatch(added):
        return None
    return hunk.theirs + added


def has_attribute(node: Node) -> bool:
    previous = node.prev_named_sibling
    while previous and previous.type in COMMENT:
        previous = previous.prev_named_sibling
    return bool(previous and previous.type == ATTRIBUTE)


def method_owner(root: Node, offset: int) -> bytes | None:
    """Require a direct method of an inherent implementation at file scope."""
    method = enclosing(root, offset, FUNCTION)
    if not method or method.start_byte != offset or has_attribute(method):
        return None
    body = method.parent
    if not body or body.type != DECLARATIONS:
        return None
    owner = body.parent
    if not owner or owner.type != IMPLEMENTATION or has_attribute(owner):
        return None
    if not owner.parent or owner.parent.type != SOURCE_FILE:
        return None
    if owner.child_by_field_name(TRAIT_FIELD):
        return None
    receiver = owner.child_by_field_name(TYPE_FIELD)
    if not receiver:
        return None
    return receiver.text


def allowed(
    hunk: Conflict,
    part: bytes,
    offset: int,
    root: Node,
    candidate: bytes,
    fork: bytes,
    upstream: bytes,
) -> bool:
    """Keep upstream's complete method and the original ordering of receiver calls."""
    header = HEADER.fullmatch(hunk.theirs)
    added = hunk.ours.removeprefix(hunk.base)
    call = CALL.fullmatch(added)
    if not header or not call or replacement(hunk) != part:
        return False
    if contains_name(upstream, capture_group(call, 2)):
        return False
    name = capture_group(header, 1)
    declaration = FUNCTION_START + name + WORD_BOUNDARY
    start = offset + len(part) - len(part.lstrip())
    owner = method_owner(root, start)
    if not owner or not appears_once(declaration, candidate):
        return False
    method = enclosing(root, start, FUNCTION)
    if not method or not method.text:
        return False
    body = method.child_by_field_name(BODY_FIELD)
    if not body or body.start_byte != offset + len(hunk.theirs.rstrip()) - 1:
        return False
    # Changes before the next use of the field could alter what the fork call observes.
    remainder = method.text.removeprefix(part.lstrip())
    before, field, rest = remainder.partition(capture_group(call, 1))
    if not field:
        return False
    shared = before + field + rest.partition(b"\n")[0]
    original = method.text.replace(added, b"", 1)
    for source, expected in ((fork, hunk.ours.lstrip() + shared), (upstream, original)):
        position = source.find(expected)
        if position < 0 or not appears_once(declaration, source):
            return False
        parsed = parse_candidate(source)
        if not parsed or method_owner(parsed, position) != owner:
            return False
    return True
