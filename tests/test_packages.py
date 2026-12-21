import asyncio
import gc
import json
import os
import pty
import tempfile
import time
import tty
import unittest
from pathlib import Path

from pineapple import dlopen, poll


def wait_for(predicate, timeout=5):
    deadline = time.monotonic() + timeout
    while not predicate() and time.monotonic() < deadline:
        poll()
        time.sleep(0.001)
    return bool(predicate())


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

    @unittest.skipUnless(os.environ.get("PINEAPPLE_SWC_ADDON"), "SWC addon not configured")
    def test_swc(self):
        addon = dlopen(os.environ["PINEAPPLE_SWC_ADDON"])
        options = json.dumps({"jsc": {"parser": {"syntax": "typescript"}, "target": "es2020"}}).encode()
        source = "export const answer: number = 42;"
        self.assertIn("export const answer = 42;", addon.transformSync(source, False, options).code)
        jobs = [addon.transform(source, False, options) for _ in range(8)]
        for job in jobs:
            self.assertIn("export const answer = 42;", job.result(10).code)

    @unittest.skipUnless(os.environ.get("PINEAPPLE_SERIALPORT_ADDON"), "SerialPort addon not configured")
    def test_serialport(self):
        addon = dlopen(os.environ["PINEAPPLE_SERIALPORT_ADDON"])
        master, slave = pty.openpty()
        tty.setraw(slave)
        events = []
        handle = addon.Poller(slave, lambda error, flags: events.append((error, flags)))
        try:
            handle.poll(1)
            os.write(master, b"serial data")
            self.assertTrue(wait_for(lambda: events))
            self.assertEqual(events, [(None, 1)])
            self.assertEqual(os.read(slave, 100), b"serial data")
        finally:
            handle.stop()
            handle.destroy()
            del handle
            gc.collect()
            poll()
            os.close(master)
            os.close(slave)

    @unittest.skipUnless(os.environ.get("PINEAPPLE_WATCHER_ADDON"), "Parcel watcher addon not configured")
    def test_watcher(self):
        addon = dlopen(os.environ["PINEAPPLE_WATCHER_ADDON"])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            watched = root / "watched"
            watched.mkdir()
            snapshot = root / "snapshot"
            options = {}
            addon.writeSnapshot(str(watched), str(snapshot), options).result(5)
            (watched / "first.txt").write_text("first")
            events = addon.getEventsSince(str(watched), str(snapshot), options).result(5)
            self.assertIn(("create", str(watched / "first.txt")), [(item.type, item.path) for item in events])
            received = []
            errors = []

            def callback(error, events):
                if error is not None:
                    errors.append(error)
                else:
                    received.extend((item.type, item.path) for item in events)

            addon.subscribe(str(watched), callback, options).result(5)
            try:
                second = watched / "second.txt"
                second.write_text("second")
                self.assertTrue(wait_for(lambda: ("create", str(second)) in received or errors))
                self.assertFalse(errors)
                self.assertIn(("create", str(second)), received)
            finally:
                addon.unsubscribe(str(watched), callback, options).result(5)

    @unittest.skipUnless(os.environ.get("PINEAPPLE_SHARP_ADDON") and os.environ.get("PINEAPPLE_CANVAS_ADDON"), "sharp and canvas addons not configured")
    def test_sharp(self):
        canvas_mod = dlopen(os.environ["PINEAPPLE_CANVAS_ADDON"])
        canvas = canvas_mod.CanvasElement(32, 16)
        ctx = canvas.getContext("2d")
        ctx.fillStyle = "#ff0000"
        ctx.fillRect(0, 0, 32, 16)
        png = bytes(canvas.encodeSync("png"))
        addon = dlopen(os.environ["PINEAPPLE_SHARP_ADDON"])
        options = {
            "input": {
                "buffer": png,
                "autoOrient": False,
                "failOn": "warning",
                "limitInputPixels": 100_000,
                "limitInputChannels": 5,
                "ignoreIcc": False,
                "unlimited": False,
                "sequentialRead": True,
            },
            "debuglog": lambda warning: None,
        }
        result = []
        addon.metadata(options, lambda error, metadata: result.append((error, metadata)))
        self.assertTrue(wait_for(lambda: result))
        error, metadata = result[0]
        self.assertIsNone(error)
        self.assertEqual((metadata.width, metadata.height, metadata.format), (32, 16, "png"))


if __name__ == "__main__":
    unittest.main()
