import argparse
import gc
import os
import pty
import time
import tty
from pathlib import Path

from pineapple import dlopen, poll

parser = argparse.ArgumentParser(
    description="Poll a Unix pseudoterminal with SerialPort's native addon"
)
parser.add_argument("addon", type=Path)
args = parser.parse_args()

serial = dlopen(args.addon)
master, slave = pty.openpty()
tty.setraw(slave)
events = []
handle = serial.Poller(slave, lambda error, flags: events.append((error, flags)))

try:
    handle.poll(1)
    os.write(master, b"Hello from the pseudoterminal\n")
    deadline = time.monotonic() + 5
    while not events and time.monotonic() < deadline:
        poll()
        time.sleep(0.001)
    if not events:
        raise TimeoutError("No readable event")
    error, _ = events[0]
    if error is not None:
        raise error
    print(os.read(slave, 1024).decode(), end="")
finally:
    handle.stop()
    handle.destroy()
    del handle
    gc.collect()
    poll()
    os.close(master)
    os.close(slave)
