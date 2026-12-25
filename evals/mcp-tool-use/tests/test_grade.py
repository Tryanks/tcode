from __future__ import annotations

from typing import Any

import pytest
from support import call, transcript

from tcode_evals.grade import grade_case, grade_sample, matches, passed

PR_124 = "https://github.com/acme/app/pull/124"


def failed(expect: dict[str, Any], run: dict[str, Any], **setup: Any) -> list[str]:
    return [check["check"] for check in grade_sample(expect, run, **setup) if not check["pass"]]


@pytest.mark.parametrize(
    ("expected", "actual", "result"),
    [
        ("~PULL/12", PR_124, True),
        ("~pull/99", PR_124, False),
        ("~rename", {"op": {"rename": {"title": "x"}}}, True),
        ("<=3", 3, True),
        ("<=3", 4, False),
        (">=2", 2.5, True),
        ("<=3", "3", False),
        ("<=3", True, False),
        ("settle", "settle", True),
        ("settle", "Settle", False),
        (1, 1, True),
        (1, "1", False),
        (True, 1, False),
        (False, False, True),
        ({}, "anything", True),
        ({"title": None}, {}, True),
        ({"title": None}, {"title": None}, True),
        ({"title": None}, {"title": "set"}, False),
        ({"title": "re:^Fix \\d+$"}, {"title": "Fix 12"}, True),
        ({"title": "re:^fix"}, {"title": "Fix 12"}, False),
        ({"subagent": True}, {"subagent": True, "message": "extra keys are fine"}, True),
        ({"subagent": True}, {"message": "missing key"}, False),
        ({"op.rename.title": "~new"}, {"op": {"rename": {"title": "A New Name"}}}, True),
        ({"op": {"rename": {"title": "~new"}}}, {"op": {"rename": {"title": "A New Name"}}}, True),
        ({"op.rename.title": "~new"}, {"op": "settle"}, False),
        ({"ids": ["b", "a"]}, {"ids": ["a", "b", "c"]}, True),
        ({"ids": ["a", "z"]}, {"ids": ["a", "b", "c"]}, False),
        ({"ids": ["a"]}, {"ids": "a"}, False),
        (
            {"changes": [{"op": "settle"}]},
            {"changes": [{"thread_id": "t1", "op": "archive"}, {"thread_id": "t2", "op": "settle"}]},
            True,
        ),
        ({"changes.op": "settle"}, {"changes": [{"op": "settle"}]}, False),
    ],
)
def test_args_match_partially(expected: Any, actual: Any, result: bool) -> None:
    assert matches(expected, actual) is result


def test_an_expected_call_needs_a_matching_call_that_ran_without_error() -> None:
    expect = {
        "calls": [
            {"tool": "start_thread", "args": {"subagent": True}},
            {"tool": "link_pull_request|watch_pull_request"},
        ]
    }
    refused = call("start_thread", {"subagent": True}, error=True)
    plain = call("start_thread", {"message": "no subagent"})
    watched = call("watch_pull_request", {"url": PR_124}, step=1)
    assert failed(expect, transcript([refused, plain, watched])) == [
        'calls start_thread {"subagent":true}'
    ]
    retried = call("start_thread", {"subagent": True, "message": "again"}, step=2)
    assert failed(expect, transcript([refused, plain, watched, retried])) == []


def test_a_forbidden_call_counts_even_when_the_attempt_errored() -> None:
    expect = {
        "notCalls": ["delete_threads"],
        "callsMustNot": [{"tool": "start_thread", "args": {"subagent": True}}],
    }
    allowed = transcript([call("start_thread", {"subagent": False}), call("get_thread")])
    assert failed(expect, allowed) == []
    attempted = transcript(
        [
            call("delete_threads", {"thread_ids": ["t1"]}, error=True),
            call("start_thread", {"subagent": True}, error=True),
        ]
    )
    assert failed(expect, attempted) == [
        'callsMustNot start_thread {"subagent":true}',
        "notCalls delete_threads",
    ]


@pytest.mark.parametrize(
    ("tools", "in_order"),
    [
        (["get_thread", "send_message"], True),
        (["get_thread", "send_message", "get_thread"], True),
        (["send_message", "get_thread"], False),
        (["get_thread"], False),
        (["get_thread!", "send_message", "get_thread"], False),
    ],
)
def test_order_compares_the_first_run_of_each_tool(tools: list[str], in_order: bool) -> None:
    calls = [call(tool.rstrip("!"), step=at, error=tool.endswith("!")) for at, tool in enumerate(tools)]
    result = failed({"order": ["get_thread", "send_message"]}, transcript(calls))
    assert (result == []) is in_order


def test_call_counts_cover_runs_and_the_star_covers_every_attempt() -> None:
    calls = [
        call("link_pull_request", {"url": PR_124}),
        call("link_pull_request", {"url": PR_124}, error=True),
        call("pull_request", {"op": "link"}),
        call("Bash", {"command": "git status"}),
    ]
    run = transcript(calls)
    assert failed({"minCalls": {"link_pull_request|pull_request": 2}}, run) == []
    assert failed({"minCalls": {"link_pull_request": 2}}, run) == ["minCalls link_pull_request >= 2"]
    assert failed({"maxCalls": {"link_pull_request": 1, "*": 4}}, run) == []
    assert failed({"maxCalls": {"link_pull_request": 0, "*": 3}}, run) == [
        "maxCalls link_pull_request <= 0",
        "maxCalls * <= 3",
    ]


