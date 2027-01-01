from __future__ import annotations

import pytest

from codex_package.distribution import (
    WorkflowArtifact,
    archive_name_for_target,
    choose_workflow_artifacts,
    platform_targets,
)

LINUX_TARGET = "x86_64-unknown-linux-musl"
WINDOWS_TARGET = "aarch64-pc-windows-msvc"
PROXY = "codex-responses-api-proxy"
ARTIFACT_SIZE = 128


def test_platform_order_and_signed_artifact_precedence() -> None:
    targets = platform_targets(
        {
            "linux": {"target_triple": LINUX_TARGET},
            "windows": {"target_triple": WINDOWS_TARGET},
        }
    )
    signed = WorkflowArtifact(LINUX_TARGET, ARTIFACT_SIZE)
    linux_unsigned = WorkflowArtifact(f"{LINUX_TARGET}-unsigned", ARTIFACT_SIZE)
    windows_unsigned = WorkflowArtifact(f"{WINDOWS_TARGET}-unsigned", ARTIFACT_SIZE)

    assert choose_workflow_artifacts(
        targets, [windows_unsigned, linux_unsigned, signed]
    ) == [signed, windows_unsigned]
    assert (
        archive_name_for_target(PROXY, WINDOWS_TARGET)
        == f"{PROXY}-{WINDOWS_TARGET}.exe.zst"
    )


def test_missing_artifact_identifies_its_target() -> None:
    with pytest.raises(FileNotFoundError, match=LINUX_TARGET):
        choose_workflow_artifacts([LINUX_TARGET], [])
