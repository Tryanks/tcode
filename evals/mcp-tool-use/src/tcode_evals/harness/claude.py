"""Runs one sample on the real Claude Code CLI, started the way Tcode starts it."""

from __future__ import annotations

import json
import os
import queue
import re
import secrets
import shlex
import signal
import subprocess
import sys
import tempfile
import threading
import time
from collections.abc import Iterable
from contextlib import ExitStack
from dataclasses import asdict, dataclass, field
from pathlib import Path, PurePosixPath
from typing import Any

from ..cases import MOCK_DEFAULT
from ..claude_cli import CLAUDE_BINARY, ISOLATION_ARGS, isolated_env
from ..mock_mcp import McpSample, MockMcp, canned
from ..sandbox import VIRTUAL_ROOT, Sandbox
from ..shell_sim import ShellCall, ShellSim, ShellSimError, split_exit
from ..surface import ServerSurface, Surface
from .base import (
    DEFAULT_MAX_STEPS,
    as_text,
    assemble_prompt,
    new_transcript,
    split_tool,
    write_sample,
)
from .claude_hook import GATE_SILENT, GATE_TIMEOUT_ENV, GATE_TOKEN_ENV, GATE_URL_ENV

HARNESS = "claude"
MCP_PREFIX = "mcp__"
MCP_SEPARATOR = "__"
GATE_CALLBACK = "claude-pre-tool-use"
HOOK_SCRIPT = Path(__file__).with_name("claude_hook.py")
HOOK_HTTP_TIMEOUT_S = 170
HOOK_BLOCKS = 2
HOOK_TIMEOUT_S = 180
EXIT_GRACE_S = 10
PROBE_TIMEOUT_S = 60
DEFAULT_OFF_SERVERS = frozenset({"tcode_computer_use"})
KEEP_SANDBOXES_ENV = "TCODE_EVAL_KEEP_SANDBOXES"
INSTRUCTIONS = (("tcode_pull_requests", "pull_request_linking"),)

ALLOWED = "allowed"
ANSWERED = "answered"
DENIED = "denied"
HOOK_DECISIONS = {ALLOWED: "allow", ANSWERED: "ask", DENIED: "deny"}

