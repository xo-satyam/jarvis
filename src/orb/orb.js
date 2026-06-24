// Orb controller. External file (Tauri CSP blocks inline scripts — Plan Tauri
// gotchas). Subscribes to backend `orb-state` events and maps them to CSS
// classes + ARIA labels. No animation frames for the orb itself; only the live
// waveform uses canvas while listening.

const orb = document.getElementById("orb");
const stepEl = document.getElementById("step");
const caption = document.getElementById("caption");
const waveCanvas = document.getElementById("wave");
const wctx = waveCanvas.getContext("2d");

const STATES = [
  "hidden", "awake", "listening", "thinking",
  "executing", "speaking", "success", "error", "cancelled",
];

const LABELS = {
  hidden: "JARVIS is sleeping",
  awake: "JARVIS is awake and waiting",
  listening: "JARVIS is listening",
  thinking: "JARVIS is thinking",
  executing: "JARVIS is executing",
  speaking: "JARVIS is speaking",
  success: "Command completed successfully",
  error: "Error",
  cancelled: "Cancelled",
};

function applyState(payload) {
  const name = payload.state || payload;
  for (const s of STATES) orb.classList.remove("state-" + s);
  orb.classList.add("state-" + name);

  let label = LABELS[name] || name;
  if (name === "executing" && payload.step) {
    stepEl.textContent = `${payload.step}/${payload.total}`;
    orb.style.setProperty("--progress", `${(payload.step / payload.total) * 100}%`);
    label = `JARVIS is executing step ${payload.step} of ${payload.total}`;
  }
  if (name === "error" && payload.message) {
    label = "Error: " + payload.message;
    showCaption(payload.message);
  }
  orb.setAttribute("aria-label", label);
}

function showCaption(text) {
  caption.textContent = text;
  caption.classList.add("show");
  clearTimeout(showCaption._t);
  showCaption._t = setTimeout(() => caption.classList.remove("show"), 4000);
}

// Live mic-level waveform (only meaningful while listening).
function drawWave(level) {
  const w = waveCanvas.width, h = waveCanvas.height;
  wctx.clearRect(0, 0, w, h);
  wctx.strokeStyle = "rgba(57,197,207,0.8)";
  wctx.lineWidth = 2;
  wctx.beginPath();
  const cy = h / 2, amp = Math.max(2, level * h * 0.4);
  for (let x = 0; x < w; x++) {
    const y = cy + Math.sin(x / 6 + Date.now() / 120) * amp * (0.5 + level);
    x === 0 ? wctx.moveTo(x, y) : wctx.lineTo(x, y);
  }
  wctx.stroke();
}

async function boot() {
  if (!window.__TAURI__) return; // running outside the app shell (preview)
  const { listen } = window.__TAURI__.event;
  const { invoke } = window.__TAURI__.core;

  await listen("orb-state", (e) => applyState(e.payload));
  await listen("jarvis-say", (e) => showCaption(e.payload));
  await listen("mic-level", (e) => {
    if (orb.classList.contains("state-listening")) drawWave(e.payload || 0);
  });

  // Right-click → context menu via backend.
  window.addEventListener("contextmenu", (ev) => {
    ev.preventDefault();
    invoke("open_menu").catch(() => {});
  });

  // Pull the initial state.
  try { applyState(await invoke("get_state")); } catch (_) {}
}

boot();
