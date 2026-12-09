"""Repository links, one-step installs and home screen rows, with local fixtures only."""

import io
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).parent / "runtime"))
from home_rows import HomeRows
from menus import Menus
from repositories import Repositories, repository_from_link

REPOSITORY = """<addon id="repository.fixture" name="Fixture feed" version="2">
<extension point="xbmc.addon.repository"><dir><info>https://fixture.test/index</info>
<datadir>https://fixture.test/packages</datadir></dir></extension></addon>"""


def video(version):
    return f"""<addon id="plugin.video.fixture" name="Demo" version="{version}">
<requires><import addon="xbmc.python" version="3.0.0"/></requires>
<extension point="xbmc.python.pluginsource" library="video.py"><provides>video</provides></extension></addon>"""


def package(files):
    archive = io.BytesIO()
    with ZipFile(archive, "w") as z:
        for name, body in files.items():
            z.writestr(name, body)
    return archive.getvalue()


class LinkTest(unittest.TestCase):
    def test_repository_zip_link(self):
        data = package({"repository.fixture/addon.xml": REPOSITORY})
        manifest = repository_from_link("https://fixture.test/repository.fixture-2.zip", lambda url, limit: data)
        self.assertIn('id="repository.fixture"', manifest)

    def test_source_page_follows_its_repository_zip(self):
        pages = {
            "https://fixture.test/": b'<html><a href="repository.fixture-1.zip">old</a>'
            b'<a href="repository.fixture-2.zip">new</a><a href="other.zip">x</a></html>',
            "https://fixture.test/repository.fixture-2.zip": package({"repository.fixture/addon.xml": REPOSITORY}),
        }
        fetched = []

        def fetch(url, limit):
            fetched.append(url)
            return pages[url]

        self.assertIn("repository.fixture", repository_from_link("https://fixture.test/", fetch))
        self.assertEqual(fetched[-1], "https://fixture.test/repository.fixture-2.zip")

    def test_page_with_several_repositories_asks_for_one(self):
        page = b'<a href="repository.one-1.zip"></a><a href="repository.two-1.zip"></a>'
        with self.assertRaisesRegex(ValueError, "several repositories"):
            repository_from_link("https://fixture.test/", lambda url, limit: page)

    def test_addon_xml_and_bare_feed_links(self):
        self.assertIn("repository.fixture", repository_from_link(
            "https://fixture.test/addon.xml", lambda url, limit: REPOSITORY.encode()))
        feed = ("<addons>" + video("1") + "</addons>").encode()
        manifest = repository_from_link("https://fixture.test/zips/addons.xml", lambda url, limit: feed)
        self.assertIn("<info>https://fixture.test/zips/addons.xml</info>", manifest)
        self.assertIn("<datadir>https://fixture.test/zips/</datadir>", manifest)

    def test_only_https_links(self):
        with self.assertRaises(ValueError):
            repository_from_link("http://fixture.test/", lambda url, limit: b"")


class CatalogueTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.repo = Repositories(Path(folder.name))
        self.repo.manage("disable", "volt.python-libraries")
        self.version = "1"
        zips = {"https://fixture.test/repository.fixture-2.zip": package({"repository.fixture/addon.xml": REPOSITORY})}

        def fetch(url, limit):
            if url.endswith("/index"):
                return ("<addons>" + video(self.version) + "</addons>").encode()
            if url in zips:
                return zips[url]
            return package({
                "plugin.video.fixture/addon.xml": video(self.version),
                "plugin.video.fixture/video.py": "",
            })

        patcher = patch("repositories.download", fetch)
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_link_lists_addons_and_install_publishes_to_home(self):
        ident = self.repo.add("https://fixture.test/repository.fixture-2.zip")
        self.assertIn("listed below", self.repo.refresh_one(ident))
        state = self.repo.state()
        (addon,) = state["videos"]
        self.assertEqual((addon["installed"], addon["repository"]), (False, "Fixture feed"))
        self.assertEqual([r["addons"] for r in state["repositories"] if r["id"] == "repository.fixture"], [1])
        (addon,) = self.repo.manage("install", "plugin.video.fixture")["videos"]
        self.assertTrue(addon["installed"] and addon["visible"] and addon["home"])
        self.assertEqual(self.repo.home(), [("plugin.video.fixture", "Demo")])
        self.repo.manage("home-off", "plugin.video.fixture")
        self.assertEqual(self.repo.home(), [])
        self.assertEqual(self.repo.allowed(), {"plugin.video.fixture"})

    def test_update_keeps_publishing_choices(self):
        self.repo.manage("add", REPOSITORY)
        self.repo.manage("refresh", "")
        self.repo.manage("install", "plugin.video.fixture")
        self.repo.manage("hide", "plugin.video.fixture")
        self.version = "2"
        (addon,) = self.repo.manage("refresh", "")["videos"]
        self.assertTrue(addon["update"])
        (addon,) = self.repo.manage("update", "plugin.video.fixture")["videos"]
        self.assertEqual((addon["version"], addon["update"], addon["visible"]), ("2", False, False))


class HomeRowsTest(unittest.TestCase):
    def test_rows_hold_each_addons_top_menu(self):
        allowed = {"plugin.video.a", "plugin.video.b"}

        def rpc(method, params):
            ident = params["directory"].split("/")[2]
            if ident == "plugin.video.b":
                return {"prompt": {"message": "Are you over 18?", "signature": "x", "yes": "Yes", "no": "No"}}
            return {"files": [
                {"label": "[B]Movies[/B]", "file": "plugin://plugin.video.a/?movies", "filetype": "directory"},
                {"label": "Trailer", "file": "https://media.test/trailer.m3u8", "filetype": "file"},
            ]}

        menus = Menus(rpc, lambda: allowed)
        home = HomeRows(menus, lambda: [("plugin.video.a", "Alpha"), ("plugin.video.b", "Beta")])
        self.assertEqual(home.listing(), [])
        for _ in range(100):
            if not home.loading:
                break
            time.sleep(0.02)
        rows = home.listing()
        self.assertEqual([(r["group"], r["name"], r["folder"]) for r in rows],
                         [("Alpha", "Movies", True), ("Alpha", "Trailer", False), ("Beta", "Beta", True)])
        # Every row and its add-on page open through the normal menu routes.
        self.assertEqual(menus.lookup(rows[0]["id"], True), "plugin://plugin.video.a/?movies")
        self.assertEqual(menus.lookup(rows[1]["id"], False), "https://media.test/trailer.m3u8")
        self.assertEqual(menus.lookup(rows[0]["groupId"], True), "plugin://plugin.video.a/")
        self.assertEqual(rows[2]["id"], rows[2]["groupId"])


if __name__ == "__main__":
    unittest.main()
