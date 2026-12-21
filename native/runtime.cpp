#include "runtime.hpp"

#include <cstdio>
#include <cstdlib>
#include <dlfcn.h>

using namespace pineapple;

namespace {

struct Function {
    napi_env env;
    napi_callback callback;
    void* data;
};

std::vector<napi_env>& environments() {
    static auto* values = new std::vector<napi_env>;
    return *values;
}

std::mutex queue_mutex;
auto& tasks = *new std::deque<Task>;
std::atomic<uintptr_t> next_handle{1};
thread_local napi_addon_register_func legacy_registration = nullptr;
PyObject* model_module = nullptr;
bool shutting_down = false;

void destroy_function(PyObject* capsule) {
    delete static_cast<Function*>(PyCapsule_GetPointer(capsule, "pineapple.function"));
}

void destroy_finalizer(PyObject* capsule) {
    delete static_cast<Finalizer*>(PyCapsule_GetPointer(capsule, "pineapple.finalizer"));
}

PyObject* invoke(PyObject*, PyObject* args) {
    PyObject *capsule, *receiver, *argv, *target;
    if (!PyArg_ParseTuple(args, "OOOO", &capsule, &receiver, &argv, &target)) {
        return nullptr;
    }
    if (!PyTuple_Check(argv)) {
        PyErr_SetString(PyExc_TypeError, "Native arguments must be a tuple");
        return nullptr;
    }
    auto* function = static_cast<Function*>(PyCapsule_GetPointer(capsule, "pineapple.function"));
    if (!function) return nullptr;
    auto env = function->env;
    if (env->owner != std::this_thread::get_id() || env->closing) {
        PyErr_SetString(PyExc_RuntimeError, "Addon calls must run on the loading thread");
        return nullptr;
    }

    Frame frame(env);
    napi_callback_info__ info{env,
                              hold(env, receiver),
                              target == undefined() ? nullptr : hold(env, target),
                              {},
                              function->data};
    for (Py_ssize_t i = 0; i < PyTuple_GET_SIZE(argv); ++i) {
        info.args.push_back(hold(env, PyTuple_GET_ITEM(argv, i)));
    }
    auto result = function->callback(env, &info);
    if (raise_pending(env)) return nullptr;
    auto value = result ? get(env, result) : undefined();
    if (!value) {
        PyErr_SetString(PyExc_RuntimeError, "Native callback returned an invalid handle");
        return nullptr;
    }
    return Py_NewRef(value);
}

PyObject* finalizer_call(PyObject*, PyObject* capsule) {
    auto* finalizer = static_cast<Finalizer*>(PyCapsule_GetPointer(capsule, "pineapple.finalizer"));
    if (!finalizer) return nullptr;
    if (finalizer->active && finalizer->callback) {
        finalizer->active = false;
        run_finalizer(finalizer->env, finalizer->callback, finalizer->data, finalizer->hint);
    }
    Py_RETURN_NONE;
}

PyObject* load(PyObject*, PyObject* arg) {
    if (shutting_down) {
        PyErr_SetString(PyExc_RuntimeError, "Pineapple is shutting down");
        return nullptr;
    }
    const char* filename = PyUnicode_AsUTF8(arg);
    if (!filename) return nullptr;

    legacy_registration = nullptr;
    void* library = ::dlopen(filename, RTLD_NOW | RTLD_LOCAL);
    if (!library) {
        PyErr_Format(PyExc_ImportError, "Cannot load %s: %s", filename, dlerror());
        return nullptr;
    }

    auto registration =
        reinterpret_cast<napi_addon_register_func>(dlsym(library, "napi_register_module_v1"));
    if (!registration) registration = legacy_registration;
    legacy_registration = nullptr;
    if (!registration) {
        PyErr_Format(PyExc_ImportError, "%s does not export a Node-API initializer", filename);
        dlclose(library);
        return nullptr;
    }

    auto version = reinterpret_cast<node_api_addon_get_api_version_func>(
        dlsym(library, "node_api_module_get_api_version_v1"));
    const int requested = version ? version() : 1;
    if (requested < 1 || requested > 10) {
        PyErr_Format(PyExc_ImportError, "Unsupported Node-API version %d in %s", requested,
                     filename);
        dlclose(library);
        return nullptr;
    }

    auto env = new napi_env__;
    env->filename = filename;
    env->library = library;
    env->api_version = static_cast<uint32_t>(requested);
    env->global = make("_global");
    if (!env->global) return nullptr;
    environments().push_back(env);

    Frame frame(env);
    Ref exports = make("Object");
    if (!exports) return nullptr;
    napi_value result = registration(env, hold(env, exports.get()));
    if (raise_pending(env)) return nullptr;
    auto value = result ? get(env, result) : exports.get();
    if (!value) {
        PyErr_SetString(PyExc_ImportError, "Addon returned an invalid exports handle");
        return nullptr;
    }
    return Py_NewRef(value);
}

PyObject* poll(PyObject*, PyObject* arg) {
    const auto limit = PyLong_AsSize_t(arg);
    if (PyErr_Occurred()) return nullptr;
    const auto loaded = environments();
    for (auto env : loaded) {
        if (env->owner == std::this_thread::get_id() && !env->closing) {
            Frame frame(env);
            poll_uv(env);
            if (raise_pending(env)) return nullptr;
        }
    }
    auto completed = drain(nullptr, limit);
    if (PyErr_Occurred()) return nullptr;
    return PyLong_FromSize_t(completed);
}

PyObject* shutdown(PyObject*, PyObject*) {
    shutting_down = true;
    for (auto it = environments().rbegin(); it != environments().rend(); ++it) {
        auto env = *it;
        if (env->owner != std::this_thread::get_id() || env->closing.exchange(true)) continue;
        Frame frame(env);
        shutdown_async(env);
        drain(env, SIZE_MAX);
        if (PyErr_Occurred()) PyErr_WriteUnraisable(Py_None);
        while (!env->cleanup.empty()) {
            Cleanup hook = env->cleanup.back();
            env->cleanup.pop_back();
            hook.callback(hook.data);
        }
        close_uv(env);
        if (env->instance_finalizer) {
            env->instance_finalizer(env, env->instance_data, env->instance_hint);
            env->instance_finalizer = nullptr;
        }
        if (raise_pending(env)) PyErr_WriteUnraisable(Py_None);
        env->global = Ref();
    }
    Py_RETURN_NONE;
}

PyMethodDef methods[] = {
    {"load", load, METH_O, nullptr},
    {"buffer", python_buffer, METH_O, nullptr},
    {"invoke", invoke, METH_VARARGS, nullptr},
    {"poll", poll, METH_O, nullptr},
    {"shutdown", shutdown, METH_NOARGS, nullptr},
    {"_finalize", finalizer_call, METH_O, nullptr},
    {nullptr, nullptr, 0, nullptr},
};

PyModuleDef module = {PyModuleDef_HEAD_INIT, "_native", nullptr, -1, methods};

} // namespace

