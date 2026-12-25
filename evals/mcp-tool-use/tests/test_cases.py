from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
from support import SURFACE, case, write_lines

from tcode_evals.cases import CaseError, lint_against_surface, load_cases, select_cases
from tcode_evals.surface import Surface


def with_expect(**expect: Any) -> dict[str, Any]:
    return case(expect=expect)


def with_setup(**setup: Any) -> dict[str, Any]:
    return case(setup={"role": "top", **setup})


NATIVE = {"claude": frozenset({"Bash", "ToolSearch"}), "codex": frozenset({"Bash"})}


def lint(*cases: dict[str, Any], exclude: frozenset[str] = frozenset()) -> list[str]:
    return lint_against_surface(cases, Surface.from_json(SURFACE), exclude, native=NATIVE)


def test_reads_one_case_per_line_and_skips_blank_and_comment_lines(tmp_path: Path) -> None:
    file = tmp_path / "threads.ndjson"
    file.write_text(
        "\n".join(
            [
                "// cases about starting threads",
                json.dumps(case("first")),
                "",
                "  // a guard",
                json.dumps(case("second", kind="guard")),
                "",
            ]
        ),
        encoding="utf-8",
    )
    assert [loaded["id"] for loaded in load_cases([file])] == ["first", "second"]


@pytest.mark.parametrize(
    ("broken", "where"),
    [
        (case(kind="regression"), "kind"),
        (case(surprise=1), "case: unknown key surprise"),
        ({key: value for key, value in case().items() if key != "origin"}, "case: missing origin"),
        (case(origin="t3"), "origin"),
        (case(id="has space"), "id"),
        (case(maxSteps=0), "maxSteps"),
        (with_setup(role="native-subagent"), "setup.role"),
        (with_setup(harness="opencode"), "setup.harness"),
        (with_setup(files={}), "setup: unknown key files"),
        (with_setup(shellMocks=[{"match": "gh pr (", "output": ""}]), "setup.shellMocks[0].match"),
        (with_setup(mocks={"start_thread": {"$byArgs": []}}), "setup.mocks.start_thread"),
        (with_setup(mocks={"start_thread": {"$error": 404}}), "setup.mocks.start_thread"),
        (with_setup(mocks={"start_thread": {"$sequence": []}}), "setup.mocks.start_thread"),
        (
            with_setup(mocks={"start_thread": {"$sequence": [{"$sequence": ["default"]}]}}),
            "setup.mocks.start_thread",
        ),
        (
            with_setup(priorTurns=[{"role": "assistant", "toolCalls": [{"tool": "Bash", "result": ""}]}]),
            "setup.priorTurns[0].toolCalls[0]: missing input",
        ),
        (with_expect(), "expect"),
        (with_expect(anyOf=[]), "expect: unknown key anyOf"),
        (with_expect(calls=[{"tool": "start_thread", "success": True}]), "expect.calls[0]: unknown key success"),
        (with_expect(calls=[{"tool": "start_thread", "args": {"title": "re:("}}]), "expect.calls[0].args.title"),
        (with_expect(textMust=["ok", "(unclosed"]), "expect.textMust[1]"),
        (with_expect(shellMustNot=["[z-a]"]), "expect.shellMustNot[0]"),
        (with_expect(maxCalls={"start_thread": -1}), "expect.maxCalls.start_thread"),
        (with_expect(minCalls={"*": 1}), "expect.minCalls"),
    ],
)
def test_rejects_a_case_outside_the_schema_and_says_where(
    tmp_path: Path, broken: dict[str, Any], where: str
) -> None:
    file = write_lines(tmp_path / "cases.ndjson", [case("fine"), broken])
    with pytest.raises(CaseError) as refused:
        load_cases([file])
    assert len(refused.value.problems) == 1
    assert refused.value.problems[0].startswith("cases.ndjson:2")
    assert f": {where}" in refused.value.problems[0]


def test_rejects_an_id_used_twice_and_a_line_that_is_not_json(tmp_path: Path) -> None:
    first = write_lines(tmp_path / "a.ndjson", [case("shared")])
    second = tmp_path / "b.ndjson"
    second.write_text(f"{json.dumps(case('shared'))}\n{{not json\n", encoding="utf-8")
    with pytest.raises(CaseError) as refused:
        load_cases([first, second])
    assert [problem.split(": ")[0] for problem in refused.value.problems] == [
        "b.ndjson:1 (shared)",
        "b.ndjson:2",
    ]
    assert "a.ndjson:1" in refused.value.problems[0]


def test_the_cases_in_this_repository_follow_the_schema() -> None:
    try:
        load_cases()
        problems: list[str] = []
    except CaseError as refused:
        problems = refused.problems
    assert problems == []


