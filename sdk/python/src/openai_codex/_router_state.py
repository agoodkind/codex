from __future__ import annotations

import asyncio
from collections.abc import Collection
from concurrent.futures import Future
from dataclasses import dataclass, field

from .errors import CodexError, TransportClosedError, map_jsonrpc_error
from .models import JsonObject, JsonValue, Notification

NotificationQueueItem = Notification | BaseException


@dataclass
class _TurnState:
    id: str
    thread_id: str | None = None
    events: dict[int, NotificationQueueItem] = field(default_factory=dict)
    first_event: int = 0
    next_event: int = 0
    subscribers: dict[object, int] = field(default_factory=dict)
    completed: bool = False
    input_thread: str | None = None
    input_loop: asyncio.AbstractEventLoop | None = None
    wakeup: Future[None] | None = None

    def wake_async_readers(self) -> None:
        if self.wakeup is not None:
            wakeup, self.wakeup = self.wakeup, None
            wakeup.set_result(None)

    def next_item(self, token: object) -> NotificationQueueItem | None:
        cursor = self.subscribers[token]
        if cursor == self.next_event:
            if self.completed:
                raise TransportClosedError("Turn is no longer streaming")
            return None
        item = self.events[cursor]
        self.subscribers[token] = cursor + 1
        return item

    def prune(self, pending_turn_threads: Collection[str]) -> bool:
        if (
            self.thread_id in pending_turn_threads
            or self.thread_id is None
            and pending_turn_threads
        ):
            return False
        consumed = min(self.subscribers.values(), default=self.next_event)
        while self.first_event < consumed:
            del self.events[self.first_event]
            self.first_event += 1
        return not self.subscribers


def decode_response(msg: JsonObject) -> JsonValue | BaseException:
    item: JsonValue | BaseException = msg.get("result")
    if "error" in msg:
        err = msg["error"]
        item = CodexError("Malformed JSON-RPC error response")
        if isinstance(err, dict):
            raw_code = err.get("code", -32000)
            try:
                # Never truncate a malformed code into a retryable queue rejection.
                if isinstance(raw_code, float) and raw_code.is_integer():
                    raw_code = int(raw_code)
                code = int(raw_code) if isinstance(raw_code, (int, str)) else None
            except (ValueError, OverflowError):
                code = None
            if code is not None:
                try:
                    item = map_jsonrpc_error(
                        code, str(err.get("message", "unknown")), err.get("data")
                    )
                except RecursionError:
                    item = CodexError("JSON-RPC error response nested too deeply")
    return item
