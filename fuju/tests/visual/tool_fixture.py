"""Offline snapshots for a linked pull request and an existing child agent."""

import base64
from io import BytesIO
import json

from PIL import Image, ImageDraw


def write_tools_fixture(profile, project, overview=False):
    index = profile / "sessions.json"
    sessions = json.loads(index.read_text())
    lead = sessions["sessions"][0]
    lead["pull_requests"] = [{
        "key": {"host": "code.example.invalid", "repository": "fixture/field-notes", "number": 17},
        "source": "manual",
        "url": "https://code.example.invalid/fixture/field-notes/pull/17",
        "linked_at": 1704067100,
        "sync_error": {"reason": "host_disabled"},
        "snapshot": {
            "state": "open", "title": "Normalize notebook search",
            "head_branch": "normalize-search", "base_branch": "main",
            "is_draft": False, "synced_at": 1704067100,
            "author": {"login": "notebook-editor"}, "additions": 4, "deletions": 1,
            "changed_files": 1, "review_decision": "approved", "checks_state": "passing",
            "mergeability": "clean",
        },
    }]
    sessions["sessions"].append({
        "id": "review-notebook-matching", "parent_session_id": lead["id"],
        "title": "Review notebook matching", "cwd": str(project), "project_id": "notebooks",
        "provider": "codex", "model": "gpt-5.4", "created_at": 1704067000, "updated_at": 1704067010,
    })
    if overview:
        lead["fork_origin"] = {"thread_id": "sample-notes", "title": "Add sample notebooks"}
        write_activity(profile, lead)
    index.write_text(json.dumps(sessions))


def write_activity(profile, thread):
    # An offline computer-use attachment, stored once in the journal like any observed screen.
    screen = Image.new("RGB", (320, 152), "#eff3f7")
    draw = ImageDraw.Draw(screen)
    draw.rectangle((0, 0, 320, 35), fill="#305971")
    draw.text((12, 10), "Field Notes", fill="white")
    draw.rounded_rectangle((12, 45, 308, 72), radius=4, fill="white", outline="#a0afba")
    draw.text((19, 53), "Search notebooks:  field", fill="#243844")
    draw.text((16, 88), "Field notebook", fill="#243844")
    draw.text((16, 114), "Fieldwork notes", fill="#243844")
    data = BytesIO()
    screen.save(data, format="PNG")

    path = profile / (thread["id"] + ".jsonl")
    events = [json.loads(line) for line in path.read_text().splitlines()]

    def event(kind, **fields):
        events.append({"ts": events[-1]["ts"] + 1000, "event": {"type": kind, **fields}})

    def item(identifier, kind, **fields):
        event("item_completed", id=identifier, content={"kind": kind, **fields})

    thread["goal"] = {"objective": "Review filtered notebook results", "status": "active", "tokens_used": 843,
                      "token_budget": 4000, "checks": 1, "last_check": "Reviewed the search match"}
    event("turn_started", turn_id="review")
    event("goal_updated", goal=thread["goal"])
    event("plan_updated", turn_id="review", explanation="Review the change",
          steps=[{"step": "Read the search helper", "status": "completed"}])
    item("screen", "tool_call", name="tcode_computer_use/observe_ui", input={},
         output="Observed the notebook list.", status="completed",
         image_reads=[{"media_type": "image/png", "data_base64": base64.b64encode(data.getvalue()).decode()}])
    item("checks", "command_execution", command="Check the notebook filter", input=[], output="All checks passed.",
         exit_code=0, status="completed")
    event("turn_changes_updated", turn_id="review", changes=[{"path": "search.ts", "kind": "modify",
          "diff": "@@ -1 +1 @@\n-export const notebooks = [];\n+export const notebooks = entries;\n"}], completeness="exact")
    event("turn_completed", turn_id="review", status="completed", usage=None)
    path.write_text("".join(json.dumps(record) + "\n" for record in events))
