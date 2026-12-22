import io
import json
import os
from functools import partial
from http.server import BaseHTTPRequestHandler, SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import threading
import unittest
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.request import ProxyHandler, build_opener
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).parent / "runtime"))
from bridge import Tuner, remux_command
from host import Runtime
from menus import Menus
from health import StreamHealth, probe_stream
from runner import plugin_path

REPOSITORY = """<addon id="repository.fixture" name="Fixture feed" version="1">
<extension point="xbmc.addon.repository"><dir><info>https://fixture.test/index</info>
<datadir>https://fixture.test/packages</datadir></dir></extension></addon>"""
ADDON = """<addon id="plugin.video.fixture" name="Demo" version="1">
<requires><import addon="xbmc.python" version="3.0.0"/></requires>
<extension point="xbmc.service" library="service.py"/>
<extension point="xbmc.python.pluginsource" library="video.py"><provides>video</provides></extension></addon>"""
PLUGIN = """
import sys, xbmc, xbmcplugin, xbmcgui, xbmcaddon
xbmc.executebuiltin("ActivateWindow(busydialognocancel)")
assert xbmcaddon.Addon("xbmc.addon").getAddonInfo("version").startswith("21.")
action = sys.argv[2]
if action == '?play':
    assert xbmcgui.Dialog().select('Choose Player', ['First', 'Second']) == 0
    xbmcplugin.setResolvedUrl(1, True, xbmcgui.ListItem(path=MEDIA))
elif action == '?player':
    xbmc.Player().play(MEDIA, xbmcgui.ListItem(label="Game"))
    xbmc.Monitor().waitForAbort()
else:
    folder = not action
    item = xbmcgui.ListItem(label='Sports' if folder else 'Game')
    xbmcplugin.addDirectoryItem(1,sys.argv[0]+('?sports' if folder else '?play'),item,folder)
    xbmcplugin.endOfDirectory(1)
"""


