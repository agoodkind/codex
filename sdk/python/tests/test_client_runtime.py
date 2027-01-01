from pathlib import Path

import pytest
from runtime_helpers import (
    _load_update_script_module,
    _write_fake_codex_package_archive,
)


def test_stage_runtime_release_copies_package_layout_and_sets_version(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    script = _load_update_script_module()
    # The release wheel test stages the full sibling project. This test needs just its metadata.
    runtime = tmp_path / "python-runtime"
    runtime.mkdir()
    (runtime / "pyproject.toml").write_text(
        '[project]\nname = "template"\nversion = "0"\n'
    )
    monkeypatch.setattr(script, "python_runtime_root", lambda: runtime)
    package_archive = _write_fake_codex_package_archive(tmp_path, script)

    staged = script.stage_python_runtime_package(
        tmp_path / "runtime-stage",
        "1.2.3",
        package_archive,
    )
    package_root = script.staged_runtime_package_root(staged)

    assert {
        "metadata": (package_root / "codex-package.json").read_text(),
        "codex": (package_root / "bin" / script.runtime_binary_name()).read_text(),
        "code_mode_host": (
            package_root / "bin" / script.runtime_code_mode_host_name()
        ).read_text(),
        "bwrap": (package_root / "codex-resources" / "bwrap").read_text(),
        "rg": (package_root / "codex-path" / "rg").read_text(),
    } == {
        "metadata": '{"variant":"codex"}\n',
        "codex": "fake codex\n",
        "code_mode_host": "fake code mode host\n",
        "bwrap": "fake bwrap\n",
        "rg": "fake rg\n",
    }
    assert 'name = "openai-codex-cli-bin"' in (staged / "pyproject.toml").read_text()
    assert 'version = "1.2.3"' in (staged / "pyproject.toml").read_text()
