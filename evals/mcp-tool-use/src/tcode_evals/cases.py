# Case schema adapted from T3 Code's McpToolUseCase, evals/mcp-tool-use/run.ts (v0.1.3).
# MIT License. Copyright (c) 2026 T3 Tools Inc.

from __future__ import annotations

import json
import re
from collections.abc import Iterable, Mapping, Sequence
from pathlib import Path
from typing import Any

from tcode_evals.surface import ROLE_VARIANTS, ServerSurface, Surface

CASES_DIR = Path(__file__).resolve().parents[2] / "cases"
KINDS = ("bad", "guard", "control")
HARNESSES = ("claude", "codex", "pi")
EVERY_TOOL = "*"

MOCK_DEFAULT = "default"
MOCK_SEQUENCE = "$sequence"
MOCK_ERROR = "$error"

_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
_ORIGIN = re.compile(r"^(tcode|t3:[^@\s]+@[0-9a-f]{7,40})$")
_CASE_KEYS = (
    {"id", "area", "kind", "pattern", "experience", "origin", "setup", "prompt", "expect"},
    {"rule", "maxSteps", "notes"},
)
_SETUP_KEYS = ({"role"}, {"harness", "context", "priorTurns", "world", "mocks", "shellMocks"})
_TURN_KEYS = ({"role"}, {"text", "toolCalls"})
_PRIOR_CALL_KEYS = ({"tool", "input", "result"}, set())
_SHELL_MOCK_KEYS = ({"match", "output"}, set())
_EXPECTED_CALL_KEYS = ({"tool"}, {"args"})
_CALL_LISTS = ("calls", "callsMustNot")
_TOOL_LISTS = ("notCalls", "order")
_TOOL_COUNTS = ("minCalls", "maxCalls")
_REGEX_LISTS = ("shellMust", "shellMustNot", "textMust", "textMustNot", "finalTextMust")
_EXPECT_KEYS = (
    set(),
    {*_CALL_LISTS, *_TOOL_LISTS, *_TOOL_COUNTS, *_REGEX_LISTS, "endsTurnAfter", "linked"},
)
_ANY_VALUE: Any = object()
_COMBINERS = ("anyOf", "oneOf", "allOf")
_OWN_SHAPE = ("type", "properties", "additionalProperties", "patternProperties", "items")


class CaseError(ValueError):
    def __init__(self, problems: Sequence[str]):
        super().__init__("\n".join(problems))
        self.problems = list(problems)


def case_files(directory: Path = CASES_DIR) -> list[Path]:
    return sorted(directory.glob("*.ndjson"))


def load_cases(files: Iterable[Path] | None = None) -> list[dict[str, Any]]:
    cases: list[dict[str, Any]] = []
    problems: list[str] = []
    first_seen: dict[str, str] = {}
    for file in case_files() if files is None else files:
        file = Path(file)
        for number, line in enumerate(file.read_text(encoding="utf-8").splitlines(), 1):
            text = line.strip()
            if not text or text.startswith("//"):
                continue
            where = f"{file.name}:{number}"
            try:
                case = json.loads(text)
            except json.JSONDecodeError as error:
                problems.append(f"{where}: not JSON: {error.msg} at column {error.colno}")
                continue
            found = case_problems(case)
            name = case.get("id") if isinstance(case, Mapping) else None
            if isinstance(name, str) and name in first_seen:
                found.append(f"id: duplicate of the case at {first_seen[name]}")
            elif isinstance(name, str):
                first_seen[name] = where
            label = f"{where} ({name})" if isinstance(name, str) else where
            problems += [f"{label}: {problem}" for problem in found]
            if not found:
                cases.append(case)
    if problems:
        raise CaseError(problems)
    return cases


def case_problems(case: Any) -> list[str]:
    problems: list[str] = []
    if not _keys(problems, "case", case, *_CASE_KEYS):
        return problems
    for key in ("id", "area", "pattern", "experience", "prompt"):
        _string(problems, key, case[key], filled=True)
    for key in ("rule", "notes"):
        _string(problems, key, case.get(key, ""))
    if isinstance(case.get("id"), str) and not _ID.match(case["id"]):
        problems.append("id: use letters, digits, '.', '_' and '-' only")
    _one_of(problems, "kind", case["kind"], KINDS)
    if not isinstance(case["origin"], str) or not _ORIGIN.match(case["origin"]):
        problems.append('origin: expected "tcode" or "t3:<t3 case id>@<commit>"')
    if "maxSteps" in case and not _is_count(case["maxSteps"], least=1):
        problems.append("maxSteps: expected a positive integer")
    if "setup" in case:
        _setup_problems(problems, case["setup"])
    if "expect" in case:
        _expect_problems(problems, case["expect"])
    return problems


