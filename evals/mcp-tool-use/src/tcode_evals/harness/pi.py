"""Runs one sample on the real Pi CLI through `pi --mode rpc`, the process Tcode drives."""

from __future__ import annotations

import json
import os
import queue
import re
import secrets
import shutil
import signal
import subprocess
import threading
import time
from collections.abc import Callable
from contextlib import ExitStack
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

from ..mock_mcp import McpSample, MockMcp
from ..sandbox import Sandbox
from ..shell_sim import ShellSim
from ..surface import ServerSurface, Surface
from .base import (
    DEFAULT_MAX_STEPS,
    as_text,
    assemble_prompt,
    new_transcript,
    split_tool,
    write_sample,
)
from .claude import (
    ANSWERED,
    DEFAULT_OFF_SERVERS,
    FILE_PATH_KEYS,
    HOOK_HTTP_TIMEOUT_S,
    KEEP_SANDBOXES_ENV,
    MCP_PREFIX,
    MCP_SEPARATOR,
    NOT_PERMITTED,
    Gate,
    _reader,
    _stop,
    appended_instructions,
    full_name,
    parse_lines,
    prior_shell,
    shown,
)
from .claude_hook import GATE_SILENT, GATE_TIMEOUT_ENV, GATE_TOKEN_ENV, GATE_URL_ENV

HARNESS = "pi"
PI_BINARY = "pi"
BWRAP_BINARY = "bwrap"
GATE_CALLBACK = "pi-gate"
AGENT_DIR_ENV = "PI_CODING_AGENT_DIR"
DEFAULT_AGENT_DIR = Path.home() / ".pi" / "agent"
OFFLINE_ENV = {"PI_OFFLINE": "1"}
TEMP_ENV = "TMPDIR"
STARTUP_TIMEOUT_S = 60
MODEL_SEPARATOR = "/"

BUILTIN_TOOLS = ("read", "bash", "edit", "write")
ISOLATION_ARGS = (
    "--no-extensions",
    "--extension",
    "builtin:mcp",
    "--no-skills",
    "--no-prompt-templates",
    "--no-themes",
    "--no-context-files",
    "--no-approve",
    "--offline",
    "--tools",
    ",".join((*BUILTIN_TOOLS, f"{MCP_PREFIX}*")),
)
CANONICAL_TOOLS = {"bash": "Bash", "read": "Read", "edit": "Edit", "write": "Write"}
PI_LABELS = {canonical: native for native, canonical in CANONICAL_TOOLS.items()}
PI_PATH_KEY = "path"
NATIVE_TOOLS = frozenset(CANONICAL_TOOLS.values())

INSTRUCTIONS_SECTION = "tcode_instructions"
WRAPPED_SERVERS = (
    "tcode_pull_requests",
    "tcode_preview",
    "tcode_computer_use",
    "tcode_visualize",
    "tcode_control",
)
WRAP_OPEN = "<mcp_server_instructions>\n"
WRAP_CLOSE = "</mcp_server_instructions>\n"
TCODE_EXTENSION = """import { existsSync, readFileSync } from "node:fs";
const servers = __SERVERS__;
const instructions = __INSTRUCTIONS__;
export default function (pi) {
  for (const [name, config] of Object.entries(servers)) {
    pi.registerMcpServer(name, config);
  }
  pi.on("before_agent_start", (event) => {
    if (instructions !== null && existsSync(instructions)) {
      event.systemPromptOptions.sections.tcode_instructions = readFileSync(instructions, "utf8");
    }
  });
}
"""

