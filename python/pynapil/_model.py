from __future__ import annotations

import asyncio
import math
import threading
import time
from collections import deque
from dataclasses import dataclass


class _Undefined:
    def __repr__(self):
        return "undefined"

    def __bool__(self):
        return False


undefined = _Undefined()


class BigInt(int):
    """An integer passed to addons as a JavaScript BigInt."""


class Symbol:
    def __init__(self, description=undefined):
        self.description = description

    def __repr__(self):
        return f"Symbol({self.description})"


_symbols = {}


def _symbol_for(description):
    if description not in _symbols:
        _symbols[description] = Symbol(description)
    return _symbols[description]


@dataclass
class _Property:
    value: object = undefined
    getter: object = None
    setter: object = None
    attributes: int = 7


def _key(key):
    if isinstance(key, Symbol):
        return key
    if isinstance(key, bool):
        return "true" if key else "false"
    if isinstance(key, float) and math.isfinite(key) and key.is_integer():
        return str(int(key))
    if key is None:
        return "null"
    return str(key)


class Object:
    def __init__(self, prototype=None):
        object.__setattr__(self, "_properties", {})
        object.__setattr__(self, "_prototype", prototype)
        object.__setattr__(self, "_extensible", True)

    def _find(self, key):
        key = _key(key)
        if key in self._properties:
            return self._properties[key]
        if self._prototype is not None:
            return self._prototype._find(key)
        return None

    def _get(self, key):
        prop = self._find(key)
        if prop is None:
            return undefined
        if prop.getter is not None:
            return _call(prop.getter, self, ())
        return prop.value

    def _set(self, key, value):
        key = _key(key)
        prop = self._find(key)
        if prop is not None and prop.setter is not None:
            _call(prop.setter, self, (value,))
            return
        if prop is not None and not prop.attributes & 1:
            return
        if key not in self._properties:
            if not self._extensible:
                return
            self._properties[key] = _Property(value)
        else:
            self._properties[key].value = value

    def _define(self, key, value, getter, setter, attributes):
        key = _key(key)
        old = self._properties.get(key)
        if old is not None and not old.attributes & 4:
            raise TypeError(f"Cannot redefine property {key!r}")
        if old is None and not self._extensible:
            raise TypeError("Object is not extensible")
        self._properties[key] = _Property(value, getter, setter, attributes)

    def _delete(self, key):
        key = _key(key)
        prop = self._properties.get(key)
        if prop is not None and not prop.attributes & 4:
            return False
        self._properties.pop(key, None)
        return True

    def _keys(self, mode, filters, conversion):
        keys = []
        seen = set()
        current = self
        while current is not None:
            for key, prop in current._properties.items():
                if key in seen:
                    continue
                seen.add(key)
                if filters & 7 & ~prop.attributes:
                    continue
                if isinstance(key, Symbol):
                    if not filters & 16:
                        keys.append(key)
                elif not filters & 8:
                    if (
                        conversion == 0
                        and key.isdecimal()
                        and str(int(key)) == key
                        and int(key) < 2**32 - 1
                    ):
                        keys.append(int(key))
                    else:
                        keys.append(key)
            current = current._prototype if mode == 0 else None
        return Array.from_iterable(keys)

    def _seal(self, freeze):
        self._extensible = False
        for prop in self._properties.values():
            prop.attributes &= ~(5 if freeze and prop.getter is None else 4)

    def __getattr__(self, key):
        if key.startswith("_"):
            raise AttributeError(key)
        if self._find(key) is None:
            raise AttributeError(key)
        return self[key]

    def __setattr__(self, key, value):
        if key.startswith("_"):
            object.__setattr__(self, key, value)
        else:
            self._set(key, _convert(value))

    def __getitem__(self, key):
        if self._find(key) is None:
            raise KeyError(key)
        value = self._get(key)
        if isinstance(value, _NativeFunction) and not value._constructor:
            return _BoundFunction(value, self)
        return value

    def __setitem__(self, key, value):
        self._set(key, _convert(value))

    def __contains__(self, key):
        return self._find(key) is not None

    def __iter__(self):
        return iter(self._keys(0, 2, 1))

    def __repr__(self):
        return f"<pynapil.{type(self).__name__} at 0x{id(self):x}>"


