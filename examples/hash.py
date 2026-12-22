import argparse
from pathlib import Path

from pynapil import dlopen, find_binding

parser = argparse.ArgumentParser(description="Hash a file with xxHash's native addon")
parser.add_argument("file", type=Path)
args = parser.parse_args()

xxhash = dlopen(find_binding("@node-rs/xxhash"))
print(f"{xxhash.xxh64(args.file.read_bytes()):016x}")