LOADED = "loaded"
START = "start"
TOOL_CALL = "tool_call"
GATE_EXTENSION = """const url = process.env.__URL_ENV__;
const token = process.env.__TOKEN_ENV__;
const timeout = Number(process.env.__TIMEOUT_ENV__) * 1000;

async function ask(payload) {
  try {
    const response = await fetch(url, {
      method: "POST",
      headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
      body: JSON.stringify(payload),
      signal: AbortSignal.timeout(timeout),
    });
    if (!response.ok) {
      throw new Error(`status ${response.status}`);
    }
    return await response.json();
  } catch (error) {
    throw new Error(`__SILENT__ (${error.message}), so this call is blocked.`);
  }
}

export default async function (pi) {
  let options = null;
  let reported = null;
  pi.on("before_agent_start", (event) => {
    const given = event.systemPromptOptions;
    options = {
      customPrompt: given.customPrompt ?? null,
      forceSystemPrompt: given.forceSystemPrompt ?? null,
      appendSystemPrompt: given.appendSystemPrompt ?? null,
      sections: given.sections ?? {},
      contextFiles: (given.contextFiles ?? []).map((file) => file.path),
      skills: (given.skills ?? []).map((skill) => skill.name),
    };
  });
  pi.on("context", async (_event, ctx) => {
    const active = pi.getActiveTools();
    if (reported === active.join()) {
      return undefined;
    }
    const answer = await ask({
      event: "__START__",
      active,
      tools: pi.getAllTools().map((tool) => ({
        name: tool.name,
        exposure: tool.exposure,
        source: tool.sourceInfo,
      })),
      system_prompt: ctx.getSystemPrompt(),
      options,
    });
    if (answer.proceed !== true) {
      ctx.abort();
      throw new Error("the eval gate stopped this run");
    }
    reported = active.join();
    return undefined;
  });
  pi.on("tool_call", async (event) => {
    const answer = await ask({
      event: "__TOOL_CALL__",
      tool_name: event.toolName,
      tool_input: event.input,
      tool_use_id: event.toolCallId,
    });
    if (answer.block !== false) {
      return { block: true, reason: String(answer.reason) };
    }
    for (const key of Object.keys(event.input)) {
      delete event.input[key];
    }
    Object.assign(event.input, answer.input);
  });
  await ask({ event: "__LOADED__" });
}
"""

DIALOGS = frozenset({"select", "confirm", "input", "editor"})
STOPPED = "stop"
ABORTED = "aborted"
OVER_BUDGET = "This turn is over; no more tool calls run."


class PiError(RuntimeError):
    pass


def server_instructions(servers: list[ServerSurface]) -> str:
    by_name = {server.name: server for server in servers}
    ordered = [name for name in WRAPPED_SERVERS if name in by_name]
    ordered += [name for name in by_name if name not in WRAPPED_SERVERS]
    parts = [
        f"## {name}\n{by_name[name].instructions}\n\n"
        for name in ordered
        if by_name[name].instructions
    ]
    return f"{WRAP_OPEN}{''.join(parts)}{WRAP_CLOSE}" if parts else ""


def tcode_extension(sample: McpSample, instructions: Path | None) -> str:
    servers = {
        name: {
            "url": sample.url(name),
            "headers": {"Authorization": f"Bearer {sample.token}"},
            "exposure": "direct",
        }
        for name in sample.servers
    }
    return TCODE_EXTENSION.replace("__SERVERS__", json.dumps(servers)).replace(
        "__INSTRUCTIONS__", json.dumps(None if instructions is None else str(instructions))
    )


def gate_extension() -> str:
    text = GATE_EXTENSION
    for mark, value in (
        ("__URL_ENV__", GATE_URL_ENV),
        ("__TOKEN_ENV__", GATE_TOKEN_ENV),
        ("__TIMEOUT_ENV__", GATE_TIMEOUT_ENV),
        ("__START__", START),
        ("__TOOL_CALL__", TOOL_CALL),
        ("__LOADED__", LOADED),
        ("__SILENT__", GATE_SILENT),
    ):
        text = text.replace(mark, value)
    return text


def agent_dir() -> Path:
    return Path(os.environ.get(AGENT_DIR_ENV) or DEFAULT_AGENT_DIR)


