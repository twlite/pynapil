# Pynapil

Pynapil (Python Node-API Loader) (pronounced pineapple 🍍) loads Node-API native addons directly into CPython. It resolves the
Node-API C symbols that a `.node` library imports and maps the values returned
by its native functions to Python objects.

No Node.js process, JavaScript engine, libuv installation, or recompilation of
the addon is required.

## Installation

Install a published release with:

```sh
python -m pip install pynapil
```

Release wheels target CPython 3.12 through 3.15 on Linux (glibc 2.28 or later,
x86_64 and aarch64), macOS 11 or later (x86_64 and arm64), and Windows x86_64.
They require no Rust, clang, Node.js, or separate libuv installation at runtime.
An addon may require additional native libraries of its own. Free-threaded
CPython builds, PyPy, and subinterpreters are unsupported.

Before the first PyPI publication, or to develop Pynapil, build from source:

```sh
git clone https://github.com/twlite/pynapil.git
cd pynapil
python -m pip install .
```

Source builds require Rust 1.85 or later, a platform C toolchain, and LLVM's
libclang. See [development](docs/development.md) for platform setup and tests.

## Usage

`dlopen()` takes the path to a native addon and returns its exports. Functions
and classes can be called directly, and native properties are available as
Python attributes.

```python
from pynapil import dlopen

addon = dlopen("./math.node")
print(addon.add(20, 22))
```

For example, the native binding shipped by
[`@napi-rs/canvas`](https://github.com/Brooooooklyn/canvas) exports
`CanvasElement` as a constructor. Its `createCanvas()` helper belongs to the
JavaScript package wrapper rather than the native library.

```python
from pathlib import Path
from pynapil import dlopen

canvas_mod = dlopen("./skia.linux-x64-gnu.node")

canvas = canvas_mod.CanvasElement(640, 480)
ctx = canvas.getContext("2d")

ctx.fillStyle = "#ffcc33"
ctx.fillRect(0, 0, 640, 480)

Path("canvas.png").write_bytes(bytes(canvas.encodeSync("png")))
```

Native promises can be awaited from asyncio, or resolved synchronously using
`.result()`.

```python
async def save_canvas():
    png = await canvas.encode("png")
    Path("canvas.png").write_bytes(bytes(png))
```

Native buffers and typed arrays implement Python's buffer protocol.

```python
pixels = ctx.getImageData(0, 0, 1, 1)
assert list(memoryview(pixels.data)) == [255, 204, 51, 255]
```

See [the Python API](docs/python-api.md) for argument conversion, constructors,
callbacks, promises, and memory ownership.

## Runtime lifecycle

Load and call an addon on the same Python thread, preferably the main thread.
Call `poll()` regularly for native callbacks and pending close callbacks. Awaiting
a native promise or calling its `.result(timeout=...)` also pumps that thread's
native loop. Pynapil does not keep Python running just because a native handle
is referenced.

GUI applications must finish their toolkit's close lifecycle before ending the
pump. A disposed window does not necessarily mean its application has finished
processing destruction events. See [the WebviewJS example](examples/webview.py).

At interpreter exit, Pynapil stops thread-safe callbacks, runs cleanup hooks,
drains worker completions and pending closes, and releases environment references.
Native workers must eventually return and asynchronous cleanup hooks must remove
themselves. Pynapil cannot safely force-terminate arbitrary native code. Addons
loaded on another thread must be shut down on that thread before it exits.

## Compatibility

Pynapil exports all 155 stable C ABI symbols declared by Node-API version 10.
The implementation covers values, properties, native functions and classes,
references, scopes, exceptions, external data, buffers, typed arrays, promises,
async work, thread-safe functions, and environment lifecycle hooks.

The ABI inventory is not a claim of complete behavioral compatibility with
Node.js. In particular, Pynapil does not execute JavaScript. Addons which use
`napi_run_script()`, import V8 internals, or rely on the JavaScript side of an
npm package may not work. There is no npm module loader.

Pynapil implements the libuv addon ABI for timers, async notifications,
worker requests, descriptor or socket readiness, and handle lifecycle. No libuv
shared library is loaded.

The integration tests load precompiled canvas, xxHash, bcrypt, SWC, SerialPort,
Parcel watcher, sharp, and Vectorizer addons. See the [examples](examples/) for native image
processing, SVG tracing with abort signals, TypeScript transpilation, hashing,
file watching, and polling.

See [compatibility](docs/compatibility.md) for the supported features and
remaining differences, and [development](docs/development.md) for build and
test instructions.

## Security

A Node-API addon is native executable code. Loading one gives it the same
access to memory, files, and system resources as the Python process. Load
only addons you trust. Pynapil does not provide a sandbox.

## License

MIT. The vendored Node-API and libuv headers remain under their original licenses.

## Finding installed bindings

```python
from pynapil import dlopen, find_binding

addon = dlopen(find_binding("@napi-rs/canvas"))
```

Pass `cwd` to resolve relative to a project directory and `binding_name` to
select a named binary. The resolver searches installed npm, pnpm and Yarn
node_modules packages without executing JavaScript or downloading anything.
Yarn Plug'n'Play is not supported. Missing or ambiguous bindings raise an
exception. The native exports may differ from the package's JavaScript API.

## Python entry points in npm packages

Packages can opt into Python support using a Pynapil-specific manifest field:

```json
{
  "name": "@example/image",
  "python": {
    "main": "./python/__init__.py",
    "exports": {
      "./filters": "./python/filters.py"
    }
  }
}
```

```python
from pynapil import require

image = require("@example/image")
filters = require("@example/image/filters")
```

Install the npm package with your usual package manager. Pass `cwd` to
resolve from another project. Python entry points must be package-relative
.py files. Relative Python imports are supported, and entry points are
cached by canonical path. Without a Python root entry point, require falls
back to native binding discovery. Unlisted subpaths are rejected.

This convention does not execute JavaScript or install Python dependencies.
Only require trusted packages: Python wrappers and native addons execute
with the current process privileges.

Maintainers: see [release instructions](docs/releases.md) for validation and PyPI publishing.
