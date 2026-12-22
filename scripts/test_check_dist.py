"""Exercise distribution metadata policy without building native libraries."""

import io
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]


class DistributionPolicyTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        source = self.directory / f"pynapil-{VERSION}.tar.gz"
        with tarfile.open(source, "w:gz") as archive:
            for name in (
                "Cargo.lock",
                "build.rs",
                "vendor/node-api/node_api.h",
                "vendor/libuv/include/uv.h",
                "LICENSE",
                "THIRD_PARTY_NOTICES.txt",
                "scripts/check_dist.py",
            ):
                entry = tarfile.TarInfo(f"pynapil-{VERSION}/{name}")
                archive.addfile(entry, io.BytesIO())

    def wheel(self, platform, interpreter="cp312"):
        path = self.directory / f"pynapil-{VERSION}-{interpreter}-{interpreter}-{platform}.whl"
        with zipfile.ZipFile(path, "w") as archive:
            archive.writestr(
                f"pynapil-{VERSION}.dist-info/METADATA",
                f"Name: pynapil\nVersion: {VERSION}\nRequires-Python: >=3.12\n",
            )
            archive.writestr(f"pynapil-{VERSION}.dist-info/licenses/LICENSE", "")
            archive.writestr("pynapil/_native.fixture.so", "")
        return path

    def validate(self, *, complete=False):
        command = [sys.executable, str(ROOT / "scripts/check_dist.py"), str(self.directory)]
        if complete:
            command.append("--complete")
        return subprocess.run(
            command, cwd=ROOT, check=False, capture_output=True, text=True, timeout=10
        )

    def test_runner_built_linux_wheels(self):
        for platform in ("manylinux_2_34_x86_64", "manylinux_2_34_aarch64", "linux_x86_64"):
            with self.subTest(platform=platform):
                path = self.wheel(platform)
                result = self.validate()
                self.assertEqual(result.returncode, 0, result.stderr)
                path.unlink()

    def test_unsupported_linux_architecture(self):
        self.wheel("manylinux_2_34_riscv64")
        result = self.validate()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("manylinux_2_34_riscv64", result.stderr)

    def test_release_requires_approved_linux_tags(self):
        for interpreter in ("cp312", "cp313", "cp314", "cp315"):
            for platform in (
                "manylinux_2_28_x86_64",
                "manylinux_2_28_aarch64",
                "macosx_11_0_x86_64",
                "macosx_11_0_arm64",
                "win_amd64",
            ):
                self.wheel(platform, interpreter)
        result = self.validate(complete=True)
        self.assertEqual(result.returncode, 0, result.stderr)

        original = self.directory / f"pynapil-{VERSION}-cp312-cp312-manylinux_2_28_x86_64.whl"
        original.unlink()
        for platform in ("manylinux_2_34_x86_64", "linux_x86_64"):
            with self.subTest(platform=platform):
                path = self.wheel(platform)
                result = self.validate(complete=True)
                self.assertNotEqual(result.returncode, 0)
                path.unlink()


if __name__ == "__main__":
    unittest.main()
