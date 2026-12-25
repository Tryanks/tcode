# Sampling, baseline and stop-on-regression rules ported from T3 Code,
# evals/mcp-tool-use/run.ts (v0.1.3 and 5700cf58).
# MIT License. Copyright (c) 2026 T3 Tools Inc.

from __future__ import annotations

import argparse
import hashlib
import json
import os
import subprocess
import sys
import time
from collections import deque
from collections.abc import Callable, Mapping, Sequence
from concurrent.futures import FIRST_COMPLETED, Future, ThreadPoolExecutor, wait
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from tcode_evals.cases import (
    HARNESSES,
    KINDS,
    CaseError,
    lint_against_surface,
    load_cases,
    select_cases,
)
from tcode_evals.context import context_sizes, render_context
from tcode_evals.grade import grade_case, passed
from tcode_evals.harness import get_launcher, native_tools
from tcode_evals.mock_mcp import MockMcp
from tcode_evals.report import case_rates, pass_rate, passes, read_rows, render_summary, summarize
from tcode_evals.surface import DEFAULT_SURFACE_PATH, Surface, SurfaceError

ADAPTIVE_SAMPLES = 2
ADAPTIVE_LABEL = "2-3 (adaptive)"
DEFAULT_CONCURRENCY = 3
DEFAULT_TIMEOUT_S = 300
SETUP_PROBE_SAMPLES = 3
GRADED_ENDINGS = ("completed", "max_steps")

RESULTS_FILE = "results.jsonl"
SUMMARY_FILE = "summary.md"
SUMMARY_JSON_FILE = "summary.json"
SAMPLES_DIR = "samples"

STOPPED_ERRORS = "no sample could be graded, the first ones all errored"
STOPPED_REGRESSIONS = "more cases regressed than --regression-budget allows"
STOPPED_INTERRUPTED = "interrupted"

EXIT_OK = 0
EXIT_FAILED = 1
EXIT_BROKEN_SETUP = 3
EXIT_INTERRUPTED = 130

Case = Mapping[str, Any]
Row = dict[str, Any]


class Refusal(Exception):
    pass


@dataclass(frozen=True)
class Settings:
    harness: str
    model: str
    effort: str | None
    timeout_s: int
    max_steps: int | None
    out: Path
    surface_sha256: str
    commit: str | None


@dataclass
class Outcome:
    rows: list[Row] = field(default_factory=list)
    regressions: list[str] = field(default_factory=list)
    stopped: str | None = None


def with_step_budget(case: Case, max_steps: int | None) -> Case:
    if "maxSteps" in case or max_steps is None:
        return case
    return {**case, "maxSteps": max_steps}


def sample_error(transcript: Mapping[str, Any]) -> dict[str, str] | None:
    error = transcript["error"]
    if error:
        return {"kind": error["kind"], "detail": error["detail"]}
    ended = transcript["ended"]
    if ended in GRADED_ENDINGS:
        return None
    return {
        "kind": "timeout" if ended == "timeout" else "harness",
        "detail": f"the sample ended as {ended}",
    }


def sample_row(launcher: Any, surface: Surface, case: Case, sample: int, settings: Settings) -> Row:
    started = time.monotonic()
    transcript: Mapping[str, Any] = {}
    checks: list[dict[str, Any]] = []
    try:
        transcript = launcher.run_sample(
            with_step_budget(case, settings.max_steps),
            surface,
            model=settings.model,
            sample=sample,
            out_dir=settings.out / SAMPLES_DIR,
            effort=settings.effort,
            timeout_s=settings.timeout_s,
        )
    except Exception as failure:
        error = {"kind": "harness", "detail": f"{type(failure).__name__}: {failure}"}
    else:
        error = sample_error(transcript)
        if error is None:
            checks = grade_case(case, transcript)
    return {
        "case": case["id"],
        "kind": case["kind"],
        "area": case["area"],
        "harness": settings.harness,
        "model": settings.model,
        "effort": settings.effort,
        "sample": sample,
        "pass": None if error else passed(checks),
        "failed": [check["check"] for check in checks if not check["pass"]],
        "checks": checks,
        "ended": transcript.get("ended"),
        "steps": transcript.get("steps"),
        "error": error,
        "usage": transcript.get("usage"),
        "duration_s": transcript.get("duration_s", round(time.monotonic() - started, 3)),
        "surface_sha256": settings.surface_sha256,
        "commit": settings.commit,
    }


