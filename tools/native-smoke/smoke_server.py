#!/usr/bin/env python3
"""Stand-in VOLT server for launching the native apps in CI.

Serves a tiny /player/ page that remembers a persistent HttpOnly cookie, plays a
bundled fixture and reports what the app did. Every line of the log is one fact:

    page cookie=<yes|no>     the app opened the player, with or without its session
    event <text>             the page observed something (playback, native bridge)
    media cookie=<yes|no>    the native player fetched media, with or without the session
    file <name> <answer>     a phone asked for a download; "released" once it needs no more
    live playlist            the native player asked for the broadcast's playlist
    live segment <number>    the native player fetched a piece of the broadcast
    feed <key> shown=<ids>   the app asked for new alerts, naming those it has shown

With --downloads the page downloads two episodes instead of playing something. The first
answer for each is that it is still being prepared, and the long one breaks off half-way.
"""
import argparse
import json
import re
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, unquote, urlsplit

FIXTURES = Path(__file__).resolve().parents[2] / "resources" / "media-fixtures"
TYPES = {".mp4": "video/mp4", ".mkv": "video/x-matroska", ".webm": "video/webm"}
# A broadcast: live.ts holds its two-second segments, which appear one after another.
LIVE = Path(__file__).with_name("live.ts")
LIVE_SEGMENTS = [(int(start), int(size)) for size, start in
                 re.findall(r"BYTERANGE:(\d+)@(\d+)", LIVE.with_suffix(".m3u8").read_text())]
LIVE_WINDOW = 6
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
    if (s.type !== 'timeupdate') say('native-' + s.type + (s.message ? ' ' + s.message : '') + (s.interrupted ? ' interrupted' : ''));
    if (s.type === 'loadedmetadata' && step === 0) { step = 1; bridge.play(); }
    if (s.type === 'ended' && step === 1) { step = 2; bridge.seek(0); bridge.play(); }
    else if (s.type === 'seeked' && step === 2) { step = 3; bridge.pause(); bridge.seek(999999); }
    else if (s.type === 'seeked' && step === 3) { step = 4; say('native-seek-to-end-finished'); if (BROADCAST) live(); else if (features) longPlay(); }
    if (step === 10) return broadcast(s);
    if (step === 5 && s.type === 'loadedmetadata') { say('native-started-at ' + Math.round(s.positionMs / 1000)); bridge.play(); }
    if (step === 5 && s.type === 'seeked') say('native-seeked-to ' + Math.round(s.positionMs / 1000));
    const mark = Math.floor(s.positionMs / 2000);
    if (step === 5 && s.type === 'timeupdate' && mark !== last) {
      last = mark;
      say('native-position ' + mark * 2 + ' ' + document.visibilityState + (next ? ' next' : ''));
      // Simulators have no lock-screen buttons to press, so there the page moves on by itself.
      if (document.hidden && !next && !/Android/.test(navigator.userAgent) && ++unseen === 5) playNext();
    }
  };
  // A broadcast on every app: join it, let it move on, go back, and pause until that part is gone.
  let part = '', joined = 0, opened = 0;
  const live = () => { step = 10; part = 'join'; bridge.load(location.origin + '/media/live/index.m3u8', -1, -1); };
  const broadcast = s => {
    const seconds = ms => (ms / 1000).toFixed(1);
    if (s.type === 'loadedmetadata') bridge.play();
    if (!s.live) return;
    const where = seconds(s.positionMs) + ' of ' + seconds(s.seekStartMs) + '-' + seconds(s.seekEndMs);
    if (part === 'join' && s.type === 'timeupdate' && !s.paused) {
      part = 'advance'; joined = s.positionMs; opened = s.seekStartMs;
      // Joining where the broadcast is now, not at the oldest part of it.
      say('native-live-joined ' + (s.positionMs > s.seekStartMs + 1000 ? 'now ' : 'late ') + where);
    } else if (part === 'advance' && s.positionMs > joined + 5000 && s.seekStartMs > opened + 3000) {
      part = 'back'; say('native-live-advanced ' + where); joined = s.seekStartMs + 3000; bridge.seek(joined);
    } else if (part === 'back' && s.type === 'seeked') {
      say('native-live-went-back ' + (Math.abs(s.positionMs - joined) < 2500 ? 'ok ' : 'wrong ') + where);
      part = 'pause'; bridge.pause(); joined = s.positionMs;
      setTimeout(() => { part = 'resume'; bridge.play(); }, 20000);
    } else if (part === 'resume' && s.type === 'timeupdate' && s.positionMs > joined + 4000) {
      part = 'done'; say('native-live-resumed ' + where); bridge.stop();
      if (features) setTimeout(longPlay, 500);
    }
  };
  // Phone and Apple apps: a longer film, described for the lock screen.
  let last = -1, unseen = 0, next = false;
  const features = bridge.features && bridge.features();
  window.__voltNativeHost = m => {
    say('host-' + m.type + ' ' + (m.action || m.active));
    if (m.action === 'nexttrack') playNext();
  };
  // As the player does for the next episode: close this title, then open another.
  const playNext = () => { next = true; bridge.stop(); setTimeout(() => film(40000, 'Next film'), 500); };
  const longPlay = () => {
    step = 5;
    say('native-features ' + features);
    document.documentElement.style.background = document.body.style.background = 'transparent';
    film(10000, 'Smoke film');
  };
  const film = (start, title) => {
    bridge.load(location.origin + '/media/background.mp4', start, -1);
    bridge.setMediaSession(JSON.stringify({ source: 'player', actions: ['nexttrack'], playbackState: 'playing',
      metadata: { title, artist: 'Volt', album: '', artwork: null } }));
  };
  bridge.load(location.origin + '/media/h264_8bit.mp4', 0, -1);
};
// The Android phone app: alerts while it is closed. Apple's permission question can't be answered here.
if (window.VoltAlerts && /Android/.test(navigator.userAgent)) {
  window.__voltAlertsChanged = state => say('alerts-now ' + state);
  window.__voltOpenAlert = link => say('alert-opened ' + link);
  say('alerts-before ' + window.VoltAlerts.state());
  if (window.VoltAlerts.state() === 'off') window.VoltAlerts.enable(location.origin, 'smoke-key');
}
window.VoltNativeVideo ? native(window.VoltNativeVideo) : web();
</script>"""

# The other end of client/apps/web/src/downloads.ts.
DOWNLOADS_PAGE = """<!doctype html><meta name=viewport content="width=device-width"><title>Volt smoke</title>
<body style="background:#123;color:#fff;font:24px sans-serif"><h1>Volt downloads page</h1><script>
const say = m => fetch('/log?m=' + encodeURIComponent(m));
const bridge = window.VoltDownloads, seen = {};
const episode = (id, number, title, durationMs, estimatedBytes) => ({ id: id.repeat(64), url: '/media/downloads/' + id.repeat(64) + '/file',
  itemRef: 'episode:' + number, title, seriesRef: 'series:1', seriesTitle: 'Smoke show', seasonNumber: 1, episodeNumber: number,
  durationMs, container: 'mp4', estimatedBytes, needsPreparing: true, positionMs: 0, played: false });
