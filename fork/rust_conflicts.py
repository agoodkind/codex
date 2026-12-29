"""[ag] Resolve independent Rust declarations in a Git diff3 merge."""

from __future__ import annotations

import re
from collections.abc import Iterator

import tree_sitter_rust
from pydantic import BaseModel, Field
from tree_sitter import Language, Node, Parser

RUST = Language(tree_sitter_rust.language())
MARKER = re.compile(rb"^(<{7}|\|{7}|={7}|>{7})(?: [^\n]*)?\n", re.MULTILINE)
COMMENT = {"line_comment", "block_comment"}
PLAIN_DERIVES = {b"#[derive(Clone)]", b"#[derive(Debug)]"}
IMPORT = re.compile(rb"use (?:\w+::)+(\w+);")
MODULE = re.compile(rb'#\[path = "([\w/]+\.rs)"\]\nmod (\w+);\n')
FIELD = re.compile(rb"(?:pub(?:\(\w+\))? )?(\w+): ([\w:<>]+),")
DEFAULT = re.compile(rb"(\w+): (None|false|Vec::new\(\)|Default::default\(\)),")
RESET = re.compile(rb"self\.(\w+) = (None|false);")
VARIANT = re.compile(rb"\| (\w+)::(\w+)(?:\(\.\.\)|\(_\)| \{ \.\. \})?")
HEADER = re.compile(rb"\s*(?:pub(?:\(\w+\))? )?fn (\w+)\([^{}]*\)\s*\{\s*")
MEMBER = re.compile(rb"\bself\s*\.\s*(\w+)\b(?!\s*\()")
CLONE = re.compile(
    rb"(?:Arc::clone\(\s*\w+\s*\.as_ref\(\)\s*\.unwrap_or\(&\w+\),?\s*\)"
    rb"|\w+(?:\.\w+)*\.clone\(\))"
)


class Conflict(BaseModel):
    start: int
    end: int
    ours: bytes
    base: bytes
    theirs: bytes


def conflicts(marked: bytes) -> Iterator[Conflict]:
    markers = list(MARKER.finditer(marked))
    if len(markers) % 4:
        return
    for index in range(0, len(markers), 4):
        left, base, divider, right = markers[index : index + 4]
        if (left[1], base[1], divider[1], right[1]) != (
            b"<<<<<<<",
            b"|||||||",
            b"=======",
            b">>>>>>>",
        ):
            return
        yield Conflict(
            start=left.start(),
            end=right.end(),
            ours=marked[left.end() : base.start()],
            base=marked[base.end() : divider.start()],
            theirs=marked[divider.end() : right.start()],
        )


def lines(part: bytes) -> list[bytes]:
    return [
        line.strip()
        for line in part.splitlines()
        if line.strip() and not line.lstrip().startswith(b"//")
    ]


def enclosing(root: Node, offset: int, kind: str) -> Node | None:
    node = root.descendant_for_byte_range(offset, offset + 1)
    while node and node.type != kind:
        node = node.parent
    return node


def identifiers(part: bytes, pattern: re.Pattern[bytes]) -> dict[bytes, bytes]:
    found: dict[bytes, bytes] = {}
    for line in lines(part):
        match = pattern.fullmatch(line)
        if not match or match[1] in found:
            return {}
        found[match[1]] = match[2]
    return found


def imports(part: bytes, removed: bytes, candidate: bytes) -> bool:
    for line in lines(part):
        match = IMPORT.fullmatch(line)
        if not match:
            return False
        binding = rb"(?m)^use (?:\w+::)+" + match[1] + rb";$"
        if len(re.findall(binding, candidate)) != 1:
            return False
    for line in lines(removed):
        match = IMPORT.fullmatch(line)
        if not match or re.search(rb"\b" + match[1] + rb"\b", candidate):
            return False
    return bool(lines(part))


def functions(part: bytes) -> list[bytes]:
    root = Parser(RUST).parse(b"impl Probe {\n" + part + b"\n}").root_node
    if root.has_error or len(root.named_children) != 1:
        return []
    body = root.named_children[0].child_by_field_name("body")
    if body is None:
        return []
    names: list[bytes] = []
    for item in body.named_children:
        if item.type in COMMENT:
            continue
        name = item.child_by_field_name("name")
        if item.type != "function_item" or name is None or not name.text:
            return []
        names.append(name.text)
    return names


def new_methods(part: bytes, other: bytes, candidate: bytes) -> bool:
    names = functions(part)
    for name in names:
        if re.search(rb"\b" + name + rb"\b", other):
            return False
        if len(re.findall(rb"\bfn\s+" + name + rb"\b", candidate)) != 1:
            return False
    return bool(names)


