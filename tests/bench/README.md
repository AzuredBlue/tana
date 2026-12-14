# Linux UI measurements

From the repository root, build with `cargo build --release`. Run
`python3 tests/bench/bench-actions.py` and repeat with `--reduced`.
The runner creates a temporary seven-show library with empty episode files,
uses a fake player and checks the requested episode and exit flag. No artwork
or network requests are needed.

Each action uses five measured repetitions after one warmup. CPU milliseconds
count all application threads between script marks, including trace overhead.
Paint p95 uses all frames in those repetitions. The scripted clock advances
in 16 ms steps. These are measures of work, not elapsed time, input latency
or delivered FPS. Playback starts from a settled home page at 1× and ends
after the exit request, excluding the external player's startup.

For windowed startup, use a private KWin session on a separate D-Bus bus.
Run this from Bash with a free socket name `tana-hidden`.

```bash
config=$(mktemp -d)
XDG_CONFIG_HOME="$config" dbus-run-session -- kwin_wayland --virtual \
  --width 1280 --height 800 --no-lockscreen --no-global-shortcuts \
  --socket tana-hidden &
# Once the compositor is ready, run in the same shell
env -u DISPLAY WAYLAND_DISPLAY=tana-hidden python3 tests/bench/bench-launch.py target/release/tana
```

Append another compatible binary to alternate launch order. For the historical
GPUI build, extract `git archive 184de61` into an empty directory and build
there with `cargo build --release -p tana`. That revision uses XDG directories
and a fresh fixture cache, and does not honor TANA_OFFLINE. Both builds share
the fixture. The script assumes libwayland logs UTC time of day and measures
the first nonempty surface commit, not display scanout or library readiness.
The CPU and peak RSS samples cover the first second, including tracing.

## Constrained CPU runs

Run the following with 0, 1 and 3 workers to compare an otherwise available
logical CPU with moderate and heavy contention. The wrapper pins the command
and workers to the last allowed CPU. Prefix it with `taskset -c 4`, for
example, to select a specific CPU. Each worker busy-loops until the command
exits or five minutes elapse. No machine-wide settings change.

```bash
python3 tests/bench/constrained.py 3 python3 tests/bench/bench-actions.py
python3 tests/bench/constrained.py 3 python3 tests/bench/bench-actions.py --reduced
env -u DISPLAY WAYLAND_DISPLAY=tana-hidden python3 tests/bench/constrained.py 3 python3 tests/bench/bench-launch.py target/release/tana
```

Paint times include scheduling delays. The count over 16.67 ms flags paints
that alone exceed a 60 Hz frame interval. It excludes input, presentation
and compositing. The simulated clock continues to advance in fixed steps.
The scheduler can favor a waking UI, so three workers do not guarantee
quarter speed. This stress test does not reproduce an older CPU's instruction
throughput, memory bandwidth, graphics driver, battery use or thermal limits.

For a separate sensitivity estimate run
`python3 tests/bench/bench-actions.py --model` without competing workers.
This multiplies each observed paint duration by 2, 3 and 4, then counts
frames exceeding 1000/60 ms. These are hypothetical slowdowns, not hardware
ratings. Playback checks allow 250 ms after the measurement for asynchronous
player launch and the close request.
