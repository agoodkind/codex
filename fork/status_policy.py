"""Reject older or redundant release reports before publishing them."""

from __future__ import annotations

from datetime import datetime
from typing import Annotated

from pydantic import BaseModel, ConfigDict, Field

from versions import version_key

type RunId = int | str


class StatusUpdate(BaseModel):
    """The release workflow can omit run metadata before the build starts."""

    model_config = ConfigDict(strict=True, populate_by_name=True, frozen=True)

    upstream: str
    state: str
    detail: str | None = None
    url: str | None = None
    pull: int | None = None
    commit: str | None = None
    lookup: str | None = None
    run: RunId | None = None
    started_at: Annotated[str | None, Field(alias="startedAt")] = None
    skip_unchanged: Annotated[bool, Field(alias="skipUnchanged")] = False


class Status(BaseModel):
    """The status branch stores the most recent report for a release."""

    model_config = ConfigDict(strict=True, frozen=True)

    upstream: str
    state: str
    updated_at: str
    started_at: str | None = None
    run: RunId | None = None
    detail: str | None = None
    url: str | None = None
    integration_pr: int | None = None


def later_run_reported(update: StatusUpdate, previous: Status) -> bool:
    """GitHub can deliver an older run's completion after a newer report."""
    if not update.run or not update.started_at:
        return False
    if previous.run is not None and str(previous.run) == str(update.run):
        return False
    previous_time = datetime.fromisoformat(previous.started_at or previous.updated_at)
    return previous_time > datetime.fromisoformat(update.started_at)


def accepts_update(
    update: StatusUpdate, previous: Status, upstream: str, detail: str | None
) -> bool:
    if version_key(upstream) < version_key(previous.upstream):
        return False
    if later_run_reported(update, previous):
        return False
    return not (
        update.skip_unchanged
        and previous.state == update.state
        and previous.detail == detail
        and previous.url == update.url
    )
