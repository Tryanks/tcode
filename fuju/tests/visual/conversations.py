"""Real conversation routes, driven from the same offline store in GPUI and Fuju."""
import json
import os
import shutil
from pathlib import Path


def write_scene(profile, scene, project):
    if scene not in {"chat", "draft", "queue", "empty-no-project", "worklog", "approval", "question", "markdown"}:
        raise ValueError(f"unknown conversation scene: {scene}")
    journal = profile / "filter-notes.jsonl"
    if scene == "empty-no-project":
        (profile / "sessions.json").write_text(json.dumps({"projects": [], "sessions": []}))
        journal.unlink()
        return
    if scene in {"chat", "queue", "draft", "approval", "question"}:
        return
    records = [json.loads(row) for row in journal.read_text().splitlines()]
    def add(event, **fields):
        records.append({"ts": records[-1]["ts"] + 1000, "event": {"type": event, **fields}})
    def item(id_, kind, **fields):
        add("item_completed", id=id_, content={"kind": kind, **fields})
    add("turn_started", turn_id="second")
    if scene == "markdown":
        item("question-2", "user_message", text="Show the normalization helper and its complexity.")
        item("code", "assistant_message", text="### Normalization helper\n\n"
             "The filter normalizes each title once.\n\n"
             "```typescript\nconst searchKey = (title: string) => title.trim().toLowerCase();\n```\n\n"
             "For a title of length $n$, the operation takes $O(n)$ time.")
        add("turn_completed", turn_id="second", status="completed", usage=None)
    elif scene == "worklog":
        item("question-2", "user_message", text="Verify the change in the search helper.")
        item("inspection", "command_execution", command="git diff --stat", output="search.ts | 2 +-\n",
             exit_code=0, status="completed")
        item("lookup", "tool_call", name="Read", input={"file_path": "search.ts"}, output="Search helper loaded.", status="completed")
        item("verification", "assistant_message", text="The search helper now trims spaces before comparing titles.")
        add("turn_changes_updated", turn_id="second", completeness="exact", changes=[{
            "path": "search.ts", "kind": "modify",
            "diff": "@@ -1 +1 @@\n-export const key = title.toLowerCase();\n+export const key = title.trim().toLowerCase();"}])
        add("turn_completed", turn_id="second", status="completed", usage=None)
    journal.write_text("\n".join(json.dumps(record) for record in records) + "\n")


def configure_live_scene(sandbox, env, scene):
    # Drive the ordinary provider protocol locally. This executable never invokes a model or a command.
    directory = sandbox / "bin"
    directory.mkdir()
    executable = directory / "codex"
    shutil.copyfile(Path(__file__).with_name("fixture_codex.py"), executable)
    executable.chmod(0o755)
    env["PATH"] = str(directory) + os.pathsep + env["PATH"]
    env["TCODE_VISUAL_REQUEST"] = scene


def capture_conversation(driver, scene):
    def fill_composer(value, witness):
        # A just-hydrated chat may replace its initial editor between mouse-down and typing.
        # Keep a copied scope, select the current input and verify the visible draft before submitting.
        point = driver.find_text("commands", x_min=255, timeout=18)
        for attempt in range(3):
            driver.click(*point)
            driver.key("ctrl+a")
            driver.input("type", "--clearmodifiers", "--delay", 12, value)
            try:
                driver.find_text(witness, x_min=255, y_min=max(0, point[1] - 40), timeout=5)
                return
            except LookupError:
                if attempt == 2:
                    raise
                try:
                    point = driver.find_text("Ask anything", x_min=255, timeout=3)
                except LookupError:
                    pass

    def frame():
        # GPU startup, SQLite migration and first subscription settle independently on a cold profile.
        driver.find_text("Settings", x_max=255, timeout=100)
        if scene != "empty-no-project":
            try:
                driver.find_text("commands", x_min=255, timeout=5)
            except LookupError:
                # A cold subscription may populate the sidebar before the active pane.
                _, settled_y = driver.find_text("Settled", x_max=255, timeout=80)
                try:
                    driver.find_text("Search notebook", x_max=255, y_min=settled_y, timeout=3)
                except LookupError:
                    driver.click(80, settled_y)
                driver.click_text("Search notebook", x_max=255, y_min=settled_y, timeout=20)
                driver.find_text("commands", x_min=255, timeout=60)
        if scene == "draft":
            _, y = driver.find_text("Field Notes", x_max=245)
            driver.input("mousemove", 180, y)
            driver.click(235, y)
            driver.find_text("Continue a recent thread", x_min=255, timeout=55)
            driver.capture(scene, "Continue a recent thread", x_min=255)
        elif scene == "queue":
            for message in ("Review the notebook filter", "Check the empty query"):
                fill_composer("/later 23:59 " + message, message)
                driver.key("Return")
                driver.find_text("commands", x_min=255, timeout=18)
            driver.find_text("Check the empty query", x_min=255, timeout=20)
            driver.capture(scene, "Review the notebook filter", x_min=255)
        elif scene in {"approval", "question"}:
            fill_composer("Please review the notebook patch.", "review the notebook patch")
            driver.key("Return")
            witness = "git diff --check" if scene == "approval" else "Recently edited"
            driver.capture(scene, witness, x_min=255)
        elif scene == "empty-no-project":
            driver.find_text("What's next", x_min=255, timeout=45)
            driver.find_text("commands", x_min=255, timeout=20)
            driver.capture(scene, "Quick thread", x_min=255)
        else:
            witness = {"chat": "Extra spaces are ignored", "markdown": "Normalization helper",
                       "approval": "Allow once", "question": "Recently edited",
                       "worklog": "1 command"}[scene]
            driver.capture(scene, witness, x_min=255)
    driver.attempt(scene, frame)
    if scene == "worklog":
        def expand():
            # The compact command summary above the earlier turn also says "1 command".
            # Only the group following this question contains both the command and the file read.
            _, question_y = driver.find_text("Verify the change", x_min=255)
            try:
                driver.click_text("1 command", x_min=255, y_min=question_y)
            except LookupError:
                # On the dark theme OCR can join the count to the preceding
                # "tool call" marker. The command label is on the same button.
                driver.click_text("command", x_min=255, y_min=question_y)
            driver.find_text("Read", x_min=255, y_min=question_y)
            driver.capture("worklog-expanded", "Read", x_min=255)
        driver.attempt("worklog-expanded", expand)
