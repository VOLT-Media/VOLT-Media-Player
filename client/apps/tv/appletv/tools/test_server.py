#!/usr/bin/env python3
"""Starts a real VOLT server with a small library, for testing the Apple TV app.

    test_server.py <volt program> <empty folder> [--port 7199]

Makes the videos with ffmpeg, creates the owner (sofa / apple-tv-test), adds two libraries,
waits until everything is ready to play, prints "ready", and runs until stopped. Besides:

    POST /approve?code=123456   on port + 1 approves a sign-in code, as a phone would
    POST /preferences?key=value on port + 1 changes the owner's player settings, as a phone would
    POST /stop?message=text     on port + 1 stops everything that is playing, as an administrator would
    GET  /sessions              on port + 1 lists what is playing, as the server sees it

Port + 1 is also the TV tuner, with two channels.
"""
import argparse
import json
import os
import signal
import subprocess
import sys
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from urllib.parse import parse_qs, urlsplit

USER, PASSWORD = "sofa", "apple-tv-test"
SUBTITLES = "".join(f"{n}\n00:00:{n * 4 - 4:02},000 --> 00:00:{n * 4:02},000\n<i>Line {n}</i> of the test\n\n" for n in range(1, 15))
CHAPTERS = ";FFMETADATA1\n" + "".join(
    f"[CHAPTER]\nTIMEBASE=1/1000\nSTART={start}\nEND={end}\ntitle={title}\n"
    for start, end, title in [(0, 4000, "Opening scene"), (4000, 20000, "Intro"), (20000, 40000, "The story")])


def video(path, seconds, color, extra=(), maps=(), codecs=()):
    path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-y",
        "-f", "lavfi", "-i", f"testsrc2=size=1280x720:rate=24,hue=h={color},format=yuv420p",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", *extra,
        "-map", "0:v", "-map", "1:a", *maps, "-t", str(seconds),
        "-c:v", "libx264", "-preset", "ultrafast", "-crf", "34", "-g", "48", "-c:a", "aac", "-b:a", "64k", *codecs, str(path),
    ], check=True)


def make_library(root):
    notes = root / "notes"
    notes.mkdir(parents=True)
    (notes / "lines.srt").write_text(SUBTITLES, encoding="utf-8")
    (notes / "chapters.txt").write_text(CHAPTERS, encoding="utf-8")
    films, shows = root / "Films", root / "Shows" / "Night Train" / "Season 1"
    jobs = [
        # Plays as it is.
        (films / "Direct Film (2020).mp4", 120, 0),
        # Apple devices can't open MKV, so the server has to stream it. Two languages, and subtitles.
        (films / "Streamed Film (2021).mkv", 60, 120, ["-i", str(notes / "lines.srt")], ["-map", "1:a", "-map", "2:s"],
         ["-c:s", "srt", "-metadata:s:a:0", "language=eng", "-metadata:s:a:1", "language=fre", "-metadata:s:s:0", "language=eng"]),
        *[(shows / f"Night Train - S01E0{n} - Part {n}.mp4", 40, 60 * n, ["-i", str(notes / "chapters.txt")], [], ["-map_metadata", "2"])
          for n in (1, 2, 3)],
        *[(notes / f"channel-{n}.ts", 10, 90 * n) for n in (1, 2)],
        *[(films / f"Extra Film {n:02} (20{n:02}).mp4", 2, n * 30) for n in range(1, 10)],
    ]
    with ThreadPoolExecutor(4) as pool:
        list(pool.map(lambda job: video(*job), jobs))
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "mandelbrot=size=600x900", "-frames:v", "1", str(notes / "poster.jpg")],
                   check=True)
    return films, shows.parent.parent, notes


