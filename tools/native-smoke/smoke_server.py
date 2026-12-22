#!/usr/bin/env python3
"""Stand-in VOLT server for launching the native apps in CI.

Serves a tiny /player/ page that remembers a persistent HttpOnly cookie, plays a
bundled fixture and reports what the app did. Every line of the log is one fact:

    page cookie=<yes|no>     the app opened the player, with or without its session
    event <text>             the page observed something (playback, native bridge)
"""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlsplit

FIXTURES = Path(__file__).resolve().parents[2] / "resources" / "media-fixtures"
TYPES = {".mp4": "video/mp4", ".mkv": "video/x-matroska", ".webm": "video/webm"}
PAGE = """<!doctype html><meta name=viewport content="width=device-width"><title>Volt smoke</title>
<body style="background:#123;color:#fff;font:24px sans-serif"><h1>Volt smoke page</h1><input type=file>
<video width=320 playsinline></video><script>
const say = m => fetch('/log?m=' + encodeURIComponent(m));
say('agent ' + navigator.userAgent);
const video = document.querySelector('video');
const web = async () => {
  await new Promise(r => setTimeout(r, 500)); // as the player does: start well after any click
  video.addEventListener('ended', () => say('web-ended'));
  video.src = '/media/h264_8bit.mp4';
  try { await video.play(); say('web-playing'); } catch (e) { say('web-blocked ' + e.name); }
};
const native = bridge => {
  let step = 0;
  say('native-profile ' + (bridge.profile() ? 'ok' : 'empty'));
  window.__voltNativeVideo = s => {
    if (s.type !== 'timeupdate') say('native-' + s.type + (s.message ? ' ' + s.message : ''));
    if (s.type === 'loadedmetadata' && step === 0) { step = 1; bridge.play(); }
    if (s.type === 'ended' && step === 1) { step = 2; bridge.seek(0); bridge.play(); }
    else if (s.type === 'seeked' && step === 2) { step = 3; bridge.pause(); bridge.seek(999999); }
    else if (s.type === 'seeked' && step === 3) { step = 4; say('native-seek-to-end-finished'); }
  };
  bridge.load(location.origin + '/media/h264_8bit.mp4', 0, -1);
};
window.VoltNativeVideo ? native(window.VoltNativeVideo) : web();
</script>"""


class Handler(BaseHTTPRequestHandler):
    log_path = None

    def log_message(self, *_):
        pass

    def note(self, text):
        with open(self.log_path, "a", encoding="utf-8") as log:
            log.write(text.replace("\n", " ") + "\n")

    def reply(self, status, body=b"", kind="text/html; charset=utf-8", **headers):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        for name, value in headers.items():
            self.send_header(name.replace("_", "-"), value)
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        url = urlsplit(self.path)
        if url.path == "/player/":
            known = "volt_smoke=1" in self.headers.get("Cookie", "")
            self.note(f"page cookie={'yes' if known else 'no'}")
            self.reply(200, PAGE.encode(), Cache_Control="no-store",
                       Set_Cookie="volt_smoke=1; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000")
        elif url.path == "/log":
            self.note("event " + parse_qs(url.query).get("m", [""])[0])
            self.reply(204)
        elif url.path.startswith("/media/"):
            self.media(FIXTURES / Path(unquote(url.path)).name)
        else:
            self.reply(404)

    def media(self, path):
        if not path.is_file() or path.suffix not in TYPES:
            self.reply(404)
            return
        data = path.read_bytes()
        wanted = self.headers.get("Range", "")
        if not wanted.startswith("bytes="):
            self.reply(200, data, TYPES[path.suffix], Accept_Ranges="bytes")
            return
        first, _, last = wanted[6:].partition("-")
        start = int(first or 0)
        end = min(int(last) if last else len(data) - 1, len(data) - 1)
        if start > end:
            self.reply(416, Content_Range=f"bytes */{len(data)}")
            return
        self.reply(206, data[start:end + 1], TYPES[path.suffix], Accept_Ranges="bytes",
                   Content_Range=f"bytes {start}-{end}/{len(data)}")


if __name__ == "__main__":
    options = argparse.ArgumentParser()
    options.add_argument("--host", default="127.0.0.1")
    options.add_argument("--port", type=int, default=7199)
    options.add_argument("--log", required=True)
    chosen = options.parse_args()
    Handler.log_path = chosen.log
    Path(chosen.log).write_text("", encoding="utf-8")
    ThreadingHTTPServer((chosen.host, chosen.port), Handler).serve_forever()
