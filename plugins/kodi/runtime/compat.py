"""Subset of Kodi's Python plug-in interfaces implemented by Volt."""

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import sys
import threading
import time
import types
import xml.etree.ElementTree as ET


class Host:
    def __init__(self, root, ident, packages, output, playback=False):
        self.playback = playback
        self.root, self.ident, self.packages, self.output = (
            Path(root),
            ident,
            packages,
            output,
        )
        self.files = []
        self.resolved = None
        self.ended = False
        self.errors = []
        self.prompt = None
        self.reply = None
        self.choice = None
        self.confirmed_age = ""
        for folder in ("userdata", "temp", "logs"):
            (self.root / folder).mkdir(parents=True, exist_ok=True)
        self.db = sqlite3.connect(
            self.root / "properties.sqlite", timeout=8, check_same_thread=False
        )
        self.db.execute(
            "CREATE TABLE IF NOT EXISTS kv(scope TEXT,k TEXT,v TEXT,PRIMARY KEY(scope,k))"
        )

    def get(self, scope, key, default=""):
        if scope == "plugin.video.cumination" and key == "cuminationage":
            return self.confirmed_age or default
        row = self.db.execute(
            "SELECT v FROM kv WHERE scope=? AND k=?", (scope, key)
        ).fetchone()
        return row[0] if row else default

    def set(self, scope, key, value):
        if scope == "plugin.video.cumination" and key == "cuminationage":
            # Confirmation belongs to this browse session, never the shared server profile.
            self.confirmed_age = str(value)
            return
        with self.db:
            self.db.execute(
                "INSERT OR REPLACE INTO kv VALUES(?,?,?)", (scope, key, str(value))
            )

    def translate(self, path):
        path = str(path)
        for prefix in ("special://home/addons/", "special://xbmc/addons/"):
            if path.startswith(prefix):
                key, _, tail = path[len(prefix) :].partition("/")
                return str(
                    Path(self.packages.get(key, self.root / "packages" / key)) / tail
                )
        for prefix, folder in (
            ("special://profile/", "userdata"),
            ("special://masterprofile/", "userdata"),
            ("special://temp/", "temp"),
            ("special://logpath/", "logs"),
            ("special://home/", ""),
        ):
            if path == prefix.rstrip("/"):
                return str(self.root / folder)
            if path.startswith(prefix):
                return str(self.root / folder / path[len(prefix) :])
        return path

    def resolve(self, path):
        self.resolved = path
        if self.playback and self.output and isinstance(path, str) and path:
            # A player callback can arrive while the add-on is still waiting for
            # playback events. Publish a complete result before the invocation ends.
            ready = self.output.with_suffix(".ready")
            pending = self.output.with_suffix(".pending")
            pending.write_text(json.dumps({"url": path}), encoding="utf8")
            pending.replace(ready)

    def finish(self):
        if self.output:
            self.output.write_text(
                json.dumps(
                    {
                        "files": self.files,
                        "url": self.resolved,
                        "ended": self.ended,
                        "error": self.errors[-1] if self.errors else "",
                        "prompt": self.prompt,
                        "age_confirmed": self.confirmed_age == "true",
                    }
                ),
                encoding="utf8",
            )


