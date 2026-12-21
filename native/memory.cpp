#include "runtime.hpp"

#include <cstdlib>

using namespace pineapple;

namespace {

struct Backing {
    PyObject_HEAD napi_env env;
    void* data;
    size_t size;
    bool owned;
    napi_finalize finalizer;
    void* hint;
};

PyTypeObject backing_type = {PyVarObject_HEAD_INIT(nullptr, 0)};

void dealloc(Backing* self) {
    if (self->owned)
        std::free(self->data);
    else if (self->finalizer)
        run_finalizer(self->env, self->finalizer, self->data, self->hint);
    Py_TYPE(self)->tp_free(reinterpret_cast<PyObject*>(self));
}

int get_buffer(Backing* self, Py_buffer* view, int flags) {
    return PyBuffer_FillInfo(view, reinterpret_cast<PyObject*>(self), self->data,
                             static_cast<Py_ssize_t>(self->size), 0, flags);
}

PyBufferProcs backing_buffer = {reinterpret_cast<getbufferproc>(get_buffer), nullptr};

Ref backing(napi_env env, size_t size, void* address, bool owned, napi_finalize finalize,
            void* hint) {
    if (size > static_cast<size_t>(PY_SSIZE_T_MAX)) {
        PyErr_SetString(PyExc_OverflowError, "Buffer is too large");
        return Ref();
    }
    auto* memory = PyObject_New(Backing, &backing_type);
    if (!memory) return Ref();
    memory->env = env;
    memory->size = size;
    memory->owned = owned;
    memory->finalizer = finalize;
    memory->hint = hint;
    memory->data = owned ? std::calloc(size ? size : 1, 1) : address;
    if (owned && !memory->data) {
        Py_DECREF(memory);
        PyErr_NoMemory();
        return Ref();
    }
    return Ref(reinterpret_cast<PyObject*>(memory));
}

constexpr int arraybuffer_kind = -1;
constexpr int dataview_kind = -2;
constexpr int buffer_kind = -3;

Ref binary(PyObject* memory, int kind, size_t length, size_t offset, PyObject* arraybuffer) {
    Ref cls(model("_Binary"));
    if (!cls) return Ref();
    return Ref(PyObject_CallFunction(cls.get(), "OiKKO", memory, kind,
                                     static_cast<unsigned long long>(length),
                                     static_cast<unsigned long long>(offset), arraybuffer));
}

struct BinaryInfo {
    Ref memory;
    Ref arraybuffer;
    int kind;
    size_t length;
    size_t offset;
    bool detached;

    Backing* backing() const { return reinterpret_cast<Backing*>(memory.get()); }

    void* data() const {
        if (detached || !backing()->data) return nullptr;
        return static_cast<unsigned char*>(backing()->data) + offset;
    }
};

bool inspect(PyObject* object, BinaryInfo& info) {
    if (!instance(object, "_Binary")) return false;
    info.memory = Ref(PyObject_GetAttrString(object, "_backing"));
    info.arraybuffer = Ref(PyObject_GetAttrString(object, "_arraybuffer"));
    Ref kind(PyObject_GetAttrString(object, "_kind"));
    Ref length(PyObject_GetAttrString(object, "_length"));
    Ref offset(PyObject_GetAttrString(object, "_offset"));
    Ref detached(PyObject_GetAttrString(object, "_detached"));
    if (!info.memory || !info.arraybuffer || !kind || !length || !offset || !detached) return false;
    if (Py_TYPE(info.memory.get()) != &backing_type) return false;
    info.kind = static_cast<int>(PyLong_AsLong(kind.get()));
    info.length = PyLong_AsSize_t(length.get());
    info.offset = PyLong_AsSize_t(offset.get());
    info.detached = detached.get() == Py_True;
    if (info.arraybuffer.get() != Py_None) {
        Ref parent_detached(PyObject_GetAttrString(info.arraybuffer.get(), "_detached"));
        if (!parent_detached) return false;
        info.detached = info.detached || parent_detached.get() == Py_True;
    }
    if (info.detached) {
        info.length = 0;
        info.offset = 0;
    }
    return !PyErr_Occurred();
}

napi_status make_binary(napi_env env, size_t size, void* address, bool owned,
                        napi_finalize finalize, void* hint, int kind, void** data,
                        napi_value* result) {
    ENTER(env);
    REQUIRE(env, result && (owned || address || size == 0));
    Ref store = backing(env, size, address, owned, finalize, hint);
    if (!store) return failed(env);
    Ref object;
    if (kind == buffer_kind) {
        Ref parent = binary(store.get(), arraybuffer_kind, size, 0, Py_None);
        if (!parent) return failed(env);
        object = binary(store.get(), kind, size, 0, parent.get());
    } else
        object = binary(store.get(), kind, size, 0, Py_None);
    if (!object) return failed(env);
    if (data) *data = reinterpret_cast<Backing*>(store.get())->data;
    return save(env, result, std::move(object));
}

napi_status is_kind(napi_env env, napi_value value, bool* result, int kind) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    BinaryInfo info;
    *result = inspect(object, info) &&
              (kind >= 0 ? (info.kind >= 0 || info.kind == buffer_kind) : info.kind == kind);
    if (PyErr_Occurred()) return failed(env);
    return status(env, napi_ok);
}