def alternatives(left: bytes, right: bytes, macro: bytes) -> bool:
    if not macro.startswith(b"matches!(") or re.search(rb"\bif\b", macro):
        return False
    if len(lines(left)) != 1 or len(lines(right)) != 1:
        return False
    first = VARIANT.fullmatch(lines(left)[0])
    second = VARIANT.fullmatch(lines(right)[0])
    if not first or not second or first[1] != second[1] or first[2] == second[2]:
        return False
    return all(macro.count(item[1] + b"::" + item[2]) == 1 for item in (first, second))


def clone_fields(part: bytes) -> dict[bytes, bytes]:
    root = Parser(RUST).parse(b"fn probe(){S {\n" + part + b"\n}}").root_node
    if root.has_error:
        return {}
    fields = enclosing(root, len(b"fn probe(){S {"), "field_initializer_list")
    if not fields:
        return {}
    result: dict[bytes, bytes] = {}
    for field in fields.named_children:
        if field.type in COMMENT:
            continue
        key = field.child_by_field_name("field")
        value = field.child_by_field_name("value")
        if not key or not key.text or not value or not value.text:
            return {}
        if key.text in result or not CLONE.fullmatch(value.text):
            return {}
        result[key.text] = value.text
    return result


def independent_clones(hunk: Conflict) -> bytes | None:
    # One side changes the first initializer and the other changes the second.
    left, base, right = map(clone_fields, (hunk.ours, hunk.base, hunk.theirs))
    if len(base) != 2 or list(left) != list(base) or list(right) != list(base):
        return None
    first, second = base
    if left[first] != base[first] or right[second] != base[second]:
        return None
    names: list[set[bytes]] = []
    for key in base:
        words = re.findall(rb"\b\w+\b", left[key] + b" " + right[key])
        names.append(set(words) - {b"Arc", b"clone", b"as_ref", b"unwrap_or"})
    if not names[0].isdisjoint(names[1]):
        return None
    parts = hunk.base.splitlines(keepends=True)
    if len(parts) != 2:
        return None
    start, end = parts
    if hunk.ours.startswith(start) and hunk.theirs.endswith(end):
        return hunk.theirs.removesuffix(end) + hunk.ours.removeprefix(start)
    return None


class Fields(BaseModel):
    owner: bytes | None = None
    declared: dict[bytes, bytes] = Field(default_factory=dict)
    initialized: dict[bytes, bytes] = Field(default_factory=dict)
    cleared: dict[bytes, bytes] = Field(default_factory=dict)

    def complete(self) -> bool:
        if (
            self.declared
            and self.initialized
            and self.declared.keys() != self.initialized.keys()
        ):
            return False
        for key, value in self.cleared.items():
            if self.declared.get(key) not in {b"bool", b"Option<String>"}:
                return False
            if self.initialized.get(key) != value:
                return False
        return True


def field_edits(
    added: bytes,
    base: bytes,
    right: bytes,
    container: Node,
    owner: Node | None,
    fields: Fields,
    candidate: bytes,
) -> bool:
    initializers = container.type == "field_initializer_list"
    if initializers and base and re.fullmatch(rb"\s*\w+,\s*", added):
        old_values = identifiers(base, DEFAULT)
        new_values = identifiers(right, DEFAULT)
        key = added.strip().removesuffix(b",")
        return (
            list(old_values.values()) == list(new_values.values()) == [b"None"]
            and len({key, *old_values, *new_values}) == 3
        )
    if container.type == "field_declaration_list":
        structure = container.parent
        if structure is None or structure.type != "struct_item":
            return False
        previous_item = structure.prev_named_sibling
        while previous_item and previous_item.type in COMMENT | {"attribute_item"}:
            if (
                previous_item.type == "attribute_item"
                and previous_item.text not in PLAIN_DERIVES
            ):
                return False
            previous_item = previous_item.prev_named_sibling
        name = structure.child_by_field_name("name")
        if not name or not name.text:
            return False
        if fields.owner and name.text != fields.owner:
            return False
        fields.owner = name.text
        pattern, target = FIELD, fields.declared
    else:
        if not owner or owner.child_by_field_name("trait"):
            return False
        receiver = owner.child_by_field_name("type")
        if not receiver or not fields.owner or receiver.text != fields.owner:
            return False
        if initializers:
            expression = container.parent
            if not expression:
                return False
            constructor = expression.child_by_field_name("name")
            if not constructor or constructor.text not in {b"Self", fields.owner}:
                return False
            pattern, target = DEFAULT, fields.initialized
        elif container.type == "block" and not base:
            pattern, target = RESET, fields.cleared
        else:
            return False
    mine = identifiers(added, pattern)
    incoming = identifiers(right, pattern)
    if not mine or not incoming or mine.keys() & incoming.keys():
        return False
    keys = mine.keys() | incoming.keys()
    if keys & target.keys():
        return False
    if container.type != "block":
        for key in keys:
            if (
                not container.text
                or len(re.findall(rb"\b" + key + rb"\s*:", container.text)) != 1
            ):
                return False
    if base:
        previous = identifiers(base, pattern)
        if not previous or keys & previous.keys():
            return False
        if any(re.search(rb"\b" + name + rb"\b", candidate) for name in previous):
            return False
    target.update(mine)
    target.update(incoming)
    return True


