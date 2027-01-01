"""[ag] Test release imports and GitHub status updates without external requests."""

from __future__ import annotations

import base64
import os
import tempfile
import unittest
from collections import deque
from pathlib import Path
from typing import Literal
from unittest.mock import patch

from pydantic import BaseModel, Json, ValidationError

import status
import sync
from git_test_support import HEAD, MAIN_BRANCH, GitTestCase, expect_error
from integration_policy import SYNC_BOT, Check, PullRequest
from releases import MARKER, WORKFLOWS, git, import_release, records_snapshot
from status_policy import Status, StatusUpdate

VERSION = "0.180.0"
NEXT_VERSION = "0.181.0"
INITIAL_TAG = f"rust-v{VERSION}"
NEXT_TAG = f"rust-v{NEXT_VERSION}"
WORKFLOW = Path(WORKFLOWS) / "check.yml"
SOURCE = Path("source")
OUTPUT = Path("output")
ORIGIN = "origin"
REMOTE = "remote.git"
MAIN_REF = f"refs/remotes/{ORIGIN}/{MAIN_BRANCH}"
UPSTREAM_REF = f"refs/remotes/{ORIGIN}/upstream"
FORK_WORKFLOW = "fork"
KEYBOARD = "keyboard"
BLOCKED = "true"
READY = "false"
VERIFIED_HEAD = "verified"
MERGE_METHOD = "merge_method=merge"
NOT_PASSING = ("pending", "fail", "cancel", "skipping")
UNEXPECTED_COMMIT = "unexpected commit"
WRONG_BRANCH = "integration branch"
COMMIT = "abc"
RUN_ID = "7"
PULL_NUMBER = 3
INTEGRATING = "integrating"
TIMESTAMP = "2026-01-01T00:00:00Z"
OLDER_RUN = "6"
OLDER_STARTED = "2025-12-31T23:00:00Z"
NEWER_STARTED = "2025-12-31T23:30:00Z"
BUILDING = "building"
RELEASE_BLOCKED = "blocked"
MALFORMED_LOOKUP = '[{"merge_commit_sha":"abc","number":3,"head":{"ref":1}}]'
ENCODING = "utf-8"
WRONG_BRANCH_FIELD = "head.ref"
INITIAL_CONTENT = "initial"
RELEASE_CONTENT = "release"
ROUNDUP_CONTENT = "roundup"
UPSTREAM_WORKFLOW = "upstream"
UPDATED_WORKFLOW = "updated upstream"
CONFLICT_CONTENT = "conflict"
UNEXPECTED_CONTENT = "unexpected"
IMPORT_SUBJECT = "Import the roundup"
MERGE_SUCCESS = "true"
PASS_BUCKET = "pass"
CHANGED_HEAD = "changed"
OPEN_PULL: dict[str, str | bool] = {
    "state": "OPEN",
    "mergeable": "MERGEABLE",
    "mergeStateStatus": "CLEAN",
    "headRefOid": VERIFIED_HEAD,
    "headRefName": sync.REPAIR,
    "baseRefName": MAIN_BRANCH,
    "isCrossRepository": False,
}


class PreparedBranch(BaseModel, frozen=True, extra="forbid", strict=True):
    """Read the workflow outputs including the two JSON values."""

    version: str
    snapshot: str
    branch: str
    head: str
    title: str
    body: Json[str]
    blocked: Literal["true", "false"]
    pending: Json[list[str]]


def workflow_output(path: Path) -> dict[str, str]:
    values: dict[str, str] = {}
    for line in path.read_text(encoding=ENCODING).splitlines():
        key, value = line.split("=", 1)
        values[key] = value
    return values


