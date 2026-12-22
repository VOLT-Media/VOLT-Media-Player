"""Temporary: prints small copies of the screenshots into the job's log."""
import base64, io, pathlib, sys
from PIL import Image
for path in sorted(pathlib.Path(sys.argv[1]).rglob("*.png")):
    try:
        image = Image.open(path).convert("RGB")
    except Exception as error:
        print("skipped", path.name, error); continue
    image.thumbnail((1100, 1100)); data = io.BytesIO(); image.save(data, "JPEG", quality=70)
    text = base64.b64encode(data.getvalue()).decode()
    for start in range(0, len(text), 8000): print(f"PICTURE {path.stem.replace(' ', '_')} {text[start:start + 8000]}")
