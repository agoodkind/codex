"""[ag] Resolve independent Rust declarations in a Git diff3 merge."""

from __future__ import annotations

import re
from collections.abc import Iterator

import tree_sitter_rust
from pydantic import BaseModel, Field
from tree_sitter import Language, Node, Parser

RUST = Language(tree_sitter_rust.language())
DIFF3_MARKERS = (b"<<<<<<<", b"|||||||", b"=======", b">>>>>>>")
MARKERS_PER_CONFLICT = len(DIFF3_MARKERS)
NUL = b"\0"
MARKER = re.compile(rb"^(<{7}|\|{7}|={7}|>{7})(?: [^\n]*)?\n", re.MULTILINE)
BLOCK_COMMENT = "block_comment"
COMMENT = frozenset({"line_comment", BLOCK_COMMENT})
ATTRIBUTE = "attribute_item"
BLOCK = "block"
LET = "let_declaration"
EXPRESSION = "expression_statement"
CONDITION = "if_expression"
FALLIBLE = "try_expression"
CALL = "call_expression"
FORBIDDEN_FLOW = frozenset(
    {
        "assignment_expression",
        "compound_assignment_expr",
        "return_expression",
        "break_expression",
        "continue_expression",
        "loop_expression",
        "while_expression",
        "for_expression",
        "let_condition",
        "unsafe_block",
    }
)
ALLOWED_MACROS = frozenset({b"assert!", b"assert_eq!", b"matches!"})
LET_LINE = re.compile(rb"[ \t]*let (\w+) = [^\n;]+;\n")
IF_HEAD = rb"[ \t]*if ((?:\w+\.is_none\(\) && )?)"
IF_LINE = re.compile(IF_HEAD + rb"(\w+) \{\n")
QUALIFIED_IF = re.compile(IF_HEAD + rb"(\w+)\.(\w+) \{\n")
BINDING_WORDS = frozenset({b"let", b"mut"})
DECLARATIONS = "declaration_list"
FIELD_DECLARATIONS = "field_declaration_list"
FIELD_INITIALIZERS = "field_initializer_list"
FUNCTION = "function_item"
IMPLEMENTATION = "impl_item"
MACRO = "macro_invocation"
SOURCE_FILE = "source_file"
STRUCTURE = "struct_item"
STRUCT_ATTRIBUTES = COMMENT | {ATTRIBUTE}
BODY_FIELD = "body"
NAME_FIELD = "name"
KEY_FIELD = "field"
VALUE_FIELD = "value"
TRAIT_FIELD = "trait"
TYPE_FIELD = "type"

LINE_COMMENT = b"//"
METHOD_PREFIX = b"impl Probe {\n"
METHOD_SUFFIX = b"\n}"
INITIALIZER_PREFIX = b"fn probe(){S {\n"
INITIALIZER_SUFFIX = b"\n}}"
MATCHES_PREFIX = b"matches!("
PATH_SEPARATOR = b"::"
TRAILING_COMMA = b","
SELF_TYPE = b"Self"
NONE_VALUE = b"None"
RESETTABLE_TYPES = frozenset({b"bool", b"Option<String>"})
CLONE_OPERATORS = frozenset({b"Arc", b"clone", b"as_ref", b"unwrap_or"})
CLONE_PAIR_SIZE = 2
DISTINCT_FIELDS = 3

WORD_BOUNDARY = rb"\b"
FUNCTION_START = rb"\bfn\s+"
FIELD_END = rb"\s*:"
IMPORT_START = rb"(?m)^use (?:\w+::)+"
IMPORT_END = rb";$"
GUARD = re.compile(rb"\bif\b")
WORD = re.compile(rb"\b\w+\b")
SHORTHAND = re.compile(rb"\s*\w+,\s*")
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


class ResolvedEdit(BaseModel):
    """Offset points to the replacement in the merged Rust file."""

    conflict: Conflict
    replacement: bytes
    offset: int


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


def lines(part: bytes) -> list[bytes]:
    code = (line.strip() for line in part.splitlines())
    return [line for line in code if line and not line.startswith(LINE_COMMENT)]


