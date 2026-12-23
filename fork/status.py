"""[ag] Prepare Codex status updates for GitHub Actions."""

from __future__ import annotations

import base64
import json
import os
from datetime import UTC, datetime
from pathlib import Path
from typing import NotRequired, TypedDict

from releases import version_key


class StatusUpdate(TypedDict):
    state: str
    upstream: str
    detail: NotRequired[str]
    url: NotRequired[str]
    pull: NotRequired[int]
    commit: NotRequired[str]
    lookup: NotRequired[str]
    run: NotRequired[int | str]
    startedAt: NotRequired[str]
    skipUnchanged: NotRequired[bool]


class Status(TypedDict):
    upstream: str
    state: str
    updated_at: str
    detail: NotRequired[str]
    url: NotRequired[str]
    integration_pr: NotRequired[int]
    run: NotRequired[int | str]


class Release(TypedDict):
    tag_name: str
    target_commitish: str


class PullRequestHead(TypedDict):
    ref: str


class PullRequest(TypedDict):
    number: int
    merge_commit_sha: str | None
    head: PullRequestHead


def find_integration(upstream: str, commit: str) -> int | None:
    pull_requests: list[PullRequest] = json.loads(os.environ["LOOKUP_RESULT"])
    branch = f"integrate/{upstream}"
    for pull_request in pull_requests:
        if (
            pull_request["merge_commit_sha"] == commit
            and pull_request["head"]["ref"] == branch
        ):
            return pull_request["number"]
    return None


def later_run_reported(update: StatusUpdate, previous: Status) -> bool:
    """Check for a later release because GitHub can delay an earlier report."""
    run = update.get("run")
    started_at = update.get("startedAt")
    if not run or not started_at or previous.get("run") == run:
        return False
    previous_time = datetime.fromisoformat(previous["updated_at"])
    return previous_time > datetime.fromisoformat(started_at)


def next_status(update: StatusUpdate, previous: Status) -> Status | None:
    integration_pr = update.get("pull")
    commit = update.get("commit")
    if update["state"] == "published":
        release: Release = json.loads(os.environ["LOOKUP_RESULT"])
        if release["target_commitish"] != commit:
            return None
        tag = release["tag_name"]
        update["upstream"] = tag.removeprefix("v").split("+ag.")[0]
        update["detail"] = f"Published {tag}"
    elif commit:
        integration_pr = find_integration(update["upstream"], commit)

    if version_key(update["upstream"]) < version_key(previous["upstream"]):
        return None

    unchanged = (
        previous["state"] == update["state"]
        and previous.get("detail") == update.get("detail")
        and previous.get("url") == update.get("url")
    )
    if update.get("skipUnchanged") and unchanged:
        return None
    if later_run_reported(update, previous):
        return None

    now = datetime.now(UTC).isoformat(timespec="milliseconds")
    status: Status = {
        "upstream": update["upstream"],
        "state": update["state"],
        "updated_at": now.replace("+00:00", "Z"),
        "run": update.get("run") or os.environ["GITHUB_RUN_ID"],
    }
    if "detail" in update:
        status["detail"] = update["detail"]
    if "url" in update:
        status["url"] = update["url"]
    if integration_pr is not None:
        status["integration_pr"] = integration_pr
    return status


def main() -> None:
    update: StatusUpdate = json.loads(os.environ["STATUS_UPDATE"])
    previous: Status = json.loads(base64.b64decode(os.environ["CURRENT_STATUS"]))
    status = next_status(update, previous)
    if status is None:
        return
    content = json.dumps(status, separators=(",", ":"), ensure_ascii=False) + "\n"
    encoded = base64.b64encode(content.encode()).decode()
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as file:
        file.write(f"content={encoded}\n")


if __name__ == "__main__":
    main()