class ImportTests(GitTestCase):
    def setUp(self) -> None:
        super().setUp()
        self.enterContext(
            patch.dict(os.environ, GITHUB_OUTPUT=str(OUTPUT), UPSTREAM_TAG=INITIAL_TAG)
        )
        git("init", "--quiet", "--bare", REMOTE)
        git("remote", "add", ORIGIN, REMOTE)
        WORKFLOW.parent.mkdir(parents=True)
        WORKFLOW.write_text(UPSTREAM_WORKFLOW, encoding=ENCODING)
        initial = self.commit(INITIAL_CONTENT)
        stable = self.commit(RELEASE_CONTENT)
        git("reset", "--hard", initial)
        roundup = self.commit(ROUNDUP_CONTENT)
        keyboard = self.commit(KEYBOARD)
        git("reset", "--hard", roundup)
        snapshot = import_release(initial, VERSION, stable)
        git("update-ref", UPSTREAM_REF, snapshot)
        marker = Path(MARKER)
        marker.parent.mkdir()
        marker.write_text(snapshot + "\n", encoding=ENCODING)
        WORKFLOW.write_text(FORK_WORKFLOW, encoding=ENCODING)
        git("add", MARKER, str(WORKFLOW))
        git("commit", "-qm", IMPORT_SUBJECT)
        self.main = git("rev-parse", HEAD)
        self.advance(self.main)
        self.enterContext(patch.object(sync, "FORK_IMPORT", self.main))
        self.enterContext(patch.object(sync, "STABLE", stable))
        self.enterContext(patch.object(sync, "ROUNDUP", roundup))
        self.enterContext(patch.object(sync, "COPY", keyboard))
        self.enterContext(patch.object(sync, "UPSTREAM_REPOSITORY", "."))

    @staticmethod
    def commit(content: str) -> str:
        SOURCE.write_text(content, encoding=ENCODING)
        git("add", str(SOURCE), str(WORKFLOW))
        git("commit", "-qm", content)
        return git("rev-parse", HEAD)

    @staticmethod
    def advance(commit: str) -> None:
        git("update-ref", MAIN_REF, commit)

    @staticmethod
    def run_prepare() -> dict[str, str]:
        OUTPUT.write_text("", encoding=ENCODING)
        sync.prepare()
        return workflow_output(OUTPUT)

    def prepare(self) -> PreparedBranch:
        return PreparedBranch.model_validate(self.run_prepare())

    def test_repair_then_copy_then_idle(self) -> None:
        repair = self.prepare()
        assert self.prepare() == repair
        assert sync.tree(self.main) == sync.tree(repair.head)
        assert sync.includes(repair.head, sync.ROUNDUP)
        assert sync.includes(repair.head, sync.STABLE)
        assert not sync.includes(repair.head, sync.COPY)
        self.advance(repair.head)
        keyboard = self.prepare().head
        assert sync.includes(keyboard, sync.COPY)
        assert git("diff", "--name-only", sync.MAIN, keyboard) == str(SOURCE)
        assert git("show", f"{keyboard}:{SOURCE}") == KEYBOARD
        self.advance(keyboard)
        assert not self.run_prepare()

    def release(self, content: str) -> str:
        for expected in (sync.REPAIR, sync.KEYBOARD):
            prepared = self.prepare()
            assert prepared.branch == expected
            self.advance(prepared.head)
        git("reset", "--hard", sync.COPY)
        WORKFLOW.write_text(UPDATED_WORKFLOW, encoding=ENCODING)
        source = self.commit(content)
        git("tag", NEXT_TAG, source)
        os.environ["UPSTREAM_TAG"] = NEXT_TAG
        return source

    def test_release_on_another_branch_preserves_workflows(self) -> None:
        source = self.release(KEYBOARD)
        result = self.prepare()
        assert self.prepare() == result
        assert result.blocked == READY
        assert sync.includes(result.head, source)
        assert records_snapshot(result.head, result.snapshot)
        assert git("show", f"{result.head}:{WORKFLOW}") == FORK_WORKFLOW

    def test_conflict_keeps_files_and_blocks_merge(self) -> None:
        self.release(CONFLICT_CONTENT)
        result = self.prepare()
        assert result.blocked == BLOCKED
        assert sync.tree(result.head) == sync.tree(sync.MAIN)
        assert self.prepare() == result

    def test_reject_extra_commit_on_repair(self) -> None:
        repair = self.prepare()
        git("reset", "--hard", repair.head)
        extra = self.commit(UNEXPECTED_CONTENT)
        git("push", ORIGIN, f"{extra}:refs/heads/{sync.REPAIR}")
        with expect_error(RuntimeError, UNEXPECTED_COMMIT):
            self.prepare()


def check_response(bucket: str) -> str:
    return sync.CHECKS.dump_json([Check(bucket=bucket)]).decode(ENCODING)


