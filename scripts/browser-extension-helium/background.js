// Diffract for Helium — MV3 service worker.
// Watches browser downloads, checks their size against the user's
// threshold (default 1 GB), and sends matching downloads to Diffract's
// localhost bridge with explicit=true so Diffract always takes them.
// If Diffract isn't running or the size is below the threshold, Helium's
// own download continues untouched.

const DEFAULT_SETTINGS = {
  enabled: true,
  thresholdValue: 1,
  thresholdUnit: "GB",
  autoStart: true,
  bridgeUrl: "http://127.0.0.1:32145",
};

const processing = new Set();

function normalizeSettings(raw) {
  const s = Object.assign({}, DEFAULT_SETTINGS, raw || {});
  const v = Number(s.thresholdValue);
  s.thresholdValue = Number.isFinite(v) && v >= 0 ? v : DEFAULT_SETTINGS.thresholdValue;
  s.thresholdUnit = s.thresholdUnit === "MB" ? "MB" : "GB";
  s.enabled = s.enabled !== false;
  s.autoStart = s.autoStart !== false;
  s.bridgeUrl = String(s.bridgeUrl || DEFAULT_SETTINGS.bridgeUrl).trim().replace(/\/+$/, "");
  if (!/^https?:\/\//i.test(s.bridgeUrl)) s.bridgeUrl = DEFAULT_SETTINGS.bridgeUrl;
  return s;
}

async function getSettings() {
  try {
    const { settings } = await chrome.storage.local.get("settings");
    return normalizeSettings(settings);
  } catch (_) {
    return normalizeSettings(null);
  }
}

function thresholdBytes(s) {
  const mult = s.thresholdUnit === "GB" ? 1024 ** 3 : 1024 ** 2;
  return Math.max(0, Number(s.thresholdValue) || 0) * mult;
}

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

async function bridgeAlive(base) {
  try {
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 1500);
    const r = await fetch(`${base}/ping`, { cache: "no-store", signal: ctrl.signal });
    clearTimeout(timer);
    if (!r.ok) return false;
    const j = await r.json();
    return !!(j && j.app === "Diffract");
  } catch (_) {
    return false;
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

function rangeTotal(header) {
  if (!header) return 0;
  const m = String(header).match(/\/(\d+)\s*$/);
  return m ? Number(m[1]) : 0;
}

async function probeSize(url) {
  if (!url || !/^https?:\/\//i.test(url)) return 0;
  const attempt = async (method, headers) => {
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 3500);
    try {
      const r = await fetch(url, {
        method,
        headers: headers || {},
        credentials: "include",
        redirect: "follow",
        cache: "no-store",
        signal: ctrl.signal,
      });
      let size = 0;
      if (method === "HEAD") {
        size = Number(r.headers.get("content-length") || 0);
      } else {
        size = rangeTotal(r.headers.get("content-range"));
        if (!size) {
          const cl = Number(r.headers.get("content-length") || 0);
          if (cl > 1) size = cl;
        }
      }
      try {
        if (r.body && r.body.cancel) await r.body.cancel();
      } catch (_) {}
      return size > 0 ? size : 0;
    } catch (_) {
      return 0;
    } finally {
      clearTimeout(timer);
    }
  };
  let size = await attempt("HEAD");
  if (!size) size = await attempt("GET", { Range: "bytes=0-0" });
  return size;
}

async function lookup(itemId) {
  try {
    const found = await chrome.downloads.search({ id: itemId });
    return (found && found[0]) || null;
  } catch (_) {
    return null;
  }
}

function knownSize(item) {
  if (!item) return 0;
  for (const n of [item.fileSize, item.totalBytes]) {
    if (typeof n === "number" && n > 0) return n;
  }
  return 0;
}

async function sendCapture(base, payload) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), 4500);
  try {
    const r = await fetch(`${base}/capture`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
      signal: ctrl.signal,
    });
    if (!r.ok) return false;
    const j = await r.json().catch(() => ({}));
    return typeof j.captured === "boolean" ? j.captured : !!j.ok;
  } catch (_) {
    return false;
  } finally {
    clearTimeout(timer);
  }
}

async function setLastCapture(info) {
  try {
    await chrome.storage.local.set({ lastCapture: info });
  } catch (_) {}
}

