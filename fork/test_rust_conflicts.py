"""[ag] Replay the three original imports before comparing with the accepted files."""

from __future__ import annotations

import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import resolve
from releases import (
    MARKER,
    WORKFLOWS,
    git,
    is_generated,
    merge_files,
    read_blobs,
    records_snapshot,
    release_tree,
)

IMPORTS = (
    (
        "0.178.0",
        "b15883f787179980b0d92eecb70796e955bf0a33",
        "c545ff7e6f08b91f46f2b5f534c7e5bade45d368",
        23,
        {
            "codex-mcp/src/client_tool_catalog.rs",
            "codex-mcp/src/connection_manager.rs",
            "codex-mcp/src/runtime.rs",
            "core/src/session/turn_suspension.rs",
            "tui/src/bottom_pane/mod.rs",
            "tui/src/chatwidget/turn_lifecycle.rs",
        },
        {
            "app-server/src/lib.rs": "Cancel before closing the private connection",
            "tui/src/app/app_server_events.rs": "Preserve notification dispatch order",
            "tui/src/app/resume_preparation.rs": "Update permissions at the second call",
        },
    ),
    (
        "0.179.0",
        "f383b1236b8f411db5dc68319d19a9a10ebf05dc",
        "4726df1be92eef773d705e36c679500c653ec5d9",
        21,
        {
            "core/src/codex_thread.rs",
            "core/src/session/turn_input.rs",
            "tui/src/app/event_dispatch.rs",
            "tui/src/bottom_pane/mod.rs",
        },
        {
            "app-server/src/lib.rs": "Combine logging directives without shadowing",
            "cli/src/main.rs": "Update both platform implementations",
            "tui/src/config_panel/mod.rs": "Keep settings in display order",
        },
    ),
    (
        "0.180.0",
        "624304a63ec7ec12b868b3cc880fc0e2b640afd5",
        "6ba7bf2967f8a4b2d26290d67a1b553c867f20eb",
        33,
        {
            "app-server/src/request_processors/thread_processor.rs",
            "model-provider/src/provider.rs",
            "tui/src/app_event_sender.rs",
            "tui/src/bottom_pane/mod.rs",
        },
        {
            "app-server-protocol/src/protocol/thread_history_tests.rs": "Add test field",
            "core/src/session/turn_input.rs": "Validate before changing session state",
            "core/src/tasks/mod.rs": "Preserve the order of task scopes",
            "model-provider/src/models_endpoint.rs": "Update auth field access",
            "tui/src/app/startup.rs": "Update focus before handling input",
            "tui/src/chatwidget/model_popup_state.rs": "Combine provider change handling",
            "tui/src/chatwidget/tests/questions_tests.rs": "Remove stale recovery cases",
        },
    ),
)


class HistoricalImports(unittest.TestCase):
    def test_release_conflicts(self) -> None:
        objects = git("rev-parse", "--path-format=absolute", "--git-path", "objects")
        scratch = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(
            patch.dict(
                os.environ,
                GIT_OBJECT_DIRECTORY=scratch,
                GIT_ALTERNATE_OBJECT_DIRECTORIES=objects,
            )
        )
        for version, merged, snapshot, count, automatic, manual in IMPORTS:
            with self.subTest(version=version):
                _, resolved, pending = merge_files(snapshot, f"{merged}^", snapshot)
                review = {
                    path
                    for path in pending
                    if not path.startswith(f"{WORKFLOWS}/") and not is_generated(path)
                }
                for file, reason in manual.items():
                    with self.subTest(conflict=file, reason=reason):
                        assert f"codex-rs/{file}" in review
                assert len(review) + len(resolved) == count
                assert set(resolved) == {f"codex-rs/{file}" for file in automatic}
                expected = read_blobs([f"{merged}:{file}" for file in resolved])
                for file, content in resolved.items():
                    with self.subTest(resolved=file):
                        assert content == expected[f"{merged}:{file}"]


# Isolate two real conflicts so a clean import and a partial resolution use
# identical inputs for the file that the syncer can resolve.
CATALOG = "codex-rs/codex-mcp/src/client_tool_catalog.rs"
SERVER = "codex-rs/app-server/src/lib.rs"


class ResolutionTests(unittest.TestCase):
    def setUp(self) -> None:
        objects = git("rev-parse", "--path-format=absolute", "--git-path", "objects")
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(directory)
        self.enterContext(patch.object(resolve, "ROOT", Path.cwd()))
        self.enterContext(
            patch.dict(
                os.environ,
                GIT_ALTERNATE_OBJECT_DIRECTORIES=objects,
                GIT_CONFIG_GLOBAL=os.devnull,
                GIT_AUTHOR_NAME="Sync",
                GIT_AUTHOR_EMAIL="sync@example.com",
                GIT_COMMITTER_NAME="Sync",
                GIT_COMMITTER_EMAIL="sync@example.com",
            )
        )
        git("init", "--quiet", "-b", "main")
        self.version, self.merged, self.source, *_ = IMPORTS[0]

    def revision(self, ref: str, paths: list[str], previous: str) -> str:
        git("read-tree", "--empty")
        for path in paths:
            oid = git("rev-parse", f"{ref}:{path}")
            git("update-index", "--add", "--cacheinfo", "100644", oid, path)
        workflow = git("hash-object", "-w", "--stdin", stdin="name: Check\n")
        git(
            "update-index",
            "--add",
            "--cacheinfo",
            "100644",
            workflow,
            f"{WORKFLOWS}/check.yml",
        )
        parents: list[str] = []
        if previous:
            parents = ["-p", previous]
            if ref == f"{self.merged}^":
                marker = git("hash-object", "-w", "--stdin", stdin=previous + "\n")
                git("update-index", "--add", "--cacheinfo", "100644", marker, MARKER)
        return git("commit-tree", git("write-tree"), *parents, "-m", ref)

    def prepare(self, paths: list[str]) -> tuple[str, str]:
        previous = self.revision(f"{self.source}^", paths, "")
        snapshot = self.revision(self.source, paths, previous)
        main = self.revision(f"{self.merged}^", paths, previous)
        return main, snapshot

    def test_complete_resolution_writes_the_release_tree(self) -> None:
        main, snapshot = self.prepare([CATALOG])
        tree, pending = release_tree(snapshot, main, self.version)
        assert pending == []
        assert tree is not None
        assert records_snapshot(str(tree), snapshot)
        assert git("rev-parse", f"{tree}:{CATALOG}") == git(
            "rev-parse", f"{self.merged}:{CATALOG}"
        )

    def test_partial_resolution_stages_only_safe_files_for_review(self) -> None:
        main, snapshot = self.prepare([CATALOG, SERVER])
        assert release_tree(snapshot, main, self.version) == (None, [SERVER])
        git("reset", "--hard", main)
        resolve.start(snapshot)
        assert resolve.unmerged_files() == [SERVER]
        assert git("rev-parse", f":{CATALOG}") == git(
            "rev-parse", f"{self.merged}:{CATALOG}"
        )