const poster = () => { const c = document.createElement('canvas'); c.width = 200; c.height = 300; const d = c.getContext('2d');
  d.fillStyle = '#36c'; d.fillRect(0, 0, 200, 300); return c.toDataURL('image/jpeg'); };
let asked = false;
window.__voltDownloads = state => {
  if (!state.items.length && !asked) {
    asked = true;
    bridge.start(JSON.stringify({ account: 'smoke', quality: 'ORIGINAL', poster: poster(), items: [
      episode('a', 1, 'Short episode', 1208, 23107), episode('b', 2, 'Long episode', 90000, 335470)] }));
  }
  for (const item of state.items) {
    if (seen[item.itemRef] !== item.state) { seen[item.itemRef] = item.state; say('download ' + item.itemRef + ' ' + item.state); }
    if (item.watchedAtMs) say('offline-watched ' + item.itemRef + ' ' + Math.round(item.positionMs / 1000) + ' of ' + Math.round(item.durationMs / 1000));
  }
  const unsent = state.items.filter(item => item.watchedAtMs);
  if (unsent.length) bridge.synced(JSON.stringify(unsent.map(item => ({ itemRef: item.itemRef, positionMs: item.positionMs,
    played: false, updatedAtMs: Date.now(), allowed: true, sentWatchedAtMs: item.watchedAtMs }))));
};
if (bridge) { bridge.setAccount(JSON.stringify({ id: 'smoke', name: 'Smoke' })); bridge.refresh(); } else say('no-downloads');
</script>"""
DOWNLOADS = {"a": FIXTURES / "h264_8bit.mp4", "b": Path(__file__).with_name("background.mp4")}


class Handler(BaseHTTPRequestHandler):
    log_path = None
    downloads = False
    prepared = set()
    interrupted = False
    live_since = None
    reopened = False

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
            Handler.reopened = Handler.reopened or known
            page = DOWNLOADS_PAGE if self.downloads else PAGE.replace("BROADCAST", "false" if known else "true")
            self.reply(200, page.encode(), Cache_Control="no-store",
                       Set_Cookie="volt_smoke=1; Path=/; HttpOnly; SameSite=Strict; Max-Age=2592000")
        elif url.path == "/log":
            self.note("event " + parse_qs(url.query).get("m", [""])[0])
            self.reply(204)
        elif url.path.startswith("/media/downloads/"):
            self.download(url.path.split("/")[3][0], url.path.endswith("/status"))
        elif url.path.startswith("/media/live/"):
            self.live(url.path.rsplit("/", 1)[1])
        elif url.path.startswith("/media/"):
            name = Path(unquote(url.path)).name
            if name == "background.mp4":
                self.note(f"media cookie={'yes' if 'volt_smoke=1' in self.headers.get('Cookie', '') else 'no'}")
                self.media(Path(__file__).with_name(name))
            else:
                self.media(FIXTURES / name)
        else:
            self.reply(404)

    def do_DELETE(self):
        self.note(f"file {self.path.split('/')[3][0]} released")
        self.reply(204)

    def download(self, name, status):
        if "volt_smoke=1" not in self.headers.get("Cookie", ""):
            self.note(f"file {name} refused, no session")
            self.reply(403)
        elif name not in self.prepared:
            self.prepared.add(name)
            self.note(f"file {name} preparing")
            body = b'{"state":"PREPARING","percent":40,"message":null}'
            self.reply(200 if status else 503, body, "application/json", Retry_After="2")
        elif status:
            self.reply(200, b'{"state":"READY","percent":null,"message":null}', "application/json")
        else:
            self.send_download(name, DOWNLOADS[name].read_bytes())

    def send_download(self, name, data):
        tag = f'"{name}-1"'
        wanted = self.headers.get("Range", "")
        start = int(wanted[6:].split("-")[0]) if wanted.startswith("bytes=") and self.headers.get("If-Range", tag) == tag else 0
        breaks = name == "b" and not Handler.interrupted
        self.note(f"file {name} from {'the start' if start == 0 else 'the middle'}{', breaking off' if breaks else ''}")
        self.send_response(206 if start else 200)
        if start:
            self.send_header("Content-Range", f"bytes {start}-{len(data) - 1}/{len(data)}")
        self.send_header("Content-Type", "video/mp4")
        self.send_header("Content-Length", str(len(data) - start))
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("ETag", tag)
        self.end_headers()
        if breaks:
            Handler.interrupted = True
            self.wfile.write(data[:len(data) // 2])
            self.close_connection = True
        else:
            self.wfile.write(data[start:])

    def do_POST(self):
        if urlsplit(self.path).path != "/api/volt/notifications/feed":
            self.reply(404)
            return
        question = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))))
        self.note(f"feed {question['token']} shown={','.join(question['shown'])}")
        alert = {"id": "alert-1", "kind": "new_episodes", "group": "series:1", "title": "New episode of Smoke",
                 "body": "Season 1, episode 2", "link": "/player/open/series:1"}
        # Android may run the app's job as soon as alerts are on. An alert shown that early would be cleared
        # when the test force-stops the app, and is rightly not shown again, so it waits for the reopening.
        alerts = [alert] if self.reopened and alert["id"] not in question["shown"] else []
        self.reply(200, json.dumps({"notifications": alerts}).encode(), "application/json")

    def live(self, name):
        if name == "index.m3u8":
            Handler.live_since = self.live_since or time.monotonic()
            self.note("live playlist")
            first = min(int((time.monotonic() - self.live_since) / 2), len(LIVE_SEGMENTS) - LIVE_WINDOW)
            lines = ["#EXTM3U", "#EXT-X-VERSION:6", "#EXT-X-TARGETDURATION:2", f"#EXT-X-MEDIA-SEQUENCE:{first}",
                     "#EXT-X-INDEPENDENT-SEGMENTS"]
            for index in range(first, first + LIVE_WINDOW):
                lines += ["#EXTINF:2.000000,", f"segment_{index:06d}.ts"]
            self.reply(200, "\n".join([*lines, ""]).encode(), "application/vnd.apple.mpegurl", Cache_Control="private, no-store")
            return
        found = re.fullmatch(r"segment_(\d{6})\.ts", name)
        if not found or int(found[1]) >= len(LIVE_SEGMENTS):
            self.reply(404)
            return
        self.note(f"live segment {int(found[1])}")
        start, size = LIVE_SEGMENTS[int(found[1])]
        self.reply(200, LIVE.read_bytes()[start:start + size], "video/mp2t", Cache_Control="private, no-store")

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
    options.add_argument("--downloads", action="store_true")
    options.add_argument("--append", action="store_true", help="continue the log of an earlier server")
    chosen = options.parse_args()
    Handler.log_path = chosen.log
    Handler.downloads = chosen.downloads
    if not chosen.append:
        Path(chosen.log).write_text("", encoding="utf-8")
    ThreadingHTTPServer((chosen.host, chosen.port), Handler).serve_forever()