class Volt:
    def __init__(self, origin):
        self.origin, self.token, self.client = origin, None, None

    def call(self, path, body=None, method=None):
        headers = {"Content-Type": "application/json"}
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        if self.client:
            headers["X-Volt-Client"] = self.client
        data = json.dumps(body).encode() if body is not None else None
        with urllib.request.urlopen(urllib.request.Request(self.origin + path, data, headers, method=method), timeout=30) as answer:
            text = answer.read()
            return json.loads(text) if text else None

    def graphql(self, query, **variables):
        answer = self.call("/graphql", {"query": query, "variables": variables})
        if answer.get("errors"):
            raise RuntimeError(answer["errors"])
        return answer["data"]

    def upload_posters(self, poster):
        # The server makes its own from the videos only where FFmpeg can write WebP, which Homebrew's can't.
        for slug in ("films", "shows"):
            for item in self.graphql("query($s: String!) { playerLibrary(slug: $s) { items { titleId } } }", s=slug)["playerLibrary"]["items"]:
                headers = {"Content-Type": "image/jpeg", "Authorization": f"Bearer {self.token}", "X-Volt-Client": self.client}
                urllib.request.urlopen(urllib.request.Request(
                    f"{self.origin}/artwork/items/{item['titleId']}/primary", poster.read_bytes(), headers, method="PUT"), timeout=30).close()

    def sign_in(self):
        device = {"clientDeviceId": "test-phone", "name": "Test phone", "platform": "web"}
        self.client = self.graphql(
            "mutation($i: ClientAuthorizationInput!) { requestClientAuthorization(input: $i) { state clientToken } }", i=device,
        )["requestClientAuthorization"]["clientToken"]
        self.token = self.graphql("mutation($i: SignInInput!) { signIn(input: $i) { accessToken } }",
                                  i={"username": USER, "password": PASSWORD, "device": device})["signIn"]["accessToken"]


def wait_until(what, check, limit=180):
    deadline = time.time() + limit
    while time.time() < deadline:
        try:
            if check():
                return
        except (OSError, urllib.error.URLError):
            pass
        time.sleep(0.5)
    sys.exit(f"The test server gave up waiting for {what}.")


def helper(volt, notes, port):
    channels = "#EXTM3U\n" + "".join(
        f'#EXTINF:-1 tvg-id="test{n}" tvg-chno="{n}",Test Channel {n}\nhttp://127.0.0.1:{port}/channel-{n}.ts\n' for n in (1, 2))
    hour = lambda offset: time.strftime("%Y%m%d%H0000 +0000", time.gmtime(time.time() + offset * 3600))
    guide = "<tv>" + "".join(f'<channel id="test{n}"><display-name>Test Channel {n}</display-name></channel>' for n in (1, 2)) + "".join(
        f'<programme start="{hour(h)}" stop="{hour(h + 1)}" channel="test{n}"><title>Program {h + 1} on {n}</title></programme>'
        for n in (1, 2) for h in range(4)) + "</tv>"

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def answer(self, make):
            try:
                status, body = 200, make()
            except Exception as error:  # Shown to the test, which decides what it means.
                status, body = 500, {"error": str(error)}
            data = json.dumps(body).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def text(self, kind, body):
            self.send_response(200)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body.encode())

        def broadcast(self, name):
            self.send_response(200)
            self.send_header("Content-Type", "video/mp2t")
            self.end_headers()
            tuner = subprocess.Popen(["ffmpeg", "-nostdin", "-v", "error", "-re", "-stream_loop", "-1", "-i", str(notes / name),
                                      "-c", "copy", "-f", "mpegts", "pipe:1"], stdout=subprocess.PIPE)
            try:
                while chunk := tuner.stdout.read(16 * 1024):
                    self.wfile.write(chunk)
            except OSError:
                pass  # Whoever was watching has left.
            finally:
                tuner.kill()
                tuner.wait()

        def do_POST(self):
            asked = {key: values[0] for key, values in parse_qs(urlsplit(self.path).query).items()}
            if self.path.startswith("/preferences"):
                self.answer(lambda: volt.graphql(
                    "mutation($i: SaveDisplayPreferencesInputType!) { saveDisplayPreferences(input: $i) { displayPreferencesId } }",
                    i={"displayPreferencesId": "volt-player", "client": "volt", "customPrefs": [{"key": k, "value": v} for k, v in asked.items()]}))
            elif self.path.startswith("/stop"):
                self.answer(lambda: [volt.graphql("mutation($s: String!, $m: String) { stopStream(playbackSessionId: $s, message: $m) }",
                                                  s=entry["session"]["id"], m=asked.get("message"))
                                     for entry in volt.graphql("{ activePlaybackSessions { session { id } } }")["activePlaybackSessions"]])
            else:
                self.answer(lambda: volt.call(f"/QuickConnect/Authorize?code={asked.get('code', '')}", method="POST"))

        def do_GET(self):
            if self.path.startswith("/moved"):  # Another server, trying to be handed the app's tokens.
                self.send_response(302)
                self.send_header("Location", f"{volt.origin}/health")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            if self.path == "/channels.m3u":
                return self.text("audio/x-mpegurl", channels)
            if self.path == "/guide.xml":
                return self.text("application/xml", guide)
            if self.path in ("/channel-1.ts", "/channel-2.ts"):
                return self.broadcast(self.path[1:])
            self.answer(lambda: volt.graphql(
                "{ activePlaybackSessions { session { id playableRef selectedMethod state positionMs isPaused } } }"))
    return Handler


