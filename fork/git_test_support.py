"""Isolate Git state for fork import tests."""

from __future__ import annotations

import os
import tempfile
import unittest
from contextlib import chdir, contextmanager
from typing import TYPE_CHECKING
from unittest.mock import patch

from releases import git

if TYPE_CHECKING:
    from collections.abc import Generator

MAIN_BRANCH = "main"
GIT_USER = "Sync"
GIT_EMAIL = "sync@example.com"
HEAD = "HEAD"


@contextmanager
def expect_error(error: type[BaseException], message: str) -> Generator[None]:
    """Check that the operation fails with the expected diagnostic."""
    try:
        yield
    except error as failure:
        if message not in str(failure):
            raise AssertionError(f"Expected {message!r} in {failure!s}") from failure
    else:
        raise AssertionError(f"Expected {error.__name__} containing {message!r}")


def object_directory() -> str:
    return git("rev-parse", "--path-format=absolute", "--git-path", "objects")


class GitTestCase(unittest.TestCase):
    """Run each test in a private repository with a local author identity."""

    def setUp(self) -> None:
        directory = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(chdir(directory))
        self.enterContext(
            patch.dict(
                os.environ,
                GIT_CONFIG_GLOBAL=os.devnull,
                GIT_AUTHOR_NAME=GIT_USER,
                GIT_AUTHOR_EMAIL=GIT_EMAIL,
                GIT_COMMITTER_NAME=GIT_USER,
                GIT_COMMITTER_EMAIL=GIT_EMAIL,
            )
        )
        git("init", "--quiet", "-b", MAIN_BRANCH)
