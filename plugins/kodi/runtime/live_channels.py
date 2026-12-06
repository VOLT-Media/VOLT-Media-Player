"""Flat, server-owned index of live channels offered by visible video add-ons."""

from collections import deque
import hashlib
import re
import threading
import time
from urllib.parse import urlsplit


LIVE = re.compile(r"\b(live tv|live television|live channels?|tv channels?|live sports?|live events?|full live sites?|full sites? live|iptv)\b|^live$", re.I)
SKIP = re.compile(r"\b(vod|movies?|films?|episodes?|tv shows?|series|replays?|catch[ -]?up|trailers?|on[ -]?demand|highlights?|recordings?|archives?|radio|podcasts?|settings|search|login|log in|logout|sign in|sign out|install|refresh|clear cache)\b", re.I)
SOURCE = re.compile(r"(?:source|provider|server|link|stream|player)(?:\s*[-:#]?\s*\d+|\s+[A-Z])?|backup|primary", re.I)
EVENTS = re.compile(r"\b(schedule|live events?|upcoming events?)\b", re.I)
# A linear feed may have three separately formatted fields: its 24/7 badge,
# a channel group, and the station name. Match the entire provider format so a
# number, region, or word in a normal station name is never stripped.
GROUPED_FEED = re.compile(
    r"\s*\[COLOR [^\]]+\]24/7\[/COLOR\]\s+"
    r"\[COLOR [^\]]+\][^\[\]]+\bCHANNELS\[/COLOR\]\s+"
    r"\[COLOR [^\]]+\]([^\[\]]+)\[/COLOR\]\s*",
    re.I,
)


def label(value):
    return " ".join(re.sub(r"\[/?(?:COLOR(?: [^\]]+)?|B|I)\]", "", str(value), flags=re.I).strip(" ¤").split())[:240]


class LiveChannels:
    def __init__(self, menus):
        self.menus = menus
        self.lock = threading.Lock()
        self.channels = {}
        self.owners = None
        self.expires = 0
        self.loading = False

    def listing(self):
        owners = frozenset(self.menus.allowed())
        with self.lock:
            if not self.loading and (owners != self.owners or time.monotonic() >= self.expires):
                self.loading = True
                threading.Thread(target=self._scan, args=(owners,), daemon=True).start()
            return sorted(
                ({"id": key, "name": name, "folder": False}
                 for key, (name, paths) in self.channels.items()
                 if any(self.visible(owner, path, owners) for owner, path in paths)),
                key=lambda row: row["name"].casefold(),
            )

    @staticmethod
    def visible(owner, path, allowed):
        return owner in allowed and (not path.startswith("plugin://") or urlsplit(path).netloc in allowed)

    def candidates(self, key):
        allowed = self.menus.allowed()
        with self.lock:
            entry = self.channels.get(key)
            if entry is None:
                return None
            return [(owner, path) for owner, path in entry[1] if self.visible(owner, path, allowed)]

    def _scan(self, owners):
        found = {}
        completed = False
        try:
            # Breadth-first traversal gives each published provider a turn.
            queue = deque((owner, "plugin://" + owner + "/", False, "", 0) for owner in sorted(owners))
            events = deque()
            seen = set()
            while (queue or events) and len(seen) < 256 and len(found) < 2000:
                # A single sports calendar can contain hundreds of event folders.
                # Visit linear channel directories before consuming that scan budget.
                scanning_events = not queue
                owner, path, live, parent, depth = (events if scanning_events else queue).popleft()
                if (owner, path) in seen or owner not in self.menus.allowed():
                    continue
                seen.add((owner, path))
                try:
                    result = self.menus.rpc("Files.GetDirectory", {"directory": path, "media": "files"})
                    if result.get("prompt"):
                        continue
                    for row in result.get("files", [])[:2000]:
                        name, target = label(row["label"]), row["file"]
                        url = urlsplit(target)
                        if not name or not self.visible(owner, target, owners):
                            continue
                        kind = str(row.get("mediatype", "")).casefold()
                        if kind in {"movie", "episode", "tvshow", "season", "musicvideo", "song"}:
                            continue
                        marked = bool(LIVE.search(name))
                        if row["filetype"] == "directory":
                            gateway = name.casefold() in {"tv", "television", "channels", "categories", "sports", "browse"}
                            if (depth < 6 and len(queue) + len(events) < 2048 and url.scheme == "plugin"
                                    and url.netloc == owner and not SKIP.search(name)
                                    and (live or marked or gateway)):
                                pending = events if scanning_events or EVENTS.search(name) else queue
                                pending.append((owner, target, live or marked or name.casefold() == "channels", name, depth + 1))
                            continue
                        if not (live or kind == "channel" or row.get("is_live") is True):
                            continue
                        if url.scheme not in {"http", "https", "plugin"} or not url.hostname:
                            continue
                        fields = GROUPED_FEED.fullmatch(str(row["label"]))
                        if fields:
                            name = label(fields.group(1))
                        if SOURCE.fullmatch(name):
                            if not parent or LIVE.search(parent) or parent.casefold() == "channels":
                                continue
                            name = parent
                        # Providers sometimes prefix a channel with a decorative asterisk.
                        # Keep digits, feed qualifiers and punctuation within the name.
                        name = name.lstrip("* ")
                        if not name or name.casefold().rstrip(".! ") in {"no results", "no results found"}:
                            continue
                        key = hashlib.sha256(("live-channel:" + name.casefold()).encode()).hexdigest()
                        paths = found.setdefault(key, (name, []))[1]
                        if (owner, target) not in paths:
                            paths.append((owner, target))
                        if len(found) == 2000:
                            break
                except (KeyError, ValueError, RuntimeError, OSError):
                    continue
                with self.lock:
                    self.channels.update({key: (name, tuple(paths)) for key, (name, paths) in found.items()})
            completed = True
        finally:
            with self.lock:
                if completed:
                    self.channels = found
                self.owners = owners
                self.expires = time.monotonic() + (300 if found else 30)
                self.loading = False
