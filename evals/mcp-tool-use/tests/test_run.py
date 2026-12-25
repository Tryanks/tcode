from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
from support import (
    FAIL,
    PASS,
    REFUSAL,
    SURFACE,
    TIMEOUT,
    ScriptedLauncher,
    case,
    transcript,
    write_lines,
)

from tcode_evals import run
from tcode_evals.surface import Surface

CRASH = RuntimeError("claude is not installed")
ROW_FIELDS = {
    "case",
    "kind",
    "area",
    "model",
    "harness",
    "sample",
    "pass",
    "failed",
    "ended",
    "error",
    "usage",
    "duration_s",
    "surface_sha256",
    "commit",
}


class Eval:
    def __init__(self, directory: Path):
        directory.mkdir(parents=True, exist_ok=True)
        self.directory = directory
        self.out = directory / "out"
        self.surface_file = directory / "surface.json"
        self.surface_file.write_text(json.dumps(SURFACE), encoding="utf-8")
        self.spent: dict[str, Any] = {}

    def run(
        self, cases: list[dict[str, Any]], script: dict[str, list[Any]], *flags: str
    ) -> tuple[int, ScriptedLauncher]:
        launcher = ScriptedLauncher(script, self.spent)
        args = run.build_parser().parse_args(
            [
                "--surface",
                str(self.surface_file),
                "--model",
                "model-under-test",
                "--out",
                str(self.out),
                *flags,
            ]
        )
        return run.run(args, cases, Surface.load(self.surface_file), launcher), launcher

    def command(
        self,
        monkeypatch: pytest.MonkeyPatch,
        cases: list[dict[str, Any]],
        script: dict[str, list[Any]],
    ) -> tuple[list[str], ScriptedLauncher]:
        launcher = ScriptedLauncher(script)

        def scripted(harness: str) -> ScriptedLauncher:
            return launcher

        monkeypatch.setattr(run, "get_launcher", scripted)
        file = write_lines(self.directory / "cases.ndjson", cases)
        argv = [
            "--surface",
            str(self.surface_file),
            "--cases",
            str(file),
            "--model",
            "model-under-test",
            "--out",
            str(self.out),
        ]
        return argv, launcher

    def baseline(self, verdicts: dict[str, list[bool | None]]) -> str:
        rows = [
            {
                "case": name,
                "sample": sample,
                "pass": verdict,
                "error": None if verdict is not None else {"kind": "timeout", "detail": "slow"},
            }
            for name, samples in verdicts.items()
            for sample, verdict in enumerate(samples)
        ]
        return str(write_lines(self.directory / "baseline.jsonl", rows))

    @property
    def rows(self) -> list[dict[str, Any]]:
        lines = (self.out / run.RESULTS_FILE).read_text(encoding="utf-8").splitlines()
        return [json.loads(line) for line in lines]

    @property
    def summary(self) -> dict[str, Any]:
        return json.loads((self.out / run.SUMMARY_JSON_FILE).read_text(encoding="utf-8"))


@pytest.fixture
def evaluation(tmp_path: Path) -> Eval:
    return Eval(tmp_path)


@pytest.mark.parametrize(
    ("flags", "script", "launched"),
    [
        ((), [PASS, PASS], 2),
        ((), [FAIL, FAIL], 2),
        ((), [PASS, FAIL, PASS], 3),
        ((), [TIMEOUT, PASS, PASS], 3),
        ((), [TIMEOUT, FAIL], 2),
        (("--samples", "2"), [PASS, FAIL], 2),
        (("--samples", "3"), [PASS, PASS, PASS], 3),
        (("--samples", "1"), [FAIL], 1),
    ],
)
def test_two_samples_run_and_a_third_only_settles_a_disagreement(
    evaluation: Eval, flags: tuple[str, ...], script: list[Any], launched: int
) -> None:
    _, launcher = evaluation.run([case("only")], {"only": script}, *flags)
    assert sorted(launcher.launched) == [("only", sample) for sample in range(launched)]


def test_errored_samples_are_recorded_apart_and_left_out_of_every_pass_rate(evaluation: Eval) -> None:
    cases = [case("graded"), case("lost", kind="guard", area="pull-requests")]
    script = {"graded": [PASS, TIMEOUT, PASS], "lost": [REFUSAL, CRASH]}
    code, _ = evaluation.run(cases, script, "--concurrency", "1")
    assert code == run.EXIT_OK
    by_sample = {(row["case"], row["sample"]): row for row in evaluation.rows}
    assert by_sample["graded", 1]["pass"] is None
    assert by_sample["graded", 1]["error"]["kind"] == "timeout"
    assert by_sample["lost", 0]["error"]["kind"] == "refusal"
    assert by_sample["lost", 1]["error"]["kind"] == "harness"
    assert "claude is not installed" in by_sample["lost", 1]["error"]["detail"]
    summary = evaluation.summary
    assert summary["samples"] == {
        "run": 5,
        "graded": 2,
        "passed": 2,
        "pass_rate": 1.0,
        "errored": 3,
        "errors": {"timeout": 1, "refusal": 1, "harness": 1},
    }
    assert summary["cases"] == {"selected": 2, "run": 2, "graded": 1, "passing": 1, "ungraded": 1}
    lost = next(entry for entry in summary["by_case"] if entry["case"] == "lost")
    assert (lost["passing"], lost["pass_rate"], lost["errored"]) == (None, None, 2)


