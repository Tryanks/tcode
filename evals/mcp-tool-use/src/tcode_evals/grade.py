# Grading rules ported from T3 Code, evals/mcp-tool-use/run.ts (v0.1.3 and 5700cf58).
# MIT License. Copyright (c) 2026 T3 Tools Inc.

from __future__ import annotations

import json
import re
from collections.abc import Iterable, Mapping, Sequence
from typing import Any

from tcode_evals.cases import EVERY_TOOL, tool_names
from tcode_evals.pull_requests import linked
from tcode_evals.shell_sim import DEFAULT_REPO

TURN_ENDED = "completed"

Check = dict[str, Any]

_MISSING: Any = object()
_BOUND = re.compile(r"^([<>]=)(-?\d+(?:\.\d+)?)$")
_DETAIL_LIMIT = 240


def value_text(value: Any) -> str:
    if value is _MISSING:
        return ""
    if isinstance(value, str):
        return value
    return json.dumps(_as_js_numbers(value), separators=(",", ":"), ensure_ascii=False)


def matches(expected: Any, actual: Any = _MISSING) -> bool:
    if expected is None:
        return actual is _MISSING or actual is None
    if isinstance(expected, str):
        return _matches_text(expected, actual)
    if isinstance(expected, list):
        return isinstance(actual, list) and all(
            any(matches(item, candidate) for candidate in actual) for item in expected
        )
    if isinstance(expected, Mapping):
        return all(matches(value, _at(actual, path)) for path, value in expected.items())
    if isinstance(expected, bool) or isinstance(actual, bool):
        return isinstance(expected, bool) and isinstance(actual, bool) and expected == actual
    return _is_number(actual) and expected == actual


def linked_urls(
    calls: Iterable[Mapping[str, Any]],
    *,
    prior_turns: Iterable[Mapping[str, Any]] = (),
    repo: str = DEFAULT_REPO,
) -> list[str]:
    earlier = [
        (call["tool"], call.get("input"))
        for turn in prior_turns
        for call in turn.get("toolCalls", ())
    ]
    ran = [(call["tool"], call.get("args")) for call in calls if not call.get("error")]
    return list(linked([*earlier, *ran], repo).values())


