# Diffract for Helium (Chromium extension)

MV3 extension for **Helium Browser** (Chromium-based) that automatically
detects large downloads and hands them to Diffract.

- **Default threshold: 1 GB** — anything at or above it is cancelled in
  Helium and downloaded by Diffract automatically.
- **Custom threshold** — choose any amount in **GB** or **MB** from the
  extension popup.
- **Auto-start** — new captured downloads start immediately in Diffract
  (or can be added paused/queued).
- **Right-click any link → Download with Diffract…** always sends the
  link regardless of size.
- If Diffract isn't running, or the download size cannot be determined,
  Helium's own download continues untouched.

## Install in Helium

1. Start Diffract so its localhost bridge is listening
   (`127.0.0.1:32145` by default; changes require a Diffract restart).
2. Open Helium's extensions page (`helium://extensions` or
   `chrome://extensions`).
3. Enable **Developer mode**.
4. Click **Load unpacked** and select this `browser-extension-helium`
   folder (it already contains the Diffract icons in `icons/`).
5. Pin **Diffract for Helium** to the toolbar, open its popup and click
   **Test connection**.
6. Adjust the threshold (default `1 GB`), toggle auto-capture/auto-start,
   and optionally change the bridge URL.

The extension checks download sizes via Chromium's download metadata and
falls back to a range/HEAD probe before deciding. Matching downloads are
sent to Diffract's `/capture` endpoint with `explicit: true` and
`autoStart` from the popup, so Diffract claims them even when capture
rules would otherwise filter automatic browser downloads.
