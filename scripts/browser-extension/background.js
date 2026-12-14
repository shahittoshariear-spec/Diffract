// Diffract Capture — MV3 companion extension.
// Forwards browser downloads (and link context-menu clicks) to the
// Diffract localhost bridge: POST http://127.0.0.1:32145/capture
//
// Capture rules (Settings ▸ Capture & Browser in Diffract) decide
// what is actually taken over: the bridge answers
//   {"captured":true, ...}   -> cancel the browser download, Diffract owns it
//   {"captured":false, ...}  -> no rule matched; leave the browser download alone
// If Diffract is not running, Chrome's own download proceeds untouched.
// The explicit context-menu item always captures (it is routed by a
// matching rule when one applies, but never filtered out).

const BRIDGE = "http://127.0.0.1:32145";

async function bridgeAlive() {
  try {
    const r = await fetch(`${BRIDGE}/ping`, { method: "GET" });
    if (!r.ok) return false;
    const j = await r.json();
    return j && j.app === "Diffract";
  } catch (_) {
    return false;
  }
}

async function sendToDiffract(payload) {
  const r = await fetch(`${BRIDGE}/capture`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  if (!r.ok) return { captured: false };
  try {
    const j = await r.json();
    // Older bridges answered plain {"ok":true} for everything.
    if (typeof j.captured === "boolean") return j;
    return { captured: !!j.ok };
  } catch (_) {
    return { captured: false };
  }
}

async function cookiesFor(url) {
  try {
    const cookies = await chrome.cookies.getAll({ url });
    return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch (_) {
    return "";
  }
}

// Browser downloads -> Diffract (cancel Chrome only after Diffract
// confirms it captured the download under its capture rules).
chrome.downloads.onCreated.addListener(async (item) => {
  const url = item.finalUrl || item.url;
  if (!url || !/^https?:\/\//i.test(url)) return;
  if (!(await bridgeAlive())) return; // let Chrome handle it

  const filename = (item.filename || "").split(/[\\/]/).pop() || "";
  const cookies = await cookiesFor(url);
  // fileSize is -1 until the browser knows it; Diffract probes the
  // URL itself when a size-gated rule needs the number.
  const size = typeof item.fileSize === "number" && item.fileSize > 0 ? item.fileSize : 0;
  const res = await sendToDiffract({
    url,
    filename,
    cookies,
    size,
    source: "browser",
    explicit: false,
    autoStart: true,
  }).catch(() => ({ captured: false }));

  if (res && res.captured) {
    try {
      await chrome.downloads.cancel(item.id);
    } catch (_) {}
    try {
      await chrome.downloads.erase({ id: item.id });
    } catch (_) {}
  }
});

// Right-click a link -> "Download with Diffract…"
// (explicit: always captured, routed by matching capture rules)
chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.create({
    id: "diffract-link",
    title: "Download with Diffract…",
    contexts: ["link"],
  });
});

chrome.contextMenus.onClicked.addListener(async (info) => {
  if (info.menuItemId !== "diffract-link" || !info.linkUrl) return;
  const cookies = await cookiesFor(info.linkUrl);
  const res = await sendToDiffract({
    url: info.linkUrl,
    cookies,
    source: "browser",
    explicit: true,
    autoStart: true,
  }).catch(() => ({ captured: false }));
  if (!res || !res.captured) {
    console.warn("[Diffract] bridge unreachable — is Diffract running?");
  }
});
