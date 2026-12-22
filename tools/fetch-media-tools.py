"""Download the pinned FFmpeg programs for a platform, verify their SHA-256 and add their licence.

Usage: python -I tools/fetch-media-tools.py <key> <destination-folder>

<key> is a key of tools/media-tools/pin.json, for example windows-x86_64.
Only ffmpeg and ffprobe are taken from the download. The builds have to be GPL builds without
"nonfree" parts such as libfdk-aac, because those may not be passed on.
"""
from __future__ import annotations

import hashlib
import io
import json
from pathlib import Path
import sys
import tarfile
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent.parent
NOTICE = """FFmpeg {version}

VOLT Server runs the ffmpeg and ffprobe programs in this folder to read and convert media. They are
separate programs, not part of VOLT, and are under the GNU General Public License, version 3 or
later: see LICENSE.txt. VOLT did not change their code.

Source code:    {source}
This build:     {build}
FFmpeg project: https://ffmpeg.org

"ffmpeg -version" lists the libraries that this build contains, and BUILD.txt, where there is one,
also their versions.
"""


PROGRAMS = {"ffmpeg", "ffprobe", "ffmpeg.exe", "ffprobe.exe"}
README = "README.txt"


def wanted_files(url: str, data: bytes) -> dict[str, bytes]:
    """The two programs in an archive and its description, by file name, wherever they are in it."""
    names = PROGRAMS | {README}
    if url.endswith(".zip"):
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            return {Path(name).name: archive.read(name) for name in archive.namelist() if Path(name).name in names}
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        return {
            Path(member.name).name: archive.extractfile(member).read()
            for member in archive.getmembers()
            if member.isfile() and Path(member.name).name in names
        }


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    key, destination = sys.argv[1], Path(sys.argv[2])
    pin = json.loads((ROOT / "tools/media-tools/pin.json").read_text(encoding="utf-8")).get(key)
    if pin is None:
        print(f"No pinned FFmpeg for {key}", file=sys.stderr)
        return 1
    with urllib.request.urlopen(pin["url"], timeout=300) as response:
        data = response.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != pin["sha256"]:
        print(f"Checksum mismatch for {pin['url']}: expected {pin['sha256']}, got {digest}", file=sys.stderr)
        return 1
    found = wanted_files(pin["url"], data)
    readme = found.pop(README, None)
    if len(found) != 2:
        print(f"Expected ffmpeg and ffprobe in {pin['url']}, found {sorted(found)}", file=sys.stderr)
        return 1
    for name, program in found.items():
        if b"--enable-nonfree" in program or b"--enable-libfdk-aac" in program:
            print(f"{name} in {pin['url']} has parts that may not be passed on", file=sys.stderr)
            return 1
    licenses = destination / "licenses" / "ffmpeg"
    licenses.mkdir(parents=True, exist_ok=True)
    for name, program in found.items():
        (destination / name).write_bytes(program)
        (destination / name).chmod(0o755)
    (licenses / "LICENSE.txt").write_bytes((ROOT / "packaging/licenses/texts/GPL-3.0.txt").read_bytes())
    (licenses / "SOURCE.txt").write_text(NOTICE.format(**pin), encoding="utf-8")
    if readme is not None:
        (licenses / "BUILD.txt").write_bytes(readme)
    print(f"{destination}: FFmpeg {pin['version']} (sha256 {digest})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
