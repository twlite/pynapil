import asyncio
import os
import unittest

from pineapple import dlopen


class PackageTests(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("PINEAPPLE_CANVAS_ADDON"), "canvas addon not configured")
    def test_canvas(self):
        addon = dlopen(os.environ["PINEAPPLE_CANVAS_ADDON"])
        canvas = addon.CanvasElement(128, 64)
        ctx = canvas.getContext("2d")
        ctx.fillStyle = "#ff0000"
        ctx.fillRect(0, 0, 128, 64)
        pixels = ctx.getImageData(0, 0, 1, 1)
        self.assertEqual(list(memoryview(pixels.data)), [255, 0, 0, 255])
        sync = bytes(canvas.encodeSync("png"))
        self.assertEqual(sync[:8], b"\x89PNG\r\n\x1a\n")
        self.assertEqual(bytes(canvas.encode("png").result(10)), sync)

        async def run():
            self.assertEqual(bytes(await canvas.encode("png")), sync)

        asyncio.run(run())

    @unittest.skipUnless(os.environ.get("PINEAPPLE_XXHASH_ADDON"), "xxhash addon not configured")
    def test_xxhash(self):
        addon = dlopen(os.environ["PINEAPPLE_XXHASH_ADDON"])
        self.assertEqual(addon.xxh32(b"hello"), 4211111929)
        self.assertEqual(addon.xxh64(b"hello"), 2794345569481354659)

    @unittest.skipUnless(os.environ.get("PINEAPPLE_BCRYPT_ADDON"), "bcrypt addon not configured")
    def test_bcrypt(self):
        addon = dlopen(os.environ["PINEAPPLE_BCRYPT_ADDON"])
        hashed = addon.hashSync("hello", 4, None, None, False)
        self.assertTrue(addon.verifySync("hello", hashed))
        self.assertFalse(addon.verifySync("wrong", hashed))
        self.assertTrue(addon.verify("hello", hashed).result(5))
        hashed = addon.hash("hello", 4, None, None, False).result(5)
        self.assertTrue(addon.verifySync("hello", hashed))


if __name__ == "__main__":
    unittest.main()