def enclosing(root: Node, offset: int, kind: str) -> Node | None:
    node = root.descendant_for_byte_range(offset, offset + 1)
    while node and node.type != kind:
        node = node.parent
    return node


def identifiers(part: bytes, pattern: re.Pattern[bytes]) -> dict[bytes, bytes]:
    found: dict[bytes, bytes] = {}
    for line in lines(part):
        match = pattern.fullmatch(line)
        if not match or capture_group(match, 1) in found:
            return {}
        found[capture_group(match, 1)] = capture_group(match, 2)
    return found


def contains_name(source: bytes, name: bytes) -> bool:
    return re.search(WORD_BOUNDARY + name + WORD_BOUNDARY, source) is not None


def appears_once(pattern: bytes, source: bytes) -> bool:
    matches = re.finditer(pattern, source)
    return next(matches, None) is not None and next(matches, None) is None


def imports(part: bytes, removed: bytes, candidate: bytes) -> bool:
    additions = lines(part)
    for line in additions:
        match = IMPORT.fullmatch(line)
        if not match:
            return False
        binding = IMPORT_START + capture_group(match, 1) + IMPORT_END
        if not appears_once(binding, candidate):
            return False
    for line in lines(removed):
        match = IMPORT.fullmatch(line)
        if not match or contains_name(candidate, capture_group(match, 1)):
            return False
    return bool(additions)


def functions(part: bytes) -> list[bytes]:
    root = Parser(RUST).parse(METHOD_PREFIX + part + METHOD_SUFFIX).root_node
    if root.has_error or len(root.named_children) != 1:
        return []
    body = root.named_children[0].child_by_field_name(BODY_FIELD)
    if body is None:
        return []
    names: list[bytes] = []
    for item in body.named_children:
        if item.type in COMMENT:
            continue
        name = item.child_by_field_name(NAME_FIELD)
        if item.type != FUNCTION or name is None or not name.text:
            return []
        names.append(name.text)
    return names


def new_methods(part: bytes, other: bytes, candidate: bytes) -> bool:
    names = functions(part)
    for name in names:
        if contains_name(other, name):
            return False
        if not appears_once(FUNCTION_START + name + WORD_BOUNDARY, candidate):
            return False
    return bool(names)


def alternatives(left: bytes, right: bytes, macro: bytes) -> bool:
    if not macro.startswith(MATCHES_PREFIX) or GUARD.search(macro):
        return False
    fork_lines = lines(left)
    upstream_lines = lines(right)
    if len(fork_lines) != 1 or len(upstream_lines) != 1:
        return False
    first = VARIANT.fullmatch(fork_lines[0])
    second = VARIANT.fullmatch(upstream_lines[0])
    if (
        not first
        or not second
        or capture_group(first, 1) != capture_group(second, 1)
        or capture_group(first, 2) == capture_group(second, 2)
    ):
        return False
    for variant in (first, second):
        path = capture_group(variant, 1) + PATH_SEPARATOR + capture_group(variant, 2)
        if macro.count(path) != 1:
            return False
    return True


def clone_fields(part: bytes) -> dict[bytes, bytes]:
    root = Parser(RUST).parse(INITIALIZER_PREFIX + part + INITIALIZER_SUFFIX).root_node
    if root.has_error:
        return {}
    fields = enclosing(root, len(INITIALIZER_PREFIX) - 1, FIELD_INITIALIZERS)
    if not fields:
        return {}
    result: dict[bytes, bytes] = {}
    for field in fields.named_children:
        if field.type in COMMENT:
            continue
        key = field.child_by_field_name(KEY_FIELD)
        value = field.child_by_field_name(VALUE_FIELD)
        if not key or not key.text or not value or not value.text:
            return {}
        if key.text in result or not CLONE.fullmatch(value.text):
            return {}
        result[key.text] = value.text
    return result


