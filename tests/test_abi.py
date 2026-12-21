import ctypes
import os
import re
import shlex
import subprocess
import unittest
from pathlib import Path

from pineapple import _native

ROOT = Path(__file__).resolve().parents[1]


class AbiTests(unittest.TestCase):
    def test_stable_node_api_exports(self):
        command = shlex.split(os.environ.get("CC", "cc"))
        command += [
            "-E",
            "-P",
            "-DNAPI_VERSION=10",
            "-I",
            str(ROOT / "vendor/node-api"),
            "-include",
            "node_api.h",
            "-x",
            "c",
            "-",
        ]
        header = subprocess.run(
            command, input="", text=True, capture_output=True, check=True
        ).stdout
        symbols = set(re.findall(r"\b((?:napi|node_api)_[a-z0-9_]+)\s*\(", header)) - {"napi_value"}
        self.assertEqual(len(symbols), 155)
        library = ctypes.CDLL(_native.__file__)
        for symbol in sorted(symbols):
            with self.subTest(symbol=symbol):
                self.assertTrue(hasattr(library, symbol))


if __name__ == "__main__":
    unittest.main()
