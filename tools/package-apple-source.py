"""Create a credential-free Mac handoff from the current workspace sources.

The result is source, never an Apple binary. No Git-clean assumption is made:
uncommitted implementation files are included, generated artifacts are not.
"""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
import zipfile

from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parent.parent
SOURCE_EXTENSIONS = {
    ".swift", ".plist", ".entitlements", ".pbxproj", ".xcscheme",
    ".xcconfig", ".json", ".png", ".md", ".ttf",
}


def main() -> None:
    output = ROOT / ".tmp" / "packages" / ("apple-source-" + datetime.now().strftime("%Y%m%d-%H%M%S"))
    output.mkdir(parents=True, exist_ok=False)
    app = ROOT / "client/apps/apple-web"
    # Only package the native host. The connected Volt server supplies the web UI.
    included = sorted(
        path for path in app.rglob("*")
        if path.is_file() and not path.is_symlink() and path.resolve().is_relative_to(app)
        and not {"build", "DerivedData", "xcuserdata"}.intersection(path.relative_to(app).parts)
        and path.suffix in SOURCE_EXTENSIONS
    )
    for required in ("README.md", "Volt.xcodeproj/project.pbxproj"):
        if app / required not in included:
            raise RuntimeError(f"Missing Apple source file: {required}")
    archive = output / "Volt-Apple-SOURCE.zip"
    manifest = []
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as bundle:
        for path in included:
            data = path.read_bytes()
            name = "Volt/" + path.relative_to(ROOT).as_posix()
            bundle.writestr(name, data)
            manifest.append({"path": name, "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)})
        bundle.writestr("Volt/APPLE-START-HERE.md", (app / "README.md").read_bytes())
    (output / "source-manifest.json").write_text(json.dumps({"createdAt": datetime.now(timezone.utc).isoformat(), "kind": "source-only", "files": manifest}, indent=2), encoding="utf-8")
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    (output / "SHA256SUMS.txt").write_text(f"{digest}  {archive.name}\n", encoding="utf-8")
    print(json.dumps({"archive": str(archive), "sha256": digest, "files": len(manifest), "bytes": archive.stat().st_size}))


if __name__ == "__main__":
    main()
