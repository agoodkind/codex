from __future__ import annotations

from collections.abc import Iterable, Mapping
from dataclasses import dataclass

TARGET_KEY = "target_triple"
WINDOWS_TARGET = "windows"


@dataclass(frozen=True)
class WorkflowArtifact:
    name: str
    size_in_bytes: int


def platform_targets(packages: Mapping[str, Mapping[str, str]]) -> tuple[str, ...]:
    return tuple(package[TARGET_KEY] for package in packages.values())


def artifact_candidates(target: str) -> tuple[str, str]:
    return target, f"{target}-unsigned"


def choose_workflow_artifacts(
    targets: Iterable[str],
    artifacts: Iterable[WorkflowArtifact],
) -> list[WorkflowArtifact]:
    by_name = {artifact.name: artifact for artifact in artifacts}
    selected: list[WorkflowArtifact] = []
    for target in targets:
        for name in artifact_candidates(target):
            artifact = by_name.get(name)
            if artifact is not None:
                selected.append(artifact)
                break
        else:
            raise FileNotFoundError(
                f"Expected workflow artifact not found for target {target}"
            )
    return selected


def archive_name_for_target(artifact_prefix: str, target: str) -> str:
    if WINDOWS_TARGET in target:
        return f"{artifact_prefix}-{target}.exe.zst"
    return f"{artifact_prefix}-{target}.zst"
