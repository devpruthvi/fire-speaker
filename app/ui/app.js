// Fire Speaker window. All state lives in the Rust side; this renders it and
// sends commands. Uses the global Tauri API (app.withGlobalTauri).
"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);

let settings = null;
let running = false;
let receivers = [];
let devices = [];
let platform = { os: "", virtual_output: false };
// Why the last attempt failed; shown while retrying until a connection succeeds.
let retryReason = null;

// ---- rendering -----------------------------------------------------------

function setStatus(pill, kind, text) {
  const el = $("status-pill");
  el.textContent = pill;
  el.className = `pill ${kind}`;
  $("status-text").textContent = text;
}

function renderEngine(error) {
  const button = $("toggle");
  button.textContent = running ? "Stop streaming" : "Start streaming";
  button.classList.toggle("stop", running);
  $("error").hidden = !error;
  $("error").textContent = error || "";
  if (!running) {
    $("meter-card").hidden = true;
    if (error) setStatus("Stopped", "error", "Streaming stopped");
    else setStatus("Idle", "idle", "Not streaming");
  }
}

function renderEvent(event) {
  if (!running || !event) return;
  switch (event.state) {
    case "searching":
      if (retryReason) setStatus("Retrying", "busy", retryReason);
      else setStatus("Searching", "busy", "Looking for the TV…");
      break;
    case "connecting":
      if (!retryReason) setStatus("Connecting", "busy", `Connecting to ${event.receiver}…`);
      break;
    case "streaming":
      retryReason = null;
      setStatus("Streaming", "streaming", `${event.receiver} · ${event.codec === "opus" ? "Opus" : "PCM"}`);
      $("error").hidden = true;
      $("meter-card").hidden = false;
      break;
    case "waiting":
      retryReason = event.message;
      setStatus("Retrying", "busy", event.message);
      break;
    case "report":
      renderReport(event);
      break;
    case "stopped":
      break;
  }
}

function renderReport(r) {
  $("meter-card").hidden = false;
  const db = r.sending && r.packet_rate > 0 ? r.peak_db : -120;
  const pct = Math.max(0, Math.min(1, (db + 60) / 60)) * 100;
  $("meter-fill").style.width = `${pct}%`;
  $("stat-level").textContent = db > -120 ? `${db.toFixed(0)} dB` : "silent";
  const s = r.status;
  $("stat-buffer").textContent = `${Math.round(s.buffer_ms)} / ${Math.round(s.target_ms)} ms`;
  $("stat-loss").textContent = `${s.loss_pct.toFixed(1)} %`;
  $("stat-underruns").textContent = String(s.underruns);
}

function choice(name, value, title, detail, checked, badge) {
  const label = document.createElement("label");
  label.className = "choice";
  const input = document.createElement("input");
  input.type = "radio";
  input.name = name;
  input.value = value;
  input.checked = checked;
  const text = document.createElement("span");
  const strong = document.createElement("strong");
  strong.textContent = title;
  text.append(strong);
  if (badge) {
    const b = document.createElement("span");
    b.className = "badge";
    b.textContent = badge;
    text.append(b);
  }
  const small = document.createElement("small");
  small.textContent = detail;
  text.append(small);
  label.append(input, text);
  return label;
}

function renderReceivers() {
  const box = $("receivers");
  box.replaceChildren();
  const picked = settings.receiver;
  box.append(choice("receiver", "", "Automatic", "The last TV used, or the only one on the network", picked == null));
  const names = new Set();
  for (const r of receivers) {
    const name = r.name || r.control;
    names.add(name);
    const detail = [r.model, r.control.split(":")[0]].filter(Boolean).join(" · ");
    box.append(choice("receiver", name, name, detail, picked === name, "online"));
  }
  // Keep a chosen TV listed while it is away.
  if (picked != null && !names.has(picked)) {
    box.append(choice("receiver", picked, picked, "Not on the network right now", true));
  }
  $("no-receivers").hidden = receivers.length > 0;
}

