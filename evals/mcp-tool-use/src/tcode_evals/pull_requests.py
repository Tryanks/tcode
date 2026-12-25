from __future__ import annotations

import re
from collections.abc import Iterable, Mapping
from typing import Any

DEFAULT_HOST = "github.com"
OWN_THREAD = "self"
LIST_TOOL = "list_thread_pull_requests"

Key = tuple[Any, ...]

_LINKING_TOOLS = ("link_pull_request", "watch_pull_request")
_UNLINKING_TOOL = "unlink_pull_request"
_PULL_REQUEST_URL = re.compile(
    r"^https?://([^/]+)/(.+?)/(?:-/)?(?:pull|pulls|merge_requests|pull-requests|pullrequest)/(\d+)"
)
_PULL_REQUEST_REFERENCE = re.compile(r"^(?:([^/#\s]+\.[^/#\s]+)/)?([^#\s]+)#(\d+)$")


def linked(calls: Iterable[tuple[str, Any]], repo: str) -> dict[Key, str]:
    links: dict[Key, str] = {}
    for tool, args in calls:
        change = _link_change(tool, args, repo)
        if change is None:
            continue
        links_it, (key, url) = change
        if links_it:
            links.setdefault(key, url)
        else:
            links.pop(key, None)
    return links


def listing(links: Mapping[Key, str]) -> dict[str, Any]:
    rows = []
    for url in links.values():
        parts = _PULL_REQUEST_URL.match(url)
        rows.append(
            {
                "host": parts[1] if parts else None,
                "repository": parts[2] if parts else None,
                "number": int(parts[3]) if parts else None,
                "url": url,
                "source": "agent",
                "state": None,
                "title": None,
                "headBranch": None,
                "baseBranch": None,
                "isDraft": None,
                "stack": None,
            }
        )
    chains = [{"kind": "single", "numbers": [row["number"]]} for row in rows]
    return {"pullRequests": rows, "chains": chains}


def _link_change(tool: str, args: Any, repo: str) -> tuple[bool, tuple[Key, str]] | None:
    if not isinstance(args, Mapping):
        return None
    if tool in _LINKING_TOOLS or tool == _UNLINKING_TOOL:
        identity = _target_identity(args, repo)
        return identity and (tool != _UNLINKING_TOOL, identity)
    if tool == "pull_request" and args.get("thread_id") == OWN_THREAD:
        op = args.get("op")
        identity = _reference_identity(args.get("reference") or args.get("key"))
        if op in ("link", "unlink") and identity:
            return op == "link", identity
    return None


def _target_identity(target: Mapping[str, Any], repo: str) -> tuple[Key, str] | None:
    url = target.get("url")
    if isinstance(url, str) and url.strip():
        return _url_identity(url.strip())
    number = target.get("number")
    if not isinstance(number, (int, float)) or isinstance(number, bool) or number <= 0:
        return None
    repository = target.get("repository")
    host = target.get("host")
    return _numbered_identity(
        host if isinstance(host, str) else DEFAULT_HOST,
        repository if isinstance(repository, str) else repo,
        int(number),
    )


def _reference_identity(reference: Any) -> tuple[Key, str] | None:
    if not isinstance(reference, str):
        return None
    reference = reference.strip()
    if "://" in reference:
        return _url_identity(reference)
    named = _PULL_REQUEST_REFERENCE.match(reference)
    return named and _numbered_identity(named[1] or DEFAULT_HOST, named[2], int(named[3]))


def _url_identity(url: str) -> tuple[Key, str]:
    parts = _PULL_REQUEST_URL.match(url)
    key: Key = (
        (parts[1].lower(), parts[2].lower(), int(parts[3])) if parts else (url.lower().rstrip("/"),)
    )
    return key, url


def _numbered_identity(host: str, repository: str, number: int) -> tuple[Key, str]:
    return (host.lower(), repository.lower(), number), f"https://{host}/{repository}/pull/{number}"
