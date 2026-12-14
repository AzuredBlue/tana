"""Create a Linux offline fixture with 240 synthetic series. Requires ImageMagick 7."""
import json
from pathlib import Path
import subprocess
import sys

root = Path(sys.argv[1]).resolve()
subprocess.run(["tests/bench/make-fixture.sh", root], check=True)
config = root / "config/user.json"
cache = root / "cache/cache.json"
user = json.loads(config.read_text())
data = json.loads(cache.read_text())
user["links"] = {}
data["media"] = {}
for kind, size in [("posters", "180x270"), ("banners", "1600x500")]:
    folder = root / "cache" / kind
    folder.mkdir()
    for i in range(8):
        subprocess.run(["magick", "-size", size, "-seed", str(i+1),
                        "plasma:fractal", folder / f"{i+1}.jpg"], check=True)
for i in range(1, 241):
    title = f"Series {i:03d}"
    folder = root / "Anime/Seasonal" / title
    folder.mkdir()
    for n in range(1, 13):
        (folder / f"{title} - {n:02d}.mkv").touch()
    user["links"][str(folder)] = dict(media_id=i, manual=True)
    data["media"][i] = dict(id=i, title_romaji=title, episodes=12, format="TV",
                            cover_url="https://example.invalid/poster",
                            banner_url="https://example.invalid/banner", cover_color="#D08040")
    if i > 8:
        for kind in ("posters", "banners"):
            base = root / "cache" / kind
            (base / f"{i}.jpg").hardlink_to(base / f"{(i-1)%8+1}.jpg")
config.write_text(json.dumps(user))
cache.write_text(json.dumps(data))
