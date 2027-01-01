"""Run explicitly registered Python functions for app-server dynamic tool calls."""

import asyncio
import json
import threading
from collections.abc import Callable, Generator
from concurrent.futures import Future, ThreadPoolExecutor
from contextlib import contextmanager, suppress
from contextvars import copy_context
from dataclasses import dataclass, field, replace
from typing import Any

from pydantic import ValidationError

from ._tool_registration import _ThreadTools as _ThreadTools, _Tool, tool_call_can_start
from .models import JsonObject


def _tool_text(text: str) -> str:
    # The app-server JSON parser rejects lone surrogates, which can occur in
    # Python filesystem paths. Preserve valid pairs and replace only unpaired ones.
    if text.isascii():
        return text
    return text.encode("utf-16-le", "surrogatepass").decode("utf-16-le", "replace")


def _tool_reply(text: str, *, success: bool) -> JsonObject:
    return {"success": success, "contentItems": [{"type": "inputText", "text": text}]}


def _function_reply(value: object) -> JsonObject:
    text = (
        _tool_text(value)
        if isinstance(value, str)
        else json.dumps(value, allow_nan=False)
    )
    return _tool_reply(text, success=True)


@dataclass
class _PendingCall:
    thread_id: str
    turn_id: str | None
    tool: _Tool | None
    future: Future[Any] | None = None
    task: asyncio.Task[Any] | None = None

    def cancel(self) -> None:
        if (task := self.task) is not None:
            with suppress(
                RuntimeError
            ):  # The owning event loop can close concurrently.
                task.get_loop().call_soon_threadsafe(task.cancel)
        elif (future := self.future) is not None:
            future.cancel()


@dataclass
class _ToolRegistration:
    owner: "_ToolDispatcher"
    loop: asyncio.AbstractEventLoop
    cancelled: bool = False
    thread_id: str | None = None
    installed: dict[str, _Tool] = field(default_factory=dict)


