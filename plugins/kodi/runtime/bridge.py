"""Private HTTP transport between Volt and its native plug-in worker."""

import json
from collections import deque
from ipaddress import ip_address
import socket
import subprocess
import threading
import time
import xml.etree.ElementTree as ET
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

from health import StreamHealth, media_request
from live_channels import LiveChannels


def provider_attempts(candidates):
    """Give each add-on a turn before trying a second path from the same one."""
    by_owner = {}
    for owner, path in candidates:
        by_owner.setdefault(owner, deque()).append((owner, path, 0))
    groups = deque(by_owner.values())
    attempts = deque()
    while groups:
        group = groups.popleft()
        attempts.append(group.popleft())
        if group:
            groups.append(group)
    return attempts


def require_public_media_host(url):
    """Add-on media comes from internet providers; never let one aim the server's
    FFmpeg at this machine or the home network."""
    target = urlsplit(url)
    port = target.port or (443 if target.scheme == "https" else 80)
    addresses = socket.getaddrinfo(target.hostname, port, type=socket.SOCK_STREAM)
    if not addresses or any(
        not ip_address(a[4][0].split("%", 1)[0]).is_global
        or ip_address(a[4][0].split("%", 1)[0]).is_multicast
        for a in addresses
    ):
        raise ValueError("Media URL must point to a public internet address")


def remux_command(ffmpeg, resolved):
    url, headers = media_request(resolved)
    args = [
        ffmpeg,
        "-nostdin",
        "-loglevel",
        "error",
        "-rw_timeout",
        "10000000",
        "-protocol_whitelist",
        "http,https,tcp,tls,crypto",
        "-format_whitelist",
        "hls,mpegts,mov,matroska,webm,flv,aac,mp3",
    ]
    if headers:
        args.extend(["-headers", "".join(f"{key}: {value}\r\n" for key, value in headers.items())])
    return args + [
        "-re",
        "-i",
        url,
        "-map",
        "0:v:0",
        "-map",
        "0:a:0?",
        "-c",
        "copy",
        "-f",
        "mpegts",
        "pipe:1",
    ]


