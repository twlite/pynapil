# Development

Build and install a local copy with CPython 3.12 or later, Rust 1.85 or later,
and LLVM's libclang. Maturin builds the extension and packages it with the
Python value model.

```sh
python -m pip install -e .
python -X faulthandler -m unittest discover -s tests -v
```

On Linux, install the distribution's libclang development package and a C
compiler for the test fixtures. On macOS, use Xcode's clang and SDK. On Windows,
use LLVM and a Visual Studio developer shell with the Windows SDK. Set
`LIBCLANG_PATH` if bindgen cannot locate libclang.

Build a wheel locally with:

```sh
python -m pip install maturin
maturin build --release
```

The tests compile C fixtures against the vendored headers into a temporary
directory. They exercise the real ABI, not Python mocks. Tests do not require
Node.js.

## Native package tests

On Linux x86-64 with glibc or Windows x64, Node's npm command is useful to download the pinned
native binaries. npm is only used to retrieve the fixtures. Pynapil itself
does not need Node.js.

```sh
bash scripts/download-test-addons.sh /tmp/pynapil-addons

PYNAPIL_CANVAS_ADDON=/tmp/pynapil-addons/canvas/package/skia.linux-x64-gnu.node \
PYNAPIL_XXHASH_ADDON=/tmp/pynapil-addons/xxhash/package/xxhash.linux-x64-gnu.node \
PYNAPIL_BCRYPT_ADDON=/tmp/pynapil-addons/bcrypt/package/bcrypt.linux-x64-gnu.node \
PYNAPIL_SWC_ADDON=/tmp/pynapil-addons/swc/package/swc.linux-x64-gnu.node \
PYNAPIL_SERIALPORT_ADDON=/tmp/pynapil-addons/serialport/package/prebuilds/linux-x64/@serialport+bindings-cpp.glibc.node \
PYNAPIL_WATCHER_ADDON=/tmp/pynapil-addons/watcher/package/watcher.node \
PYNAPIL_SHARP_ADDON=/tmp/pynapil-addons/sharp/package/lib/sharp-linux-x64-0.35.6.node \
PYNAPIL_VECTOR_ADDON=/tmp/pynapil-addons/vectorizer/package/vectorizer.linux-x64-gnu.node \
LD_LIBRARY_PATH=/tmp/pynapil-addons/vips/package/lib \
python -X faulthandler -m unittest discover -s tests -p test_packages.py -v
```

On Windows, the script selects Windows x64 packages. See the package CI job
for their environment variables. The fixtures link against a generated import
library with delay imports from `node.exe` rather than linking Node.js itself.

For a quick manual canvas test:

```sh
python examples/canvas.py /tmp/pynapil-addons/canvas/package/skia.linux-x64-gnu.node
```

## Native loop tests

The C fixtures build against the vendored libuv headers without linking libuv.
They exercise repeat timers, cross-thread coalescing, close callbacks, work
requests and cancellation, file descriptor readiness, lifecycle phases, and
standalone loops. No libuv installation or environment configuration is needed.

```sh
python -m unittest discover -s tests -p test_napi.py -v
```

Additional runnable examples are in [examples](../examples/).

## Style

```sh
cargo fmt --all
ruff format python tests examples
```

Do not format or otherwise modify the upstream headers under `vendor/node-api` or `vendor/libuv`.

The ABI export inventory test preprocesses the public headers at version 10
and verifies that each declared function can be resolved in the compiled
extension.

When adding support for a new feature, write a C fixture using the upstream
headers, then exercise it through Python. Test nontrivial error and ownership
paths as well as successful calls. Where practical, compare behavior with
Node.js running the same fixture.
