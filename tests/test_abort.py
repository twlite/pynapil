import threading
import unittest

from pineapple import AbortController, AbortError, undefined


class AbortTests(unittest.TestCase):
    def test_once_and_reason(self):
        controller = AbortController()
        signal = controller.signal
        self.assertFalse(signal.aborted)
        self.assertIs(signal.reason, undefined)
        signal.throwIfAborted()
        events = []
        signal.onabort = lambda event: events.append(event.target)
        signal.addEventListener("abort", lambda event: events.append(event.type), {"once": True})
        removed = lambda event: events.append("removed")
        signal.addEventListener("abort", removed)
        signal.removeEventListener("abort", removed)
        reason = ValueError("stop")
        controller.abort(reason)
        controller.abort("ignored")
        self.assertTrue(signal.aborted)
        self.assertEqual(events, [signal, "abort"])
        self.assertIs(signal.reason, reason)
        with self.assertRaises(ValueError) as caught:
            signal.throwIfAborted()
        self.assertIs(caught.exception, reason)

    def test_default_reason(self):
        controller = AbortController()
        controller.abort()
        with self.assertRaises(AbortError) as caught:
            controller.signal.throwIfAborted()
        self.assertIs(caught.exception, controller.signal.reason)

    def test_owner_thread(self):
        controller = AbortController()
        errors = []

        def abort():
            try:
                controller.abort()
            except RuntimeError as error:
                errors.append(error)

        thread = threading.Thread(target=abort)
        thread.start()
        thread.join()
        self.assertEqual(len(errors), 1)
        self.assertFalse(controller.signal.aborted)
