const $ = (id) => document.getElementById(id);

const els = {
  enabled: $("enabled"),
  thresholdValue: $("thresholdValue"),
  thresholdUnit: $("thresholdUnit"),
  autoStart: $("autoStart"),
  bridgeUrl: $("bridgeUrl"),
  summary: $("summary"),
  dot: $("dot"),
  bridgeStatus: $("bridgeStatus"),
  testBtn: $("testBtn"),
  saved: $("saved"),
  lastCard: $("lastCard"),
  lastCapture: $("lastCapture"),
};

let saveTimer = null;
let savedTimer = null;

function formatBytes(n) {
  if (!n || n <= 0) return "unknown size";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = n;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 10 ? v.toFixed(1) : v.toFixed(2)} ${units[i]}`;
}

function collect() {
  return {
    enabled: els.enabled.checked,
    thresholdValue: Number(els.thresholdValue.value || 0),
    thresholdUnit: els.thresholdUnit.value === "MB" ? "MB" : "GB",
    autoStart: els.autoStart.checked,
    bridgeUrl: els.bridgeUrl.value.trim() || "http://127.0.0.1:32145",
  };
}

function refreshSummary() {
  const s = collect();
  if (!s.enabled) {
    els.summary.textContent = "Auto-capture is off. Only the right-click menu sends links to Diffract.";
    return;
  }
  const val = Number.isFinite(s.thresholdValue) && s.thresholdValue >= 0 ? s.thresholdValue : 1;
  els.summary.textContent = `Downloads of ${val} ${s.thresholdUnit} or larger will open in Diffract${s.autoStart ? " and start immediately" : " (paused/queued)"}.`;
}

function showSaved() {
  els.saved.classList.add("show");
  clearTimeout(savedTimer);
  savedTimer = setTimeout(() => els.saved.classList.remove("show"), 1400);
}

async function persist() {
  const settings = collect();
  refreshSummary();
  try {
    await chrome.runtime.sendMessage({ type: "saveSettings", settings });
    showSaved();
  } catch (_) {}
}

function scheduleSave(delay) {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(persist, delay);
}

function setBridgeStatus(alive) {
  els.dot.classList.toggle("online", !!alive);
  els.dot.classList.toggle("offline", !alive);
  els.bridgeStatus.textContent = alive
    ? "Diffract bridge connected"
    : "Diffract is not running — open Diffract to capture";
}

function renderLast(lastCapture) {
  if (!lastCapture) {
    els.lastCard.classList.add("hidden");
    return;
  }
  els.lastCard.classList.remove("hidden");
  const when = lastCapture.at ? new Date(lastCapture.at).toLocaleTimeString() : "";
  els.lastCapture.textContent = `${lastCapture.name} · ${formatBytes(lastCapture.size)}${when ? " · " + when : ""}`;
}

async function load() {
  try {
    const res = await chrome.runtime.sendMessage({ type: "getStatus" });
    if (!res || !res.ok) throw new Error("no response");
    const s = res.settings;
    els.enabled.checked = s.enabled !== false;
    els.thresholdValue.value = s.thresholdValue;
    els.thresholdUnit.value = s.thresholdUnit === "MB" ? "MB" : "GB";
    els.autoStart.checked = s.autoStart !== false;
    els.bridgeUrl.value = s.bridgeUrl;
    setBridgeStatus(res.alive);
    renderLast(res.lastCapture);
    refreshSummary();
  } catch (_) {
    setBridgeStatus(false);
  }
}

els.enabled.addEventListener("change", () => scheduleSave(0));
els.thresholdUnit.addEventListener("change", () => scheduleSave(0));
els.autoStart.addEventListener("change", () => scheduleSave(0));
els.thresholdValue.addEventListener("input", () => scheduleSave(300));
els.thresholdValue.addEventListener("change", () => scheduleSave(0));
els.bridgeUrl.addEventListener("input", () => scheduleSave(500));
els.bridgeUrl.addEventListener("change", () => scheduleSave(0));

els.testBtn.addEventListener("click", async () => {
  els.bridgeStatus.textContent = "Checking Diffract…";
  els.dot.classList.remove("online", "offline");
  await persist();
  try {
    const res = await chrome.runtime.sendMessage({ type: "ping" });
    setBridgeStatus(res && res.alive);
  } catch (_) {
    setBridgeStatus(false);
  }
});

document.addEventListener("visibilitychange", () => {
  if (!document.hidden) load();
});

load();
setInterval(async () => {
  try {
    const res = await chrome.runtime.sendMessage({ type: "ping" });
    setBridgeStatus(res && res.alive);
  } catch (_) {}
}, 3000);
