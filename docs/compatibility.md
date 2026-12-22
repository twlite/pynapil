# Compatibility

## Native ABI

The public headers are taken from Node.js v24.22.1
(`ce7aaf1cee78b8cf0ce17364260535c418d3ed26`). Pynapil exports the 155 stable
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
| libuv | Native loop emulation, timers, async notifications, work requests, file descriptor polling |
| Script execution | Unsupported; `napi_run_script()` returns `napi_cannot_run_js` |

## Tested native packages

The integration tests fetch the Linux x86-64 GNU binaries below from npm and
load the `.node` files directly, without running their JavaScript wrappers.

| Package | Version | Tested behavior |
| --- | --- | --- |
| `@napi-rs/canvas-linux-x64-gnu` | 1.2.1 | Canvas and 2D context, drawing, pixel data, sync and async PNG encoding |
| `@node-rs/xxhash-linux-x64-gnu` | 1.7.8 | Hashing byte buffers to Number and BigInt |
| `@node-rs/bcrypt-linux-x64-gnu` | 2.0.0 | Sync and async password hashing and verification |
| `@swc/core-linux-x64-gnu` | 1.16.32 | Sync and concurrent async TypeScript transformation |
| `@serialport/bindings-cpp` | 13.0.1 | Native `Poller` on a Unix pseudoterminal |
| `@parcel/watcher-linux-x64-glibc` | 2.6.0 | Filesystem snapshots, event diffs, live subscription and unsubscription |
| `@img/sharp-linux-x64` | 0.35.6 | Async PNG metadata extraction using its libvips dependency |
| `@neplex/vectorizer-linux-x64-gnu` | 0.1.0 | Sync and async image tracing, optimization, streamed SVG callbacks, queued cancellation |

Regular CI tests Ubuntu on CPython 3.12 and 3.15, and macOS and Windows on
CPython 3.14. Release validation tests every distributed wheel on CPython 3.12
through 3.15 across all release platforms.
Local pre-release validation also covers macOS arm64. A configured CI target is
not proof that its current run has passed; inspect the workflow results before
releasing. Free-threaded CPython and subinterpreters are unsupported.

The Windows loader supports dynamic symbol lookups from the process executable
(such as napi-rs) and RVA-based delay imports from `node.exe`, `node.dll`, and
`libnode.dll`. Ordinary static imports from those modules, ordinal imports,
and calls made by an addon during DLL initialization before import redirection
are unsupported.

## Differences from Node.js

Pynapil represents JavaScript-like values using Python. There is no full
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
- The Node version query reports Pynapil's version and release name, rather
  than claiming to be a Node.js runtime.
- Native libraries remain mapped for the process lifetime. Explicit unloading,
  shared interpreter state, and experimental Node-API
  functions are not supported.
- Cleanup hooks run before object and instance-data finalizers. An addon with an
  async cleanup hook must eventually remove its hook or shutdown will wait.

For these reasons, a library that imports only stable Node-API symbols may
still require behavior Pynapil does not provide.

## libuv

Pynapil provides its own native loop. It does not install, link, or dynamically
load libuv. The vendored headers are from libuv v1.51.0
(`5152db2cbfeb5582e9c27c5ea1dba2cd9e10759b`) and are used only to define the
public ABI.

Implemented functionality:

- Per-addon loops and `uv_default_loop()` during native callbacks.
- Standalone loops created with `uv_loop_init()` or `uv_loop_new()`.
- One-shot and repeating timers, async notifications, idle/prepare/check phases.
- `uv_poll_*` descriptor readiness using POSIX polling or Windows socket polling.
- `uv_queue_work()`, cancellation of queued requests, and owner-thread completion.
- Deferred close, handle references, loop liveness, walk, time and size queries.
- Native mutexes, reader/writer locks, condition variables, thread creation/join,
  thread-local keys, once, and common error helpers.

Managed loops run when Python calls `poll()` or awaits a native promise, including
unreferenced handles with pending events. Standalone loops can be driven using
`uv_run()`. Linux and supported BSD/macOS targets expose a pollable backend descriptor.
Windows does not. Standalone blocking scheduling and phase ordering have not
been exhaustively compared with libuv.

This is a subset, not a replacement for every libuv API. Native socket/pipe
creation, streams, filesystem requests and watchers, DNS, processes, signals,
semaphores, and other unimplemented libuv symbols are not provided. The
filesystem watcher package above uses its own native backend, not libuv
filesystem watchers. Addons that import unsupported symbols will fail to load.

The loop and handle storage is only for Pynapil's ABI functions. Do not pass
it to a separately linked libuv implementation or access its private fields.
Addons must close their own handles; pending close callbacks and work requests
are drained at shutdown. No loop is returned by `uv_default_loop()` outside a
Pynapil native callback.

## Reporting compatibility

Provide the exact addon package and version, platform, Python version, and a
minimal Python reproduction. When possible, include the equivalent operation
in Node.js and any difference in behavior.
