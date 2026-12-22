#!/usr/bin/env python3
"""Uses a freshly installed VOLT server the way an owner would, over HTTP.

    check_server.py setup  <url> <state file> <media folder> [folder as the server sees it]
    check_server.py verify <url> <state file>

`setup` creates the owner unless there is one, adds a film library, waits for the film and
marks it watched.
`verify` runs after a restart or an upgrade: the owner can still sign in, and the film
and its watched mark are still there. Both also play the film and open the web apps.
"""
import json
import shutil
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

FIXTURE = Path(__file__).resolve().parents[2] / "resources" / "media-fixtures" / "h264_8bit.mp4"
CLIENT = 'MediaBrowser Client="Package test", Device="CI", DeviceId="package-test", Version="1"'
OWNER = {"Name": "owner", "Password": "Package-test-1"}
# The server only accepts first-time setup from its own computer, so never use a proxy.
OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def call(url, method="GET", body=None, token=None):
    headers = {"Authorization": CLIENT + (f', Token="{token}"' if token else "")}
    if body is not None:
        headers["Content-Type"] = "application/json"
        body = json.dumps(body).encode()
    request = urllib.request.Request(url, body, headers, method=method)
    try:
        with OPENER.open(request, timeout=30) as response:
            return response.read()
    except urllib.error.HTTPError as error:
        raise SystemExit(f"{method} {url} answered {error.code}: {error.read()[:300]!r}")


def fetch(address):
    """The content, and the address it came from after any redirects."""
    with OPENER.open(address, timeout=60) as response:
        return response.read(), response.url


def wait_for_lines(address):
    """The entries of a playlist, which starts out empty while FFmpeg gets going."""
    for _ in range(60):
        lines = [line for line in fetch(address)[0].decode().splitlines() if line and line[0] != "#"]
        if lines:
            return lines
        time.sleep(1)
    raise SystemExit(f"FAILED: nothing was converted within a minute ({address.split('?')[0]})")


def wait_for(what, seconds, attempt):
    """Repeats `attempt` until it returns something, and says how long that took."""
    started = time.monotonic()
    while time.monotonic() - started < seconds:
        try:
            result = attempt()
        except OSError:
            result = None
        if result:
            print(f"ok: {what} ({time.monotonic() - started:.0f} s)", flush=True)
            return result
        time.sleep(1)
    raise SystemExit(f"FAILED: {what} did not happen within {seconds} seconds")


def sign_in(base):
    answer = json.loads(call(f"{base}/Users/AuthenticateByName", "POST",
                             {"Username": OWNER["Name"], "Pw": OWNER["Password"]}))
    return answer["AccessToken"], answer["User"]["Id"]


def films(base, token, user):
    query = "recursive=true&includeItemTypes=Movie"
    return json.loads(call(f"{base}/Users/{user}/Items?{query}", token=token))["Items"]


def convert(base, token, film):
    """Plays the first seconds as an app that needs another format, which runs FFmpeg."""
    profile = {"DirectPlayProfiles": [], "TranscodingProfiles": [{
        "Container": "ts", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac", "Protocol": "hls"}]}
    answer = json.loads(call(f"{base}/Items/{film['Id']}/PlaybackInfo", "POST", {
        "DeviceProfile": profile, "EnableDirectPlay": False, "EnableDirectStream": False}, token))
    address = f"{base}{answer['MediaSources'][0]['TranscodingUrl']}"
    while True:
        # A list of qualities first, then a list of parts, then the first part.
        content, address = fetch(address)
        if not content.startswith(b"#EXTM3U"):
            break
        lines = wait_for_lines(address)
        address = urllib.parse.urljoin(address, lines[0])
    if len(content) < 1000:
        raise SystemExit(f"FAILED: the converted film starts with only {len(content)} bytes")


def use(base, token, film):
    data = call(f"{base}/Videos/{film['Id']}/stream?static=true", token=token)
    if data != FIXTURE.read_bytes():
        raise SystemExit(f"FAILED: the film came back as {len(data)} bytes, not as the file")
    convert(base, token, film)
    for page in "player", "admin":
        if b"<html" not in call(f"{base}/{page}/").lower():
            raise SystemExit(f"FAILED: /{page}/ is not a web page")
    print("ok: the film plays as it is and converted, and the player and admin pages open", flush=True)


def setup(base, state, media, seen_as=None):
    folder = Path(media)
    folder.mkdir(parents=True, exist_ok=True)
    shutil.copy(FIXTURE, folder / "Package Test (2020).mp4")
    if not json.loads(call(f"{base}/System/Info/Public"))["StartupWizardCompleted"]:
        call(f"{base}/Startup/User", "POST", OWNER)
    token, user = sign_in(base)
    print("ok: the owner account works", flush=True)
    query = urllib.parse.urlencode({
        "name": "Films", "collectionType": "movies", "refreshLibrary": "true",
        "paths": seen_as or str(folder.resolve()),
    })
    call(f"{base}/Library/VirtualFolders?{query}", "POST", {}, token)
    film = wait_for("the film appears in the library", 180, lambda: films(base, token, user))[0]
    use(base, token, film)
    call(f"{base}/UserPlayedItems/{film['Id']}", "POST", token=token)
    Path(state).write_text(json.dumps({"film": film["Id"], "name": film["Name"]}))


def verify(base, state):
    saved = json.loads(Path(state).read_text())
    token, user = sign_in(base)
    found = films(base, token, user)
    if [(film["Id"], film["Name"]) for film in found] != [(saved["film"], saved["name"])]:
        raise SystemExit(f"FAILED: the library changed: {found}")
    if not found[0]["UserData"]["Played"]:
        raise SystemExit("FAILED: the watched mark is gone")
    print("ok: the owner, library and watched mark are still there", flush=True)
    use(base, token, found[0])


if __name__ == "__main__":
    command, base, *rest = sys.argv[1:]
    base = base.rstrip("/")
    wait_for("the server answers", 90, lambda: call(f"{base}/health") is not None)
    {"setup": setup, "verify": verify}[command](base, *rest)
