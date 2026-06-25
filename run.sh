#!/usr/bin/env bash
# Launch JARVIS with full local voice (triple-⌘ → listen → act → speak).
# First run downloads the whisper model (~75–150MB) and needs macOS
# Accessibility (triple-⌘) + Microphone permissions.
set -euo pipefail
cd "$(dirname "$0")"
source "$HOME/.cargo/env" 2>/dev/null || true

case "${1:-run}" in
  test)     cargo test -p jarvis-core ;;
  notalk)   cargo run -p jarvis ;;                       # text/orb only, no STT
  build)    cargo build -p jarvis --features voice "${@:2}" ;;
  *)        cargo run  -p jarvis --features voice "${@:2}" ;;
esac