namespace {
thread_local napi_env active_env = nullptr;
}

napi_env pineapple::current_env() { return active_env; }

Frame::Frame(napi_env env) : env_(env), previous_(active_env), depth_(env->scopes.size()) {
    active_env = env;
    auto scope = std::make_unique<Scope>();
    scope->implicit = true;
    env->scopes.push_back(std::move(scope));
}

Frame::~Frame() {
    while (env_->scopes.size() > depth_) close_top_scope(env_);
    active_env = previous_;
}

void pineapple::close_top_scope(napi_env env) {
    auto scope = std::move(env->scopes.back());
    env->scopes.pop_back();
    for (const auto& handle : scope->handles) env->handles.erase(handle->id);
}

size_t pineapple::drain(napi_env env, size_t limit) {
    size_t completed = 0;
    while (completed < limit) {
        Task task;
        {
            std::lock_guard lock(queue_mutex);
            auto it = std::find_if(tasks.begin(), tasks.end(), [env](const Task& task) {
                return task.env->owner == std::this_thread::get_id() && (!env || task.env == env);
            });
            if (it == tasks.end()) break;
            task = std::move(*it);
            tasks.erase(it);
        }
        Frame frame(task.env);
        task.run();
        ++completed;
        if (raise_pending(task.env)) break;
    }
    return completed;
}

napi_status pineapple::status(napi_env env, napi_status code) {
    if (env && env->owner == std::this_thread::get_id()) {
        static const char* messages[] = {nullptr,
                                         "Invalid argument",
                                         "Object expected",
                                         "String expected",
                                         "Name expected",
                                         "Function expected",
                                         "Number expected",
                                         "Boolean expected",
                                         "Array expected",
                                         "Operation failed",
                                         "Exception pending",
                                         "Cancelled",
                                         "Handle already escaped",
                                         "Handle scope mismatch",
                                         "Callback scope mismatch",
                                         "Queue full",
                                         "Environment closing",
                                         "BigInt expected",
                                         "Date expected",
                                         "ArrayBuffer expected",
                                         "Detachable ArrayBuffer expected",
                                         "Would deadlock",
                                         "External buffers not allowed",
                                         "Cannot run JavaScript"};
        env->last_error = {messages[code], nullptr, 0, code};
    }
    return code;
}

