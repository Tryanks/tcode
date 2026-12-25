from __future__ import annotations

import json

from support import SURFACE

from tcode_evals.context import context_sizes, tokens
from tcode_evals.surface import Surface


def test_context_counts_the_bytes_each_server_puts_into_a_thread() -> None:
    sizes = context_sizes(Surface.from_json(SURFACE), frozenset({"tcode_computer_use"}))
    rows = {(row["server"], row["variant"]): row for row in sizes["servers"]}
    assert set(rows) == {
        ("tcode_control", "default"),
        ("tcode_control", "subagent"),
        ("tcode_pull_requests", "default"),
        ("tcode_computer_use", "default"),
    }
    control = rows["tcode_control", "default"]
    control_tools = SURFACE["servers"][0]["variants"][0]["tools"]
    control_json = len(json.dumps(control_tools, separators=(",", ":"), ensure_ascii=False).encode())
    assert control == {
        "server": "tcode_control",
        "variant": "default",
        "tools": 2,
        "instructions": 14,
        "tool_descriptions": 30,
        "parameter_descriptions": 48,
        "tools_json": control_json,
    }
    linking_json = rows["tcode_pull_requests", "default"]["tools_json"]
    assert sizes["injected"] == {"pull_request_linking": 14}
    assert sizes["default_thread"] == {
        "servers": ["tcode_control", "tcode_pull_requests"],
        "tools": 3,
        "instructions": 23,
        "tool_descriptions": 40,
        "parameter_descriptions": 48,
        "tools_json": control_json + linking_json,
        "total": 23 + control_json + linking_json,
    }
    assert tokens(4000) == 1000