function renderSource() {
  const kind = settings.source.kind;
  for (const input of document.querySelectorAll('input[name="source"]')) {
    input.checked = input.value === kind;
  }
  $("source-virtual-row").hidden = !platform.virtual_output;
  $("device-row").hidden = kind !== "device";
  if (platform.os === "macos") $("system-hint").textContent = "Captures the default output (macOS 14.6 or later); it keeps playing here too.";
}

function renderDevices() {
  const select = $("device");
  select.replaceChildren();
  const wanted = settings.source.kind === "device" ? settings.source.id : null;
  let found = false;
  for (const d of devices) {
    const option = new Option(d.is_default ? `${d.name} (default)` : d.name, d.id);
    if (d.id === wanted) {
      option.selected = true;
      found = true;
    }
    select.append(option);
  }
  if (wanted && !found) {
    const option = new Option(`${wanted} (not connected)`, wanted);
    option.selected = true;
    select.append(option);
  }
}

function renderSettings() {
  renderReceivers();
  renderSource();
  renderDevices();
  $("codec").value = settings.codec;
  $("latency").value = settings.latency_ms == null ? "" : String(settings.latency_ms);
  $("stream-on-launch").checked = settings.stream_on_launch;
}

// ---- actions -------------------------------------------------------------

async function save() {
  try {
    await invoke("update_settings", { settings });
  } catch (e) {
    renderEngine(String(e));
  }
}

async function loadDevices() {
  try {
    devices = await invoke("devices");
  } catch (e) {
    devices = [];
    console.error(e);
  }
  renderDevices();
}

$("toggle").addEventListener("click", async () => {
  try {
    await invoke(running ? "stop" : "start");
  } catch (e) {
    renderEngine(String(e));
  }
});

$("receivers").addEventListener("change", (e) => {
  settings.receiver = e.target.value === "" ? null : e.target.value;
  save();
});

for (const input of document.querySelectorAll('input[name="source"]')) {
  input.addEventListener("change", async () => {
    if (input.value === "device") {
      if (devices.length === 0) await loadDevices();
      const id = $("device").value || (devices[0] && devices[0].id);
      if (!id) return;
      settings.source = { kind: "device", id };
    } else {
      settings.source = { kind: input.value };
    }
    renderSource();
    renderDevices();
    save();
  });
}

$("device").addEventListener("change", () => {
  settings.source = { kind: "device", id: $("device").value };
  save();
});

$("refresh-devices").addEventListener("click", loadDevices);

$("codec").addEventListener("change", () => {
  settings.codec = $("codec").value;
  save();
});

$("latency").addEventListener("change", () => {
  const v = $("latency").value;
  settings.latency_ms = v === "" ? null : Number(v);
  save();
});

$("stream-on-launch").addEventListener("change", () => {
  settings.stream_on_launch = $("stream-on-launch").checked;
  save();
});

$("launch-at-login").addEventListener("change", async () => {
  const box = $("launch-at-login");
  try {
    await invoke("set_launch_at_login", { enabled: box.checked });
  } catch (e) {
    box.checked = !box.checked;
    renderEngine(`Cannot change “Open at login”: ${e}`);
  }
});

// ---- startup -------------------------------------------------------------

async function init() {
  await listen("receivers", (e) => {
    receivers = e.payload;
    renderReceivers();
  });
  await listen("engine", (e) => {
    running = e.payload.running;
    retryReason = null;
    renderEngine(e.payload.error);
    if (running) setStatus("Starting", "busy", "Starting…");
  });
  await listen("stream", (e) => renderEvent(e.payload));

  const snap = await invoke("snapshot");
  settings = snap.settings;
  receivers = snap.receivers;
  running = snap.running;
  platform = snap.platform;
  $("version").textContent = `Version ${snap.version}`;
  $("launch-at-login").checked = snap.launch_at_login;
  renderSettings();
  renderEngine(snap.error);
  if (running) renderEvent(snap.last_event);
  loadDevices();
}

init();