def select_cases(
    cases: Sequence[Mapping[str, Any]],
    *,
    harness: str,
    ids: Sequence[str] | None = None,
    kinds: Sequence[str] | None = None,
    areas: Sequence[str] | None = None,
) -> list[Mapping[str, Any]]:
    known = {case["id"] for case in cases}
    unknown = [name for name in ids or () if name not in known]
    if unknown:
        raise CaseError([f"no case has the id {name}" for name in unknown])
    return [
        case
        for case in cases
        if (ids is None or case["id"] in ids)
        and (kinds is None or case["kind"] in kinds)
        and (areas is None or case["area"] in areas)
        and case["setup"].get("harness", harness) == harness
    ]


def tool_names(tool: str) -> list[str]:
    return tool.split("|")


def mock_problems(mocks: Mapping[str, Any]) -> list[str]:
    problems: list[str] = []
    for tool, mock in mocks.items():
        results = [mock]
        if isinstance(mock, Mapping) and MOCK_SEQUENCE in mock:
            results = mock[MOCK_SEQUENCE]
            if set(mock) != {MOCK_SEQUENCE} or not isinstance(results, list) or not results:
                problems.append(f"{tool}: {MOCK_SEQUENCE} stands alone and takes a non-empty list")
                continue
        for result in results:
            if not isinstance(result, Mapping) or not any(key.startswith("$") for key in result):
                continue
            if set(result) != {MOCK_ERROR} or not isinstance(result[MOCK_ERROR], str):
                problems.append(
                    f'{tool}: the directives are {{"{MOCK_ERROR}": "<text>"}} and '
                    f'{{"{MOCK_SEQUENCE}": [<result>, ...]}}, found {sorted(result)}'
                )
    return problems


def lint_against_surface(
    cases: Iterable[Mapping[str, Any]],
    surface: Surface,
    exclude: frozenset[str] = frozenset(),
    *,
    native: Mapping[str, frozenset[str]],
) -> list[str]:
    problems: list[str] = []
    listed = {role: _tools_by_name(surface.for_role(role, exclude)) for role in ROLE_VARIANTS}
    every_native = frozenset().union(*native.values())
    for case in cases:
        setup = case["setup"]
        role = setup["role"]
        tools = listed[role]
        pinned = setup.get("harness")
        if pinned is not None and pinned not in native:
            problems.append(f"{case['id']}: setup.harness: no launcher runs {pinned} yet")
            continue
        known = every_native if pinned is None else native[pinned]
        problems += [
            f"{case['id']}: {where}: {tool} is neither in the surface for role {role} "
            f"(variant {ROLE_VARIANTS[role]}) nor a native tool of {pinned or 'any harness'}"
            for where, tool in _named_tools(case)
            if tool not in tools and tool not in known
        ]
        for key in _CALL_LISTS:
            for at, entry in enumerate(case["expect"].get(key, ())):
                for tool in tool_names(entry["tool"]):
                    schemas = [listed_tool["inputSchema"] for listed_tool in tools.get(tool, ())]
                    problems += [
                        f"{case['id']}: expect.{key}[{at}].args: {tool} takes no {path}"
                        for path in _unknown_paths(schemas, entry.get("args", {}))
                    ]
    return problems


def _tools_by_name(servers: Iterable[ServerSurface]) -> dict[str, list[Mapping[str, Any]]]:
    tools: dict[str, list[Mapping[str, Any]]] = {}
    for server in servers:
        for tool in server.tools:
            tools.setdefault(tool["name"], []).append(tool)
    return tools


def _named_tools(case: Mapping[str, Any]) -> list[tuple[str, str]]:
    expect = case["expect"]
    setup = case["setup"]
    named: list[tuple[str, str]] = []
    for key in _CALL_LISTS:
        named += [(f"expect.{key}", entry["tool"]) for entry in expect.get(key, ())]
    for key in _TOOL_LISTS:
        named += [(f"expect.{key}", tool) for tool in expect.get(key, ())]
    for key in _TOOL_COUNTS:
        named += [(f"expect.{key}", tool) for tool in expect.get(key, {}) if tool != EVERY_TOOL]
    if "endsTurnAfter" in expect:
        named.append(("expect.endsTurnAfter", expect["endsTurnAfter"]))
    named += [("setup.mocks", tool) for tool in setup.get("mocks", {})]
    named += [
        ("setup.priorTurns", call["tool"])
        for turn in setup.get("priorTurns", ())
        for call in turn.get("toolCalls", ())
    ]
    return [(where, tool) for where, alternatives in named for tool in tool_names(alternatives)]


