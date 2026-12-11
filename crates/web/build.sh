#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../fuju"
dotnet publish Web/Web.csproj -c Release -o ../target/fuju-web
