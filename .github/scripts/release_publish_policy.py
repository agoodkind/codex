from __future__ import annotations

import json
import re

from releases import is_valid_stable_release_version, should_update_version

FAILED_DOWNLOAD = 1
STABLE_CHANNEL = "latest"
RELEASE_TAG_PREFIX = "rust-v"

RETRYABLE_STATUSES = {"500", "502", "503", "504"}
# gh uses different status prefixes for asset downloads and release lookups.
DOWNLOAD_STATUS_RE = re.compile(
    r"(?:HTTP |non-200 OK status code: )([0-9]{3})(?:[: ]|$)"
)
DETAIL_STATUS_RE = re.compile(
    r"\b(?:HTTP(?:[ \t]+Error|/[0-9]+(?:\.[0-9]+)?)?"
    r"|non-200[ \t]+OK[ \t]+status[ \t]+code:)[ \t]+([0-9]{3})\b"
)
TCP_ENDPOINT = r"(?:(?:[0-9]{1,3}\.){3}[0-9]{1,3}|\[[0-9a-fA-F:.]+\]):[0-9]+"
TCP_RESET = rf"read tcp {TCP_ENDPOINT}->{TCP_ENDPOINT}: read: connection reset by peer"
READ_ERROR = rf"(?:unexpected EOF|{TCP_RESET})"
BROKEN_HTTP1 = r"net/http: HTTP/1\.x transport connection broken: "
DOWNLOAD_TRANSPORT_RE = re.compile(
    rf"{READ_ERROR}"
    rf'|Get "https://[^"\s]+": (?:EOF|(?:{BROKEN_HTTP1})?{READ_ERROR})'
    r"|stream error: stream ID [0-9]+; PROTOCOL_ERROR; received from peer"
)


class ChannelMetadataError(ValueError):
    pass


def retryable_download(return_code: int, stderr: str) -> bool:
    if return_code != FAILED_DOWNLOAD:
        return False
    stderr = stderr.strip()
    first, *details = stderr.splitlines() or [""]
    if DOWNLOAD_TRANSPORT_RE.fullmatch(first):
        return not details
    # gh can report only the last failure in a concurrent batch. If a 502
    # masks an earlier 403, both missing files can be retried.
    status = DOWNLOAD_STATUS_RE.match(first)
    if not status or status.group(1) not in RETRYABLE_STATUSES:
        return False
    # Upstream statuses can appear anywhere in the message, even on the first line.
    for detail in DETAIL_STATUS_RE.finditer(stderr):
        code = detail.group(1)
        if not code.startswith("2") and code not in RETRYABLE_STATUSES:
            return False
    for line in map(str.lstrip, details):
        if line.startswith(("context canceled", 'Get "', "read tcp ", "stream error:")):
            return False
        if line in {"EOF", "unexpected EOF"}:
            return False
    return True


def update_channel(raw: str, version: str, channel: str, key: str) -> bool:
    try:
        metadata = json.loads(raw)
    except json.JSONDecodeError as error:
        if channel == STABLE_CHANNEL:
            raise ChannelMetadataError(f"invalid channel metadata for {key}") from error
        return True
    tag = metadata.get("tag_name") if isinstance(metadata, dict) else None
    if not isinstance(tag, str) or not tag.startswith(RELEASE_TAG_PREFIX):
        if channel == STABLE_CHANNEL:
            raise ChannelMetadataError(f"invalid channel metadata for {key}")
        return True

    current = tag.removeprefix(RELEASE_TAG_PREFIX)
    if channel == STABLE_CHANNEL:
        if not is_valid_stable_release_version(current):
            raise ChannelMetadataError(
                f"invalid stable version in channel metadata for {key}"
            )
        # Reruns can repair installer writes interrupted before channel finalization.
        if version == current:
            return True
    return should_update_version(version, current)