class Array(Object):
    def __init__(self, length=0):
        super().__init__()
        self._length = length

    @classmethod
    def from_iterable(cls, items):
        result = cls()
        for index, value in enumerate(items):
            result._set(index, value)
        return result

    def _get(self, key):
        if key == "length":
            return self._length
        return super()._get(key)

    def _find(self, key):
        if key == "length":
            return _Property(self._length, attributes=1)
        return super()._find(key)

    def _set(self, key, value):
        if key == "length":
            length = int(value)
            if length < 0 or length >= 2**32:
                raise ValueError("Invalid array length")
            for name in list(self._properties):
                if isinstance(name, str) and name.isdecimal() and int(name) >= length:
                    del self._properties[name]
            self._length = length
            return
        super()._set(key, value)
        self._update_length(key)

    def _define(self, key, value, getter, setter, attributes):
        super()._define(key, value, getter, setter, attributes)
        self._update_length(key)

    def _update_length(self, key):
        name = _key(key)
        if (
            isinstance(name, str)
            and name.isdecimal()
            and str(int(name)) == name
            and int(name) < 2**32 - 1
            and name in self._properties
        ):
            self._length = max(self._length, int(name) + 1)

    def __len__(self):
        return self._length

    def __getitem__(self, index):
        if isinstance(index, slice):
            return list(self)[index]
        if isinstance(index, int):
            index = index if index >= 0 else self._length + index
            if not 0 <= index < self._length:
                raise IndexError(index)
            return self._get(index)
        return super().__getitem__(index)

    def __iter__(self):
        return (self._get(index) for index in range(self._length))


class _NativeFunction(Object):
    def __init__(self, capsule, name, constructor=False):
        super().__init__()
        self._capsule = capsule
        self._constructor = constructor
        self._define("name", name, None, None, 4)
        self._define("prototype", Object(), None, None, 1)

    def _invoke(self, receiver, args, target=undefined):
        from . import _native

        return _native.invoke(self._capsule, receiver, tuple(map(_convert, args)), target)

    def __call__(self, *args):
        if self._constructor:
            return _construct(self, args)
        return self._invoke(undefined, args)


class _BoundFunction:
    def __init__(self, function, receiver):
        self._function = function
        self._receiver = receiver

    def __call__(self, *args):
        return self._function._invoke(self._receiver, args)

    def __getattr__(self, name):
        return getattr(self._function, name)


def _call(function, receiver, args):
    if isinstance(function, _NativeFunction):
        return function._invoke(receiver, args)
    return function(*args)


def _construct(function, args):
    if not isinstance(function, _NativeFunction):
        return function(*args)
    instance = Object(function._get("prototype"))
    result = function._invoke(instance, args, function)
    return result if isinstance(result, Object) else instance


def _instanceof(value, constructor):
    if not isinstance(value, Object) or not isinstance(constructor, _NativeFunction):
        return False
    prototype = constructor._get("prototype")
    current = value._prototype
    while current is not None:
        if current is prototype:
            return True
        current = current._prototype
    return False


class Date(Object):
    def __init__(self, milliseconds):
        super().__init__()
        self._milliseconds = milliseconds

    @property
    def milliseconds(self):
        return self._milliseconds


class _External(Object):
    def __init__(self, capsule):
        super().__init__()
        self._capsule = capsule


