from __future__ import annotations

import asyncio
import inspect
import json
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from functools import partial, wraps
from typing import Any

from pydantic import TypeAdapter
from pydantic.json_schema import GenerateJsonSchema, JsonSchemaValue
from pydantic_core import core_schema

from ._tool_lock import _LockedTool, _ToolInput
from .generated.v2_all import FunctionDynamicToolSpec
from .models import JsonObject, JsonValue


class _ToolJsonSchema(GenerateJsonSchema):
    def default_schema(self, schema: core_schema.WithDefaultSchema) -> JsonSchemaValue:
        # Keep Python defaults local, including defaults on nested models.
        return self.generate_inner(schema["schema"])


def _check_tool_aliases(node: dict[str, Any], config: dict[str, Any]) -> None:
    # Only advertise keys the validator will actually bind. Otherwise it can
    # silently substitute a default or overwrite a validated value with an extra.
    kind = node.get("type")
    arguments = kind in ("arguments", "arguments-v3")
    with_names = config.get("validate_by_name", False)
    extras = config.get("extra_fields_behavior") == "allow"
    if arguments:
        with_names = node.get("validate_by_name", False)
        extras = node.get("var_kwargs_schema") is not None
        fields = [(a["name"], a.get("alias")) for a in node["arguments_schema"]]
    elif kind in ("model-fields", "typed-dict"):
        fields = [
            (name, field.get("validation_alias"))
            for name, field in node["fields"].items()
        ]
    elif kind == "dataclass-args":
        fields = [(f["name"], f.get("validation_alias")) for f in node["fields"]]
    else:
        return

    seen: set[str] = set()
    for name, alias in fields:
        if alias is None or alias == name:
            keys = {name}
        elif extras or not config.get("validate_by_alias", True):
            raise ValueError(f"Tool alias for {name} can be ignored or overwritten")
        elif isinstance(alias, list):
            # Only nested AliasChoices with single keys are represented
            # correctly in both the schema and the validator.
            if arguments or any(
                not isinstance(path, list) or len(path) != 1 for path in alias
            ):
                raise ValueError(f"Use a single key for the tool alias on {name}")
            keys = {path[0] for path in alias}
        else:
            keys = {alias}
        if with_names:
            keys.add(name)
        if seen.intersection(keys):
            raise ValueError(f"Tool arguments must use distinct aliases: {name}")
        seen.update(keys)


def _tool_input_schema(adapter: TypeAdapter[Any]) -> dict[str, Any]:
    # Pydantic validates Iterable items only as the callback consumes them.
    # Inspect the validator schema because a JSON Schema override can hide this.
    def check_eager(node: object, config: dict[str, Any]) -> None:
        if isinstance(node, dict):
            kind = node.get("type")
            if kind in ("model", "dataclass", "typed-dict"):
                config = node.get("config", {})
            _check_tool_aliases(node, config)
            if kind == "generator":
                raise TypeError(
                    "Use list[T] instead of Iterable[T] to validate arguments before tool calls"
                )
            for key, value in node.items():
                if isinstance(kind, str) and key in (
                    "metadata",
                    "default",
                    "serialization",
                ):
                    continue
                check_eager(value, config)
        elif isinstance(node, (list, tuple)):
            for item in node:
                check_eager(item, config)

    check_eager(adapter.core_schema, {})
    return adapter.json_schema(schema_generator=_ToolJsonSchema)


@dataclass
class _Tool:
    prepare: Callable[[JsonObject], Callable[[], Any]]
    loop: asyncio.AbstractEventLoop | None
    access: _LockedTool | None = None
    previous: "_Tool | None" = None
    withdrawn: bool = False


class _ThreadTools:
    def __init__(
        self,
        functions: Sequence[_ToolInput],
        loop: asyncio.AbstractEventLoop | None,
    ) -> None:
        self.handlers: dict[str, _Tool] = {}
        self.specs: list[JsonValue] = [self._bind(fn, loop) for fn in functions]

    def _bind(
        self,
        entry: _ToolInput,
        loop: asyncio.AbstractEventLoop | None,
    ) -> JsonObject:
        access = entry if isinstance(entry, _LockedTool) else None
        fn = access.function if access else entry
        if not (inspect.isfunction(fn) or inspect.ismethod(fn)):
            raise TypeError("Tools must be Python functions or bound methods")
        name = fn.__name__
        description = inspect.getdoc(fn) or ""
        is_async = inspect.iscoroutinefunction(fn)

        # TypeAdapter calls its target during validation. Defer the actual
        # function so a withdrawn replay never starts it or creates a coroutine.
        @wraps(fn)
        def defer(*args: Any, **kwargs: Any) -> Callable[[], object]:
            return partial(fn, *args, **kwargs)

        adapter = TypeAdapter(defer)
        schema = _tool_input_schema(adapter)
        if schema.get("type") != "object":
            raise TypeError(f"Tool {name} must take named arguments")

        def prepare_function(arguments: JsonObject) -> Callable[[], Any]:
            # Preserve JSON validation for types such as dates and UUIDs.
            return adapter.validate_json(
                json.dumps(arguments, allow_nan=False), strict=True
            )

        handler = _Tool(prepare_function, loop if is_async else None, access)
        if name in {"exec_command", "shell_command"}:
            raise ValueError(f"Reserved tool name: {name}")
        if name in self.handlers:
            raise ValueError(f"Duplicate tool name: {name}")
        if is_async and loop is None:
            raise TypeError(f"Use AsyncCodex for async tool {name}")
        self.handlers[name] = handler
        spec = FunctionDynamicToolSpec(
            type="function", name=name, description=description, input_schema=schema
        )
        return spec.model_dump(by_alias=True, exclude_none=True, mode="json")


def tool_call_can_start(
    *, retired: bool, request_owned: bool, handler_withdrawn: bool
) -> bool:
    return not retired and request_owned and not handler_withdrawn
