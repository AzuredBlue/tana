"""Linux release build, headless. Run from the repository root."""
import json
import os
from pathlib import Path
import re
import statistics
import sys
import subprocess
import tempfile
import time

ACTIONS = {
    "scroll down": "move 1100 420\nwheel 5\nwait 800\nexpect_gt scroll 100",
    "scroll up": "wheel -20\nwait 800\nexpect_eq scroll 0",
    "open settings": "click 1118 24\nexpect sheet settings\nwait 800",
    "scroll settings": "move 1080 400\nwheelpx 400\nwait 800",
    "close settings": "key Escape\nexpect sheet none\nwait 800",
    "library tab": "click 307 24\nexpect_route library:Seasonal\nwait 800",
    "open show": "click 122 262\nexpect_route show:Dandadan\nwait 800",
    "back": "key Escape\nexpect_route library:Seasonal\nwait 800",
    "home": "click 110 24\nexpect_route home\nwait 800",
}
START = "engine on\nwait_for provisional false\n"


def run(root, script):
    path = root / "bench.script"
    path.write_text(START + script)
    env = dict(os.environ, TANA_ROOT=str(root), TANA_SCRIPT=str(path),
               TANA_TRACE_FRAMES="1", TANA_FAKE_PLAYER=str(Path("tests/bench/fake-player.sh").resolve()),
               TANA_FAKE_OUT=str(root / "played"))
    p = subprocess.run(["target/release/tana"], env=env, capture_output=True, text=True, timeout=180)
    if p.returncode:
        raise RuntimeError(p.stderr[-1500:])
    times = list(map(int, re.findall(r'\[cpu_ns\] (\d+)', p.stderr)))
    chunks = p.stderr.split("[mark] ")[1:]
    if len(times) != len(chunks) or len(times) < 2:
        raise RuntimeError("Rebuild with cargo build --release on Linux")
    return [((b-a)/1e6, list(map(float, re.findall(r'paint=\s*([\d.]+)', chunk))))
            for a, b, chunk in zip(times, times[1:], chunks)]


def main():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "fixture"
        subprocess.run(["tests/bench/make-fixture.sh", root], check=True)
        if "--reduced" in sys.argv:
            config = root / "config/user.json"
            data = json.loads(config.read_text())
            data["settings"]["reduce_motion"] = True
            config.write_text(json.dumps(data))
        for scale in (1, 1.5, 2):
            print(f"1280x800 at {scale}x", flush=True)
            script = f"scale {scale}\nwait 800\nmark\n" + "".join(
                action + "\nmark\n" for action in ACTIONS.values()) * 6
            rows = run(root, script)[len(ACTIONS):]  # discard warmup
            for i, name in enumerate(ACTIONS):
                samples = rows[i::len(ACTIONS)]
                cpu = statistics.median(c for c, _ in samples)
                frames = statistics.median(len(f) for _, f in samples)
                paints = [v for _, f in samples for v in f]
                p95 = statistics.quantiles(paints, n=100, method="inclusive")[94]
                over = sum(v > 1000 / 60 for v in paints)
                print(f"{name:16} {cpu:6.1f} CPU ms  {frames:3} frames  {p95:5.2f} ms paint p95  {over}/{len(paints)} over 16.67 ms")
                if "--model" in sys.argv:
                    for factor in (2, 3, 4):
                        late = sum(v * factor > 1000 / 60 for v in paints)
                        print(f"  modeled {factor}x paint time: p95 {p95*factor:.2f} ms, "
                              f"{late}/{len(paints)} over 16.67 ms")
        config = root / "config/user.json"
        data = json.loads(config.read_text())
        data["settings"]["after_play"] = "Close"
        folder = root / "Anime/Seasonal/Sousou no Frieren"
        data["progress"] = {f"folder:{folder}": {"episode": 1, "at": int(time.time())}}
        config.write_text(json.dumps(data))
        for name, commands, episode in [
            ("continue", "click 310 330", "Sousou no Frieren - 02"),
            ("browse & play", "\n".join(ACTIONS[k] for k in ("scroll down", "scroll up", "library tab", "open show")) +
             "\nclick 315 384", "Dandadan - 01"),
        ]:
            costs = []
            for _ in range(6):
                (root / "played").unlink(missing_ok=True)
                row = run(root, f"wait 800\nmark\n{commands}\nmark\nwait_real 250\nexpect_exit\n"
                          f"expect_file $TANA_FAKE_OUT {episode}\n")
                costs.append(row[0][0])
            print(f"{name} from settled home at 1x: {statistics.median(costs[1:]):.1f} CPU ms")


if __name__ == "__main__":
    main()
