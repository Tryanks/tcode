#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../fuju"
dotnet publish Web/Web.csproj -c Release -o ../target/fuju-web

# A second publish can leave obsolete fingerprinted assemblies next to the current site.
# The headless host embeds files from wwwroot, so retain exactly the SDK's published assets.
python3 - <<'PY'
import json
from pathlib import Path

published = Path('../target/fuju-web')
site = published / 'wwwroot'
manifest = json.loads((published / 'Tcode.staticwebassets.endpoints.json').read_text())
assets = {endpoint['AssetFile'] for endpoint in manifest['Endpoints']}
required = {
    'index.html', 'auth.mjs', 'outbox.mjs', 'preferences.mjs',
    'markup.mjs', 'markup-worker.mjs', 'tcode-markup.wasm',
}
missing = required.difference(assets)
if missing:
    raise SystemExit('Missing browser assets: ' + ', '.join(sorted(missing)))
for path in site.rglob('*'):
    if path.is_file() and path.relative_to(site).as_posix() not in assets:
        path.unlink()
PY