class _Binary(Object):
    def __init__(self, backing, kind, length, offset=0, arraybuffer=None):
        super().__init__()
        self._backing = backing
        self._kind = kind
        self._length = length
        self._offset = offset
        self._arraybuffer = arraybuffer
        self._detached = False

    @property
    def _width(self):
        return (1, 1, 1, 2, 2, 4, 4, 4, 8, 8, 8, 2)[self._kind] if self._kind >= 0 else 1

    @property
    def length(self):
        return len(self)

    @property
    def byteLength(self):
        return self.view.nbytes

    @property
    def byteOffset(self):
        return (
            0
            if self._detached or (self._arraybuffer is not None and self._arraybuffer._detached)
            else self._offset
        )

    @property
    def buffer(self):
        return self._arraybuffer

    @property
    def view(self):
        if self._detached or (self._arraybuffer is not None and self._arraybuffer._detached):
            return memoryview(b"")
        view = memoryview(self._backing)[self._offset : self._offset + self._length * self._width]
        if self._kind >= 0 and self._kind != 11:
            return view.cast(("b", "B", "B", "h", "H", "i", "I", "f", "d", "q", "Q")[self._kind])
        return view

    def __buffer__(self, flags):
        return self.view

    def __bytes__(self):
        return self.view.tobytes()

    def __len__(self):
        return len(self.view)

    def __getitem__(self, key):
        if isinstance(key, (int, slice)):
            return self.view[key]
        return super().__getitem__(key)

    def __setitem__(self, key, value):
        if isinstance(key, (int, slice)):
            self.view[key] = value
        else:
            super().__setitem__(key, value)

    def _find(self, key):
        name = _key(key)
        if name in ("length", "byteLength", "byteOffset", "buffer"):
            return _Property(getattr(self, name), attributes=0)
        if isinstance(name, str) and name.isdecimal() and int(name) < len(self):
            return _Property(self[int(name)], attributes=3)
        return super()._find(key)

    def _set(self, key, value):
        name = _key(key)
        if isinstance(name, str) and name.isdecimal() and int(name) < len(self):
            self[int(name)] = value
        else:
            super()._set(key, value)


class Promise(Object):
    def __init__(self):
        super().__init__()
        self._state = 0
        self._value = undefined
        self._reactions = []
        for name in ("then", "catch"):
            self._set(name, getattr(self, name))

    def then(self, fulfilled=undefined, rejected=undefined):
        next_promise = Promise()
        reaction = (fulfilled, rejected, next_promise)
        if self._state:
            _schedule(lambda: self._react(reaction))
        else:
            self._reactions.append(reaction)
        return next_promise

    def catch(self, rejected):
        return self.then(undefined, rejected)

    def _react(self, reaction):
        fulfilled, rejected, next_promise = reaction
        callback = rejected if self._state == 2 else fulfilled
        if not callable(callback):
            next_promise._settle(self._state == 2, self._value)
            return
        try:
            next_promise._settle(False, callback(self._value))
        except Exception as error:  # noqa: BLE001
            next_promise._settle(True, error)

    def _settle(self, rejected, value):
        if self._state:
            raise RuntimeError("Promise is already settled")
        if not rejected and value is self:
            rejected = True
            value = TypeError("Promise cannot resolve to itself")
        if not rejected and isinstance(value, Promise):
            value.then(
                lambda item: self._settle(False, item), lambda error: self._settle(True, error)
            )
            return
        self._state = 2 if rejected else 1
        self._value = value
        for reaction in self._reactions:
            _schedule(lambda reaction=reaction: self._react(reaction))
        self._reactions.clear()

    def _unwrap(self):
        if self._state == 2:
            if isinstance(self._value, BaseException):
                raise self._value
            raise RuntimeError(self._value)
        return self._value

    def result(self, timeout=None):
        from . import poll

        deadline = None if timeout is None else time.monotonic() + timeout
        while not self._state:
            poll()
            if self._state:
                break
            if deadline is not None and time.monotonic() >= deadline:
                raise TimeoutError("Promise did not settle")
            time.sleep(0.001)
        return self._unwrap()

    async def _wait(self):
        from . import poll

        while not self._state:
            poll()
            await asyncio.sleep(0.001)
        return self._unwrap()

    def __await__(self):
        return self._wait().__await__()


_local = threading.local()


def _schedule(callback):
    if not hasattr(_local, "microtasks"):
        _local.microtasks = deque()
    _local.microtasks.append(callback)


def _drain_microtasks(limit):
    queue = getattr(_local, "microtasks", None)
    completed = 0
    while queue and completed < limit:
        queue.popleft()()
        completed += 1
    return completed


