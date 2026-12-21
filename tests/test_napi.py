import asyncio
import gc
import os
import shlex
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from pineapple import BigInt, Object, Symbol, dlopen, poll, undefined

ROOT = Path(__file__).resolve().parents[1]


def compile_addon(source, filename, include_dirs=()):
    command = shlex.split(os.environ.get("CC", "cc"))
    command += ["-std=c11", "-fPIC", "-DNAPI_VERSION=10", "-I", str(ROOT / "vendor/node-api")]
    for directory in include_dirs:
        command += ["-I", str(directory)]
    if sys.platform == "darwin":
        command += ["-bundle", "-undefined", "dynamic_lookup"]
    else:
        command += ["-shared", "-pthread", "-D_GNU_SOURCE"]
    command += [str(ROOT / "tests" / source), "-o", str(filename)]
    subprocess.run(command, check=True)


class NativeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        cls.path = Path(cls.tmp.name) / "addon.node"
        compile_addon("addon.c", cls.path)
        cls.addon = dlopen(cls.path)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_loading_and_calls(self):
        self.assertIs(dlopen(self.path), self.addon)
        self.assertEqual(self.addon.add(20, 22), 42)
        self.assertEqual(self.addon.version(), 10)
        self.assertEqual(self.addon.callPython(lambda x: self.addon.add(x, 2), 40), 42)

    def test_values(self):
        self.assertIs(self.addon.echo(undefined), undefined)
        self.assertIsNone(self.addon.echo(None))
        self.assertEqual(
            list(
                self.addon.valueTypes(undefined, None, False, 1, "str", Symbol("s"), {}, BigInt(1))
            ),
            [0, 1, 2, 3, 4, 5, 6, 9],
        )
        self.assertEqual(self.addon.textRoundtrip("नेपाल🍍\x00test"), "नेपाल🍍\x00test")
        self.assertEqual(self.addon.bigint(), -((7 << 64) + 5))
        self.assertIsInstance(self.addon.bigint(), BigInt)
        self.assertEqual(list(self.addon.echo([1, 2, 3])), [1, 2, 3])
        self.assertEqual(self.addon.echo({"x": [2]}).x[0], 2)

    def test_string_encodings(self):
        self.assertEqual(bytes(self.addon.utf8("🍍")), "🍍".encode())
        self.assertEqual(bytes(self.addon.utf8("\ud800")), b"\xef\xbf\xbd")
        self.assertEqual(bytes(self.addon.latin1("🍍")), bytes([0x3C, 0x4D]))

    def test_detachment(self):
        view = self.addon.view()
        exported = memoryview(view)
        self.assertEqual(view.byteLength, 3)
        self.assertTrue(self.addon.detach(view))
        self.assertEqual(bytes(view), b"")
        self.assertEqual(view.byteOffset, 0)
        self.assertEqual(bytes(exported), bytes([42, 17, 0]))

    def test_exception_identity(self):
        with self.assertRaises(TypeError) as caught:
            self.addon.add(1)
        self.assertEqual(caught.exception.code, "ARG_COUNT")
        original = ValueError("callback failure")

        def fail(_):
            raise original

        with self.assertRaises(ValueError) as caught:
            self.addon.callPython(fail, 0)
        self.assertIs(caught.exception, original)

    def test_scopes_and_weak_references(self):
        self.assertEqual(self.addon.scopes(), 42)
        obj = Object()
        self.addon.saveRef(obj)
        self.assertIs(self.addon.loadRef(), obj)
        del obj
        gc.collect()
        self.assertIs(self.addon.loadRef(), undefined)

    def test_native_class(self):
        counter = self.addon.Counter(7)
        self.assertEqual(counter.get(), 7)
        self.assertEqual(counter.value, 7)
        counter.value = 10
        self.assertEqual(counter.get(), 10)

    def test_memory(self):
        view = self.addon.view()
        self.assertEqual(bytes(view), bytes([42, 17, 0]))
        memoryview(view)[1] = 99
        self.assertEqual(view[1], 99)
        self.assertEqual(bytes(self.addon.buffer(b"abc")), b"abc")
        before = self.addon.finalizedCount()
        data = self.addon.externalBuffer()
        exported = memoryview(data)
        del data
        gc.collect()
        self.assertEqual(self.addon.finalizedCount(), before)
        self.assertEqual(bytes(exported), b"abc")
        del exported
        gc.collect()
        self.assertEqual(self.addon.finalizedCount(), before + 1)

    def test_async_work_and_threadsafe_callback(self):
        called = []
        promise = self.addon.asynchronous(lambda: called.append(1))
        self.assertEqual(promise.result(timeout=5), 42)
        poll()
        self.assertEqual(called, [1])
        promises = [self.addon.asynchronous() for _ in range(30)]
        self.assertEqual([promise.result(5) for promise in promises], [42] * 30)

    def test_asyncio_and_then(self):
        async def run():
            self.assertEqual(await self.addon.asynchronous(), 42)
            self.assertEqual(await self.addon.asynchronous().then(lambda value: value + 1), 43)

        asyncio.run(run())


class LibuvTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        path = Path(cls.tmp.name) / "uv.node"
        compile_addon("uv_addon.c", path, [ROOT / "vendor/libuv/include"])
        cls.addon = dlopen(path)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_timer(self):
        self.assertEqual(self.addon.repeatingTimer().result(5), 3)

    def test_coalesced_cross_thread_async(self):
        self.assertEqual(self.addon.crossThread().result(5), 1)

    def test_work_queue(self):
        jobs = [self.addon.work() for _ in range(20)]
        self.assertEqual([job.result(5) for job in jobs], [42] * 20)

    def test_cancel_work(self):
        import errno

        self.assertEqual(self.addon.cancelWork().result(5), -errno.ECANCELED)

    def test_idle_prepare_check(self):
        self.assertEqual(self.addon.phases().result(5), 123)

    def test_fd_readiness(self):
        self.assertEqual(self.addon.pipePoll().result(5), 42)

    def test_standalone_loop(self):
        self.assertEqual(self.addon.standalone(), 1)


if __name__ == "__main__":
    unittest.main()