def run_cases(
    cases: Sequence[Case],
    sample: Callable[[Case, int], Row],
    *,
    samples: int | None,
    concurrency: int,
    passed_before: frozenset[str] = frozenset(),
    stop_on_regression: bool = False,
    regression_budget: int = 0,
    record: Callable[[Row], None] = lambda row: None,
) -> Outcome:
    first_round = samples or ADAPTIVE_SAMPLES
    ordered = (
        sorted(cases, key=lambda case: case["id"] not in passed_before)
        if stop_on_regression
        else list(cases)
    )
    waiting = deque((case, n) for case in ordered for n in range(first_round))
    outcome = Outcome()
    by_case: dict[str, list[Row]] = {}
    flying: dict[Future[Row], Case] = {}
    launched = graded = 0
    pool = ThreadPoolExecutor(max_workers=concurrency)
    try:
        while True:
            while (
                waiting
                and outcome.stopped is None
                and len(flying) < concurrency
                and (graded or launched < SETUP_PROBE_SAMPLES)
            ):
                case, n = waiting.popleft()
                flying[pool.submit(sample, case, n)] = case
                launched += 1
            if not flying:
                break
            for future in wait(flying, return_when=FIRST_COMPLETED).done:
                case = flying.pop(future)
                row = future.result()
                outcome.rows.append(row)
                record(row)
                graded += row["error"] is None
                rows = by_case.setdefault(case["id"], [])
                rows.append(row)
                if outcome.stopped is not None or len(rows) < first_round:
                    continue
                if samples is None and len(rows) == first_round and _disagree(rows):
                    waiting.appendleft((case, first_round))
                elif stop_on_regression and case["id"] in passed_before and _fails(rows):
                    outcome.regressions.append(case["id"])
                    if len(outcome.regressions) > regression_budget:
                        outcome.stopped = STOPPED_REGRESSIONS
    finally:
        pool.shutdown(wait=True, cancel_futures=True)
    if outcome.rows and not graded:
        outcome.stopped = STOPPED_ERRORS
    return outcome


