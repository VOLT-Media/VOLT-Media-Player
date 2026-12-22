"""Public worker routes for federated Live TV, using only local synthetic media."""

import json
import os
import subprocess
import sys
import tempfile
import textwrap
import threading
import time
import unittest
from unittest.mock import patch
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import ProxyHandler, build_opener

sys.path.insert(0, str(Path(__file__).parent / "runtime"))
from bridge import Tuner, provider_attempts
from host import Runtime
from menus import Menus
from live_channels import LiveChannels


class LiveChannelTest(unittest.TestCase):
    def setUp(self):
        # Test providers serve media from this machine; production playback
        # refuses private addresses (see bridge.require_public_media_host).
        allow_local_media = patch("bridge.require_public_media_host")
        allow_local_media.start()
        self.addCleanup(allow_local_media.stop)

    def test_linear_channels_are_indexed_before_large_event_schedules(self):
        owner = "plugin.video.fixture"
        base = f"plugin://{owner}/"
        def browse(method, params):
            path = urlsplit(params["directory"]).path
            if path == "/":
                entries = [("Live Sports Schedule", "events"), ("Live TV", "channels")]
            elif path == "/events":
                entries = [(f"Event {i}", f"event/{i}") for i in range(300)]
            elif path == "/channels":
                entries = [("Networks", "networks")]
            elif path == "/networks":
                return {"files": [{"label": "Network One", "file": base + "stream", "filetype": "file"}]}
            else:
                entries = []
            return {"files": [{"label": name, "file": base + target, "filetype": "directory"}
                              for name, target in entries]}

        index = LiveChannels(Menus(browse, lambda: {owner}))
        index._scan({owner})
        self.assertEqual([row["name"] for row in index.listing()], ["Network One"])

    def test_second_addon_precedes_redundant_first_addon_paths(self):
        candidates = [("alpha", "a1"), ("alpha", "a2"), ("alpha", "a3"),
                      ("bravo", "b1"), ("bravo", "b2"), ("charlie", "c1")]
        self.assertEqual([path for _, path, _ in provider_attempts(candidates)],
                         ["a1", "b1", "c1", "a2", "b2", "a3"])

    def serve(self, server):
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(server.server_close)
        self.addCleanup(thread.join, 5)
        self.addCleanup(server.shutdown)

    def media_feed(self):
        ffmpeg = os.environ.get("VOLT_TEST_FFMPEG", "ffmpeg")
        sample = subprocess.run(
            [ffmpeg, "-nostdin", "-loglevel", "error", "-f", "lavfi", "-i",
             "color=size=160x90:rate=10", "-t", "1", "-c:v", "mpeg2video",
             "-f", "mpegts", "pipe:1"], capture_output=True, check=True, timeout=20,
        ).stdout
        self.assertGreater(len(sample), 188)
        unavailable = threading.Event()
        requests = []

        class Feed(BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append(self.path)
                if unavailable.is_set() or self.path != "/working.ts":
                    self.send_error(503)
                    return
                self.send_response(200)
                self.send_header("Content-Type", "video/mp2t")
                self.send_header("Content-Length", str(len(sample)))
                self.end_headers()
                self.wfile.write(sample)

            def log_message(self, *_):
                pass

        feed = ThreadingHTTPServer(("127.0.0.1", 0), Feed)
        self.serve(feed)
        return ffmpeg, feed, requests, unavailable

    def test_provider_dialog_starts_with_preselection_and_recovers(self):
        ffmpeg, feed, requests, unavailable = self.media_feed()
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        package = root / "fixture"
        package.mkdir()
        ident = "plugin.video.fixture"
        (package / "addon.xml").write_text(
            f'<addon id="{ident}" name="Fixture" version="1.0">'
            '<extension point="xbmc.python.pluginsource" library="video.py">'
            '<provides>video</provides></extension></addon>', encoding="utf8")
        (package / "video.py").write_text(textwrap.dedent(f"""
            import sys, xbmcgui, xbmcplugin
            if sys.argv[2] == '?news':
                selection = xbmcgui.Dialog().select('Select provider', ['Backup', 'Preferred'], preselect=1)
                path = ['working.ts', 'unavailable.ts'][selection]
                xbmcplugin.setResolvedUrl(1, True, xbmcgui.ListItem(path='http://127.0.0.1:{feed.server_port}/' + path))
            elif sys.argv[2] == '?slow':
                import time
                time.sleep(30)
            elif sys.argv[2] == '?broken':
                raise RuntimeError('private provider details')
            elif sys.argv[2] == '?empty':
                pass
            else:
                folder = not sys.argv[2]
                item = xbmcgui.ListItem(label='Live TV' if folder else 'Fixture News')
                xbmcplugin.addDirectoryItem(1, sys.argv[0] + ('?live' if folder else '?news'), item, folder)
                xbmcplugin.endOfDirectory(1)
        """), encoding="utf8")
        runtime = Runtime(root / "host")
        self.addCleanup(runtime.close)
        with runtime.repo.db() as db:
            db.execute("INSERT INTO installed(id,name,version,kind,path,visible) VALUES(?,?,?,?,?,?)",
                       (ident, "Fixture", "1.0", "video", str(package), 1))
        tuner = Tuner(0, "fixture", runtime.resolve, lambda: ffmpeg,
                      Menus(runtime.browse, runtime.repo.allowed))
        tuner.resolve_choice = runtime.resolve_choice
        self.serve(tuner)
        http = build_opener(ProxyHandler({}))
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            with http.open(tuner.base + "menu/live", timeout=5) as response:
                channels = json.load(response)
            if channels:
                break
            time.sleep(.05)
        self.assertEqual([row["name"] for row in channels], ["Fixture News"])
        play = tuner.base + "play/" + channels[0]["id"]
        with http.open(play, timeout=30) as response:
            data = response.read()
            self.assertEqual(response.headers.get_content_type(), "video/mp2t")
        self.assertGreater(len(data), 188)
        self.assertEqual(set(data[::188]), {0x47})
        self.assertEqual(list(dict.fromkeys(requests)), ["/unavailable.ts", "/working.ts"])
        unavailable.set()
        requests.clear()
        with self.assertRaises(HTTPError) as exhausted:
            http.open(play, timeout=30)
        self.assertEqual(exhausted.exception.code, 502)
        self.assertEqual(exhausted.exception.headers["X-Volt-Live-Failure"], "no-media")
        self.assertEqual(list(dict.fromkeys(requests)), ["/unavailable.ts", "/working.ts"])
        for route, reason in [("empty", "no-media"), ("broken", "resolve-failed"),
                              ("slow", "resolve-timeout")]:
            with self.subTest(route=route):
                tuner.resolve_choice = lambda path, choice, timeout: runtime.resolve_choice(
                    f"plugin://{ident}/?{route}", choice, .3 if route == "slow" else timeout)
                with self.assertRaises(HTTPError) as failure:
                    http.open(play, timeout=15)
                self.assertEqual(failure.exception.code, 502)
                self.assertEqual(failure.exception.headers["X-Volt-Live-Failure"], reason)
                self.assertEqual(failure.exception.read(), b"")

    def test_federated_channel_failover_and_revoked_sources(self):
        ffmpeg, feed, _, _ = self.media_feed()
        providers = ["plugin.video.alpha", "plugin.video.bravo", "plugin.video.hidden"]
        published = set(providers[:2])
        browsed = []
        resolved = []

        def browse(method, params):
            if method == "Addons.GetAddons":
                return {"addons": [{"name": owner.split(".")[-1], "addonid": owner}
                                   for owner in providers]}
            path = urlsplit(params["directory"])
            browsed.append((path.netloc, path.path))
            base = f"plugin://{path.netloc}/"
            if path.path == "/":
                entries = [("Live TV", "live", "directory"), ("Movies", "movies", "directory")]
                if path.netloc == providers[1]:
                    entries = [("Sports", "sports", "directory")]
            elif path.path == "/sports":
                entries = [("FULL LIVE SITES", "sites", "directory")]
            elif path.path == "/sites":
                entries = [("FULL SITE LIVE (Provider)", "live", "directory")]
            elif path.path == "/live":
                name = ("*BBC News 1" if path.netloc == providers[0] else
                        "[COLOR red]24/7[/COLOR] [COLOR blue]NEWS CHANNELS[/COLOR] [COLOR orange]BBC News 1[/COLOR]")
                entries = [(name, "news", "file"), ("BBC News 2", "news2", "file"),
                           ("[B]No results found[/B]", "empty", "file")]
            else:
                entries = [("Feature Film", "feature", "file")]
            files = [{"label": label, "file": base + endpoint, "filetype": kind}
                     for label, endpoint, kind in entries]
            if path.path == "/live":
                files.append({"label": "The Lighthouse", "file": base + "ondemand",
                              "filetype": "file", "mediatype": "movie"})
            return {"files": files}

        def resolve(path, *_):
            owner = urlsplit(path).netloc
            resolved.append(owner)
            endpoint = "working.ts" if owner == providers[1] else "unavailable.ts"
            return f"http://127.0.0.1:{feed.server_port}/{endpoint}"

        tuner = Tuner(0, "fixture", resolve, lambda: ffmpeg, Menus(browse, published.copy))
        self.serve(tuner)
        http = build_opener(ProxyHandler({}))

        def lineup():
            with http.open(tuner.base + "menu/live", timeout=5) as response:
                return json.load(response)

        deadline = time.monotonic() + 10
        while True:
            channels = lineup()
            if channels and all((owner, "/live") in browsed for owner in providers[:2]):
                break
            if time.monotonic() >= deadline:
                self.fail(f"Live channels did not finish indexing: {channels!r}, {browsed!r}")
            time.sleep(.05)
        self.assertEqual([entry["name"] for entry in channels], ["BBC News 1", "BBC News 2"])
        for channel, endpoint in zip(channels, ["news", "news2"]):
            self.assertEqual(tuner.live.candidates(channel["id"]), [
                (owner, f"plugin://{owner}/{endpoint}") for owner in providers[:2]
            ])
        self.assertFalse(channels[0]["folder"])
        self.assertNotIn(providers[2], [owner for owner, _ in browsed])

        url = tuner.base + "play/" + channels[0]["id"]
        with http.open(url, timeout=15) as response:
            self.assertEqual(response.headers.get_content_type(), "video/mp2t")
            data = response.read()
        self.assertEqual(resolved, providers[:2])
        self.assertGreater(len(data), 188)
        self.assertEqual(set(data[::188]), {0x47})
        decoded = subprocess.run(
            [ffmpeg, "-nostdin", "-loglevel", "error", "-i", "pipe:0",
             "-frames:v", "1", "-f", "framemd5", "pipe:1"],
            input=data, capture_output=True, check=True, timeout=15,
        )
        self.assertTrue(any(line.startswith(b"0,") for line in decoded.stdout.splitlines()))

        published.clear()
        self.assertEqual(lineup(), [])
        with self.assertRaises(HTTPError) as revoked:
            http.open(url, timeout=5)
        self.assertEqual(revoked.exception.code, 404)
        self.assertEqual(resolved, providers[:2])
