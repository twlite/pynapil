from __future__ import annotations

import threading

from ._model import Object, _call, _truthy, undefined


class AbortError(RuntimeError):
    name = "AbortError"
    code = "ABORT_ERR"


class AbortSignal(Object):
    """An owner-thread signal for native addons accepting AbortSignal."""

    def __init__(self):
        super().__init__()
        self._owner = threading.get_ident()
        self._aborted = False
        self._reason = undefined
        self._listeners = []
        self._define("aborted", undefined, lambda: self._aborted, None, 0)
        self._define("reason", undefined, lambda: self._reason, None, 0)
        self._set("onabort", None)
        self._set("addEventListener", self.addEventListener)
        self._set("removeEventListener", self.removeEventListener)
        self._set("throwIfAborted", self.throwIfAborted)

    def _check_thread(self):
        if threading.get_ident() != self._owner:
            raise RuntimeError("AbortSignal must be used on its owner thread")

    def addEventListener(self, event, listener, options=None):
        self._check_thread()
        if event != "abort" or not callable(listener):
            return
        if any(callback is listener for callback, _ in self._listeners):
            return
        if isinstance(options, Object):
            once = _truthy(options._get("once"))
        elif isinstance(options, dict):
            once = bool(options.get("once"))
        else:
            once = False
        self._listeners.append((listener, once))

    def removeEventListener(self, event, listener, options=None):
        self._check_thread()
        if event == "abort":
            self._listeners[:] = [entry for entry in self._listeners if entry[0] is not listener]

    def throwIfAborted(self):
        self._check_thread()
        if self._aborted:
            if isinstance(self._reason, BaseException):
                raise self._reason
            raise AbortError(self._reason)

    def _abort(self, reason):
        self._check_thread()
        if self._aborted:
            return
        self._aborted = True
        self._reason = AbortError("The operation was aborted") if reason is undefined else reason

        event = Object()
        event._set("type", "abort")
        event._set("target", self)
        event._set("currentTarget", self)

        errors = []
        handler = self._get("onabort")
        callbacks = self._listeners.copy()
        if callable(handler):
            try:
                _call(handler, self, (event,))
            except Exception as error:  # noqa: BLE001
                errors.append(error)
        for entry in callbacks:
            if entry not in self._listeners:
                continue
            callback, once = entry
            if once:
                self._listeners.remove(entry)
            try:
                _call(callback, self, (event,))
            except Exception as error:  # noqa: BLE001
                errors.append(error)
        if errors:
            raise errors[0]


class AbortController:
    def __init__(self):
        self._signal = AbortSignal()

    @property
    def signal(self):
        return self._signal

    def abort(self, reason=undefined):
        self._signal._abort(reason)
