"""[ag] Preserve independent Rust edits to a binding and its expression."""

from __future__ import annotations

import re
from typing import TYPE_CHECKING

from rust_conflicts import (
    ATTRIBUTE,
    BLOCK,
    BODY_FIELD,
    COMMENT,
    FUNCTION,
    FUNCTION_START,
    IMPLEMENTATION,
    LET,
    MACRO,
    TYPE_FIELD,
    contains_name,
    enclosing,
)
from rust_syntax import capture_group, parse_candidate

if TYPE_CHECKING:
    from tree_sitter import Node

    from rust_syntax import Conflict

# Keep the receiver, argument list and destination intact across a method rename.
CALL_BINDING = re.compile(rb"([ \t]*let \w+ = )(\w+\.)(\w+)(\([\w.,& ()]*\));\n")
GUARDED_CALL = re.compile(
    rb"[ \t]*let \w+ = if \w+ \{\n[ \t]+\w+::\w+\n[ \t]*\} else \{\n"
    rb"[ \t]+(\w+\.\w+\([\w.,& ()]*\))\n[ \t]*\};\n"
)
FIELD_CHECK = re.compile(rb"([ \t]*)(self\.\w+ == Some\(\w+\)\n[ \t]+&& !self\.)(\w+)\n")
PREDICATE = re.compile(rb"\w+\(\)\n")
BINDING = re.compile(rb"let (\w+) = ")
SELF_METHOD = rb"\(&self[,)]"
CALL_END = b";\n"
METHOD_GROUP = 3


def renamed_call(hunk: Conflict) -> bytes | None:
    original = CALL_BINDING.fullmatch(hunk.base)
    upstream = CALL_BINDING.fullmatch(hunk.theirs)
    guarded = GUARDED_CALL.fullmatch(hunk.ours)
    if not original or not upstream or not guarded:
        return None
    binding = capture_group(original, 1)
    if not hunk.ours.startswith(binding):
        return None
    old_call = capture_group(guarded, 1)
    if hunk.base != binding + old_call + CALL_END:
        return None
    old_name = capture_group(original, METHOD_GROUP)
    new_name = capture_group(upstream, METHOD_GROUP)
    if old_name == new_name:
        return None
    start, end = original.span(METHOD_GROUP)
    if hunk.theirs != hunk.base[:start] + new_name + hunk.base[end:]:
        return None
    new_call = hunk.theirs.removeprefix(binding).removesuffix(CALL_END)
    return hunk.ours.replace(old_call, new_call, 1)


def bound_predicate(hunk: Conflict) -> bytes | None:
    """The upstream binding must leave the full condition prefix unchanged."""
    original = FIELD_CHECK.fullmatch(hunk.base)
    binding = BINDING.match(hunk.theirs.lstrip())
    if not original or not binding:
        return None
    indent = capture_group(original, 1)
    condition = capture_group(original, 2)
    if hunk.theirs != indent + binding.group() + hunk.base.lstrip():
        return None
    if not hunk.ours.startswith(indent + condition):
        return None
    if not PREDICATE.fullmatch(hunk.ours.removeprefix(indent + condition)):
        return None
    if contains_name(hunk.ours, capture_group(binding, 1)):
        return None
    return indent + binding.group() + hunk.ours.lstrip()


def replacement(hunk: Conflict) -> bytes | None:
    return renamed_call(hunk) or bound_predicate(hunk)


def signature(source: bytes, name: bytes) -> tuple[bytes, bytes] | None:
    """Require a single method definition and compare its owner and full parameters."""
    matches = re.finditer(FUNCTION_START + name + SELF_METHOD, source)
    match = next(matches, None)
    if not match or next(matches, None):
        return None
    root = parse_candidate(source)
    if not root:
        return None
    method = enclosing(root, match.start(), FUNCTION)
    owner = enclosing(root, match.start(), IMPLEMENTATION)
    if not method or not owner or method.start_byte != match.start():
        return None
    receiver = owner.child_by_field_name(TYPE_FIELD)
    body = method.child_by_field_name(BODY_FIELD)
    if not receiver or not receiver.text or not body:
        return None
    return receiver.text, source[match.start() : body.start_byte]


def allowed(
    hunk: Conflict,
    part: bytes,
    offset: int,
    root: Node,
    candidate: bytes,
    fork: bytes,
    upstream: bytes,
) -> bool:
    """Verify the enclosing block before accepting either expression rewrite."""
    if replacement(hunk) != part:
        return False
    start = offset + len(part) - len(part.lstrip())
    statement = enclosing(root, start, LET)
    if not statement or statement.start_byte != start or enclosing(root, start, MACRO):
        return False
    block = statement.parent
    if not block or block.type != BLOCK or not block.text:
        return False
    if candidate.count(block.text) != 1 or block.text.count(part) != 1:
        return False
    previous = statement.prev_named_sibling
    while previous and previous.type in COMMENT:
        previous = previous.prev_named_sibling
    if previous and previous.type == ATTRIBUTE:
        return False

    original = CALL_BINDING.fullmatch(hunk.base)
    incoming = CALL_BINDING.fullmatch(hunk.theirs)
    if original and incoming:
        old = capture_group(original, METHOD_GROUP)
        new = capture_group(incoming, METHOD_GROUP)
        if (
            contains_name(upstream, old)
            or contains_name(fork, new)
            or contains_name(candidate, old)
        ):
            return False
        previous_method = signature(fork, old)
        if not previous_method:
            return False
        owner, header = previous_method
        expected = owner, header.replace(old, new, 1)
        if signature(upstream, new) != expected or signature(candidate, new) != expected:
            return False
        return (
            fork.count(block.text.replace(part, hunk.ours)) == 1
            and upstream.count(block.text.replace(part, hunk.theirs)) == 1
        )
    return (
        fork.count(hunk.ours) == 1
        and upstream.count(block.text.replace(part, hunk.theirs)) == 1
    )
