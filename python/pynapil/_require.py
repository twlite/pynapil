"""Import Python entry points distributed in installed npm packages."""

import hashlib
import importlib.util
import json
import os
import sys
import threading
from pathlib import Path

from . import _native

_lock = threading.RLock()


def _split(module: str) -> tuple[str, str]:
    if not isinstance(module, str):
        raise TypeError("module must be a string")
    parts = module.split("/")
    count = 2 if module.startswith("@") else 1
    if (
        len(parts) < count
        or any(part in ("", ".", "..") for part in parts)
        or any(char in module for char in ("\\", ":", "\0"))
    ):
        raise ValueError("Invalid npm module specifier")
    return "/".join(parts[:count]), "/".join(parts[count:])


def _load(path: Path):
    # A stable synthetic package name isolates different installed versions.
    digest = hashlib.sha256(os.fsencode(path)).hexdigest()
    name = "_pynapil_npm_" + digest
    with _lock:
        if name in sys.modules:
            return sys.modules[name]
        spec = importlib.util.spec_from_file_location(
            name, path, submodule_search_locations=[str(path.parent)]
        )
        if spec is None or spec.loader is None:
            raise ImportError(f"Cannot import Python entry point {path}")
        module = importlib.util.module_from_spec(spec)
        sys.modules[name] = module
        try:
            spec.loader.exec_module(module)
        except BaseException:
            for key in tuple(sys.modules):
                if key == name or key.startswith(name + "."):
                    sys.modules.pop(key, None)
            raise
        return module


def require(module: str, cwd: str | os.PathLike[str] | None = None):
    """Import an npm package's Python entry point or load its native binding.

    Python entry points and native addons execute with the process privileges.
    Only require packages you trust. JavaScript is never executed.
    """
    from . import dlopen, find_binding

    package, subpath = _split(module)
    root = Path.cwd() if cwd is None else Path(cwd).resolve(strict=True)
    if not root.is_dir():
        raise NotADirectoryError(root)
    directory = Path(_native.resolve_package(package, str(root))).resolve(strict=True)
    with (directory / "package.json").open(encoding="utf-8") as stream:
        manifest = json.load(stream)
    config = manifest.get("python")
    if config is None:
        if subpath:
            raise ModuleNotFoundError(f"No Python export for {module}")
        return dlopen(find_binding(package, cwd=root))
    if not isinstance(config, dict):
        # Malformed package metadata is an import failure, regardless of its JSON type.
        raise ImportError(f"Invalid python manifest in {directory}")  # noqa: TRY004
    exports = config.get("exports", {})
    if not isinstance(exports, dict):
        raise ImportError(f"Invalid python.exports in {directory}")  # noqa: TRY004
    target = exports.get("./" + subpath) if subpath else exports.get(".", config.get("main"))
    if target is None:
        if subpath:
            raise ModuleNotFoundError(f"No Python export for {module}")
        return dlopen(find_binding(package, cwd=root))
    if not isinstance(target, str) or not target.startswith("./"):
        raise ImportError(f"Python entry point must be package-relative: {module}")
    path = (directory / target).resolve(strict=True)
    if not path.is_relative_to(directory) or path.suffix != ".py" or not path.is_file():
        raise ImportError(f"Invalid Python entry point: {path}")
    return _load(path)