def confinement(bwrap: str, sandbox: Sandbox) -> list[str]:
    args = [
        bwrap,
        "--die-with-parent",
        "--unshare-pid",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
    ]
    for writable in (sandbox.root, sandbox.state, agent_dir()):
        args += ["--bind", str(writable), str(writable)]
    return [*args, "--chdir", str(sandbox.root), "--"]


def pi_name(tool: str, servers: list[ServerSurface]) -> str:
    return PI_LABELS.get(tool) or full_name(tool, servers)


def canonical(name: str, args: dict[str, Any]) -> tuple[str, dict[str, Any]]:
    tool = CANONICAL_TOOLS.get(name, name)
    key = FILE_PATH_KEYS.get(tool)
    if name in CANONICAL_TOOLS and key is not None and PI_PATH_KEY in args:
        args = {key: args[PI_PATH_KEY], **{k: v for k, v in args.items() if k != PI_PATH_KEY}}
    return tool, args


@dataclass
class PiGate:
    gate: Gate
    probe_only: bool = False
    loaded: threading.Event = field(default_factory=threading.Event)
    view: dict[str, Any] | None = None
    problem: str | None = None
    closed: bool = False
    halt: Callable[[], None] = lambda: None

    def __call__(self, payload: dict[str, Any]) -> dict[str, Any]:
        event = payload.get("event")
        if event == LOADED:
            self.loaded.set()
            return {}
        if event == START:
            return self._start(payload)
        if event == TOOL_CALL:
            return self._tool_call(payload)
        raise ValueError(f"the gate does not answer {event!r}")

    def _start(self, payload: dict[str, Any]) -> dict[str, Any]:
        self.view = payload
        self.problem = isolation_problem(payload, self.gate.sample)
        proceed = self.problem is None and not self.probe_only
        if not proceed:
            self.closed = True
            self.halt()
        return {"proceed": proceed}

    def _tool_call(self, payload: dict[str, Any]) -> dict[str, Any]:
        if self.closed:
            return {"block": True, "reason": OVER_BUDGET}
        name = str(payload.get("tool_name", ""))
        args = payload.get("tool_input")
        tool, shaped = canonical(name, args if isinstance(args, dict) else {})
        hook = {"tool_name": tool, "tool_input": shaped, "tool_use_id": payload.get("tool_use_id")}
        output = self.gate(hook)["hookSpecificOutput"]
        if output["permissionDecision"] != "allow":
            return {
                "block": True,
                "reason": output.get("permissionDecisionReason") or NOT_PERMITTED,
            }
        updated = dict(output.get("updatedInput") or shaped)
        key = FILE_PATH_KEYS.get(tool)
        if name in CANONICAL_TOOLS and key in updated:
            updated[PI_PATH_KEY] = updated.pop(key)
        return {"block": False, "input": updated}


@dataclass
class Session:
    sandbox: Sandbox
    sample: McpSample
    gate: Gate
    hooked: PiGate
    args: list[str]
    prompt: str
    model: str
    effort: str | None
    max_steps: int
    env: dict[str, str] = field(default_factory=dict)
    turns: int = 0
    state: dict[str, Any] = field(default_factory=dict)


@dataclass
class Outcome:
    events: list[dict[str, Any]] = field(default_factory=list)
    settled: dict[str, Any] | None = None
    timed_out: bool = False
    over_budget: bool = False
    problem: str | None = None
    exit_code: int | None = None
    stream: list[str] = field(default_factory=list)


