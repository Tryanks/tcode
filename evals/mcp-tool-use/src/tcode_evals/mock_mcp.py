"""A mock MCP server that replays Tcode's surface and records every call."""

from __future__ import annotations

import json
import secrets
import threading
from collections import Counter
from collections.abc import Callable
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any, ClassVar

from .cases import MOCK_DEFAULT, MOCK_ERROR, MOCK_SEQUENCE, mock_problems
from .pull_requests import LIST_TOOL, linked, listing
from .shell_sim import DEFAULT_REPO
from .surface import ServerSurface, Surface

MCP_PATH = "/mcp/"
CALLBACK_PATH = "/callback/"
GENERIC_RESULT: Any = {"ok": True}
DEFAULT_RESULTS: dict[str, Any] = {
    "start_thread": {"thread_id": "thread-new-{n}", "created": True},
    "preview_screenshot": (
        "image/png, 1280x720: the page as preview_snapshot describes it. "
        "This harness returns the picture as this line of text."
    ),
}

Callback = Callable[[dict[str, Any]], dict[str, Any]]


class MockError(ValueError):
    pass


def compact(value: Any) -> str:
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def numbered(value: Any, n: int) -> Any:
    if isinstance(value, str):
        return value.replace("{n}", str(n))
    if isinstance(value, list):
        return [numbered(item, n) for item in value]
    if isinstance(value, dict):
        return {key: numbered(item, n) for key, item in value.items()}
    return value


def canned(mocks: dict[str, Any], tool: str, nth: int) -> tuple[Any, bool]:
    mock = mocks.get(tool, MOCK_DEFAULT)
    if isinstance(mock, dict) and MOCK_SEQUENCE in mock:
        sequence = mock[MOCK_SEQUENCE]
        mock = sequence[min(nth, len(sequence) - 1)]
    if isinstance(mock, dict) and MOCK_ERROR in mock:
        return mock[MOCK_ERROR], True
    if mock == MOCK_DEFAULT:
        return numbered(DEFAULT_RESULTS.get(tool, GENERIC_RESULT), nth + 1), False
    return mock, False


def check_mocks(mocks: dict[str, Any]) -> None:
    if problems := mock_problems(mocks):
        raise MockError("; ".join(f"mock for {problem}" for problem in problems))


class McpSample:
    def __init__(self, mock: MockMcp, case: dict[str, Any], servers: list[ServerSurface]):
        self.case = case
        self.mocks: dict[str, Any] = case.get("setup", {}).get("mocks") or {}
        self._repo: str = (case.get("setup", {}).get("world") or {}).get("repo", DEFAULT_REPO)
        check_mocks(self.mocks)
        self.token = secrets.token_hex(32)
        self.servers = {server.name: server for server in servers}
        self.log: list[dict[str, Any]] = []
        self.callbacks: dict[str, Callback] = {}
        self.shown: Callable[[str], str] = lambda text: text
        self._mock = mock
        self._lock = threading.Lock()
        self._counts: Counter[str] = Counter()

    def __enter__(self) -> McpSample:
        return self

    def __exit__(self, *_: object) -> None:
        self.close()

    def close(self) -> None:
        self._mock.forget(self)

    def url(self, server: str) -> str:
        return f"{self._mock.base_url}{MCP_PATH}{server}"

    def callback_url(self, name: str) -> str:
        return f"{self._mock.base_url}{CALLBACK_PATH}{name}"

    def record(self, entry: dict[str, Any]) -> dict[str, Any]:
        with self._lock:
            entry = {"seq": len(self.log), **entry}
            self.log.append(entry)
            return entry

    def answer(self, tool: str) -> tuple[Any, bool]:
        with self._lock:
            nth = self._counts[tool]
            self._counts[tool] += 1
            if tool == LIST_TOOL and self.mocks.get(tool, MOCK_DEFAULT) == MOCK_DEFAULT:
                return listing(linked(self._link_calls(), self._repo)), False
        return canned(self.mocks, tool, nth)

    def _link_calls(self) -> list[tuple[str, Any]]:
        earlier = [
            (call["tool"], call.get("input"))
            for turn in self.case.get("setup", {}).get("priorTurns") or []
            for call in turn.get("toolCalls") or []
        ]
        ran = [
            (entry["tool"], entry["args"])
            for entry in self.log
            if "gate" not in entry and not entry["error"]
        ]
        return earlier + ran

    def call_tool(self, server: ServerSurface, params: dict[str, Any]) -> dict[str, Any]:
        name = params.get("name")
        args = params.get("arguments") or {}
        tool = server.tool(name) if isinstance(name, str) else None
        if tool is None:
            result, error = f"Unknown tool: {name}", True
        elif not isinstance(args, dict):
            result, error = f"Invalid arguments for {name}: expected an object", True
        elif missing := [
            key for key in tool.get("inputSchema", {}).get("required", []) if key not in args
        ]:
            result, error = f"Invalid arguments for {name}: missing {', '.join(missing)}", True
        else:
            result, error = self.answer(name)
        self.record(
            {"tool": name, "server": server.name, "args": args, "result": result, "error": error}
        )
        text = self.shown(result if isinstance(result, str) else compact(result))
        return {"content": [{"type": "text", "text": text}], "isError": error}