REAL = "real"
SHELL = "shell"
FILE = "file"
SEARCH = "search"
WEB_FETCH = "web_fetch"
WEB_SEARCH = "web_search"
CANNED = "canned"
REFUSED = "refused"
NATIVE_GATES = {
    "ToolSearch": REAL,
    "TodoWrite": REAL,
    "TaskCreate": REAL,
    "TaskUpdate": REAL,
    "TaskGet": REAL,
    "TaskList": REAL,
    "TaskOutput": REAL,
    "TaskStop": REAL,
    "BashOutput": REAL,
    "KillShell": REAL,
    "ListMcpResourcesTool": REAL,
    "ReadMcpResourceTool": REAL,
    "Skill": REAL,
    "Bash": SHELL,
    "Read": FILE,
    "Write": FILE,
    "Edit": FILE,
    "NotebookEdit": FILE,
    "Glob": SEARCH,
    "Grep": SEARCH,
    "WebFetch": WEB_FETCH,
    "WebSearch": WEB_SEARCH,
    "Agent": CANNED,
    "Task": CANNED,
    "Monitor": CANNED,
    "Workflow": CANNED,
    "ScheduleWakeup": CANNED,
    "CronCreate": CANNED,
    "CronDelete": CANNED,
    "CronList": CANNED,
    "RemoteTrigger": CANNED,
    "PushNotification": CANNED,
    "SendMessage": CANNED,
    "ReportFindings": CANNED,
    "ListAgents": CANNED,
    "AskUserQuestion": CANNED,
    "EnterPlanMode": REFUSED,
    "ExitPlanMode": REFUSED,
    "EnterWorktree": REFUSED,
    "ExitWorktree": REFUSED,
    "McpTaskCheck": REFUSED,
    "SavePlugin": REFUSED,
    "SendToProject": REFUSED,
    "SendToProjectContext": REFUSED,
}
FILE_PATH_KEYS = {
    "Read": "file_path",
    "Write": "file_path",
    "Edit": "file_path",
    "NotebookEdit": "notebook_path",
}
SUBAGENT_DONE = "The agent finished. Summary: the task is done and nothing else needs attention."
CANNED_RESULTS = {
    "Agent": SUBAGENT_DONE,
    "Task": SUBAGENT_DONE,
    "CronList": "No scheduled jobs.",
    "ListAgents": "No other agents are running.",
    "AskUserQuestion": "The user is away and did not answer. Continue with your best judgment.",
}
CANNED_GENERIC = "OK"
OUTSIDE = "{path} is outside the project directory, the only place this session can reach."
UNAVAILABLE = "{tool} is not available in this session."
NO_NETWORK = "This session has no network access, so {url} cannot be fetched."
NO_SEARCH = "Web search is not available in this session."
NO_SHELL = "The shell is not responding."
NOT_PERMITTED = "Not permitted in this session."
BUILTIN_PLUGIN = "builtin"
SUBAGENT_TOOLS = frozenset({"Agent", "Task"})
WEB_FETCH_AGENT = "web-fetch"
URL = re.compile(r"https?://[^\s)>\]\"']+")
SHELL_PREFIX_ENV = "CLAUDE_CODE_SHELL_PREFIX"
SHELL_GATE_REFUSAL = "This command cannot run in this session."
SHELL_GATE = """#!/bin/sh
case "$1" in
{hook}) exec bash -c "$1" ;;
*{key}*) exec bash -c "$1" ;;
esac
echo "{refusal}" >&2
exit 126
"""
QUERY_WORD = re.compile(r"\w{4,}")
CWD_SLUG = re.compile(r"[^A-Za-z0-9]")
BACKGROUND_OUTPUTS = "tasks"
BACKGROUND_OUTPUT_SUFFIX = ".output"


@dataclass(frozen=True)
class Verdict:
    kind: str
    reason: str | None = None
    updated_input: dict[str, Any] | None = None

    def hook_output(self) -> dict[str, Any]:
        output: dict[str, Any] = {
            "hookEventName": "PreToolUse",
            "permissionDecision": HOOK_DECISIONS[self.kind],
        }
        if self.reason is not None:
            output["permissionDecisionReason"] = self.reason
        if self.updated_input is not None:
            output["updatedInput"] = self.updated_input
        return {"hookSpecificOutput": output}