def _convert(value):
    if isinstance(value, (bytes, bytearray, memoryview)):
        from . import _native

        return _native.buffer(value)
    if isinstance(value, dict):
        obj = Object()
        for key, item in value.items():
            obj._set(key, _convert(item))
        return obj
    if isinstance(value, (tuple, list)):
        return Array.from_iterable(map(_convert, value))
    if isinstance(value, _BoundFunction):
        return value._function
    return value


def _truthy(value):
    if value is undefined or value is None:
        return False
    if isinstance(value, float) and math.isnan(value):
        return False
    if isinstance(value, (bool, int, float, str)):
        return bool(value)
    return True


def _number(value):
    if value is undefined:
        return math.nan
    if value is None:
        return 0
    if isinstance(value, str) and not value.strip():
        return 0
    try:
        return float(value)
    except (TypeError, ValueError):
        return math.nan


def _string(value):
    if value is None:
        return "null"
    if value is True:
        return "true"
    if value is False:
        return "false"
    if isinstance(value, Array):
        return ",".join(
            "" if item is None or item is undefined else _string(item) for item in value
        )
    if isinstance(value, Object):
        return "[object Object]"
    return str(value)


def _object(value):
    if isinstance(value, Object):
        return value
    if value is None or value is undefined:
        raise TypeError("Cannot convert null or undefined to object")
    obj = Object()
    obj._set("value", value)
    return obj


def _get_property(obj, key):
    if isinstance(obj, Object):
        return obj._get(key)
    return getattr(obj, _key(key), undefined)


def _set_property(obj, key, value):
    if isinstance(obj, Object):
        obj._set(key, value)
    else:
        setattr(obj, _key(key), value)


def _has_property(obj, key, own):
    key = _key(key)
    if isinstance(obj, Object):
        if own:
            return key in obj._properties or (isinstance(obj, Array) and key == "length")
        return obj._find(key) is not None
    return key in vars(obj) if own else hasattr(obj, key)


def _delete_property(obj, key):
    if isinstance(obj, Object):
        return obj._delete(key)
    if hasattr(obj, _key(key)):
        delattr(obj, _key(key))
    return True


class _WeakMap(Object):
    def __init__(self):
        import weakref

        super().__init__()
        self._entries = weakref.WeakKeyDictionary()
        for name in ("get", "set", "has", "delete"):
            self._set(name, getattr(self, name))

    def get(self, key):
        return self._entries.get(key, undefined)

    def set(self, key, value):
        self._entries[key] = value
        return self

    def has(self, key):
        return key in self._entries

    def delete(self, key):
        if key in self._entries:
            del self._entries[key]
            return True
        return False


class _Map(Object):
    def __init__(self):
        super().__init__()
        self._entries = {}
        for name in ("get", "set", "has", "delete", "clear"):
            self._set(name, getattr(self, name))

    def get(self, key):
        return self._entries.get(key, undefined)

    def set(self, key, value):
        self._entries[key] = value
        return self

    def has(self, key):
        return key in self._entries

    def delete(self, key):
        if key in self._entries:
            del self._entries[key]
            return True
        return False

    def clear(self):
        self._entries.clear()


def _global():
    obj = Object()
    for name, value in {
        "Object": Object,
        "Array": Array,
        "WeakMap": _WeakMap,
        "Map": _Map,
        "Date": Date,
        "Promise": Promise,
        "Symbol": Symbol,
        "Error": RuntimeError,
        "TypeError": TypeError,
        "RangeError": ValueError,
        "SyntaxError": SyntaxError,
        "Number": _number,
        "String": _string,
        "Boolean": _truthy,
        "undefined": undefined,
        "NaN": math.nan,
        "Infinity": math.inf,
    }.items():
        obj._set(name, value)
    obj._set("globalThis", obj)
    return obj


def _encode_string(value, encoding):
    import sys

    codec = "utf-16-le" if sys.byteorder == "little" else "utf-16-be"
    if encoding == 2:
        return value.encode(codec, "surrogatepass")
    if encoding == 1:
        data = value.encode(codec, "surrogatepass")
        return data[0 if sys.byteorder == "little" else 1 :: 2]
    return value.encode(codec, "surrogatepass").decode(codec, "replace").encode("utf-8")