def test_only_a_sample_that_ended_its_turn_or_ran_out_of_steps_is_graded(evaluation: Eval) -> None:
    calls = PASS["calls"]
    script = [
        transcript(calls, ended="timeout"),
        transcript(calls, ended="error"),
        transcript(calls, ended="max_steps"),
    ]
    evaluation.run([case("only")], {"only": script}, "--samples", "3")
    verdicts = {row["sample"]: (row["pass"], row["error"] and row["error"]["kind"]) for row in evaluation.rows}
    assert verdicts == {0: (None, "timeout"), 1: (None, "harness"), 2: (True, None)}


def test_a_run_whose_first_samples_all_error_stops_before_spending_more(evaluation: Eval) -> None:
    names = ("a", "b", "c", "d")
    code, launcher = evaluation.run([case(name) for name in names], {name: [CRASH, CRASH] for name in names})
    assert code == run.EXIT_BROKEN_SETUP
    assert len(launcher.launched) == run.SETUP_PROBE_SAMPLES
    assert len(evaluation.rows) == run.SETUP_PROBE_SAMPLES
    assert evaluation.summary["stopped"] == run.STOPPED_ERRORS


def test_early_errors_do_not_stop_a_run_once_a_sample_is_graded(evaluation: Eval) -> None:
    names = ("a", "b", "c")
    script = {"a": [CRASH, CRASH], "b": [PASS, PASS], "c": [PASS, PASS]}
    code, launcher = evaluation.run([case(name) for name in names], script, "--concurrency", "1")
    assert code == run.EXIT_OK
    assert len(launcher.launched) == 6


def test_stop_on_regression_runs_solid_baseline_cases_first_and_stops_at_the_first_one_lost(
    evaluation: Eval,
) -> None:
    names = ("failing", "flaky", "solid-1", "new", "solid-2")
    baseline = evaluation.baseline(
        {
            "failing": [False, False],
            "flaky": [True, False, True],
            "solid-1": [True, True],
            "solid-2": [True, True],
        }
    )
    script = {name: [PASS, PASS] for name in names} | {"solid-2": [FAIL, FAIL]}
    flags = ("--baseline", baseline, "--stop-on-regression", "--concurrency", "1")
    code, launcher = evaluation.run([case(name) for name in names], script, *flags)
    assert code == run.EXIT_FAILED
    assert launcher.launched == [("solid-1", 0), ("solid-1", 1), ("solid-2", 0), ("solid-2", 1)]
    summary = evaluation.summary
    assert summary["regressions"] == ["solid-2"]
    assert summary["stopped"] == run.STOPPED_REGRESSIONS
    assert summary["cases"]["run"] == 2


@pytest.mark.parametrize(
    ("now", "budget", "regressions", "code"),
    [
        ({"flaky": [FAIL, FAIL]}, "0", [], run.EXIT_OK),
        ({"solid-1": [TIMEOUT, TIMEOUT]}, "0", [], run.EXIT_OK),
        ({"solid-1": [PASS, FAIL, PASS]}, "0", [], run.EXIT_OK),
        ({"solid-1": [PASS, FAIL, FAIL]}, "1", ["solid-1"], run.EXIT_OK),
        (
            {"solid-1": [FAIL, FAIL], "solid-2": [FAIL, FAIL]},
            "1",
            ["solid-1", "solid-2"],
            run.EXIT_FAILED,
        ),
    ],
)
def test_only_a_case_that_passed_every_baseline_sample_can_stop_a_run_once_over_budget(
    evaluation: Eval, now: dict[str, list[Any]], budget: str, regressions: list[str], code: int
) -> None:
    names = ("solid-1", "solid-2", "flaky", "last")
    baseline = evaluation.baseline(
        {"solid-1": [True, True], "solid-2": [True, True], "flaky": [True, False, True]}
    )
    script = {name: [PASS, PASS] for name in names} | now
    flags = ("--baseline", baseline, "--stop-on-regression", "--regression-budget", budget)
    finished, launcher = evaluation.run(
        [case(name) for name in names], script, *flags, "--concurrency", "1"
    )
    assert finished == code
    assert evaluation.summary["regressions"] == regressions
    assert (("last", 0) in launcher.launched) is (code == run.EXIT_OK)


