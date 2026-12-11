"""Embed browser authentication copy from the shared locale files."""
import json
import re
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[2]
translations = {}
for language in ("en", "zh-CN", "ja"):
    block = (root / "locales" / f"{language}.yml").read_text().split("\nweb_auth:\n", 1)[1]
    entries = {}
    for line in block.splitlines():
        if not line.startswith("  "):
            break
        key, value = line.strip().split(": ", 1)
        entries[key] = json.loads(value)
    translations[language] = entries
source = (root / "crates/web/static/auth.mjs").read_text()
version = re.search(r"pub const PROTOCOL_VERSION: u32 = (\d+);", (root / "crates/protocol/src/lib.rs").read_text())
if version is None:
    raise ValueError("Cannot read the browser protocol version")
source += f"\nexport const protocolVersion = {version.group(1)};\n"
dist = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "crates/web/dist"
dist.mkdir(parents=True, exist_ok=True)
(dist / "auth.mjs").write_text(source.replace("__AUTH_LOCALES__", json.dumps(translations, ensure_ascii=False)))
