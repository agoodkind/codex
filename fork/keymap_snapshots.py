"""[ag] Check the six keymap snapshots eligible for whole-file replay."""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

PREFIX = "codex-rs/tui/src/snapshots/codex_tui__keymap_setup__tests__keymap_picker_"
TEST_MODULE = "keymap_setup::tests::"
PICKERS = {
    "custom": "picker_custom_render_snapshot",
    "fast_mode_enabled": "keymap_picker_fast_mode_enabled_snapshot",
    "first_actions": "picker_content_snapshot",
    "global_chord": "picker_global_chord_render_snapshot",
    "narrow": "picker_narrow_render_snapshot",
    "wide": "picker_wide_render_snapshot",
}
SNAPSHOTS = {f"{PREFIX}{name}.snap" for name in PICKERS}
TESTS = tuple(TEST_MODULE + test for test in PICKERS.values())
HEADER = b"---\nsource: tui/src/keymap_setup.rs\nexpression: "
HEADER_END = b"\n---\n"
ROOT = Path(__file__).resolve().parents[1]
REFERENCE_FILE = "INSTA_SNAPSHOT_REFERENCES_FILE"
REFERENCE_NAME = "checked"
TEST_OPTIONS = ("--lib", "--", "--exact", "--color", "never")
CHECK_ENV = {"INSTA_UPDATE": "no", "INSTA_FORCE_PASS": "0"}


def valid_snapshot(content: bytes) -> bool:
    """Require the keymap source and a nonempty UTF-8 rendering."""
    if not content.startswith(HEADER):
        return False
    _, _, body = content.partition(HEADER_END)
    return bool(body.decode().strip())


def check(build_args: list[str]) -> None:
    """Require the renderer to check every snapshot even if a test changes its name."""
    command = ["cargo", "test", *build_args, *TEST_OPTIONS, *TESTS]
    with TemporaryDirectory() as directory:
        references = Path(directory) / REFERENCE_NAME
        references.touch()
        environment = {**os.environ, **CHECK_ENV, REFERENCE_FILE: str(references)}
        subprocess.run(command, env=environment, check=True)
        checked = {Path(line) for line in references.read_text().splitlines()}
    missing = sorted(path for path in SNAPSHOTS if ROOT / path not in checked)
    if missing:
        raise SystemExit("Keymap tests skipped these snapshots:\n" + "\n".join(missing))


if __name__ == "__main__":
    check(sys.argv[1:])
