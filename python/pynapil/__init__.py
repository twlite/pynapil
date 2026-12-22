"""Load native Node-API addons into CPython."""

import atexit
import ctypes
import os
from pathlib import Path

from . import _model, _native
from ._abort import AbortController, AbortError, AbortSignal
from ._model import Array, BigInt, Date, Object, Promise, Symbol, undefined

__all__ = [
    "AbortController",
    "AbortError",
    "AbortSignal",
    "Array",
    "BigInt",
    "Date",
    "Object",
    "Promise",
    "Symbol",
    "dlopen",
    "poll",
    "undefined",
]

if os.name != "nt":
    _library = ctypes.CDLL(_native.__file__, mode=ctypes.RTLD_GLOBAL)
_modules = {}


def dlopen(path: str | os.PathLike):
    """Load an addon by path and return its exports.

    The addon runs in the current process with the same privileges as Python.
    """
    filename = Path(path).resolve(strict=True)
    if filename not in _modules:
        _modules[filename] = _native.load(str(filename))
    return _modules[filename]


def poll(limit: int = 256) -> int:
    """Dispatch queued native completions on the calling owner thread."""
    if limit < 0:
        raise ValueError("poll limit must be nonnegative")
    completed = _native.poll(limit)
    return completed + _model._drain_microtasks(limit - completed)


atexit.register(_native.shutdown)