def replacement(hunk: Conflict) -> bytes | None:
    if not hunk.base:
        return hunk.ours + hunk.theirs
    if hunk.ours.endswith(hunk.base):
        return hunk.ours.removesuffix(hunk.base) + hunk.theirs
    if hunk.ours.startswith(hunk.base) and not hunk.theirs:
        return hunk.ours.removeprefix(hunk.base)
    return independent_clones(hunk)


def allowed(
    hunk: Conflict,
    part: bytes,
    offset: int,
    root: Node,
    fields: Fields,
    fork: bytes,
    upstream: bytes,
    candidate: bytes,
) -> bool:
    left, base, right = hunk.ours, hunk.base, hunk.theirs
    start = offset + len(part) - len(part.lstrip())
    if not lines(part):
        return False
    container = root.named_descendant_for_byte_range(offset, offset + len(part))
    if not container or enclosing(root, start, "block_comment"):
        return False
    macro = enclosing(root, start, "macro_invocation")
    if macro:
        return (
            not base and macro.text is not None and alternatives(left, right, macro.text)
        )
    # A shared attribute could apply to a different item after combining the edits.
    for sibling in reversed(container.named_children):
        if sibling.end_byte <= offset and sibling.type not in COMMENT:
            if sibling.type == "attribute_item":
                return False
            break
    if container.type == "source_file":
        if not right and base:
            old = MODULE.fullmatch(base)
            new = MODULE.fullmatch(part)
            if old and new:
                return (
                    old[1] != new[1]
                    and old[2] != new[2]
                    and old[2] not in candidate
                    and candidate.count(new[0]) == 1
                )
        if not base or not right:
            return imports(part, base, candidate)
    initializers = container.type == "field_initializer_list"
    if base and not left.endswith(base):
        return initializers and independent_clones(hunk) == part
    added = left.removesuffix(base)
    if not lines(added) or not lines(right):
        return False
    owner = enclosing(root, start, "impl_item")
    if (
        owner
        and not owner.child_by_field_name("trait")
        and container.type == "declaration_list"
    ):
        if not new_methods(added, upstream, candidate):
            return False
        if not base:
            return new_methods(right, fork, candidate)
        # Only the upstream side may edit the adjacent method.
        before = HEADER.fullmatch(base)
        after = HEADER.fullmatch(right)
        if not before or not after or before[1] != after[1]:
            return False
        if re.search(rb"\b" + before[1] + rb"\b", added):
            return False
        # Require the entire revised method to survive intact, including its body.
        method = enclosing(root, offset + len(added) + after.start(1), "function_item")
        return bool(method and method.text and method.text in upstream)
    return field_edits(added, base, right, container, owner, fields, candidate)


def resolve_rust(
    base: bytes, fork: bytes, upstream: bytes, marked: bytes
) -> bytes | None:
    """Return the complete file only when every conflict qualifies."""
    for source in (base, fork, upstream):
        if MARKER.search(source) or b"\0" in source:
            return None
    hunks = list(conflicts(marked))
    if not hunks or len(hunks) * 4 != len(MARKER.findall(marked)):
        return None
    previous = 0
    result = bytearray()
    edits: list[tuple[Conflict, bytes, int]] = []
    for hunk in hunks:
        part = replacement(hunk)
        if part is None:
            return None
        result.extend(marked[previous : hunk.start])
        edits.append((hunk, part, len(result)))
        result.extend(part)
        previous = hunk.end
    result.extend(marked[previous:])
    candidate = bytes(result)
    root = Parser(RUST).parse(candidate).root_node
    if root.has_error or MARKER.search(candidate):
        return None
    # A new method can depend on a field that the other branch removed elsewhere.
    existing = set(MEMBER.findall(base))
    remaining = set(MEMBER.findall(candidate))
    for side in (fork, upstream):
        if (existing - set(MEMBER.findall(side))) & remaining:
            return None
    fields = Fields()
    for conflict, change, start in edits:
        if not allowed(conflict, change, start, root, fields, fork, upstream, candidate):
            return None
    if not fields.complete():
        return None
    return candidate
