"""Private Volt worker. Its listening socket and lifetime belong to the server process."""

import json
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlsplit
import xml.etree.ElementTree as ET

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bridge import Tuner
from home_rows import HomeRows
from menus import Menus
from repositories import Repositories, clean_label


class Runtime:
    def __init__(self, root):
        self.repo = Repositories(root)
        self.services = {}
        self.lock = threading.Lock()
        self.jobs = threading.Lock()
        self.message = ""
        self.working = False
        self.children = set()
        self.closed = False

    def command(self, mode, output):
        return [
            sys.executable,
            "-I",
            "-B",
            str(Path(__file__).with_name("runner.py")),
            str(self.repo.root),
            mode,
            output,
        ]

    def spawn(self, path, mode, output):
        p = subprocess.Popen(
            self.command(mode, output),
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        try:
            p.stdin.write((path + "\n").encode())
        finally:
            p.stdin.close()
        return p

    def invoke(self, path, mode="plugin", reply=None, attempt=None, timeout=40):
        ident = urlsplit(path).netloc
        if ident not in self.repo.allowed():
            raise ValueError("Video add-on is hidden")
        with tempfile.TemporaryDirectory(dir=self.repo.root) as temporary:
            output = Path(temporary) / "result.json"
            if attempt is not None:
                output.with_suffix(".choice").write_text(str(attempt[0]), encoding="ascii")
            if reply is not None:
                output.with_suffix(".reply").write_text(json.dumps(reply), encoding="utf8")
            with self.lock:
                if self.closed:
                    raise RuntimeError("Server stopping")
                package = Path(self.repo.installed()[ident])
                if (
                    ET.parse(package / "addon.xml").find(
                        "extension[@point='xbmc.service']"
                    )
                    is not None
                ):
                    service = self.services.get(ident)
                    if not service or service.poll() is not None:
                        self.services[ident] = self.spawn(
                            "plugin://" + ident + "/", "service", ""
                        )
                p = self.spawn(path, mode, str(output))
                self.children.add(p)
            try:
                if mode == "resolve":
                    ready = output.with_suffix(".ready")
                    deadline = time.monotonic() + timeout
                    while p.poll() is None and not ready.exists():
                        if time.monotonic() >= deadline:
                            raise TimeoutError("Plug-in timed out")
                        time.sleep(0.05)
                    if ready.exists() and ready.stat().st_size <= 4 << 20:
                        return json.loads(ready.read_text(encoding="utf8"))
                else:
                    p.wait(timeout=40)
                if not output.is_file() or output.stat().st_size > 4 << 20:
                    raise RuntimeError("Plug-in returned no result")
                result = json.loads(output.read_text(encoding="utf8"))
                empty = not (result.get("url") or result.get("files") or result.get("prompt"))
                if mode == "resolve" and empty and not p.returncode and not result.get("error"):
                    return result
                if p.returncode or (
                    empty and (not result.get("ended") or result.get("error"))
                ):
                    raise RuntimeError(
                        result.get("error")
                        or "Plug-in returned no playable item or menu"
                    )
                return result
            except subprocess.TimeoutExpired:
                raise TimeoutError("Plug-in timed out") from None
            finally:
                p.kill()
                p.wait()
                choices = output.with_suffix(".choices")
                if attempt is not None and choices.exists():
                    attempt[1] = max(1, min(64, int(choices.read_text(encoding="ascii") or "1")))
                with self.lock:
                    self.children.discard(p)

    def browse(self, method, params):
        if method == "Addons.GetAddons":
            with self.repo.db() as db:
                rows = db.execute(
                    "SELECT id,name FROM installed WHERE visible=1 AND kind='video' ORDER BY name"
                )
                return {
                    "addons": [{"addonid": i, "name": clean_label(n)} for i, n in rows]
                }
        return self.invoke(params["directory"], reply=params.get("reply"))

    def resolve(self, path, reply=None):
        for _ in range(4):
            result = self.invoke(path, "resolve", reply)
            path = result.get("url") or ""
            if not path.startswith("plugin://"):
                return path
        raise RuntimeError("Too many nested plug-in calls")

    def resolve_choice(self, path, choice, timeout):
        attempt = [choice, 1]
        deadline = time.monotonic() + timeout
        try:
            for _ in range(4):
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    return "", attempt[1], "resolve-timeout"
                result = self.invoke(path, "resolve", attempt=attempt, timeout=remaining)
                path = result.get("url") or ""
                if not path.startswith("plugin://"):
                    return path, attempt[1], None if path else "no-media"
        except TimeoutError:
            return "", attempt[1], "resolve-timeout"
        except (OSError, RuntimeError, ValueError):
            pass
        return "", attempt[1], "resolve-failed"

    def start(self, action, work):
        with self.jobs:
            if self.working:
                raise ValueError("Another repository operation is running")
            self.working = True
            self.message = {
                "add": "Adding repository and loading its add-ons…",
                "load": "Loading the repository's add-ons…",
                "install": "Installing add-on…",
                "update": "Updating add-on…",
            }.get(action, "Checking repositories for updates…")

        def job():
            try:
                message = work()
            except Exception as exc:
                message = (
                    str(exc)[:240]
                    if isinstance(exc, ValueError)
                    else "Repository operation failed: " + type(exc).__name__
                )
            with self.jobs:
                self.working, self.message = False, message

        threading.Thread(target=job, daemon=True).start()

    def manage(self, action, value):
        if action == "add" and not value.startswith("https://"):
            # A manifest from an uploaded ZIP registers at once; its add-ons
            # then load in the background.
            with self.jobs:
                if self.working:
                    raise ValueError("Wait for the current repository operation")
                ident = self.repo.add(value)
            self.start("load", lambda: self.repo.refresh_one(ident))
        elif action == "add":
            # Links are fetched by the server, so sites that block browser
            # downloads still work.
            self.start(action, lambda: self.repo.refresh_one(self.repo.add(value)))
        elif action in ("install", "update", "refresh"):
            self.start(action, lambda: self.repo.manage(action, value)["message"])
        elif action != "state":
            with self.jobs:
                if self.working:
                    raise ValueError("Wait for the current repository operation")
                self.message = self.repo.manage(action, value)["message"]
            if action == "hide":
                with self.lock:
                    service = self.services.pop(value, None)
                    if service:
                        service.kill()
                        service.wait()
        with self.jobs:
            return dict(self.repo.state(self.message), working=self.working)

    def close(self):
        with self.lock:
            self.closed = True
            procs = list(self.services.values()) + list(self.children)
            for p in procs:
                p.kill()
            for p in procs:
                p.wait()


def main():
    runtime = Runtime(Path(sys.argv[1]).resolve())
    with Tuner(
        0,
        secrets.token_hex(32),
        runtime.resolve,
        lambda: sys.argv[2],
        Menus(runtime.browse, runtime.repo.allowed),
    ) as server:
        server.repositories = runtime
        server.home = HomeRows(server.menus, runtime.repo.home)
        server.resolve_choice = runtime.resolve_choice

        def watch_parent():
            sys.stdin.buffer.read()
            server.shutdown()

        threading.Thread(target=watch_parent, daemon=True).start()
        print(server.base, flush=True)
        try:
            server.serve_forever()
        finally:
            server.close_workers()
            runtime.close()


if __name__ == "__main__":
    main()