size_t width(int type) {
    static constexpr size_t widths[] = {1, 1, 1, 2, 2, 4, 4, 4, 8, 8, 8, 2};
    return type >= 0 && type < 12 ? widths[type] : 1;
}

napi_status create_view(napi_env env, int kind, napi_value arraybuffer, size_t offset,
                        size_t length, napi_value* result) {
    VALUE(env, arraybuffer, parent);
    REQUIRE(env, result);
    BinaryInfo info;
    if (!inspect(parent, info) || info.kind != arraybuffer_kind)
        return status(env, napi_arraybuffer_expected);
    auto item_size = width(kind);
    if (info.detached || offset % item_size || offset > info.length ||
        length > (info.length - offset) / item_size) {
        napi_throw_range_error(env, nullptr, "View exceeds the ArrayBuffer bounds");
        return status(env, napi_pending_exception);
    }
    return save(env, result, binary(info.memory.get(), kind, length, offset, parent));
}

} // namespace

bool pineapple::initialize_memory(PyObject* module) {
    backing_type.tp_name = "pineapple._native.Backing";
    backing_type.tp_basicsize = sizeof(Backing);
    backing_type.tp_flags = Py_TPFLAGS_DEFAULT;
    backing_type.tp_dealloc = reinterpret_cast<destructor>(dealloc);
    backing_type.tp_as_buffer = &backing_buffer;
    if (PyType_Ready(&backing_type) < 0) return false;
    return PyModule_AddObjectRef(module, "Backing", reinterpret_cast<PyObject*>(&backing_type)) ==
           0;
}

PyObject* pineapple::python_buffer(PyObject*, PyObject* arg) {
    Py_buffer input;
    if (PyObject_GetBuffer(arg, &input, PyBUF_CONTIG_RO) < 0) return nullptr;
    auto size = static_cast<size_t>(input.len);
    Ref store = backing(nullptr, size, nullptr, true, nullptr, nullptr);
    if (store && size) memcpy(reinterpret_cast<Backing*>(store.get())->data, input.buf, size);
    PyBuffer_Release(&input);
    if (!store) return nullptr;
    Ref parent = binary(store.get(), arraybuffer_kind, size, 0, Py_None);
    return parent ? binary(store.get(), buffer_kind, size, 0, parent.get()).release() : nullptr;
}

napi_status napi_create_arraybuffer(napi_env env, size_t length, void** data, napi_value* result) {
    return make_binary(env, length, nullptr, true, nullptr, nullptr, arraybuffer_kind, data,
                       result);
}

napi_status napi_create_external_arraybuffer(napi_env env, void* data, size_t length,
                                             napi_finalize cb, void* hint, napi_value* result) {
    return make_binary(env, length, data, false, cb, hint, arraybuffer_kind, nullptr, result);
}

napi_status napi_is_arraybuffer(napi_env env, napi_value value, bool* result) {
    return is_kind(env, value, result, arraybuffer_kind);
}

napi_status napi_get_arraybuffer_info(napi_env env, napi_value value, void** data, size_t* length) {
    VALUE(env, value, object);
    BinaryInfo info;
    if (!inspect(object, info) || info.kind != arraybuffer_kind)
        return status(env, napi_arraybuffer_expected);
    if (data) *data = info.data();
    if (length) *length = info.length;
    return status(env, napi_ok);
}

