from collections import OrderedDict
import hashlib
import re
import secrets
import threading
from urllib.parse import urlsplit


class Menus:
    def __init__(self, rpc, allowed):
        self.rpc = rpc
        self.allowed = allowed
        self.health = None
        self.nodes = OrderedDict()
        self.folders = OrderedDict()
        self.answers = {}
        self.lock = threading.Lock()
        self.browsing = threading.Lock()

    def lookup(self, key, folder):
        with self.lock:
            path, is_folder, owner = self.nodes[key]
            if is_folder != folder or owner not in self.allowed():
                raise KeyError(key)
            self.nodes.move_to_end(key)
            return path

    def listing(self, key):
        if key.startswith("cached-"):
            return self.snapshot(key[7:])
        if not self.browsing.acquire(blocking=False):
            raise RuntimeError("Another plug-in directory is loading")
        try:
            return self._listing(key)
        finally:
            self.browsing.release()

    def snapshot(self, key):
        allowed = self.allowed()
        with self.lock:
            if key != "root" and (key not in self.nodes or self.nodes[key][2] not in allowed):
                raise KeyError(key)
            rows = self.folders[key]
            self.folders.move_to_end(key)
            result = []
            for row in rows:
                node = self.nodes.get(row["id"])
                if not node or node[2] not in allowed:
                    continue
                path, folder, owner = node
                if self.health and not folder:
                    if path.startswith(("http://", "https://")):
                        self.health.watch(row["id"], owner, path)
                    if self.health.hidden(row["id"]):
                        continue
                result.append(row)
            return result

    def _listing(self, key):
        allowed = self.allowed()
        prompt = None
        reply = None
        session = ""
        if key == "root":
            result = self.rpc(
                "Addons.GetAddons",
                {
                    "type": "xbmc.python.pluginsource",
                    "content": "video",
                    "enabled": True,
                    "properties": ["name"],
                },
            )
            rows = [
                (a["name"], "plugin://" + a["addonid"] + "/", True)
                for a in result.get("addons", [])
                if a["addonid"] in allowed
            ]
        else:
            parent = self.lookup(key, True)
            if urlsplit(parent).netloc not in allowed:
                raise KeyError(key)
            with self.lock:
                session, reply = self.answers.get(key, ("", None))
            params = {"directory": parent, "media": "files"}
            if reply:
                params["reply"] = reply
            result = self.rpc("Files.GetDirectory", params)
            prompt = result.get("prompt")
            if not result.get("age_confirmed"):
                reply = None
            rows = [
                (f["label"], f["file"], f["filetype"] == "directory")
                for f in result.get("files", [])
            ]
            if prompt:
                rows = []
                message = str(prompt["message"]).replace("[CR]", " ").strip()
                for choice in ("no", "yes"):
                    label = f'{prompt[choice]} — {message}'
                    rows.append((label, parent, True))
        self.remember(key, parent if key != "root" else "", rows, prompt, session, reply)
        return self.snapshot(key)

    def node(self, path, folder, owner):
        """Register one add-on path and return the key clients use for it."""
        ident = hashlib.sha256(f"{owner}:{folder}:{path}".encode()).hexdigest()
        with self.lock:
            self.nodes[ident] = (path, folder, owner)
            self.nodes.move_to_end(ident)
        return ident

    def remember(self, key, parent, rows, prompt=None, session="", reply=None):
        allowed = self.allowed()
        entries = {}
        with self.lock:
            for index, (label, path, folder) in enumerate(rows):
                url = urlsplit(path)
                if not (
                    (url.scheme == "plugin" and url.netloc in allowed)
                    or (not folder and url.scheme in ("http", "https") and url.hostname)
                ):
                    continue
                owner = (
                    url.netloc if url.scheme == "plugin" else urlsplit(parent).netloc
                )
                ident = hashlib.sha256(f"{owner}:{folder}:{path}".encode()).hexdigest()
                if prompt:
                    ident = secrets.token_hex(32)
                    self.answers[ident] = (ident, {"signature": prompt["signature"],
                                                  "yes": index == 1})
                elif reply:
                    ident = hashlib.sha256(f"{session}:{ident}".encode()).hexdigest()
                    self.answers[ident] = (session, reply)
                self.nodes[ident] = (path, folder, owner)
                self.nodes.move_to_end(ident)
                name = re.sub(r"\[/?(?:COLOR(?: [^\]]+)?|B|I)\]", "", label, flags=re.I)
                name = name.strip().strip("¤").strip()
                entries[ident] = {"id": ident, "name": name[:240], "folder": folder}
                if len(entries) >= 2000:
                    break
            while len(self.nodes) > 16000:
                evicted, _ = self.nodes.popitem(last=False)
                self.answers.pop(evicted, None)
            self.folders[key] = list(entries.values())
            self.folders.move_to_end(key)
            if len(self.folders) > 32:
                self.folders.popitem(last=False)
        return list(entries.values())

    def reply_for(self, key):
        with self.lock:
            return self.answers.get(key, ("", None))[1]