def test_the_summary_sorts_cases_against_the_baseline(evaluation: Eval) -> None:
    baseline = evaluation.baseline(
        {
            "was-solid": [True, True],
            "was-flaky": [True, False, True],
            "was-failing": [False, False],
            "stays-failing": [False, True, False],
            "stays-passing": [True, True],
            "never-graded": [None, None],
        }
    )
    script = {
        "was-solid": [FAIL, FAIL],
        "was-flaky": [PASS, FAIL, FAIL],
        "was-failing": [PASS, PASS],
        "stays-failing": [FAIL, FAIL],
        "stays-passing": [PASS, FAIL, PASS],
        "never-graded": [PASS, PASS],
        "times-out": [TIMEOUT, TIMEOUT],
    }
    code, _ = evaluation.run([case(name) for name in script], script, "--baseline", baseline)
    assert code == run.EXIT_OK
    assert evaluation.summary["baseline"] == {
        "fixed": ["was-failing"],
        "regressed": ["was-solid"],
        "still_failing": ["stays-failing"],
        "flaky": ["was-flaky"],
        "still_passing": ["stays-passing"],
        "new": ["never-graded"],
        "ungraded": ["times-out"],
    }


def test_a_case_passes_when_more_than_half_of_its_graded_samples_pass(evaluation: Eval) -> None:
    cases = [
        case("two-of-three"),
        case("one-of-three", kind="guard"),
        case("both", kind="control", area="pull-requests"),
    ]
    script = {
        "two-of-three": [PASS, FAIL, PASS],
        "one-of-three": [FAIL, PASS, FAIL],
        "both": [PASS, PASS],
    }
    evaluation.run(cases, script)
    summary = evaluation.summary
    assert {entry["case"]: entry["passing"] for entry in summary["by_case"]} == {
        "two-of-three": True,
        "one-of-three": False,
        "both": True,
    }
    assert summary["cases"]["passing"] == 2
    groups = {
        table: {
            entry["group"]: (entry["passed"], entry["graded"], entry["cases_passing"], entry["cases"])
            for entry in summary[table]
        }
        for table in ("by_kind", "by_area")
    }
    assert groups == {
        "by_kind": {"bad": (2, 3, 1, 1), "control": (2, 2, 1, 1), "guard": (1, 3, 0, 1)},
        "by_area": {"pull-requests": (2, 2, 1, 1), "threads": (3, 6, 1, 2)},
    }
    halved = Eval(evaluation.directory / "halved")
    halved.run([case("one-of-two")], {"one-of-two": [PASS, FAIL]}, "--samples", "2")
    assert halved.summary["by_case"][0]["passing"] is False


def test_each_sample_gets_a_row_and_the_summaries_total_what_the_rows_hold(evaluation: Eval) -> None:
    code, _ = evaluation.run([case("only")], {"only": [PASS, FAIL, PASS]}, "--effort", "low")
    assert code == run.EXIT_OK
    rows = evaluation.rows
    assert len(rows) == 3
    assert all(row.keys() >= ROW_FIELDS for row in rows)
    failing = next(row for row in rows if not row["pass"])
    assert failing["failed"] == ["calls start_thread"]
    assert (failing["model"], failing["effort"], failing["ended"]) == (
        "model-under-test",
        "low",
        "completed",
    )
    summary = evaluation.summary
    assert summary["usage"] == {
        "input_tokens": 300,
        "output_tokens": 30,
        "cache_read": 3000,
        "cache_write": 0,
        "cost_usd": pytest.approx(0.03),
        "priced_samples": 3,
    }
    assert summary["seconds"]["samples"] == 6.0
    assert summary["context"]["default_thread"]["tools"] == 4
    report = (evaluation.out / run.SUMMARY_FILE).read_text(encoding="utf-8")
    assert "only" in report and rows[0]["surface_sha256"][:12] in report


def test_what_the_shell_simulator_spent_is_reported_beside_the_model_and_in_the_run_cost(
    evaluation: Eval,
) -> None:
    evaluation.spent = {"shell_simulator": {"model": "cheap", "model_calls": 4, "cost_usd": 0.005}}
    evaluation.run([case("only")], {"only": [PASS, PASS]})
    summary = evaluation.summary
    assert summary["usage"]["cost_usd"] == pytest.approx(0.02)
    assert summary["overhead"] == evaluation.spent
    assert summary["cost_usd_with_overhead"] == pytest.approx(0.025)
    report = (evaluation.out / run.SUMMARY_FILE).read_text(encoding="utf-8")
    assert "shell simulator: model cheap, model calls 4, cost usd 0.0050" in report
    assert "$0.0250" in report


