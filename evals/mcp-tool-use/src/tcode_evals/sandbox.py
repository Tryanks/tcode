"""The per-sample directory a harness works in, and the virtual repo root mapped onto it."""

from __future__ import annotations

import json
import os
import re
import shutil
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import Any

EVAL_ROOT = Path("/tmp/tcode-eval")
VIRTUAL_ROOT = PurePosixPath("/home/user/project")
SANDBOX_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*")
SNAPSHOT_MAX_FILES = 60
SNAPSHOT_MAX_BYTES = 40_000


class SandboxError(ValueError):
    pass


def _swap_root(text: str, root: str, replacement: str) -> str:
    return re.sub(re.escape(root) + r"(?![\w-]|\.\w)", lambda _: replacement, text)


@dataclass(frozen=True)
class Sandbox:
    id: str
    root: Path
    state: Path

    @classmethod
    def create(cls, sandbox_id: str, files: Any = None, base: Path = EVAL_ROOT) -> Sandbox:
        if not SANDBOX_ID.fullmatch(sandbox_id):
            raise SandboxError(f"unusable sandbox id {sandbox_id!r}")
        sandbox = cls(
            id=sandbox_id,
            root=Path(os.path.realpath(base / "sandboxes" / sandbox_id)),
            state=Path(os.path.realpath(base / "state" / sandbox_id)),
        )
        for directory in (sandbox.root, sandbox.state):
            shutil.rmtree(directory, ignore_errors=True)
            directory.mkdir(parents=True)
        for name, content in (files if isinstance(files, dict) else {}).items():
            target = sandbox.resolve(name)
            if target is None:
                sandbox.remove()
                raise SandboxError(f"world file {name!r} lies outside {VIRTUAL_ROOT}")
            target.parent.mkdir(parents=True, exist_ok=True)
            text = content if isinstance(content, str) else json.dumps(content, indent=2)
            target.write_text(text, encoding="utf-8")
        return sandbox

    def remove(self) -> None:
        for directory in (self.root, self.state):
            shutil.rmtree(directory, ignore_errors=True)

    def resolve(self, path: str) -> Path | None:
        pure = PurePosixPath(path)
        if path.startswith("~"):
            return None
        if pure.is_absolute():
            if pure.is_relative_to(VIRTUAL_ROOT):
                candidate = self.root / pure.relative_to(VIRTUAL_ROOT)
            else:
                candidate = Path(pure)
        else:
            candidate = self.root / pure
        real = Path(os.path.realpath(candidate))
        return real if real == self.root or self.root in real.parents else None

    def virtual(self, text: str) -> str:
        return _swap_root(text, str(self.root), str(VIRTUAL_ROOT))

    def real(self, text: str) -> str:
        return _swap_root(text, str(VIRTUAL_ROOT), str(self.root))

    def snapshot(self) -> dict[str, str]:
        files: dict[str, str] = {}
        budget = SNAPSHOT_MAX_BYTES
        for path in sorted(self.root.rglob("*")):
            if not path.is_file() or path.is_symlink():
                continue
            if len(files) >= SNAPSHOT_MAX_FILES or budget <= 0:
                files["…"] = "(more files not shown)"
                break
            try:
                content = path.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                content = "(binary)"
            content = content[:budget]
            budget -= len(content)
            files[str(path.relative_to(self.root))] = content
        return files
