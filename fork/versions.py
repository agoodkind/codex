"""Select stable upstream releases from tags and import subjects."""

from __future__ import annotations

import re

RELEASE_PREFIX = "rust-v"
IMPORT_PREFIX = f"Import OpenAI Codex {RELEASE_PREFIX}"
VERSION_PATTERN = r"(\d+\.\d+\.\d+)"

Version = tuple[int, int, int]


def version_key(version: str) -> Version:
    major, minor, patch = version.split(".")
    return int(major), int(minor), int(patch)


def match_version(pattern: str, text: str) -> str:
    match = re.fullmatch(pattern, text)
    if match is None:
        raise ValueError(f"Expected a stable Codex release, found {text!r}")
    return match.group(1)


def newer_release(tag: str, current: str) -> str | None:
    version = match_version(RELEASE_PREFIX + VERSION_PATTERN, tag)
    if version_key(version) > version_key(current):
        return version
    return None
