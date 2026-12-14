"""Tiny range-capable HTTP server for Diffract smoke tests.
Serves deterministic bytes for /file.bin with Range support, /small.txt,
an HLS playlist /stream.m3u8 + /segN.ts, /page.html, /batch.txt, /redir.
Usage: python scripts/testserver.py [port]
"""
import hashlib
import re
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

TOTAL = 8 * 1024 * 1024 + 12345

def file_bytes():
    out = bytearray()
    counter = 0
    while len(out) < TOTAL:
        out.extend(hashlib.sha256(f"diffract-seed-{counter}".encode()).digest())
        counter += 1
    return bytes(out[:TOTAL])

DATA = file_bytes()
SEGMENTS = [hashlib.sha256(f"seg-{i}".encode()).digest() * 400 for i in range(5)]

class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, fmt, *args):
        pass
    def _send(self, body, ctype="application/octet-stream", code=200, extra=None, head=False):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Accept-Ranges", "bytes")
        if extra:
            for k, v in extra.items():
                self.send_header(k, v)
        self.end_headers()
        if not head:
            self.wfile.write(body)
    def do_HEAD(self):
        if self.path.startswith("/file.bin"):
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(TOTAL))
            self.send_header("Accept-Ranges", "bytes")
            self.end_headers()
        elif self.path.startswith("/seg"):
            m = re.match(r"/seg(\d+)\.ts", self.path)
            idx = int(m.group(1)) if m else 0
            self._send(SEGMENTS[idx % len(SEGMENTS)], "video/mp2t", head=True)
        else:
            self._send(b"", head=True)
    def do_GET(self):
        path = self.path.split("?")[0]
        if path == "/file.bin":
            rng = self.headers.get("Range", "")
            m = re.match(r"bytes=(\d+)-(\d*)", rng)
            if m:
                start = int(m.group(1))
                end = int(m.group(2)) if m.group(2) else TOTAL - 1
                end = min(end, TOTAL - 1)
                body = DATA[start:end + 1]
                self._send(body, code=206, extra={"Content-Range": f"bytes {start}-{end}/{TOTAL}"})
            else:
                self._send(DATA)
            return
        if path == "/small.txt":
            self._send(b"hello diffract\n" * 100, "text/plain")
            return
        if path == "/stream.m3u8":
            lines = ["#EXTM3U", "#EXT-X-VERSION:3", "#EXT-X-TARGETDURATION:6"]
            for i in range(5):
                lines.append("#EXTINF:6.0,")
                lines.append(f"/seg{i}.ts")
            lines.append("#EXT-X-ENDLIST")
            self._send(("\n".join(lines) + "\n").encode(), "application/vnd.apple.mpegurl")
            return
        m = re.match(r"/seg(\d+)\.ts", path)
        if m:
            idx = int(m.group(1))
            self._send(SEGMENTS[idx % len(SEGMENTS)], "video/mp2t")
            return
        if path == "/page.html":
            html = """<html><body>
            <a href="/file.bin">big file</a>
            <a href="/small.txt">small</a>
            <a href="https://example.com/movie.mp4">movie</a>
            <img src="/cover.jpg">
            </body></html>"""
            self._send(html.encode(), "text/html")
            return
        if path == "/batch.txt":
            lines = [f"http://127.0.0.1:{PORT}/small.txt?i={i}" for i in range(3)]
            self._send(("\n".join(lines) + "\n").encode(), "text/plain")
            return
        if path == "/redir":
            self.send_response(302)
            self.send_header("Location", "/small.txt")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self._send(b"not found", code=404)

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8791
print(f"serving on {PORT} total={TOTAL}", flush=True)
ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
