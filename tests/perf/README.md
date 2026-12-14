# Offline artwork journey

Use a fresh disposable root per build. Run from the repository root on Linux
with Python 3, ImageMagick 7 and the CPU marks from the benchmark harness.

```sh
cargo build --release
work=$(mktemp -d)
python3 tests/perf/artwork.py "$work/root"
python3 tests/perf/journeys.py target/release/tana "$work/root"
python3 tests/perf/journeys.py target/release/tana "$work/root"
```

The first invocation builds thumbnails, palettes and the boot shelf. Subsequent
invocations reuse them. This does not evict the operating system's file cache.
The fixture adds 240 synthetic manual links with 12 episodes each to the
seven-show benchmark. Eight generated JPEG pairs are hard-linked under distinct
media IDs. This exercises per-ID caches without hundreds of megabytes of files.
The 180 × 270 posters are sized for the default 1× run.

The journey resets the fixture's seed and checks that a new selection is saved.
The process CPU clock includes background work. Wall time is measured by the
reader of the trace pipe and includes the scripted sleeps. The runner advances
virtual animation time by 16 ms per step. The reported worst paint excludes
compositor time. A cold scan and image jobs can continue across marks.
