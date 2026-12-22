"""Load native Node-API addons into CPython."""

import atexit
import ctypes
import os
import sysconfig
from pathlib import Path

if sysconfig.get_config_var("Py_GIL_DISABLED"):
    raise ImportError("Pynapil requires a CPython build with the GIL enabled")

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
    "find_binding",
    "poll",
    "require",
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


def find_binding(
    module: str,
    cwd: str | os.PathLike[str] | None = None,
    binding_name: str | None = None,
) -> Path:
    """Locate an installed Node-API binary without executing JavaScript.

    Resolve relative to cwd, defaulting to the current working directory.
    Raise FileNotFoundError if no compatible binary exists, or ImportError
    if multiple equally suitable binaries exist.
    """
    if not isinstance(module, str):
        raise TypeError("module must be a string")
    if binding_name is not None and not isinstance(binding_name, str):
        raise TypeError("binding_name must be a string or None")
    root = Path.cwd() if cwd is None else Path(cwd).resolve(strict=True)
    if not root.is_dir():
        raise NotADirectoryError(root)
    return Path(_native.find_binding(module, str(root), binding_name))


def poll(limit: int = 256) -> int:
    """Dispatch queued native completions on the calling owner thread."""
    if limit < 0:
        raise ValueError("poll limit must be nonnegative")
    completed = _native.poll(limit)
    return completed + _model._drain_microtasks(limit - completed)


from ._require import require

atexit.register(_native.shutdown)
