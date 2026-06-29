#!/usr/bin/env bash
# Launch JARVIS with full local voice (triple-⌘ → listen → act → speak).
# First run downloads the whisper model (~75–150MB).
#
# macOS permissions (granted to the app that LAUNCHES the binary — i.e. your
# terminal when you run this script, or "JARVIS" once bundled):
#   • Microphone       — speech capture
#   • Accessibility    — triple-⌘ activation AND "read selection"
#   • Screen Recording — "what's on my screen?" / OCR. WITHOUT THIS, macOS hands
#     back a blank frame and the vision model makes things up. Grant it in
#     System Settings → Privacy & Security → Screen Recording, then restart.
# Run `./run.sh perms` to open the relevant settings panes.
set -euo pipefail
cd "$(dirname "$0")"
source "$HOME/.cargo/env" 2>/dev/null || true

case "${1:-run}" in
  test)     cargo test -p jarvis-core ;;
  notalk)   cargo run -p jarvis ;;                       # text/orb only, no STT
  build)    cargo build -p jarvis --features voice "${@:2}" ;;
  perms)    # Open the macOS permission panes JARVIS needs.
            open "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            open "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            open "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
            echo "Opened Screen Recording, Accessibility, and Microphone settings." ;;
  *)        cargo run  -p jarvis --features voice "${@:2}" ;;
esac