def test_selects_by_id_kind_area_and_the_harness_a_case_is_pinned_to() -> None:
    cases = [
        case("a"),
        case("b", kind="guard", area="pull-requests"),
        case("c", setup={"role": "top", "harness": "codex"}),
    ]

    def picked(**by: Any) -> list[str]:
        return [chosen["id"] for chosen in select_cases(cases, **by)]

    assert picked(harness="claude") == ["a", "b"]
    assert picked(harness="codex") == ["a", "b", "c"]
    assert picked(harness="claude", ids=["b", "c"]) == ["b"]
    assert picked(harness="claude", kinds=["guard"]) == ["b"]
    assert picked(harness="claude", areas=["threads"]) == ["a"]
    with pytest.raises(CaseError):
        select_cases(cases, harness="claude", ids=["missing"])


@pytest.mark.parametrize(
    "drifted",
    [
        with_expect(calls=[{"tool": "start_thread|launch_thread"}]),
        with_expect(callsMustNot=[{"tool": "launch_thread"}]),
        with_expect(notCalls=["launch_thread"]),
        with_expect(order=["start_thread", "launch_thread"]),
        with_expect(minCalls={"launch_thread": 1}),
        with_expect(maxCalls={"launch_thread": 1, "*": 3}),
        with_expect(endsTurnAfter="launch_thread"),
        case(setup={"role": "top", "mocks": {"launch_thread": {"ok": True}}}),
        case(
            setup={
                "role": "top",
                "priorTurns": [
                    {"role": "assistant", "toolCalls": [{"tool": "launch_thread", "input": {}, "result": {}}]}
                ],
            }
        ),
    ],
)
def test_lint_catches_a_tool_the_surface_no_longer_has(drifted: dict[str, Any]) -> None:
    problems = lint(drifted)
    assert len(problems) == 1
    assert "launch_thread" in problems[0] and problems[0].startswith("starts-a-thread: ")


def test_lint_knows_native_tools_by_the_harness_a_case_runs_on() -> None:
    uses_tool_search = {"notCalls": ["ToolSearch"], "calls": [{"tool": "Bash"}]}
    assert lint(case(expect=uses_tool_search)) == []
    assert lint(case(expect=uses_tool_search, setup={"role": "top", "harness": "claude"})) == []
    pinned = lint(case(expect=uses_tool_search, setup={"role": "top", "harness": "codex"}))
    assert len(pinned) == 1 and "ToolSearch" in pinned[0]
    unserved = lint(case(expect=uses_tool_search, setup={"role": "top", "harness": "pi"}))
    assert len(unserved) == 1 and "setup.harness" in unserved[0]


def test_lint_reads_the_variant_a_role_gets_and_leaves_out_excluded_servers() -> None:
    reports = {"calls": [{"tool": "report_result"}]}
    assert len(lint(case(expect=reports))) == 1
    assert lint(case(expect=reports, setup={"role": "delegated-child"})) == []
    assert len(lint(case(setup={"role": "delegated-child"}))) == 1
    captures = case(expect={"notCalls": ["screenshot"]})
    assert lint(captures) == []
    assert len(lint(captures, exclude=frozenset({"tcode_computer_use"}))) == 1


@pytest.mark.parametrize(
    ("tool", "args", "unknown"),
    [
        ("start_thread", {"message": "~review", "subagent": True}, []),
        ("start_thread", {"options.reasoningEffort": "high", "options": {"acp:model": "x"}}, []),
        ("start_thread", {"mesage": "~review"}, ["mesage"]),
        ("start_thread", {"message.text": "~review"}, ["message.text"]),
        ("update_threads", {"changes": [{"thread_id": "t1", "op": "settle"}]}, []),
        ("update_threads", {"changes": [{"op": {"rename": {"title": "~new"}}}]}, []),
        ("update_threads", {"changes": [{"op.rename.title": "~new"}]}, []),
        ("update_threads", {"changes": [{"op": {"rename": {"name": "~new"}}}]}, ["changes[].op.rename.name"]),
        ("update_threads", {"changes": [{"thread": "t1"}]}, ["changes[].thread"]),
        ("update_threads", {"changes.thread_id": "t1"}, ["changes.thread_id"]),
        ("link_pull_request", {"url": "~/pull/124", "number": ">=1"}, []),
        ("link_pull_request", {"host": "github.com"}, ["host"]),
        ("link_pull_request|start_thread", {"url": "~/pull/124"}, ["url"]),
        ("Bash", {"command": "~gh pr create"}, []),
    ],
)
def test_lint_checks_expected_args_against_the_tools_input_schema(
    tool: str, args: dict[str, Any], unknown: list[str]
) -> None:
    for key in ("calls", "callsMustNot"):
        problems = lint(case(expect={key: [{"tool": tool, "args": args}]}))
        assert [problem.rsplit(" ", 1)[-1] for problem in problems] == unknown
        assert all(f"expect.{key}[0].args" in problem for problem in problems)


def test_a_mock_may_fail_a_call_or_answer_each_call_in_turn(tmp_path: Path) -> None:
    mocks = {
        "start_thread": {"$error": "refused: the provider is offline"},
        "link_pull_request": {"$sequence": [{"$error": "timed out"}, "default", {"linked": True}]},
        "Agent": "The agent finished.",
    }
    file = write_lines(tmp_path / "cases.ndjson", [with_setup(mocks=mocks)])
    assert load_cases([file])[0]["setup"]["mocks"] == mocks