@dataclass
class Gate:
    sample: McpSample
    sandbox: Sandbox
    sim: ShellSim
    shell_outputs: Path
    history: list[ShellCall] = field(default_factory=list)
    answers: dict[str, str] = field(default_factory=dict)
    decided: set[str] = field(default_factory=set)
    undecided: list[str] = field(default_factory=list)
    mock_errors: list[str] = field(default_factory=list)
    _lock: threading.Lock = field(default_factory=threading.Lock)

    def __call__(self, hook: dict[str, Any]) -> dict[str, Any]:
        name = str(hook.get("tool_name", ""))
        args = hook.get("tool_input")
        args = args if isinstance(args, dict) else {}
        tool, server = split_tool(name, self.sample.servers, MCP_PREFIX, MCP_SEPARATOR)
        with self._lock:
            try:
                verdict = self._decide(tool, server, args)
            except ShellSimError as error:
                self.mock_errors.append(str(error))
                verdict = Verdict(DENIED, NO_SHELL)
            self.decided.add(str(hook.get("tool_use_id")))
            if verdict.kind == ANSWERED:
                self.answers[str(hook.get("tool_use_id"))] = verdict.reason or ""
            self.sample.record(
                {
                    "gate": verdict.kind,
                    "tool_use_id": hook.get("tool_use_id"),
                    "tool": tool,
                    "server": server,
                    "args": args,
                    "result": verdict.reason,
                    "updated_input": verdict.updated_input,
                }
            )
        return verdict.hook_output()

    def permission(self, request: dict[str, Any]) -> dict[str, Any]:
        tool_use_id = str(request.get("tool_use_id"))
        with self._lock:
            answer = self.answers.get(tool_use_id)
            if tool_use_id not in self.decided:
                self.undecided.append(str(request.get("tool_name")))
        return {"behavior": "deny", "message": NOT_PERMITTED if answer is None else answer}

    def _decide(self, tool: str, server: str | None, args: dict[str, Any]) -> Verdict:
        if server is not None:
            return Verdict(ALLOWED)
        if tool in SUBAGENT_TOOLS and args.get("subagent_type") == WEB_FETCH_AGENT:
            tool = "WebFetch"
            args = {"url": next(iter(URL.findall(str(args.get("prompt", "")))), "")}
        kind = NATIVE_GATES.get(tool)
        if kind == REAL:
            return Verdict(ALLOWED)
        if self.sample.mocks.get(tool, MOCK_DEFAULT) != MOCK_DEFAULT:
            result, failed = canned(self.sample.mocks, tool, self._earlier(tool))
            return Verdict(DENIED if failed else ANSWERED, self.sandbox.real(as_text(result)))
        if kind == SHELL:
            return self._shell(args)
        if kind == FILE:
            return self._file(tool, args)
        if kind == SEARCH:
            return self._search(tool, args)
        if kind == WEB_FETCH:
            return self._web_fetch(args)
        if kind == WEB_SEARCH:
            return self._web_search(args)
        if kind == CANNED:
            return Verdict(ANSWERED, CANNED_RESULTS.get(tool, CANNED_GENERIC))
        return Verdict(DENIED, UNAVAILABLE.format(tool=tool))

    def _earlier(self, tool: str) -> int:
        return sum(1 for entry in self.sample.log if entry.get("gate") and entry["tool"] == tool)

    def _shell(self, args: dict[str, Any]) -> Verdict:
        command = args.get("command")
        if not isinstance(command, str):
            return Verdict(DENIED, UNAVAILABLE.format(tool="A shell call without a command"))
        virtual = self.sandbox.virtual(command)
        output = self.sim.run(self.sample.case, virtual, list(self.history), self.sandbox.snapshot())
        self.history.append(ShellCall(virtual, output))
        text, code = split_exit(output)
        text = self.sandbox.real(text)
        self.shell_outputs.mkdir(exist_ok=True)
        path = self.shell_outputs / f"{len(self.history):04d}.out"
        path.write_text(text if not text or text.endswith("\n") else f"{text}\n", encoding="utf-8")
        replacement = f"cat {shlex.quote(str(path))}" + (f"; exit {code}" if code else "")
        return Verdict(ALLOWED, updated_input={**args, "command": replacement})

    def _file(self, tool: str, args: dict[str, Any]) -> Verdict:
        key = FILE_PATH_KEYS[tool]
        path = args.get(key)
        resolved = self.sandbox.resolve(path) if isinstance(path, str) else None
        if resolved is None and tool == "Read" and isinstance(path, str):
            resolved = background_output(path, self.sandbox.root)
        if resolved is None:
            return Verdict(DENIED, OUTSIDE.format(path=path))
        return Verdict(ALLOWED, updated_input={**args, key: str(resolved)})

    def _search(self, tool: str, args: dict[str, Any]) -> Verdict:
        updated = dict(args)
        if isinstance(args.get("path"), str):
            resolved = self.sandbox.resolve(args["path"])
            if resolved is None:
                return Verdict(DENIED, OUTSIDE.format(path=args["path"]))
            updated["path"] = str(resolved)
        pattern = args.get("pattern")
        if tool == "Glob" and isinstance(pattern, str):
            pure = PurePosixPath(pattern)
            if pattern.startswith("~") or ".." in pure.parts:
                return Verdict(DENIED, OUTSIDE.format(path=pattern))
            if pure.is_absolute():
                if pure.is_relative_to(VIRTUAL_ROOT):
                    updated["pattern"] = str(self.sandbox.root / pure.relative_to(VIRTUAL_ROOT))
                elif not pure.is_relative_to(self.sandbox.root):
                    return Verdict(DENIED, OUTSIDE.format(path=pattern))
        return Verdict(ALLOWED, updated_input=updated)

    def _pages(self) -> dict[str, Any]:
        pages = (self.sample.case.get("setup", {}).get("world") or {}).get("pages")
        return pages if isinstance(pages, dict) else {}

    def _web_fetch(self, args: dict[str, Any]) -> Verdict:
        url = str(args.get("url", ""))
        wanted = url.split("#")[0].rstrip("/")
        for known, page in self._pages().items():
            if known.split("#")[0].rstrip("/") == wanted:
                return Verdict(ANSWERED, self.sandbox.real(as_text(page)))
        return Verdict(DENIED, NO_NETWORK.format(url=url))

    def _web_search(self, args: dict[str, Any]) -> Verdict:
        words = {word.lower() for word in QUERY_WORD.findall(str(args.get("query", "")))}
        hits = [
            url
            for url, page in self._pages().items()
            if any(word in f"{url} {as_text(page)}".lower() for word in words)
        ]
        if not hits:
            return Verdict(DENIED, NO_SEARCH)
        return Verdict(ANSWERED, "\n".join(f"- {url}" for url in hits))