napi_status napi_create_buffer(napi_env env, size_t length, void** data, napi_value* result) {
    return make_binary(env, length, nullptr, true, nullptr, nullptr, buffer_kind, data, result);
}

napi_status napi_create_buffer_copy(napi_env env, size_t length, const void* data, void** copy,
                                    napi_value* result) {
    REQUIRE(env, data || length == 0);
    void* address;
    auto ret = napi_create_buffer(env, length, &address, result);
    if (ret != napi_ok) return ret;
    if (length) memcpy(address, data, length);
    if (copy) *copy = address;
    return status(env, napi_ok);
}

napi_status napi_create_external_buffer(napi_env env, size_t length, void* data, napi_finalize cb,
                                        void* hint, napi_value* result) {
    return make_binary(env, length, data, false, cb, hint, buffer_kind, nullptr, result);
}

napi_status node_api_create_buffer_from_arraybuffer(napi_env env, napi_value arraybuffer,
                                                    size_t offset, size_t length,
                                                    napi_value* result) {
    return create_view(env, buffer_kind, arraybuffer, offset, length, result);
}

napi_status napi_is_buffer(napi_env env, napi_value value, bool* result) {
    return is_kind(env, value, result, buffer_kind);
}

napi_status napi_get_buffer_info(napi_env env, napi_value value, void** data, size_t* length) {
    VALUE(env, value, object);
    BinaryInfo info;
    if (!inspect(object, info) || info.kind != buffer_kind) return status(env, napi_invalid_arg);
    if (data) *data = info.data();
    if (length) *length = info.length;
    return status(env, napi_ok);
}

napi_status napi_create_typedarray(napi_env env, napi_typedarray_type type, size_t length,
                                   napi_value arraybuffer, size_t offset, napi_value* result) {
    REQUIRE(env, type >= napi_int8_array && type <= napi_float16_array);
    return create_view(env, type, arraybuffer, offset, length, result);
}

napi_status napi_is_typedarray(napi_env env, napi_value value, bool* result) {
    return is_kind(env, value, result, 0);
}

napi_status napi_get_typedarray_info(napi_env env, napi_value value, napi_typedarray_type* type,
                                     size_t* length, void** data, napi_value* arraybuffer,
                                     size_t* offset) {
    VALUE(env, value, object);
    BinaryInfo info;
    if (!inspect(object, info) || (info.kind < 0 && info.kind != buffer_kind))
        return status(env, napi_invalid_arg);
    if (type)
        *type = info.kind == buffer_kind ? napi_uint8_array
                                         : static_cast<napi_typedarray_type>(info.kind);
    if (length) *length = info.length;
    if (data) *data = info.data();
    if (arraybuffer) *arraybuffer = hold(env, info.arraybuffer.get());
    if (offset) *offset = info.offset;
    return status(env, napi_ok);
}

napi_status napi_create_dataview(napi_env env, size_t length, napi_value arraybuffer, size_t offset,
                                 napi_value* result) {
    return create_view(env, dataview_kind, arraybuffer, offset, length, result);
}

napi_status napi_is_dataview(napi_env env, napi_value value, bool* result) {
    return is_kind(env, value, result, dataview_kind);
}

napi_status napi_get_dataview_info(napi_env env, napi_value value, size_t* length, void** data,
                                   napi_value* arraybuffer, size_t* offset) {
    VALUE(env, value, object);
    BinaryInfo info;
    if (!inspect(object, info) || info.kind != dataview_kind) return status(env, napi_invalid_arg);
    if (length) *length = info.length;
    if (data) *data = info.data();
    if (arraybuffer) *arraybuffer = hold(env, info.arraybuffer.get());
    if (offset) *offset = info.offset;
    return status(env, napi_ok);
}

napi_status napi_detach_arraybuffer(napi_env env, napi_value value) {
    VALUE(env, value, object);
    BinaryInfo info;
    if (!inspect(object, info) || info.kind != arraybuffer_kind)
        return status(env, napi_arraybuffer_expected);
    if (PyObject_SetAttrString(object, "_detached", Py_True) < 0) return failed(env);
    return status(env, napi_ok);
}

napi_status napi_is_detached_arraybuffer(napi_env env, napi_value value, bool* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    BinaryInfo info;
    *result = inspect(object, info) && info.kind == arraybuffer_kind && info.detached;
    return status(env, napi_ok);
}
