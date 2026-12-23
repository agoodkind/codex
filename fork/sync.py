"""[ag] Import GitHub's latest stable Codex release and monitor integration."""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import TypedDict

from releases import (
    conflict_files,
    git,
    import_release,
    is_generated,
    newer_release,
    prepare_candidate,
    records_snapshot,
    version_of,
)

UPSTREAM_REPOSITORY = "https://github.com/openai/codex.git"
PULL_REQUEST_FIELDS = "mergeable,mergeStateStatus,headRefOid,autoMergeRequest,state"
NO_CHECKS_MESSAGE = re.compile(r"no (required )?checks reported on ")


class AutoMergeRequest(TypedDict):
    enabledAt: str


class PullRequest(TypedDict):
    mergeable: str
    mergeStateStatus: str
    headRefOid: str
    autoMergeRequest: AutoMergeRequest | None
    state: str


class Check(TypedDict):
    bucket: str


class CommandError(RuntimeError):
    """A GitHub CLI command failed."""


def gh(token_name: str, *args: str) -> str:
    result = subprocess.run(
        ["gh", *args],
        env={**os.environ, "GH_TOKEN": os.environ[token_name]},
        capture_output=True,
        encoding="utf-8",
        check=False,
    )
    if result.returncode != 0:
        raise CommandError(result.stderr)
    return result.stdout


def output(key: str, value: str) -> None:
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as file:
        file.write(f"{key}={value}\n")


def prepare_branch(version: str, snapshot: str) -> None:
    branch = f"integrate/{version}"
    remote = f"refs/heads/{branch}"
    if git("ls-remote", "origin", remote):
        git("fetch", "origin", remote)
    else:
        candidate = prepare_candidate(snapshot, "origin/main", version)
        git(
            "push",
            "--atomic",
            "origin",
            f"{snapshot}:refs/heads/upstream",
            f"{candidate}:{remote}",
        )
    output("snapshot", snapshot)
    output("branch", branch)


def required_check_failed(url: str) -> bool:
    try:
        result = gh("CHECKS_TOKEN", "pr", "checks", url, "--required", "--json", "bucket")
    except CommandError as error:
        # GitHub CLI exits before writing JSON when checks have yet to start.
        if NO_CHECKS_MESSAGE.match(str(error)):
            return False
        raise
    checks: list[Check] = json.loads(result)
    return any(check["bucket"] in {"fail", "cancel"} for check in checks)


def report_import_conflicts(url: str, snapshot: str) -> str:
    conflicts = conflict_files(f"{snapshot}^", "origin/main", snapshot)
    files = [file for file in conflicts if not is_generated(file)]
    generated_count = len(conflicts) - len(files)
    file_list = "\n".join(f"- `{file}`" for file in files)
    body = f"""\
Merge the verified upstream release snapshot and retain the fork workflows.

GitHub compares this branch with an older release and overstates the conflicts. \
Compared with the last imported release, {len(files)} files need a decision. \
{generated_count} generated files also conflict.

1. Create a worktree with a new branch from `main`.
2. Run `python3 fork/resolve.py start {snapshot}`.
3. Resolve and stage the files that the command lists.
4. Run `python3 fork/resolve.py finish` to write the generated files again.

{file_list}
"""
    gh("GH_TOKEN", "pr", "edit", url, "--body", body)
    return f"{len(files)} files conflict with the fork"


def monitor(version: str) -> None:
    pull = int(os.environ["PULL_NUMBER"])
    snapshot = os.environ["SNAPSHOT"]
    url = f"https://github.com/{os.environ['GITHUB_REPOSITORY']}/pull/{pull}"
    pull_request: PullRequest = json.loads(
        gh("CHECKS_TOKEN", "pr", "view", url, "--json", PULL_REQUEST_FIELDS)
    )
    if pull_request["state"] == "MERGED":
        return
    if pull_request["state"] == "CLOSED":
        raise RuntimeError(f"Check closed integration request {url}")

    def report(state: str, detail: str, *, skip_unchanged: bool = True) -> None:
        update = {
            "upstream": version,
            "url": url,
            "pull": pull,
            "state": state,
            "detail": detail,
            "skipUnchanged": skip_unchanged,
        }
        output("update", json.dumps(update))

    head = pull_request["headRefOid"]
    mergeable = pull_request["mergeable"]
    if not records_snapshot(head, snapshot):
        report("blocked", report_import_conflicts(url, snapshot))
        return

    if mergeable == "CONFLICTING":
        report("blocked", "Git found a merge conflict")
        return

    if mergeable == "MERGEABLE" and pull_request["mergeStateStatus"] == "BEHIND":
        gh("GH_TOKEN", "pr", "update-branch", url, "--rebase")
        report("integrating", "Checking the updated branch", skip_unchanged=False)
        return

    if mergeable == "MERGEABLE" and not pull_request["autoMergeRequest"]:
        gh(
            "GH_TOKEN",
            "pr",
            "merge",
            url,
            "--squash",
            "--auto",
            "--match-head-commit",
            head,
        )

    if required_check_failed(url):
        report("blocked", "A required check failed")
        return
    report("integrating", "Checking the update")


def prepare() -> None:
    previous = git("rev-parse", "origin/upstream")
    current = version_of(previous)
    if not records_snapshot("origin/main", previous):
        output("version", current)
        prepare_branch(current, previous)
        return

    tag = os.environ["UPSTREAM_TAG"]
    version = newer_release(tag, current)
    if version is None:
        return

    output("version", version)
    git("fetch", "--no-tags", "--depth=1", UPSTREAM_REPOSITORY, f"refs/tags/{tag}")
    snapshot = import_release(previous, version, "FETCH_HEAD")
    prepare_branch(version, snapshot)


if __name__ == "__main__":
    if sys.argv[1:] == ["monitor"]:
        monitor(os.environ["UPSTREAM"])
    else:
        prepare()
