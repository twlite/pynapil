"""Collect dependency license notices from the locked Cargo source packages."""

import json
import subprocess
from pathlib import Path


def main():
    metadata = json.loads(
        subprocess.check_output(["cargo", "metadata", "--locked", "--format-version", "1"])
    )
    sections = [
        "Dependency license notices\n\nIncludes runtime and build dependencies in Cargo.lock.\n"
    ]
    for package in sorted(metadata["packages"], key=lambda package: package["name"]):
        if package["source"] is None:
            continue
        directory = Path(package["manifest_path"]).parent
        files = sorted(
            path
            for path in directory.iterdir()
            if path.is_file() and path.name.upper().startswith(("LICENSE", "COPYING", "NOTICE"))
        )
        if not files:
            raise RuntimeError(f"No license notice found for {package['name']}")
        sections.append(f"\n{package['name']} {package['version']} ({package['license']})\n")
        for path in files:
            sections.append(f"\n{path.name}\n\n{path.read_text().strip()}\n")
    Path("THIRD_PARTY_NOTICES.txt").write_text("".join(sections))


if __name__ == "__main__":
    main()
