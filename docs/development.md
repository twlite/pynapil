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
python -X faulthandler -m unittest discover -s tests -p test_packages.py -v
```

For a quick manual canvas test:

```sh
python examples/canvas.py /tmp/pineapple-addons/canvas/package/skia.linux-x64-gnu.node
```

## libuv tests

Install the libuv runtime and development headers, then set the header
directory for the timer fixture.

```sh
PINEAPPLE_UV_INCLUDE=/usr/include python -m unittest discover -s tests -v
```

Set `PINEAPPLE_LIBUV` to the path of an alternate libuv shared library if the
default system library is not available.

## Style

```sh
clang-format -i native/*.hpp native/*.cpp tests/*.c
ruff format setup.py src tests examples
```

Do not format or otherwise modify the upstream headers under `vendor/node-api`.

The ABI export inventory test preprocesses the public headers at version 10
and verifies that each declared function can be resolved in the compiled
extension.

When adding support for a new feature, write a C fixture using the upstream
headers, then exercise it through Python. Test nontrivial error and ownership
paths as well as successful calls. Where practical, compare behavior with
Node.js running the same fixture.