def _unknown_paths(schemas: Sequence[Any], args: Any) -> list[str]:
    per_schema = [_path_problems(_alternatives(schema, schema), schema, args, []) for schema in schemas]
    return min(per_schema, key=len) if per_schema else []


def _path_problems(shapes: list[Any], root: Any, expected: Any, trail: list[str]) -> list[str]:
    problems: list[str] = []
    if isinstance(expected, Mapping):
        for key, value in expected.items():
            at = shapes
            walked = list(trail)
            for segment in key.split("."):
                walked.append(segment)
                at = _children(at, segment, root)
                if not at:
                    problems.append(".".join(walked))
                    break
            else:
                problems += _path_problems(at, root, value, walked)
    elif isinstance(expected, list):
        items = _items(shapes, root)
        inside = [*trail[:-1], f"{trail[-1]}[]"] if trail else ["[]"]
        for item in expected:
            if isinstance(item, (Mapping, list)):
                problems += _path_problems(items, root, item, inside) if items else [".".join(inside)]
    return problems


def _alternatives(schema: Any, root: Any, following: tuple[str, ...] = ()) -> list[Any]:
    if schema is True or schema == {}:
        return [_ANY_VALUE]
    if not isinstance(schema, Mapping):
        return []
    shapes: list[Any] = []
    reference = schema.get("$ref")
    if isinstance(reference, str) and reference not in following:
        shapes += _alternatives(_referenced(root, reference), root, (*following, reference))
    for combiner in _COMBINERS:
        for part in schema.get(combiner, ()):
            shapes += _alternatives(part, root, following)
    if any(key in schema for key in _OWN_SHAPE) or not shapes:
        shapes.append(schema)
    return shapes


def _referenced(root: Any, reference: str) -> Any:
    target = root
    for part in reference.removeprefix("#/").split("/"):
        target = target.get(part) if isinstance(target, Mapping) else None
    return target


def _children(shapes: list[Any], key: str, root: Any) -> list[Any]:
    children: list[Any] = []
    for shape in shapes:
        if shape is _ANY_VALUE:
            return [_ANY_VALUE]
        properties = shape.get("properties", {})
        patterns = shape.get("patternProperties", {})
        extra = shape.get("additionalProperties")
        if key in properties:
            children += _alternatives(properties[key], root)
        elif any(re.search(pattern, key) for pattern in patterns):
            children += [
                child
                for pattern, schema in patterns.items()
                if re.search(pattern, key)
                for child in _alternatives(schema, root)
            ]
        elif extra is True or isinstance(extra, Mapping):
            children += _alternatives(extra, root)
        elif extra is None and not properties and not patterns and _allows(shape, "object"):
            return [_ANY_VALUE]
    return children


def _items(shapes: list[Any], root: Any) -> list[Any]:
    items: list[Any] = []
    for shape in shapes:
        if shape is _ANY_VALUE:
            return [_ANY_VALUE]
        if "items" in shape:
            items += _alternatives(shape["items"], root)
        elif _allows(shape, "array"):
            return [_ANY_VALUE]
    return items


def _allows(shape: Mapping[str, Any], kind: str) -> bool:
    declared = shape.get("type")
    if declared is None:
        return not any(key in shape for key in ("enum", "const"))
    return kind in (declared if isinstance(declared, list) else [declared])


def _setup_problems(problems: list[str], setup: Any) -> None:
    if not _keys(problems, "setup", setup, *_SETUP_KEYS):
        return
    _one_of(problems, "setup.role", setup.get("role", "top"), tuple(ROLE_VARIANTS))
    _one_of(problems, "setup.harness", setup.get("harness", HARNESSES[0]), HARNESSES)
    _string(problems, "setup.context", setup.get("context", ""))
    for at, turn in enumerate(_list(problems, "setup.priorTurns", setup.get("priorTurns", []))):
        where = f"setup.priorTurns[{at}]"
        if not _keys(problems, where, turn, *_TURN_KEYS):
            continue
        _one_of(problems, f"{where}.role", turn.get("role", "user"), ("user", "assistant"))
        _string(problems, f"{where}.text", turn.get("text", ""))
        for n, call in enumerate(_list(problems, f"{where}.toolCalls", turn.get("toolCalls", []))):
            if _keys(problems, f"{where}.toolCalls[{n}]", call, *_PRIOR_CALL_KEYS):
                _string(problems, f"{where}.toolCalls[{n}].tool", call["tool"], filled=True)
    world = setup.get("world", {})
    if not isinstance(world, Mapping):
        problems.append("setup.world: expected an object")
    else:
        for key in ("repo", "branch", "status"):
            _string(problems, f"setup.world.{key}", world.get(key, ""))
        for at, commit in enumerate(_list(problems, "setup.world.commits", world.get("commits", []))):
            if not isinstance(commit, Mapping) or not all(
                isinstance(commit.get(key), str) for key in ("sha", "subject")
            ):
                problems.append(f"setup.world.commits[{at}]: expected sha and subject strings")
    mocks = setup.get("mocks", {})
    if isinstance(mocks, Mapping):
        problems += [f"setup.mocks.{problem}" for problem in mock_problems(mocks)]
    else:
        problems.append("setup.mocks: expected an object keyed by tool name")
    for at, mock in enumerate(_list(problems, "setup.shellMocks", setup.get("shellMocks", []))):
        where = f"setup.shellMocks[{at}]"
        if _keys(problems, where, mock, *_SHELL_MOCK_KEYS):
            _regex(problems, f"{where}.match", mock["match"])
            _string(problems, f"{where}.output", mock["output"])


