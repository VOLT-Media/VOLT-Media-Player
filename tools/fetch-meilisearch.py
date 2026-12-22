"""Download the pinned Meilisearch binary for a platform and verify its SHA-256.

Usage: python tools/fetch-meilisearch.py <asset-key> <destination-folder>

<asset-key> is a key of tools/meilisearch/pin.json, for example linux-x86_64.
The binary keeps its release asset name, because the server looks for
tools/meilisearch/<asset name> next to its executable.
"""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import stat
import sys
import urllib.request

ROOT = Path(__file__).resolve().parent.parent


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    key, destination = sys.argv[1], Path(sys.argv[2])
    pin = json.loads((ROOT / "tools/meilisearch/pin.json").read_text(encoding="utf-8"))
    asset = pin["assets"].get(key)
    if asset is None:
        print(f"No pinned Meilisearch asset for {key}", file=sys.stderr)
        return 1
    url = f"https://github.com/meilisearch/meilisearch/releases/download/{pin['version']}/{asset['asset_name']}"
    with urllib.request.urlopen(url, timeout=300) as response:
        data = response.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != asset["sha256"]:
        print(f"Checksum mismatch for {url}: expected {asset['sha256']}, got {digest}", file=sys.stderr)
        return 1
    destination.mkdir(parents=True, exist_ok=True)
    target = destination / asset["asset_name"]
    target.write_bytes(data)
    if os.name != "nt":
        target.chmod(target.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    print(f"{target} ({pin['version']}, sha256 {digest})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