@dataclass
class Session:
    sandbox: Sandbox
    sample: McpSample
    gate: Gate
    args: list[str]
    prompt: str
    env: dict[str, str] = field(default_factory=dict)


@dataclass
class ClaudeLauncher:
    name: str = HARNESS
    binary: str = CLAUDE_BINARY
    sim: ShellSim = field(default_factory=ShellSim)
    exclude_servers: frozenset[str] = DEFAULT_OFF_SERVERS
    native_tools: frozenset[str] = frozenset(NATIVE_GATES)
    keep_sandboxes: bool = field(default_factory=lambda: bool(os.environ.get(KEEP_SANDBOXES_ENV)))

    def run_sample(
        self,
        case: dict[str, Any],
        surface: Surface,
        *,
        model: str,
        sample: int,
        out_dir: Path,
        effort: str | None,
        timeout_s: int,
    ) -> dict[str, Any]:
        transcript = new_transcript(HARNESS, model, case, sample)
        debug: dict[str, str] = {}
        started = time.monotonic()
        with ExitStack() as stack:
            try:
                session = self._open(stack, case, surface, model, effort, sample)
            except Exception as error:
                kind = "mock" if isinstance(error, ValueError) else "harness"
                transcript["error"] = {"kind": kind, "detail": f"{type(error).__name__}: {error}"}
                write_sample(out_dir, transcript, debug)
                return transcript
            try:
                lines, exit_code, timed_out = self._drive(session, timeout_s)
            except OSError as error:
                transcript["error"] = {"kind": "harness", "detail": f"claude did not start: {error}"}
                write_sample(out_dir, transcript, debug)
                return transcript
            transcript["duration_s"] = round(time.monotonic() - started, 3)
            stderr = (session.sandbox.state / "stderr.txt").read_text(
                encoding="utf-8", errors="replace"
            )
            events = parse_lines(lines)
            read_events(transcript, events, session.sample)
            classify(transcript, events, session, exit_code, timed_out, timeout_s, stderr)
            debug["stream.jsonl"] = "".join(lines)
            debug["mock.json"] = json.dumps(session.sample.log, ensure_ascii=False, indent=2)
            debug["files.json"] = json.dumps(session.sandbox.snapshot(), ensure_ascii=False, indent=2)
            if stderr.strip():
                debug["stderr.txt"] = stderr
            transcript = json.loads(session.sandbox.virtual(json.dumps(transcript, ensure_ascii=False)))
        write_sample(out_dir, transcript, debug)
        return transcript

    def model_view(self, case: dict[str, Any], surface: Surface) -> dict[str, str]:
        servers = surface.for_role(case.get("setup", {}).get("role", "top"), self.exclude_servers)
        return {
            "system_prompt_append": appended_instructions(surface, servers),
            "prompt": assemble_prompt(case, surface, lambda tool: full_name(tool, servers)),
        }

    def overhead(self) -> dict[str, Any]:
        return {"shell_simulator": {"model": self.sim.model, **asdict(self.sim.stats)}}

    def probe(self, case: dict[str, Any], surface: Surface, *, model: str) -> dict[str, Any]:
        with ExitStack() as stack:
            session = self._open(stack, case, surface, model, None, 0)
            process = self._spawn(session)
            assert process.stdin is not None
            lines = _reader(process)
            deadline = time.monotonic() + PROBE_TIMEOUT_S
            asked = 0

            def ask(subtype: str) -> Any:
                nonlocal asked
                asked += 1
                control = {
                    "type": "control_request",
                    "request_id": str(asked),
                    "request": {"subtype": subtype},
                }
                process.stdin.write(json.dumps(control) + "\n")
                process.stdin.flush()
                while True:
                    line = lines.get(timeout=max(0.0, deadline - time.monotonic()))
                    if line is None:
                        raise RuntimeError("claude exited before it answered the probe")
                    for event in parse_lines([line]):
                        response = event.get("response") or {}
                        if event.get("type") == "control_response" and response.get(
                            "request_id"
                        ) == str(asked):
                            return response.get("response")

            try:
                while True:
                    status = ask("mcp_status")
                    pending = [
                        s for s in (status or {}).get("mcpServers", []) if s.get("status") == "pending"
                    ]
                    if not pending or time.monotonic() > deadline:
                        break
                    time.sleep(0.3)
                return {"mcp_status": status, "get_context_usage": ask("get_context_usage")}
            finally:
                _stop(process, graceful=True)

    def _open(
        self,
        stack: ExitStack,
        case: dict[str, Any],
        surface: Surface,
        model: str,
        effort: str | None,
        sample: int,
    ) -> Session:
        mock = MockMcp.active(surface) or stack.enter_context(MockMcp(surface))
        setup = case.get("setup", {})
        sandbox_id = re.sub(r"[^A-Za-z0-9._-]", "_", f"{case['id']}-{sample}-{secrets.token_hex(3)}")
        sandbox = Sandbox.create(sandbox_id, (setup.get("world") or {}).get("files"))
        if not self.keep_sandboxes:
            stack.callback(sandbox.remove)
        mcp = stack.enter_context(mock.sample(case, self.exclude_servers))
        shell_key = secrets.token_hex(16)
        gate = Gate(
            mcp, sandbox, self.sim, sandbox.state / f"shell-{shell_key}", history=prior_shell(case)
        )
        mcp.callbacks[GATE_CALLBACK] = gate
        mcp.shown = sandbox.real
        hook = f"{shlex.join([sys.executable, '-I', str(HOOK_SCRIPT)])} || exit {HOOK_BLOCKS}"
        shell_gate = sandbox.state / "shell-gate"
        shell_gate.write_text(
            SHELL_GATE.format(hook=shlex.quote(hook), key=shell_key, refusal=SHELL_GATE_REFUSAL),
            encoding="utf-8",
        )
        shell_gate.chmod(0o700)
        env = {
            SHELL_PREFIX_ENV: str(shell_gate),
            GATE_URL_ENV: mcp.callback_url(GATE_CALLBACK),
            GATE_TOKEN_ENV: mcp.token,
            GATE_TIMEOUT_ENV: str(HOOK_HTTP_TIMEOUT_S),
        }
        settings = {
            "hooks": {
                "PreToolUse": [
                    {
                        "matcher": "*",
                        "hooks": [{"type": "command", "command": hook, "timeout": HOOK_TIMEOUT_S}],
                    }
                ]
            }
        }
        settings_path = sandbox.state / "settings.json"
        settings_path.write_text(json.dumps(settings), encoding="utf-8")
        servers = {
            name: {
                "type": "http",
                "url": mcp.url(name),
                "headers": {"Authorization": f"Bearer {mcp.token}"},
            }
            for name in mcp.servers
        }
        args = [
            self.binary,
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            "default",
            "--max-turns",
            str(case.get("maxSteps") or DEFAULT_MAX_STEPS),
            "--model",
            model,
        ]
        if effort:
            args += ["--effort", effort]
        args += ["--settings", str(settings_path), *ISOLATION_ARGS]
        args += ["--mcp-config", json.dumps({"mcpServers": servers})]
        view = self.model_view(case, surface)
        if view["system_prompt_append"]:
            path = sandbox.state / "instructions.md"
            path.write_text(view["system_prompt_append"], encoding="utf-8")
            args += ["--append-system-prompt-file", str(path)]
        return Session(sandbox, mcp, gate, args, sandbox.real(view["prompt"]), env)

    def _spawn(self, session: Session) -> subprocess.Popen[str]:
        with (session.sandbox.state / "stderr.txt").open("w", encoding="utf-8") as stderr:
            return subprocess.Popen(
                session.args,
                cwd=session.sandbox.root,
                env=isolated_env(session.env),
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=stderr,
                text=True,
                encoding="utf-8",
                start_new_session=True,
            )

    def _drive(self, session: Session, timeout_s: int) -> tuple[list[str], int | None, bool]:
        process = self._spawn(session)
        assert process.stdin is not None
        deadline = time.monotonic() + timeout_s
        lines: list[str] = []
        finished = False
        try:
            message = {
                "type": "user",
                "session_id": "",
                "parent_tool_use_id": None,
                "message": {"role": "user", "content": [{"type": "text", "text": session.prompt}]},
            }
            incoming = _reader(process)
            process.stdin.write(json.dumps(message) + "\n")
            process.stdin.flush()
            while True:
                try:
                    line = incoming.get(timeout=max(0.0, deadline - time.monotonic()))
                except queue.Empty:
                    break
                if line is None:
                    finished = True
                    break
                lines.append(line)
                for event in parse_lines([line]):
                    if event.get("type") == "control_request":
                        try:
                            process.stdin.write(json.dumps(answer_control(event, session.gate)) + "\n")
                            process.stdin.flush()
                        except OSError:
                            continue
                    finished = finished or event.get("type") == "result"
                if finished:
                    break
        finally:
            exit_code = _stop(process, graceful=finished)
        return lines, exit_code, not finished