class MockMcp:
    _active: ClassVar[dict[int, MockMcp]] = {}
    _active_lock: ClassVar[threading.Lock] = threading.Lock()

    def __init__(self, surface: Surface, host: str = "127.0.0.1"):
        self.surface = surface
        self._host = host
        self._samples: dict[str, McpSample] = {}
        self._lock = threading.Lock()
        self._httpd: ThreadingHTTPServer | None = None
        self._thread: threading.Thread | None = None
        self._verbatim: dict[int, tuple[str, str]] = {}
        self.base_url = ""

    def __enter__(self) -> MockMcp:
        handler = type("Handler", (_Handler,), {"mock": self})
        self._httpd = ThreadingHTTPServer((self._host, 0), handler)
        self._httpd.daemon_threads = True
        self.base_url = f"http://{self._host}:{self._httpd.server_address[1]}"
        self._thread = threading.Thread(target=self._httpd.serve_forever, daemon=True)
        self._thread.start()
        with self._active_lock:
            self._active.setdefault(id(self.surface), self)
        return self

    def __exit__(self, *_: object) -> None:
        with self._active_lock:
            if self._active.get(id(self.surface)) is self:
                del self._active[id(self.surface)]
        assert self._httpd is not None and self._thread is not None
        self._httpd.shutdown()
        self._httpd.server_close()
        self._thread.join()

    @classmethod
    def active(cls, surface: Surface) -> MockMcp | None:
        with cls._active_lock:
            return cls._active.get(id(surface))

    def sample(self, case: dict[str, Any], exclude: frozenset[str] = frozenset()) -> McpSample:
        role = case.get("setup", {}).get("role", "top")
        sample = McpSample(self, case, self.surface.for_role(role, exclude))
        with self._lock:
            self._samples[sample.token] = sample
        return sample

    def forget(self, sample: McpSample) -> None:
        with self._lock:
            self._samples.pop(sample.token, None)

    def lookup(self, token: str) -> McpSample | None:
        with self._lock:
            return self._samples.get(token)

    def verbatim(self, server: ServerSurface) -> tuple[str, str]:
        with self._lock:
            if id(server) not in self._verbatim:
                self._verbatim[id(server)] = (
                    compact(server.initialize),
                    compact({"tools": server.tools}),
                )
            return self._verbatim[id(server)]


class _Handler(BaseHTTPRequestHandler):
    mock: ClassVar[MockMcp]
    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args: Any) -> None:
        pass

    def do_GET(self) -> None:
        self._method_not_allowed()

    def do_DELETE(self) -> None:
        self._method_not_allowed()

    def do_POST(self) -> None:
        length = self.headers.get("Content-Length")
        if length is None:
            return self._send(HTTPStatus.LENGTH_REQUIRED, "text/plain", "length required")
        body = self.rfile.read(int(length))
        sample = self._sample()
        if sample is None:
            return self._send(HTTPStatus.UNAUTHORIZED, "text/plain", "unauthorized")
        try:
            payload = json.loads(body)
        except ValueError:
            return self._send(HTTPStatus.BAD_REQUEST, "text/plain", "invalid JSON")
        if self.path.startswith(CALLBACK_PATH):
            return self._callback(sample, self.path[len(CALLBACK_PATH) :], payload)
        server = (
            sample.servers.get(self.path[len(MCP_PATH) :]) if self.path.startswith(MCP_PATH) else None
        )
        if server is None:
            return self._send(HTTPStatus.NOT_FOUND, "text/plain", "not found")
        messages = payload if isinstance(payload, list) else [payload]
        replies = [reply for message in messages if (reply := self._rpc(sample, server, message))]
        if not replies:
            return self._send(HTTPStatus.ACCEPTED, None, "")
        text = f"[{','.join(replies)}]" if isinstance(payload, list) else replies[0]
        self._send(HTTPStatus.OK, "application/json", text)

    def _rpc(self, sample: McpSample, server: ServerSurface, message: Any) -> str | None:
        if not isinstance(message, dict) or "id" not in message or "method" not in message:
            return None
        request_id = compact(message["id"])
        method = message["method"]
        initialize, tools = self.mock.verbatim(server)
        if method == "initialize":
            result = initialize
        elif method == "tools/list":
            result = tools
        elif method == "ping":
            result = "{}"
        elif method == "tools/call":
            result = compact(sample.call_tool(server, message.get("params") or {}))
        else:
            error = compact({"code": -32601, "message": f"Method not found: {method}"})
            return f'{{"jsonrpc":"2.0","id":{request_id},"error":{error}}}'
        return f'{{"jsonrpc":"2.0","id":{request_id},"result":{result}}}'

    def _callback(self, sample: McpSample, name: str, payload: Any) -> None:
        callback = sample.callbacks.get(name)
        if callback is None:
            return self._send(HTTPStatus.NOT_FOUND, "text/plain", "not found")
        try:
            reply = callback(payload)
        except Exception as error:
            return self._send(
                HTTPStatus.INTERNAL_SERVER_ERROR, "text/plain", f"{type(error).__name__}: {error}"
            )
        self._send(HTTPStatus.OK, "application/json", compact(reply))

    def _sample(self) -> McpSample | None:
        scheme, _, token = self.headers.get("Authorization", "").partition(" ")
        return self.mock.lookup(token) if scheme == "Bearer" else None

    def _method_not_allowed(self) -> None:
        self.send_response(HTTPStatus.METHOD_NOT_ALLOWED)
        self.send_header("Allow", "POST")
        self.send_header("Content-Length", "0")
        self.end_headers()

    def _send(self, status: HTTPStatus, content_type: str | None, text: str) -> None:
        body = text.encode("utf-8")
        self.send_response(status)
        if content_type:
            self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
