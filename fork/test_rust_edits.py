"""Verify independent Rust edits against the original imports."""

from __future__ import annotations

import os
import tempfile
import unittest
from unittest.mock import patch

from pydantic import BaseModel

from git_test_support import object_directory
from releases import read_blobs
from rust_conflicts import resolve_rust
from rust_syntax import Conflict, complete_conflicts
from test_rust_conflicts import CODEX_178, CODEX_179, CODEX_180, RUST, HistoricalImport

WIDGET = "codex-rs/tui/src/app/thread_view_lifecycle.rs"
ATTRIBUTE = b"    #[cfg(test)]\n"
CLEAR = b"self.chat_widget.clear_prompt_suggestion();"
CANCEL = b"self.chat_widget.cancel_image_paste();"
PARAMETER_CALL = b"self.chat_widget.clear_prompt_suggestion(thread_provider);"
SPEC = f"{RUST}/core/src/tools/spec_plan.rs"
IDLE = f"{RUST}/tui/src/chatwidget/working_directory.rs"
OLD_ARGUMENTS = b"registry, &handler.tool_name()"
SWAPPED_ARGUMENTS = b"&handler.tool_name(), registry"
CONDITION = b"if blocking_only {"
CHANGED_CONDITION = b"if !blocking_only {"
METHOD_PARAMETERS = b"registry: &ToolRegistry, name: &ToolName"
SWAPPED_PARAMETERS = b"name: &ToolName, registry: &ToolRegistry"
NEW_LOCAL = b"let idle ="
SHADOW_INPUT = b"let thread_id ="
PREDICATE = b"!self.side_conversation_active()"
REVERSED_PREDICATE = b"self.side_conversation_active()"


class MergeInput(BaseModel, frozen=True):
    original: bytes
    fork: bytes
    upstream: bytes
    marked: bytes
    hunk: Conflict

    def reject_upstream_change(self, old: bytes, new: bytes) -> None:
        incoming = self.hunk.theirs
        assert old in incoming
        changed = incoming.replace(old, new, 1)
        result = resolve_rust(
            self.original,
            self.fork,
            self.upstream.replace(incoming, changed, 1),
            self.marked.replace(incoming, changed, 1),
        )
        assert result is None

    def reject_fork_change(self, old: bytes, new: bytes) -> None:
        local = self.hunk.ours
        assert old in local
        changed = local.replace(old, new, 1)
        result = resolve_rust(
            self.original,
            self.fork.replace(local, changed, 1),
            self.upstream,
            self.marked.replace(local, changed, 1),
        )
        assert result is None


def historical_input(release: HistoricalImport, path: str) -> MergeInput:
    with (
        tempfile.TemporaryDirectory() as scratch,
        patch.dict(
            os.environ,
            GIT_OBJECT_DIRECTORY=scratch,
            GIT_ALTERNATE_OBJECT_DIRECTORIES=object_directory(),
        ),
    ):
        tree, _, _ = release.replay()
        refs = (f"{release.snapshot}^", release.base, release.snapshot, tree)
        paths = [f"{ref}:{path}" for ref in refs]
        blobs = read_blobs(paths)
    original, fork, upstream, marked = (blobs[ref] for ref in paths)
    assert resolve_rust(original, fork, upstream, marked) == release.accepted(path)
    (hunk,) = complete_conflicts(marked)
    return MergeInput(
        original=original, fork=fork, upstream=upstream, marked=marked, hunk=hunk
    )


class IndependentEditTests(unittest.TestCase):
    def test_method_rename_requires_unchanged_arguments_and_guard(self) -> None:
        source = historical_input(CODEX_179, SPEC)
        source.reject_upstream_change(OLD_ARGUMENTS, SWAPPED_ARGUMENTS)
        source.reject_fork_change(CONDITION, CHANGED_CONDITION)
        assert METHOD_PARAMETERS in source.upstream
        edited = source.upstream.replace(METHOD_PARAMETERS, SWAPPED_PARAMETERS)
        result = resolve_rust(source.original, source.fork, edited, source.marked)
        assert result is None

    def test_new_local_cannot_shadow_or_reverse_a_condition(self) -> None:
        source = historical_input(CODEX_180, IDLE)
        source.reject_upstream_change(NEW_LOCAL, SHADOW_INPUT)
        source.reject_fork_change(PREDICATE, REVERSED_PREDICATE)

    def test_only_independent_calls_survive_a_parameter_change(self) -> None:
        source = historical_input(CODEX_178, WIDGET)
        for edited in (PARAMETER_CALL, CANCEL):
            with self.subTest(call=edited):
                source.reject_fork_change(CLEAR, edited)

        start = source.hunk.start
        attributed = source.marked[:start] + ATTRIBUTE + source.marked[start:]
        assert (
            resolve_rust(source.original, source.fork, source.upstream, attributed)
            is None
        )

        # The new call must precede the field operation that the fork originally used.
        reordered = source.fork.replace(CANCEL, b"", 1)
        assert reordered != source.fork
        assert (
            resolve_rust(source.original, reordered, source.upstream, source.marked)
            is None
        )
