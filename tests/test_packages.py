import asyncio
import gc
import json
import os
import tempfile
import time
import unittest
from pathlib import Path

if os.name != "nt":
    import pty
    import tty

from pynapil import AbortController, dlopen, poll
from test_napi import ROOT, compile_addon


def wait_for(predicate, timeout=5):
    deadline = time.monotonic() + timeout
    while not predicate() and time.monotonic() < deadline:
        poll()
        time.sleep(0.001)
    return bool(predicate())


class PackageTests(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("PYNAPIL_CANVAS_ADDON"), "canvas addon not configured")
    def test_canvas(self):
        addon = dlopen(os.environ["PYNAPIL_CANVAS_ADDON"])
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

    @unittest.skipUnless(os.environ.get("PYNAPIL_XXHASH_ADDON"), "xxhash addon not configured")
    def test_xxhash(self):
        addon = dlopen(os.environ["PYNAPIL_XXHASH_ADDON"])
        self.assertEqual(addon.xxh32(b"hello"), 4211111929)
        self.assertEqual(addon.xxh64(b"hello"), 2794345569481354659)

    @unittest.skipUnless(os.environ.get("PYNAPIL_BCRYPT_ADDON"), "bcrypt addon not configured")
    def test_bcrypt(self):
        addon = dlopen(os.environ["PYNAPIL_BCRYPT_ADDON"])
        hashed = addon.hashSync("hello", 4, None, None, False)
        self.assertTrue(addon.verifySync("hello", hashed))
        self.assertFalse(addon.verifySync("wrong", hashed))
        self.assertTrue(addon.verify("hello", hashed).result(5))
        hashed = addon.hash("hello", 4, None, None, False).result(5)
        self.assertTrue(addon.verifySync("hello", hashed))

    @unittest.skipUnless(os.environ.get("PYNAPIL_SWC_ADDON"), "SWC addon not configured")
    def test_swc(self):
        addon = dlopen(os.environ["PYNAPIL_SWC_ADDON"])
        options = json.dumps(
            {"jsc": {"parser": {"syntax": "typescript"}, "target": "es2020"}}
        ).encode()
        source = "export const answer: number = 42;"
        self.assertIn("export const answer = 42;", addon.transformSync(source, False, options).code)
        jobs = [addon.transform(source, False, options) for _ in range(8)]
        for job in jobs:
            self.assertIn("export const answer = 42;", job.result(10).code)

    @unittest.skipUnless(
        os.name != "nt" and os.environ.get("PYNAPIL_SERIALPORT_ADDON"),
        "SerialPort addon not configured",
    )
    def test_serialport(self):
        addon = dlopen(os.environ["PYNAPIL_SERIALPORT_ADDON"])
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

    @unittest.skipUnless(
        os.environ.get("PYNAPIL_WATCHER_ADDON"), "Parcel watcher addon not configured"
    )
    def test_watcher(self):
        addon = dlopen(os.environ["PYNAPIL_WATCHER_ADDON"])
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=os.name == "nt") as directory:
            root = Path(directory).resolve()
            watched = root / "watched"
            watched.mkdir()
            snapshot = root / "snapshot"
            options = {}
            addon.writeSnapshot(str(watched), str(snapshot), options).result(5)
            (watched / "first.txt").write_text("first")
            events = []

            def snapshot_has_event():
                nonlocal events
                events = addon.getEventsSince(str(watched), str(snapshot), options).result(5)
                return ("create", str(watched / "first.txt")) in [
                    (item.type, item.path) for item in events
                ]

            # FSEvents delivers changes asynchronously, including snapshot queries.
            self.assertTrue(wait_for(snapshot_has_event))
            self.assertIn(
                ("create", str(watched / "first.txt")), [(item.type, item.path) for item in events]
            )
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

    @unittest.skipUnless(os.environ.get("PYNAPIL_VECTOR_ADDON"), "Vectorizer addon not configured")
    def test_vectorizer(self):
        addon = dlopen(os.environ["PYNAPIL_VECTOR_ADDON"])
        data = bytes([255, 0, 0, 255]) * 256
        dimensions = {"width": 16, "height": 16}
        preset = addon.Preset.Poster
        svg = addon.vectorizeRawSync(data, dimensions, preset)
        self.assertIn("<svg", svg)
        self.assertIn('fill="#FF0000"', svg)

        async def run():
            controller = AbortController()
            self.assertEqual(
                await addon.vectorizeRaw(data, dimensions, preset, controller.signal), svg
            )
            image = await addon.readImage(data, dimensions)
            self.assertEqual((image.width, image.height, bytes(image.pixels)), (16, 16, data))
            self.assertTrue(await addon.colorExistsInImage(image, {"r": 255, "g": 0, "b": 0}))
            unused = await addon.findUnusedColorInImage(image)
            self.assertFalse(await addon.colorExistsInImage(image, unused))
            self.assertIn("<svg", await addon.optimize(svg))
            controller.abort()

        asyncio.run(run())
        self.assertIn("<svg", addon.SvgFile(16, 16).toString())
        chunks = []
        addon.vectorizeRawToCallback(
            data, dimensions, preset, lambda chunk, progress: chunks.append((chunk, progress))
        )
        self.assertTrue(wait_for(lambda: chunks and chunks[-1][0].strip() == "</svg>"))
        self.assertEqual("".join(chunk for chunk, _ in chunks), svg)
        self.assertEqual(chunks[-1][1], 100)

    @unittest.skipUnless(os.environ.get("PYNAPIL_VECTOR_ADDON"), "Vectorizer addon not configured")
    def test_vectorizer_abort(self):
        addon = dlopen(os.environ["PYNAPIL_VECTOR_ADDON"])
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=os.name == "nt") as directory:
            gate_path = Path(directory) / "gate.node"
            compile_addon("uv_addon.c", gate_path, [ROOT / "vendor/libuv/include"])
            gate = dlopen(gate_path)
            blocked = gate.holdWorkers()
            try:
                controller = AbortController()
                data = bytes([255, 0, 0, 255]) * 256
                dimensions = {"width": 16, "height": 16}
                job = addon.vectorizeRaw(data, dimensions, addon.Preset.Poster, controller.signal)
                controller.abort()
                self.assertTrue(controller.signal.aborted)
            finally:
                gate.releaseWorkers()
                self.assertEqual(blocked.result(5), 4)
            with self.assertRaises(RuntimeError) as caught:
                job.result(5)
            self.assertEqual(caught.exception.name, "AbortError")
            self.assertEqual(caught.exception.code, "Cancelled")
            self.assertIn(
                "<svg", addon.vectorizeRaw(data, dimensions, addon.Preset.Poster).result(5)
            )

    @unittest.skipUnless(
        os.environ.get("PYNAPIL_SHARP_ADDON") and os.environ.get("PYNAPIL_CANVAS_ADDON"),
        "sharp and canvas addons not configured",
    )
    def test_sharp(self):
        canvas_mod = dlopen(os.environ["PYNAPIL_CANVAS_ADDON"])
        canvas = canvas_mod.CanvasElement(32, 16)
        ctx = canvas.getContext("2d")
        ctx.fillStyle = "#ff0000"
        ctx.fillRect(0, 0, 32, 16)
        png = bytes(canvas.encodeSync("png"))
        addon = dlopen(os.environ["PYNAPIL_SHARP_ADDON"])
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