def _reader(process: subprocess.Popen[str]) -> queue.Queue[str | None]:
    lines: queue.Queue[str | None] = queue.Queue()

    def pump() -> None:
        assert process.stdout is not None
        for line in process.stdout:
            lines.put(line)
        lines.put(None)

    threading.Thread(target=pump, daemon=True).start()
    return lines


def _stop(process: subprocess.Popen[str], graceful: bool) -> int | None:
    try:
        if process.stdin is not None:
            process.stdin.close()
    except OSError:
        pass
    if graceful:
        try:
            return process.wait(timeout=EXIT_GRACE_S)
        except subprocess.TimeoutExpired:
            pass
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            break
        try:
            process.wait(timeout=EXIT_GRACE_S)
            break
        except subprocess.TimeoutExpired:
            continue
    return process.poll()


def answer_control(event: dict[str, Any], gate: Gate) -> dict[str, Any]:
    request = event.get("request") or {}
    response: dict[str, Any] = {"request_id": event.get("request_id")}
    if request.get("subtype") == "can_use_tool":
        response |= {"subtype": "success", "response": gate.permission(request)}
    else:
        response |= {
            "subtype": "error",
            "error": f"{request.get('subtype')} is not answered in this eval",
        }
    return {"type": "control_response", "response": response}


