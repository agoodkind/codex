from __future__ import annotations

from collections.abc import Collection, Mapping
from typing import TypeAlias

JsonValue: TypeAlias = (
    str | int | float | bool | None | list["JsonValue"] | dict[str, "JsonValue"]
)

STDIO = "stdio"
HTTP = "streamable_http"


def validate_registration(
    config: Mapping[str, JsonValue],
    *,
    transport: str,
    mode: str,
    http_url: str | None,
    server_name: str,
    modern_mode: str,
    legacy_modes: Collection[str],
) -> tuple[bool, str]:
    if config.get("name") != server_name or config.get("enabled") is not True:
        return False, "registered server name or enabled state was incorrect"
    value = config.get("transport")
    if not isinstance(value, dict):
        return False, "registered server did not contain a transport object"
    if transport == STDIO:
        args = value.get("args")
        if value.get("type") != STDIO or not isinstance(args, list):
            return False, f"unexpected stdio transport: {value!r}"
        if mode not in args or STDIO not in args:
            return False, f"stdio registration omitted mode or transport: {args!r}"
        env = value.get("env")
        modern_opt_in = (
            isinstance(env, dict)
            and env.get("CODEX_MCP_PROTOCOL_VERSION") == modern_mode
        )
        if mode == modern_mode and not modern_opt_in:
            return False, "modern stdio registration omitted its protocol opt-in"
        if mode in legacy_modes and modern_opt_in:
            return (
                False,
                "legacy stdio registration unexpectedly enabled the modern protocol",
            )
    elif value.get("type") != HTTP or value.get("url") != http_url:
        return False, f"unexpected HTTP transport: {value!r}"
    return True, f"registered {value.get('type')} transport"


def validate_inventory(
    result: Mapping[str, JsonValue],
    *,
    mode: str,
    modern_mode: str,
    server_name: str,
    expected_name: str,
    expected_version: str,
    expected_resources: Collection[str],
) -> tuple[bool, str]:
    entries = result.get("data")
    if not isinstance(entries, list):
        return False, "mcpServerStatus/list result did not contain data"
    entry = next(
        (
            item
            for item in entries
            if isinstance(item, dict) and item.get("name") == server_name
        ),
        None,
    )
    if not isinstance(entry, dict):
        return False, f"{server_name!r} was absent from MCP status"

    missing: list[str] = []
    server_info = entry.get("serverInfo")
    if (
        not isinstance(server_info, dict)
        or server_info.get("name") != expected_name
        or server_info.get("version") != expected_version
    ):
        missing.append("server identity")
    tools = entry.get("tools")
    expected_tools = {"echo", "client_metadata", "progress"}
    if mode == modern_mode:
        expected_tools.add("request_input")
    if not isinstance(tools, dict):
        missing.append("tool inventory")
    else:
        absent_tools = sorted(expected_tools - set(tools))
        if absent_tools:
            missing.append("tools " + ", ".join(absent_tools))
    resources = entry.get("resources")
    resource_uris = (
        {
            item.get("uri")
            for item in resources
            if isinstance(item, dict) and isinstance(item.get("uri"), str)
        }
        if isinstance(resources, list)
        else set()
    )
    absent_resources = sorted(set(expected_resources) - resource_uris)
    if absent_resources:
        missing.append("paginated resources " + ", ".join(absent_resources))
    if missing:
        return False, "missing " + "; ".join(missing)
    return True, "identity, tools, and both paginated resources discovered"


def validate_echo(
    result: Mapping[str, JsonValue],
    sentinel: str,
) -> tuple[bool, str]:
    structured = result.get("structuredContent")
    if isinstance(structured, dict) and structured.get("text") == sentinel:
        return True, "echo returned the exact sentinel"
    return False, f"unexpected echo result: {dict(result)!r}"
