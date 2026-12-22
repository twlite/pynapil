# 🍍 Pynapil

**Load native Node-API addons directly in Python.**

Pynapil (Python Node-API Loader, pronounced "pineapple") is a CPython extension
written in Rust. It implements the Node-API C ABI so that existing `.node`
binaries can be loaded and called from Python without recompiling the addon.

No Node.js process, JavaScript engine, or separate libuv installation is needed.
Native functions, classes, callbacks, buffers, and promises are exposed as
Python objects.

[PyPI](https://pypi.org/project/pynapil/) ·
[Python API](https://github.com/twlite/pynapil/blob/main/docs/python-api.md) ·
[Compatibility](https://github.com/twlite/pynapil/blob/main/docs/compatibility.md) ·
[Examples](https://github.com/twlite/pynapil/tree/main/examples)

## Installation

```sh
python -m pip install pynapil
```

Pynapil is experimental and requires CPython 3.12 or later. The initial
`0.0.0` release is a preview; prebuilt wheels are not yet available for every
platform. If a wheel is not available for your system and Python version, see
[building from source](#building-from-source).

## Quick start

Install an npm package that ships a Node-API native binding. For example,
[@node-rs/xxhash](https://www.npmjs.com/package/@node-rs/xxhash):

```sh
npm install @node-rs/xxhash
```

Load its native binding from Python, from the same directory:

```python
from pynapil import dlopen, find_binding

xxhash = dlopen(find_binding("@node-rs/xxhash"))

print(f"{xxhash.xxh64(b'hello world'):016x}")
```

`find_binding()` locates the binary matching your platform and architecture.
`dlopen()` loads it and returns the addon's native exports. Functions and
classes can be called directly, and properties are accessible as Python
attributes or items.

You can also load a binary directly:

```python
addon = dlopen("./addon.node")
```

The npm command is only used to obtain the native addon. Node.js is not needed
when running the Python script. Addons execute native code with your process's
privileges, so only load binaries you trust.

## Drawing a canvas

The native binding for [@napi-rs/canvas](https://github.com/Brooooooklyn/canvas)
exposes `CanvasElement` directly. Its JavaScript wrapper's `createCanvas()`
helper is not part of the native exports.

```sh
npm install @napi-rs/canvas
```

```python
from pathlib import Path
from pynapil import dlopen, find_binding

mod = dlopen(find_binding("@napi-rs/canvas"))

canvas = mod.CanvasElement(640, 480)
ctx = canvas.getContext("2d")

ctx.fillStyle = "#ffcc33"
ctx.fillRect(0, 0, 640, 480)

Path("canvas.png").write_bytes(bytes(canvas.encodeSync("png")))
```

Native buffers and typed arrays implement the Python buffer protocol. You can
copy the data using `bytes()` or access its underlying memory using
`memoryview()`.

```python
pixels = ctx.getImageData(0, 0, 1, 1)
assert list(memoryview(pixels.data)) == [255, 204, 51, 255]
```

The full [canvas example](https://github.com/twlite/pynapil/blob/main/examples/canvas.py)
draws the scene below using Python calls to `@napi-rs/canvas` through Pynapil.
It uses gradients, paths, and text, then encodes the result as `canvas.png`.
See [running the examples](#examples) to generate it yourself.

![Canvas example output: a purple ringed planet above mountains and a star field](https://raw.githubusercontent.com/twlite/pynapil/main/examples/canvas.png)

## Async functions and callbacks

Native promises can be awaited using asyncio, or resolved synchronously using
`.result(timeout=...)`.

```python
import asyncio

async def save_canvas():
    png = await canvas.encode("png")
    Path("canvas.png").write_bytes(bytes(png))

asyncio.run(save_canvas())
```

Python callables can also be passed to native functions. For callbacks that
are not associated with a promise, call `poll()` on the addon's owner thread
to dispatch pending work and drive Pynapil's libuv-compatible event loop.

Load and call addons on the same Python thread, preferably the main thread.
Pynapil does not automatically keep the Python process alive while native
handles are active. GUI applications must also finish their toolkit's close
lifecycle before stopping the pump.

See the [Python API](https://github.com/twlite/pynapil/blob/main/docs/python-api.md)
for callbacks, promises, memory ownership, abort signals, and scheduling.

## Examples

The repository includes examples using existing precompiled Node-API addons.
No addon-specific Python extension needs to be compiled.

| Example                                                                                  | Native package       | What it does                                                          |
| ---------------------------------------------------------------------------------------- | -------------------- | --------------------------------------------------------------------- |
| [Canvas](https://github.com/twlite/pynapil/blob/main/examples/canvas.py)                 | `@napi-rs/canvas`    | Draw and export an image                                              |
| [Webview](https://github.com/twlite/pynapil/blob/main/examples/webview.py)               | `@webviewjs/webview` | Open a native desktop window with bidirectional JavaScript/Python IPC |
| [TypeScript](https://github.com/twlite/pynapil/blob/main/examples/swc.py)                | `@swc/core`          | Transpile TypeScript asynchronously                                   |
| [Hashing](https://github.com/twlite/pynapil/blob/main/examples/hash.py)                  | `@node-rs/xxhash`    | Hash a file                                                           |
| [Password hashing](https://github.com/twlite/pynapil/blob/main/examples/bcrypt.py)       | `@node-rs/bcrypt`    | Hash and verify passwords asynchronously                              |
| [Image metadata](https://github.com/twlite/pynapil/blob/main/examples/image_metadata.py) | `sharp`              | Read image metadata through a native callback                         |
| [Vectorization](https://github.com/twlite/pynapil/blob/main/examples/vectorizer.py)      | `@neplex/vectorizer` | Trace an image to SVG with optional cancellation                      |

To run the examples, install Pynapil, then run the following from a checkout
of the repository:

```sh
cd examples
pnpm install
python canvas.py
python webview.py
```

Some addons have their own system library and platform requirements.

## Resolving npm packages

Pynapil resolves bindings installed by npm, pnpm, and Yarn using
`node_modules`. Yarn Plug'n'Play is not supported.

```python
binding = find_binding("@napi-rs/canvas", cwd="./my-project")
addon = dlopen(binding)
```

Use `binding_name` to select a specific binary when a package contains
multiple bindings. Missing or ambiguous matches raise an exception.

### Python entry points

Packages can provide their own Python wrappers by declaring a Pynapil-specific
`python` field in `package.json`:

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

Once the npm package is installed, its Python entry points can be imported
using `require()`:

```python
from pynapil import require

image = require("@example/image")
filters = require("@example/image/filters")
```

Python entry points must be package-relative `.py` files. Relative imports
are supported and modules are cached by canonical path. If no Python root
entry point is defined, `require()` falls back to native binding discovery.
Undeclared subpaths are rejected.

This convention does not execute JavaScript or install Python dependencies.

## Compatibility

Pynapil exports all 155 stable C ABI symbols declared by Node-API version 10.
It implements Python-backed values, native functions and classes, references,
handle scopes, exceptions, buffers, typed arrays, promises, async work,
thread-safe functions, and environment lifecycle hooks.

It also implements a subset of the libuv ABI, including timers, async
notifications, worker requests, descriptor or socket readiness, and handle
lifecycle, without linking or loading libuv itself.

Exporting a symbol does not guarantee that its behavior matches Node.js
in every case. Pynapil does not execute JavaScript, provide Node.js's standard
library, or implement V8 internals. Addons that depend on those features or
on JavaScript package wrappers may be incompatible.

Integration tests cover native bindings for canvas, xxHash, bcrypt, SWC,
SerialPort, Parcel watcher, sharp, and Vectorizer. See the
[compatibility document](https://github.com/twlite/pynapil/blob/main/docs/compatibility.md)
for tested versions, platform differences, and known limitations.

### Platform targets

The release workflow targets version-specific CPython 3.12, 3.13, 3.14, and
3.15 wheels for the following platforms:

| OS                  | Architectures   |
| ------------------- | --------------- |
| Linux (glibc 2.28+) | x86_64, aarch64 |
| macOS (11+)         | x86_64, arm64   |
| Windows             | x86_64          |

These are intended release targets, not a guarantee that every wheel has been
published or verified. Check the
[available files on PyPI](https://pypi.org/project/pynapil/#files)
for the current release.

Free-threaded CPython, PyPy, and subinterpreters are unsupported. Native addons
must match the platform, architecture, and system ABI of the Python process.

## Building from source

Source builds require CPython 3.12 or later, Rust 1.85 or later, a platform C
toolchain, and LLVM's libclang.

```sh
git clone https://github.com/twlite/pynapil.git
cd pynapil
python -m pip install .
```

Run the test suite:

```sh
python -X faulthandler -m unittest discover -s tests -v
```

See the [development guide](https://github.com/twlite/pynapil/blob/main/docs/development.md)
for platform setup and real addon integration tests.

## Documentation

- [Python API](https://github.com/twlite/pynapil/blob/main/docs/python-api.md)
- [Compatibility and limitations](https://github.com/twlite/pynapil/blob/main/docs/compatibility.md)
- [Architecture](https://github.com/twlite/pynapil/blob/main/docs/architecture.md)
- [Development](https://github.com/twlite/pynapil/blob/main/docs/development.md)
- [Releasing](https://github.com/twlite/pynapil/blob/main/docs/releases.md)

## Security

Pynapil is not a sandbox. Native addons and Python entry points run with the
same privileges as the Python process and can access its memory, files, and
system resources. Only load code you trust.

See [SECURITY.md](https://github.com/twlite/pynapil/blob/main/SECURITY.md)
for vulnerability reporting.

## License

[MIT](https://github.com/twlite/pynapil/blob/main/LICENSE).
The vendored Node-API and libuv headers retain their original licenses.
See [third-party notices](https://github.com/twlite/pynapil/blob/main/THIRD_PARTY_NOTICES.txt)
for dependency license information.
