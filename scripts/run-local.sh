#!/usr/bin/env bash
# Local run of adapterd with the SQLite profile.
# First argument — path to the config (default adapter.yaml).
set -euo pipefail
cd "$(dirname "$0")/.."

CONFIG="${1:-adapter.yaml}"
if [ ! -f "$CONFIG" ]; then
  echo "Конфиг не найден: $CONFIG" >&2
  echo "Скопируйте образец: cp config/adapter.example.yaml adapter.yaml" >&2
  exit 1
fi

export RUST_LOG="${RUST_LOG:-info}"
exec cargo run -p adapterd -- "$CONFIG"
