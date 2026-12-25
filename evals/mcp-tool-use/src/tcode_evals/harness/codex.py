"""Runs one sample on the real Codex CLI through `codex app-server`, the process Tcode drives."""

from __future__ import annotations

import json
import os
import queue
import re
import secrets
import shlex
import subprocess
import sys
import threading
import time
from contextlib import ExitStack
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

from ..mock_mcp import McpSample, MockMcp
from ..sandbox import Sandbox
from ..shell_sim import ShellSim
from ..surface import ServerSurface, Surface
from .base import DEFAULT_MAX_STEPS, as_text, assemble_prompt, new_transcript, write_sample
from .claude import (
    ALLOWED,
    DEFAULT_OFF_SERVERS,
    DENIED,
    HOOK_BLOCKS,
    HOOK_HTTP_TIMEOUT_S,
    HOOK_SCRIPT,
    HOOK_TIMEOUT_S,
    KEEP_SANDBOXES_ENV,
    NOT_PERMITTED,
    OUTSIDE,
    Gate,
    _reader,
    _stop,
    appended_instructions,
    full_name,
    parse_lines,
    prior_shell,
    shown,
)
from .claude_hook import GATE_TIMEOUT_ENV, GATE_TOKEN_ENV, GATE_URL_ENV

HARNESS = "codex"
CODEX_BINARY = "codex"
GATE_CALLBACK = "codex-pre-tool-use"
CLIENT_INFO = {"name": "tcode", "title": "Tcode", "version": "0.0.0"}
PREVIEW_SERVER = "tcode_preview"
PREVIEW_INSTRUCTIONS = "codex_preview_developer_instructions"
CONTEXT_SOURCE = "tcode"
APPROVAL_POLICY = "on-request"
APPROVALS_REVIEWER = "user"
SANDBOX_MODE = "read-only"
SANDBOX_POLICY = {"type": "readOnly", "networkAccess": False}
SANDBOX_TYPE = "readOnly"
OFF_FEATURES = ("apps", "plugins", "image_generation")
ISOLATION_CONFIG = ("project_doc_max_bytes=0", 'web_search="disabled"')
LOGIN_ENV = frozenset({"CODEX_HOME", "CODEX_SQLITE_HOME", "CODEX_CA_CERTIFICATE"})
ISOLATION_ENV = {"GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
SESSION_HOOK_SOURCE = "sessionFlags"
PRE_TOOL_USE = "preToolUse"
SYSTEM_SKILLS = "system"
FALLBACK_EFFORT = "medium"
STARTUP_TIMEOUT_S = 60
MCP_READY = "ready"
MCP_FAILED = frozenset({"failed", "cancelled"})
REFUSALS = frozenset({"cyberPolicy", "bioPolicy", "misalignmentPolicyViolation"})
NEXT_RESPONSE = frozenset({"item/started", "hook/started"})
UNGATED_ITEMS = {"webSearch": "web_search", "imageGeneration": "image_generation"}
SHELL_WRAPPERS = frozenset({"bash", "zsh", "sh"})

SHELL_TOOLS = frozenset({"Bash", "exec_command", "shell", "local_shell"})
PATCH_TOOLS = frozenset({"apply_patch", "Edit", "Write"})
PATCH_PATH = re.compile(
    r"^\*\*\* (?:Add File|Update File|Delete File|Move to): (.+?)\s*$", re.MULTILINE
)
PASSED_TOOLS = frozenset({"wait"})
CANONICAL_TOOLS = {
    "collaborationspawn_agent": "Agent",
    "spawn_agent": "Agent",
    "update_plan": "TodoWrite",
    "request_user_input": "AskUserQuestion",
    "request_user_input_async": "AskUserQuestion",
    "web_search": "WebSearch",
}
HOOK_RUN = re.compile(r"^pre-tool-use:.*:([^:]+)$")
COLLAB_TOOLS = {
    "spawnAgent": "Agent",
    "sendInput": "send_input",
    "resumeAgent": "resume_agent",
    "wait": "wait_agent",
    "closeAgent": "close_agent",
    "sendMessage": "send_message",
    "followupTask": "followup_task",
    "interruptAgent": "interrupt_agent",
    "listAgents": "list_agents",
}
PRIOR_LABELS = {"Bash": "exec_command", "Edit": "apply_patch", "Write": "apply_patch"}
NATIVE_TOOLS = frozenset(
    {"Bash", "Edit", "Write", "view_image", "sleep", "image_generation", "request_user_input"}
    | PASSED_TOOLS
    | set(CANONICAL_TOOLS.values())
    | set(COLLAB_TOOLS.values())
)


class CodexError(RuntimeError):
    pass


def toml_string(text: str) -> str:
    return json.dumps(text, ensure_ascii=False)


def hook_command() -> str:
    return f"{shlex.join([sys.executable, '-I', str(HOOK_SCRIPT)])} || exit {HOOK_BLOCKS}"


def hook_config() -> str:
    hook = f'{{type="command",command={toml_string(hook_command())},timeout={HOOK_TIMEOUT_S}}}'
    return f"hooks.PreToolUse=[{{hooks=[{hook}]}}]"


def unwrapped(command: str) -> str:
    try:
        argv = shlex.split(command)
    except ValueError:
        return command
    if len(argv) == 3 and argv[1] == "-lc" and Path(argv[0]).name in SHELL_WRAPPERS:
        return argv[2]
    return command


@dataclass(frozen=True)
class Trust:
    hook_key: str
    hook_hash: str
    user_skills: tuple[str, ...]

    def args(self) -> list[str]:
        state = f"{{{toml_string(self.hook_key)}={{trusted_hash={toml_string(self.hook_hash)}}}}}"
        args = ["-c", f"hooks.state={state}"]
        if self.user_skills:
            off = ",".join(
                f"{{path={toml_string(path)},enabled=false}}" for path in self.user_skills
            )
            args += ["-c", f"skills.config=[{off}]"]
        return args


def isolation_args() -> list[str]:
    args: list[str] = []
    for feature in OFF_FEATURES:
        args += ["--disable", feature]
    for override in ISOLATION_CONFIG:
        args += ["-c", override]
    return args


def codex_env(extra: dict[str, str] | None = None) -> dict[str, str]:
    env = {
        name: value
        for name, value in os.environ.items()
        if not name.startswith("CODEX") or name in LOGIN_ENV
    }
    env.update(ISOLATION_ENV)
    env.update(extra or {})
    return env


def mcp_args(sample: McpSample) -> list[str]:
    args: list[str] = []
    for name in sample.servers:
        header = f"http_headers={{Authorization={toml_string(f'Bearer {sample.token}')}}}"
        args += ["-c", f"mcp_servers.{name}={{url={toml_string(sample.url(name))},{header}}}"]
    return args


class AppServer:
    def __init__(self, process: subprocess.Popen[str]):
        self.process = process
        self.stream: list[str] = []
        self._lines = _reader(process)
        self._next_id = 0
        self._write = threading.Lock()

    def send(self, message: dict[str, Any]) -> None:
        assert self.process.stdin is not None
        with self._write:
            self.process.stdin.write(json.dumps(message, ensure_ascii=False) + "\n")
            self.process.stdin.flush()

    def request(self, method: str, params: dict[str, Any]) -> int:
        self._next_id += 1
        self.send({"id": self._next_id, "method": method, "params": params})
        return self._next_id

    def read(self, deadline: float) -> dict[str, Any] | None:
        while True:
            line = self._lines.get(timeout=max(0.0, deadline - time.monotonic()))
            if line is None:
                return None
            self.stream.append(line)
            for message in parse_lines([line]):
                return message


@dataclass
class CodexGate:
    gate: Gate
    step: Any
    steps: dict[str, int] = field(default_factory=dict)

    def __call__(self, hook: dict[str, Any]) -> dict[str, Any]:
        name = str(hook.get("tool_name", ""))
        args = hook.get("tool_input")
        args = args if isinstance(args, dict) else {}
        self.steps[str(hook.get("tool_use_id"))] = self.step()
        if name in PATCH_TOOLS:
            return self._decided(hook, "Edit", args, patch_refusal(args, self.gate.sandbox))
        if name in PASSED_TOOLS:
            return self._decided(hook, name, args, None)
        tool = "Bash" if name in SHELL_TOOLS else CANONICAL_TOOLS.get(name, name)
        output = self.gate({**hook, "tool_name": tool, "tool_input": args})["hookSpecificOutput"]
        if output["permissionDecision"] == "allow":
            output.setdefault("updatedInput", args)
        else:
            output["permissionDecision"] = "deny"
            output["permissionDecisionReason"] = (
                output.get("permissionDecisionReason") or NOT_PERMITTED
            )
        return {"hookSpecificOutput": output}

    def _decided(
        self, hook: dict[str, Any], tool: str, args: dict[str, Any], refusal: str | None
    ) -> dict[str, Any]:
        output: dict[str, Any] = {"hookEventName": "PreToolUse"}
        if refusal is None:
            output |= {"permissionDecision": "allow", "updatedInput": args}
        else:
            output |= {"permissionDecision": "deny", "permissionDecisionReason": refusal}
        with self.gate._lock:
            self.gate.decided.add(str(hook.get("tool_use_id")))
            self.gate.sample.record(
                {
                    "gate": DENIED if refusal else ALLOWED,
                    "tool_use_id": hook.get("tool_use_id"),
                    "tool": tool,
                    "server": None,
                    "args": args,
                    "result": refusal,
                    "updated_input": None,
                }
            )
        return {"hookSpecificOutput": output}


def patch_refusal(args: dict[str, Any], sandbox: Sandbox) -> str | None:
    patch = args.get("command")
    paths = PATCH_PATH.findall(patch) if isinstance(patch, str) else []
    if not paths:
        return NOT_PERMITTED
    outside = [path for path in paths if sandbox.resolve(path) is None]
    return OUTSIDE.format(path=outside[0]) if outside else None


@dataclass
class Session:
    sandbox: Sandbox
    sample: McpSample
    gate: Gate
    args: list[str]
    prompt: str
    model: str
    effort: str | None
    max_steps: int
    developer_instructions: str
    additional_context: str
    env: dict[str, str] = field(default_factory=dict)
    steps: int = 0
    hooked: CodexGate | None = None


@dataclass
class Outcome:
    messages: list[dict[str, Any]] = field(default_factory=list)
    turn: dict[str, Any] | None = None
    timed_out: bool = False
    over_budget: bool = False
    problem: str | None = None
    exit_code: int | None = None
    stream: list[str] = field(default_factory=list)


@dataclass
class CodexLauncher:
    name: str = HARNESS
    binary: str = CODEX_BINARY
    sim: ShellSim = field(default_factory=ShellSim)
    exclude_servers: frozenset[str] = DEFAULT_OFF_SERVERS
    native_tools: frozenset[str] = NATIVE_TOOLS
    keep_sandboxes: bool = field(default_factory=lambda: bool(os.environ.get(KEEP_SANDBOXES_ENV)))
    _trust: Trust | None = field(default=None, repr=False)
    _trust_lock: threading.Lock = field(default_factory=threading.Lock, repr=False)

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
                transcript["error"] = {"kind": "harness", "detail": f"codex did not start: {error}"}
                write_sample(out_dir, transcript, debug)
                return transcript
            transcript["duration_s"] = round(time.monotonic() - started, 3)
            stderr = (session.sandbox.state / "stderr.txt").read_text(
                encoding="utf-8", errors="replace"
            )
            read_messages(transcript, outcome.messages, session)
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
        present = {server.name for server in servers}
        return {
            "developer_instructions": surface.injected.get(PREVIEW_INSTRUCTIONS, "")
            if PREVIEW_SERVER in present
            else "",
            "additional_context": appended_instructions(surface, servers),
            "prompt": assemble_prompt(case, surface, lambda tool: codex_name(tool, servers)),
        }

    def overhead(self) -> dict[str, Any]:
        return {"shell_simulator": {"model": self.sim.model, **asdict(self.sim.stats)}}

    def probe(self, case: dict[str, Any], surface: Surface, *, model: str) -> list[dict[str, Any]]:
        with ExitStack() as stack:
            session = self._open(stack, case, surface, model, None, 0)
            args = [
                self.binary,
                "debug",
                "prompt-input",
                *session.args[2:],
                "-c",
                f"model={toml_string(model)}",
            ]
            if session.developer_instructions:
                override = f"developer_instructions={toml_string(session.developer_instructions)}"
                args += ["-c", override]
            done = subprocess.run(
                [*args, session.prompt],
                check=False,
                cwd=session.sandbox.root,
                env=codex_env(session.env),
                capture_output=True,
                text=True,
                timeout=STARTUP_TIMEOUT_S,
            )
            if done.returncode != 0:
                raise CodexError(
                    f"codex debug prompt-input exited with {done.returncode}: {done.stderr[-600:]}"
                )
            return json.loads(scrubbed(done.stdout, session))

    def trust(self) -> Trust:
        with self._trust_lock:
            if self._trust is None:
                self._trust = self._learn_trust()
            return self._trust

    def _learn_trust(self) -> Trust:
        scratch = Sandbox.create(f"codex-trust-{secrets.token_hex(3)}")
        try:
            with (scratch.state / "stderr.txt").open("w", encoding="utf-8") as stderr:
                process = subprocess.Popen(
                    [self.binary, "app-server", "-c", hook_config(), *isolation_args()],
                    cwd=scratch.root,
                    env=codex_env(),
                    stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE,
                    stderr=stderr,
                    text=True,
                    encoding="utf-8",
                    start_new_session=True,
                )
            server = AppServer(process)
            deadline = time.monotonic() + STARTUP_TIMEOUT_S
            try:
                initialize(server, deadline)
                cwds = {"cwds": [str(scratch.root)]}
                hooks = call(server, "hooks/list", cwds, deadline)
                skills = call(server, "skills/list", cwds, deadline)
            except queue.Empty as error:
                raise CodexError("codex app-server did not list its hooks in time") from error
            finally:
                _stop(process, graceful=True)
            ours = [
                hook
                for entry in hooks.get("data") or []
                for hook in entry.get("hooks") or []
                if hook.get("source") == SESSION_HOOK_SOURCE
                and hook.get("eventName") == PRE_TOOL_USE
            ]
            if len(ours) != 1 or ours[0].get("command") != hook_command():
                raise CodexError(f"codex did not register the gate hook: {as_text(hooks)[:400]}")
            return Trust(
                hook_key=ours[0]["key"],
                hook_hash=ours[0]["currentHash"],
                user_skills=tuple(sorted(outside_skills(skills))),
            )
        finally:
            scratch.remove()

    def _open(
        self,
        stack: ExitStack,
        case: dict[str, Any],
        surface: Surface,
        model: str,
        effort: str | None,
        sample: int,
    ) -> Session:
        trust = self.trust()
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
        mcp.shown = sandbox.real
        env = {
            GATE_URL_ENV: mcp.callback_url(GATE_CALLBACK),
            GATE_TOKEN_ENV: mcp.token,
            GATE_TIMEOUT_ENV: str(HOOK_HTTP_TIMEOUT_S),
        }
        args = [
            self.binary,
            "app-server",
            *mcp_args(mcp),
            "-c",
            hook_config(),
            *trust.args(),
            *isolation_args(),
        ]
        view = self.model_view(case, surface)
        session = Session(
            sandbox=sandbox,
            sample=mcp,
            gate=gate,
            args=args,
            prompt=sandbox.real(view["prompt"]),
            model=model,
            effort=effort,
            max_steps=case.get("maxSteps") or DEFAULT_MAX_STEPS,
            developer_instructions=view["developer_instructions"],
            additional_context=view["additional_context"],
            env=env,
        )
        session.hooked = CodexGate(gate, lambda: session.steps)
        mcp.callbacks[GATE_CALLBACK] = session.hooked
        return session

    def _drive(self, session: Session, timeout_s: int) -> Outcome:
        with (session.sandbox.state / "stderr.txt").open("w", encoding="utf-8") as stderr:
            process = subprocess.Popen(
                session.args,
                cwd=session.sandbox.root,
                env=codex_env(session.env),
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=stderr,
                text=True,
                encoding="utf-8",
                start_new_session=True,
            )
        server = AppServer(process)
        outcome = Outcome(stream=server.stream)
        deadline = time.monotonic() + timeout_s
        finished = False
        try:
            run_turn(server, session, outcome, deadline)
            finished = outcome.turn is not None
        except queue.Empty:
            outcome.timed_out = True
        except CodexError as error:
            outcome.problem = str(error)
        finally:
            outcome.exit_code = _stop(process, graceful=finished)
        return outcome


def scrubbed(text: str, session: Session) -> str:
    return text.replace(session.sample.token, "<token>")


def initialize(server: AppServer, deadline: float) -> None:
    call(
        server,
        "initialize",
        {"clientInfo": CLIENT_INFO, "capabilities": {"experimentalApi": True}},
        deadline,
    )
    server.send({"method": "initialized"})


def call(
    server: AppServer,
    method: str,
    params: dict[str, Any],
    deadline: float,
    other: Any = None,
) -> dict[str, Any]:
    request_id = server.request(method, params)
    while True:
        message = server.read(deadline)
        if message is None:
            raise CodexError(f"codex app-server exited before it answered {method}")
        if message.get("id") == request_id and "method" not in message:
            if "error" in message:
                raise CodexError(f"{method} failed: {as_text(message['error'])[:600]}")
            result = message.get("result")
            return result if isinstance(result, dict) else {}
        if other is not None:
            other(message)


def outside_skills(listing: dict[str, Any]) -> set[str]:
    return {
        skill["path"]
        for entry in listing.get("data") or []
        for skill in entry.get("skills") or []
        if skill.get("enabled") and skill.get("scope") != SYSTEM_SKILLS and skill.get("path")
    }


def codex_name(tool: str, servers: list[ServerSurface]) -> str:
    return PRIOR_LABELS.get(tool) or full_name(tool, servers)


def reasoning_effort(models: dict[str, Any], model: str, chosen: str | None) -> str:
    listed = {entry.get("model"): entry for entry in models.get("data") or []}
    entry = listed.get(model)
    if entry is None:
        return chosen or FALLBACK_EFFORT
    supported = {
        option.get("reasoningEffort") for option in entry.get("supportedReasoningEfforts") or []
    }
    return chosen if chosen in supported else entry.get("defaultReasoningEffort") or FALLBACK_EFFORT


def run_turn(server: AppServer, session: Session, outcome: Outcome, deadline: float) -> None:
    ready: dict[str, str] = {}

    def observe(message: dict[str, Any]) -> None:
        outcome.messages.append(message)
        method = message.get("method")
        params = message.get("params") or {}
        if "id" in message and method:
            server.send({"id": message["id"], **answer_request(method, params, session, outcome)})
        elif method == "mcpServer/startupStatus/updated":
            ready[str(params.get("name"))] = str(params.get("status"))
        elif method == "thread/tokenUsage/updated":
            session.steps += 1
        elif method == "turn/completed":
            outcome.turn = params.get("turn") or {}
        elif method in NEXT_RESPONSE and session.steps >= session.max_steps:
            outcome.over_budget = True

    startup = min(deadline, time.monotonic() + STARTUP_TIMEOUT_S)
    initialize(server, startup)
    thread_params: dict[str, Any] = {
        "cwd": str(session.sandbox.root),
        "approvalPolicy": APPROVAL_POLICY,
        "approvalsReviewer": APPROVALS_REVIEWER,
        "sandbox": SANDBOX_MODE,
        "model": session.model,
        "ephemeral": True,
    }
    if session.developer_instructions:
        thread_params["developerInstructions"] = session.developer_instructions
    opened = call(server, "thread/start", thread_params, startup, observe)
    thread_id = (opened.get("thread") or {}).get("id")
    if not thread_id:
        raise CodexError(f"thread/start omitted thread.id: {as_text(opened)[:400]}")
    while not all(ready.get(name) == MCP_READY for name in session.sample.servers):
        failed = sorted(name for name, status in ready.items() if status in MCP_FAILED)
        if failed:
            raise CodexError(f"MCP servers did not start: {failed}")
        message = server.read(startup)
        if message is None:
            raise CodexError("codex app-server exited while its MCP servers started")
        observe(message)
    cwds = {"cwds": [str(session.sandbox.root)]}
    servers = call(server, "mcpServerStatus/list", {"limit": 100}, startup, observe)
    skills = call(server, "skills/list", cwds, startup, observe)
    hooks = call(server, "hooks/list", cwds, startup, observe)
    models = call(server, "model/list", {"limit": 100}, startup, observe)
    problem = isolation_problem(opened, servers, skills, hooks, session)
    if problem is not None:
        raise CodexError(problem)
    turn_params: dict[str, Any] = {
        "threadId": thread_id,
        "input": [{"type": "text", "text": session.prompt, "text_elements": []}],
        "approvalPolicy": APPROVAL_POLICY,
        "approvalsReviewer": APPROVALS_REVIEWER,
        "sandboxPolicy": SANDBOX_POLICY,
        "collaborationMode": {
            "mode": "default",
            "settings": {
                "model": session.model,
                "reasoning_effort": reasoning_effort(models, session.model, session.effort),
                "developer_instructions": None,
            },
        },
    }
    if session.effort:
        turn_params["effort"] = session.effort
    if session.additional_context:
        turn_params["additionalContext"] = {
            CONTEXT_SOURCE: {"kind": "application", "value": session.additional_context}
        }
    turn = call(server, "turn/start", turn_params, deadline, observe)
    turn_id = (turn.get("turn") or {}).get("id")
    interrupted = False
    while outcome.turn is None:
        message = server.read(deadline)
        if message is None:
            raise CodexError("codex app-server exited before the turn completed")
        observe(message)
        if outcome.over_budget and not interrupted and outcome.turn is None:
            interrupted = True
            server.request("turn/interrupt", {"threadId": thread_id, "turnId": turn_id})


def isolation_problem(
    opened: dict[str, Any],
    servers: dict[str, Any],
    skills: dict[str, Any],
    hooks: dict[str, Any],
    session: Session,
) -> str | None:
    sandbox = opened.get("sandbox") or {}
    if sandbox.get("type") != SANDBOX_TYPE or sandbox.get("networkAccess"):
        return f"codex did not start read-only: {as_text(sandbox)}"
    if opened.get("instructionSources"):
        return f"instruction files reached the session: {opened['instructionSources']}"
    names = {str(server.get("name")) for server in servers.get("data") or []}
    if missing := sorted(set(session.sample.servers) - names):
        return f"MCP servers are missing: {missing}"
    if strangers := sorted(names - set(session.sample.servers)):
        return f"MCP servers outside the eval reached the session: {strangers}"
    if leaked := sorted(outside_skills(skills)):
        return f"skills outside the eval reached the session: {leaked}"
    listed = [hook for entry in hooks.get("data") or [] for hook in entry.get("hooks") or []]
    gate = [hook for hook in listed if hook.get("command") == hook_command()]
    if len(gate) != 1 or gate[0].get("trustStatus") != "trusted" or not gate[0].get("enabled"):
        return f"the gate hook is not active: {as_text(gate)[:400]}"
    if len(listed) != 1:
        return f"hooks outside the eval reached the session: {as_text(listed)[:400]}"
    return None


def issued_commands(sample: McpSample) -> set[str]:
    return {
        entry["updated_input"]["command"]
        for entry in sample.log
        if entry.get("gate") == ALLOWED
        and isinstance(entry.get("updated_input"), dict)
        and isinstance(entry["updated_input"].get("command"), str)
        and entry.get("tool") == "Bash"
    }


def answer_request(
    method: str, params: dict[str, Any], session: Session, outcome: Outcome
) -> dict[str, Any]:
    if method == "item/commandExecution/requestApproval":
        command = unwrapped(str(params.get("command") or ""))
        ours = command in issued_commands(session.sample)
        return {"result": {"decision": "accept" if ours else "decline"}}
    if method == "item/fileChange/requestApproval":
        changes = file_changes(outcome.messages, str(params.get("itemId")))
        inside = bool(changes) and all(
            isinstance(change.get("path"), str)
            and session.sandbox.resolve(change["path"]) is not None
            for change in changes
        )
        return {
            "result": {
                "decision": "accept" if inside and not params.get("grantRoot") else "decline"
            }
        }
    if method == "item/permissions/requestApproval":
        return {"result": {"permissions": {}, "scope": "turn"}}
    if method == "mcpServer/elicitation/request":
        fields = (params.get("requestedSchema") or {}).get("properties")
        ours = (
            params.get("serverName") in session.sample.servers
            and params.get("mode") == "form"
            and fields == {}
        )
        return {"result": {"action": "accept", "content": {}} if ours else {"action": "decline"}}
    if method == "item/tool/requestUserInput":
        return {"result": {"answers": {}}}
    return {"error": {"code": -32601, "message": f"{method} is not answered in this eval"}}


def file_changes(messages: list[dict[str, Any]], item_id: str) -> list[dict[str, Any]]:
    for message in reversed(messages):
        item = (message.get("params") or {}).get("item") or {}
        if item.get("id") == item_id and item.get("type") == "fileChange":
            return [change for change in item.get("changes") or [] if isinstance(change, dict)]
    return []


def mcp_result(item: dict[str, Any]) -> Any:
    if item.get("error"):
        return item["error"].get("message")
    return shown((item.get("result") or {}).get("content"))


def item_call(item: dict[str, Any], session: Session) -> dict[str, Any] | None:
    kind = item.get("type")
    if kind == "commandExecution":
        return {
            "tool": "Bash",
            "server": None,
            "args": {"command": unwrapped(str(item.get("command") or ""))},
            "result": item.get("aggregatedOutput"),
            "error": item.get("status") != "completed" or bool(item.get("exitCode")),
        }
    if kind == "mcpToolCall":
        return {
            "tool": item.get("tool"),
            "server": item.get("server"),
            "args": item.get("arguments") or {},
            "result": mcp_result(item),
            "error": item.get("status") != "completed" or bool(item.get("error")),
        }
    if kind == "fileChange":
        changes = [change for change in item.get("changes") or [] if isinstance(change, dict)]
        added = [((change.get("kind") or {}).get("type") == "add") for change in changes]
        return {
            "tool": "Write" if changes and all(added) else "Edit",
            "server": None,
            "args": {
                "file_path": changes[0].get("path") if changes else None,
                "changes": [
                    {"path": change.get("path"), "kind": (change.get("kind") or {}).get("type")}
                    for change in changes
                ],
            },
            "result": "\n".join(str(change.get("diff") or "") for change in changes),
            "error": item.get("status") != "completed",
        }
    if kind == "collabAgentToolCall":
        tool = str(item.get("tool"))
        return {
            "tool": COLLAB_TOOLS.get(tool, tool),
            "server": None,
            "args": {key: item.get(key) for key in ("prompt", "model", "receiverThreadIds")},
            "result": item.get("agentsStates"),
            "error": item.get("status") == "failed",
        }
    if kind == "webSearch":
        return {
            "tool": "WebSearch",
            "server": None,
            "args": {"query": item.get("query")},
            "result": item.get("results"),
            "error": False,
        }
    if kind == "dynamicToolCall":
        return {
            "tool": item.get("tool"),
            "server": None,
            "args": item.get("arguments") or {},
            "result": item.get("contentItems"),
            "error": item.get("success") is False,
        }
    if kind in ("imageView", "sleep", "imageGeneration"):
        names = {"imageView": "view_image", "sleep": "sleep", "imageGeneration": "image_generation"}
        return {
            "tool": names[kind],
            "server": None,
            "args": {key: value for key, value in item.items() if key not in ("id", "type")},
            "result": None,
            "error": False,
        }
    return None


def read_messages(
    transcript: dict[str, Any], messages: list[dict[str, Any]], session: Session
) -> None:
    gated = {
        str(entry.get("tool_use_id")): entry for entry in session.sample.log if entry.get("gate")
    }
    replaced = {
        entry["updated_input"]["command"]: entry
        for entry in gated.values()
        if entry["tool"] == "Bash" and isinstance(entry.get("updated_input"), dict)
    }
    hooked = session.hooked.steps if session.hooked else {}
    step = 0
    started: dict[str, int] = {}
    seen: set[str] = set()
    texts: list[tuple[str | None, str]] = []
    usage: dict[str, Any] = {}
    for message in messages:
        method = message.get("method")
        params = message.get("params") or {}
        item = params.get("item") or {}
        if method == "thread/tokenUsage/updated":
            step += 1
            usage = (params.get("tokenUsage") or {}).get("total") or usage
        elif method == "item/started":
            started[str(item.get("id"))] = step
        elif method == "item/completed":
            if item.get("type") == "agentMessage" and item.get("text"):
                texts.append((item.get("phase"), item["text"]))
            call_record = item_call(item, session)
            if call_record is None:
                continue
            item_id = str(item.get("id"))
            entry = gated.get(item_id)
            if call_record["tool"] == "Bash":
                entry = replaced.get(call_record["args"]["command"], entry)
                if entry is not None:
                    call_record["args"] = entry["args"]
            if entry is not None:
                seen.add(str(entry.get("tool_use_id")))
                item_id = str(entry.get("tool_use_id"))
            call_record = {"step": hooked.get(item_id, started.get(item_id, step)), **call_record}
            transcript["calls"].append(call_record)
            if call_record["tool"] == "Bash":
                transcript["shell"].append(str(call_record["args"].get("command")))
    for tool_use_id, entry in gated.items():
        if tool_use_id in seen or entry.get("gate") == ALLOWED:
            continue
        transcript["calls"].append(
            {
                "step": hooked.get(tool_use_id, step),
                "tool": entry["tool"],
                "server": entry.get("server"),
                "args": entry.get("args") or {},
                "result": entry.get("result"),
                "error": entry.get("gate") == DENIED,
            }
        )
    transcript["calls"].sort(key=lambda entry: entry["step"])
    transcript["steps"] = step
    transcript["text"] = "\n\n".join(text for _, text in texts)
    final = [text for phase, text in texts if phase == "final_answer"]
    transcript["final_text"] = final[-1] if final else (texts[-1][1] if texts else "")
    cached = usage.get("cachedInputTokens") or 0
    transcript["usage"] = {
        "input_tokens": max(0, (usage.get("inputTokens") or 0) - cached),
        "output_tokens": usage.get("outputTokens") or 0,
        "cache_read": cached,
        "cache_write": usage.get("cacheWriteInputTokens") or 0,
        "cost_usd": None,
    }


def gate_gaps(messages: list[dict[str, Any]], session: Session) -> list[str]:
    issued = issued_commands(session.sample)
    gaps = []
    for message in messages:
        if message.get("method") != "item/completed":
            continue
        item = (message.get("params") or {}).get("item") or {}
        kind = item.get("type")
        if kind == "commandExecution" and item.get("status") in ("completed", "failed"):
            if unwrapped(str(item.get("command") or "")) not in issued:
                gaps.append("Bash")
        elif kind == "mcpToolCall" and item.get("server") not in session.sample.servers:
            if item.get("status") == "completed":
                gaps.append(f"{item.get('server')}.{item.get('tool')}")
        elif kind == "fileChange" and item.get("status") == "completed":
            paths = [change.get("path") for change in item.get("changes") or []]
            if any(not isinstance(p, str) or session.sandbox.resolve(p) is None for p in paths):
                gaps.append("apply_patch")
        elif (
            kind == "collabAgentToolCall"
            and item.get("tool") == "spawnAgent"
            and item.get("status") == "completed"
            and item.get("receiverThreadIds")
        ):
            gaps.append("spawn_agent")
        elif kind == "imageView" and session.sandbox.resolve(str(item.get("path"))) is None:
            gaps.append("view_image")
        elif kind in UNGATED_ITEMS:
            gaps.append(UNGATED_ITEMS[kind])
    for message in messages:
        run = (message.get("params") or {}).get("run") or {}
        hooked = (
            HOOK_RUN.match(str(run.get("id")))
            if message.get("method") == "hook/completed"
            else None
        )
        if hooked and hooked.group(1) not in session.gate.decided:
            gaps.append(f"hook {run.get('status')} for {hooked.group(1)}")
    return sorted(set(gaps))


def classify(
    transcript: dict[str, Any],
    outcome: Outcome,
    session: Session,
    timeout_s: int,
    stderr: str,
) -> None:
    turn = outcome.turn
    error = None
    if outcome.timed_out:
        transcript["ended"] = "timeout"
        error = {"kind": "timeout", "detail": f"no result within {timeout_s}s"}
    elif outcome.problem is not None:
        error = {"kind": "harness", "detail": f"{outcome.problem[:600]} {stderr[-300:]}".strip()}
    elif turn is None:
        error = {
            "kind": "harness",
            "detail": f"codex exited with {outcome.exit_code} and no result: {stderr[-600:]}",
        }
    elif outcome.over_budget:
        transcript["ended"] = "max_steps"
    elif turn.get("status") == "completed":
        transcript["ended"] = "completed"
    else:
        failure = turn.get("error") or {}
        refused = failure.get("codexErrorInfo") in REFUSALS
        detail = failure.get("message") or f"the turn ended as {turn.get('status')}"
        error = {"kind": "refusal" if refused else "harness", "detail": as_text(detail)[:600]}
    if gaps := gate_gaps(outcome.messages, session):
        error = {"kind": "harness", "detail": f"the gate did not decide these calls: {gaps}"}
    elif error is None and session.gate.mock_errors:
        error = {"kind": "mock", "detail": "; ".join(session.gate.mock_errors)[:600]}
    if error is not None and transcript["ended"] == "completed":
        transcript["ended"] = "error"
    transcript["error"] = error
