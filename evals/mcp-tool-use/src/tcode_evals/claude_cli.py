"""How this eval starts the `claude` CLI apart from the user's own configuration."""

from __future__ import annotations

import os

CLAUDE_BINARY = "claude"
ISOLATION_ARGS = ("--setting-sources", "", "--strict-mcp-config", "--no-session-persistence")
ISOLATION_ENV = {
    "CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1",
    "ENABLE_CLAUDEAI_MCP_SERVERS": "false",
    "DISABLE_AUTOUPDATER": "1",
    "GIT_CONFIG_GLOBAL": "/dev/null",
    "GIT_CONFIG_NOSYSTEM": "1",
}
LOGIN_ENV = frozenset(
    {
        "CLAUDE_CONFIG_DIR",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
    }
)


def isolated_env(extra: dict[str, str] | None = None) -> dict[str, str]:
    env = {
        name: value
        for name, value in os.environ.items()
        if not name.startswith("CLAUDE") or name in LOGIN_ENV
    }
    env.update(ISOLATION_ENV)
    env.update(extra or {})
    return env
