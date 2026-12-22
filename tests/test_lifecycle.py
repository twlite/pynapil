"""Crash and shutdown regressions run in isolated interpreters with strict deadlines."""

import os
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

from test_napi import ROOT, compile_addon


class LifecycleTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory(ignore_cleanup_errors=os.name == "nt")
        cls.path = Path(cls.tmp.name) / "lifecycle.node"
        compile_addon("lifecycle_addon.c", cls.path, [ROOT / "vendor/libuv/include"])

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def run_child(self, mode, source):
        log = Path(self.tmp.name) / f"{mode}.log"
        log.unlink(missing_ok=True)
        environment = dict(os.environ, PYNAPIL_LIFECYCLE_MODE=mode, PYNAPIL_LIFECYCLE_LOG=str(log))
        result = subprocess.run(
            [sys.executable, "-X", "faulthandler", "-c", textwrap.dedent(source), str(self.path)],
            env=environment,
            check=False,
            capture_output=True,
            text=True,
            timeout=10,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("Exception ignored", result.stderr)
        return log.read_text().splitlines() if log.exists() else []

    def test_cleanup_signals_running_worker_before_wait(self):
        events = self.run_child(
            "worker", "import sys; from pynapil import dlopen; dlopen(sys.argv[1])"
        )
        self.assertEqual(events, ["cleanup", "complete"])

    def test_async_cleanup_pumps_native_loop_while_worker_stops(self):
        events = self.run_child(
            "async_worker", "import sys; from pynapil import dlopen; dlopen(sys.argv[1])"
        )
        self.assertEqual(events[:2], ["async_cleanup", "release"])
        self.assertCountEqual(events[2:], ["async_close", "complete"])

    def test_failed_initialization_cleans_up_immediately(self):
        events = self.run_child(
            "failure",
            """
            import os, sys
            from pathlib import Path
            from pynapil import dlopen
            for attempt in range(3):
                try:
                    dlopen(sys.argv[1])
                except RuntimeError as error:
                    assert str(error) == 'Initialization failed'
                else:
                    raise AssertionError('Initialization succeeded')
                assert Path(os.environ['PYNAPIL_LIFECYCLE_LOG']).read_text().splitlines() == ['cleanup', 'close'] * (attempt + 1)
        """,
        )
        self.assertEqual(events, ["cleanup", "close"] * 3)

    def test_finalizers_follow_cleanup_and_precede_instance_data(self):
        events = self.run_child(
            "finalizer",
            """
            import sys
            from pynapil import dlopen, _native
            addon = dlopen(sys.argv[1])
            _native.shutdown()
            _native.shutdown()
        """,
        )
        self.assertEqual(events, ["cleanup", "finalize", "instance"])

    @unittest.skipIf(os.name == "nt", "Windows has no pollable libuv backend descriptor")
    def test_node_api_completion_wakes_embedded_loop(self):
        self.run_child(
            "wake",
            """
            import sys
            from pynapil import dlopen, poll
            addon = dlopen(sys.argv[1])
            assert addon.backendWait()
            poll()
        """,
        )

    def test_released_handles_are_rejected(self):
        self.run_child(
            "handles",
            """
            import sys
            from pynapil import dlopen
            addon = dlopen(sys.argv[1])
            assert addon.referenceSafety()
        """,
        )

    def test_shutdown_rejects_pending_promises_and_native_calls(self):
        self.run_child(
            "pending",
            """
            import sys
            from pynapil import dlopen, _native
            addon = dlopen(sys.argv[1])
            promise = addon.pendingPromise()
            _native.shutdown()
            try:
                promise.result(timeout=1)
            except RuntimeError as error:
                assert str(error) == 'Addon environment has shut down'
            else:
                raise AssertionError('Promise was not rejected')
            try:
                addon.pendingPromise()
            except RuntimeError:
                pass
            else:
                raise AssertionError('Closed environment accepted a native call')
        """,
        )

    def test_cancelled_awaiter_does_not_cancel_native_work(self):
        # Native work owns its inputs until completion even if its Python waiter is cancelled.
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=os.name == "nt") as directory:
            addon = Path(directory) / "addon.node"
            compile_addon("addon.c", addon)
            result = subprocess.run(
                [
                    sys.executable,
                    "-X",
                    "faulthandler",
                    "-c",
                    textwrap.dedent("""
                    import asyncio, sys
                    from pynapil import dlopen
                    addon = dlopen(sys.argv[1])
                    async def run():
                        promise = addon.asynchronous()
                        task = asyncio.ensure_future(promise)
                        task.cancel()
                        try:
                            await task
                        except asyncio.CancelledError:
                            pass
                        assert await promise == 42
                    asyncio.run(run())
                """),
                    str(addon),
                ],
                check=False,
                capture_output=True,
                text=True,
                timeout=10,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
