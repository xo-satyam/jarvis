// Control panel: text interaction + settings binding. Talks to the Rust backend
// via Tauri invoke. Fully keyboard navigable (Plan §10.4 / Spec G).

const T = window.__TAURI__;
const invoke = T ? T.core.invoke : async () => ({});
let settings = null;

// --- tabs ---
document.querySelectorAll(".tab").forEach((tab) => {
  tab.addEventListener("click", () => selectTab(tab.dataset.tab));
});
function selectTab(name) {
  document.querySelectorAll(".tab").forEach((t) =>
    t.setAttribute("aria-selected", String(t.dataset.tab === name)));
  document.querySelectorAll(".panel").forEach((p) => (p.hidden = p.id !== name));
}

// --- talk ---
const utter = document.getElementById("utterance");
const reply = document.getElementById("reply");
const confirmBox = document.getElementById("confirm");

async function send() {
  const text = utter.value.trim();
  if (!text) return;
  reply.textContent = "…";
  try {
    const r = await invoke("handle_utterance", { utterance: text });
    reply.textContent = r.spoken || JSON.stringify(r);
    maybeConfirm(r.spoken);
  } catch (e) { reply.textContent = "Error: " + e; }
  utter.value = "";
}
function maybeConfirm(text) {
  const needs = text && /is that right|confirm/i.test(text);
  confirmBox.hidden = !needs;
  if (needs) document.getElementById("confirm-text").textContent = text;
}
document.getElementById("send").addEventListener("click", send);
utter.addEventListener("keydown", (e) => { if (e.key === "Enter") send(); });
document.getElementById("yes").addEventListener("click", async () => {
  confirmBox.hidden = true;
  reply.textContent = (await invoke("confirm", { affirmative: true })).spoken;
});
document.getElementById("no").addEventListener("click", async () => {
  confirmBox.hidden = true;
  reply.textContent = (await invoke("confirm", { affirmative: false })).spoken;
});

// --- settings binding ---
function getPath(obj, path) { return path.split(".").reduce((o, k) => o?.[k], obj); }
function setPath(obj, path, val) {
  const keys = path.split("."); const last = keys.pop();
  keys.reduce((o, k) => (o[k] = o[k] || {}), obj)[last] = val;
}
function bind() {
  document.querySelectorAll("[data-path]").forEach((el) => {
    const v = getPath(settings, el.dataset.path);
    if (v === undefined) return;
    if (el.type === "checkbox") el.checked = !!v; else el.value = v;
    el.addEventListener("change", () => {
      let nv = el.type === "checkbox" ? el.checked
        : el.type === "number" || el.type === "range" ? Number(el.value) : el.value;
      setPath(settings, el.dataset.path, nv);
    });
  });
}
document.getElementById("save").addEventListener("click", async () => {
  await invoke("save_settings", { settings });
  const ok = document.getElementById("saved"); ok.textContent = "Saved ✓";
  setTimeout(() => (ok.textContent = ""), 2000);
});
document.getElementById("forget").addEventListener("click", async () => {
  if (confirm("Forget all memories? This cannot be undone.")) {
    reply.textContent = (await invoke("forget_all")).spoken || "Done.";
  }
});

async function boot() {
  try { settings = await invoke("get_settings"); bind(); } catch (_) {}
}
boot();
