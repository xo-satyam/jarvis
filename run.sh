#!/usr/bin/env bash
# Launch JARVIS. Pass --features "llama whisper piper audio" to enable native ML.
set -euo pipefail
cd "$(dirname "$0")"
source "$HOME/.cargo/env" 2>/dev/null || true

case "${1:-run}" in
  test)  cargo test -p jarvis-core ;;
  build) cargo build -p jarvis "${@:2}" ;;
  *)     cargo run -p jarvis "${@:2}" ;;
esac
