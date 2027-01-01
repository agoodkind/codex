"""[ag] Verify Rust conflict handling against the files the fork merged."""

from __future__ import annotations

import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from pydantic import BaseModel

import resolve
from footprint import reverse_matches
from git_test_support import (
    GIT_EMAIL,
    GIT_USER,
    GitTestCase,
    expect_error,
    object_directory,
)
from keymap_snapshots import SNAPSHOTS
from releases import (
    MARKER,
    REGULAR_MODE,
    RESOLUTIONS,
    REVERSE_ROOT,
    WHOLE_FILE_SUFFIX,
    WORKFLOWS,
    MergeResult,
    git,
    is_generated,
    merge_files,
    read_blobs,
    records_snapshot,
    release_tree,
    reviewed_records,
)
from resolve import staged_file
from reviewed import FileResolution, Resolution, Reviewed, capture, source_lines
from rust_conflicts import resolve_rust
from rust_syntax import complete_conflicts, valid_rust
from versions import IMPORT_PREFIX

RUST = "codex-rs"
KEYMAP_IMPORT = f"{RESOLUTIONS}/main-2026-12-28"
OTHER_SNAPSHOT = f"{RUST}/tui/src/snapshots/other.snap"
SNAPSHOT_ERROR = "Unsupported snapshot resolution"
SOURCE_ROOT = Path(__file__).resolve().parents[1]
RECONNECT = f"{RUST}/tui/src/app/reconnect.rs"
RECONNECT_CONFLICTS = 10
RESUME = f"{RUST}/tui/src/app/resume_preparation.rs"
RESUME_RECORD = f"{RESOLUTIONS}/0.178.0/{RESUME}{WHOLE_FILE_SUFFIX}"
CHANGED_RESULT = "Check the recorded merge and result"
COMMENT_START = b"/*\n"
COMMENT_END = b"*/\n"
FORK_START = "0950ffccea32ca9e37f161a45230bfb88eb39f94"
FIRST_STABLE = "895cb4154e04ed0ed0d14a7dab4d572e755e0f4d"
FIRST_UPDATE = "c85614329dcfa141ee2b036fb981a86b1563cbf9"
FIRST_SNAPSHOT = "ec77c7929f2d1c5845350215ecb2e06b4bcc472d"
FIRST_CANDIDATE = "18cf398c301351cc268170e16995178db4241a91"
HISTORY_REPAIR = "4b76b07b448d92915e6067cd059e44ebe8832275"
KEYBOARD_UPDATE = "1f2c6ba61ed17275740b31ea0f56c174dcf3c427"
KEYBOARD_SOURCE = "cfbdbdcc4a6308425c91e70d30fca332f1bdd530"
CATALOG = f"{RUST}/codex-mcp/src/client_tool_catalog.rs"
SERVER = f"{RUST}/app-server/src/lib.rs"
TURN_INPUT = f"{RUST}/core/src/session/turn_input.rs"
WORKFLOW = f"{WORKFLOWS}/check.yml"
WORKFLOW_BODY = "name: Check\n"
INVALID_RECORD = "[]"
UNRELATED_EDIT = b"// unrelated\n"
INVALID_RUST = b"}\n"
STAGED_CONFLICT = "Review local edits"
UPSTREAM_CONFLICT = "Upstream changed"
LOADER = "config/src/loader/mod.rs"
HOOKS = "core/tests/suite/hooks.rs"
REJECTED_ADDITIONS = (
    (LOADER, b"let mut config = config;", b"let options = other;"),
    (
        LOADER,
        b"if disabled_reason.is_none() {",
        b"let disabled_reason = other; if ready {",
    ),
    (HOOKS, b"let inputs =", b"let server ="),
    (HOOKS, b"let inputs =", b"return; let inputs ="),
    (HOOKS, b"let inputs =", b"let inputs = { return; }; let inputs ="),
)