bool pineapple::entered(napi_env env) {
    return env && env->owner == std::this_thread::get_id() && !env->scopes.empty();
}

napi_status pineapple::failed(napi_env env) {
    if (PyErr_Occurred()) {
        PyObject *type, *value, *traceback;
        PyErr_Fetch(&type, &value, &traceback);
        PyErr_NormalizeException(&type, &value, &traceback);
        Py_XDECREF(type);
        Py_XDECREF(traceback);
        env->pending = Ref(value ? value : Py_NewRef(Py_None));
        return status(env, napi_pending_exception);
    }
    return status(env, napi_generic_failure);
}

PyObject* pineapple::model(const char* name) {
    if (!model_module) {
        model_module = PyImport_ImportModule("pineapple._model");
        if (!model_module) return nullptr;
    }
    return PyObject_GetAttrString(model_module, name);
}

PyObject* pineapple::undefined() {
    static PyObject* value = model("undefined");
    return value;
}

bool pineapple::instance(PyObject* value, const char* type) {
    Ref cls(model(type));
    return value && cls && PyObject_IsInstance(value, cls.get()) == 1;
}

bool pineapple::object_like(PyObject* value) {
    return value && (instance(value, "Object") || PyCallable_Check(value) ||
                     PyExceptionInstance_Check(value) || PyDict_Check(value));
}

napi_valuetype pineapple::value_type(PyObject* value) {
    if (value == undefined()) return napi_undefined;
    if (value == Py_None) return napi_null;
    if (PyBool_Check(value)) return napi_boolean;
    if (instance(value, "BigInt")) return napi_bigint;
    if (PyFloat_Check(value) || PyLong_Check(value)) return napi_number;
    if (PyUnicode_Check(value)) return napi_string;
    if (instance(value, "Symbol")) return napi_symbol;
    if (instance(value, "_External")) return napi_external;
    if (PyCallable_Check(value)) return napi_function;
    return napi_object;
}

napi_value pineapple::hold_in(napi_env env, Scope* scope, PyObject* object) {
    if (!object) return nullptr;
    auto handle = std::make_unique<napi_value__>();
    handle->object = Ref::borrow(object);
    handle->env = env;
    auto id = reinterpret_cast<napi_value>(next_handle.fetch_add(1));
    handle->id = id;
    env->handles.emplace(id, object);
    scope->handles.push_back(std::move(handle));
    return id;
}

napi_value pineapple::hold(napi_env env, PyObject* object) {
    if (!entered(env) || !object) return nullptr;
    if (object == undefined() || object == Py_None || object == Py_True || object == Py_False) {
        auto found = env->singleton_handles.find(object);
        if (found != env->singleton_handles.end()) return found->second;
        auto id = reinterpret_cast<napi_value>(next_handle.fetch_add(1));
        env->singleton_handles.emplace(object, id);
        env->handles.emplace(id, object);
        return id;
    }
    return hold_in(env, env->scopes.back().get(), object);
}

PyObject* pineapple::get(napi_env env, napi_value value) {
    if (!entered(env) || !value) return nullptr;
    auto it = env->handles.find(value);
    return it == env->handles.end() ? nullptr : it->second;
}

napi_status pineapple::save(napi_env env, napi_value* result, Ref value) {
    REQUIRE(env, entered(env) && result);
    if (!value) return failed(env);
    *result = hold(env, value.get());
    return status(env, napi_ok);
}

napi_status pineapple::save_borrowed(napi_env env, napi_value* result, PyObject* value) {
    return save(env, result, Ref::borrow(value));
}

Ref pineapple::make(const char* name, PyObject* arg) {
    Ref cls(model(name));
    return Ref(cls ? (arg ? PyObject_CallOneArg(cls.get(), arg) : PyObject_CallNoArgs(cls.get()))
                   : nullptr);
}

Ref pineapple::args_tuple(napi_env env, size_t count, const napi_value* argv) {
    if (count && !argv) {
        PyErr_SetString(PyExc_ValueError, "Missing argument array");
        return Ref();
    }
    Ref args(PyTuple_New(static_cast<Py_ssize_t>(count)));
    if (!args) return Ref();
    for (size_t i = 0; i < count; ++i) {
        auto value = get(env, argv[i]);
        if (!value) {
            PyErr_SetString(PyExc_ValueError, "Invalid argument handle");
            return Ref();
        }
        PyTuple_SET_ITEM(args.get(), i, Py_NewRef(value));
    }
    return args;
}

