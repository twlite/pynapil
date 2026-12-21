import argparse
from pathlib import Path

from pineapple import dlopen

parser = argparse.ArgumentParser(description="Hash a file with xxHash's native addon")
parser.add_argument("addon", type=Path)
parser.add_argument("file", type=Path)
args = parser.parse_args()

xxhash = dlopen(args.addon)
print(f"{xxhash.xxh64(args.file.read_bytes()):016x}")
