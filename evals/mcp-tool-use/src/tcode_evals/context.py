from __future__ import annotations

from typing import Any

from tcode_evals.mock_mcp import compact
from tcode_evals.surface import ServerSurface, Surface

BYTES_PER_TOKEN = 4
TOP_ROLE = "top"
_MEASURES = ("instructions", "tool_descriptions", "parameter_descriptions", "tools_json")


def context_sizes(surface: Surface, exclude: frozenset[str] = frozenset()) -> dict[str, Any]:
    rows = [
        _server_row(server) for variants in surface.servers.values() for server in variants.values()
    ]
    thread = [_server_row(server) for server in surface.for_role(TOP_ROLE, exclude)]
    totals = {measure: sum(row[measure] for row in thread) for measure in _MEASURES}
    return {
        "bytes_per_token": BYTES_PER_TOKEN,
        "servers": rows,
        "injected": {key: _bytes(text) for key, text in surface.injected.items()},
        "default_thread": {
            "servers": [row["server"] for row in thread],
            "tools": sum(row["tools"] for row in thread),
            **totals,
            "total": totals["instructions"] + totals["tools_json"],
        },
    }


def tokens(size: int) -> int:
    return round(size / BYTES_PER_TOKEN)


def render_context(sizes: dict[str, Any]) -> str:
    header = ("server", "variant", "tools", *(measure.replace("_", " ") for measure in _MEASURES))
    table = [header] + [
        (row["server"], row["variant"], str(row["tools"]), *(_sized(row[m]) for m in _MEASURES))
        for row in sizes["servers"]
    ]
    widths = [max(len(line[column]) for line in table) for column in range(len(header))]
    lines = ["  ".join(cell.ljust(width) for cell, width in zip(line, widths)).rstrip() for line in table]
    lines += [f"injected {key}: {_sized(size)}" for key, size in sizes["injected"].items()]
    lines.append(default_thread_line(sizes))
    return "\n".join(lines)


def default_thread_line(sizes: dict[str, Any]) -> str:
    thread = sizes["default_thread"]
    parts = ", ".join(f"{measure.replace('_', ' ')} {_sized(thread[measure])}" for measure in _MEASURES)
    return (
        f"default thread ({', '.join(thread['servers'])}; {thread['tools']} tools): {parts}; "
        f"instructions plus tools JSON {_sized(thread['total'])}"
    )


def _server_row(server: ServerSurface) -> dict[str, Any]:
    return {
        "server": server.name,
        "variant": server.variant,
        "tools": len(server.tools),
        "instructions": _bytes(server.instructions or ""),
        "tool_descriptions": sum(_bytes(tool.get("description") or "") for tool in server.tools),
        "parameter_descriptions": sum(
            _bytes(text) for tool in server.tools for text in _descriptions(tool["inputSchema"])
        ),
        "tools_json": _bytes(compact(server.tools)),
    }


def _descriptions(schema: Any) -> list[str]:
    if isinstance(schema, list):
        return [text for item in schema for text in _descriptions(item)]
    if not isinstance(schema, dict):
        return []
    own = [schema["description"]] if isinstance(schema.get("description"), str) else []
    return own + [text for value in schema.values() for text in _descriptions(value)]


def _bytes(text: str) -> int:
    return len(text.encode("utf-8"))


def _sized(size: int) -> str:
    return f"{size} B (~{tokens(size)} tokens)"
