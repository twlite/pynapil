import ctypes
import unittest

from pynapil import _native
from test_napi import header_symbols


class AbiTests(unittest.TestCase):
    def test_stable_node_api_exports(self):
        symbols = header_symbols()
        self.assertEqual(len(symbols), 155)
        library = ctypes.CDLL(_native.__file__)
        for symbol in sorted(symbols):
            with self.subTest(symbol=symbol):
                self.assertTrue(hasattr(library, symbol))


if __name__ == "__main__":
    unittest.main()
