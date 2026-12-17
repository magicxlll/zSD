#!/usr/bin/env bash
set -euo pipefail

# Automatically harvests zSD lessons, reference cases & snapshot into zapp-brain.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

if [ "${ZAPP_BRAIN_SKIP_SYNC:-0}" = "1" ]; then
  exit 0
fi

BRAIN_BIN=""
if command -v zapp-brain >/dev/null 2>&1; then
  BRAIN_BIN="$(command -v zapp-brain)"
elif [ -x "$HOME/.zapp-brain/bin/zapp-brain" ]; then
  BRAIN_BIN="$HOME/.zapp-brain/bin/zapp-brain"
fi

if [ -z "$BRAIN_BIN" ]; then
  echo "[zapp-brain] CLI not installed on this runner; skipping brain harvest."
  exit 0
fi

ARGS=("harvest" "--app" "zsd" "--from-dir" "$ROOT_DIR" "--push")
if [ "${ZAPP_BRAIN_NO_PUSH:-0}" = "1" ]; then
  ARGS+=("--no-push" "--no-pull")
fi

exec "$BRAIN_BIN" "${ARGS[@]}"
