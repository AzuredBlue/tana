"""Measure scripted input on a disposable artwork.py root. Wall includes script sleeps."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

binary, folder = sys.argv[1:]
root = Path(folder).resolve()
config = root / "config/user.json"
user = json.loads(config.read_text())
if user["settings"]["anilist_user"] != "fixture-user" or not (root / "Anime/Seasonal/Series 240").is_dir():
    sys.exit("Expected a disposable artwork.py fixture")
user["settings"]["theme_seed"] = 0x8DA2F5
config.write_text(json.dumps(user))
actions = {
    "scan and posters": "engine on\nwait_for provisional false\nwait 500",
    "hover": "move 100 200\nwait 500",
    "card menu": "click 188 144\nwait 500\nexpect_route home",
    "close menu": "key Escape\nwait 500",
    "drag": "down 420 200\nmove 370 200\nmove 310 200\nup 310 200\nwait 500",
    "focus": "key /\nexpect focus:filter true\nwait 500",
    "filter": "type series\nwait 500",
    "clear": "key Escape\nwait 500",
    "settings": "click 1118 24\nexpect sheet settings\nwait 800",
    "scroll": "move 1080 400\nwheelpx 3000\nwait 800",
    "theme": "click 1128 568\nwait 800",
    "dismiss": "key Escape\nwait 800",
    "show and banner": "click 90 200\nexpect_route show:\nwait 800",
    "show settings": "click 1173 84\nexpect sheet show-settings\nwait 800",
    "close sheet": "key Escape\nwait 800",
    "back": "key Escape\nwait 800",
    "reverse": "click 90 200\nwait 16\nkey Escape\nexpect_route home\nwait 800",
    "settle": "wait_idle",
    "idle": "wait 1000\nexpect_frames 0",
}
script = root / "journey.script"
script.write_text("mark\n" + "\nmark\n".join(actions.values()) + "\nmark\n")
env = dict(os.environ, TANA_ROOT=str(root), TANA_SCRIPT=str(script),
           TANA_TRACE_FRAMES="1", TANA_OFFLINE="1")
rows = []
with subprocess.Popen([binary], env=env, stderr=subprocess.PIPE, text=True) as proc:
    for line in proc.stderr:
        if line.startswith("[cpu_ns]"):
            rows.append((time.monotonic_ns(), int(line.split()[1]), []))
        elif rows and (match := re.search(r"paint=\s*([\d.]+)", line)):
            rows[-1][2].append(float(match[1]))
        elif "FAIL" in line:
            print(line, file=sys.stderr)
    if proc.wait():
        sys.exit(1)
assert len(rows) == len(actions) + 1
for name, (wall, cpu, frames), (end, finish, _) in zip(actions, rows, rows[1:]):
    print(f"{name:18} {(end-wall)/1e6:7.2f} wall ms {(finish-cpu)/1e6:7.2f} CPU ms "
          f"{len(frames):3} frames {max(frames, default=0):6.2f} ms worst paint")
assert json.loads(config.read_text())["settings"]["theme_seed"] == 0x5F9E4A
