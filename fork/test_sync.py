"""[ag] Exercise imports with local Git repositories and fake GitHub responses."""

from __future__ import annotations

import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import sync
from releases import MARKER, git, import_release, records_snapshot

VERSION = "0.180.0"
NEXT = "0.181.0"
WORKFLOW = Path(".github/workflows/check.yml")
SOURCE = Path("source")
OUTPUT = Path("output")


class ImportTests(unittest.TestCase):
    def setUp(self) -> None:
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(directory)
        self.enterContext(
            patch.dict(
                os.environ,
                GITHUB_OUTPUT=str(OUTPUT),
                UPSTREAM_TAG=f"rust-v{VERSION}",
                GIT_CONFIG_GLOBAL=os.devnull,
                GIT_AUTHOR_NAME="Sync",
                GIT_AUTHOR_EMAIL="sync@example.com",
                GIT_COMMITTER_NAME="Sync",
                GIT_COMMITTER_EMAIL="sync@example.com",
            )
        )
        git("init", "--quiet", "-b", "main")
        git("init", "--quiet", "--bare", "remote.git")
        git("remote", "add", "origin", "remote.git")
        WORKFLOW.parent.mkdir(parents=True)
        WORKFLOW.write_text("upstream")
        initial = self.commit("initial")
        stable = self.commit("release")
        git("reset", "--hard", initial)
        roundup = self.commit("roundup")
        keyboard = self.commit("keyboard")
        git("reset", "--hard", roundup)
        snapshot = import_release(initial, VERSION, stable)
        git("update-ref", "refs/remotes/origin/upstream", snapshot)
        marker = Path(MARKER)
        marker.parent.mkdir()
        marker.write_text(snapshot + "\n")
        WORKFLOW.write_text("fork")
        git("add", MARKER, str(WORKFLOW))
        git("commit", "-qm", "Import the roundup")
        self.main = git("rev-parse", "HEAD")
        self.advance(self.main)
        self.enterContext(
            patch.multiple(
                sync,
                FORK_IMPORT=self.main,
                STABLE=stable,
                ROUNDUP=roundup,
                COPY=keyboard,
                UPSTREAM_REPOSITORY=".",
            )
        )

    def commit(self, content: str) -> str:
        SOURCE.write_text(content)
        git("add", str(SOURCE), str(WORKFLOW))
        git("commit", "-qm", content)
        return git("rev-parse", "HEAD")

    def advance(self, commit: str) -> None:
        git("update-ref", "refs/remotes/origin/main", commit)

    def prepare(self) -> dict[str, str]:
        OUTPUT.write_text("")
        sync.prepare()
        return dict(line.split("=", 1) for line in OUTPUT.read_text().splitlines())

    def test_repair_then_copy_then_idle(self) -> None:
        repair = self.prepare()
        self.assertEqual(self.prepare(), repair)
        self.assertEqual(sync.tree(self.main), sync.tree(repair["head"]))
        self.assertTrue(sync.includes(repair["head"], sync.ROUNDUP))
        self.assertTrue(sync.includes(repair["head"], sync.STABLE))
        self.assertFalse(sync.includes(repair["head"], sync.COPY))
        self.advance(repair["head"])
        keyboard = self.prepare()["head"]
        self.assertTrue(sync.includes(keyboard, sync.COPY))
        self.assertEqual(git("diff", "--name-only", sync.MAIN, keyboard), str(SOURCE))
        self.assertEqual(git("show", f"{keyboard}:{SOURCE}"), "keyboard")
        self.advance(keyboard)
        self.assertEqual(self.prepare(), {})

    def release(self, content: str) -> str:
        self.advance(self.prepare()["head"])
        self.advance(self.prepare()["head"])
        git("reset", "--hard", sync.COPY)
        WORKFLOW.write_text("updated upstream")
        source = self.commit(content)
        git("tag", f"rust-v{NEXT}", source)
        os.environ["UPSTREAM_TAG"] = f"rust-v{NEXT}"
        return source

    def test_release_on_another_branch_preserves_workflows(self) -> None:
        source = self.release("keyboard")
        result = self.prepare()
        self.assertEqual(self.prepare(), result)
        self.assertEqual(result["blocked"], "false")
        head = result["head"]
        self.assertTrue(sync.includes(head, source))
        self.assertTrue(records_snapshot(head, result["snapshot"]))
        self.assertEqual(git("show", f"{head}:{WORKFLOW}"), "fork")

    def test_conflict_keeps_files_and_blocks_merge(self) -> None:
        self.release("conflict")
        result = self.prepare()
        self.assertEqual(result["blocked"], "true")
        self.assertEqual(sync.tree(result["head"]), sync.tree(sync.MAIN))
        self.assertEqual(self.prepare(), result)

    def test_reject_extra_commit_on_repair(self) -> None:
        repair = self.prepare()
        git("reset", "--hard", repair["head"])
        extra = self.commit("unexpected")
        git("push", "origin", f"{extra}:refs/heads/{sync.REPAIR}")
        with self.assertRaisesRegex(RuntimeError, "unexpected commit"):
            self.prepare()


class MonitorTests(unittest.TestCase):
    def test_merge_only_checked_head(self) -> None:
        pull = json.dumps(
            {
                "state": "OPEN",
                "mergeable": "MERGEABLE",
                "mergeStateStatus": "CLEAN",
                "headRefOid": "verified",
                "headRefName": sync.REPAIR,
                "baseRefName": "main",
                "isCrossRepository": False,
            }
        )
        self.enterContext(
            patch.dict(
                os.environ,
                PULL_NUMBER="1",
                SNAPSHOT="snapshot",
                GITHUB_REPOSITORY="owner/repo",
                BRANCH=sync.REPAIR,
                EXPECTED_HEAD="verified",
                PR_AUTHOR=sync.SYNC_BOT,
                BLOCKED="false",
            )
        )
        self.enterContext(patch.object(sync, "output"))
        request = self.enterContext(patch.object(sync, "gh"))
        for bucket in ("pending", "fail", "cancel", "skipping"):
            request.side_effect = [pull, json.dumps([{"bucket": bucket}])]
            sync.monitor(VERSION)
        request.side_effect = [pull, '[{"bucket":"pass"}]', "true"]
        sync.monitor(VERSION)
        self.assertIn("merge_method=merge", request.call_args.args)
        self.assertIn("sha=verified", request.call_args.args)
        os.environ["EXPECTED_HEAD"] = "changed"
        request.side_effect = [pull]
        with self.assertRaisesRegex(RuntimeError, "integration branch"):
            sync.monitor(VERSION)
