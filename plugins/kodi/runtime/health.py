"""Short, bounded availability checks for media URLs encountered in Volt menus."""

from collections import OrderedDict
from dataclasses import dataclass
from http.client import HTTPConnection, HTTPException
from ipaddress import ip_address
import socket
import sqlite3
import ssl
import threading
import time
from urllib.parse import parse_qsl, urljoin, urlsplit


def media_request(resolved):
    url, _, options = resolved.partition("|")
    target = urlsplit(url)
    if (target.scheme not in ("http", "https") or not target.hostname
            or any(ord(c) < 32 for c in url)):
        raise ValueError("Expected an HTTP media URL")
    headers = {}
    for key, value in parse_qsl(options):
        if key.lower() in {"user-agent", "referer", "origin", "cookie", "authorization"}:
            if any(ord(c) < 32 or ord(c) == 127 for c in value + key):
                raise ValueError("Invalid HTTP header")
            headers[key] = value
    return url, headers


def probe_stream(resolved):
    url, headers = media_request(resolved)
    for _ in range(4):
        target = urlsplit(url)
        if target.scheme not in ("http", "https") or not target.hostname or target.username is not None:
            return None
        port = target.port or (443 if target.scheme == "https" else 80)
        addresses = socket.getaddrinfo(target.hostname, port, type=socket.SOCK_STREAM)
        if not addresses or any(not ip_address(a[4][0]).is_global or
                                ip_address(a[4][0]).is_multicast for a in addresses):
            return None
        # Connect to the validated address while retaining the hostname for HTTP and TLS.
        family, kind, proto, _, address = addresses[0]
        connection = HTTPConnection(target.hostname, port, timeout=5)
        try:
            connection.sock = socket.socket(family, kind, proto)
            connection.sock.settimeout(5)
            connection.sock.connect(address)
            if target.scheme == "https":
                connection.sock = ssl.create_default_context().wrap_socket(
                    connection.sock, server_hostname=target.hostname)
            request_path = (target.path or "/") + ("?" + target.query if target.query else "")
            connection.request("GET", request_path, headers=headers)
            with connection.getresponse() as response:
                if response.status not in (301, 302, 303, 307, 308):
                    return response.status
                location = response.getheader("Location")
                if not location:
                    return None
                url = urljoin(url, location)
                next_target = urlsplit(url)
                if target.scheme == "https" and next_target.scheme != "https":
                    return None
                if (next_target.scheme, next_target.netloc) != (target.scheme, target.netloc):
                    headers = {k: v for k, v in headers.items() if k.lower() == "user-agent"}
        finally:
            connection.close()
    return None


@dataclass
class Entry:
    owner: str
    url: str
    due: float
    expires: float
    hidden: bool = False


class StreamHealth:
    def __init__(self, allowed):
        self.allowed = allowed
        self.entries = OrderedDict()
        self.lock = threading.Lock()
        self.stop = threading.Event()
        self.thread = threading.Thread(target=self.run, daemon=True)

    def watch(self, key, owner, url, dynamic=False):
        now = time.monotonic()
        with self.lock:
            entry = self.entries.get(key)
            if entry is None or entry.url != url or entry.expires <= now:
                self.entries[key] = Entry(owner, url, 0 if dynamic else now,
                                          now + (600 if dynamic else 1800))
            elif not dynamic:
                entry.expires = now + 1800
            self.entries.move_to_end(key)
            if len(self.entries) > 4096:
                self.entries.popitem(last=False)

    def hidden(self, key):
        with self.lock:
            entry = self.entries.get(key)
            return bool(entry and entry.hidden and entry.expires > time.monotonic())

    def check_next(self):
        now = time.monotonic()
        with self.lock:
            for key in list(self.entries):
                if self.entries[key].expires <= now:
                    del self.entries[key]
            item = min(self.entries.items(), key=lambda pair: pair[1].due, default=None)
            if not item or item[1].due > now:
                return
            key, entry = item
            entry.due = now + 300
        if entry.owner not in self.allowed():
            with self.lock:
                if self.entries.get(key) is entry:
                    del self.entries[key]
            return
        try:
            status = probe_stream(entry.url)
        except (OSError, ValueError, HTTPException):
            status = None
        with self.lock:
            if self.entries.get(key) is entry:
                entry.hidden = status in (404, 410, 500, 502, 503, 504)
                entry.due = time.monotonic() + (60 if entry.hidden else 300)

    def run(self):
        while not self.stop.wait(1):
            try:
                self.check_next()
            except sqlite3.Error:
                # Publication state may be locked briefly during repository changes.
                continue