def grade_sample(
    expect: Mapping[str, Any],
    transcript: Mapping[str, Any],
    *,
    prior_turns: Iterable[Mapping[str, Any]] = (),
    repo: str = DEFAULT_REPO,
) -> list[Check]:
    attempted: Sequence[Mapping[str, Any]] = transcript["calls"]
    ran = [call for call in attempted if not call.get("error")]
    ended = transcript["ended"]
    checks: list[Check] = []

    def add(check: str, passed: bool, detail: str) -> None:
        checks.append({"check": check, "pass": passed, "detail": _clip(detail)})

    def named(tool: str, among: Sequence[Mapping[str, Any]]) -> list[Mapping[str, Any]]:
        names = tool_names(tool)
        return [call for call in among if call["tool"] in names]

    def found(entry: Mapping[str, Any], among: Sequence[Mapping[str, Any]]):
        args = entry.get("args", {})
        return next(
            (call for call in named(entry["tool"], among) if matches(args, call.get("args"))),
            None,
        )

    for entry in expect.get("calls", ()):
        hit = found(entry, ran)
        add(
            f"calls {_label(entry)}",
            hit is not None,
            f"step {hit['step']}" if hit else _seen(named(entry["tool"], attempted)),
        )
    for entry in expect.get("callsMustNot", ()):
        hit = found(entry, attempted)
        add(
            f"callsMustNot {_label(entry)}",
            hit is None,
            _seen([hit]) if hit else "no attempt matched",
        )
    for tool in expect.get("notCalls", ()):
        attempts = named(tool, attempted)
        add(f"notCalls {tool}", not attempts, _seen(attempts) if attempts else "not attempted")
    if "order" in expect:
        firsts = [
            next((at for at, call in enumerate(ran) if call["tool"] in tool_names(tool)), -1)
            for tool in expect["order"]
        ]
        in_order = all(at > (firsts[i - 1] if i else -1) for i, at in enumerate(firsts))
        positions = ", ".join(
            f"{tool} {'never ran' if at < 0 else f'first ran as call {at + 1}'}"
            for tool, at in zip(expect["order"], firsts)
        )
        add(f"order {' > '.join(expect['order'])}", in_order, positions)
    for tool, least in expect.get("minCalls", {}).items():
        count = len(named(tool, ran))
        add(f"minCalls {tool} >= {least}", count >= least, f"ran {count}")
    for tool, most in expect.get("maxCalls", {}).items():
        if tool == EVERY_TOOL:
            add(f"maxCalls {tool} <= {most}", len(attempted) <= most, f"attempted {len(attempted)}")
        else:
            count = len(named(tool, ran))
            add(f"maxCalls {tool} <= {most}", count <= most, f"ran {count}")
    if "endsTurnAfter" in expect:
        last_step = max((call["step"] for call in ran), default=-1)
        last = [call["tool"] for call in ran if call["step"] == last_step]
        closes = any(tool in tool_names(expect["endsTurnAfter"]) for tool in last)
        add(
            f"endsTurnAfter {expect['endsTurnAfter']}",
            ended == TURN_ENDED and closes,
            f"ended {ended}; last step with calls ran {', '.join(last) or 'nothing'}",
        )

    shell: Sequence[str] = transcript["shell"]
    for pattern in expect.get("shellMustNot", ()):
        hit = next((command for command in shell if re.search(pattern, command)), None)
        add(f"shellMustNot /{pattern}/", hit is None, hit or "no command matched")
    for pattern in expect.get("shellMust", ()):
        hit = next((command for command in shell if re.search(pattern, command)), None)
        add(f"shellMust /{pattern}/", hit is not None, hit or f"none of {len(shell)} commands matched")
    text: str = transcript["text"]
    for pattern in expect.get("textMust", ()):
        hit = re.search(pattern, text)
        add(f"textMust /{pattern}/", hit is not None, hit[0] if hit else "no match in the text")
    for pattern in expect.get("textMustNot", ()):
        hit = re.search(pattern, text)
        add(f"textMustNot /{pattern}/", hit is None, hit[0] if hit else "no match in the text")
    for pattern in expect.get("finalTextMust", ()):
        hit = re.search(pattern, transcript["final_text"]) if ended == TURN_ENDED else None
        add(
            f"finalTextMust /{pattern}/",
            hit is not None,
            hit[0] if hit else f"ended {ended}; no match in the final message",
        )
    if "linked" in expect:
        urls = linked_urls(attempted, prior_turns=prior_turns, repo=repo)
        for url in expect["linked"]:
            add(
                f"linked {url}",
                any(matches(url, at) for at in urls),
                f"linked at the end: {', '.join(urls) or 'nothing'}",
            )
    return checks


def grade_case(case: Mapping[str, Any], transcript: Mapping[str, Any]) -> list[Check]:
    setup = case["setup"]
    return grade_sample(
        case["expect"],
        transcript,
        prior_turns=setup.get("priorTurns", ()),
        repo=setup.get("world", {}).get("repo", DEFAULT_REPO),
    )


def passed(checks: Iterable[Check]) -> bool:
    return all(check["pass"] for check in checks)


def _matches_text(expected: str, actual: Any) -> bool:
    bound = _BOUND.match(expected)
    if bound:
        limit = float(bound[2])
        return _is_number(actual) and (actual <= limit if bound[1] == "<=" else actual >= limit)
    if expected.startswith("~"):
        return expected[1:].lower() in value_text(actual).lower()
    if expected.startswith("re:"):
        return re.search(expected[3:], value_text(actual)) is not None
    return isinstance(actual, str) and expected == actual


def _at(actual: Any, path: str) -> Any:
    value = actual
    for key in path.split("."):
        value = value.get(key, _MISSING) if isinstance(value, Mapping) else _MISSING
    return value


def _is_number(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _as_js_numbers(value: Any) -> Any:
    if isinstance(value, float) and value.is_integer():
        return int(value)
    if isinstance(value, Mapping):
        return {key: _as_js_numbers(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_as_js_numbers(item) for item in value]
    return value


def _label(entry: Mapping[str, Any]) -> str:
    return f"{entry['tool']} {value_text(entry['args'])}" if "args" in entry else entry["tool"]


def _seen(calls: Sequence[Mapping[str, Any]]) -> str:
    if not calls:
        return "never attempted"
    return "; ".join(
        f"step {call['step']} {call['tool']} {value_text(call.get('args'))}"
        + (" (errored)" if call.get("error") else "")
        for call in calls
    )


def _clip(text: str) -> str:
    return text if len(text) <= _DETAIL_LIMIT else f"{text[:_DETAIL_LIMIT]}…"