class MonitorTests(unittest.TestCase):
    def test_merge_only_checked_head(self) -> None:
        pull = PullRequest.model_validate(OPEN_PULL).model_dump_json(by_alias=True)
        self.enterContext(
            patch.dict(
                os.environ,
                PULL_NUMBER="1",
                SNAPSHOT="snapshot",
                GITHUB_REPOSITORY="owner/repo",
                BRANCH=sync.REPAIR,
                EXPECTED_HEAD=VERIFIED_HEAD,
                PR_AUTHOR=SYNC_BOT,
                BLOCKED=READY,
            )
        )
        directory = self.enterContext(tempfile.TemporaryDirectory())
        output = Path(directory) / OUTPUT
        self.enterContext(patch.dict(os.environ, GITHUB_OUTPUT=str(output)))
        replies: deque[str] = deque()
        calls: list[tuple[str, ...]] = []

        def github(_token_name: str, *arguments: str) -> str:
            calls.append(arguments)
            return replies.popleft()

        self.enterContext(patch.object(sync, "gh", github))
        for bucket in NOT_PASSING:
            replies.extend((pull, check_response(bucket)))
            sync.monitor(VERSION)
            assert not replies
        replies.extend((pull, check_response(PASS_BUCKET), MERGE_SUCCESS))
        sync.monitor(VERSION)
        assert MERGE_METHOD in calls[-1]
        assert f"sha={VERIFIED_HEAD}" in calls[-1]
        os.environ["EXPECTED_HEAD"] = CHANGED_HEAD
        replies.append(pull)
        with expect_error(RuntimeError, WRONG_BRANCH):
            sync.monitor(VERSION)


class StatusTests(unittest.TestCase):
    def test_newer_run_can_report_after_older_run_reports(self) -> None:
        older = Status(
            upstream=VERSION,
            state=INTEGRATING,
            updated_at=TIMESTAMP,
            started_at=OLDER_STARTED,
            run=OLDER_RUN,
        )
        update = StatusUpdate(
            state=BUILDING,
            upstream=VERSION,
            run=RUN_ID,
            started_at=NEWER_STARTED,
        )
        reported = status.next_status(update, older)
        assert reported is not None
        assert reported.run == RUN_ID
        persisted = Status.model_validate_json(
            reported.model_dump_json(exclude_none=True)
        )
        assert persisted.started_at == NEWER_STARTED
        stale = StatusUpdate(
            state=INTEGRATING,
            upstream=VERSION,
            run=OLDER_RUN,
            started_at=OLDER_STARTED,
        )
        assert status.next_status(stale, persisted) is None

    def test_legacy_report_still_rejects_stale_completion(self) -> None:
        previous = Status(
            upstream=VERSION, state=INTEGRATING, updated_at=TIMESTAMP, run=RUN_ID
        )
        update = StatusUpdate(
            state=BUILDING,
            upstream=VERSION,
            run=OLDER_RUN,
            started_at=OLDER_STARTED,
        )
        assert previous.started_at is None
        assert status.next_status(update, previous) is None

    def test_completion_matches_legacy_numeric_run_id(self) -> None:
        previous = Status(
            upstream=VERSION, state=BUILDING, updated_at=TIMESTAMP, run=int(RUN_ID)
        )
        update = StatusUpdate(
            state=RELEASE_BLOCKED,
            upstream=VERSION,
            run=RUN_ID,
            started_at=NEWER_STARTED,
        )
        reported = status.next_status(update, previous)
        assert reported is not None
        assert reported.run == RUN_ID

    def setUp(self) -> None:
        self.previous = Status(upstream=VERSION, state=INTEGRATING, updated_at=TIMESTAMP)
        self.update = StatusUpdate(state=INTEGRATING, upstream=VERSION, commit=COMMIT)

    def test_invalid_branch_name_rejects_the_lookup(self) -> None:
        with (
            patch.dict(os.environ, LOOKUP_RESULT=MALFORMED_LOOKUP),
            expect_error(ValidationError, WRONG_BRANCH_FIELD),
        ):
            status.next_status(self.update, self.previous)

    def test_workflow_reports_the_matching_integration(self) -> None:
        request = status.PullRequest(
            number=PULL_NUMBER,
            merge_commit_sha=COMMIT,
            head=status.PullRequestHead(ref=f"integrate/{VERSION}"),
        )
        directory = self.enterContext(tempfile.TemporaryDirectory())
        output = Path(directory) / OUTPUT
        previous = self.previous.model_dump_json(exclude_none=True).encode(ENCODING)
        with patch.dict(
            os.environ,
            LOOKUP_RESULT=status.PULL_REQUESTS.dump_json([request]).decode(ENCODING),
            CURRENT_STATUS=base64.b64encode(previous).decode(ENCODING),
            STATUS_UPDATE=self.update.model_dump_json(by_alias=True, exclude_none=True),
            GITHUB_RUN_ID=RUN_ID,
            GITHUB_OUTPUT=str(output),
        ):
            status.main()
        content = base64.b64decode(workflow_output(output)["content"], validate=True)
        report = Status.model_validate_json(content)
        assert report.integration_pr == PULL_NUMBER
        assert report.run == RUN_ID
        assert report.state == INTEGRATING
        assert report.upstream == VERSION
