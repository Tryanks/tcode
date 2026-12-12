#!/usr/bin/env python3
"""A local app-server fixture for live approval and question screens in both clients.

Only test data is emitted over stdin/stdout. No command, model or network is used.
"""
import json
import os
import sys
from pathlib import Path


def send(message):
    print(json.dumps(message), flush=True)


def main():
    if "--version" in sys.argv:
        print("codex-cli 0.167.0")
        return
    if "app-server" not in sys.argv:
        return
    scenario = os.environ["TCODE_VISUAL_REQUEST"]
    cwd = os.getcwd()
    thread_id = "notebook-fixture-thread"
    turn = {"id": "notebook-fixture-turn", "items": [], "status": "inProgress", "error": None}
    for line in sys.stdin:
        request = json.loads(line)
        rpc, method = request.get("id"), request.get("method")
        if rpc is None or not method:
            continue
        params = request.get("params") or {}
        if method == "initialize":
            result = {"userAgent": "codex_cli_rs/0.167.0", "codexHome": str(Path.home() / ".codex"),
                      "platformFamily": "unix", "platformOs": "linux"}
        elif method in {"thread/start", "thread/resume"}:
            cwd = params.get("cwd") or cwd
            thread_id = params.get("threadId") or thread_id
            thread = {"id": thread_id, "sessionId": thread_id, "forkedFromId": None, "parentThreadId": None,
                      "preview": "", "ephemeral": False, "historyMode": "paginated", "modelProvider": "openai",
                      "model": "gpt-5.4", "reasoningEffort": None, "createdAt": 1704067200,
                      "updatedAt": 1704067200, "status": {"type": "idle"}, "path": None, "cwd": cwd,
                      "cliVersion": "0.167.0", "source": "appServer", "projectId": None, "turns": []}
            result = {"thread": thread, "model": "gpt-5.4", "modelProvider": "openai", "serviceTier": None,
                      "cwd": cwd, "approvalPolicy": "on-request", "approvalsReviewer": "user",
                      "sandbox": {"type": "workspaceWrite", "writableRoots": [], "networkAccess": False,
                                  "excludeTmpdirEnvVar": False, "excludeSlashTmp": False},
                      "activePermissionProfile": None, "reasoningEffort": None}
        elif method == "turn/start":
            result = {"turn": turn}
        else:
            result = {"data": [], "nextCursor": None}
        send({"id": rpc, "result": result})
        if method != "turn/start":
            continue
        context = {"threadId": thread_id, "turnId": turn["id"], "itemId": "inspect-notebook"}
        send({"method": "turn/started", "params": {"threadId": thread_id, "turn": turn}})
        if scenario == "approval":
            send({"id": 701, "method": "item/commandExecution/requestApproval",
                  "params": {**context, "kind": "command", "startedAtMs": 1, "environmentId": None,
                             "command": "git diff --check", "cwd": cwd}})
        elif scenario == "question":
            question = {"id": "ordering", "header": "Search ordering", "question": "Which sort order should the notebook use?",
                        "isOther": False, "isSecret": False, "options": [
                            {"label": "Recently edited", "description": "Most recent change first"},
                            {"label": "Alphabetical", "description": "Sort by notebook title"}]}
            send({"id": 702, "method": "item/tool/requestUserInput",
                  "params": {**context, "isBlocking": True, "autoResolutionMs": None, "questions": [question]}})


if __name__ == "__main__":
    main()
