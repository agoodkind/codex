from __future__ import annotations

from pathlib import Path

WINDOWS_BINARY = "codex.exe"
POSIX_BINARY = "codex"


def executable_path(package: Path, *, windows: bool) -> Path:
    if windows:
        filename = WINDOWS_BINARY
    else:
        filename = POSIX_BINARY
    return package / "bin" / filename
