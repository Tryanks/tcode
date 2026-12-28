#!/usr/bin/env bash
set -euo pipefail

tag="$1"
source="docs/releases/$tag.md"
title="$(sed -n '1s/^# //p' "$source")"
case "$title" in
  "$tag" | "$tag — "*) printf '%s\n' "$title" ;;
  *)
    echo "$source must begin with '# $tag' or '# $tag — <theme>'" >&2
    exit 1
    ;;
esac