class HistoricalImport(BaseModel, frozen=True):
    version: str
    merged: str
    snapshot: str
    conflict_count: int
    automatic: frozenset[str]
    manual: dict[str, str]
    previous_snapshot: str | None = None

    @property
    def base(self) -> str:
        return f"{self.merged}^"

    def replay(self, *, main: str | None = None) -> MergeResult:
        source = self.snapshot
        if self.previous_snapshot:
            # The main import used the stable tree as its base, not its Git parent.
            tree = git("rev-parse", f"{source}^{{tree}}")
            source = git(
                "commit-tree", tree, "-p", self.previous_snapshot, "-m", self.version
            )
        if main is None:
            main = self.base
        return merge_files(source, main, source)

    def accepted(self, path: str) -> bytes:
        reference = f"{self.merged}:{path}"
        return read_blobs([reference])[reference]


class PreparedImport(BaseModel, frozen=True):
    main: str
    snapshot: str


CODEX_178 = HistoricalImport(
    version="0.178.0",
    merged="b15883f787179980b0d92eecb70796e955bf0a33",
    snapshot="c545ff7e6f08b91f46f2b5f534c7e5bade45d368",
    conflict_count=23,
    automatic=frozenset(
        {
            "codex-mcp/src/client_tool_catalog.rs",
            "codex-mcp/src/connection_manager.rs",
            "codex-mcp/src/runtime.rs",
            "core/src/session/turn_suspension.rs",
            "tui/src/app/thread_view_lifecycle.rs",
            "tui/src/bottom_pane/mod.rs",
            "tui/src/chatwidget/turn_lifecycle.rs",
        }
    ),
    manual={
        "app-server/src/lib.rs": "Cancel before closing the private connection",
        "tui/src/app/app_server_events.rs": "Preserve notification dispatch order",
        "tui/src/app/resume_preparation.rs": "Update permissions at the second call",
    },
)
CODEX_179 = HistoricalImport(
    version="0.179.0",
    merged="f383b1236b8f411db5dc68319d19a9a10ebf05dc",
    snapshot="4726df1be92eef773d705e36c679500c653ec5d9",
    conflict_count=21,
    automatic=frozenset(
        {
            "core/src/codex_thread.rs",
            "core/src/tools/spec_plan.rs",
            "core/src/session/turn_input.rs",
            "tui/src/app/event_dispatch.rs",
            "tui/src/bottom_pane/mod.rs",
        }
    ),
    manual={
        "app-server/src/lib.rs": "Combine logging directives without shadowing",
        "cli/src/main.rs": "Update both platform implementations",
        "tui/src/config_panel/mod.rs": "Keep settings in display order",
    },
)
CODEX_180 = HistoricalImport(
    version="0.180.0",
    merged="624304a63ec7ec12b868b3cc880fc0e2b640afd5",
    snapshot="6ba7bf2967f8a4b2d26290d67a1b553c867f20eb",
    conflict_count=33,
    automatic=frozenset(
        {
            "app-server/src/request_processors/thread_processor.rs",
            LOADER,
            HOOKS,
            "tui/src/chatwidget/image_submission.rs",
            "tui/src/chatwidget/working_directory.rs",
            "model-provider/src/provider.rs",
            "tui/src/app_event_sender.rs",
            "tui/src/bottom_pane/mod.rs",
        }
    ),
    manual={
        "app-server-protocol/src/protocol/thread_history_tests.rs": "Add test field",
        "core/src/session/turn_input.rs": "Validate before changing session state",
        "core/src/tasks/mod.rs": "Preserve the order of task scopes",
        "model-provider/src/models_endpoint.rs": "Update auth field access",
        "tui/src/app/startup.rs": "Update focus before handling input",
        "tui/src/chatwidget/model_popup_state.rs": "Combine provider change handling",
        "tui/src/chatwidget/tests/questions_tests.rs": "Remove stale recovery cases",
    },
)
MAIN_IMPORT = HistoricalImport(
    version="OpenAI main",
    merged="269e7772d6c87af8ddba5938b2bd9e2513266c5c",
    snapshot="8eb11e410dab255ba2cb9ab4545b73e4805a3e1a",
    previous_snapshot=CODEX_180.snapshot,
    conflict_count=105,
    automatic=frozenset({"tui/src/local_settings.rs"}),
    manual={
        "tui/src/chatwidget/tests/model_picker_tests.rs": "Review interleaved imports",
    },
)
IMPORTS = (CODEX_178, CODEX_179, CODEX_180, MAIN_IMPORT)


