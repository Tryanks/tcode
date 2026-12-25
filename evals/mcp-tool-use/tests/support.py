from __future__ import annotations

import json
import threading
from pathlib import Path
from typing import Any

SURFACE: dict[str, Any] = {
    "version": 1,
    "servers": [
        {
            "name": "tcode_control",
            "variants": [
                {
                    "variant": "default",
                    "initialize": {"instructions": "Opérer Tcode."},
                    "tools": [
                        {
                            "name": "start_thread",
                            "description": "Start a thread.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "message": {"type": "string", "description": "First message."},
                                    "subagent": {"type": "boolean", "description": "As a subagent."},
                                    "options": {"type": "object", "additionalProperties": True},
                                },
                                "required": ["message"],
                                "additionalProperties": False,
                            },
                        },
                        {
                            "name": "update_threads",
                            "description": "Change threads.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "changes": {
                                        "type": "array",
                                        "items": {"$ref": "#/$defs/ThreadChange"},
                                    }
                                },
                                "$defs": {
                                    "ThreadChange": {
                                        "type": "object",
                                        "properties": {
                                            "thread_id": {"type": "string"},
                                            "op": {
                                                "description": "settle, or a rename.",
                                                "oneOf": [
                                                    {"type": "string", "enum": ["settle"]},
                                                    {
                                                        "type": "object",
                                                        "properties": {
                                                            "rename": {
                                                                "type": "object",
                                                                "properties": {"title": {"type": "string"}},
                                                            }
                                                        },
                                                        "additionalProperties": False,
                                                    },
                                                ],
                                            },
                                        },
                                    }
                                },
                            },
                        },
                    ],
                },
                {
                    "variant": "subagent",
                    "initialize": {"instructions": "Opérer Tcode."},
                    "tools": [
                        {
                            "name": "report_result",
                            "description": "Report to the parent.",
                            "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}},
                        }
                    ],
                },
            ],
        },
        {
            "name": "tcode_pull_requests",
            "variants": [
                {
                    "variant": "default",
                    "initialize": {"instructions": "Link PRs."},
                    "tools": [
                        {
                            "name": "link_pull_request",
                            "description": "Link a PR.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "url": {"type": ["string", "null"]},
                                    "repository": {"type": ["string", "null"]},
                                    "number": {"type": ["integer", "null"]},
                                },
                                "additionalProperties": False,
                            },
                        }
                    ],
                }
            ],
        },
        {
            "name": "tcode_computer_use",
            "variants": [
                {
                    "variant": "default",
                    "initialize": {"instructions": "Drive the desktop."},
                    "tools": [
                        {
                            "name": "screenshot",
                            "description": "Capture the screen.",
                            "inputSchema": {"type": "object", "properties": {}},
                        }
                    ],
                }
            ],
        },
    ],
    "injected": {"pull_request_linking": "Link every PR."},
}


def case(name: str = "starts-a-thread", **changes: Any) -> dict[str, Any]:
    base: dict[str, Any] = {
        "id": name,
        "area": "threads",
        "kind": "bad",
        "pattern": "starts a thread when asked",
        "experience": "Asked for a second thread, the agent did the work itself.",
        "origin": "tcode",
        "setup": {"role": "top"},
        "prompt": "Start a thread that reviews the diff.",
        "expect": {"calls": [{"tool": "start_thread"}]},
    }
    return {**base, **changes}


def call(tool: str, args: Any = None, *, step: int = 0, error: bool = False) -> dict[str, Any]:
    return {
        "step": step,
        "tool": tool,
        "server": None,
        "args": {} if args is None else args,
        "result": "ok",
        "error": error,
    }


def transcript(
    calls: list[dict[str, Any]] | None = None,
    *,
    shell: list[str] | None = None,
    text: str = "",
    final_text: str = "",
    ended: str = "completed",
    error: dict[str, str] | None = None,
) -> dict[str, Any]:
    return {
        "harness": "claude",
        "model": "model-under-test",
        "case": "starts-a-thread",
        "sample": 0,
        "calls": calls or [],
        "shell": shell or [],
        "text": text,
        "final_text": final_text,
        "steps": 1,
        "ended": ended,
        "usage": {
            "input_tokens": 100,
            "output_tokens": 10,
            "cache_read": 1000,
            "cache_write": 0,
            "cost_usd": 0.01,
        },
        "duration_s": 2.0,
        "error": error,
    }


PASS = transcript([call("start_thread", {"message": "Review the diff."})])
FAIL = transcript([])
TIMEOUT = transcript(ended="timeout", error={"kind": "timeout", "detail": "no result within 300s"})
REFUSAL = transcript(ended="error", error={"kind": "refusal", "detail": "declined"})


class ScriptedLauncher:
    name = "scripted"
    exclude_servers: frozenset[str] = frozenset()
    native_tools: frozenset[str] = frozenset()

    def __init__(self, script: dict[str, list[Any]], spent: dict[str, Any] | None = None):
        self.script = script
        self.spent = spent or {}
        self.launched: list[tuple[str, int]] = []
        self.cases: list[dict[str, Any]] = []
        self._lock = threading.Lock()

    def run_sample(
        self,
        case: dict[str, Any],
        surface: Any,
        *,
        model: str,
        sample: int,
        out_dir: Path,
        effort: str | None,
        timeout_s: int,
    ) -> dict[str, Any]:
        with self._lock:
            self.launched.append((case["id"], sample))
            self.cases.append(case)
        outcome = self.script[case["id"]][sample]
        if isinstance(outcome, Exception):
            raise outcome
        return {**outcome, "case": case["id"], "sample": sample}

    def model_view(self, case: dict[str, Any], surface: Any) -> dict[str, str]:
        return {"prompt": case["prompt"]}

    def overhead(self) -> dict[str, Any]:
        return self.spent


def write_lines(path: Path, objects: list[Any]) -> Path:
    path.write_text("".join(json.dumps(item) + "\n" for item in objects), encoding="utf-8")
    return path
