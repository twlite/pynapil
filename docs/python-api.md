# Python API

## Loading

`dlopen(path)` accepts a string or a path-like object. The path is resolved to
an absolute canonical path. The first load invokes the addon's registration
function and subsequent loads return the same exports object.

The addon must be compiled for the platform, architecture, and native system
ABI of the running Python interpreter. The loader supports the standard
`napi_register_module_v1` entry point and legacy `napi_module_register`.

A missing dependency, unsupported requested Node-API version, or missing
registration function raises `ImportError`. File resolution may raise standard
Python filesystem exceptions.

```python
from pynapil import dlopen

addon = dlopen("./example.node")
assert dlopen("./example.node") is addon
```

Addons belong to the thread which loads them. Load and call them on that thread,
and dispatch async results there. Subinterpreters are not supported. Native
libraries are not unloaded during the lifetime of the Python process.

## Values

| Python value | Native view |
| --- | --- |
| `undefined` | JavaScript undefined |
| `None` | null |
| `bool` | Boolean |
| `int`, `float` | Number |
| `BigInt` | BigInt |
| `str` | String |
| `Symbol` | Symbol |
| `dict` | Object |
| `list`, `tuple` | Array |
| `bytes`, `bytearray`, `memoryview` | Buffer (copied) |
| Python callable | Function |
| Native `Object`, `Array` and other returned wrappers | Existing native value |

`BigInt` inherits from `int`; use it explicitly for integers that should have the
Node-API BigInt type. Ordinary Python integers are Number values as far as
the ABI is concerned, and native number conversion can lose precision.

```python
from pynapil import BigInt, undefined

assert addon.echo(undefined) is undefined
assert addon.echo(None) is None
assert addon.echo(BigInt(2**80)) == 2**80
```

Python containers are recursively converted on entry. They are not live views of
the original container. A native object returned by an addon retains its
identity and may be passed back into native functions.

## Objects and classes

Read, write, and call members using attribute or item notation.

```python
counter = addon.Counter(7)
counter.value = 10
assert counter.get() == 10
assert counter["value"] == 10
```

Missing attributes raise `AttributeError`, and missing items raise `KeyError`.
An existing property with the undefined value returns the `undefined` singleton.
Property descriptors, accessors, prototype lookup, and native class
constructors are represented in the Python value model. An ordinary function
export is called with its containing object as its native receiver.

Native exceptions raise Python exceptions. Error, TypeError, RangeError, and
SyntaxError map to RuntimeError, TypeError, ValueError, and SyntaxError,
respectively. A native error code is available as the exception's `code`
attribute if the addon supplied one.

## Callbacks

Python callables can be passed to native functions. They receive the arguments
provided by `napi_call_function` without a separate JavaScript `this` argument.

```python
result = addon.callPython(lambda value: value * 2, 21)
assert result == 42
```

Exceptions raised by a Python callback are passed through the pending-exception
mechanism and re-raised as the original Python exception if the addon does not
handle them.

## Buffers and typed arrays

Native Buffer, ArrayBuffer, TypedArray, and DataView values hold the backing
storage alive. Read bytes with `bytes(value)` or access the shared bytes using
`memoryview(value)`. Typed arrays use the matching Python memoryview format
where available. Float16 currently exposes its underlying bytes.

```python
data = addon.makeBuffer()
view = memoryview(data)
view[0] = 42
```

An exported Python memoryview keeps native backing memory alive even if its
original wrapper is collected. Detaching an ArrayBuffer prevents new views
from accessing its memory; existing Python memoryviews cannot be revoked and
retain the storage until released.

Input Python bytes-like values are copied into a native Buffer. A noncontiguous
memoryview is rejected. Mutations to that Buffer do not modify the original
Python object.

## Promises and scheduling

Native promises are instances of `pynapil.Promise`. Await them directly in
asyncio or call `result(timeout=None)` to block the calling thread while pumping
Pynapil's queue.

```python
value = addon.compute().result(timeout=5)

async def compute():
    return await addon.compute()
```

Promise rejections raise Python exceptions. If an addon rejects with a value
that is not an exception, it is wrapped in RuntimeError. Promise wrappers
also implement `then()` and `catch()`.

If an addon sends callbacks outside of a promise, call `poll()` periodically
from the owner thread. It runs pending native completions, thread-safe function
callbacks, and promise reactions. The built-in libuv-compatible loop is driven in
nonblocking mode as part of polling.

```python
from pynapil import poll

dispatched = poll(limit=256)
```

The return value counts dispatched queue tasks and promise reactions; it does
not count individual libuv callbacks. No background thread calls Python
functions directly.

## Abort signals

Use `AbortController` when an addon accepts an `AbortSignal`. The signal is a
native-visible object with `aborted`, `reason`, `onabort`, `addEventListener()`,
`removeEventListener()`, and `throwIfAborted()`. Calling `abort(reason)` updates
the signal and dispatches its abort handlers once, on the owner thread.

```python
import asyncio

from pynapil import AbortController, dlopen

vectorizer = dlopen("vectorizer.node")

async def trace(data):
    controller = AbortController()
    controller.signal.throwIfAborted()
    pending = vectorizer.vectorize(data, vectorizer.Preset.Poster, controller.signal)
    timer = asyncio.get_running_loop().call_later(0.1, controller.abort)
    try:
        return await pending
    finally:
        timer.cancel()
```

Cancellation depends on the addon. Node-API can cancel work before it starts,
but cannot interrupt arbitrary native code. The published Vectorizer 0.1.0
addon rejects cancelled queued work with a RuntimeError whose `name` is
`"AbortError"` and `code` is `"Cancelled"`. It ignores already-aborted signals,
so call `signal.throwIfAborted()` before submitting work when needed.

The default abort reason is a Python `AbortError`. The signal is not a complete
DOM EventTarget implementation. It supports abort listeners and the `once`
option; dispatch from a different thread and automatic cancellation of Python
asyncio tasks are not supported.

At shutdown, unresolved native promises are rejected with `RuntimeError` and
native functions stop accepting calls. Cancelling an asyncio task waiting on a
native promise only cancels that waiter. It does not free the native request or
cancel work already executing. The request retains its inputs until completion.
Use an addon's explicit cancellation API when one is available.