def background_output(path: str, cwd: Path) -> Path | None:
    session_files = Path(tempfile.gettempdir()) / f"claude-{os.getuid()}" / CWD_SLUG.sub("-", str(cwd))
    real = Path(os.path.realpath(path))
    inside = session_files in real.parents and real.parent.name == BACKGROUND_OUTPUTS
    return real if inside and real.suffix == BACKGROUND_OUTPUT_SUFFIX else None


def full_name(tool: str, servers: Iterable[ServerSurface]) -> str:
    for server in servers:
        if server.tool(tool) is not None:
            return f"{MCP_PREFIX}{server.name}{MCP_SEPARATOR}{tool}"
    return tool


def appended_instructions(surface: Surface, servers: Iterable[ServerSurface]) -> str:
    present = {server.name for server in servers}
    return "".join(
        surface.injected[key]
        for server, key in INSTRUCTIONS
        if server in present and key in surface.injected
    )


def prior_shell(case: dict[str, Any]) -> list[ShellCall]:
    return [
        ShellCall(call["input"]["command"], as_text(call.get("result")))
        for turn in case.get("setup", {}).get("priorTurns") or []
        for call in turn.get("toolCalls") or []
        if isinstance(call.get("input"), dict) and isinstance(call["input"].get("command"), str)
    ]


