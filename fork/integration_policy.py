"""Decide which action a verified integration request permits."""

from __future__ import annotations

from enum import StrEnum

from pydantic import BaseModel, ConfigDict, Field

FAILED_BUCKETS = frozenset({"fail", "cancel"})
PASS_BUCKET = "pass"
BEHIND = "BEHIND"
MERGEABLE = "MERGEABLE"
SYNC_BOT = "agoodkind-codex-sync[bot]"
TRUNK = "main"


class CheckStatus(StrEnum):
    PENDING = "pending"
    FAILED = "failed"
    PASSED = "passed"


class PullRequest(BaseModel):
    model_config = ConfigDict(strict=True, populate_by_name=True)

    mergeable: str
    merge_state_status: str = Field(alias="mergeStateStatus")
    head_ref_oid: str = Field(alias="headRefOid")
    head_ref_name: str = Field(alias="headRefName")
    base_ref_name: str = Field(alias="baseRefName")
    is_cross_repository: bool = Field(alias="isCrossRepository")
    state: str


class Check(BaseModel):
    model_config = ConfigDict(strict=True)

    bucket: str


class IntegrationAction(StrEnum):
    BLOCK = "block"
    UPDATE = "update"
    MERGE = "merge"
    WAIT = "wait"


def matches_branch(request: PullRequest, author: str, branch: str, head: str) -> bool:
    return (
        author == SYNC_BOT
        and not request.is_cross_repository
        and request.base_ref_name == TRUNK
        and request.head_ref_name == branch
        and request.head_ref_oid == head
    )


def check_status(checks: list[Check]) -> CheckStatus:
    if any(check.bucket in FAILED_BUCKETS for check in checks):
        return CheckStatus.FAILED
    if checks and all(check.bucket == PASS_BUCKET for check in checks):
        return CheckStatus.PASSED
    return CheckStatus.PENDING


def integration_action(request: PullRequest, checks: CheckStatus) -> IntegrationAction:
    if checks == CheckStatus.FAILED:
        return IntegrationAction.BLOCK
    if request.merge_state_status == BEHIND:
        return IntegrationAction.UPDATE
    if request.mergeable == MERGEABLE and checks == CheckStatus.PASSED:
        return IntegrationAction.MERGE
    return IntegrationAction.WAIT