class Tuner(ThreadingHTTPServer):
    def __init__(self, port, token, resolve, ffmpeg, menus):
        super().__init__(("127.0.0.1", port), Handler)
        self.prefix = "/" + token + "/"
        self.base = f"http://127.0.0.1:{self.server_port}{self.prefix}"
        self.resolve = resolve
        self.ffmpeg = ffmpeg
        self.slot = threading.Lock()
        self.stopping = threading.Event()
        self.worker_lock = threading.Lock()
        self.worker = None
        self.menus = menus
        self.live = LiveChannels(menus)
        self.resolve_choice = None
        self.repositories = None
        self.home = None
        self.health = StreamHealth(menus.allowed)
        self.menus.health = self.health
        self.health.thread.start()

    def server_close(self):
        self.health.stop.set()
        super().server_close()

    def close_workers(self):
        with self.worker_lock:
            self.stopping.set()
            if self.worker:
                self.worker.kill()


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        server = self.server
        if self.path != server.prefix + "manage" or not server.repositories:
            self.send_error(404)
            return
        try:
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 < size <= 1500000:
                raise ValueError("Invalid request size")
            self.connection.settimeout(15)
            request = json.loads(self.rfile.read(size))
            action, value = request["action"], request["value"]
            if not isinstance(action, str) or not isinstance(value, str):
                raise ValueError("Invalid repository request")
            result = server.repositories.manage(action, value)
            status = 200
        except (KeyError, TypeError, ValueError, ET.ParseError) as exc:
            result, status = {"error": str(exc)[:200]}, 400
        except (RuntimeError, OSError):
            result, status = (
                {"error": "Volt could not apply the request. Reload the catalogue."},
                502,
            )
        body = json.dumps(result).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass  # Request paths include the private tuner token.

    def do_GET(self):
        server = self.server
        if not self.path.startswith(server.prefix):
            self.send_error(404)
            return
        key = self.path[len(server.prefix) :]
        if server.menus and key.startswith(("menu/", "play/")):
            action, ident = key.split("/", 1)
            try:
                if action == "menu":
                    if ident == "live":
                        rows = server.live.listing()
                    elif ident == "home":
                        rows = server.home.listing() if server.home else []
                    else:
                        rows = server.menus.listing(ident)
                    body = json.dumps(rows).encode()
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                else:
                    candidates = server.live.candidates(ident)
                    if candidates is None:
                        self.play([(None, server.menus.lookup(ident, False))], ident)
                    elif candidates:
                        self.play(candidates, ident)
                    else:
                        raise KeyError(ident)
            except KeyError:
                self.send_error(404, "Reopen the add-on menu")
            except (ValueError, RuntimeError, TimeoutError):
                self.send_error(503, "The plug-in could not open this menu")
            return
        self.send_error(404)

    def play(self, candidates, ident):
        server = self.server
        if not server.slot.acquire(blocking=False):
            self.send_error(503, "Plug-in playback is busy")
        else:
            try:
                deadline = time.monotonic() + 36
                pending = provider_attempts(candidates)
                failures = set()
                while pending and time.monotonic() < deadline and not server.stopping.is_set():
                    owner, path, choice = pending.popleft()
                    if owner and not server.live.visible(owner, path, server.menus.allowed()):
                        continue
                    try:
                        resolved = path
                        if path.startswith("plugin://"):
                            if owner and server.resolve_choice:
                                remaining = deadline - time.monotonic()
                                resolved, count, reason = server.resolve_choice(path, choice, min(8, remaining))
                                if choice + 1 < count:
                                    pending.append((owner, path, choice + 1))
                                if reason:
                                    failures.add(reason)
                                    continue
                            else:
                                reply = server.menus.reply_for(ident)
                                resolved = server.resolve(path, reply) if reply else server.resolve(path)
                            if not owner:
                                server.health.watch(ident, urlsplit(path).netloc, resolved, dynamic=True)
                        if resolved and self.stream(resolved, deadline if owner else None):
                            return
                        failures.add("no-media")
                    except TimeoutError:
                        failures.add("resolve-timeout")
                    except (OSError, ValueError, RuntimeError, KeyError):
                        failures.add("resolve-failed")
                        continue
            finally:
                # Free the slot before answering, so an immediate retry or channel
                # change is not turned away as busy.
                server.slot.release()
            # Only expose standardized categories. Raw add-on errors can contain
            # private media URLs or provider credentials.
            reason = next((item for item in ("no-media", "resolve-timeout")
                           if item in failures), "resolve-failed")
            self.send_response(502, "No available provider could start this channel")
            self.send_header("X-Volt-Live-Failure", reason)
            self.send_header("Content-Length", "0")
            self.end_headers()

    def stream(self, resolved, deadline):
        server = self.server
        sent = False
        process = None
        timer = None
        try:
            require_public_media_host(media_request(resolved)[0])
            command = remux_command(server.ffmpeg(), resolved)
            with server.worker_lock:
                if server.stopping.is_set():
                    raise RuntimeError("Stopping")
                process = subprocess.Popen(
                    command,
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.DEVNULL,
                    creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
                )
                server.worker = process
            if deadline is not None:
                timer = threading.Timer(max(0, min(7, deadline - time.monotonic())), process.kill)
                timer.daemon = True
                timer.start()
            self.connection.settimeout(10)
            while chunk := process.stdout.read1(65536):
                if not sent:
                    if timer:
                        timer.cancel()
                    sent = True
                    self.send_response(200)
                    self.send_header("Content-Type", "video/mp2t")
                    self.end_headers()
                self.wfile.write(chunk)
        except OSError:
            pass
        finally:
            if process:
                if timer:
                    timer.cancel()
                    timer.join()
                with server.worker_lock:
                    process.kill()
                    server.worker = None
                process.stdout.close()
                process.wait()
        return sent
