"""Server-owned repository catalogue and staged installation of Python video add-ons."""

import gzip
from contextlib import contextmanager
import hashlib
import importlib.util
import io
import ipaddress
import json
from pathlib import Path
import re
import shutil
import socket
import sqlite3
import tempfile
import threading
from urllib.parse import urljoin, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener
import xml.etree.ElementTree as ET
from zipfile import ZipFile

ID = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,119}")
VERSION = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9._+-]{0,119}")
LIBRARIES = "volt.python-libraries"
LIBRARY_BASE = "https://mirrors.kodi.tv/addons/omega/"
PYTHON_MODULES = {
    "script.module.requests": "requests",
    "script.module.six": "six",
    "script.module.beautifulsoup4": "bs4",
    "script.module.simplejson": "simplejson",
    "script.module.pycryptodome": "Cryptodome",
}
BUILTINS = {"xbmc.python", "xbmc.addon", "inputstream.ffmpegdirect"}


def xml(raw):
    if re.search(rb"<!\s*(?:ENTITY|DOCTYPE)", raw, re.I):
        raise ValueError("Unsupported XML declaration")
    return ET.fromstring(raw)


def version(value):
    return tuple(
        (1, int(n)) if n.isdigit() else (0, n.lower())
        for n in re.findall(r"\d+|[a-zA-Z]+", value)
    )


def https(value):
    parsed = urlsplit(value)
    if (
        parsed.scheme != "https"
        or not parsed.hostname
        or parsed.username
        or parsed.password
    ):
        raise ValueError("Repository locations must use HTTPS")
    return value


def download(url, limit):
    try:
        return read_download(url, limit)
    except OSError:
        if not url.startswith(LIBRARY_BASE):
            raise
        return read_download(
            "https://mirrors.xmission.com/kodi/addons/omega/"
            + url[len(LIBRARY_BASE) :],
            limit,
        )


def public_https(value):
    """An HTTPS URL whose host resolves only to public internet addresses, so a
    repository cannot point the server at itself or the home network."""
    host = urlsplit(https(value)).hostname
    try:
        answers = socket.getaddrinfo(host, 443, proto=socket.IPPROTO_TCP)
    except OSError as error:
        raise OSError(f"Cannot resolve {host}") from error
    if not answers or any(
        not ipaddress.ip_address(answer[4][0].split("%", 1)[0]).is_global
        for answer in answers
    ):
        raise ValueError("Repository locations must be public internet addresses")
    return value


class CheckedRedirects(HTTPRedirectHandler):
    """Validates every redirect hop before it is followed."""

    max_redirections = 5

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        public_https(urljoin(req.full_url, newurl))
        return super().redirect_request(req, fp, code, msg, headers, newurl)


OPENER = build_opener(CheckedRedirects)


def read_download(url, limit):
    with OPENER.open(
        Request(public_https(url), headers={"User-Agent": "Volt plugin host/1"}),
        timeout=15,
    ) as response:
        https(response.geturl())
        data = response.read(limit + 1)
    if len(data) > limit:
        raise ValueError("Repository download exceeds the size limit")
    return data


def repository_manifest(raw):
    if len(raw.encode()) > 131072:
        raise ValueError("Repository manifest is too large")
    addon = xml(raw.encode())
    ident = addon.get("id", "")
    if not ident.startswith("repository.") or not ID.fullmatch(ident):
        raise ValueError("Choose a Kodi repository manifest")
    extension = addon.find("extension[@point='xbmc.addon.repository']")
    if extension is None:
        raise ValueError("Repository has no catalogue")
    feeds = []
    for directory in extension.findall("dir") or [extension]:
        feeds.append(
            (
                https((directory.findtext("info") or "").strip()),
                https((directory.findtext("datadir") or "").strip()),
            )
        )
    if len(feeds) > 32:
        raise ValueError("Too many repository feeds")
    return ident, addon.get("name", ident), addon.get("version", ""), feeds


def video_addon(metadata):
    extension = metadata.find("extension[@point='xbmc.python.pluginsource']")
    return extension is not None and "video" in extension.findtext("provides", "").split()


def clean_label(label):
    return re.sub(r"\[/?(?:COLOR[^\]]*|B|I)\]", "", label, flags=re.I)