def independent_clones(hunk: Conflict) -> bytes | None:
    """Combine the upstream edit to the first field and the fork edit to the second."""
    left = clone_fields(hunk.ours)
    base = clone_fields(hunk.base)
    right = clone_fields(hunk.theirs)
    if len(base) != CLONE_PAIR_SIZE:
        return None
    if list(left) != list(base) or list(right) != list(base):
        return None
    first, second = base
    if left[first] != base[first] or right[second] != base[second]:
        return None
    first_names = clone_names(left[first], right[first])
    second_names = clone_names(left[second], right[second])
    if not first_names.isdisjoint(second_names):
        return None
    parts = hunk.base.splitlines(keepends=True)
    if len(parts) != CLONE_PAIR_SIZE:
        return None
    start, end = parts
    if hunk.ours.startswith(start) and hunk.theirs.endswith(end):
        return hunk.theirs.removesuffix(end) + hunk.ours.removeprefix(start)
    return None


def clone_names(left: bytes, right: bytes) -> set[bytes]:
    words = {word.group() for word in WORD.finditer(left)}
    words.update(word.group() for word in WORD.finditer(right))
    return words - CLONE_OPERATORS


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
            if self.declared.get(key) not in RESETTABLE_TYPES:
                return False
            if self.initialized.get(key) != value:
                return False
        return True


def declared_owner(container: Node) -> bytes | None:
    """Restrict automatic changes to structs with simple derives."""
    structure = container.parent
    if structure is None or structure.type != STRUCTURE:
        return None
    previous = structure.prev_named_sibling
    while previous and previous.type in STRUCT_ATTRIBUTES:
        if previous.type == ATTRIBUTE and previous.text not in PLAIN_DERIVES:
            return None
        previous = previous.prev_named_sibling
    name = structure.child_by_field_name(NAME_FIELD)
    if not name:
        return None
    return name.text


def edits_owner(container: Node, owner: Node | None, name: bytes | None) -> bool:
    """Require initializers and resets to use the struct from the declaration."""
    if not name or not owner or owner.child_by_field_name(TRAIT_FIELD):
        return False
    receiver = owner.child_by_field_name(TYPE_FIELD)
    if not receiver or receiver.text != name:
        return False
    if container.type != FIELD_INITIALIZERS:
        return True
    expression = container.parent
    if not expression:
        return False
    constructor = expression.child_by_field_name(NAME_FIELD)
    return bool(constructor and constructor.text in {SELF_TYPE, name})


def field_edits(
    added: bytes,
    base: bytes,
    right: bytes,
    container: Node,
    owner: Node | None,
    fields: Fields,
    candidate: bytes,
) -> bool:
    initializers = container.type == FIELD_INITIALIZERS
    if initializers and base and SHORTHAND.fullmatch(added):
        old_values = identifiers(base, DEFAULT)
        new_values = identifiers(right, DEFAULT)
        key = added.strip().removesuffix(TRAILING_COMMA)
        return (
            list(old_values.values()) == list(new_values.values()) == [NONE_VALUE]
            and len({key, *old_values, *new_values}) == DISTINCT_FIELDS
        )
    if container.type == FIELD_DECLARATIONS:
        name = declared_owner(container)
        if not name or (fields.owner and name != fields.owner):
            return False
        fields.owner = name
        pattern, target = FIELD, fields.declared
    elif not edits_owner(container, owner, fields.owner):
        return False
    elif initializers:
        pattern, target = DEFAULT, fields.initialized
    elif container.type == BLOCK and not base:
        pattern, target = RESET, fields.cleared
    else:
        return False
    local = identifiers(added, pattern)
    incoming = identifiers(right, pattern)
    if not local or not incoming or local.keys() & incoming.keys():
        return False
    keys = local.keys() | incoming.keys()
    if keys & target.keys():
        return False
    if container.type != BLOCK:
        for key in keys:
            if not container.text or not appears_once(
                WORD_BOUNDARY + key + FIELD_END, container.text
            ):
                return False
    if base:
        previous = identifiers(base, pattern)
        if not previous or keys & previous.keys():
            return False
        if any(contains_name(candidate, name) for name in previous):
            return False
    target.update(local)
    target.update(incoming)
    return True


