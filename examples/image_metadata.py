import argparse
import time
from pathlib import Path

from pineapple import dlopen, poll

parser = argparse.ArgumentParser(description="Read image metadata with sharp's native addon")
parser.add_argument("addon", type=Path)
parser.add_argument("image", type=Path)
args = parser.parse_args()

sharp = dlopen(args.addon)
options = {
    "input": {
        "file": str(args.image.resolve(strict=True)),
        "autoOrient": False,
        "failOn": "warning",
        "limitInputPixels": 16383**2,
        "limitInputChannels": 5,
        "ignoreIcc": False,
        "unlimited": False,
        "sequentialRead": True,
    },
    "debuglog": print,
}
result = []
sharp.metadata(options, lambda error, metadata: result.append((error, metadata)))

deadline = time.monotonic() + 10
while not result and time.monotonic() < deadline:
    poll()
    time.sleep(0.001)
if not result:
    raise TimeoutError("Metadata query did not complete")

error, metadata = result[0]
if error is not None:
    raise error
print(f"{metadata.format}: {metadata.width} x {metadata.height}")
