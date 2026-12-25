# Pass-rate and baseline rules ported from T3 Code, evals/mcp-tool-use/run.ts (5700cf58).
# MIT License. Copyright (c) 2026 T3 Tools Inc.

from __future__ import annotations

import json
from collections import Counter
from collections.abc import Callable, Iterable, Mapping, Sequence
from pathlib import Path
from typing import Any

from tcode_evals.context import default_thread_line

Row = Mapping[str, Any]

PASSING_ABOVE = 0.5
CHANGES = ("fixed", "regressed", "still_failing", "flaky", "still_passing", "new", "ungraded")
_USAGE_COUNTS = ("input_tokens", "output_tokens", "cache_read", "cache_write")


def read_rows(path: Path) -> list[dict[str, Any]]:
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def pass_rate(rows: Iterable[Row]) -> float | None:
    graded = [row for row in rows if row["error"] is None]
    return sum(row["pass"] for row in graded) / len(graded) if graded else None


def passes(rate: float) -> bool:
    return rate > PASSING_ABOVE


def case_rates(rows: Iterable[Row]) -> dict[str, float]:
    rates = {case: pass_rate(members) for case, members in _groups(rows, lambda row: row["case"])}
    return {case: rate for case, rate in rates.items() if rate is not None}


def change(before: float | None, now: float | None) -> str:
    if now is None:
        return "ungraded"
    if before is None:
        return "new"
    if passes(now):
        return "still_passing" if passes(before) else "fixed"
    if not passes(before):
        return "still_failing"
    return "regressed" if before == 1 else "flaky"