def unresolved(path: str, main: str, snapshot: str) -> bytes:
    manual: dict[str, bytes] = {}
    merge_files(snapshot, main, snapshot, manual=manual)
    return manual[path]


def stage_blob(path: str, blob: str) -> None:
    git("update-index", "--add", "--cacheinfo", REGULAR_MODE, blob, path)


def stage_text(path: str, content: str) -> str:
    blob = git("hash-object", "-w", "--stdin", stdin=content)
    stage_blob(path, blob)
    return blob


def commit_index(message: str, parent: str | None = None) -> str:
    parents: list[str] = []
    if parent is not None:
        parents.extend(("-p", parent))
    return git("commit-tree", git("write-tree"), *parents, "-m", message)


def restore_accepted(release: HistoricalImport, path: str) -> None:
    git("restore", f"--source={release.merged}", "--staged", "--worktree", "--", path)


class HistoricalImports(unittest.TestCase):
    def setUp(self) -> None:
        # Git can read the original snapshots but writes merge trees only to scratch.
        scratch = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(
            patch.dict(
                os.environ,
                GIT_AUTHOR_NAME=GIT_USER,
                GIT_AUTHOR_EMAIL=GIT_EMAIL,
                GIT_COMMITTER_NAME=GIT_USER,
                GIT_COMMITTER_EMAIL=GIT_EMAIL,
                GIT_OBJECT_DIRECTORY=scratch,
                GIT_INDEX_FILE=str(Path(scratch) / "index"),
                GIT_ALTERNATE_OBJECT_DIRECTORIES=object_directory(),
            )
        )

    def test_imports_without_conflicts(self) -> None:
        assert git("rev-parse", f"{FORK_START}^{{tree}}") == git(
            "rev-parse", f"{FIRST_STABLE}^{{tree}}"
        )
        assert git("rev-parse", f"{HISTORY_REPAIR}^{{tree}}") == git(
            "rev-parse", f"{HISTORY_REPAIR}^^{{tree}}"
        )
        for merged, source, candidate in (
            (FIRST_UPDATE, FIRST_SNAPSHOT, FIRST_CANDIDATE),
            (KEYBOARD_UPDATE, KEYBOARD_SOURCE, KEYBOARD_SOURCE),
        ):
            with self.subTest(merged=merged):
                tree, resolved, pending = merge_files(source, f"{merged}^", candidate)
                assert not resolved
                assert not pending
                assert tree == git("rev-parse", f"{merged}^{{tree}}")

    def test_reviewed_edits_reproduce_the_accepted_files(self) -> None:
        directory = resolve.ROOT / RESOLUTIONS
        records = [
            Resolution.model_validate_json(path.read_bytes(), strict=True)
            for path in sorted(directory.rglob("*.rs.[0-9]*.json"))
        ]
        for release in IMPORTS:
            # Test recorded edits independently of newer structural rules.
            tree, _, _ = release.replay()
            seeds = [item for item in records if item.snapshot == release.snapshot]
            assert seeds
            reviewed = Reviewed(records)
            paths = {item.conflict.path for item in seeds}
            marked = read_blobs([f"{tree}:{path}" for path in paths])
            for path in paths:
                with self.subTest(version=release.version, path=path):
                    source = marked[f"{tree}:{path}"]
                    expected = release.accepted(path)
                    assert reviewed.replay(path, source) == expected
                    assert capture(release.snapshot, path, source, expected) == [
                        item for item in seeds if item.conflict.path == path
                    ]

    def test_replay_complete_files_against_each_original_import(self) -> None:
        # Use the original branch plus the current whole-file records in a scratch index.
        directory = resolve.ROOT / RESOLUTIONS
        git("read-tree", "--empty")
        for record in sorted(directory.rglob(f"*{WHOLE_FILE_SUFFIX}")):
            stage_text(str(record.relative_to(resolve.ROOT)), record.read_text())
        registry = git("write-tree")
        records = reviewed_records(registry).files
        assert records
        for release in IMPORTS:
            with self.subTest(version=release.version):
                git("read-tree", release.base)
                listing = git("ls-tree", "-r", "-z", registry)
                git("update-index", "-z", "--index-info", stdin=listing)
                reviewed = commit_index(release.version, release.base)
                _, resolved, pending = release.replay(main=reviewed)
                expected = [
                    entry for entry in records if entry.snapshot == release.snapshot
                ]
                assert expected
                for entry in expected:
                    assert entry.merged == release.merged
                    assert entry.path not in pending
                    assert resolved[entry.path] == release.accepted(entry.path)

    def test_repeated_separator_must_have_one_ordered_position(self) -> None:
        tree, _, _ = MAIN_IMPORT.replay()
        reference = f"{tree}:{RECONNECT}"
        marked = read_blobs([reference])[reference]
        accepted = MAIN_IMPORT.accepted(RECONNECT)
        records = capture(MAIN_IMPORT.snapshot, RECONNECT, marked, accepted)
        assert len(records) == RECONNECT_CONFLICTS
        assert Reviewed(records).replay(RECONNECT, marked) == accepted

        # The second conflict ends at a closing brace that occurs throughout the file.
        second = records[1]
        separator = b"".join(second.conflict.after)
        assert accepted.count(separator) > 1
        replacement = b"".join(second.replacement)
        # Put a second copy inside the only possible gap while keeping valid Rust.
        duplicate = COMMENT_START + separator + COMMENT_END
        ambiguous = accepted.replace(replacement, replacement + duplicate, 1)
        assert valid_rust(ambiguous)
        assert not capture(MAIN_IMPORT.snapshot, RECONNECT, marked, ambiguous)

    def test_reject_dependent_or_incomplete_additions(self) -> None:
        tree, _, _ = merge_files(CODEX_180.snapshot, CODEX_180.base, CODEX_180.snapshot)
        for path, original, change in REJECTED_ADDITIONS:
            with self.subTest(path=path, change=change):
                versions = (
                    f"{CODEX_180.snapshot}^",
                    CODEX_180.base,
                    CODEX_180.snapshot,
                    tree,
                )
                refs = [f"{ref}:{RUST}/{path}" for ref in versions]
                blobs = read_blobs(refs)
                base, fork, upstream, marked = (blobs[ref] for ref in refs)
                assert resolve_rust(base, fork, upstream, marked) is not None
                # Change only the fork side of this specific conflict.
                hunks = complete_conflicts(marked)
                (target,) = [hunk.ours for hunk in hunks if original in hunk.ours]
                assert fork.count(target) == 1
                assert marked.count(target) == 1
                edited = target.replace(original, change, 1)
                result = resolve_rust(
                    base,
                    fork.replace(target, edited, 1),
                    upstream,
                    marked.replace(target, edited, 1),
                )
                assert result is None

    def test_release_conflicts(self) -> None:
        for release in IMPORTS:
            with self.subTest(version=release.version):
                _, resolved, pending = release.replay()
                review: set[str] = set()
                for path in pending:
                    if not path.startswith(f"{WORKFLOWS}/") and not is_generated(path):
                        review.add(path)
                for path, reason in release.manual.items():
                    with self.subTest(conflict=path, reason=reason):
                        assert f"{RUST}/{path}" in review
                assert len(review) + len(resolved) == release.conflict_count
                assert set(resolved) == {f"{RUST}/{path}" for path in release.automatic}
                references = [f"{release.merged}:{path}" for path in resolved]
                expected = read_blobs(references)
                for path, content in resolved.items():
                    with self.subTest(resolved=path):
                        assert content == expected[f"{release.merged}:{path}"]


