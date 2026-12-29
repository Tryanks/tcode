#!/usr/bin/env bash
set -euo pipefail

ndk=27.1.12297006
sdkmanagers=("$ANDROID_HOME"/cmdline-tools/*/bin/sdkmanager)
sdkmanager="${sdkmanagers[-1]}"
yes 2>/dev/null | "$sdkmanager" --licenses >/dev/null || true
"$sdkmanager" "ndk;$ndk"
{
  echo "ANDROID_NDK_HOME=$ANDROID_HOME/ndk/$ndk"
  echo "ANDROID_NDK_ROOT=$ANDROID_HOME/ndk/$ndk"
} >> "$GITHUB_ENV"

"$(dirname "$0")/tool.sh" cargo-ndk
