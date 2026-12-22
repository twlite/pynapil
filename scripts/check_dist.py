"""Validate release metadata and the complete set of publishable distributions."""

import argparse
import email
import os
import re
import tarfile
import tomllib
import zipfile
from pathlib import Path

from packaging.utils import parse_sdist_filename, parse_wheel_filename
from packaging.version import Version


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path)
    parser.add_argument("--complete", action="store_true")
    args = parser.parse_args()
    version = Version(tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"])
    tag = os.environ.get("GITHUB_REF", "")
    if tag.startswith("refs/tags/") and tag != f"refs/tags/v{version}":
        raise ValueError(f"Tag {tag} does not match v{version}")
    if args.directory is None:
        return
    wheels = list(args.directory.glob("*.whl"))
    sources = list(args.directory.glob("*.tar.gz"))
    expected = {
        (python, platform)
        for python in ("cp312", "cp313", "cp314", "cp315")
        for platform in (
            "linux_x86_64",
            "linux_aarch64",
            "macosx_x86_64",
            "macosx_arm64",
            "win_amd64",
        )
    }
    found = set()
    for wheel in wheels:
        name, wheel_version, _, tags = parse_wheel_filename(wheel.name)
        assert name == "pynapil" and wheel_version == version, wheel
        with zipfile.ZipFile(wheel) as archive:
            names = archive.namelist()
            metadata_name = next(name for name in names if name.endswith(".dist-info/METADATA"))
            metadata = email.message_from_bytes(archive.read(metadata_name))
            assert Version(metadata["Version"]) == version
            assert metadata["Requires-Python"] == ">=3.12"
            assert any(name.startswith("pynapil/_native.") for name in names)
            assert any(name.endswith("/LICENSE") or "/licenses/" in name for name in names)
            assert not any(
                name.startswith(("tests/", "target/", "vendor/")) or "__pycache__" in name
                for name in names
            )
        for tag in tags:
            assert tag.interpreter == tag.abi and tag.interpreter in {
                "cp312",
                "cp313",
                "cp314",
                "cp315",
            }, tag
            platform = tag.platform
            if platform.startswith("linux_"):
                assert not args.complete, "Release wheels must use manylinux tags"
            elif platform.startswith("manylinux_"):
                assert re.fullmatch(r"manylinux_[0-9]+_[0-9]+_(x86_64|aarch64)", platform), tag
                if args.complete:
                    assert platform in {"manylinux_2_28_x86_64", "manylinux_2_28_aarch64"}, tag
                platform = "linux_" + ("aarch64" if platform.endswith("aarch64") else "x86_64")
            elif platform.startswith("macosx_"):
                platform = "macosx_" + ("arm64" if platform.endswith("arm64") else "x86_64")
            assert (tag.interpreter, platform) in expected, tag
            found.add((tag.interpreter, platform))
    for source in sources:
        name, source_version = parse_sdist_filename(source.name)
        assert name == "pynapil" and source_version == version
        with tarfile.open(source) as archive:
            names = archive.getnames()
            for required in (
                "Cargo.lock",
                "build.rs",
                "vendor/node-api/node_api.h",
                "vendor/libuv/include/uv.h",
                "LICENSE",
                "THIRD_PARTY_NOTICES.txt",
                "scripts/check_dist.py",
            ):
                assert any(name.endswith("/" + required) for name in names), required
    assert wheels and len(sources) == 1, "Expected wheels and one sdist"
    if args.complete:
        assert len(wheels) == 20 and found == expected, (found, expected)


if __name__ == "__main__":
    main()
