"""Tcode's MCP surface as `crates/runtime/examples/mcp_surface.rs` exports it."""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

SURFACE_VERSION = 1
DEFAULT_SURFACE_PATH = Path("/tmp/tcode-eval/surface.json")
DEFAULT_VARIANT = "default"
ROLE_VARIANTS = {"top": "default", "delegated-child": "subagent"}


class SurfaceError(ValueError):
    pass


@dataclass(frozen=True, eq=False)
class ServerSurface:
    name: str
    variant: str
    initialize: dict[str, Any]
    tools: list[dict[str, Any]]

    @property
    def instructions(self) -> str | None:
        return self.initialize.get("instructions")

    @property
    def tool_names(self) -> list[str]:
        return [tool["name"] for tool in self.tools]

    def tool(self, name: str) -> dict[str, Any] | None:
        return next((tool for tool in self.tools if tool["name"] == name), None)


@dataclass(frozen=True, eq=False)
class Surface:
    servers: dict[str, dict[str, ServerSurface]]
    injected: dict[str, str]
    source: Path | None = field(default=None)

    @classmethod
    def load(cls, path: Path | str = DEFAULT_SURFACE_PATH) -> Surface:
        path = Path(path)
        return cls.from_json(json.loads(path.read_text(encoding="utf-8")), source=path)

    @classmethod
    def from_json(cls, data: dict[str, Any], source: Path | None = None) -> Surface:
        if data.get("version") != SURFACE_VERSION:
            raise SurfaceError(
                f"surface version {data.get('version')!r}, this eval reads version {SURFACE_VERSION}"
            )
        servers: dict[str, dict[str, ServerSurface]] = {}
        for server in data["servers"]:
            servers[server["name"]] = {
                variant["variant"]: ServerSurface(
                    name=server["name"],
                    variant=variant["variant"],
                    initialize=variant["initialize"],
                    tools=variant["tools"],
                )
                for variant in server["variants"]
            }
        return cls(servers=servers, injected=dict(data.get("injected", {})), source=source)

    @property
    def server_names(self) -> list[str]:
        return list(self.servers)

    def server(self, name: str, variant: str = DEFAULT_VARIANT) -> ServerSurface:
        variants = self.servers.get(name)
        if variants is None:
            raise SurfaceError(f"the surface has no server {name!r}")
        if variant not in variants:
            raise SurfaceError(f"server {name!r} has no variant {variant!r}")
        return variants[variant]

    def for_role(self, role: str, exclude: frozenset[str] = frozenset()) -> list[ServerSurface]:
        if role not in ROLE_VARIANTS:
            raise SurfaceError(f"no surface variant is defined for role {role!r}")
        wanted = ROLE_VARIANTS[role]
        chosen = []
        for name, variants in self.servers.items():
            if name in exclude:
                continue
            chosen.append(variants[wanted] if wanted in variants else self.server(name))
        return chosen

    def injected_text(self, key: str) -> str:
        if key not in self.injected:
            raise SurfaceError(f"the surface injects no text under {key!r}")
        return self.injected[key]
