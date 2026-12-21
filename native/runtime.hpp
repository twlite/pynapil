#pragma once

#define PY_SSIZE_T_CLEAN
#include <Python.h>
#include <node_api.h>

#include <algorithm>
#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <cstring>
#include <deque>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <utility>
#include <vector>

namespace pineapple {

class Ref {
  public:
    explicit Ref(PyObject* object = nullptr) : object_(object) {}
    ~Ref() { Py_XDECREF(object_); }
    Ref(const Ref&) = delete;
    Ref& operator=(const Ref&) = delete;
    Ref(Ref&& other) noexcept : object_(other.release()) {}
    Ref& operator=(Ref&& other) noexcept {
        if (this != &other) {
            Py_XDECREF(object_);
            object_ = other.release();
        }
        return *this;
    }
    static Ref borrow(PyObject* object) { return Ref(Py_XNewRef(object)); }
    PyObject* get() const { return object_; }
    PyObject* release() { return std::exchange(object_, nullptr); }
    explicit operator bool() const { return object_ != nullptr; }

  private:
    PyObject* object_;
};

struct Scope;
struct Finalizer {
    napi_env env;
    void* data;
    napi_finalize callback;
    void* hint;
    bool active = true;
};

struct Cleanup {
    napi_cleanup_hook callback;
    void* data;
};

struct Task {
    napi_env env;
    std::function<void()> run;
};

} // namespace pineapple

struct napi_value__ {
    pineapple::Ref object;
    napi_env env;
    napi_value id;
};

namespace pineapple {

struct Scope {
    std::vector<std::unique_ptr<napi_value__>> handles;
    bool escapable = false;
    bool escaped = false;
    bool implicit = false;
};

} // namespace pineapple

struct napi_env__ {
    std::string filename;
    void* library = nullptr;
    uv_loop_s* uv_loop = nullptr;
    std::thread::id owner = std::this_thread::get_id();
    std::vector<std::unique_ptr<pineapple::Scope>> scopes;
    std::unordered_map<napi_value, PyObject*> handles;
    std::unordered_map<PyObject*, napi_value> singleton_handles;
    pineapple::Ref pending;
    pineapple::Ref global;
    napi_extended_error_info last_error{};
    uint32_t api_version = 8;
    std::vector<pineapple::Cleanup> cleanup;
    std::vector<napi_async_cleanup_hook_handle> async_cleanup;
    void* instance_data = nullptr;
    napi_finalize instance_finalizer = nullptr;
    void* instance_hint = nullptr;
    int64_t external_memory = 0;
    std::atomic<bool> closing{false};
};

struct napi_callback_info__ {
    napi_env env;
    napi_value recv;
    napi_value target;
    std::vector<napi_value> args;
    void* data;
};

struct napi_ref__ {
    napi_env env;
    pineapple::Ref strong;
    pineapple::Ref weak;
    uint32_t count;
};

struct napi_deferred__ {
    napi_env env;
    pineapple::Ref promise;
};

namespace pineapple {

class Frame {
  public:
    explicit Frame(napi_env env);
    ~Frame();
    Frame(const Frame&) = delete;
    Frame& operator=(const Frame&) = delete;

  private:
    napi_env env_;
    napi_env previous_;
    size_t depth_;
};

napi_status status(napi_env env, napi_status code);
napi_status failed(napi_env env);
bool entered(napi_env env);
void close_top_scope(napi_env env);
size_t drain(napi_env env, size_t limit);
PyObject* model(const char* name);
PyObject* undefined();
bool instance(PyObject* value, const char* type);
bool object_like(PyObject* value);
napi_valuetype value_type(PyObject* value);
napi_value hold(napi_env env, PyObject* object);
napi_value hold_in(napi_env env, Scope* scope, PyObject* object);
PyObject* get(napi_env env, napi_value value);
napi_status save(napi_env env, napi_value* result, Ref value);
napi_status save_borrowed(napi_env env, napi_value* result, PyObject* value);
Ref make(const char* name, PyObject* arg = nullptr);
Ref args_tuple(napi_env env, size_t count, const napi_value* argv);
Ref call_model(const char* name, PyObject* a, PyObject* b = nullptr, PyObject* c = nullptr);
Ref make_function(napi_env env, const char* name, size_t length, napi_callback callback, void* data,
                  bool constructor = false);
Ref make_error(PyObject* type, PyObject* message, PyObject* code);
bool raise_pending(napi_env env);
void enqueue(napi_env env, std::function<void()> run);
void run_finalizer(napi_env env, napi_finalize callback, void* data, void* hint);
napi_status attach_finalizer(napi_env env, PyObject* object, void* data, napi_finalize callback,
                             void* hint, Ref* token = nullptr);
void shutdown_async(napi_env env);
bool initialize_memory(PyObject* module);
PyObject* python_buffer(PyObject* module, PyObject* arg);
napi_env current_env();
void submit_native_work(std::function<void()> task);
void poll_uv(napi_env env);
void close_uv(napi_env env);

} // namespace pineapple

#define REQUIRE(env, condition)                                                                    \
    do {                                                                                           \
        if (!(condition)) return pineapple::status(env, napi_invalid_arg);                         \
    } while (false)
#define ENTER(env) REQUIRE(env, pineapple::entered(env))
#define VALUE(env, handle, name)                                                                   \
    PyObject* name = pineapple::get(env, handle);                                                  \
    REQUIRE(env, name)
#define RESULT(env, ptr) REQUIRE(env, ptr)
