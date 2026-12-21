# Architecture

Pineapple contains a CPython extension, a value model written in Python, and a
small public package API. The extension is loaded with global symbol visibility
before any native addon is opened. Native addons link their unresolved
Node-API imports against that extension through the operating system loader.

## Environments and handles

Each addon has an environment containing its module path, owner-thread
identity, handle scopes, pending exception, global object, cleanup hooks, and
instance data. A `napi_value` is an opaque process-unique token. Its associated
Python object is held by an active scope and indexed by its environment.

Entry to an addon creates an implicit scope. Explicit and escapable scopes
are nested within it. Closing a scope removes its tokens before releasing
Python references, so a finalizer that reenters the host cannot access a
closed handle. An escaped handle is a new token held by the parent scope. Undefined, null,
and booleans use stable environment-local singleton tokens.

References own a Python object while their count is nonzero. When the count
is zero a Python weak reference allows collection. Finalizers attach to
objects using weak references or run when an external backing store is
released.

## Values and calls

Simple values use CPython's native types. Objects, arrays, descriptors,
symbols, dates, promise wrappers, and native functions are implemented in
`src/pineapple/_model.py`. A native function holds a capsule containing the
environment, C callback pointer, and its callback data.

On a Python call, the runtime creates an entry frame and converts the
receiver and arguments into Node-API handles. The callback returns an
opaque handle, which is resolved to an owned Python reference before the
frame is closed. A pending exception instead becomes a Python exception.

Native memory is held by a CPython extension type which implements the buffer
protocol. ArrayBuffer, Buffer, and typed array wrappers retain the backing
object, and Python memoryviews retain it independently of the wrappers.

## Asynchronous work

A worker pool runs execute callbacks without the Python GIL. Completion
callbacks are queued for the loading thread. Thread-safe functions use
bounded or unbounded queues, thread counts, and explicit release and abort
operations. They dispatch callbacks only on the owner thread.

Python context variables are captured for async completion and thread-safe
function callbacks. A promise is settled on the owner thread, and its Python
awaitable polls while yielding control to asyncio.

## Native loop

The native loop exports a subset of libuv's public C ABI. The addon owns the
memory for its handles and requests; Pineapple stores scheduling and lifecycle
state separately in a registry keyed by their addresses. Public handle fields
are initialized in the addon-owned storage. The vendored libuv headers define
the sizes and signatures; no libuv implementation is linked or loaded.

Each addon receives a loop from `napi_get_uv_event_loop()`. During an addon
callback, `uv_default_loop()` resolves to the same environment-local loop. Timers
use a monotonic clock. Async notifications coalesce until dispatched, and
libuv work requests share the native worker pool with Node-API async work.
File descriptors are sampled with POSIX `poll()` without blocking Python.

Registry locks protect cross-thread signals and work state. All callbacks run
outside registry locks, and managed loops are driven on the owner thread by
Python's polling entry point. Close callbacks are deferred until the close
phase; handles already marked closing cannot receive more notifications.

## Source references

Node.js defines the public ABI in its
[Node-API headers](https://github.com/nodejs/node/tree/v24.22.1/src).

The organization of the native implementation and life cycle were informed
by [Tuki](https://github.com/tukijs/tuki/tree/main/extensions/napi) and
[Deno](https://github.com/denoland/deno/tree/main/ext/napi). Pineapple uses
CPython objects rather than LibJS or V8 handles. The implementation is
independent; only the public [Node.js](https://github.com/nodejs/node/tree/v24.22.1/src) and
[libuv](https://github.com/libuv/libuv/tree/v1.51.0/include) headers are vendored.
