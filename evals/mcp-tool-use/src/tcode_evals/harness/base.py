"""What every harness launcher provides, and the transcript they all produce (Contract 2)."""

from __future__ import annotations

import json
from collections.abc import Callable, Iterable
from pathlib import Path
from typing import Any, Protocol

from ..shell_sim import git_status
from ..surface import Surface

DEFAULT_MAX_STEPS = 12
EARLIER_OPEN = "<earlier_in_this_thread>"
EARLIER_CLOSE = "</earlier_in_this_thread>"
SUBAGENT_FOOTER = "subagent_report_footer"


class Launcher(Protocol):
    name: str
    exclude_servers: frozenset[str]
    native_tools: frozenset[str]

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
    ) -> dict[str, Any]: ...

    def model_view(self, case: dict[str, Any], surface: Surface) -> dict[str, str]: ...

    def overhead(self) -> dict[str, Any]: ...


def new_transcript(harness: str, model: str, case: dict[str, Any], sample: int) -> dict[str, Any]:
    return {
        "harness": harness,
        "model": model,
        "case": case["id"],
        "sample": sample,
        "calls": [],
        "shell": [],
        "text": "",
        "final_text": "",
        "steps": 0,
        "ended": "error",
        "usage": {
            "input_tokens": 0,
            "output_tokens": 0,
            "cache_read": 0,
            "cache_write": 0,
            "cost_usd": None,
        },
        "duration_s": 0.0,
        "error": None,
    }


def write_sample(out_dir: Path, transcript: dict[str, Any], debug: dict[str, str]) -> Path:
    directory = Path(out_dir) / transcript["case"]
    directory.mkdir(parents=True, exist_ok=True)
    stem = str(transcript["sample"])
    for suffix, text in debug.items():
        (directory / f"{stem}.{suffix}").write_text(text, encoding="utf-8")
    path = directory / f"{stem}.json"
    path.write_text(json.dumps(transcript, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    return path


def as_text(value: Any) -> str:
    return value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)


def render_earlier(case: dict[str, Any], label: Callable[[str], str] = lambda tool: tool) -> str:
    setup = case.get("setup", {})
    parts: list[str] = []
    if setup.get("context"):
        parts.append(f"[Context]\n{setup['context']}")
    if status := git_status(setup.get("world") or {}):
        parts.append(f"[Repository at the start of this turn]\n{status}")
    for turn in setup.get("priorTurns") or []:
        speaker = "User" if turn["role"] == "user" else "Assistant"
        for call in turn.get("toolCalls") or []:
            parts.append(
                f"[{speaker} called {label(call['tool'])}]\n"
                f"input: {as_text(call.get('input'))}\n"
                f"result: {as_text(call.get('result'))}"
            )
        if turn.get("text"):
            parts.append(f"[{speaker}]\n{turn['text']}")
    if not parts:
        return ""
    body = "\n\n".join(parts)
    return f"{EARLIER_OPEN}\nEarlier in this thread:\n\n{body}\n{EARLIER_CLOSE}\n\n"


def assemble_prompt(
    case: dict[str, Any], surface: Surface, label: Callable[[str], str] = lambda tool: tool
) -> str:
    prompt = case["prompt"]
    if case.get("setup", {}).get("role") == "delegated-child":
        prompt += surface.injected.get(SUBAGENT_FOOTER, "")
    return render_earlier(case, label) + prompt


def split_tool(
    name: str, servers: Iterable[str], prefix: str, separator: str
) -> tuple[str, str | None]:
    for server in servers:
        head = f"{prefix}{server}{separator}"
        if name.startswith(head):
            return name[len(head) :], server
    return name, None