Ref pineapple::call_model(const char* name, PyObject* a, PyObject* b, PyObject* c) {
    Ref function(model(name));
    return Ref(function ? PyObject_CallFunctionObjArgs(function.get(), a, b, c, nullptr) : nullptr);
}

Ref pineapple::make_function(napi_env env, const char* name, size_t length, napi_callback callback,
                             void* data, bool constructor) {
    auto* function = new Function{env, callback, data};
    Ref capsule(PyCapsule_New(function, "pineapple.function", destroy_function));
    if (!capsule) {
        delete function;
        return Ref();
    }
    Ref label(PyUnicode_DecodeUTF8(
        name ? name : "",
        name ? static_cast<Py_ssize_t>(length == NAPI_AUTO_LENGTH ? strlen(name) : length) : 0,
        "replace"));
    Ref cls(model("_NativeFunction"));
    if (!label || !cls) return Ref();
    return Ref(PyObject_CallFunctionObjArgs(cls.get(), capsule.get(), label.get(),
                                            constructor ? Py_True : Py_False, nullptr));
}

Ref pineapple::make_error(PyObject* type, PyObject* message, PyObject* code) {
    Ref error(PyObject_CallOneArg(type, message));
    if (!error) return Ref();
    if (PyObject_SetAttrString(error.get(), "message", message) < 0) return Ref();
    if (code && PyObject_SetAttrString(error.get(), "code", code) < 0) return Ref();
    return error;
}

bool pineapple::raise_pending(napi_env env) {
    if (!env->pending) return false;
    Ref error(std::move(env->pending));
    if (PyExceptionInstance_Check(error.get())) {
        PyErr_SetObject(reinterpret_cast<PyObject*>(Py_TYPE(error.get())), error.get());
    } else {
        PyErr_SetObject(PyExc_RuntimeError, error.get());
    }
    return true;
}

void pineapple::enqueue(napi_env env, std::function<void()> run) {
    std::lock_guard lock(queue_mutex);
    tasks.push_back({env, std::move(run)});
}

void pineapple::run_finalizer(napi_env env, napi_finalize callback, void* data, void* hint) {
    if (!callback) return;
    if (env->owner != std::this_thread::get_id()) {
        if (!env->closing) enqueue(env, [=] { callback(env, data, hint); });
        return;
    }
    Frame frame(env);
    callback(env, data, hint);
    if (raise_pending(env)) PyErr_WriteUnraisable(Py_None);
}

napi_status pineapple::attach_finalizer(napi_env env, PyObject* object, void* data,
                                        napi_finalize callback, void* hint, Ref* token) {
    if (!callback) return status(env, napi_ok);
    auto* finalizer = new Finalizer{env, data, callback, hint};
    Ref capsule(PyCapsule_New(finalizer, "pineapple.finalizer", destroy_finalizer));
    if (!capsule) {
        delete finalizer;
        return failed(env);
    }
    Ref weakref(PyImport_ImportModule("weakref"));
    Ref native(PyImport_ImportModule("pineapple._native"));
    if (!weakref || !native) return failed(env);
    Ref finalize(PyObject_GetAttrString(weakref.get(), "finalize"));
    Ref call(PyObject_GetAttrString(native.get(), "_finalize"));
    if (!finalize || !call) return failed(env);
    Ref registration(
        PyObject_CallFunctionObjArgs(finalize.get(), object, call.get(), capsule.get(), nullptr));
    if (!registration) return failed(env);
    if (token) *token = std::move(registration);
    return status(env, napi_ok);
}

NAPI_EXTERN void napi_module_register(napi_module* mod) {
    if (mod) legacy_registration = mod->nm_register_func;
}

NAPI_EXTERN void napi_fatal_error(const char* location, size_t location_len, const char* message,
                                  size_t message_len) {
    if (location)
        fwrite(location, 1, location_len == NAPI_AUTO_LENGTH ? strlen(location) : location_len,
               stderr);
    fputs(": ", stderr);
    if (message)
        fwrite(message, 1, message_len == NAPI_AUTO_LENGTH ? strlen(message) : message_len, stderr);
    fputc('\n', stderr);
    abort();
}

PyMODINIT_FUNC PyInit__native() {
    if (PyInterpreterState_Get() != PyInterpreterState_Main()) {
        PyErr_SetString(PyExc_ImportError, "Pineapple requires the main CPython interpreter");
        return nullptr;
    }
    PyObject* result = PyModule_Create(&module);
    if (!result) return nullptr;
    if (!initialize_memory(result)) {
        Py_DECREF(result);
        return nullptr;
    }
    return result;
}