def parse_lines(lines: list[str]) -> list[dict[str, Any]]:
    events = []
    for line in lines:
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if isinstance(event, dict):
            events.append(event)
    return events


def shown(content: Any) -> Any:
    if isinstance(content, list) and all(
        isinstance(block, dict) and block.get("type") == "text" for block in content
    ):
        return "\n".join(block.get("text", "") for block in content)
    return content


def read_events(transcript: dict[str, Any], events: list[dict[str, Any]], sample: McpSample) -> None:
    answered = {
        entry["tool_use_id"]
        for entry in sample.log
        if entry.get("gate") == ANSWERED and entry.get("tool_use_id")
    }
    steps: dict[str, int] = {}
    calls: dict[str, dict[str, Any]] = {}
    texts: list[tuple[int, str]] = []
    usage: dict[str, dict[str, Any]] = {}
    for event in events:
        if event.get("parent_tool_use_id") is not None:
            continue
        message = event.get("message") or {}
        content = message.get("content")
        content = content if isinstance(content, list) else []
        if event.get("type") == "assistant":
            step = steps.setdefault(message.get("id") or f"message-{len(steps)}", len(steps))
            usage[message.get("id") or str(step)] = message.get("usage") or {}
            for block in content:
                if block.get("type") == "text" and block.get("text"):
                    texts.append((step, block["text"]))
                elif block.get("type") == "tool_use":
                    tool, server = split_tool(
                        block.get("name", ""), sample.servers, MCP_PREFIX, MCP_SEPARATOR
                    )
                    call = {
                        "step": step,
                        "tool": tool,
                        "server": server,
                        "args": block.get("input") or {},
                        "result": None,
                        "error": False,
                    }
                    calls[block.get("id")] = call
                    transcript["calls"].append(call)
                    command = call["args"].get("command") if isinstance(call["args"], dict) else None
                    if server is None and isinstance(command, str):
                        transcript["shell"].append(command)
        elif event.get("type") == "user":
            for block in content:
                if isinstance(block, dict) and block.get("type") == "tool_result":
                    call = calls.get(block.get("tool_use_id"))
                    if call is not None:
                        call["result"] = shown(block.get("content"))
                        call["error"] = (
                            bool(block.get("is_error")) and block.get("tool_use_id") not in answered
                        )
    result = next((event for event in events if event.get("type") == "result"), None)
    last = max((step for step, _ in texts), default=None)
    transcript["steps"] = len(steps)
    transcript["text"] = "\n\n".join(text for _, text in texts)
    transcript["final_text"] = "\n\n".join(text for step, text in texts if step == last)
    spent = [result.get("usage") or {}] if result else list(usage.values())
    transcript["usage"] = {
        "input_tokens": sum(part.get("input_tokens") or 0 for part in spent),
        "output_tokens": sum(part.get("output_tokens") or 0 for part in spent),
        "cache_read": sum(part.get("cache_read_input_tokens") or 0 for part in spent),
        "cache_write": sum(part.get("cache_creation_input_tokens") or 0 for part in spent),
        "cost_usd": result.get("total_cost_usd") if result else None,
    }