def main():
    options = argparse.ArgumentParser()
    options.add_argument("volt", type=lambda path: str(Path(path).resolve()))  # It runs from another folder.
    options.add_argument("folder", type=Path)
    options.add_argument("--port", type=int, default=7199)
    chosen = options.parse_args()
    signal.signal(signal.SIGTERM, lambda *_: sys.exit())  # So that the server stops too.
    root = chosen.folder.resolve()
    films, shows, notes = make_library(root)
    data = root / "data"
    data.mkdir()
    environment = {**os.environ, "VOLT_DATABASE_PATH": str(data / "volt.sqlite3"), "VOLT_SEARCH_DATA_DIR": str(data / "search"),
                   "VOLT_PLAYBACK_HLS_ROOT_DIR": str(data / "hls"), "VOLT_SUBTITLE_ARTIFACTS_DIR": str(data / "subtitles"),
                   "VOLT_TRICKPLAY_ARTIFACTS_DIR": str(data / "trickplay"), "VOLT_MEDIA_TOOLS_PATH_FALLBACK_ENABLED": "true",
                   "VOLT_UPDATE_CHECK_ENABLED": "false", "VOLT_CAST_ENABLED": "false"}
    subprocess.run([chosen.volt, "users", "bootstrap-owner", "--username", USER, "--display-name", "Sofa", "--password-stdin"],
                   input=PASSWORD.encode(), env=environment, cwd=data, check=True, stdout=subprocess.DEVNULL)
    with open(root / "server.log", "wb") as log:
        server = subprocess.Popen([chosen.volt, "serve", "--listen", f"127.0.0.1:{chosen.port}"],
                                  env=environment, cwd=data, stdout=log, stderr=log)
    try:
        volt = Volt(f"http://127.0.0.1:{chosen.port}")
        wait_until("the server to answer", lambda: volt.call("/api/volt/handshake"))
        volt.sign_in()
        for name, path, kind in [("Films", films, "movies"), ("Shows", shows, "tvshows")]:
            volt.graphql("mutation($i: AddLibraryRootInput!) { addLibraryRoot(input: $i) { id } }",
                         i={"name": name, "path": str(path), "collectionType": kind})

        def ready():
            found = [volt.graphql("query($s: String!) { playerLibrary(slug: $s) { totalCount items { playableRef } } }", s=slug)["playerLibrary"]
                     for slug in ("films", "shows")]
            return found[0] and found[1] and found[0]["totalCount"] == 11 and found[1]["totalCount"] == 1 and \
                all(item["playableRef"] for item in found[0]["items"])
        wait_until("the library", ready)
        volt.upload_posters(notes / "poster.jpg")
        ThreadingHTTPServer.daemon_threads = True
        phone = ThreadingHTTPServer(("127.0.0.1", chosen.port + 1), helper(volt, notes, chosen.port + 1))
        serving = Thread(target=phone.serve_forever)
        serving.daemon = True
        serving.start()
        volt.graphql('mutation { configureLiveTv(enabled: true, freeProvider: "") }')
        volt.graphql("mutation($u: String!, $g: String!) { addLiveTvSource(name: \"Test tuner\", kind: \"m3u\", url: $u, guideUrl: $g) }",
                     u=f"http://127.0.0.1:{chosen.port + 1}/channels.m3u", g=f"http://127.0.0.1:{chosen.port + 1}/guide.xml")
        print("ready", flush=True)
        serving.join()
    except KeyboardInterrupt:
        pass
    finally:
        server.terminate()
        server.wait(20)


if __name__ == "__main__":
    main()
