# Diffract Capture (browser extension)

MV3 companion for Diffract's localhost bridge. It forwards browser
downloads to Diffract (`POST http://127.0.0.1:32145/capture`) and adds a
“Download with Diffract…” link context menu.

## Install (Chrome / Edge / Brave)

1. Start Diffract (the bridge listens on `127.0.0.1:32145` by default;
   changeable in Diffract → Settings → Capture & Browser).
2. Open `chrome://extensions` (Edge: `edge://extensions`).
3. Enable **Developer mode**.
4. **Load unpacked** → select this `browser-extension` folder.

## Behaviour

- When a browser download starts, the extension pings the bridge
  first and forwards the URL with the site's cookies and the
  reported file size. Chrome's own copy is cancelled/erased **only
  if Diffract answers `{"captured":true}`** — which, when capture
  rules are configured (Diffract → Settings → Capture & Browser),
  means a website/size/type rule matched and Diffract has taken
  over (saving to the rule's folder). If no rule matches, or
  Diffract is not running, the download proceeds in Chrome untouched.
- Right-click any link → **Download with Diffract…** always sends
  that URL to Diffract (explicit captures bypass rule filtering but
  keep rule routing).

Firefox: MV3 background service workers + `chrome.downloads` are
supported in recent Firefox versions; load via `about:debugging` →
“This Firefox” → Load Temporary Add-on → `manifest.json`. The bridge
allows CORS from any origin on localhost, so no other changes are needed.
