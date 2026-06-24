# J.A.R.V.I.S. — Cross-Platform, All-Local AI Assistant

An autonomous reasoning assistant for your computer. Not a chatbot, not a
website, not Mac-only. One Rust core + a Tauri webview orb. Runs entirely
on-device — no cloud, no API keys, no servers, **$0/month forever**.

This repository implements the architecture in `JARVIS_PLAN_v4.md` (Plan v6)
and `JARVIS_EXECUTION_PLAN.md`.

## Architecture

```
jarvis/
├── core/                 # jarvis-core: ALL platform-agnostic logic (lib, 127+ tests)
│   └── src/
│       ├── error.rs          # Error Recovery Decision Tree (RETRYABLE/DEGRADED/FATAL)
│       ├── settings.rs       # Settings schema + validation (Spec E)
│       ├── state.rs          # Orb state machine + ARIA labels
│       ├── manager.rs        # JarvisManager — central state owner & pipeline
│       ├── activation/       # Triple-press detector (600ms window)
│       ├── router/           # Normalizer + reflex engine + routing (Layer 1)
│       ├── llm/              # Model tiers, lifecycle, download (SHA-256), backend trait (Layer 2)
│       ├── agent/            # JSON plan parse + registry validation + execute (Layer 3)
│       ├── audio/            # VAD, sentence chunker, STT/TTS traits, cpal capture
│       ├── vision/           # Screen classify fast-path (ERROR/DIALOG/EMPTY/TEXT)
│       ├── tools/            # Tool trait + registry + system/file/web tools
│       ├── safety/           # Permissions, trust boundary, transaction/rollback
│       ├── memory/           # SQLite + FTS5 + vector index, conversation ring buffer
│       ├── monitor/          # Battery/CPU/RAM snapshots + recommendation rules
│       ├── power.rs          # 5-tier battery state machine (Spec B)
│       ├── personality.rs    # British, calm, signature phrases
│       ├── plugins/          # JSON-RPC 2.0 host + static import scanner (Spec D)
│       ├── observability/    # Metrics, traces, localhost dashboard (Plan §13)
│       └── platform/         # Per-OS trait impls (mac/win/linux)
├── src-tauri/            # Thin Tauri v2 shell: window, tray, hotkey, IPC commands
└── src/                  # Webview frontend: orb (HTML/CSS), control panel, dashboard
```

**~90% shared Rust code.** The core has zero dependency on Tauri so it builds
and tests in seconds without a webview.

## The three intelligence layers (Plan §3)

1. **Reflex (<5ms, no model):** pre-compiled hash map, 30+ commands, two-phase
   exact/parameterized match. 60–70% of daily interactions.
2. **Reasoning (local LLM):** falls through when reflex misses. FAST (3B) /
   REASONING (8B) tiers behind a backend trait; lazy load + idle unload.
3. **Agent mode (opt-in):** LLM emits a JSON plan at temp 0, every step
   validated against the tool registry (hallucinated tools rejected),
   risky steps gated by confirmation.

## Safety (Plan §5–§7)

- **Permission engine:** risk bands AUTO / ASK_ONCE / ALWAYS_ASK / HARD_BLOCK,
  with dynamic context modifiers (protected dir, system dir, git, bulk count)
  and confirmation readback.
- **Trust boundary:** real-time speech is trusted; web/email/OCR/PDF/calendar
  content is untrusted → read-only, exactly one call, anti-chaining.
- **Transaction/rollback:** checkpoints, reverse-order undo, disk pre-check,
  irreversible-step flagging.

## Build & run

Prereqs: Rust (stable), and on Linux the usual WebKitGTK dev packages.

```bash
# Fast: core library + all unit tests (no webview needed)
cargo test -p jarvis-core

# Full desktop app
cargo run -p jarvis
# or: ./run.sh
```

### Native ML backends (opt-in)

The heavy native runtimes are feature-gated so the project builds and runs
out of the box with deterministic stubs. Enable them once models are present:

```bash
cargo run -p jarvis --features "llama whisper piper audio"
```

- `audio`  — live microphone capture via cpal
- `whisper`— whisper.cpp STT
- `llama`  — llama.cpp LLM/vision inference
- `piper`  — Piper neural TTS

Until enabled, JARVIS uses: cpal-free stub STT, the OS system voice for TTS
(`say` / SAPI / spd-say), and a deterministic stub LLM — so the full pipeline
(activation → route → tool → reply → orb state) works end-to-end today.

## Activation (Plan §2.1)

- **Primary:** triple-tap the platform modifier (⌘ on macOS, Ctrl elsewhere)
  within 600ms — observed by a listen-only event tap, keystrokes pass through.
- **Secondary:** global hotkey `Ctrl+Alt+Space` (configurable).
- **Tertiary:** tray icon → Listen, or the control panel's text box.

## Observability

Local dashboard at `http://127.0.0.1:54321` (loopback only, no auth). Live
counters, latency p50/p95 vs the plan's hard budgets, and budget-violation
counts.

## Privacy

Mic closed until activated. Screen captured only on an explicit screen
question. Nothing leaves the device. Memory encrypted at rest (SQLCipher slot).
"Forget everything" / "forget [topic]" honored.

> **IP note:** "JARVIS" is a Marvel trademark — fine for personal use, rename
> for distribution.
