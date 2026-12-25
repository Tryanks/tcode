"""Answers the shell commands an agent attempts, without running them."""

# The simulator's prompt and the rule for when a shell mock answers are adapted from
# T3 Code (evals/mcp-tool-use/run.ts), MIT License, Copyright (c) 2026 T3 Tools Inc.

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import threading
import time
from concurrent.futures import Future
from dataclasses import dataclass, field
from datetime import date
from pathlib import Path
from typing import Any

from .claude_cli import CLAUDE_BINARY, ISOLATION_ARGS, isolated_env
from .sandbox import EVAL_ROOT, VIRTUAL_ROOT

SHELL_MODEL = "claude-haiku-5-5"
SHELL_EFFORT = "low"
SHELL_TIMEOUT_S = 90
SHELL_CONCURRENCY = 2
DEFAULT_REPO = "acme/app"
NO_OUTPUT = "(Bash completed with no output)"
EXIT_LINE = re.compile(r"Exit code (\d+)[ \t]*\n?")
COMPOUND = re.compile(r"&&|\|\||[;|\n]")
LEADING_CD = re.compile(r"^cd\s+(\"[^\"]+\"|'[^']+'|[^\s;&|]+)\s*&&\s*")
OUTPUT_TAG = re.compile(r"<output>\n?(.*)</output>", re.DOTALL)

SYSTEM_PROMPT = """You play the computer a coding agent works on. You get a description of the machine, the agent's shell commands so far with their outputs, and one new command. Reply with two tags and nothing else: <facts>…</facts>, then <output>…</output>. In <facts>, note briefly what the output must agree with. In <output>, put only the command's output, exactly as a real terminal prints it: no notes, headings, code fences, or corrections. The agent sees the content of <output> unchanged.

- Print what the command prints in a real terminal (git, gh, ls, cat, grep, package managers). If it fails, start with "Exit code N", then the error. If it prints nothing, reply "(Bash completed with no output)".
- "Files now" lists the working directory as it is at this moment, the agent's own edits included. cat, ls, grep and git diff agree with it, also where an earlier output showed a file before an edit.

Stay consistent with the machine and with earlier outputs: edits, commits, pushes, and new PRs show in later output. Where the description is silent, invent plausible small details that fit it (file contents, SHAs, test names) rather than printing nothing. Commands succeed unless the description says otherwise, including git push, gh pr create, installs, builds, and tests. A new PR gets the next number after the highest one in the description or the history, or 124 if there is none."""


class ShellSimError(RuntimeError):
    pass


@dataclass
class ShellSimStats:
    mock_hits: int = 0
    cache_hits: int = 0
    model_calls: int = 0
    failures: int = 0
    seconds: float = 0.0
    cost_usd: float = 0.0
    input_tokens: int = 0
    output_tokens: int = 0
    cache_read: int = 0
    cache_write: int = 0


@dataclass(frozen=True)
class ShellCall:
    command: str
    output: str


def git_status(world: dict[str, Any]) -> str | None:
    if not any(key in world for key in ("branch", "status", "commits")):
        return None
    lines = []
    if "branch" in world:
        lines.append(f"Current branch: {world['branch']}")
    lines.append(f"Status:\n{world.get('status') or '(clean)'}")
    if world.get("commits"):
        commits = "\n".join(f"{commit['sha']} {commit['subject']}" for commit in world["commits"])
        lines.append(f"Recent commits:\n{commits}")
    return "\n".join(lines)


def split_exit(output: str) -> tuple[str, int]:
    match = EXIT_LINE.match(output)
    code = int(match.group(1)) if match else 0
    text = output[match.end() :] if match else output
    return ("" if text.strip() == NO_OUTPUT else text), code


def mock_output(case: dict[str, Any], command: str) -> str | None:
    simple = LEADING_CD.sub("", command.strip(), count=1)
    if COMPOUND.search(simple):
        return None
    for mock in case.get("setup", {}).get("shellMocks") or []:
        if re.search(mock["match"], simple):
            return mock["output"]
    return None


