import json
import tempfile
import unittest
from pathlib import Path

from pynapil import require


class RequireTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.package = self.root / "node_modules" / "@example" / "demo"
        self.package.mkdir(parents=True)
        (self.package / "package.json").write_text(
            json.dumps(
                {
                    "name": "@example/demo",
                    "python": {
                        "main": "./main.py",
                        "exports": {"./utils": "./utils.py"},
                    },
                }
            ),
            encoding="utf-8",
        )
        (self.package / "main.py").write_text("from .helper import value\n", encoding="utf-8")
        (self.package / "helper.py").write_text("value = 42\n", encoding="utf-8")
        (self.package / "utils.py").write_text("value = 7\n", encoding="utf-8")

    def test_main_and_cache(self):
        module = require("@example/demo", self.root)
        self.assertEqual(module.value, 42)
        self.assertIs(module, require("@example/demo", self.root))

    def test_subpath(self):
        self.assertEqual(require("@example/demo/utils", self.root).value, 7)

    def test_unexported_subpath(self):
        with self.assertRaises(ModuleNotFoundError):
            require("@example/demo/helper", self.root)

    def test_missing_package(self):
        with self.assertRaises(ModuleNotFoundError):
            require("missing", self.root)

    def test_invalid_specifier(self):
        with self.assertRaises(ValueError):
            require("../demo", self.root)
