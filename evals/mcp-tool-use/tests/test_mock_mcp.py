from __future__ import annotations

import json
import urllib.request
from typing import Any

import pytest
from support import SURFACE, case

from tcode_evals.mock_mcp import MockMcp
from tcode_evals.surface import Surface

LINKED = "https://github.com/acme/app/pull/124"


class Client:
    def __init__(self, url: str, token: str):
        self.url = url
        self.token = token

    def rpc(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        body = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params or {}}
        request = urllib.request.Request(
            self.url,
            data=json.dumps(body).encode(),
            headers={"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"},
        )
        with urllib.request.urlopen(request, timeout=5) as response:
            return json.loads(response.read())["result"]

    def call(self, tool: str, arguments: dict[str, Any] | None = None) -> tuple[Any, bool]:
        result = self.rpc("tools/call", {"name": tool, "arguments": arguments or {}})
        text = result["content"][0]["text"]
        try:
            return json.loads(text), result["isError"]
        except ValueError:
            return text, result["isError"]


@pytest.fixture
def surface() -> Surface:
    listing = {"name": "list_thread_pull_requests", "inputSchema": {"type": "object"}}
    with_listing = json.loads(json.dumps(SURFACE))
    with_listing["servers"][1]["variants"][0]["tools"].append(listing)
    return Surface.from_json(with_listing)


def test_a_harness_is_served_the_surface_as_exported(surface: Surface) -> None:
    with MockMcp(surface) as mock, mock.sample(case()) as sample:
        control = Client(sample.url("tcode_control"), sample.token)
        exported = surface.server("tcode_control")
        assert control.rpc("initialize") == exported.initialize
        assert control.rpc("tools/list") == {"tools": exported.tools}


def test_a_call_gets_its_mock_and_is_recorded(surface: Surface) -> None:
    mocks = {"start_thread": {"$sequence": [{"$error": "refused: no such provider"}, "default"]}}
    with MockMcp(surface) as mock, mock.sample(case(setup={"role": "top", "mocks": mocks})) as sample:
        control = Client(sample.url("tcode_control"), sample.token)
        assert control.call("start_thread", {"message": "Review."}) == (
            "refused: no such provider",
            True,
        )
        assert control.call("start_thread", {"message": "Review."}) == (
            {"thread_id": "thread-new-2", "created": True},
            False,
        )
        assert control.call("start_thread")[1] is True
        assert [(entry["tool"], entry["error"]) for entry in sample.log] == [
            ("start_thread", True),
            ("start_thread", False),
            ("start_thread", True),
        ]


def test_listing_pull_requests_shows_what_the_thread_linked_unless_the_case_mocks_it(
    surface: Surface,
) -> None:
    with MockMcp(surface) as mock, mock.sample(case()) as sample:
        pulls = Client(sample.url("tcode_pull_requests"), sample.token)
        assert pulls.call("list_thread_pull_requests") == ({"pullRequests": [], "chains": []}, False)
        pulls.call("link_pull_request", {"url": LINKED})
        listed, _ = pulls.call("list_thread_pull_requests")
        assert [row["url"] for row in listed["pullRequests"]] == [LINKED]
        assert listed["chains"] == [{"kind": "single", "numbers": [124]}]
    fixed = {"list_thread_pull_requests": {"pullRequests": [], "chains": []}}
    with MockMcp(surface) as mock, mock.sample(case(setup={"role": "top", "mocks": fixed})) as sample:
        pulls = Client(sample.url("tcode_pull_requests"), sample.token)
        pulls.call("link_pull_request", {"url": LINKED})
        assert pulls.call("list_thread_pull_requests")[0] == fixed["list_thread_pull_requests"]
