"""One launcher per agent harness."""

from __future__ import annotations

from functools import cache
from importlib import import_module

from .base import Launcher

LAUNCHERS = {
    "claude": ("tcode_evals.harness.claude", "ClaudeLauncher"),
    "codex": ("tcode_evals.harness.codex", "CodexLauncher"),
    "pi": ("tcode_evals.harness.pi", "PiLauncher"),
}


@cache
def get_launcher(name: str) -> Launcher:
    if name not in LAUNCHERS:
        raise ValueError(f"no launcher for harness {name!r}; known: {sorted(LAUNCHERS)}")
    module, launcher = LAUNCHERS[name]
    return getattr(import_module(module), launcher)()


def native_tools() -> dict[str, frozenset[str]]:
    return {name: get_launcher(name).native_tools for name in LAUNCHERS}
