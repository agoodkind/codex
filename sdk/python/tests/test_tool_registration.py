from __future__ import annotations

import json
from typing import Annotated

import pytest
from pydantic import AliasChoices, AliasPath, BaseModel, ConfigDict, Field

from openai_codex._tool_registration import _ThreadTools


class Settings(BaseModel):
    token: str = Field(default="nested-secret", alias="default")


class Preview(BaseModel):
    model_config = ConfigDict(validate_by_alias=False, validate_by_name=True)
    dry_run: bool = Field(alias="dryRun", default=False)


class PreviewPath(BaseModel):
    dry_run: bool = Field(validation_alias=AliasPath("dryRun"), default=False)


class Team(BaseModel):
    member: str = Field(validation_alias=AliasPath("project", "team"), default="admin")


class Options(BaseModel):
    model_config = ConfigDict(extra="allow")
    dry_run: bool = Field(alias="dryRun")


def test_generated_tool_schemas_keep_python_defaults_private():
    def lookup(settings: Settings, default: str = "function-secret"):
        return settings.token, default

    bound = _ThreadTools([lookup], None)
    assert "secret" not in json.dumps(bound.specs)
    schema = bound.specs[0]["inputSchema"]
    assert schema["properties"]["default"]["type"] == "string"
    assert schema["required"] == ["settings"]
    assert schema["$defs"]["Settings"]["properties"]["default"]["type"] == "string"
    assert bound.handlers["lookup"].prepare({"settings": {}})() == (
        "nested-secret",
        "function-secret",
    )
    assert bound.handlers["lookup"].prepare({"settings": {"default": "supplied"}})() == (
        "supplied",
        "function-secret",
    )


def test_reject_tool_aliases_that_can_ignore_or_replace_validated_input():
    def preview(options: Preview): ...
    def preview_path(options: PreviewPath): ...
    def assign(team: Team): ...
    def update(options: Options): ...
    def publish(dry_run: Annotated[bool, Field(alias="dryRun")], **kwargs: str): ...
    def choose(
        dry_run: Annotated[bool, Field(validation_alias=AliasChoices("dryRun", "preview"))],
    ): ...

    for tool in (preview, preview_path, assign, update, publish, choose):
        with pytest.raises(ValueError, match="alias"):
            _ThreadTools([tool], None)
