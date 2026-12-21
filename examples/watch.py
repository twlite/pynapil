import argparse
import time
from pathlib import Path

from pineapple import dlopen, poll

parser = argparse.ArgumentParser(description="Watch a directory with Parcel's native addon")
parser.add_argument("addon", type=Path)
parser.add_argument("directory", type=Path)
args = parser.parse_args()

watcher = dlopen(args.addon)
directory = str(args.directory.resolve(strict=True))
options = {}


def on_change(error, events):
    if error is not None:
        raise error
    for event in events:
        print(event.type, event.path)


watcher.subscribe(directory, on_change, options).result(5)
try:
    while True:
        poll()
        time.sleep(0.01)
except KeyboardInterrupt:
    pass
finally:
    watcher.unsubscribe(directory, on_change, options).result(5)
