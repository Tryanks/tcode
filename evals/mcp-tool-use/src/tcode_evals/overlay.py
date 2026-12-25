"""A candidate wording, as exact-string edits over an exported surface."""

from __future__ import annotations

import argparse
import copy
import json
import sys
from collections.abc import Iterator, Sequence
from pathlib import Path
from typing import Any

from tcode_evals.context import context_sizes, default_thread_line
from tcode_evals.harness import get_launcher
from tcode_evals.surface import Surface

_SCHEMA_NOISE = frozenset({"inputSchema", "properties"})


class OverlayError(ValueError):
    pass


def prose(data: dict[str, Any]) -> Iterator[tuple[str, dict[str, Any], str]]:
    for server in data["servers"]:
        for variant in server["variants"]:
            where = f"{server['name']}/{variant['variant']}"
            if isinstance(variant["initialize"].get("instructions"), str):
                yield f"{where} instructions", variant["initialize"], "instructions"
            for tool in variant["tools"]:
                yield from _described(f"{where} {tool['name']}", tool)
    for key in data.get("injected", {}):
        yield f"injected {key}", data["injected"], key


def apply_edits(
    data: dict[str, Any], edits: Sequence[dict[str, Any]]
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    candidate = copy.deepcopy(data)
    report = []
    for number, edit in enumerate(edits, start=1):
        old, new = edit.get("old"), edit.get("new")
        if not isinstance(old, str) or not isinstance(new, str) or not old or old == new:
            raise OverlayError(f"edit {number} needs different strings old and new, old not empty")
        places = []
        for label, holder, key in prose(candidate):
            if old in holder[key]:
                holder[key] = holder[key].replace(old, new)
                places.append(label)
        if not places:
            raise OverlayError(f"edit {number} matches no description or instruction: {old[:80]!r}")
        report.append({"edit": number, "why": edit.get("why"), "places": places})
    return candidate, report


def differences(left: dict[str, Any], right: dict[str, Any]) -> list[str]:
    if left == right:
        return []
    ours = {label: holder[key] for label, holder, key in prose(left)}
    theirs = {label: holder[key] for label, holder, key in prose(right)}
    found = [
        label
        for label in sorted(ours.keys() | theirs.keys())
        if ours.get(label) != theirs.get(label)
    ]
    return found or ["outside descriptions and instructions"]


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="python -m tcode_evals.overlay", description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    apply = commands.add_parser("apply", help="write the surface with the edits applied")
    apply.add_argument("--surface", type=Path, required=True)
    apply.add_argument("--edits", type=Path, required=True)
    apply.add_argument("--out", type=Path, required=True)
    diff = commands.add_parser("diff", help="say where two surfaces differ")
    diff.add_argument("left", type=Path)
    diff.add_argument("right", type=Path)
    args = parser.parse_args(argv)
    try:
        if args.command == "apply":
            return _apply(args.surface, args.edits, args.out)
        return _diff(args.left, args.right)
    except OverlayError as error:
        print(error, file=sys.stderr)
        return 1


def _apply(surface: Path, edits: Path, out: Path) -> int:
    base = _read(surface)
    candidate, report = apply_edits(base, _read(edits)["edits"])
    out.write_text(json.dumps(candidate, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    for row in report:
        print(f"edit {row['edit']}: {len(row['places'])} places  {row['why'] or ''}".rstrip())
    exclude = get_launcher("claude").exclude_servers
    for name, data in (("before", base), ("after", candidate)):
        print(f"{name}: {default_thread_line(context_sizes(Surface.from_json(data), exclude))}")
    return 0


def _diff(left: Path, right: Path) -> int:
    found = differences(_read(left), _read(right))
    for label in found:
        print(label)
    if not found:
        print("The two surfaces are identical.")
    return 1 if found else 0


def _read(path: Path) -> dict[str, Any]:
    return json.loads(path.read_text(encoding="utf-8"))


def _described(label: str, node: Any) -> Iterator[tuple[str, dict[str, Any], str]]:
    if isinstance(node, list):
        for index, item in enumerate(node):
            yield from _described(f"{label}[{index}]", item)
    if not isinstance(node, dict):
        return
    if isinstance(node.get("description"), str):
        yield label, node, "description"
    for key, value in node.items():
        yield from _described(label if key in _SCHEMA_NOISE else f"{label}.{key}", value)


if __name__ == "__main__":
    raise SystemExit(main())