async function showBadge(text, ms) {
  try {
    await chrome.action.setBadgeBackgroundColor({ color: "#4C8DFF" });
    await chrome.action.setBadgeText({ text });
    if (ms) {
      setTimeout(() => {
        chrome.action.setBadgeText({ text: "" }).catch(() => {});
      }, ms);
    }
  } catch (_) {}
}

async function handleDownload(itemId, initial) {
  if (processing.has(itemId)) return;
  processing.add(itemId);
  try {
    const settings = await getSettings();
    if (!settings.enabled) return;
    const base = settings.bridgeUrl;
    if (!(await bridgeAlive(base))) return;

    let item = (await lookup(itemId)) || initial;
    if (!item) return;
    if (item.state === "interrupted" || item.state === "complete") return;
    const url = item.finalUrl || item.url;
    if (!url || !/^https?:\/\//i.test(url)) return;

    const threshold = thresholdBytes(settings);
    let size = knownSize(item);
    if (!size) size = await probeSize(url);
    if (!size) {
      // Chrome sometimes fills fileSize shortly after onCreated.
      for (let i = 0; i < 4 && !size; i++) {
        await new Promise((res) => setTimeout(res, 400));
        item = (await lookup(itemId)) || item;
        if (!item || item.state === "interrupted" || item.state === "complete") return;
        size = knownSize(item);
      }
    }
    // Never cancel a download whose size we could not determine.
    if (!size || size < threshold) return;

    item = (await lookup(itemId)) || item;
    if (!item || item.state === "interrupted" || item.state === "complete") return;
    const currentUrl = item.finalUrl || item.url || url;
    const filename = (item.filename || "").split(/[\\/]/).pop() || "";
    const payload = {
      url: currentUrl,
      filename,
      cookies: await cookiesFor(currentUrl),
      referer: item.referrer || "",
      size,
      source: "browser",
      explicit: true,
      autoStart: settings.autoStart,
    };
    const captured = await sendCapture(base, payload);
    if (!captured) return;
    try {
      await chrome.downloads.cancel(item.id);
    } catch (_) {}
    try {
      await chrome.downloads.erase({ id: item.id });
    } catch (_) {}
    await setLastCapture({
      name: filename || currentUrl,
      size,
      url: currentUrl,
      at: Date.now(),
    });
    showBadge("✓", 3000);
  } finally {
    processing.delete(itemId);
  }
}

chrome.downloads.onCreated.addListener((item) => {
  // Give Chromium a moment to fill fileSize/filename before deciding.
  setTimeout(() => handleDownload(item.id, item), 150);
});

// Right-click a link -> "Download with Diffract…" (always explicit).
chrome.runtime.onInstalled.addListener(() => {
  try {
    chrome.contextMenus.removeAll(() => {
      chrome.contextMenus.create({
        id: "diffract-link",
        title: "Download with Diffract…",
        contexts: ["link"],
      });
    });
  } catch (_) {}
});

chrome.contextMenus.onClicked.addListener(async (info) => {
  if (info.menuItemId !== "diffract-link" || !info.linkUrl) return;
  if (!/^https?:\/\//i.test(info.linkUrl)) return;
  const settings = await getSettings();
  const base = settings.bridgeUrl;
  if (!(await bridgeAlive(base))) return;
  const payload = {
    url: info.linkUrl,
    cookies: await cookiesFor(info.linkUrl),
    source: "browser",
    explicit: true,
    autoStart: true,
  };
  const captured = await sendCapture(base, payload);
  if (captured) showBadge("✓", 2500);
});

chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (!msg || !msg.type) return;
  if (msg.type === "getStatus") {
    (async () => {
      const settings = await getSettings();
      const alive = await bridgeAlive(settings.bridgeUrl);
      let lastCapture = null;
      try {
        const res = await chrome.storage.local.get("lastCapture");
        lastCapture = res.lastCapture || null;
      } catch (_) {}
      sendResponse({
        ok: true,
        settings,
        alive,
        lastCapture,
        thresholdLabel: `${settings.thresholdValue} ${settings.thresholdUnit}`,
      });
    })();
    return true;
  }
  if (msg.type === "saveSettings") {
    (async () => {
      const settings = normalizeSettings(msg.settings || {});
      await chrome.storage.local.set({ settings });
      sendResponse({ ok: true, settings });
    })();
    return true;
  }
  if (msg.type === "ping") {
    (async () => {
      const settings = await getSettings();
      const alive = await bridgeAlive(settings.bridgeUrl);
      sendResponse({ ok: true, alive });
    })();
    return true;
  }
});