class ResolutionTests(GitTestCase):
    def setUp(self) -> None:
        objects = object_directory()
        super().setUp()
        self.enterContext(patch.object(resolve, "ROOT", Path.cwd()))
        self.enterContext(
            patch.dict(os.environ, GIT_ALTERNATE_OBJECT_DIRECTORIES=objects)
        )

    @staticmethod
    def prepare(release: HistoricalImport, *paths: str) -> PreparedImport:
        """Build a three-way merge containing only the requested historical files."""

        def load_files(ref: str) -> None:
            git("read-tree", "--empty")
            for path in paths:
                stage_blob(path, git("rev-parse", f"{ref}:{path}"))
            stage_text(WORKFLOW, WORKFLOW_BODY)

        if release.previous_snapshot is None:
            load_files(f"{release.snapshot}^")
        else:
            load_files(release.previous_snapshot)
        previous = commit_index("Previous release")
        load_files(release.snapshot)
        snapshot = commit_index(IMPORT_PREFIX + release.version, previous)
        load_files(release.base)
        stage_text(MARKER, previous + "\n")
        main = commit_index("Fork", previous)
        return PreparedImport(main=main, snapshot=snapshot)

    def test_keymap_edits_require_the_exact_three_snapshot_versions(self) -> None:
        refs = self.prepare(MAIN_IMPORT, *sorted(SNAPSHOTS))
        git("read-tree", refs.main)
        for path in sorted(SNAPSHOTS):
            record = f"{KEYMAP_IMPORT}/{path}{WHOLE_FILE_SUFFIX}"
            stage_text(record, (SOURCE_ROOT / record).read_text())
        trusted = commit_index("Review keymap snapshots", refs.main)
        git("reset", "--hard", trusted)
        resolve.start(refs.snapshot)
        assert not resolve.unmerged_files()
        for path in sorted(SNAPSHOTS):
            assert staged_file(path) == MAIN_IMPORT.accepted(path)

        git("read-tree", trusted)
        changed = min(SNAPSHOTS)
        fork = git("show", f"{trusted}:{changed}")
        stage_text(changed, fork + "\n\n")
        updated = commit_index("Change the old screen", trusted)
        _, resolved, pending = merge_files(refs.snapshot, updated, refs.snapshot)
        assert pending == [changed]
        assert set(resolved) == SNAPSHOTS - {changed}

    def test_reverse_patch_requires_the_snapshot_and_both_split_files(self) -> None:
        source = f"{RUST}/src/lib.rs"
        child = f"{RUST}/src/budget.rs"
        snapshot = CODEX_180.snapshot
        path = f"{REVERSE_ROOT}/{snapshot}/{source}.patch"
        stage_text(source, "mod budget;\n")
        stage_text(child, "pub const LIMIT: u64 = 20;\n")
        original = git("write-tree")
        listing = git("ls-tree", original, "--", source, child)
        stage_text(child, "pub const LIMIT: u64 = 10;\n")
        result = git("write-tree")
        patch_text = git("diff", "--full-index", "--unified=0", original, result)
        record = f"Result: {result}\n{listing}\n\n{patch_text}\n"
        git("read-tree", original)
        stage_text(path, record)
        tree = git("write-tree")

        assert reverse_matches(tree, snapshot, {source}) == {source}
        assert git("write-tree") == tree
        assert not reverse_matches(tree, snapshot, set())
        assert not reverse_matches(tree, FIRST_SNAPSHOT, {source})
        registry = reviewed_records(tree)
        assert not registry.files
        assert not registry.conflicts

        for changed in (source, child):
            with self.subTest(path=changed):
                git("read-tree", tree)
                stage_text(changed, UNRELATED_EDIT.decode())
                assert not reverse_matches(git("write-tree"), snapshot, {source})

        git("read-tree", tree)
        stage_text(path, record.replace(result, original, 1))
        with expect_error(ValueError, "Review the reverse patch result"):
            reverse_matches(git("write-tree"), snapshot, {source})

        git("read-tree", original)
        stage_text(f"{RUST}/other.rs", UNRELATED_EDIT.decode())
        expanded = git("write-tree")
        extra = git("diff", "--full-index", "--unified=0", original, expanded)
        stage_text(path, f"Result: {expanded}\n{listing}\n\n{extra}\n")
        with expect_error(ValueError, "Reverse patch changed the file list"):
            reverse_matches(git("write-tree"), snapshot, {source})

    def test_reject_unlisted_snapshots(self) -> None:
        path = f"{KEYMAP_IMPORT}/{OTHER_SNAPSHOT}{WHOLE_FILE_SUFFIX}"
        stage_text(path, INVALID_RECORD)
        with expect_error(RuntimeError, SNAPSHOT_ERROR):
            reviewed_records(git("write-tree"))

    def test_complete_files_require_all_inputs_and_the_recorded_result(self) -> None:
        refs = self.prepare(CODEX_178, RESUME)
        data = SOURCE_ROOT / RESUME_RECORD
        record = FileResolution.model_validate_json(data.read_bytes(), strict=True)
        git("read-tree", refs.main)
        stage_text(RESUME_RECORD, record.model_dump_json())
        trusted = commit_index("Review", refs.main)
        git("reset", "--hard", trusted)
        resolve.start(refs.snapshot)
        assert not resolve.unmerged_files()
        assert staged_file(RESUME) == CODEX_178.accepted(RESUME)

        # Even an edit outside the conflict changes the file identity.
        git("read-tree", refs.main)
        changed = read_blobs([record.fork])[record.fork] + UNRELATED_EDIT
        stage_text(RESUME, changed.decode())
        stage_text(RESUME_RECORD, record.model_dump_json())
        changed_main = commit_index("Edit elsewhere", refs.main)
        assert release_tree(refs.snapshot, changed_main, CODEX_178.version) == (
            None,
            [RESUME],
        )

        for field, blob in (
            ("base", record.base),
            ("fork", record.fork),
            ("upstream", record.upstream),
            ("result", record.result),
        ):
            with self.subTest(field=field):
                git("read-tree", refs.main)
                fields = record.model_dump_json()
                edited = fields.replace(blob, record.merged)
                stage_text(RESUME_RECORD, edited)
                mismatched = commit_index("Change a recorded file", refs.main)
                if field == "result":
                    with expect_error(ValueError, CHANGED_RESULT):
                        release_tree(refs.snapshot, mismatched, CODEX_178.version)
                else:
                    assert release_tree(refs.snapshot, mismatched, CODEX_178.version) == (
                        None,
                        [RESUME],
                    )

    def test_finish_records_for_a_later_import_only(self) -> None:
        refs = self.prepare(CODEX_178, CATALOG, SERVER)
        git("reset", "--hard", refs.main)
        resolve.start(refs.snapshot)
        restore_accepted(CODEX_178, SERVER)
        with patch.object(resolve, "GENERATORS", ()):
            resolve.finish()
        resolve.record_resolutions()
        location = f"{RESOLUTIONS}/{CODEX_178.version}/{SERVER}.001.json"
        recorded = staged_file(location)
        assert recorded is not None
        saved = Resolution.model_validate_json(recorded, strict=True)
        assert saved.conflict.path == SERVER
        foreign = stage_text(location, INVALID_RECORD)
        with expect_error(SystemExit, STAGED_CONFLICT):
            resolve.record_resolutions()
        assert git("rev-parse", f":{location}") == foreign
        assert release_tree(refs.snapshot, refs.main, CODEX_178.version) == (
            None,
            [SERVER],
        )

        # The next import may reuse only the records on its base branch.
        git("read-tree", refs.main)
        git("add", "--", RESOLUTIONS)
        trusted = commit_index("Review", refs.main)
        tree, pending = release_tree(refs.snapshot, trusted, CODEX_178.version)
        assert not pending
        assert tree is not None
        assert git("rev-parse", f"{tree}:{SERVER}") == git(
            "rev-parse", f"{CODEX_178.merged}:{SERVER}"
        )
        git("reset", "--hard", trusted)
        resolve.start(refs.snapshot)
        assert not resolve.unmerged_files()
        assert git("write-tree") == tree

    def test_reject_ambiguous_or_changed_edits(self) -> None:
        refs = self.prepare(CODEX_178, SERVER)
        marked = unresolved(SERVER, refs.main, refs.snapshot)
        accepted = CODEX_178.accepted(SERVER)
        records = capture(refs.snapshot, SERVER, marked, accepted)
        assert len(records) == 1
        record = records[0]
        reviewed = Reviewed(records)
        assert reviewed.replay(SERVER, marked) == accepted
        assert reviewed.replay(CATALOG, marked) is None
        conflict = record.conflict
        for segment in (
            conflict.fork,
            conflict.upstream,
            conflict.before,
            conflict.after,
        ):
            original = b"".join(segment)
            changed = marked.replace(original, b" " + original)
            assert reviewed.replay(SERVER, changed) is None
        assert Reviewed([record, record]).replay(SERVER, marked) is None
        broken = Resolution(
            snapshot=record.snapshot,
            conflict=conflict,
            replacement=source_lines(INVALID_RUST),
        )
        assert Reviewed([broken]).replay(SERVER, marked) is None
        assert not capture(refs.snapshot, SERVER, marked, UNRELATED_EDIT + accepted)

    def test_record_filename_must_match_the_original_source(self) -> None:
        refs = self.prepare(CODEX_178, SERVER)
        marked = unresolved(SERVER, refs.main, refs.snapshot)
        (record,) = capture(refs.snapshot, SERVER, marked, CODEX_178.accepted(SERVER))
        git("read-tree", refs.main)
        misplaced = f"{RESOLUTIONS}/{CODEX_178.version}/{CATALOG}.001.json"
        stage_text(misplaced, record.encode().decode())
        with expect_error(ValueError, "Correct the source path"):
            reviewed_records(git("write-tree"))

    def test_upstream_cannot_supply_reviewed_resolutions(self) -> None:
        refs = self.prepare(CODEX_178, SERVER)
        git("read-tree", refs.snapshot)
        stage_text(f"{RESOLUTIONS}/{CODEX_178.version}/{SERVER}.001.json", INVALID_RECORD)
        changed = commit_index("Edit", f"{refs.snapshot}^")
        with expect_error(RuntimeError, UPSTREAM_CONFLICT):
            release_tree(changed, refs.main, CODEX_178.version)

    def test_a_partial_match_keeps_the_complete_file_pending(self) -> None:
        marked = unresolved(TURN_INPUT, CODEX_180.base, CODEX_180.snapshot)
        accepted = CODEX_180.accepted(TURN_INPUT)
        records = capture(CODEX_180.snapshot, TURN_INPUT, marked, accepted)
        assert len(records) > 1
        assert Reviewed(records[:1]).replay(TURN_INPUT, marked) is None
        assert Reviewed(records).replay(TURN_INPUT, marked) == accepted

        refs = self.prepare(CODEX_180, TURN_INPUT)
        git("read-tree", refs.main)
        first = records[0].filename(CODEX_180.version, 1)
        stage_text(first, records[0].encode().decode())
        trusted = commit_index("Partial", refs.main)
        git("reset", "--hard", trusted)
        resolve.start(refs.snapshot)
        assert resolve.unmerged_files() == [TURN_INPUT]
        restore_accepted(CODEX_180, TURN_INPUT)
        resolve.record_resolutions()
        assert not git("diff", "--cached", "--name-only", "--", first)
        updated = reviewed_records(git("write-tree")).conflicts
        assert Reviewed(updated).replay(TURN_INPUT, marked) == accepted

    def test_complete_resolution_writes_the_release_tree(self) -> None:
        refs = self.prepare(CODEX_178, CATALOG)
        tree, pending = release_tree(refs.snapshot, refs.main, CODEX_178.version)
        assert not pending
        assert tree is not None
        assert records_snapshot(tree, refs.snapshot)
        assert git("rev-parse", f"{tree}:{CATALOG}") == git(
            "rev-parse", f"{CODEX_178.merged}:{CATALOG}"
        )

    def test_partial_resolution_stages_only_safe_files_for_review(self) -> None:
        refs = self.prepare(CODEX_178, CATALOG, SERVER)
        assert release_tree(refs.snapshot, refs.main, CODEX_178.version) == (
            None,
            [SERVER],
        )
        git("reset", "--hard", refs.main)
        resolve.start(refs.snapshot)
        assert resolve.unmerged_files() == [SERVER]
        assert git("rev-parse", f":{CATALOG}") == git(
            "rev-parse", f"{CODEX_178.merged}:{CATALOG}"
        )