def test_an_earlier_run_in_the_out_directory_is_not_overwritten(evaluation: Eval) -> None:
    evaluation.run([case("only")], {"only": [PASS, PASS]})
    before = (evaluation.out / run.RESULTS_FILE).read_bytes()
    with pytest.raises(run.Refusal):
        evaluation.run([case("only")], {"only": [FAIL, FAIL]})
    assert (evaluation.out / run.RESULTS_FILE).read_bytes() == before


def test_max_steps_fills_in_only_for_a_case_without_its_own(evaluation: Eval) -> None:
    cases = [case("plain"), case("budgeted", maxSteps=4)]
    script = {"plain": [PASS, PASS], "budgeted": [PASS, PASS]}
    _, launcher = evaluation.run(cases, script, "--max-steps", "9")
    assert {seen["id"]: seen["maxSteps"] for seen in launcher.cases} == {"plain": 9, "budgeted": 4}
    unset = Eval(evaluation.directory / "unset")
    _, launcher = unset.run(cases, script)
    assert {seen["id"]: seen.get("maxSteps") for seen in launcher.cases} == {
        "plain": None,
        "budgeted": 4,
    }


def test_ci_refuses_a_model_run_and_starts_nothing(
    evaluation: Eval, monkeypatch: pytest.MonkeyPatch
) -> None:
    argv, launcher = evaluation.command(monkeypatch, [case("only")], {"only": [PASS, PASS]})
    monkeypatch.setenv("CI", "true")
    assert run.main(argv) == run.EXIT_FAILED
    assert launcher.launched == [] and not evaluation.out.exists()
    monkeypatch.delenv("CI")
    assert run.main(argv) == run.EXIT_OK
    assert sorted(launcher.launched) == [("only", 0), ("only", 1)]


def test_a_model_run_does_not_start_while_a_selected_case_has_drifted_from_the_surface(
    evaluation: Eval, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv("CI", raising=False)
    drifted = case("drifted", expect={"calls": [{"tool": "launch_thread"}]})
    script = {"fine": [PASS, PASS], "drifted": [PASS, PASS]}
    argv, launcher = evaluation.command(monkeypatch, [case("fine"), drifted], script)
    assert run.main(argv) == run.EXIT_FAILED
    assert launcher.launched == [] and not evaluation.out.exists()
    assert run.main([*argv, "--case", "fine"]) == run.EXIT_OK
    assert sorted(launcher.launched) == [("fine", 0), ("fine", 1)]


def test_lint_mode_fails_on_a_case_the_eval_cannot_serve(
    evaluation: Eval, capsys: pytest.CaptureFixture[str]
) -> None:
    surface = ["--surface", str(evaluation.surface_file)]
    good = write_lines(evaluation.directory / "good.ndjson", [case("fine")])
    assert run.main(["--lint", *surface, "--cases", str(good)]) == run.EXIT_OK
    drifted = case("drifted", expect={"calls": [{"tool": "launch_thread"}]})
    foreign = case("foreign", expect={"notCalls": ["NoSuchNativeTool"]})
    bad = write_lines(evaluation.directory / "bad.ndjson", [drifted, foreign])
    capsys.readouterr()
    assert run.main(["--lint", *surface, "--cases", str(bad)]) == run.EXIT_FAILED
    reported = capsys.readouterr().out.splitlines()
    assert [line.split(": ")[0] for line in reported] == ["drifted", "foreign"]
    unmockable = case("unmockable", setup={"role": "top", "mocks": {"start_thread": {"$never": 1}}})
    worse = write_lines(evaluation.directory / "worse.ndjson", [unmockable])
    assert run.main(["--lint", *surface, "--cases", str(worse)]) == run.EXIT_FAILED
    assert "worse.ndjson:1 (unmockable): setup.mocks.start_thread" in capsys.readouterr().err


def test_dry_run_prints_each_selected_case_and_calls_no_model(
    evaluation: Eval, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("CI", "true")
    cases = [
        case("first"),
        case("second", kind="guard", setup={"role": "top", "context": "Be brief."}),
    ]
    file = write_lines(evaluation.directory / "cases.ndjson", cases)
    flags = ["--dry-run", "--surface", str(evaluation.surface_file), "--cases", str(file)]
    assert run.main([*flags, "--kind", "guard"]) == run.EXIT_OK
    plans = [json.loads(line) for line in capsys.readouterr().out.splitlines()]
    assert [plan["case"] for plan in plans] == ["second"]
    assert "Be brief." in plans[0]["prompt"] and cases[1]["prompt"] in plans[0]["prompt"]
    assert not evaluation.out.exists()
