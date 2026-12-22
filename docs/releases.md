# Releasing Pynapil

The release workflow builds and tests distributions before publishing them.
Manual runs only build and validate. Publication requires a pushed `v*` tag,
a matching Cargo version, successful validation, and the `pypi` environment.
Do not publish until the manual validation run has passed on every target.

## GitHub and PyPI configuration

Create a GitHub environment named `pypi` in `twlite/pynapil`. Configure required
reviewers and restrict deployment tags to `v*`. Protect release tags from changes
and deletion using repository rules. The environment must allow tag deployments,
not only the default branch.

The existing pending PyPI publisher must specify project `pynapil`, owner
`twlite`, repository `pynapil`, workflow filename `release.yml`, and environment
`pypi`. No PyPI token or manual bootstrap upload is needed. GitHub must allow
OIDC for the publishing job and the repository's third-party Actions. The
publishing job alone requests `id-token: write`.

See [PyPI's trusted publishing instructions](https://docs.pypi.org/trusted-publishers/using-a-publisher/).

## Targets and verification

Regular CI uses four jobs: Ubuntu with Python 3.12 and 3.15, macOS with Python
3.14, and Windows with Python 3.14. It skips documentation-only changes and
cancels obsolete runs after new pushes. Release runs keep the full matrix below,
including for documentation-only commits, and do not cancel an in-progress
release when another run starts.

The workflow builds separate CPython 3.12, 3.13, 3.14, and 3.15 wheels for:

- Linux x86_64 and aarch64 using native runners and manylinux_2_28 containers.
- macOS x86_64 and arm64, targeting macOS 11 or later.
- Windows x86_64.

It also builds one source distribution and rebuilds and tests a wheel from it.
Linux builds install libclang inside the build container. Maturin audits and
repairs Linux wheels. macOS uses delocate; Windows uses delvewheel. Build tools
and vendored headers are not runtime dependencies. Native addons can have their
own system library requirements, such as libvips or platform webview libraries.

Build jobs cache pip downloads and Rust dependencies. Native macOS and Windows
build caches separate targets and Python versions. Linux manylinux builds use
Maturin's container-aware sccache support. The sdist rebuild uses a persistent
Cargo target directory so its dependency artifacts can be cached. Distribution
artifacts and verification results are not reused as build caches.

Every wheel is installed in a fresh virtual environment on its matching runner
and Python version. The fixture suite runs against the installed package.
Package integration runs once per release on Linux x86_64, Windows x86_64, and
macOS arm64. Missing configured fixtures fail the job. Windows currently tests
the five packages with supported fixtures; the sharp fixture runs on Unix.
Addon integration is limited to packages with runnable examples. WebviewJS
remains an interactive example.

Windows arm64 and musllinux are deferred until native runner verification and
maintained addon fixtures are available. Their absence does not imply that a
source build is supported on those targets.

The extension does not support `abi3`: its context-variable C APIs, tuple macros,
GIL checks, and interpreter checks require the version-specific CPython API.
Free-threaded builds and subinterpreters are unsupported.

## Preparing a release

1. Update `Cargo.toml` and `Cargo.lock` together. Run
   `python scripts/update_licenses.py` after changing dependencies. Python metadata takes its version
   from Cargo. Update compatibility documentation for any behavior changes.
2. Run the checks in [development](development.md) and review the release diff.
3. Commit the changes and run `release.yml` manually on the intended commit.
4. Review every build and validation result, native dependency audit, artifact
   filename, and package metadata. A manual run cannot publish.
5. As a separate authorized action, create and push `v0.1.0` for version `0.1.0`.
   Approve deployment in the `pypi` environment after validation succeeds.

Publication uploads the validated wheels and sdist together. Artifact names are
unique per target and interpreter. Validation requires exactly the expected 20
wheels, one sdist, and matching versions. A tag/version mismatch fails before
building. No pull request, branch push, or manual dispatch can publish.

## Failed publication

PyPI uploads are not atomic. The workflow rejects an existing version, does not
skip existing files, serializes runs for a tag, and only publishes on the first
run attempt. Rerunning jobs cannot upload a partial or different release over an
existing version. Build and verification jobs can still be rerun for diagnosis.

If publication fails, inspect PyPI before taking action. If any files were
uploaded, do not move the tag or replace those files. Prepare a corrected patch
version and a new tag after reviewing the failure. If nothing was uploaded,
resolve the cause and arrange a separately reviewed publication attempt; do not
remove the rerun guard casually.