def safe_statement(node: Node) -> bool:
    """Accept local bindings, assertions and fallible validation calls."""
    if node.type == EXPRESSION and node.named_children:
        expression = node.named_children[0]
        if expression.type == FALLIBLE:
            if not expression.named_children or expression.named_children[0].type != CALL:
                return False
        elif expression.type not in {MACRO, CONDITION}:
            return False
    elif node.type != LET:
        return False
    pending = [node]
    while pending:
        current = pending.pop()
        if current.type in FORBIDDEN_FLOW:
            return False
        if current.type == MACRO and (
            not current.text or current.text.partition(b"(")[0] not in ALLOWED_MACROS
        ):
            return False
        pending.extend(current.named_children)
    return True


def independent_guard(original: bytes, incoming: bytes, added: bytes) -> bool:
    """Only the receiver of the last flag may change in an existing condition."""
    condition = IF_LINE.fullmatch(original)
    qualified = QUALIFIED_IF.fullmatch(incoming)
    if not condition or not qualified:
        return False
    guard = capture_group(condition, 1)
    if guard != capture_group(qualified, 1):
        return False
    if capture_group(condition, 2) != capture_group(qualified, 3):
        return False
    if any(contains_name(added, capture_group(qualified, i)) for i in (2, 3)):
        return False
    # Fork validation may repeat the original condition without changing its input.
    if guard:
        receiver, _, _ = guard.partition(b".")
        test = guard.removesuffix(b" && ")
        validation = added.lstrip().removeprefix(b"if " + test + b" {")
        if contains_name(validation, receiver):
            return False
    return True


def independent_statements(hunk: Conflict, block: Node, offset: int) -> bool:
    """Keep complete fork statements beside a separate upstream edit in one block."""
    original, incoming = hunk.base, hunk.theirs
    if not original or hunk.ours.count(original) != 1:
        return False
    before, _, after = hunk.ours.partition(original)
    if bool(before) == bool(after):
        return False
    added = before or after
    start = offset + len(before)
    first_byte = start + len(incoming) - len(incoming.lstrip())
    statement = enclosing(block, first_byte, LET)
    binding = LET_LINE.fullmatch(original)
    updated = LET_LINE.fullmatch(incoming)
    if binding and updated:
        if capture_group(binding, 1) != capture_group(updated, 1):
            return False
        if (
            not statement
            or statement.parent != block
            or statement.text != incoming.strip()
        ):
            return False
        names = {word.group() for word in WORD.finditer(original + incoming)}
        if any(contains_name(added, name) for name in names - BINDING_WORDS):
            return False
    else:
        if not before or not independent_guard(original, incoming, added):
            return False
        statement = enclosing(block, first_byte, EXPRESSION)
        if (
            not statement
            or statement.parent != block
            or statement.start_byte != first_byte
        ):
            return False
    # Reject split statements, attached attributes and edits inside nested expressions.
    left = offset
    if after:
        left += len(incoming)
    return complete_statements(block, left, left + len(added))


def complete_statements(block: Node, left: int, right: int) -> bool:
    """Reject edits that cut through a statement or separate an attribute from it."""
    found = False
    for node in block.named_children:
        if node.end_byte <= left or node.start_byte >= right:
            continue
        if node.start_byte < left or node.end_byte > right:
            return False
        if node.type in COMMENT:
            continue
        if not safe_statement(node):
            return False
        found = True
    return found


