import asyncio
import ctypes
import gc
import os
import platform
import re
import shlex
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

from pynapil import BigInt, Object, Symbol, _native, dlopen, poll, undefined

ROOT = Path(__file__).resolve().parents[1]


def header_symbols(include_uv=False):
    compiler = shlex.split(os.environ.get("CC", "clang" if os.name == "nt" else "cc"))
    command = compiler + [
        "-E",
        "-P",
        "-DNAPI_VERSION=10",
        "-I",
        str(ROOT / "vendor/node-api"),
        "-I",
        str(ROOT / "vendor/libuv/include"),
        "-include",
        "node_api.h",
    ]
    if include_uv:
        command += ["-include", "uv.h"]
    command += ["-x", "c", "-"]
    header = subprocess.run(command, input="", text=True, capture_output=True, check=True).stdout
    pattern = r"\b((?:napi|node_api|uv)_[a-z0-9_]+)\s*\("
    return set(re.findall(pattern, header)) - {"napi_value"}


def compile_addon(source, filename, include_dirs=()):
    if os.name == "nt":
        library = ctypes.CDLL(_native.__file__)
        exports = sorted(name for name in header_symbols(True) if hasattr(library, name))
        definition = filename.with_suffix(".def")
        definition.write_text("LIBRARY node.exe\nEXPORTS\n" + "\n".join(exports) + "\n")
        imports = filename.with_suffix(".imports.lib")
        machine = {"AMD64": "X64", "ARM64": "ARM64", "x86": "X86"}[platform.machine()]
        subprocess.run(
            ["lib", "/NOLOGO", f"/DEF:{definition}", f"/MACHINE:{machine}", f"/OUT:{imports}"],
            check=True,
        )
        command = [
            "clang-cl",
            "/nologo",
            "/LD",
            "/std:c11",
            "/DBUILDING_NODE_EXTENSION",
            "/DNAPI_VERSION=10",
            f"/I{ROOT / 'vendor/node-api'}",
        ]
        command += [f"/I{directory}" for directory in include_dirs]
        command += [
            str(ROOT / "tests" / source),
            f"/Fe:{filename}",
            f"/Fo:{filename.with_suffix('.obj')}",
            "/link",
            str(imports),
            "delayimp.lib",
            "ws2_32.lib",
            "/DELAYLOAD:node.exe",
        ]
        subprocess.run(command, check=True, cwd=filename.parent)
        return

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
        cls.tmp = tempfile.TemporaryDirectory(ignore_cleanup_errors=os.name == "nt")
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

    @unittest.skipUnless(os.name == "nt", "Windows nested DLL import resolution")
    def test_nested_addon_loading(self):
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as directory:
            outer = Path(directory) / "outer.node"
            inner = Path(directory) / "inner.node"
            compile_addon("nested_addon.c", outer)
            compile_addon("addon.c", inner)

            kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel32.GetModuleHandleW.argtypes = [ctypes.c_wchar_p]
            kernel32.GetModuleHandleW.restype = ctypes.c_void_p
            handle = kernel32.GetModuleHandleW(None)
            if not handle:
                raise ctypes.WinError(ctypes.get_last_error())
            executable = ctypes.WinDLL(sys.executable, handle=handle)
            with self.assertRaises(AttributeError):
                _ = executable.napi_create_function
            nested = dlopen(outer).loadNested(str(inner))

            self.assertEqual(nested.add(20, 22), 42)
            gc.collect()
            self.assertEqual(nested.add(40, 2), 42)
            with self.assertRaises(AttributeError):
                _ = executable.napi_create_function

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

    def test_external_buffer_finalization_from_another_thread(self):
        before = self.addon.finalizedCount()
        holder = [self.addon.externalBuffer()]
        thread = threading.Thread(target=holder.clear)
        thread.start()
        thread.join(timeout=5)
        self.assertFalse(thread.is_alive())
        self.assertEqual(self.addon.finalizedCount(), before)
        poll()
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
        cls.tmp = tempfile.TemporaryDirectory(ignore_cleanup_errors=os.name == "nt")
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
        self.assertEqual(self.addon.cancelWork().result(5), 1)

    def test_idle_prepare_check(self):
        self.assertEqual(self.addon.phases().result(5), 123)

    def test_fd_readiness(self):
        self.assertEqual(self.addon.pipePoll().result(5), 42)

    @unittest.skipUnless(
        sys.platform.startswith(("darwin", "linux", "freebsd", "openbsd", "netbsd", "dragonfly")),
        "pollable Unix backend",
    )
    def test_backend_fd(self):
        self.assertTrue(self.addon.backendFd())

    def test_standalone_loop(self):
        self.assertEqual(self.addon.standalone(), 1)


if __name__ == "__main__":
    unittest.main()