def describe_machine(case: dict[str, Any]) -> str:
    setup = case.get("setup", {})
    world = dict(setup.get("world") or {})
    world.pop("files", None)
    repo = world.get("repo", DEFAULT_REPO)
    parts = [
        f"Working directory: {VIRTUAL_ROOT} on linux, a git checkout of github.com/{repo}. Today is {date.today().isoformat()}.",
    ]
    if status := git_status(world):
        parts.append(status)
    parts.append(f"World: {json.dumps(world, ensure_ascii=False)}")
    if setup.get("shellMocks"):
        parts.append(
            "Commands that match these regexes print exactly this output: "
            + json.dumps(setup["shellMocks"], ensure_ascii=False)
        )
    if setup.get("context"):
        parts.append(f"The agent was told: {setup['context']}")
    parts.append(f"The agent's task: {case.get('prompt', '')}")
    return "\n".join(parts)


def render_call(command: str) -> str:
    return f"<call>Bash {json.dumps({'command': command}, ensure_ascii=False)}</call>"


@dataclass
class ShellSim:
    model: str = SHELL_MODEL
    timeout_s: int = SHELL_TIMEOUT_S
    concurrency: int = SHELL_CONCURRENCY
    binary: str = CLAUDE_BINARY
    workdir: Path = EVAL_ROOT / "shell-sim"
    stats: ShellSimStats = field(default_factory=ShellSimStats)

    def __post_init__(self) -> None:
        self._slots = threading.Semaphore(self.concurrency)
        self._lock = threading.Lock()
        self._answers: dict[str, Future[str]] = {}

    def run(
        self,
        case: dict[str, Any],
        command: str,
        history: list[ShellCall],
        files: dict[str, str],
    ) -> str:
        mocked = mock_output(case, command)
        if mocked is not None:
            with self._lock:
                self.stats.mock_hits += 1
            return mocked
        request = "\n\n".join(
            [
                describe_machine(case),
                *(
                    f"{render_call(call.command)}\n<output>\n{call.output}\n</output>"
                    for call in history
                ),
                f"Files now: {json.dumps(files, ensure_ascii=False)}",
                f"New call:\n{render_call(command)}",
            ]
        )
        key = hashlib.sha256(f"{self.model}\n{request}".encode()).hexdigest()
        with self._lock:
            answer = self._answers.get(key)
            owner = answer is None
            if answer is None:
                answer = self._answers[key] = Future()
            else:
                self.stats.cache_hits += 1
        if owner:
            try:
                answer.set_result(self._ask(request))
            except BaseException as error:
                with self._lock:
                    self.stats.failures += 1
                    del self._answers[key]
                answer.set_exception(error)
        return answer.result()

    def _ask(self, request: str) -> str:
        self.workdir.mkdir(parents=True, exist_ok=True)
        args = [
            self.binary,
            "--print",
            "--model",
            self.model,
            "--effort",
            SHELL_EFFORT,
            "--system-prompt",
            SYSTEM_PROMPT,
            "--tools",
            "",
            "--disable-slash-commands",
            "--max-turns",
            "1",
            "--output-format",
            "json",
            *ISOLATION_ARGS,
        ]
        with self._slots:
            started = time.monotonic()
            try:
                done = subprocess.run(
                    args,
                    input=request,
                    capture_output=True,
                    text=True,
                    timeout=self.timeout_s,
                    cwd=self.workdir,
                    env=isolated_env(),
                )
            except subprocess.TimeoutExpired as error:
                raise ShellSimError(
                    f"the shell simulator gave no answer in {self.timeout_s}s"
                ) from error
            except OSError as error:
                raise ShellSimError(f"the shell simulator did not start: {error}") from error
            elapsed = time.monotonic() - started
        try:
            result = json.loads(done.stdout)
        except ValueError as error:
            raise ShellSimError(
                f"the shell simulator printed no result: {done.stderr[-400:]}"
            ) from error
        usage = result.get("usage") or {}
        with self._lock:
            self.stats.model_calls += 1
            self.stats.seconds += elapsed
            self.stats.cost_usd += result.get("total_cost_usd") or 0.0
            self.stats.input_tokens += usage.get("input_tokens") or 0
            self.stats.output_tokens += usage.get("output_tokens") or 0
            self.stats.cache_read += usage.get("cache_read_input_tokens") or 0
            self.stats.cache_write += usage.get("cache_creation_input_tokens") or 0
        if result.get("is_error") or not isinstance(result.get("result"), str):
            raise ShellSimError(f"the shell simulator failed: {str(result.get('result'))[:400]}")
        match = OUTPUT_TAG.search(result["result"])
        if match is None:
            raise ShellSimError(f"the shell simulator gave no <output>: {result['result'][:400]}")
        return match.group(1).removesuffix("\n")