def run(args: argparse.Namespace, cases: Sequence[Case], surface: Surface, launcher: Any) -> int:
    results = args.out / RESULTS_FILE
    if results.exists():
        raise Refusal(f"{results} already holds a run. Pass a new --out directory.")
    baseline = case_rates(read_rows(args.baseline)) if args.baseline else None
    settings = Settings(
        harness=args.harness,
        model=args.model,
        effort=args.effort,
        timeout_s=args.timeout_s,
        max_steps=args.max_steps,
        out=args.out,
        surface_sha256=hashlib.sha256(args.surface.read_bytes()).hexdigest(),
        commit=_commit(),
    )
    args.out.mkdir(parents=True, exist_ok=True)
    rows: list[Row] = []
    regressions: list[str] = []
    started = time.monotonic()
    with results.open("a", encoding="utf-8") as sink:

        def record(row: Row) -> None:
            rows.append(row)
            sink.write(json.dumps(row, ensure_ascii=False) + "\n")
            sink.flush()
            print(_progress(row), file=sys.stderr, flush=True)

        try:
            outcome = run_cases(
                cases,
                lambda case, n: sample_row(launcher, surface, case, n, settings),
                samples=args.samples,
                concurrency=args.concurrency,
                passed_before=frozenset(case for case, rate in (baseline or {}).items() if rate == 1),
                stop_on_regression=args.stop_on_regression,
                regression_budget=args.regression_budget,
                record=record,
            )
            regressions, stopped = outcome.regressions, outcome.stopped
        except KeyboardInterrupt:
            stopped = STOPPED_INTERRUPTED
    summary = summarize(
        rows,
        meta={
            "commit": settings.commit,
            "harness": settings.harness,
            "model": settings.model,
            "effort": settings.effort,
            "samples": args.samples or ADAPTIVE_LABEL,
            "concurrency": args.concurrency,
            "timeout_s": settings.timeout_s,
            "max_steps": settings.max_steps,
            "surface": str(args.surface),
            "surface_sha256": settings.surface_sha256,
            "baseline": str(args.baseline) if args.baseline else None,
        },
        selected=len(cases),
        wall_seconds=time.monotonic() - started,
        baseline=baseline,
        regressions=regressions,
        stopped=stopped,
        context=context_sizes(surface, launcher.exclude_servers),
        overhead=launcher.overhead(),
    )
    (args.out / SUMMARY_JSON_FILE).write_text(
        json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    text = render_summary(summary)
    (args.out / SUMMARY_FILE).write_text(text, encoding="utf-8")
    print(text)
    if stopped == STOPPED_ERRORS:
        details = sorted({f"{row['error']['kind']}: {row['error']['detail']}" for row in rows})
        print(
            f"Stopped after {len(rows)} samples: {STOPPED_ERRORS}. Fix the setup before "
            "spending more.\n" + "\n".join(f"  {detail}" for detail in details),
            file=sys.stderr,
        )
        return EXIT_BROKEN_SETUP
    if stopped == STOPPED_INTERRUPTED:
        return EXIT_INTERRUPTED
    return EXIT_FAILED if stopped else EXIT_OK


def lint(cases: Sequence[Case], surface: Surface, exclude: frozenset[str]) -> list[str]:
    return lint_against_surface(cases, surface, exclude, native=native_tools())


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return _dispatch(parser, args)
    except CaseError as error:
        print("\n".join(error.problems), file=sys.stderr)
    except (Refusal, SurfaceError) as error:
        print(error, file=sys.stderr)
    return EXIT_FAILED


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="mcp-tool-use",
        description="Replays fake threads on a real agent harness against a mock of Tcode's MCP "
        "servers and grades the tool calls.",
    )
    add = parser.add_argument
    add(
        "--surface",
        type=Path,
        default=DEFAULT_SURFACE_PATH,
        metavar="FILE",
        help="surface JSON printed by the mcp_surface example",
    )
    add("--harness", choices=HARNESSES, default=HARNESSES[0])
    add("--model", help="model id the harness runs")
    add("--effort", help="reasoning effort for the harness; its own default when omitted")
    add("--case", action="append", metavar="IDS", help="case ids, comma-separated; repeatable")
    add(
        "--cases",
        action="append",
        type=Path,
        metavar="FILE",
        help="case file to read instead of cases/*.ndjson; repeatable",
    )
    add("--kind", action="append", metavar="KINDS", help=f"only these kinds: {', '.join(KINDS)}")
    add("--area", action="append", metavar="AREAS", help="only these areas")
    add(
        "--samples",
        type=_positive,
        metavar="N",
        help="samples per case; omitted: 2, and a 3rd when those 2 disagree",
    )
    add(
        "--concurrency",
        type=_positive,
        default=DEFAULT_CONCURRENCY,
        metavar="N",
        help="samples in flight at once",
    )
    add(
        "--timeout-s",
        type=_positive,
        default=DEFAULT_TIMEOUT_S,
        metavar="SECONDS",
        help="time one sample may take",
    )
    add(
        "--max-steps",
        type=_positive,
        metavar="N",
        help="model turns per sample for a case without maxSteps; omitted: the launcher's own",
    )
    add(
        "--out",
        type=Path,
        metavar="DIR",
        help="where results.jsonl, summary.md and summary.json go; .runs/<name> by convention",
    )
    add("--baseline", type=Path, metavar="RESULTS", help="results.jsonl of an earlier run")
    add(
        "--stop-on-regression",
        action="store_true",
        help="run the cases that passed every baseline sample first, and stop once more of "
        "them fail than --regression-budget",
    )
    add(
        "--regression-budget",
        type=_whole,
        default=0,
        metavar="N",
        help="regressions --stop-on-regression lets through",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--dry-run",
        action="store_true",
        help="print each selected case's launch plan and prompt; no model call",
    )
    mode.add_argument(
        "--lint",
        action="store_true",
        help="check every case against the case schema and the surface",
    )
    mode.add_argument(
        "--context",
        action="store_true",
        help="print the bytes the surface puts into a thread's context",
    )
    return parser


