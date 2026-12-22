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

## Continuous integration

Regular CI uses four explicit jobs:

- Ubuntu with CPython 3.12 and 3.15.
- macOS with CPython 3.14.
- Windows with CPython 3.14.

Every job checks Rust and Python formatting, runs Python linting, builds and
installs the package, and runs the full fixture suite. Native package tests run on Ubuntu with Python 3.12
and on both macOS and Windows with Python 3.14. Ubuntu with Python 3.12 also
checks wheel and source distribution metadata and rebuilds a wheel from the sdist.

New pushes cancel older regular CI runs for the same branch or pull request.
Changes limited to `docs/` and Markdown files skip regular CI. Accompanying
code, test, packaging, or workflow changes still trigger it. Required status
checks must account for documentation-only workflows being skipped.

Regular CI caches pip downloads and Cargo dependencies and build artifacts.
Rust cache keys separate runner OS, architecture, and Python version, and also
include the Rust compiler and Cargo manifests. Cache restores do not skip
formatting, linting, builds, or tests.

Release validation covers every distributed wheel on its matching platform and
Python version. The smaller regular CI matrix does not change release checks.
See [release instructions](releases.md) for the full matrix.

## Native package tests

Fetch pinned native binaries and run all package integration tests available on
the current platform:

```sh
python scripts/test_addons.py /tmp/pynapil-addons --test
```

Use a fresh temporary directory for each run. The script supports Linux x86_64
and aarch64, macOS x86_64 and arm64, and Windows x86_64. It checks npm archive
integrity, downloads exact versions, and fails if an expected binary is absent.
It does not execute npm installation scripts or require Node.js. The tests load
the native exports directly. They do not run the packages' JavaScript wrappers.
The package suite covers addons with runnable examples. WebviewJS remains an
interactive example rather than a CI GUI test. Windows excludes the sharp fixture. CI runs the complete
configured set rather than making failures optional.

The C fixtures on Windows require LLVM, a Visual Studio developer shell, and
the Windows SDK. They link to a generated import library with delay imports from
`node.exe`, without linking Node.js itself.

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
ruff format python tests examples scripts
```

Do not format or otherwise modify the upstream headers under `vendor/node-api` or `vendor/libuv`.

The ABI export inventory test preprocesses the public headers at version 10
and verifies that each declared function can be resolved in the compiled
extension.

When adding support for a new feature, write a C fixture using the upstream
headers, then exercise it through Python. Test nontrivial error and ownership
paths as well as successful calls. Where practical, compare behavior with
Node.js running the same fixture.

## Distribution validation

```sh
python -m pip install maturin twine packaging
maturin build --release --locked --strip --out dist
maturin sdist --out dist
python scripts/check_dist.py dist
python -m twine check --strict dist/*
python -m pip wheel --no-deps --wheel-dir rebuilt dist/*.tar.gz
```

Use a clean virtual environment to install the resulting wheel before running
the tests. Do not use an editable installation for release validation. Lifecycle
regressions run in subprocesses with ten-second deadlines. On Unix, fixture
undefined-behavior checks can also be run with `CC='clang -fsanitize=undefined
-fno-sanitize-recover=all'`. This instruments the C fixtures, not Rust or external
addon binaries.

See [release instructions](releases.md) for the wheel matrix and trusted publisher.