class AdapterTest(unittest.TestCase):
    def setUp(self):
        # Test providers serve media from this machine; production playback
        # refuses private addresses (see bridge.require_public_media_host).
        allow_local_media = patch("bridge.require_public_media_host")
        allow_local_media.start()
        self.addCleanup(allow_local_media.stop)

    @unittest.skipUnless(os.name == "nt", "Windows path handling")
    def test_windows_package_paths(self):
        for path, expected in [
            (r"\\?\C:\addons\demo", r"C:\addons\demo"),
            (r"\\?\UNC\server\share\demo", r"\\server\share\demo"),
        ]:
            self.assertEqual(plugin_path(path), expected)

    def test_first_run_confirmation_and_independent_browsing_sessions(self):
        with tempfile.TemporaryDirectory() as folder:
            package = Path(folder) / "demo"
            package.mkdir()
            ident = "plugin.video.cumination"
            (package / "addon.xml").write_text(ADDON.replace("plugin.video.fixture", ident)
                .replace('<extension point="xbmc.service" library="service.py"/>', ""))
            (package / "video.py").write_text(textwrap.dedent("""
                import sys, xbmc, xbmcaddon, xbmcgui, xbmcplugin
                addon = xbmcaddon.Addon()
                if not addon.getSetting("cuminationage"):
                    if not xbmcgui.Dialog().yesno("Demo", "Enable demo categories?", nolabel="Exit", yeslabel="Enter"):
                        sys.exit()
                    addon.setSetting("cuminationage", "true")
                xbmc.executebuiltin("ActivateWindow(10147)")
                xbmcgui.Window(10147).getControl(5).setText("Demo changelog")
                xbmcplugin.addDirectoryItem(1, sys.argv[0] + "?next", xbmcgui.ListItem(label="Categories"), True)
                xbmcplugin.endOfDirectory(1)
            """))
            runtime = Runtime(Path(folder) / "host")
            try:
                with runtime.repo.db() as db:
                    db.execute("INSERT INTO installed(id,name,version,kind,path,visible) VALUES(?,?,?,?,?,?)",
                               (ident, "Demo", "1", "video", str(package), 1))
                menus = Menus(runtime.browse, runtime.repo.allowed)
                root = menus.listing("root")[0]["id"]
                decline, accept = menus.listing(root)
                self.assertIn("Enable demo categories?", accept["name"])
                self.assertEqual(menus.listing(decline["id"]), [])
                section, = menus.listing(accept["id"])
                self.assertEqual(section["name"], "Categories")
                self.assertEqual(menus.listing(section["id"])[0]["name"], "Categories")
                fresh = menus.listing(root)
                self.assertEqual([i["name"] for i in fresh], [decline["name"], accept["name"]])
                self.assertNotEqual(fresh[1]["id"], accept["id"])
            finally:
                runtime.close()

    def test_periodic_get_hides_and_restores_entries(self):
        statuses = [404, 503, 200]
        requests = []

        class Media(BaseHTTPRequestHandler):
            def do_GET(self):
                requests.append((self.path, self.headers.get("Referer")))
                self.send_response(statuses.pop(0))
                self.end_headers()

        media = ThreadingHTTPServer(("127.0.0.1", 0), Media)
        self.serve(media)
        url = f"http://127.0.0.1:{media.server_port}/live|Referer=https%3A%2F%2Fexample.org"
        allowed = lambda: {"plugin.video.test"}
        def browse(method, params):
            if method == "Addons.GetAddons":
                return {"addons": [{"addonid": "plugin.video.test", "name": "Test"}]}
            return {"files": [
                {"label": "Stream", "file": url, "filetype": "file"},
                {"label": "Folder", "file": "plugin://plugin.video.test/sub", "filetype": "directory"},
            ]}

        menus = Menus(browse, allowed)
        menus.health = StreamHealth(allowed)
        folder = menus.listing("root")[0]["id"]
        stream, subfolder = menus.listing(folder)
        self.assertIsNone(probe_stream(url))  # Private addresses are skipped in production.
        with patch("health.ip_address") as address, patch("health.time.monotonic", return_value=1000) as now:
            address.return_value.is_global = True
            address.return_value.is_multicast = False
            with menus.health.lock:
                menus.health.entries[stream["id"]].due = 1000
            for timestamp in (1000, 1060, 1120):
                now.return_value = timestamp
                menus.health.check_next()
                expected = [stream, subfolder] if timestamp == 1120 else [subfolder]
                self.assertEqual(menus.listing("cached-" + folder), expected)
        self.assertEqual(requests, [("/live", "https://example.org")] * 3)

    def serve(self, server):
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        self.addCleanup(server.server_close)
        self.addCleanup(thread.join)
        self.addCleanup(server.shutdown)

    def test_native_install_browse_resolve_and_play(self):
        ffmpeg = os.environ.get("VOLT_TEST_FFMPEG", "ffmpeg")
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        folder = temporary.name
        subprocess.run(
            [
                ffmpeg,
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=size=160x90:rate=10",
                "-t",
                "1",
                "-c:v",
                "mpeg2video",
                "-f",
                "hls",
                str(Path(folder) / "sample.m3u8"),
            ],
            check=True,
        )
        media = ThreadingHTTPServer(
            ("127.0.0.1", 0), partial(SimpleHTTPRequestHandler, directory=folder)
        )
        self.serve(media)
        archive = io.BytesIO()
        with ZipFile(archive, "w") as z:
            z.writestr("plugin.video.fixture/addon.xml", ADDON)
            z.writestr("plugin.video.fixture/service.py", "import xbmc\nxbmc.Monitor().waitForAbort()\n")
            z.writestr(
                "plugin.video.fixture/video.py",
                f'MEDIA="http://127.0.0.1:{media.server_port}/sample.m3u8"\n'
                + textwrap.dedent(PLUGIN),
            )
        runtime = Runtime(Path(folder) / "host")
        self.addCleanup(runtime.close)

        def fetch(url, limit):
            return (
                ("<addons>" + ADDON + "</addons>").encode()
                if url.endswith("/index")
                else archive.getvalue()
            )

        with patch("repositories.download", fetch):
            repo = runtime.repo
            repo.manage("disable", "volt.python-libraries")
            repo.manage("add", REPOSITORY)
            repo.manage("refresh", "")
            repo.manage("install", "plugin.video.fixture")
            repo.manage("show", "plugin.video.fixture")
        tuner = Tuner(
            0,
            "private",
            runtime.resolve,
            lambda: ffmpeg,
            Menus(runtime.browse, repo.allowed),
        )
        self.serve(tuner)
        http = build_opener(ProxyHandler({}))

        def menu(key):
            with http.open(tuner.base + "menu/" + key) as response:
                return json.load(response)

        (root,) = menu("root")
        (sports,) = menu(root["id"])
        (game,) = menu(sports["id"])
        self.assertEqual(
            [root["name"], sports["name"], game["name"]], ["Demo", "Sports", "Game"]
        )
        channel = tuner.base + "play/" + game["id"]
        self.assertEqual(runtime.resolve("plugin://plugin.video.fixture/?player"),
                         f"http://127.0.0.1:{media.server_port}/sample.m3u8")
        with http.open(channel) as response:
            data = response.read()
        self.assertGreater(len(data), 188)
        self.assertEqual(set(data[::188]), {0x47})
        frame = subprocess.run([ffmpeg, "-loglevel", "error", "-i", "pipe:0",
            "-frames:v", "1", "-f", "framemd5", "pipe:1"], input=data,
            stdout=subprocess.PIPE, check=True, timeout=15)
        self.assertTrue(any(line.startswith(b"0,") for line in frame.stdout.splitlines()))
        self.assertIsNone(runtime.services["plugin.video.fixture"].poll())
        repo.manage("hide", "plugin.video.fixture")
        with self.assertRaises(HTTPError) as hidden:
            http.open(channel)
        self.assertEqual(hidden.exception.code, 404)

    def test_new_resolved_link_replaces_failure_and_hidden_addon_stops_checks(self):
        published = {"video"}
        health = StreamHealth(lambda: published)
        with patch("health.probe_stream", side_effect=[503, 200]) as probe:
            health.watch("item", "video", "https://example.org/old", dynamic=True)
            health.check_next()
            self.assertTrue(health.hidden("item"))
            health.watch("item", "video", "https://example.org/new", dynamic=True)
            health.check_next()
            self.assertFalse(health.hidden("item"))
            published.clear()
            health.watch("item", "video", "https://example.org/last", dynamic=True)
            health.check_next()
            self.assertEqual(probe.call_count, 2)
            self.assertNotIn("item", health.entries)

    def test_provider_options(self):
        args = remux_command(
            "ffmpeg", "https://example.org/video|Referer=https%3A%2F%2Fexample.org"
        )
        self.assertIn("Referer: https://example.org\r\n", args)
        for url in ["file:///sample.ts", "https://example.org/v|Cookie=a%0D%0Ab"]:
            with self.assertRaises(ValueError):
                remux_command("ffmpeg", url)


class PrivateAddressTest(unittest.TestCase):
    def test_media_and_repositories_refuse_private_addresses(self):
        from bridge import require_public_media_host
        from repositories import public_https

        for url in ["http://127.0.0.1:8080/admin", "http://192.168.1.1/", "http://[::1]/"]:
            with self.assertRaises(ValueError):
                require_public_media_host(url)
        for url in ["https://127.0.0.1/repo.xml", "https://10.0.0.5/addons.xml"]:
            with self.assertRaises(ValueError):
                public_https(url)


if __name__ == "__main__":
    unittest.main()