def summarize(
    rows: Sequence[Row],
    *,
    meta: Mapping[str, Any],
    selected: int,
    wall_seconds: float,
    baseline: Mapping[str, float] | None = None,
    regressions: Sequence[str] = (),
    stopped: str | None = None,
    context: Mapping[str, Any] | None = None,
    overhead: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    graded = [row for row in rows if row["error"] is None]
    by_case = [_case_entry(case, members, baseline) for case, members in _groups(rows, _case_key)]
    with_result = [entry for entry in by_case if entry["passing"] is not None]
    priced = [row["usage"]["cost_usd"] for row in rows if _cost(row) is not None]
    overhead = {name: dict(spent) for name, spent in (overhead or {}).items()}
    costs = priced + [spent["cost_usd"] for spent in overhead.values() if spent.get("cost_usd")]
    summary: dict[str, Any] = {
        "meta": dict(meta),
        "stopped": stopped,
        "regressions": list(regressions),
        "samples": {
            "run": len(rows),
            "graded": len(graded),
            "passed": sum(row["pass"] for row in graded),
            "pass_rate": pass_rate(rows),
            "errored": len(rows) - len(graded),
            "errors": dict(Counter(row["error"]["kind"] for row in rows if row["error"])),
        },
        "cases": {
            "selected": selected,
            "run": len(by_case),
            "graded": len(with_result),
            "passing": sum(entry["passing"] for entry in with_result),
            "ungraded": len(by_case) - len(with_result),
        },
        "by_case": by_case,
        "by_kind": _group_entries(rows, lambda row: row["kind"]),
        "by_area": _group_entries(rows, lambda row: row["area"]),
        "usage": {
            **{key: sum((row["usage"] or {}).get(key) or 0 for row in rows) for key in _USAGE_COUNTS},
            "cost_usd": sum(priced) if priced else None,
            "priced_samples": len(priced),
        },
        "seconds": {
            "samples": sum(row["duration_s"] or 0 for row in rows),
            "wall": wall_seconds,
        },
        "overhead": overhead,
        "cost_usd_with_overhead": sum(costs) if costs else None,
        "baseline": None,
        "context": context,
    }
    if baseline is not None:
        summary["baseline"] = {
            name: [entry["case"] for entry in by_case if entry["change"] == name] for name in CHANGES
        }
    return summary


def render_summary(summary: Mapping[str, Any]) -> str:
    meta, samples, cases = summary["meta"], summary["samples"], summary["cases"]
    usage, seconds, commit = summary["usage"], summary["seconds"], meta["commit"]
    errors = ", ".join(f"{kind} {count}" for kind, count in sorted(samples["errors"].items()))
    source = f"Commit `{commit}`" if commit else "Not run from a git checkout"
    tokens = ", ".join(f"{key.replace('_', ' ')} {usage[key]}" for key in _USAGE_COUNTS)
    cost = (
        f"Cost ${usage['cost_usd']:.4f} (samples that reported one: {usage['priced_samples']})."
        if usage["cost_usd"] is not None
        else "No sample reported a cost."
    )
    lines = [
        "# MCP tool-use eval",
        "",
        (
            f"- {source}, harness {meta['harness']}, model {meta['model']}, "
            f"effort {meta['effort'] or 'harness default'}, samples per case {meta['samples']}, "
            f"concurrency {meta['concurrency']}, surface sha256 `{meta['surface_sha256'][:12]}`."
        ),
        (
            f"- Samples: {samples['passed']} of {samples['graded']} graded samples passed "
            f"({_percent(samples['pass_rate'])})."
        ),
        f"- Errored samples: {samples['errored']}"
        + (f" ({errors})" if errors else "")
        + ". They are left out of every pass rate; what they spent is counted.",
        (
            f"- Cases: {cases['passing']} of {cases['graded']} pass (more than half of a case's "
            f"graded samples pass); {cases['ungraded']} had no graded sample; {cases['run']} of "
            f"{cases['selected']} selected cases ran."
        ),
        f"- Model under test: {tokens}. {cost}",
    ]
    lines += [
        f"- Spent on top of that by the {name.replace('_', ' ')}: "
        + ", ".join(f"{key.replace('_', ' ')} {_number(value)}" for key, value in spent.items())
        + "."
        for name, spent in summary["overhead"].items()
    ]
    if summary["overhead"] and summary["cost_usd_with_overhead"] is not None:
        lines.append(f"- Cost of the whole run: ${summary['cost_usd_with_overhead']:.4f}.")
    lines.append(
        f"- Time: {seconds['samples']:.0f} s across samples, {seconds['wall']:.0f} s wall clock."
    )
    if summary["context"]:
        lines.append(f"- Context, {default_thread_line(summary['context'])}.")
    if summary["regressions"]:
        lines.append(
            "- Regressions (passed every baseline sample, now fail): "
            + ", ".join(f"`{case}`" for case in summary["regressions"])
            + "."
        )
    if summary["stopped"]:
        lines.append(f"- Stopped early: {summary['stopped']}.")
    compared = summary["baseline"] is not None
    if compared:
        lines += ["", "## Versus baseline", "", "| Change | Cases |", "| --- | --- |"]
        lines += [
            f"| {name.replace('_', ' ')} | {len(members)}"
            + (f": {', '.join(members)}" if members and name != "still_passing" else "")
            + " |"
            for name, members in summary["baseline"].items()
        ]
    lines += ["", "## Cases", ""]
    head = ["Case", "Kind", "Area", "Passed", "Errored", "Verdict"]
    head += ["Baseline", "Change"] if compared else []
    lines += [_row(head), _row(["---"] * len(head))]
    for entry in summary["by_case"]:
        cells = [
            entry["case"],
            entry["kind"],
            entry["area"],
            f"{entry['passed']} of {entry['graded']}",
            str(entry["errored"]),
            {True: "pass", False: "FAIL", None: "-"}[entry["passing"]],
        ]
        if compared:
            cells += [_percent(entry["baseline_rate"]), entry["change"].replace("_", " ")]
        lines.append(_row(cells))
    for title, key in (("By kind", "by_kind"), ("By area", "by_area")):
        lines += ["", f"## {title}", ""]
        lines += [_row(["Group", "Samples passed", "Errored", "Cases passing"]), _row(["---"] * 4)]
        lines += [
            _row(
                [
                    entry["group"],
                    f"{entry['passed']} of {entry['graded']} ({_percent(entry['pass_rate'])})",
                    str(entry["errored"]),
                    f"{entry['cases_passing']} of {entry['cases']}",
                ]
            )
            for entry in summary[key]
        ]
    return "\n".join(lines) + "\n"


def _case_entry(
    key: tuple[str, str, str], rows: Sequence[Row], baseline: Mapping[str, float] | None
) -> dict[str, Any]:
    case, kind, area = key
    rate = pass_rate(rows)
    entry = {"case": case, "kind": kind, "area": area, **_counts(rows)}
    entry["passing"] = None if rate is None else passes(rate)
    if baseline is not None:
        entry["baseline_rate"] = baseline.get(case)
        entry["change"] = change(baseline.get(case), rate)
    return entry


def _group_entries(rows: Sequence[Row], key: Callable[[Row], str]) -> list[dict[str, Any]]:
    entries = []
    for group, members in _groups(rows, key):
        rates = case_rates(members)
        entries.append(
            {
                "group": group,
                **_counts(members),
                "cases": len(rates),
                "cases_passing": sum(passes(rate) for rate in rates.values()),
            }
        )
    return entries


def _counts(rows: Sequence[Row]) -> dict[str, Any]:
    graded = [row for row in rows if row["error"] is None]
    return {
        "samples": len(rows),
        "graded": len(graded),
        "passed": sum(row["pass"] for row in graded),
        "errored": len(rows) - len(graded),
        "pass_rate": pass_rate(rows),
    }


def _groups(rows: Iterable[Row], key: Callable[[Row], Any]) -> list[tuple[Any, list[Row]]]:
    grouped: dict[Any, list[Row]] = {}
    for row in rows:
        grouped.setdefault(key(row), []).append(row)
    return sorted(grouped.items())


def _case_key(row: Row) -> tuple[str, str, str]:
    return row["case"], row["kind"], row["area"]


def _cost(row: Row) -> float | None:
    return (row["usage"] or {}).get("cost_usd")


def _number(value: Any) -> str:
    return f"{value:.4f}" if isinstance(value, float) else str(value)


def _percent(rate: float | None) -> str:
    return "-" if rate is None else f"{round(rate * 100)}%"


def _row(cells: Sequence[str]) -> str:
    return f"| {' | '.join(cells)} |"