def install(host):
    def module(name, **values):
        mod = types.ModuleType(name)
        mod.__dict__.update(values)
        sys.modules[name] = mod
        return mod

    def ignored(*args, **kwargs):
        return None

    class Addon:
        def __init__(self, id=None):
            self.id = id or host.ident
            if self.id in {"xbmc.addon", "xbmc.python"}:
                version = "21.0.0" if self.id == "xbmc.addon" else "3.0.1"
                self.path = host.root
                self.meta = ET.Element("addon", id=self.id, name=self.id, version=version)
                self.defaults = {}
                self.strings = {}
                return
            if self.id not in host.packages:
                raise RuntimeError("Add-on is not installed: " + self.id)
            self.path = Path(host.packages[self.id])
            self.meta = ET.parse(self.path / "addon.xml").getroot()
            self.defaults = {}
            settings = self.path / "resources/settings.xml"
            if settings.exists():
                for s in ET.parse(settings).iter("setting"):
                    self.defaults[s.get("id")] = s.get(
                        "default", s.findtext("default", "")
                    )
            self.strings = {}

        def getAddonInfo(self, id):
            key = id
            profile = host.root / "userdata" / "addon_data" / self.id
            profile.mkdir(parents=True, exist_ok=True)
            meta = self.meta.find("extension[@point='xbmc.addon.metadata']")
            return {
                "path": str(self.path),
                "profile": str(profile),
                "icon": str(self.path / "icon.png"),
                "fanart": str(self.path / "fanart.jpg"),
                "author": self.meta.get("provider-name", ""),
                "description": meta.findtext("description", "")
                if meta is not None
                else "",
            }.get(key.lower(), self.meta.get(key, ""))

        def getSetting(self, id):
            return host.get(self.id, id, self.defaults.get(id, ""))

        getSettingString = getSetting

        def getSettingBool(self, id):
            return self.getSetting(id).lower() == "true"

        def getSettingInt(self, id):
            return int(self.getSetting(id) or 0)

        def getSettingNumber(self, id):
            return float(self.getSetting(id) or 0)

        def setSetting(self, id, value):
            host.set(
                self.id, id, str(value).lower() if isinstance(value, bool) else value
            )

        setSettingString = setSettingBool = setSettingInt = setSettingNumber = (
            setSetting
        )

        def getSettings(self):
            return self

        getString = getSetting
        getBool = getSettingBool
        getInt = getSettingInt

        def getLocalizedString(self, id):
            if not self.strings:
                files = list(
                    (self.path / "resources/language").glob("*en_gb/strings.po")
                ) or list((self.path / "resources/language").glob("English/strings.po"))
                if files:
                    s = files[0].read_text(encoding="utf-8-sig")
                    self.strings = dict(
                        re.findall(r'msgctxt "#(\d+)"\s+msgid "([^"\n]*)"', s)
                    )
            return self.strings.get(str(id), "")

        def openSettings(self):
            raise RuntimeError("This action requires an add-on settings dialog")

    class StreamDetails:
        def __init__(self, *args, **properties):
            self.values = args
            self.properties = properties

    class VideoInfo:
        def __init__(self, item):
            self.item = item

        def setMediaType(self, value):
            self.item.media_type = value

        def __getattr__(self, name):
            if name.startswith(("set", "add")):
                return ignored
            raise AttributeError(name)

    class ListItem:
        def __init__(self, label="", label2="", path="", **kwargs):
            self.label, self.path, self.props = label, path, {}
            self.media_type = ""

        def getLabel(self):
            return self.label

        def setLabel(self, label):
            self.label = label

        def getPath(self):
            return self.path

        def setPath(self, path):
            self.path = path

        def getVideoInfoTag(self):
            return VideoInfo(self)

        def getProperty(self, key):
            return self.props.get(key.lower(), "")

        def setProperty(self, key, value):
            self.props[key.lower()] = value

        def setInfo(self, type, infoLabels):
            if isinstance(infoLabels, dict):
                self.media_type = infoLabels.get("mediatype", self.media_type)

        setArt = addContextMenuItems = setContentLookup = setMimeType = (
            addStreamInfo
        ) = setCast = setUniqueIDs = setRatings = setSubtitles = ignored

    class Window:
        def __init__(self, windowId=10000, *args, **kwargs):
            self.scope = "window-" + str(windowId)

        def getProperty(self, key):
            return host.get(self.scope, key)

        def setProperty(self, key, value):
            host.set(self.scope, key, value)

        def clearProperty(self, key):
            host.set(self.scope, key, "")

        def getControl(self, controlId):
            if self.scope == "window-10147":
                return types.SimpleNamespace(setLabel=ignored, setText=ignored)
            raise RuntimeError("Unsupported window control")

    class Progress:
        create = update = close = ignored

        def iscanceled(self):
            return False

    class Dialog:
        def yesno(self, heading, message, nolabel="", yeslabel="", autoclose=0,
                  defaultbutton=None):
            fields = [str(heading), str(message), nolabel or "No", yeslabel or "Yes"]
            signature = hashlib.sha256(json.dumps([host.ident, *fields]).encode()).hexdigest()
            if host.reply and host.reply["signature"] == signature:
                answer = host.reply["yes"]
                host.reply = None
                if not answer:
                    host.ended = True
                return answer
            if host.playback or host.output is None or sys.argv[2:3] != [""]:
                raise RuntimeError("Open the add-on menu to answer its confirmation")
            host.prompt = dict(signature=signature, heading=fields[0], message=fields[1],
                               no=fields[2], yes=fields[3])
            raise SystemExit(0)

        def select(self, heading, items, autoclose=0, preselect=-1, useDetails=False):
            if host.playback and heading.strip().casefold() in {
                "choose player", "select player", "choose source", "select source",
                "choose provider", "select provider", "choose stream", "select stream",
                "choose server", "select server"
            }:
                if not items:
                    return -1
                first = preselect if 0 <= preselect < len(items) else 0
                if host.choice is None:
                    return first
                index = host.choice
                host.choice = None
                host.output.with_suffix(".choices").write_text(str(len(items)), encoding="ascii")
                return (first + index) % len(items)
            raise RuntimeError("This menu requires an interactive selection")

        def notification(self, heading, message="", *args, **kwargs):
            host.errors.append(str(message)[:180])

        def __getattr__(self, name):
            def unsupported(*args, **kwargs):
                raise RuntimeError(
                    "Interactive dialog requires a client prompt: " + name
                )

            return unsupported

    class Monitor:
        def abortRequested(self):
            return False

        def waitForAbort(self, timeout=-1):
            # The server ends the service process on shutdown. Kodi services
            # call this without a deadline to keep their worker threads alive.
            return threading.Event().wait(None if timeout < 0 else timeout)

    class PlayList(list):
        def __init__(self, playlist):
            super().__init__()

        def add(self, url, listitem=None, index=-1):
            if index < 0:
                self.append(url)
            else:
                self.insert(index, url)

        def size(self):
            return len(self)

    class Player:
        def play(self, item=None, listitem=None, windowed=False, startpos=-1):
            if isinstance(item, PlayList):
                index = max(startpos, 0)
                item = item[index] if index < len(item) else None
            if isinstance(item, ListItem):
                item = item.path
            host.resolve(item or getattr(listitem, "path", ""))

        def isPlaying(self):
            return False

        isPlayingVideo = isPlaying

    class File:
        def __init__(self, filepath, mode="r"):
            self.file = open(host.translate(filepath), mode.replace("b", "") + "b")

        def read(self, numBytes=0):
            return self.file.read(numBytes or -1).decode()

        def readBytes(self, numBytes=0):
            return self.file.read(numBytes or -1)

        def write(self, buffer):
            self.file.write(buffer.encode() if isinstance(buffer, str) else buffer)
            return True

        def size(self):
            return os.fstat(self.file.fileno()).st_size

        def close(self):
            self.file.close()

        def __enter__(self):
            return self

        def __exit__(self, *args):
            self.close()

    def directory(handle, url, listitem, isFolder=False, totalItems=0):
        if len(host.files) < 2000:
            host.files.append(
                dict(
                    label=listitem.label,
                    file=url,
                    filetype="directory" if isFolder else "file",
                    mediatype=listitem.media_type,
                    is_live=str(listitem.getProperty("IsLive")).casefold() == "true",
                )
            )
        return True

    def end(handle, succeeded=True, **kwargs):
        host.ended = bool(succeeded)

    def resolved(handle, succeeded, listitem):
        if succeeded:
            host.resolve(listitem.path)

    def visibility(condition):
        check = re.fullmatch(r"System.HasAddon\(([^)]+)\)", condition, re.I)
        if check:
            return check[1] in host.packages
        return condition.lower() in (
            "system.platform.windows" if os.name == "nt" else "system.platform.linux",
            "system.internetstate",
        )

    def built(command, *args, **kwargs):
        if command.strip().casefold() in {
            "activatewindow(busydialog)", "activatewindow(busydialognocancel)",
            "activatewindow(10147)"
        }:
            # Volt clients already display loading state while this call runs.
            return
        if re.match(r"PlayMedia\(plugin://", command, re.I):
            host.resolve(command[10:-1])
        elif not command.lower().startswith(
            ("container.", "dialog.close", "notification(", "setfocus(")
        ):
            raise RuntimeError("Unsupported plug-in action")

    def listdir(path):
        entries = list(Path(host.translate(path)).iterdir())
        return (
            [p.name for p in entries if p.is_dir()],
            [p.name for p in entries if p.is_file()],
        )

    def mkdir(path):
        Path(host.translate(path)).mkdir(parents=True, exist_ok=True)
        return True

    def info(key):
        return {
            "System.BuildVersion": "21.0",
            "System.Language": "English",
            "Container.FolderPath": sys.argv[0],
        }.get(key, "")

    module("xbmcaddon", Addon=Addon)
    module(
        "xbmcplugin",
        addDirectoryItem=directory,
        addDirectoryItems=lambda handle, items, totalItems=0: all(
            directory(handle, *row) for row in items
        ),
        endOfDirectory=end,
        setResolvedUrl=resolved,
        setContent=ignored,
        setPluginCategory=ignored,
        addSortMethod=ignored,
        setProperty=ignored,
        setPluginFanart=ignored,
        SORT_METHOD_NONE=0,
        SORT_METHOD_LABEL=1,
        SORT_METHOD_UNSORTED=40,
    )
    module(
        "xbmcgui",
        ListItem=ListItem,
        Window=Window,
        Dialog=Dialog,
        DialogProgress=Progress,
        DialogProgressBG=Progress,
        WindowDialog=Window,
        WindowXML=Window,
        WindowXMLDialog=Window,
        ControlButton=object,
        ControlImage=object,
        getCurrentWindowId=lambda: 10000,
        getCurrentWindowDialogId=lambda: 0,
        NOTIFICATION_ERROR="error",
        NOTIFICATION_INFO="info",
        NOTIFICATION_WARNING="warning",
        INPUT_ALPHANUM=0,
    )
    module(
        "xbmcvfs",
        translatePath=host.translate,
        File=File,
        Stat=lambda p: os.stat(host.translate(p)),
        exists=lambda p: os.path.exists(host.translate(p)),
        mkdir=mkdir,
        mkdirs=mkdir,
        listdir=listdir,
        makeLegalFilename=str,
        delete=lambda p: Path(host.translate(p)).unlink(missing_ok=True),
        rmdir=lambda p: Path(host.translate(p)).rmdir(),
        copy=lambda a, b: shutil.copy(host.translate(a), host.translate(b)),
    )
    module(
        "xbmc",
        Actor=StreamDetails,
        VideoStreamDetail=StreamDetails,
        AudioStreamDetail=StreamDetails,
        SubtitleStreamDetail=StreamDetails,
        Monitor=Monitor,
        Player=Player,
        Keyboard=Dialog,
        PlayList=PlayList,
        LOGDEBUG=0,
        LOGINFO=1,
        LOGWARNING=2,
        LOGERROR=3,
        PLAYLIST_VIDEO=1,
        ENGLISH_NAME=0,
        ISO_639_1=1,
        log=ignored,
        getInfoLabel=info,
        getSupportedMedia=lambda media: {
            "video": ".m3u8|.ts|.m2ts|.mp4|.m4v|.mov|.mkv|.webm|.flv",
            "music": ".mp3|.aac|.m4a",
        }.get(media, ""),
        getCondVisibility=visibility,
        getLocalizedString=lambda n: "",
        getLanguage=lambda *a, **kw: "English",
        getSkinDir=lambda: "skin.estuary",
        translatePath=host.translate,
        sleep=lambda ms: time.sleep(ms / 1000),
        executebuiltin=built,
        addon=Addon,
        executeJSONRPC=lambda req: json.dumps(
            {
                "jsonrpc": "2.0",
                "id": json.loads(req).get("id"),
                "error": {"code": -32601, "message": "Unsupported method"},
            }
        ),
    )
