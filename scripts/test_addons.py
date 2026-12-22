"""Fetch pinned npm native fixtures and optionally run their integration tests."""

import argparse
import base64
import hashlib
import io
import json
import os
import platform
import subprocess
import sys
import tarfile
import urllib.request
from pathlib import Path


def download(package, version, destination):
    with urllib.request.urlopen(
        f"https://registry.npmjs.org/{package}/{version}", timeout=60
    ) as response:
        metadata = json.load(response)
    distribution = metadata["dist"]
    with urllib.request.urlopen(distribution["tarball"], timeout=120) as response:
        archive = response.read()
    algorithm, expected = distribution["integrity"].split("-", 1)
    actual = base64.b64encode(hashlib.new(algorithm, archive).digest()).decode()
    if actual != expected:
        raise RuntimeError(f"Integrity mismatch for {package}@{version}")
    destination.mkdir(parents=True, exist_ok=True)
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as contents:
        contents.extractall(destination, filter="data")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--test", action="store_true")
    args = parser.parse_args()
    system = platform.system()
    machine = platform.machine().lower()
    arch = {"amd64": "x64", "x86_64": "x64", "aarch64": "arm64", "arm64": "arm64"}[machine]
    target = {
        "Linux": f"linux-{arch}-gnu",
        "Darwin": f"darwin-{arch}",
        "Windows": f"win32-{arch}-msvc",
    }[system]
    watcher_target = target.replace("-gnu", "-glibc")
    fixtures = {
        "CANVAS": (f"@napi-rs/canvas-{target}", "1.2.1", "skia.*.node"),
        "XXHASH": (f"@node-rs/xxhash-{target}", "1.7.8", "xxhash.*.node"),
        "BCRYPT": (f"@node-rs/bcrypt-{target}", "2.0.0", "bcrypt.*.node"),
        "SWC": (f"@swc/core-{target}", "1.16.32", "swc.*.node"),
        "WATCHER": (f"@parcel/watcher-{watcher_target}", "2.6.0", "watcher.node"),
        "VECTOR": (f"@neplex/vectorizer-{target}", "0.1.0", "vectorizer.*.node"),
    }
    if system != "Windows":
        fixtures["SERIALPORT"] = (
            "@serialport/bindings-cpp",
            "13.0.1",
            (
                "prebuilds/darwin-x64+arm64/*.node"
                if system == "Darwin"
                else f"prebuilds/linux-{arch}/*.glibc.node"
            ),
        )
        sharp_target = f"{'darwin' if system == 'Darwin' else 'linux'}-{arch}"
        fixtures["SHARP"] = (f"@img/sharp-{sharp_target}", "0.35.6", "lib/*.node")
        # sharp's binary expects the libvips package beside the sharp package.
        vips = args.directory / f"sharp-libvips-{sharp_target}"
        download(f"@img/sharp-libvips-{sharp_target}", "1.3.5", vips)
        library_variable = "DYLD_LIBRARY_PATH" if system == "Darwin" else "LD_LIBRARY_PATH"
        os.environ[library_variable] = str((vips / "package/lib").resolve())
    for name, (package, version, pattern) in fixtures.items():
        directory = args.directory / name.lower()
        download(package, version, directory)
        matches = list((directory / "package").glob(pattern))
        if len(matches) != 1:
            raise RuntimeError(f"Expected one binary for {package}, found {matches}")
        os.environ[f"PYNAPIL_{name}_ADDON"] = str(matches[0].resolve())
    if args.test:
        subprocess.run(
            [
                sys.executable,
                "-X",
                "faulthandler",
                "-m",
                "unittest",
                "discover",
                "-s",
                "tests",
                "-p",
                "test_packages.py",
                "-v",
            ],
            check=True,
            timeout=180,
        )


if __name__ == "__main__":
    main()
