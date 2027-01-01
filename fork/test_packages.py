"""Select Rust packages with fork tests and run the fork checks."""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

from pydantic import BaseModel

import keymap_snapshots

METADATA = ("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1")
CARGO_TEST = ("cargo", "test")
# Keep compiling these two test harnesses even though neither declares ag_ cases.
COMPILE_ONLY = frozenset({"codex-login", "codex-title-history"})
UNIT_OPTIONS = ("--timings", "--lib", "--bin", "codex", "--", "::ag_", "--color", "never")
INTEGRATION_TARGETS = {
    "codex-cli": "app_server",
    "codex-model-provider": "provider_environment",
    "codex-agent-message-board-client": "remote_board",
}
RECOVERY_TARGET = (
    "--package",
    "codex-app-server",
    "--test",
    "all",
    "--",
    "daemon_update_recovery::contract::ag_",
    "--color",
    "never",
)
INTEGRATION_OPTIONS = ("--", "ag_", "--color", "never")
FORK_CASE = re.compile(rb"\bfn\s+ag_\w+\s*\(")
RUST_SOURCES = "*.rs"
LIBRARY = "lib"
INTEGRATION = "test"
PACKAGE = "--package"
TARGET = "--test"


class CargoTarget(BaseModel):
    name: str
    kind: list[str]
    src_path: Path

    def has_fork_units(self) -> bool:
        # Cargo's explicit --lib selection also runs opt-in library targets.
        if LIBRARY not in self.kind:
            return False
        for source in self.src_path.parent.rglob(RUST_SOURCES):
            if FORK_CASE.search(source.read_bytes()):
                return True
        return False


class CargoPackage(BaseModel):
    name: str
    targets: list[CargoTarget]


class Workspace(BaseModel):
    packages: list[CargoPackage]

    def selected_packages(self) -> list[str]:
        packages = set(COMPILE_ONLY)
        integrations: set[str] = set()
        for package in self.packages:
            integration = INTEGRATION_TARGETS.get(package.name)
            for target in package.targets:
                if target.has_fork_units():
                    packages.add(package.name)
                if INTEGRATION in target.kind and target.name == integration:
                    packages.add(package.name)
                    integrations.add(target.name)
        missing = set(INTEGRATION_TARGETS.values()) - integrations
        if missing:
            raise ValueError(f"Missing fork integration targets: {sorted(missing)}")
        return sorted(packages)


def main() -> None:
    metadata = subprocess.check_output(METADATA)
    workspace = Workspace.model_validate_json(metadata)
    arguments = sys.argv[1:]
    for package in workspace.selected_packages():
        arguments.extend((PACKAGE, package))

    subprocess.run([*CARGO_TEST, *arguments, *UNIT_OPTIONS], check=True)
    keymap_snapshots.check(arguments)
    for integration in INTEGRATION_TARGETS.values():
        arguments.extend((TARGET, integration))
    subprocess.run([*CARGO_TEST, *arguments, *INTEGRATION_OPTIONS], check=True)
    # Several packages call their integration target all. Select only the app server.
    subprocess.run([*CARGO_TEST, *sys.argv[1:], *RECOVERY_TARGET], check=True)


if __name__ == "__main__":
    main()
