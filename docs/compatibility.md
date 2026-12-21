# Compatibility

## Native ABI

The public headers are taken from Node.js v24.22.1
(`ce7aaf1cee78b8cf0ce17364260535c418d3ed26`). Pineapple exports the 155 stable
Node-API version 10 function symbols, including the deprecated registration
entry point. The loader rejects addons explicitly requesting a newer version.
The export test checks the symbols against the preprocessed upstream headers.

The table describes implemented functionality. It does not certify exact Node.js
behavior or coverage of every upstream test.

| Area | Implementation |
| --- | --- |
| Module loading | Native dynamic loading, registration, per-addon environment, path and version queries |
| Primitives | Undefined, null, Boolean, Number, String, Symbol, BigInt, Date |
| Objects | Properties, indexed elements, arrays, descriptors, accessors, prototype lookup, classes, freeze and seal |
| Callbacks | Native functions, Python callbacks, new-target, callback data, nested calls |
| Errors | Pending exceptions, status information, error constructors, exception identity |
| Lifetime | Handle scopes, escaping, references, wrapping, external values, type tags, finalizers |
| Memory | Buffer, ArrayBuffer, typed arrays, DataView, native and external backing memory, detachment |
| Async | Deferred promises, worker pool, cancellation, callback scopes, thread-safe functions, Python context variables |
| Lifecycle | Instance data, cleanup hooks, async cleanup hooks |
| libuv | Real dynamically loaded libuv, per-addon event loop, nonblocking polling |
| Script execution | Unsupported; `napi_run_script()` returns `napi_cannot_run_js` |

## Tested native packages

The integration tests fetch the Linux x86-64 GNU binaries below from npm and
load the `.node` files directly, without running their JavaScript wrappers.

| Package | Version | Tested behavior |
| --- | --- | --- |
| `@napi-rs/canvas-linux-x64-gnu` | 1.2.1 | Canvas and 2D context, drawing, pixel data, sync and async PNG encoding |
| `@node-rs/xxhash-linux-x64-gnu` | 1.7.8 | Hashing byte buffers to Number and BigInt |
| `@node-rs/bcrypt-linux-x64-gnu` | 2.0.0 | Sync and async password hashing and verification |

Linux x86-64 with CPython 3.12 has been tested locally. The CI matrix is configured
for Linux and macOS on CPython 3.12, 3.13, and 3.14. Windows support is not
implemented. Windows addons need executable import and delay-load redirection,
not merely a different filename extension.

## Differences from Node.js

Pineapple represents JavaScript-like values using Python. There is no full
ECMAScript object model, script evaluator, module loader, Node standard library,
or V8 API. Built-in globals are limited to the Python-backed types and
operations implemented in the value model.

- Node-API coercion, descriptors, property enumeration, numeric precision,
  and prototype behavior have not been exhaustively compared with V8.
- Weak references and finalizers follow CPython reference counting and cyclic
  garbage collection. WeakMap does not have JavaScript's ephemeron GC semantics.
- Promise reactions are processed by the owner thread's Python queue. They do
  not implement the full ECMAScript promise or thenable resolution specification.
- Async contexts capture Python context variables, not Node's async_hooks
  resource graph. Thread-safe function ref/unref do not keep Python running
  after the main script exits.
- The Node version query reports Pineapple's version and release name, rather
  than claiming to be a Node.js runtime.
- Native libraries remain mapped for the process lifetime. Explicit unloading,
  shared interpreter state, Windows loader support, and experimental Node-API
  functions are not supported.
- Cleanup and finalization ordering may differ from Node.js. An addon with an
  async cleanup hook must eventually remove its hook or shutdown will wait.

For these reasons, a library that imports only stable Node-API symbols may
still require behavior Pineapple does not provide.

## libuv

Pineapple loads libuv dynamically if available. Install the system libuv
shared library, or specify its absolute path using `PINEAPPLE_LIBUV` before
loading an addon. On Debian or Ubuntu, install the appropriate `libuv1`
runtime package; on macOS, install libuv through Homebrew.

`napi_get_uv_event_loop()` returns a real initialized `uv_loop_t` for the addon.
`poll()` drives it using `UV_RUN_NOWAIT`. When libuv is missing, the function
returns `napi_generic_failure` rather than returning a fake pointer.

An addon that calls `uv_default_loop()` instead of querying its environment's
loop does not automatically receive Pineapple's loop. Addons are responsible for
closing their own libuv handles.

## Reporting compatibility

Provide the exact addon package and version, platform, Python version, and a
minimal Python reproduction. When possible, include the equivalent operation
in Node.js and any difference in behavior.
