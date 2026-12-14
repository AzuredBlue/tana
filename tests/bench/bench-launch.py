"""Linux: WAYLAND_DISPLAY=tana-hidden python3 tests/bench/bench-launch.py target/release/tana [old-tana]"""
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def launch(binary, root):
    env = dict(os.environ, WAYLAND_DEBUG="client", TANA_ROOT=str(root),
               TANA_OFFLINE="1", XDG_CONFIG_HOME=str(root / "cfg"),
               XDG_CACHE_HOME=str(root / "cache-home"))
    with tempfile.TemporaryFile() as log:
        start = time.time()
        with subprocess.Popen([binary], env=env, stderr=log) as proc:
            time.sleep(1)
            proc.kill()
            _, status, usage = os.wait4(proc.pid, 0)
            proc.returncode = os.waitstatus_to_exitcode(status)
        log.seek(0)
        trace = log.read().decode(errors="replace")
    # libwayland logs UTC time of day on this host. Match the first non-null
    # buffer and its commit, skipping empty commits during window setup.
    attach = re.search(r'(wl_surface#\d+)\.attach\(wl_buffer', trace)
    if not attach:
        raise RuntimeError(trace[-500:] or "No buffer in one second. Warm up the driver first.")
    commit = re.search(r'\[(\d+):(\d+):([\d.]+)\].*? -> ' + attach[1] + r'\.commit\(',
                       trace[attach.end():])
    if not commit:
        raise RuntimeError("Unrecognized Wayland timestamp or missing commit")
    end = int(commit[1])*3600 + int(commit[2])*60 + float(commit[3])
    elapsed = (end - start % 86400) % 86400
    if elapsed > 1.1:
        raise RuntimeError("Check Wayland timestamp format and timezone")
    return elapsed*1000, (usage.ru_utime + usage.ru_stime)*1000, usage.ru_maxrss/1024


def main(binaries):
    if not binaries or os.getenv("WAYLAND_DISPLAY") != "tana-hidden":
        sys.exit(__doc__)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp) / "fixture"
        subprocess.run([Path(__file__).with_name("make-fixture.sh"), root], check=True)
        for folder, target in [("cfg", "config"), ("cache-home", "cache")]:
            (root / folder).mkdir()
            (root / folder / "tana").symlink_to(root / target)
        results = {b: [] for b in binaries}
        for i in range(11):
            for binary in binaries[::1 if i % 2 == 0 else -1]:
                row = launch(binary, root)
                if i:
                    results[binary].append(row)
        for binary, rows in results.items():
            print(binary, "median of 10 warm launches")
            for name, values in zip(("first commit ms", "CPU ms in 1s", "peak RSS MiB"), zip(*rows)):
                print(f"  {name}: {statistics.median(values):.2f} ({min(values):.2f}-{max(values):.2f})")


if __name__ == "__main__":
    main(sys.argv[1:])
