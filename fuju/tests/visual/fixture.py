"""A synthetic, provider-free conversation shared by the original and Fuju Linux clients."""

import json
from pathlib import Path


def write_fixture(directory: Path, theme: str, width: int, height: int, project: Path) -> None:
    directory.mkdir()
    when = 1704067200
    threads = [
        ("filter-notes", "Search notebook titles"),
        ("sample-notes", "Add sample notebooks"),
        ("release-notes", "Draft the release notes"),
    ]
    sessions = [
        {
            "id": id_,
            "title": title,
            "provider": "codex",
            "cwd": str(project),
            "project_id": "notebooks",
            "model": "gpt-5.4",
            "created_at": when - 3600,
            "updated_at": when - index * 60,
        }
        for index, (id_, title) in enumerate(threads)
    ]
    (directory / "sessions.json").write_text(json.dumps({
        "projects": [{"id": "notebooks", "name": "Field Notes", "root": str(project), "created_at": when - 7200}],
        "sessions": sessions,
    }))
    (directory / "settings.json").write_text(json.dumps({
        "theme_mode": theme,
        "language": "en",
        "sidebar_layout": "grouped",
        "provider_update_checks_disabled": True,
        "remote_hosting_enabled": False,
    }))
    (directory / "mobile.json").write_text(json.dumps({
        "appearance": theme,
        "device_name": "Fixture desktop",
        "language": "en",
        "sidebar_layout": "grouped",
        "sidebar_collapsed": False,
        "window_size": [width, height],
    }))
    agents = [
        {"id": "fixture-notes", "name": "Notebook Assistant", "version": "1.0.0",
         "description": "Local fixture for organizing notebook entries."},
        {"id": "fixture-review", "name": "Review Assistant", "version": "1.0.0",
         "description": "Local fixture for reviewing a notebook change."},
    ]
    (directory / "acp-registry.json").write_text(json.dumps({
        "fetched_at": 4102444800, "registry": {"agents": agents},
    }))
    user = "Search notebook titles without matching letter case."
    assistant = ("The filter now normalizes the query and the title.\n\n"
                 "- Extra spaces are ignored.\n- An empty query shows all notebooks.\n\n"
                 "`Field Notes` now matches `field notes`.")
    rows = [
        {"type": "turn_started", "turn_id": "first"},
        {"type": "item_completed", "id": "question",
         "content": {"kind": "user_message", "text": user}},
        {"type": "item_completed", "id": "answer",
         "content": {"kind": "assistant_message", "text": assistant}},
        {"type": "turn_completed", "turn_id": "first", "status": "completed", "usage": None},
    ]
    lines = [json.dumps({"ts": 1000 * (when - 120 + index), "event": event}) for index, event in enumerate(rows)]
    (directory / "filter-notes.jsonl").write_text("\n".join(lines) + "\n")