def _expect_problems(problems: list[str], expect: Any) -> None:
    if not _keys(problems, "expect", expect, *_EXPECT_KEYS):
        return
    if not expect:
        problems.append("expect: has no check, so the case cannot fail")
    for key in _CALL_LISTS:
        for at, entry in enumerate(_list(problems, f"expect.{key}", expect.get(key, []))):
            where = f"expect.{key}[{at}]"
            if not _keys(problems, where, entry, *_EXPECTED_CALL_KEYS):
                continue
            _string(problems, f"{where}.tool", entry["tool"], filled=True)
            if not isinstance(entry.get("args", {}), Mapping):
                problems.append(f"{where}.args: expected an object")
            else:
                _arg_regexes(problems, f"{where}.args", entry.get("args", {}))
    for key in _TOOL_LISTS:
        for at, tool in enumerate(_list(problems, f"expect.{key}", expect.get(key, []))):
            _string(problems, f"expect.{key}[{at}]", tool, filled=True)
    for key in _TOOL_COUNTS:
        counts = expect.get(key, {})
        if not isinstance(counts, Mapping):
            problems.append(f"expect.{key}: expected an object of tool name to count")
            continue
        for tool, count in counts.items():
            if not _is_count(count, least=0):
                problems.append(f"expect.{key}.{tool}: expected a whole number, 0 or more")
    if EVERY_TOOL in (expect.get("minCalls") or {}):
        problems.append(f'expect.minCalls: "{EVERY_TOOL}" is only a maxCalls key')
    if "endsTurnAfter" in expect:
        _string(problems, "expect.endsTurnAfter", expect["endsTurnAfter"], filled=True)
    for key in _REGEX_LISTS:
        for at, pattern in enumerate(_list(problems, f"expect.{key}", expect.get(key, []))):
            _regex(problems, f"expect.{key}[{at}]", pattern)
    for at, url in enumerate(_list(problems, "expect.linked", expect.get("linked", []))):
        _string(problems, f"expect.linked[{at}]", url, filled=True)
        _arg_regexes(problems, f"expect.linked[{at}]", url)


def _arg_regexes(problems: list[str], where: str, value: Any) -> None:
    if isinstance(value, str) and value.startswith("re:"):
        _regex(problems, where, value[3:])
    elif isinstance(value, Mapping):
        for key, item in value.items():
            _arg_regexes(problems, f"{where}.{key}", item)
    elif isinstance(value, list):
        for at, item in enumerate(value):
            _arg_regexes(problems, f"{where}[{at}]", item)


def _keys(problems: list[str], where: str, value: Any, required: set[str], optional: set[str]) -> bool:
    if not isinstance(value, Mapping):
        problems.append(f"{where}: expected an object")
        return False
    missing = sorted(required - value.keys())
    unknown = sorted(value.keys() - required - optional)
    problems += [f"{where}: missing {key}" for key in missing]
    problems += [f"{where}: unknown key {key}" for key in unknown]
    return not missing


def _list(problems: list[str], where: str, value: Any) -> list[Any]:
    if isinstance(value, list):
        return value
    problems.append(f"{where}: expected a list")
    return []


def _string(problems: list[str], where: str, value: Any, *, filled: bool = False) -> None:
    if not isinstance(value, str):
        problems.append(f"{where}: expected a string")
    elif filled and not value.strip():
        problems.append(f"{where}: is empty")


def _one_of(problems: list[str], where: str, value: Any, allowed: Sequence[str]) -> None:
    if value not in allowed:
        problems.append(f"{where}: expected one of {', '.join(allowed)}")


def _regex(problems: list[str], where: str, pattern: Any) -> None:
    if not isinstance(pattern, str):
        problems.append(f"{where}: expected a regex string")
        return
    try:
        re.compile(pattern)
    except re.error as error:
        problems.append(f"{where}: /{pattern}/ does not compile: {error}")


def _is_count(value: Any, *, least: int) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and value >= least
