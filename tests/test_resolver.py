import tempfile
import unittest
from pathlib import Path

from pynapil import find_binding


class ResolverTests(unittest.TestCase):
    def test_missing_package(self):
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaises(FileNotFoundError):
                find_binding("missing-package", directory)

    def test_invalid_module(self):
        with self.assertRaises(ValueError):
            find_binding("../escape")

    def test_invalid_binary(self):
        with tempfile.TemporaryDirectory() as directory:
            package = Path(directory) / "node_modules" / "example"
            package.mkdir(parents=True)
            (package / "package.json").write_text('{"name":"example"}')
            (package / "example.node").write_bytes(b"not a native binary")
            with self.assertRaises(FileNotFoundError):
                find_binding("example", directory)
