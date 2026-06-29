# J.A.R.V.I.S. — A Local-First Voice Assistant for Your Desktop

A voice- and text-driven assistant built as one **Rust core** plus a thin
**Tauri v2** webview "orb". It runs your reasoning on a **local LLM (via
[Ollama](https://ollama.com))** — no cloud account, no API keys, no
per-token bill. Speak to it, type to it, or let it act on your machine
through a permission-gated tool layer.

> **Status: early / alpha (v0.1.0).** The architecture is in place and the
> Rust core is well tested (166 tests passing), but this is a personal
> project under active development — not a packaged, signed, install-and-go
> product yet. See [Current state](#current-state) for the honest breakdown.

---

## What it actually does today

- **Activate hands-free** — triple-tap ⌘ (macOS, via a listen-only
  `CGEventTap`; keystrokes pass through), a global hotkey, the tray icon, or
  the control-panel text box.
- **Reflex commands (no model, <5 ms)** — a compiled hash-map handles ~30+
  everyday commands directly: `open <app>`, `type <text>`, copy/paste/undo,
  volume up/down, `weather in <city>`, `search for <query>`, and more.
- **Reason with a local LLM** — anything that isn't a reflex falls through to
  Ollama (`llama3.2:3b` for fast, `llama3.1:8b` for harder questions). The app
  auto-starts `ollama serve` if it's installed.
- **Agent mode (opt-in)** — the model emits a JSON plan at temperature 0;
  every step is validated against the tool registry (hallucinated tools are
  rejected) and risky steps require confirmation.
- **Research** — `research <topic>` / `deep dive into <topic>` runs a small
  pipeline that queries DuckDuckGo and Wikipedia, synthesizes an answer, and
  saves it locally. *(This reaches the internet — see [Privacy](#privacy).)*
- **Voice in/out (opt-in feature)** — microphone capture (`cpal`) + on-device
  `whisper` speech-to-text; spoken replies through the OS voice
  (`say` on macOS, SAPI on Windows, `spd-say` on Linux).
- **Screen vision (fast-path)** — classify the current screen as
  ERROR / DIALOG / EMPTY / TEXT for quick "what's on my screen?" answers.

## How it's built

```
jarvis/
├── core/        jarvis-core — all platform-agnostic logic (Rust lib, 166 tests)
│   └── src/
│       ├── router/         Layer 1: normalize + reflex hash-map + routing
│       ├── llm/            Layer 2: model tiers + Ollama backend + stub
│       ├── agent/          Layer 3: JSON plan parse + registry validation
│       ├── tools/          tool trait + registry (system/file/web/research/vision)
│       ├── research/       DuckDuckGo + Wikipedia fetch → synthesise → save
│       ├── audio/          VAD, sentence chunker, STT/TTS traits, cpal capture
│       ├── vision/         screen classifier + prompts
│       ├── safety/         permission engine, trust boundary, rollback
│       ├── memory/         SQLite + FTS5 + vector index, conversation buffer
│       ├── monitor/ power/ battery/CPU/RAM snapshots + 5-tier power states
│       ├── observability/  metrics + localhost dashboard
│       └── platform/       per-OS impls (mac / win / linux)
├── src-tauri/   thin Tauri v2 shell: window, tray, hotkey, IPC commands
└── src/         webview frontend: orb + control panel (HTML/CSS/JS)
```

The core has **zero dependency on Tauri**, so it builds and tests in seconds
without a webview — most of the logic lives there.

### The three layers

1. **Reflex** — pre-compiled command map, two-phase exact/parameterized match.
   No model, sub-millisecond.
2. **Reasoning** — local LLM (Ollama) for anything reflex misses. FAST (3B) /
   REASONING (8B) tiers behind a backend trait.
3. **Agent mode (opt-in)** — JSON plan at temp 0, each step validated against
   the tool registry, risky steps gated by confirmation.

### Safety

- **Permission engine** with risk bands (AUTO / ASK_ONCE / ALWAYS_ASK /
  HARD_BLOCK) and context modifiers (protected/system dir, git repo, bulk
  count), plus confirmation readback.
- **Trust boundary** — live speech is trusted; web/OCR/PDF content is untrusted
  → read-only, single call, no chaining.
- **Transaction/rollback** — checkpoints, reverse-order undo, disk pre-check.

---

## Build & run

**Prerequisites**
- Rust (stable).
- [Ollama](https://ollama.com) for real reasoning — then pull a model:
  `ollama pull llama3.2:3b` (and optionally `ollama pull llama3.1:8b`).
  Without Ollama the app still runs, but the LLM falls back to a stub.
- macOS is the most developed path. Windows/Linux platform impls exist but are
  less exercised; on Linux you'll need the usual WebKitGTK dev packages.

```bash
# Fast: core library + all unit tests (no webview, no models needed)
cargo test -p jarvis-core

# Desktop app, text + orb only (no microphone)
cargo run -p jarvis          # or: ./run.sh notalk

# Desktop app with full local voice (mic + whisper STT)
cargo run -p jarvis --features voice    # or: ./run.sh
```

### Feature flags

The heavy native bits are opt-in so the project builds and tests fast:

| Feature   | What it enables                          |
|-----------|------------------------------------------|
| `audio`   | live microphone capture via `cpal`       |
| `whisper` | on-device `whisper` speech-to-text       |
| `voice`   | shortcut for `audio` + `whisper`         |

Reasoning runs through **Ollama** (an external local server) rather than an
embedded inference engine. With no features and no Ollama, JARVIS uses a
deterministic stub LLM and the OS system voice — so the full pipeline
(activate → route → tool → reply → orb state) works end-to-end for testing.

First voice run downloads the whisper model (~75–150 MB).

### macOS permissions (important)

macOS grants these to the app that **launches** the binary — your terminal when
you use `./run.sh`, or "JARVIS" once bundled. Run `./run.sh perms` to open all
three panes:

| Permission | Needed for | If missing |
|------------|-----------|------------|
| **Microphone** | speech capture | "I couldn't access the microphone" |
| **Accessibility** | triple-⌘ activation, *read selection* | triple-⌘ won't fire; selection reads stale text |
| **Screen Recording** | *what's on my screen?*, OCR | **macOS returns a blank frame with no error, so the vision model hallucinates** — JARVIS now detects this and says so instead of guessing |

> **The #1 "JARVIS makes things up about my screen" cause is missing Screen
> Recording permission.** A bare `cargo run` binary usually doesn't have it.
> Grant it (to your terminal, or the bundled app), then **fully quit and relaunch**
> — macOS only re-checks the grant on process start. JARVIS logs the status of
> each permission at startup.

---

## Privacy

Local-first, but **not** fully air-gapped — be precise about what leaves the
device:

- **Stays local:** your reasoning (Ollama runs on your machine), the
  microphone (closed until you activate), STT, memory, and the conversation
  log. The mic is opened only on activation; the screen is captured only on an
  explicit screen question.
- **Goes to the internet:** the **research** pipeline (DuckDuckGo + Wikipedia)
  and the **weather** command make outbound HTTP requests for the topic/city
  you ask about. Don't run those on data you need to keep private.

Memory is stored in plaintext SQLite today. *(On-disk encryption is planned
but not yet implemented.)*

The local observability dashboard at `http://127.0.0.1:54321` is loopback-only
and has **no authentication** — fine for a single-user desktop, but don't
expose that port.

---

## Current state

What's real, what's opt-in, and what's still aspirational — so there are no
surprises:

| Area | Status |
|------|--------|
| Rust core + 166 tests | ✅ implemented, passing |
| Reflex commands, routing | ✅ implemented |
| Reasoning via Ollama | ✅ implemented (needs Ollama installed) |
| Agent mode (validated JSON plans) | ✅ implemented |
| Research (DuckDuckGo/Wikipedia) | ✅ implemented |
| Voice (cpal mic + whisper STT) | ✅ behind `voice` feature |
| TTS (OS voice) | ✅ mac/win/linux |
| Screen-vision fast-path | ✅ implemented |
| Embedded `llama.cpp` / Piper backends | ⛔ not wired — Ollama + OS voice are the real paths |
| On-disk memory encryption | ⛔ planned, not implemented |
| CI, code signing, notarized installers | ⛔ none yet — build from source |
| Windows / Linux | ⚠️ platform impls exist, less tested than macOS |

---

## Roadmap ideas

- Encrypt memory at rest.
- Add CI (build + `cargo test`) and signed/notarized release artifacts.
- Exercise and harden the Windows/Linux paths.
- Replace `.unwrap()` panic sites with graceful error recovery.

---

> **Name note:** "JARVIS" is a Marvel trademark. Fine for personal use; pick a
> different name before distributing.