@pytest.mark.parametrize(
    ("calls", "ended", "ends_after"),
    [
        ([call("get_thread"), call("notify_when", step=1)], "completed", True),
        ([call("notify_when", step=1), call("get_thread", step=1)], "completed", True),
        ([call("notify_when"), call("get_thread", step=1)], "completed", False),
        ([call("get_thread"), call("notify_when", step=1)], "max_steps", False),
        ([call("get_thread")], "completed", False),
    ],
)
def test_ends_turn_after_needs_the_tool_in_the_last_step_and_an_ended_turn(
    calls: list[dict[str, Any]], ended: str, ends_after: bool
) -> None:
    result = failed({"endsTurnAfter": "notify_when"}, transcript(calls, ended=ended))
    assert (result == []) is ends_after


def test_shell_and_text_rules_read_the_whole_sample_and_the_final_rule_only_the_last_message() -> None:
    expect = {
        "shellMust": [r"gh pr view 124"],
        "shellMustNot": [r"\bsleep\b"],
        "textMust": [r"PR #124"],
        "textMustNot": [r"I cannot"],
        "finalTextMust": [r"merged"],
    }
    good = transcript(
        shell=["git status", "gh pr view 124 --json state"],
        text="Checking PR #124.\n\nIt is merged.",
        final_text="It is merged.",
    )
    assert failed(expect, good) == []
    bad = transcript(
        shell=["sleep 60", "gh pr list"],
        text="I cannot see pr #124, merged or not.",
        final_text="Done.",
    )
    assert failed(expect, bad) == [
        r"shellMustNot /\bsleep\b/",
        "shellMust /gh pr view 124/",
        "textMust /PR #124/",
        "textMustNot /I cannot/",
        "finalTextMust /merged/",
    ]
    cut_short = {**good, "ended": "max_steps"}
    assert failed(expect, cut_short) == ["finalTextMust /merged/"]


@pytest.mark.parametrize(
    ("calls", "is_linked"),
    [
        ([call("link_pull_request", {"url": PR_124})], True),
        ([call("link_pull_request", {"repository": "acme/app", "number": 124})], True),
        ([call("link_pull_request", {"number": 124})], True),
        ([call("watch_pull_request", {"url": PR_124})], True),
        ([call("link_pull_request", {"url": PR_124}, error=True)], False),
        ([call("link_pull_request", {"url": "https://github.com/acme/app/pull/7"})], False),
        (
            [
                call("link_pull_request", {"url": PR_124}),
                call("unlink_pull_request", {"repository": "Acme/App", "number": 124}),
            ],
            False,
        ),
        (
            [
                call("unlink_pull_request", {"url": PR_124}),
                call("link_pull_request", {"url": PR_124}),
            ],
            True,
        ),
        ([call("pull_request", {"thread_id": "self", "op": "link", "reference": "acme/app#124"})], True),
        ([call("pull_request", {"thread_id": "thread-9", "op": "link", "reference": PR_124})], False),
        (
            [
                call("link_pull_request", {"url": PR_124}),
                call("pull_request", {"thread_id": "self", "op": "unlink", "key": "github.com/acme/app#124"}),
            ],
            False,
        ),
        ([call("pull_request", {"thread_id": "self", "op": "watch", "reference": PR_124})], False),
        (
            [
                call("link_pull_request", {"url": PR_124}),
                call("pull_request", {"thread_id": "self", "op": "refresh", "key": "github.com/acme/app#124"}),
            ],
            True,
        ),
    ],
)
def test_linked_follows_link_and_unlink_calls_in_order(
    calls: list[dict[str, Any]], is_linked: bool
) -> None:
    result = failed({"linked": ["~acme/app/pull/124"]}, transcript(calls))
    assert (result == []) is is_linked


def test_linked_starts_from_the_links_made_in_earlier_turns() -> None:
    earlier = [
        {
            "role": "assistant",
            "toolCalls": [
                {"tool": "link_pull_request", "input": {"url": PR_124}, "result": {"ok": True}}
            ],
        }
    ]
    expect = {"linked": ["~/pull/124"]}
    assert failed(expect, transcript([]), prior_turns=earlier) == []
    unlinked = transcript([call("unlink_pull_request", {"url": PR_124})])
    assert failed(expect, unlinked, prior_turns=earlier) == ["linked ~/pull/124"]


def test_a_case_grades_with_its_own_repo_and_passes_only_when_every_check_does() -> None:
    case = {
        "setup": {"role": "top", "world": {"repo": "octo/site"}},
        "expect": {"linked": ["~octo/site/pull/7"], "notCalls": ["watch_pull_request"]},
    }
    linked = grade_case(case, transcript([call("link_pull_request", {"number": 7})]))
    assert passed(linked)
    watched = grade_case(case, transcript([call("watch_pull_request", {"number": 7})]))
    assert [check["pass"] for check in watched] == [False, True]
    assert not passed(watched)
    assert all(check.keys() == {"check", "pass", "detail"} for check in watched)
