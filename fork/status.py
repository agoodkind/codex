"""[ag] Report integration and release progress to GitHub Actions."""

from __future__ import annotations

import base64
import os
from datetime import UTC, datetime
from pathlib import Path

from pydantic import BaseModel, ConfigDict, TypeAdapter

from releases import GIT_ENCODING
from status_policy import Status, StatusUpdate, accepts_update

CURRENT_STATUS = "CURRENT_STATUS"
STATUS_UPDATE = "STATUS_UPDATE"
LOOKUP_RESULT = "LOOKUP_RESULT"
GITHUB_RUN_ID = "GITHUB_RUN_ID"
GITHUB_OUTPUT = "GITHUB_OUTPUT"
CONTENT = "content"
INTEGRATION_PREFIX = "integrate/"
PUBLISHED = "published"
TAG_PREFIX = "v"
REVISION_SEPARATOR = "+ag."
TIME_PRECISION = "milliseconds"
UTC_OFFSET = "+00:00"
UTC_SUFFIX = "Z"


class Release(BaseModel):
    model_config = ConfigDict(strict=True)

    tag_name: str
    target_commitish: str

    @property
    def upstream(self) -> str:
        version, _, _ = self.tag_name.removeprefix(TAG_PREFIX).partition(
            REVISION_SEPARATOR
        )
        return version


class PullRequestHead(BaseModel):
    model_config = ConfigDict(strict=True)

    ref: str


class PullRequest(BaseModel):
    model_config = ConfigDict(strict=True)

    number: int
    merge_commit_sha: str | None
    head: PullRequestHead


PULL_REQUESTS = TypeAdapter(list[PullRequest])


def output(key: str, value: str) -> None:
    with Path(os.environ[GITHUB_OUTPUT]).open("a", encoding=GIT_ENCODING) as file:
        file.write(f"{key}={value}\n")


def find_integration(upstream: str, commit: str) -> int | None:
    requests = PULL_REQUESTS.validate_json(os.environ[LOOKUP_RESULT], strict=True)
    branch = f"{INTEGRATION_PREFIX}{upstream}"
    for request in requests:
        if request.merge_commit_sha == commit and request.head.ref == branch:
            return request.number
    return None


def next_status(update: StatusUpdate, previous: Status) -> Status | None:
    integration_pr = update.pull
    upstream = update.upstream
    detail = update.detail
    if update.state == PUBLISHED:
        release = Release.model_validate_json(os.environ[LOOKUP_RESULT])
        if release.target_commitish != update.commit:
            return None
        upstream = release.upstream
        detail = f"Published {release.tag_name}"
    elif update.commit:
        integration_pr = find_integration(upstream, update.commit)

    if not accepts_update(update, previous, upstream, detail):
        return None

    now = datetime.now(UTC).isoformat(timespec=TIME_PRECISION)
    return Status(
        upstream=upstream,
        state=update.state,
        updated_at=now.replace(UTC_OFFSET, UTC_SUFFIX),
        started_at=update.started_at,
        run=update.run or os.environ[GITHUB_RUN_ID],
        detail=detail,
        url=update.url,
        integration_pr=integration_pr,
    )


def main() -> None:
    update = StatusUpdate.model_validate_json(os.environ[STATUS_UPDATE])
    previous = Status.model_validate_json(base64.b64decode(os.environ[CURRENT_STATUS]))
    status = next_status(update, previous)
    if status is None:
        return
    content = status.model_dump_json(exclude_none=True) + "\n"
    encoded = base64.b64encode(content.encode(GIT_ENCODING)).decode(GIT_ENCODING)
    output(CONTENT, encoded)


if __name__ == "__main__":
    main()
