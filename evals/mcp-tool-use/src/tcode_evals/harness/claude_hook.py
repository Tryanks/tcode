"""Claude Code PreToolUse hook: asks the eval's gate about one tool call and blocks it on any failure."""

from __future__ import annotations

import json
import os
import sys
import urllib.request

BLOCK = 2
DECISIONS = ("allow", "ask", "deny")
GATE_URL_ENV = "TCODE_EVAL_GATE_URL"
GATE_TOKEN_ENV = "TCODE_EVAL_GATE_TOKEN"
GATE_TIMEOUT_ENV = "TCODE_EVAL_GATE_TIMEOUT_S"
GATE_SILENT = "The eval gate did not answer"


def main() -> int:
    try:
        request = urllib.request.Request(
            os.environ[GATE_URL_ENV],
            data=sys.stdin.buffer.read(),
            headers={
                "Authorization": f"Bearer {os.environ[GATE_TOKEN_ENV]}",
                "Content-Type": "application/json",
            },
        )
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with opener.open(request, timeout=float(os.environ[GATE_TIMEOUT_ENV])) as response:
            answer = json.loads(response.read())
        if answer["hookSpecificOutput"]["permissionDecision"] not in DECISIONS:
            raise ValueError("no decision")
    except Exception as error:
        print(f"{GATE_SILENT} ({type(error).__name__}), so this call is blocked.", file=sys.stderr)
        return BLOCK
    json.dump(answer, sys.stdout)
    return 0


if __name__ == "__main__":
    try:
        code = main()
    except BaseException:
        code = BLOCK
    sys.exit(code)
