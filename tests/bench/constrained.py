"""Pin a command and N competing CPU workers to one Linux logical CPU."""
import argparse
import os
import subprocess
import sys
from contextlib import ExitStack

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("workers", type=int, choices=range(4))
parser.add_argument("command", nargs=argparse.REMAINDER)
args = parser.parse_args()
if not args.command:
    parser.error("provide a command")
cpu = max(os.sched_getaffinity(0))
os.sched_setaffinity(0, {cpu})
print(f"Logical CPU {cpu}, {args.workers} competing workers", flush=True)
with ExitStack() as stack:
    for _ in range(args.workers):
        worker = stack.enter_context(subprocess.Popen(
            [sys.executable, "-c", "import signal; signal.alarm(300)\nwhile True: pass"]))
        stack.callback(worker.terminate)
    sys.exit(subprocess.call(args.command))
