#!/usr/bin/env python3
from __future__ import annotations

import re
import tomllib
from pathlib import Path

# [ag] Only check out the V8 commit that both Cargo files select.
REPOSITORY = "https://github.com/openai-oss-forks/rusty_v8.git"
COMMIT = re.compile(r"[0-9a-f]{40}")
MANIFEST = Path("Cargo.toml")
LOCKFILE = Path("Cargo.lock")


def pinned_revision() -> str:
    with MANIFEST.open("rb") as source:
        manifest = tomllib.load(source)
    try:
        dependency = manifest["patch"]["crates-io"]["v8"]
    except KeyError as error:
        raise SystemExit(f"Pin V8 under [patch.crates-io] in {MANIFEST}") from error
    revision = dependency.get("rev")
    if dependency.get("git") != REPOSITORY:
        raise SystemExit(f"Set the V8 repository in {MANIFEST} to {REPOSITORY}")
    if not isinstance(revision, str) or not COMMIT.fullmatch(revision):
        raise SystemExit(f"Pin V8 to a full commit hash in {MANIFEST}")

    with LOCKFILE.open("rb") as source:
        packages = tomllib.load(source)["package"]
    expected = f"git+{REPOSITORY}?rev={revision}#{revision}"
    sources: list[str | None] = []
    for package in packages:
        if package["name"] == "v8":
            sources.append(package.get("source"))
    if sources != [expected]:
        raise SystemExit(f"Match the V8 revision in {LOCKFILE} to {revision}")
    return revision


if __name__ == "__main__":
    print(f"revision={pinned_revision()}")