def _dispatch(parser: argparse.ArgumentParser, args: argparse.Namespace) -> int:
    model_run = not (args.context or args.lint or args.dry_run)
    if model_run and os.environ.get("CI"):
        raise Refusal("CI is set. A model run spends a subscription, so a person starts it.")
    if model_run and (args.model is None or args.out is None):
        parser.error("a model run needs --model and --out")
    if args.stop_on_regression and args.baseline is None:
        parser.error("--stop-on-regression needs --baseline")
    surface = _surface(args.surface)
    launcher = _launcher(args.harness)
    if args.context:
        print(render_context(context_sizes(surface, launcher.exclude_servers)))
        return EXIT_OK
    cases = load_cases(args.cases)
    if args.lint:
        problems = lint(cases, surface, launcher.exclude_servers)
        print("\n".join(problems) if problems else f"{len(cases)} cases match the surface.")
        return EXIT_FAILED if problems else EXIT_OK
    selected = select_cases(
        cases,
        harness=args.harness,
        ids=_listed(args.case),
        kinds=_listed(args.kind),
        areas=_listed(args.area),
    )
    if not selected:
        raise Refusal(f"No case matches on the {args.harness} harness.")
    if args.dry_run:
        for case in selected:
            print(json.dumps(_plan(case, surface, launcher, args), ensure_ascii=False))
        return EXIT_OK
    drifted = lint(selected, surface, launcher.exclude_servers)
    if drifted:
        raise CaseError(drifted)
    with MockMcp(surface):
        return run(args, selected, surface, launcher)


def _plan(case: Case, surface: Surface, launcher: Any, args: argparse.Namespace) -> dict[str, Any]:
    setup = case["setup"]
    return {
        "case": case["id"],
        "harness": args.harness,
        "model": args.model,
        "effort": args.effort,
        "samples": args.samples or ADAPTIVE_LABEL,
        "max_steps": with_step_budget(case, args.max_steps).get("maxSteps"),
        "timeout_s": args.timeout_s,
        "role": setup["role"],
        "servers": {
            server.name: {"variant": server.variant, "tools": len(server.tools)}
            for server in surface.for_role(setup["role"], launcher.exclude_servers)
        },
        "mocks": sorted(setup.get("mocks", {})),
        "shell_mocks": [mock["match"] for mock in setup.get("shellMocks", [])],
        **launcher.model_view(dict(case), surface),
        "expect": case["expect"],
    }


def _launcher(harness: str) -> Any:
    try:
        return get_launcher(harness)
    except ValueError as error:
        raise Refusal(str(error)) from error


def _surface(path: Path) -> Surface:
    if not path.is_file() or path.stat().st_size == 0:
        raise Refusal(
            f"No surface at {path}. Export it first: "
            f"mbx run -p tcode-runtime --example mcp_surface > {path}"
        )
    return Surface.load(path)


def _commit() -> str | None:
    described = subprocess.run(
        ["git", "describe", "--always", "--dirty", "--exclude", "*", "--abbrev=12"],
        cwd=Path(__file__).parent,
        capture_output=True,
        text=True,
        check=False,
    )
    return described.stdout.strip() if described.returncode == 0 else None


def _progress(row: Row) -> str:
    if row["error"]:
        verdict = f"ERROR {row['error']['kind']}: {row['error']['detail']}"
    elif row["pass"]:
        verdict = "pass"
    else:
        verdict = "FAIL " + "; ".join(row["failed"])
    return f"{row['case']} #{row['sample']}: {verdict}"


def _disagree(rows: Sequence[Row]) -> bool:
    return len({row["pass"] is True for row in rows}) > 1


def _fails(rows: Sequence[Row]) -> bool:
    rate = pass_rate(rows)
    return rate is not None and not passes(rate)


def _listed(values: Sequence[str] | None) -> list[str] | None:
    return [item for value in values for item in value.split(",") if item] if values else None


def _positive(text: str) -> int:
    number = int(text)
    if number < 1:
        raise argparse.ArgumentTypeError("expected a whole number, 1 or more")
    return number


def _whole(text: str) -> int:
    number = int(text)
    if number < 0:
        raise argparse.ArgumentTypeError("expected a whole number, 0 or more")
    return number


if __name__ == "__main__":
    sys.exit(main())