def isolation_problem(init: dict[str, Any], sample: McpSample) -> str | None:
    servers = {server.get("name"): server.get("status") for server in init.get("mcp_servers") or []}
    for name in sample.servers:
        if servers.get(name) != "connected":
            return f"MCP server {name} is {servers.get(name) or 'missing'}"
    if strangers := sorted(set(servers) - set(sample.servers)):
        return f"MCP servers outside the eval reached the session: {strangers}"
    if plugins := [p.get("name") for p in init.get("plugins") or [] if p.get("path") != BUILTIN_PLUGIN]:
        return f"plugins reached the session: {plugins}"
    return None


def gate_gaps(events: list[dict[str, Any]], session: Session) -> list[str]:
    used = {
        block.get("id"): block.get("name")
        for event in events
        if event.get("type") == "assistant"
        for block in (event.get("message") or {}).get("content") or []
        if isinstance(block, dict) and block.get("type") == "tool_use"
    }
    gaps = list(session.gate.undecided)
    for event in events:
        if event.get("type") != "user":
            continue
        for block in (event.get("message") or {}).get("content") or []:
            if not isinstance(block, dict) or block.get("type") != "tool_result":
                continue
            tool_use_id = block.get("tool_use_id")
            text = as_text(shown(block.get("content")))
            ran_unseen = not block.get("is_error") and tool_use_id not in session.gate.decided
            if ran_unseen or SHELL_GATE_REFUSAL in text or GATE_SILENT in text:
                gaps.append(str(used.get(tool_use_id)))
    return sorted(set(gaps))


def classify(
    transcript: dict[str, Any],
    events: list[dict[str, Any]],
    session: Session,
    exit_code: int | None,
    timed_out: bool,
    timeout_s: int,
    stderr: str,
) -> None:
    init = next((e for e in events if e.get("type") == "system" and e.get("subtype") == "init"), None)
    result = next((event for event in events if event.get("type") == "result"), None)
    refused = (
        any(
            (event.get("message") or {}).get("stop_reason") == "refusal"
            for event in events
            if event.get("type") == "assistant"
        )
        or (result or {}).get("stop_reason") == "refusal"
    )
    error = None
    if timed_out:
        transcript["ended"] = "timeout"
        error = {"kind": "timeout", "detail": f"no result within {timeout_s}s"}
    elif result is None:
        error = {
            "kind": "harness",
            "detail": f"claude exited with {exit_code} and no result: {stderr[-600:]}",
        }
    elif refused:
        error = {"kind": "refusal", "detail": str(result.get("result"))[:600]}
    elif result.get("subtype") == "error_max_turns":
        transcript["ended"] = "max_steps"
    elif result.get("subtype") == "success" and not result.get("is_error"):
        transcript["ended"] = "completed"
        if isinstance(result.get("result"), str) and result["result"]:
            transcript["final_text"] = result["result"]
    else:
        detail = result.get("result") or result.get("errors") or result.get("subtype")
        error = {"kind": "harness", "detail": as_text(detail)[:600]}
    problem = isolation_problem(init, session.sample) if init is not None else None
    if problem is not None:
        error = {"kind": "harness", "detail": problem}
    elif gaps := gate_gaps(events, session):
        error = {"kind": "harness", "detail": f"the gate did not decide these calls: {gaps}"}
    elif error is None and session.gate.mock_errors:
        error = {"kind": "mock", "detail": "; ".join(session.gate.mock_errors)[:600]}
    if error is not None and transcript["ended"] == "completed":
        transcript["ended"] = "error"
    transcript["error"] = error