class Repositories:
    def __init__(self, root):
        self.root = Path(root)
        self.packages = self.root / "packages"
        self.packages.mkdir(parents=True, exist_ok=True)
        self.lock = threading.Lock()
        with self.db() as db:
            db.executescript("""
                CREATE TABLE IF NOT EXISTS repos (id TEXT PRIMARY KEY,name TEXT,version TEXT,feeds TEXT,enabled INTEGER);
                CREATE TABLE IF NOT EXISTS catalogue (repo TEXT,id TEXT,version TEXT,manifest TEXT,url TEXT,PRIMARY KEY(repo,id));
                CREATE TABLE IF NOT EXISTS installed (id TEXT PRIMARY KEY,name TEXT,version TEXT,kind TEXT,path TEXT,visible INTEGER);
            """)
            db.execute(
                "INSERT OR IGNORE INTO repos VALUES(?,?,?,?,1)",
                (
                    LIBRARIES,
                    "Python dependency libraries",
                    "Omega",
                    json.dumps([(LIBRARY_BASE + "addons.xml.gz", LIBRARY_BASE)]),
                ),
            )

    @contextmanager
    def db(self):
        db = sqlite3.connect(self.root / "catalogue.sqlite", timeout=15)
        try:
            with db:
                yield db
        finally:
            db.close()

    def allowed(self):
        with self.db() as db:
            return {
                r[0]
                for r in db.execute(
                    "SELECT id FROM installed WHERE visible=1 AND kind='video'"
                )
            }

    def installed(self):
        with self.db() as db:
            return dict(db.execute("SELECT id,path FROM installed"))

    def state(self, message=""):
        with self.db() as db:
            repos = [
                dict(id=i, name=clean_label(n), version=v, enabled=bool(e))
                for i, n, v, e in db.execute(
                    "SELECT id,name,version,enabled FROM repos ORDER BY name"
                )
            ]
            videos = {}
            for ident, v, manifest in db.execute(
                "SELECT c.id,c.version,c.manifest FROM catalogue c JOIN repos r ON r.id=c.repo WHERE r.enabled=1"
            ):
                addon = ET.fromstring(manifest)
                if video_addon(addon):
                    videos[ident] = dict(
                        id=ident,
                        name=clean_label(addon.get("name", ident)),
                        version=v,
                        installed=False,
                        visible=False,
                    )
            for ident, n, v, shown in db.execute(
                "SELECT id,name,version,visible FROM installed WHERE kind='video'"
            ):
                videos[ident] = dict(
                    id=ident,
                    name=clean_label(n),
                    version=v,
                    installed=True,
                    visible=bool(shown),
                )
        return dict(
            repositories=repos,
            videos=sorted(videos.values(), key=lambda v: v["name"].casefold()),
            message=message,
        )

    def refresh(self, repo, feeds):
        errors = []
        for index, base in feeds:
            try:
                body = download(index, 16 << 20)
                if body.startswith(b"\x1f\x8b"):
                    with gzip.GzipFile(fileobj=io.BytesIO(body)) as stream:
                        body = stream.read((24 << 20) + 1)
                if len(body) > 24 << 20:
                    raise ValueError("Catalogue is too large")
                addons = xml(body)
                if addons.tag != "addons":
                    raise ValueError("Expected an add-on index")
                rows = []
                for addon in addons.findall("addon"):
                    ident, v = addon.get("id", ""), addon.get("version", "")
                    if (
                        repo == LIBRARIES
                        and addon.find("extension[@point='xbmc.python.module']") is None
                    ):
                        continue
                    if ID.fullmatch(ident) and VERSION.fullmatch(v):
                        key = repo + "|" + index
                        rows.append(
                            (
                                repo,
                                ident,
                                v,
                                ET.tostring(addon, encoding="unicode"),
                                urljoin(
                                    base.rstrip("/") + "/", f"{ident}/{ident}-{v}.zip"
                                ),
                                key,
                            )
                        )
                with self.db() as db:
                    db.execute(
                        "CREATE TABLE IF NOT EXISTS feed_items(repo TEXT,id TEXT,version TEXT,manifest TEXT,url TEXT,feed TEXT,PRIMARY KEY(feed,id))"
                    )
                    db.execute(
                        "DELETE FROM feed_items WHERE feed=?", (repo + "|" + index,)
                    )
                    db.executemany(
                        "INSERT OR REPLACE INTO feed_items VALUES(?,?,?,?,?,?)", rows
                    )
                    db.execute("DELETE FROM catalogue WHERE repo=?", (repo,))
                    candidates = db.execute(
                        "SELECT repo,id,version,manifest,url FROM feed_items WHERE repo=?",
                        (repo,),
                    ).fetchall()
                    db.executemany(
                        "INSERT OR REPLACE INTO catalogue VALUES(?,?,?,?,?)",
                        sorted(candidates, key=lambda r: version(r[2])),
                    )
            except (ValueError, OSError, ET.ParseError):
                errors.append(urlsplit(index).hostname)
        return errors

    def install(self, ident):
        if not ID.fullmatch(ident):
            raise ValueError("Invalid add-on ID")
        with self.db() as db, tempfile.TemporaryDirectory(dir=self.packages) as stage:
            installed = dict(db.execute("SELECT id,version FROM installed"))
            pending, visiting = {}, set()

            def prepare(key, minimum=""):
                if key in BUILTINS or (
                    key in installed and version(installed[key]) >= version(minimum)
                ):
                    return
                if key in PYTHON_MODULES and importlib.util.find_spec(
                    PYTHON_MODULES[key]
                ):
                    return
                if key in pending or key in visiting:
                    return
                rows = db.execute(
                    "SELECT c.version,c.url FROM catalogue c JOIN repos r ON r.id=c.repo WHERE r.enabled=1 AND c.id=?",
                    (key,),
                ).fetchall()
                choices = [
                    (v, url) for v, url in rows if version(v) >= version(minimum)
                ]
                if not choices:
                    hint = (
                        " or install the host Python requirements"
                        if key in PYTHON_MODULES
                        else ""
                    )
                    raise ValueError(
                        f"Missing dependency {key}. Enable its repository and refresh{hint}."
                    )
                v, url = max(choices, key=lambda r: version(r[0]))
                visiting.add(key)
                archive = download(url, 96 << 20)
                directory = Path(stage) / key
                directory.mkdir()
                with ZipFile(io.BytesIO(archive)) as package:
                    size = 0
                    for item in package.infolist():
                        parts = item.filename.rstrip("/").split("/")
                        if (
                            parts[0] != key
                            or any(
                                not p
                                or p in (".", "..")
                                or ":" in p
                                or "\\" in p
                                or p[-1] in ". "
                                for p in parts
                            )
                            or (item.external_attr >> 16) & 0o170000 == 0o120000
                        ):
                            raise ValueError("Unexpected path in add-on package")
                        size += item.file_size
                        if size > 240 << 20 or len(package.infolist()) > 24000:
                            raise ValueError("Add-on package is too large")
                        path = directory.joinpath(*parts[1:])
                        if item.is_dir():
                            continue
                        path.parent.mkdir(parents=True, exist_ok=True)
                        with package.open(item) as src, path.open("xb") as dst:
                            shutil.copyfileobj(src, dst)
                addon = xml((directory / "addon.xml").read_bytes())
                if addon.get("id") != key or addon.get("version") != v:
                    raise ValueError(f"Package identity mismatch for {key}")
                for dep in addon.findall("./requires/import"):
                    if dep.get("optional") != "true":
                        prepare(dep.get("addon", ""), dep.get("version", ""))
                visiting.remove(key)
                kind = "video" if video_addon(addon) else "module"
                dest = self.packages / (
                    key + "-" + hashlib.sha256(archive).hexdigest()[:16]
                )
                pending[key] = (key, addon.get("name", key), v, kind, str(dest), 0)

            prepare(ident)
            if ident not in installed and (
                ident not in pending or pending[ident][3] != "video"
            ):
                raise ValueError("Choose a video add-on")
            for key, row in pending.items():
                dest = Path(row[4])
                if not dest.exists():
                    (Path(stage) / key).rename(dest)
                db.execute(
                    "INSERT INTO installed VALUES(?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET version=excluded.version,path=excluded.path",
                    row,
                )

    def manage(self, action, value):
        if action == "state":
            return self.state()
        with self.lock:
            message = ""
            with self.db() as db:
                if action == "add":
                    i, n, v, feeds = repository_manifest(value)
                    if db.execute("SELECT 1 FROM repos WHERE id=?", (i,)).fetchone():
                        raise ValueError("Repository already registered")
                    db.execute(
                        "INSERT INTO repos VALUES(?,?,?,?,1)",
                        (i, n, v, json.dumps(feeds)),
                    )
                    message = "Repository added. Refresh its catalogue to see available add-ons."
                elif action in ("enable", "disable"):
                    if not db.execute(
                        "UPDATE repos SET enabled=? WHERE id=?",
                        (int(action == "enable"), value),
                    ).rowcount:
                        raise ValueError("Unknown repository")
                elif action == "remove":
                    if value == LIBRARIES:
                        raise ValueError("Use Disable for the built-in dependency feed")
                    if not db.execute(
                        "DELETE FROM repos WHERE id=?", (value,)
                    ).rowcount:
                        raise ValueError("Unknown repository")
                    db.execute("DELETE FROM catalogue WHERE repo=?", (value,))
                    if db.execute(
                        "SELECT 1 FROM sqlite_master WHERE name='feed_items'"
                    ).fetchone():
                        db.execute("DELETE FROM feed_items WHERE repo=?", (value,))
                elif action == "refresh":
                    failures = []
                    for i, feeds in db.execute(
                        "SELECT id,feeds FROM repos WHERE enabled=1"
                    ).fetchall():
                        failures.extend(self.refresh(i, json.loads(feeds)))
                    message = (
                        "Catalogue refreshed."
                        if not failures
                        else "Some feeds could not be refreshed: "
                        + ", ".join(sorted(set(failures)))
                    )
                elif action == "install":
                    self.install(value)
                    message = (
                        "Installed. Select Show to clients to publish this add-on."
                    )
                elif action in ("show", "hide"):
                    if not db.execute(
                        "UPDATE installed SET visible=? WHERE id=? AND kind='video'",
                        (int(action == "show"), value),
                    ).rowcount:
                        raise ValueError("Install the video add-on first")
                else:
                    raise ValueError("Unknown repository action")
            return self.state(message)
