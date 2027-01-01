from __future__ import annotations

import os
from pathlib import Path

import pytest

from openai_codex import _cli_runtime, client as client_module


def test_default_runtime_is_resolved_from_installed_runtime_package(
    tmp_path: Path,
) -> None:
    fake_binary = tmp_path / ("codex.exe" if _cli_runtime.os.name == "nt" else "codex")
    fake_binary.write_text("")
    ops = _cli_runtime.CodexBinResolverOps(
        installed_codex_path=lambda: fake_binary,
        path_exists=lambda path: path == fake_binary,
    )

    config = client_module.CodexConfig()
    assert config.codex_bin is None
    assert _cli_runtime.resolve_codex_bin(config, ops) == fake_binary


def test_runtime_path_dir_is_prepended_without_duplicates(tmp_path: Path) -> None:
    path_dir = tmp_path / "codex-path"
    env = {"PATH": os.pathsep.join(["/usr/bin", str(path_dir), "/bin"])}

    _cli_runtime._prepend_path_dirs(env, (path_dir,))

    assert env["PATH"] == os.pathsep.join([str(path_dir), "/usr/bin", "/bin"])


def test_runtime_path_dir_preserves_windows_path_key(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    path_dir = tmp_path / "codex-path"
    monkeypatch.setattr(_cli_runtime.os, "name", "nt")
    env = {
        "PATH": "/usr/bin",
        "Path": os.pathsep.join(["C\\Windows", str(path_dir)]),
    }

    _cli_runtime._prepend_path_dirs(env, (path_dir,))

    assert env == {"Path": os.pathsep.join([str(path_dir), "C\\Windows"])}


@pytest.mark.parametrize("relative", [False, True], ids=["absolute", "relative"])
def test_explicit_codex_bin_override_takes_priority(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, relative: bool
) -> None:
    monkeypatch.chdir(tmp_path)
    explicit_binary = tmp_path / (
        "custom-codex.exe" if _cli_runtime.os.name == "nt" else "custom-codex"
    )
    explicit_binary.write_text("")
    ops = _cli_runtime.CodexBinResolverOps(
        installed_codex_path=lambda: (_ for _ in ()).throw(
            AssertionError("packaged runtime should not be used")
        ),
        path_exists=Path.exists,
    )

    override = f"./{explicit_binary.name}" if relative else str(explicit_binary)
    config = client_module.CodexConfig(
        codex_bin=override, cwd=str(tmp_path / "workspace")
    )
    assert _cli_runtime.resolve_codex_bin(config, ops) == explicit_binary


def test_missing_runtime_package_requires_explicit_codex_bin() -> None:
    ops = _cli_runtime.CodexBinResolverOps(
        installed_codex_path=lambda: (_ for _ in ()).throw(
            FileNotFoundError("missing packaged runtime")
        ),
        path_exists=lambda _path: False,
    )

    with pytest.raises(FileNotFoundError, match="missing packaged runtime"):
        _cli_runtime.resolve_codex_bin(client_module.CodexConfig(), ops)


def test_broken_runtime_package_does_not_fall_back() -> None:
    ops = _cli_runtime.CodexBinResolverOps(
        installed_codex_path=lambda: (_ for _ in ()).throw(
            FileNotFoundError("missing packaged binary")
        ),
        path_exists=lambda _path: False,
    )

    with pytest.raises(FileNotFoundError) as exc_info:
        _cli_runtime.resolve_codex_bin(client_module.CodexConfig(), ops)

    assert str(exc_info.value) == ("missing packaged binary")