def replacement(hunk: Conflict) -> bytes | None:
    import rust_expressions
    import rust_methods

    change = rust_methods.replacement(hunk) or rust_expressions.replacement(hunk)
    if change is not None:
        return change
    if not hunk.base:
        return hunk.ours + hunk.theirs
    if hunk.ours.endswith(hunk.base):
        return hunk.ours.removesuffix(hunk.base) + hunk.theirs
    if hunk.ours.startswith(hunk.base) and (
        not hunk.theirs or LET_LINE.fullmatch(hunk.base)
    ):
        return hunk.theirs + hunk.ours.removeprefix(hunk.base)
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
    import rust_expressions
    import rust_methods

    left, base, right = hunk.ours, hunk.base, hunk.theirs
    start = offset + len(part) - len(part.lstrip())
    if not lines(part):
        return False
    container = root.named_descendant_for_byte_range(offset, offset + len(part))
    if not container or enclosing(root, start, BLOCK_COMMENT):
        return False
    macro = enclosing(root, start, MACRO)
    if macro:
        return (
            not base and macro.text is not None and alternatives(left, right, macro.text)
        )
    # A shared attribute could apply to a different item after combining the edits.
    for sibling in reversed(container.named_children):
        if sibling.end_byte <= offset and sibling.type not in COMMENT:
            if sibling.type == ATTRIBUTE:
                return False
            break
    if container.type == SOURCE_FILE:
        if not right and base:
            old = MODULE.fullmatch(base)
            new = MODULE.fullmatch(part)
            if old and new:
                return (
                    capture_group(old, 1) != capture_group(new, 1)
                    and capture_group(old, 2) != capture_group(new, 2)
                    and capture_group(old, 2) not in candidate
                    and candidate.count(new.group()) == 1
                )
        if not base or not right:
            # Interleaved imports need a reviewer to combine the two groups.
            local = lines(left)
            incoming = lines(right)
            if local and incoming and local[-1] > incoming[0]:
                return False
            return imports(part, base, candidate)
    if rust_methods.replacement(hunk) is not None:
        return rust_methods.allowed(hunk, part, offset, root, candidate, fork, upstream)
    if rust_expressions.replacement(hunk) is not None:
        return rust_expressions.allowed(
            hunk, part, offset, root, candidate, fork, upstream
        )
    if container.type == BLOCK and base and right:
        return independent_statements(hunk, container, offset)
    initializers = container.type == FIELD_INITIALIZERS
    if base and not left.endswith(base):
        return initializers and independent_clones(hunk) == part
    added = left.removesuffix(base)
    if not lines(added) or not lines(right):
        return False
    owner = enclosing(root, start, IMPLEMENTATION)
    if (
        owner
        and not owner.child_by_field_name(TRAIT_FIELD)
        and container.type == DECLARATIONS
    ):
        if not new_methods(added, upstream, candidate):
            return False
        if not base:
            return new_methods(right, fork, candidate)
        # Only the upstream side may edit the adjacent method.
        before = HEADER.fullmatch(base)
        after = HEADER.fullmatch(right)
        if not before or not after or capture_group(before, 1) != capture_group(after, 1):
            return False
        if contains_name(added, capture_group(before, 1)):
            return False
        # Require the entire revised method to survive intact, including its body.
        method = enclosing(root, offset + len(added) + after.start(1), FUNCTION)
        return bool(method and method.text and method.text in upstream)
    return field_edits(added, base, right, container, owner, fields, candidate)


def member_names(source: bytes) -> set[bytes]:
    return {capture_group(match, 1) for match in MEMBER.finditer(source)}


def resolve_rust(
    base: bytes, fork: bytes, upstream: bytes, marked: bytes
) -> bytes | None:
    """Return the complete file only when every conflict qualifies."""
    hunks = complete_conflicts(marked)
    if not hunks:
        return None
    previous = 0
    result = bytearray()
    edits: list[ResolvedEdit] = []
    for hunk in hunks:
        part = replacement(hunk)
        if part is None:
            return None
        result.extend(marked[previous : hunk.start])
        edits.append(ResolvedEdit(conflict=hunk, replacement=part, offset=len(result)))
        result.extend(part)
        previous = hunk.end
    result.extend(marked[previous:])
    candidate = bytes(result)
    root = parse_candidate(candidate)
    if root is None:
        return None
    # A new method can depend on a field that the other branch removed elsewhere.
    existing = member_names(base)
    remaining = member_names(candidate)
    for side in (fork, upstream):
        removed = existing - member_names(side)
        if removed & remaining:
            return None
    fields = Fields()
    for edit in edits:
        if not allowed(
            edit.conflict,
            edit.replacement,
            edit.offset,
            root,
            fields,
            fork,
            upstream,
            candidate,
        ):
            return None
    if not fields.complete():
        return None
    return candidate
