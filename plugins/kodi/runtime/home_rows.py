"""Home screen rows: the top menu of each published add-on, loaded in the background.

People see an add-on's first page as a row on the Volt home screen, so they can
open a section or play an item without browsing through the add-on first.
"""

import threading
import time

ROW_LIMIT = 40


class HomeRows:
    def __init__(self, menus, addons, ttl=600):
        self.menus = menus
        self.addons = addons
        self.ttl = ttl
        self.lock = threading.Lock()
        self.rows = {}
        self.key = None
        self.expires = 0
        self.loading = False

    def listing(self):
        """Return cached rows at once and refresh them when they are stale."""
        addons = tuple(self.addons())
        with self.lock:
            if not self.loading and (addons != self.key or time.monotonic() >= self.expires):
                self.loading = True
                threading.Thread(target=self._scan, args=(addons,), daemon=True).start()
            rows = []
            for ident, name in addons:
                rows.extend(self.rows.get(ident, ()))
            return rows

    def _scan(self, addons):
        found = {}
        try:
            for ident, name in addons:
                if ident not in self.menus.allowed():
                    continue
                root = "plugin://" + ident + "/"
                group = self.menus.node(root, True, ident)
                try:
                    result = self.menus.rpc("Files.GetDirectory", {"directory": root, "media": "files"})
                except (KeyError, ValueError, RuntimeError, OSError):
                    continue
                # Add-ons that ask a question first are opened from their own page.
                if result.get("prompt"):
                    entries = []
                else:
                    rows = [
                        (f["label"], f["file"], f["filetype"] == "directory")
                        for f in result.get("files", [])[: ROW_LIMIT * 2]
                    ]
                    entries = self.menus.remember(group, root, rows)[:ROW_LIMIT]
                found[ident] = tuple(
                    dict(entry, group=name, groupId=group) for entry in entries
                ) or ({"id": group, "name": name, "folder": True, "group": name, "groupId": group},)
                with self.lock:
                    self.rows[ident] = found[ident]
        finally:
            with self.lock:
                self.rows = found
                self.key = addons
                self.expires = time.monotonic() + (self.ttl if found else 30)
                self.loading = False
