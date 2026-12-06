"""Invoke a single package entry point in a separate Python interpreter."""

import json
import os
from pathlib import Path
import types
import sys
import xml.etree.ElementTree as ET
from urllib.parse import urlsplit

sys.path.insert(0, str(Path(__file__).resolve().parent))
from compat import Host, install
from repositories import Repositories


def plugin_path(path):
    # Rust can supply verbatim Windows paths. Add-ons commonly append relative
    # names with forward slashes, which Windows rejects under that prefix.
    value = os.fspath(path)
    if os.name == "nt" and value.startswith("\\\\?\\"):
        tail = value[4:]
        if tail.startswith("UNC\\"):
            return "\\\\" + tail[4:]
        if len(tail) >= 3 and tail[1:3] == ":\\":
            return tail
    return value


def invoke(root, path, mode, output):
    root = plugin_path(root)
    packages = {key: plugin_path(value) for key, value in Repositories(root).installed().items()}
    url = urlsplit(path)
    ident = url.netloc
    package = Path(packages[ident])
    addon = ET.parse(package / "addon.xml").getroot()
    point = "xbmc.service" if mode == "service" else "xbmc.python.pluginsource"
    extension = addon.find(f"extension[@point='{point}']")
    if extension is None:
        raise ValueError("No matching plug-in entry point")
    entry = (package / extension.attrib["library"]).resolve()
    if not entry.is_relative_to(package.resolve()):
        raise ValueError("Invalid plug-in entry point")
    host = Host(root, ident, packages, output, playback=mode == "resolve")
    if output and output.with_suffix(".choice").is_file():
        host.choice = int(output.with_suffix(".choice").read_text(encoding="ascii"))
    if output and output.with_suffix(".reply").is_file():
        host.reply = json.loads(output.with_suffix(".reply").read_text(encoding="utf8"))
    install(host)
    loaded = set()

    def load_dependencies(metadata):
        for dependency in metadata.findall("./requires/import"):
            key = dependency.get("addon")
            if key in loaded or key not in packages:
                continue
            loaded.add(key)
            folder = Path(packages[key]).resolve()
            dep = ET.parse(folder / "addon.xml").getroot()
            load_dependencies(dep)
            for module in dep.findall("extension[@point='xbmc.python.module']"):
                lib = (folder / module.get("library", "lib")).resolve()
                if lib.is_relative_to(folder):
                    sys.path.insert(0, str(lib))

    load_dependencies(addon)
    sys.path.insert(0, str(package))
    sys.argv = [
        path.split("?", 1)[0],
        "1",
        "?" + url.query if url.query else "",
        "resume:false",
    ]
    try:
        # Kodi passes the plugin:// URI in argv[0]. runpy replaces it with a filename.
        main = types.ModuleType("__main__")
        main.__file__ = str(entry)
        sys.modules["__main__"] = main
        exec(compile(entry.read_bytes(), str(entry), "exec"), main.__dict__)
    except SystemExit as exc:
        if exc.code not in (None, 0):
            raise
    finally:
        host.finish()


if __name__ == "__main__":
    root, mode, output = sys.argv[1:]
    path = sys.stdin.readline().rstrip("\n")
    try:
        invoke(root, path, mode, Path(output) if output else None)
    except Exception as exc:
        if output:
            error = (
                str(exc)
                if isinstance(exc, (ImportError, AttributeError, RuntimeError))
                else type(exc).__name__
            )
            Path(output).write_text(json.dumps({"error": error[:220]}), encoding="utf8")
        sys.exit(1)
