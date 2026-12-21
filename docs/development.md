# Development

Build and install a local copy with a current CPython and C++17 toolchain.

```sh
python -m pip install -e .
python -X faulthandler -m unittest discover -s tests -v
```

If the default C++ compiler recorded by your Python distribution is not
installed, set `CC` and `CXX` explicitly, for example:

```sh
CC=gcc CXX=g++ python -m pip install -e .
```

The tests compile C fixtures against the vendored headers into a temporary
directory. They exercise the real ABI, not Python mocks. Tests do not require
Node.js.

## Native package tests

On Linux x86-64 with glibc, Node's npm command is useful to download the pinned
native binaries. npm is only used to retrieve the fixtures. Pineapple itself
does not need Node.js.

```sh
bash scripts/download-test-addons.sh /tmp/pineapple-addons

PINEAPPLE_CANVAS_ADDON=/tmp/pineapple-addons/canvas/package/skia.linux-x64-gnu.node \
PINEAPPLE_XXHASH_ADDON=/tmp/pineapple-addons/xxhash/package/xxhash.linux-x64-gnu.node \
PINEAPPLE_BCRYPT_ADDON=/tmp/pineapple-addons/bcrypt/package/bcrypt.linux-x64-gnu.node \
PINEAPPLE_SWC_ADDON=/tmp/pineapple-addons/swc/package/swc.linux-x64-gnu.node \
PINEAPPLE_SERIALPORT_ADDON=/tmp/pineapple-addons/serialport/package/prebuilds/linux-x64/@serialport+bindings-cpp.glibc.node \
PINEAPPLE_WATCHER_ADDON=/tmp/pineapple-addons/watcher/package/watcher.node \
PINEAPPLE_SHARP_ADDON=/tmp/pineapple-addons/sharp/package/lib/sharp-linux-x64-0.35.6.node \
PINEAPPLE_VECTOR_ADDON=/tmp/pineapple-addons/vectorizer/package/vectorizer.linux-x64-gnu.node \
LD_LIBRARY_PATH=/tmp/pineapple-addons/vips/package/lib \
python -X faulthandler -m unittest discover -s tests -p test_packages.py -v
```

For a quick manual canvas test:

```sh
python examples/canvas.py /tmp/pineapple-addons/canvas/package/skia.linux-x64-gnu.node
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
clang-format -i native/*.hpp native/*.cpp tests/*.c
ruff format setup.py src tests examples
```

Do not format or otherwise modify the upstream headers under `vendor/node-api` or `vendor/libuv`.

The ABI export inventory test preprocesses the public headers at version 10
and verifies that each declared function can be resolved in the compiled
extension.

When adding support for a new feature, write a C fixture using the upstream
headers, then exercise it through Python. Test nontrivial error and ownership
paths as well as successful calls. Where practical, compare behavior with
Node.js running the same fixture.