class _ToolDispatcher:
    """Keep user code off the stdout reader so tools can make other SDK calls."""

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._threads: dict[str, dict[str, _Tool]] = {}
        self._workers = ThreadPoolExecutor(thread_name_prefix="codex-tool")
        # Sync callbacks can wait for an async tool on another turn.
        self._validation = ThreadPoolExecutor(
            thread_name_prefix="codex-tool-validation"
        )
        # Locked results must release their resource even if validation workers
        # are waiting for this turn or an unrelated reply is stuck in the pipe.
        self._snapshots = ThreadPoolExecutor(
            max_workers=1, thread_name_prefix="codex-tool-result"
        )
        # A callback can be waiting for another turn whose reply must be sent.
        self._replies = ThreadPoolExecutor(
            max_workers=1, thread_name_prefix="codex-tool-reply"
        )
        self._pending: dict[str | int, _PendingCall] = {}
        self._retired = False

    def retire(self) -> None:
        """Stop new invocations immediately, even if the shutdown worker is busy."""
        with self._lock:
            self._retired = True

    @contextmanager
    def pending_registration(self) -> Generator[_ToolRegistration, None, None]:
        registration = _ToolRegistration(self, asyncio.get_running_loop())
        try:
            yield registration
        except asyncio.CancelledError:
            # Cancelling to_thread leaves the response decoder on the reader.
            # Order cancellation, registration and dispatch under the same lock.
            with self._lock:
                registration.cancelled = True
                if registration.thread_id is not None:
                    self._withdraw(registration.thread_id, registration.installed)
                withdrawn = [
                    call
                    for call in self._pending.values()
                    if call.tool is not None and call.tool.withdrawn
                ]
            # Cancelling a future can immediately reenter the dispatcher.
            for call in withdrawn:
                call.cancel()
            raise
        else:
            with self._lock:
                previous = [tool.previous for tool in registration.installed.values()]
                for tool in registration.installed.values():
                    tool.previous = None
            # Dropping a handler can run application code that reenters the dispatcher.
            del previous

    def _withdraw(self, thread_id: str, installed: dict[str, _Tool]) -> None:
        current = self._threads.get(thread_id)
        if current is None:
            return
        for key, tool in installed.items():
            tool.withdrawn = True
            if current.get(key) is not tool:
                continue  # A newer resume owns this name.
            previous = tool.previous
            while previous is not None and previous.withdrawn:
                previous = previous.previous
            if previous is None:
                del current[key]
            else:
                current[key] = previous
        if not current:
            del self._threads[thread_id]

    def register(
        self,
        thread_id: str,
        tools: _ThreadTools,
        registration: _ToolRegistration | None = None,
    ) -> None:
        with self._lock:
            if registration is not None and registration.cancelled:
                return
            # Resuming a live thread may rebind only some of its saved declarations.
            current = self._threads.setdefault(thread_id, {})
            if registration is None:
                # Keep current alive until the lock is released.
                self._threads[thread_id] = current | tools.handlers
                return
            # Replay must see the new handlers immediately, even before the
            # awaiting caller receives the response. Keep their predecessors
            # until that caller either accepts the bindings or cancels.
            registration.thread_id = thread_id
            for key, tool in tools.handlers.items():
                bound = replace(tool, previous=current.get(key))
                current[key] = registration.installed[key] = bound

    def dispatch(
        self, msg: JsonObject, send: Callable[[Callable[[], JsonObject | None]], None]
    ) -> bool:
        request_id, params = msg["id"], msg.get("params")
        if not isinstance(request_id, (str, int)) or not isinstance(params, dict):
            return False
        thread_id, turn_id = params.get("threadId"), params.get("turnId")
        name, arguments = params.get("tool"), params.get("arguments")
        if not isinstance(thread_id, str):
            return False
        if not isinstance(name, str) or params.get("namespace") is not None:
            return False
        with self._lock:
            if self._retired:
                return False
            # Resume can replay an outstanding request, even after we sent the reply.
            if request_id in self._pending:
                return True
            tools = self._threads.get(thread_id)
            if tools is None:
                return False
            tool = tools.get(name)
            if tool is None:
                return False  # Let the low-level handler serve other saved tools.
            pending = _PendingCall(
                thread_id, turn_id if isinstance(turn_id, str) else None, tool
            )

            def reply(result: JsonObject) -> None:
                def claim() -> JsonObject | None:
                    # The writer may wait behind a full pipe. Check ownership
                    # after acquiring the write lock, without holding ours for I/O.
                    with self._lock:
                        if self._pending.get(request_id) is not pending:
                            return None
                        # A result's finalizer can reenter the dispatcher.
                        _keep_alive = pending.future, pending.task
                        pending.future = pending.task = None
                        pending.tool = None
                        if tool.withdrawn:
                            return {
                                "id": request_id,
                                "result": _tool_reply(
                                    "Python tool failed", success=False
                                ),
                            }
                        return {"id": request_id, "result": result}

                send(claim)

            self._pending[request_id] = pending

            def fail(message: str) -> bool:
                self._replies.submit(reply, _tool_reply(message, success=False))
                return True

            if not isinstance(turn_id, str) or not isinstance(arguments, dict):
                return fail("Invalid tool call")

            def check_active(task: asyncio.Task[Any] | None = None) -> None:
                # Resume cancellation can withdraw the handler while the server
                # still expects a reply. Only a cancelled request suppresses it.
                with self._lock:
                    if not tool_call_can_start(
                        retired=self._retired,
                        request_owned=self._pending.get(request_id) is pending,
                        handler_withdrawn=tool.withdrawn,
                    ):
                        raise asyncio.CancelledError
                    pending.task = task

            def prepare() -> Callable[[], Any]:
                check_active()
                return tool.prepare(arguments)

            def invoke_sync() -> object:
                call = prepare()
                check_active()
                return call()

            async def invoke_async(call: Callable[[], Any]) -> object:
                # Cancel the task itself. Cancelling the threadsafe proxy would
                # release the lock before the coroutine finishes its cleanup.
                check_active(asyncio.current_task())
                try:
                    return await call()
                except (SystemExit, KeyboardInterrupt) as exc:
                    # asyncio re-raises these on the host loop even if the task has a waiter.
                    raise RuntimeError("Python tool exited") from exc

            # Validation and admission can finish in another caller's context.
            context = copy_context()
            access = tool.access
            ticket = (
                access.lock._enqueue(exclusive=access.exclusive) if access else None
            )
            pending.future = ticket

        def result(done: Future[Any]) -> JsonObject:
            try:
                return _function_reply(done.result())
            except ValidationError:
                return _tool_reply("Invalid tool arguments", success=False)
            except BaseException:
                # Never expose application exceptions or tracebacks.
                return _tool_reply("Python tool failed", success=False)

        def release() -> None:
            nonlocal ticket
            if access is not None and ticket is not None:
                access.lock._release(ticket)
                ticket = (
                    None  # Detach the admission callback and its captured arguments.
                )

        def serialized(done: Future[JsonObject]) -> None:
            release()
            with self._lock:
                if self._pending.get(request_id) is pending:
                    self._replies.submit(reply, done.result())

        def complete(done: Future[Any]) -> None:
            # Snapshot mutable results under the lock, but never hold it for I/O.
            with self._lock:
                if self._pending.get(request_id) is pending:
                    if access is None:
                        self._replies.submit(lambda: reply(result(done)))
                        return
                    snapshot = self._snapshots.submit(result, done)
                else:
                    snapshot = None
            if snapshot is None:
                release()
            else:
                snapshot.add_done_callback(serialized)

        def submit(
            on_done: Callable[[Future[Any]], None],
            call: Callable[[], Any] | None = None,
        ) -> None:
            future: Future[Any] | None = None
            with self._lock:
                if self._pending.get(request_id) is pending:
                    if self._retired or tool.withdrawn:
                        fail("Python tool failed")
                    elif tool.loop is None:
                        future = self._workers.submit(invoke_sync)
                    elif not tool.loop.is_running():
                        fail("Tool loop closed")
                    elif call is None:
                        future = self._validation.submit(prepare)
                    else:
                        coro = invoke_async(call)
                        try:
                            future = context.run(
                                asyncio.run_coroutine_threadsafe, coro, tool.loop
                            )
                        except RuntimeError:
                            coro.close()
                            fail("Tool loop closed")
                    pending.future = future
            if future is None:
                release()
            else:
                future.add_done_callback(on_done)

        def validated(done: Future[Any]) -> None:
            # Validation can run application code. Wait for its worker to
            # finish, even when the request is cancelled.
            if done.cancelled() or done.exception() is not None:
                complete(done)
            else:
                submit(complete, done.result())

        next_step = complete if tool.loop is None else validated
        if ticket is not None and access is not None:
            ticket.add_done_callback(lambda _: submit(next_step))
            access.lock._drain()
        else:
            submit(next_step)
        return True

    def cancel(self, request_id: str | int) -> None:
        with self._lock:
            pending = self._pending.pop(request_id, None)
        if pending is not None:
            pending.cancel()

    def finish(self, thread_id: str, turn_id: str | None = None) -> None:
        """Release calls for a completed turn, or all bindings for an unloaded thread."""
        # Interrupted turns can withdraw calls without serverRequest/resolved.
        with self._lock:
            removed = self._threads.pop(thread_id, None) if turn_id is None else None
            cancelled = [
                self._pending.pop(key)
                for key, call in list(self._pending.items())
                if call.thread_id == thread_id
                and (turn_id is None or call.turn_id == turn_id)
            ]
        del removed
        for call in cancelled:
            call.cancel()

    def close(self) -> None:
        with self._lock:
            threads, self._threads = self._threads, {}
            pending, self._pending = self._pending, {}
        del threads
        for call in pending.values():
            call.cancel()
        self._workers.shutdown(wait=False, cancel_futures=True)
        self._validation.shutdown(wait=False, cancel_futures=True)
        self._snapshots.shutdown(wait=False, cancel_futures=True)
        self._replies.shutdown(wait=False, cancel_futures=True)