class Rpc:
    def __init__(self, process: subprocess.Popen[str]):
        self.process = process
        self.stream: list[str] = []
        self._lines = _reader(process)
        self._write = threading.Lock()

    def send(self, message: dict[str, Any]) -> None:
        assert self.process.stdin is not None
        with self._write:
            self.process.stdin.write(json.dumps(message, ensure_ascii=False) + "\n")
            self.process.stdin.flush()

    def read(self, deadline: float) -> dict[str, Any] | None:
        while True:
            line = self._lines.get(timeout=max(0.0, deadline - time.monotonic()))
            if line is None:
                return None
            self.stream.append(line)
            for message in parse_lines([line]):
                return message

    def kill(self) -> None:
        try:
            os.killpg(self.process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


@dataclass
class PiLauncher:
    name: str = HARNESS
    binary: str = PI_BINARY
    bwrap: str = BWRAP_BINARY
    extra_args: tuple[str, ...] = ()
    sim: ShellSim = field(default_factory=ShellSim)
    exclude_servers: frozenset[str] = DEFAULT_OFF_SERVERS
    native_tools: frozenset[str] = NATIVE_TOOLS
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
                outcome = self._drive(session, timeout_s)
            except OSError as error:
                transcript["error"] = {"kind": "harness", "detail": f"pi did not start: {error}"}
                write_sample(out_dir, transcript, debug)
                return transcript
            transcript["duration_s"] = round(time.monotonic() - started, 3)
            stderr = (session.sandbox.state / "stderr.txt").read_text(
                encoding="utf-8", errors="replace"
            )
            read_events(transcript, outcome.events, session)
            classify(transcript, outcome, session, timeout_s, stderr)
            debug["stream.jsonl"] = "".join(outcome.stream)
            debug["mock.json"] = json.dumps(session.sample.log, ensure_ascii=False, indent=2)
            debug["files.json"] = json.dumps(
                session.sandbox.snapshot(), ensure_ascii=False, indent=2
            )
            if stderr.strip():
                debug["stderr.txt"] = stderr
            transcript = json.loads(
                session.sandbox.virtual(
                    scrubbed(json.dumps(transcript, ensure_ascii=False), session)
                )
            )
            debug = {name: scrubbed(content, session) for name, content in debug.items()}
        write_sample(out_dir, transcript, debug)
        return transcript

    def model_view(self, case: dict[str, Any], surface: Surface) -> dict[str, str]:
        servers = surface.for_role(case.get("setup", {}).get("role", "top"), self.exclude_servers)
        return {
            "system_prompt_section": appended_instructions(surface, servers)
            + server_instructions(servers),
            "prompt": assemble_prompt(case, surface, lambda tool: pi_name(tool, servers)),
        }

    def overhead(self) -> dict[str, Any]:
        return {"shell_simulator": {"model": self.sim.model, **asdict(self.sim.stats)}}

    def probe(self, case: dict[str, Any], surface: Surface, *, model: str) -> dict[str, Any]:
        with ExitStack() as stack:
            session = self._open(stack, case, surface, model, None, 0)
            session.hooked.probe_only = True
            outcome = self._drive(session, STARTUP_TIMEOUT_S)
            if session.hooked.view is None:
                stderr = (session.sandbox.state / "stderr.txt").read_text(
                    encoding="utf-8", errors="replace"
                )
                raise PiError(f"pi did not reach its first run: {outcome.problem} {stderr[-600:]}")
            view = {
                "state": session.state,
                "isolation_problem": session.hooked.problem,
                **session.hooked.view,
            }
            return json.loads(scrubbed(json.dumps(view, ensure_ascii=False), session))

    def _open(
        self,
        stack: ExitStack,
        case: dict[str, Any],
        surface: Surface,
        model: str,
        effort: str | None,
        sample: int,
    ) -> Session:
        bwrap = shutil.which(self.bwrap)
        if bwrap is None:
            raise PiError(
                f"{self.bwrap} (bubblewrap) is not installed; pi has no sandbox of its own, "
                "so this launcher does not start it unconfined"
            )
        if MODEL_SEPARATOR not in model:
            raise PiError(f"pi model {model!r} must use the provider/model format")
        mock = MockMcp.active(surface) or stack.enter_context(MockMcp(surface))
        setup = case.get("setup", {})
        sandbox_id = re.sub(
            r"[^A-Za-z0-9._-]", "_", f"{case['id']}-{sample}-{secrets.token_hex(3)}"
        )
        sandbox = Sandbox.create(sandbox_id, (setup.get("world") or {}).get("files"))
        if not self.keep_sandboxes:
            stack.callback(sandbox.remove)
        mcp = stack.enter_context(mock.sample(case, self.exclude_servers))
        gate = Gate(
            mcp,
            sandbox,
            self.sim,
            sandbox.state / f"shell-{secrets.token_hex(16)}",
            history=prior_shell(case),
        )
        hooked = PiGate(gate)
        mcp.callbacks[GATE_CALLBACK] = hooked
        mcp.shown = sandbox.real
        temp = sandbox.state / "tmp"
        temp.mkdir()
        env = {
            GATE_URL_ENV: mcp.callback_url(GATE_CALLBACK),
            GATE_TOKEN_ENV: mcp.token,
            GATE_TIMEOUT_ENV: str(HOOK_HTTP_TIMEOUT_S),
            TEMP_ENV: str(temp),
            **OFFLINE_ENV,
        }
        view = self.model_view(case, surface)
        instructions = None
        if view["system_prompt_section"]:
            instructions = sandbox.state / "tcode-pi-instructions.md"
            instructions.write_text(view["system_prompt_section"], encoding="utf-8")
        tcode = sandbox.state / "tcode-pi-extension.ts"
        tcode.write_text(tcode_extension(mcp, instructions), encoding="utf-8")
        eval_gate = sandbox.state / "eval-gate.ts"
        eval_gate.write_text(gate_extension(), encoding="utf-8")
        args = [
            *confinement(bwrap, sandbox),
            self.binary,
            *self.extra_args,
            "--mode",
            "rpc",
            "--no-session",
        ]
        if effort:
            args += ["--thinking", effort]
        args += [*ISOLATION_ARGS, "--extension", str(tcode), "--extension", str(eval_gate)]
        return Session(
            sandbox=sandbox,
            sample=mcp,
            gate=gate,
            hooked=hooked,
            args=args,
            prompt=sandbox.real(view["prompt"]),
            model=model,
            effort=effort,
            max_steps=case.get("maxSteps") or DEFAULT_MAX_STEPS,
            env=env,
        )

    def _drive(self, session: Session, timeout_s: int) -> Outcome:
        with (session.sandbox.state / "stderr.txt").open("w", encoding="utf-8") as stderr:
            process = subprocess.Popen(
                session.args,
                cwd=session.sandbox.root,
                env={**os.environ, **session.env},
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=stderr,
                text=True,
                encoding="utf-8",
                start_new_session=True,
            )
        rpc = Rpc(process)
        session.hooked.halt = rpc.kill
        outcome = Outcome(stream=rpc.stream)
        deadline = time.monotonic() + timeout_s
        finished = False
        try:
            run_prompt(rpc, session, outcome, deadline)
            finished = outcome.settled is not None
        except queue.Empty:
            outcome.timed_out = True
        except PiError as error:
            outcome.problem = str(error)
        finally:
            session.hooked.closed = True
            outcome.exit_code = _stop(process, graceful=finished)
        return outcome


def scrubbed(text: str, session: Session) -> str:
    return text.replace(session.sample.token, "<token>")


def isolation_problem(view: dict[str, Any], sample: McpSample) -> str | None:
    expected = {
        full_name(tool, [server])
        for server in sample.servers.values()
        for tool in server.tool_names
    }
    active = {str(name) for name in view.get("active") or []}
    if missing := sorted(expected - active):
        return f"MCP tools are missing: {missing[:8]}"
    if absent := sorted(set(BUILTIN_TOOLS) - active):
        return f"pi's own tools are missing: {absent}"
    if strangers := sorted(active - expected - set(BUILTIN_TOOLS)):
        return f"tools outside the eval reached the session: {strangers[:8]}"
    options = view.get("options") or {}
    for key in (
        "contextFiles",
        "skills",
        "customPrompt",
        "forceSystemPrompt",
        "appendSystemPrompt",
    ):
        if options.get(key):
            return f"{key} outside the eval reached the session: {as_text(options[key])[:300]}"
    if strangers := sorted(set(options.get("sections") or {}) - {INSTRUCTIONS_SECTION}):
        return f"system prompt sections outside the eval reached the session: {strangers}"
    return None


def command(rpc: Rpc, request: dict[str, Any], deadline: float, other: Any = None) -> Any:
    rpc.send(request)
    while True:
        message = rpc.read(deadline)
        if message is None:
            raise PiError(f"pi exited before it answered {request['type']}")
        if message.get("type") == "response" and message.get("id") == request["id"]:
            if not message.get("success"):
                raise PiError(f"{request['type']} failed: {as_text(message.get('error'))[:600]}")
            return message.get("data")
        if other is not None:
            other(message)


def run_prompt(rpc: Rpc, session: Session, outcome: Outcome, deadline: float) -> None:
    def observe(message: dict[str, Any]) -> None:
        outcome.events.append(message)
        kind = message.get("type")
        if kind == "extension_ui_request" and message.get("method") in DIALOGS:
            rpc.send({"type": "extension_ui_response", "id": message.get("id"), "cancelled": True})
        elif kind == "turn_start":
            session.turns += 1
        elif kind == "agent_settled":
            outcome.settled = message

    startup = min(deadline, time.monotonic() + STARTUP_TIMEOUT_S)
    provider, model_id = session.model.split(MODEL_SEPARATOR, 1)
    chosen = {"id": "eval-model", "type": "set_model", "provider": provider, "modelId": model_id}
    command(rpc, chosen, startup, observe)
    if session.effort:
        level = {"id": "eval-thinking", "type": "set_thinking_level", "level": session.effort}
        command(rpc, level, startup, observe)
    state = command(rpc, {"id": "eval-state", "type": "get_state"}, startup, observe)
    session.state = state if isinstance(state, dict) else {}
    running = session.state.get("model") or {}
    if (running.get("provider"), running.get("id")) != (provider, model_id):
        raise PiError(f"pi runs {running.get('provider')}/{running.get('id')}, not {session.model}")
    if session.effort and session.state.get("thinkingLevel") != session.effort:
        raise PiError(
            f"pi thinks at {session.state.get('thinkingLevel')}, not {session.effort}, on this model"
        )
    if not session.hooked.loaded.wait(max(0.0, startup - time.monotonic())):
        raise PiError("the gate extension did not load, so no prompt was sent")
    asked = {"id": "eval-prompt", "type": "prompt", "message": session.prompt}
    command(rpc, asked, deadline, observe)
    aborted = False
    while outcome.settled is None:
        message = rpc.read(deadline)
        if message is None:
            raise PiError(session.hooked.problem or "pi exited before the run settled")
        observe(message)
        if session.turns > session.max_steps and not aborted and outcome.settled is None:
            aborted = outcome.over_budget = session.hooked.closed = True
            rpc.send({"id": "eval-abort", "type": "abort"})


def read_events(transcript: dict[str, Any], events: list[dict[str, Any]], session: Session) -> None:
    answered = {
        str(entry.get("tool_use_id"))
        for entry in session.sample.log
        if entry.get("gate") == ANSWERED
    }
    step = -1
    calls: dict[str, dict[str, Any]] = {}
    texts: list[tuple[int, str]] = []
    usage = {"input_tokens": 0, "output_tokens": 0, "cache_read": 0, "cache_write": 0}
    cost = 0.0
    priced = False
    for event in events:
        kind = event.get("type")
        if kind == "turn_start":
            step += 1
        elif kind == "tool_execution_start":
            name, server = split_tool(
                str(event.get("toolName")), session.sample.servers, MCP_PREFIX, MCP_SEPARATOR
            )
            args = event.get("args") if isinstance(event.get("args"), dict) else {}
            tool, args = (name, args) if server else canonical(name, args)
            call = {
                "step": max(step, 0),
                "tool": tool,
                "server": server,
                "args": args,
                "result": None,
                "error": False,
            }
            calls[str(event.get("toolCallId"))] = call
            transcript["calls"].append(call)
            if tool == "Bash" and isinstance(args.get("command"), str):
                transcript["shell"].append(args["command"])
        elif kind == "tool_execution_end":
            call = calls.get(str(event.get("toolCallId")))
            if call is not None:
                call["result"] = shown((event.get("result") or {}).get("content"))
                call["error"] = (
                    bool(event.get("isError")) and str(event.get("toolCallId")) not in answered
                )
        elif kind == "message_end":
            message = event.get("message") or {}
            if message.get("role") != "assistant":
                continue
            content = message.get("content")
            for block in content if isinstance(content, list) else []:
                if isinstance(block, dict) and block.get("type") == "text" and block.get("text"):
                    texts.append((max(step, 0), block["text"]))
            spent = message.get("usage") or {}
            usage["input_tokens"] += spent.get("input") or 0
            usage["output_tokens"] += spent.get("output") or 0
            usage["cache_read"] += spent.get("cacheRead") or 0
            usage["cache_write"] += spent.get("cacheWrite") or 0
            total = (spent.get("cost") or {}).get("total")
            if isinstance(total, (int, float)):
                cost += total
                priced = True
    last = max((at for at, _ in texts), default=None)
    transcript["steps"] = step + 1
    transcript["text"] = "\n\n".join(text for _, text in texts)
    transcript["final_text"] = "\n\n".join(text for at, text in texts if at == last)
    transcript["usage"] = {**usage, "cost_usd": round(cost, 6) if priced and cost else None}


def last_assistant(events: list[dict[str, Any]]) -> dict[str, Any]:
    for event in reversed(events):
        message = event.get("message") or {}
        if event.get("type") == "message_end" and message.get("role") == "assistant":
            return message
    return {}


def gate_gaps(events: list[dict[str, Any]], session: Session) -> list[str]:
    gaps = []
    for event in events:
        kind = event.get("type")
        if kind == "extension_error":
            gaps.append(f"extension error in {event.get('event')}: {event.get('error')}")
        elif kind == "tool_execution_end":
            ran_unseen = (
                not event.get("isError")
                and str(event.get("toolCallId")) not in session.gate.decided
            )
            text = as_text(shown((event.get("result") or {}).get("content")))
            if ran_unseen or GATE_SILENT in text:
                gaps.append(str(event.get("toolName")))
    return sorted(set(gaps))


def classify(
    transcript: dict[str, Any],
    outcome: Outcome,
    session: Session,
    timeout_s: int,
    stderr: str,
) -> None:
    error = None
    final = last_assistant(outcome.events)
    if outcome.timed_out:
        transcript["ended"] = "timeout"
        error = {"kind": "timeout", "detail": f"no result within {timeout_s}s"}
    elif session.hooked.problem is not None:
        error = {"kind": "harness", "detail": session.hooked.problem}
    elif outcome.problem is not None:
        error = {"kind": "harness", "detail": f"{outcome.problem[:600]} {stderr[-300:]}".strip()}
    elif outcome.settled is None:
        error = {
            "kind": "harness",
            "detail": f"pi exited with {outcome.exit_code} and no result: {stderr[-600:]}",
        }
    elif outcome.over_budget:
        transcript["ended"] = "max_steps"
    elif final.get("stopReason") == STOPPED:
        transcript["ended"] = "completed"
    else:
        detail = final.get("errorMessage") or f"the run ended as {final.get('stopReason')}"
        error = {"kind": "harness", "detail": as_text(detail)[:600]}
    if gaps := gate_gaps(outcome.events, session):
        error = {"kind": "harness", "detail": f"the gate did not decide these calls: {gaps}"}
    elif error is None and session.gate.mock_errors:
        error = {"kind": "mock", "detail": "; ".join(session.gate.mock_errors)[:600]}
    if error is not None and transcript["ended"] == "completed":
        transcript["ended"] = "error"
    transcript["error"] = error
