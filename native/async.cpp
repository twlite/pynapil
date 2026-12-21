#include "runtime.hpp"

#include <chrono>
#include <unordered_map>

using namespace pineapple;

struct napi_async_context__ {
    napi_env env;
    Ref resource;
    Ref name;
    Ref python_context;
};

struct napi_callback_scope__ {
    napi_env env;
    napi_async_context context;
    Ref python_context;
};

struct napi_async_work__ {
    napi_env env;
    napi_async_execute_callback execute;
    napi_async_complete_callback complete;
    void* data;
    Ref python_context;
    std::atomic<int> state{0};
};

struct napi_threadsafe_function__ {
    napi_env env;
    Ref function;
    Ref python_context;
    size_t max_queue_size;
    size_t threads;
    void* finalize_data;
    napi_finalize finalize;
    void* context;
    napi_threadsafe_function_call_js call_js;
    std::mutex mutex;
    std::condition_variable space;
    size_t queued = 0;
    bool closing = false;
    bool aborted = false;
    bool finalized = false;
    bool referenced = true;
};

struct napi_async_cleanup_hook_handle__ {
    napi_env env;
    napi_async_cleanup_hook hook;
    void* data;
    std::atomic<bool> removed{false};
};

namespace {

std::mutex registry_mutex;
auto& works = *new std::unordered_map<napi_async_work, std::shared_ptr<napi_async_work__>>;
auto& functions =
    *new std::unordered_map<napi_threadsafe_function, std::shared_ptr<napi_threadsafe_function__>>;
std::condition_variable workers_changed;

class Context {
  public:
    explicit Context(PyObject* context) {
        if (context) {
            copy_ = Ref(PyContext_Copy(context));
            entered_ = copy_ && PyContext_Enter(copy_.get()) == 0;
        }
    }

    ~Context() {
        if (entered_ && PyContext_Exit(copy_.get()) < 0) PyErr_WriteUnraisable(Py_None);
    }

    bool ok() const { return entered_; }

  private:
    Ref copy_;
    bool entered_ = false;
};

class Pool {
  public:
    Pool() {
        for (int i = 0; i < 4; ++i) {
            std::thread([this] {
                for (;;) {
                    std::function<void()> task;
                    {
                        std::unique_lock lock(mutex_);
                        ready_.wait(lock, [&] { return !tasks_.empty(); });
                        task = std::move(tasks_.front());
                        tasks_.pop_front();
                    }
                    task();
                }
            }).detach();
        }
    }

    void submit(std::function<void()> task) {
        {
            std::lock_guard lock(mutex_);
            tasks_.push_back(std::move(task));
        }
        ready_.notify_one();
    }

  private:
    std::mutex mutex_;
    std::condition_variable ready_;
    std::deque<std::function<void()>> tasks_;
};

Pool& pool() {
    static auto* instance = new Pool();
    return *instance;
}

std::shared_ptr<napi_async_work__> lookup(napi_async_work handle) {
    std::lock_guard lock(registry_mutex);
    auto it = works.find(handle);
    return it == works.end() ? nullptr : it->second;
}

std::shared_ptr<napi_threadsafe_function__> lookup(napi_threadsafe_function handle) {
    std::lock_guard lock(registry_mutex);
    auto it = functions.find(handle);
    return it == functions.end() ? nullptr : it->second;
}

void finish_tsfn(const std::shared_ptr<napi_threadsafe_function__>& function) {
    if (function->finalized || !function->closing || function->queued != 0 ||
        (function->threads != 0 && !function->env->closing))
        return;
    function->finalized = true;
    enqueue(function->env, [function] {
        auto env = function->env;
        if (function->finalize) function->finalize(env, function->finalize_data, function->context);
        function->function = Ref();
        function->python_context = Ref();
        std::lock_guard lock(registry_mutex);
        functions.erase(function.get());
    });
}

napi_status settle(napi_env env, napi_deferred deferred, napi_value value, bool rejected) {
    VALUE(env, value, resolution);
    REQUIRE(env, deferred && deferred->env == env);
    Ref result(PyObject_CallMethod(deferred->promise.get(), "_settle", "OO",
                                   rejected ? Py_True : Py_False, resolution));
    if (!result) return failed(env);
    delete deferred;
    return status(env, napi_ok);
}

} // namespace

void pineapple::submit_native_work(std::function<void()> task) {
    pool().submit(std::move(task));
}

napi_status napi_create_promise(napi_env env, napi_deferred* deferred, napi_value* promise) {
    ENTER(env);
    REQUIRE(env, deferred && promise);
    Ref value = make("Promise");
    if (!value) return failed(env);
    auto handle = std::make_unique<napi_deferred__>();
    handle->env = env;
    handle->promise = Ref::borrow(value.get());
    auto ret = save(env, promise, std::move(value));
    if (ret == napi_ok) *deferred = handle.release();
    return ret;
}

napi_status napi_resolve_deferred(napi_env env, napi_deferred deferred, napi_value value) {
    return settle(env, deferred, value, false);
}

napi_status napi_reject_deferred(napi_env env, napi_deferred deferred, napi_value value) {
    return settle(env, deferred, value, true);
}

napi_status napi_is_promise(napi_env env, napi_value value, bool* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    *result = instance(object, "Promise");
    return status(env, napi_ok);
}

napi_status napi_async_init(napi_env env, napi_value resource, napi_value name,
                            napi_async_context* result) {
    VALUE(env, name, label);
    REQUIRE(env, result);
    Ref resource_name = call_model("_string", label);
    if (!resource_name) return failed(env);
    auto context = std::make_unique<napi_async_context__>();
    context->env = env;
    context->name = std::move(resource_name);
    context->python_context = Ref(PyContext_CopyCurrent());
    if (!context->python_context) return failed(env);
    context->resource = Ref::borrow(resource ? get(env, resource) : undefined());
    REQUIRE(env, context->resource);
    *result = context.release();
    return status(env, napi_ok);
}

napi_status napi_async_destroy(napi_env env, napi_async_context context) {
    ENTER(env);
    REQUIRE(env, context && context->env == env);
    delete context;
    return status(env, napi_ok);
}

napi_status napi_make_callback(napi_env env, napi_async_context context, napi_value receiver,
                               napi_value func, size_t argc, const napi_value* argv,
                               napi_value* result) {
    REQUIRE(env, !context || context->env == env);
    if (context) {
        Context entered(context->python_context.get());
        if (!entered.ok()) return failed(env);
        return napi_call_function(env, receiver, func, argc, argv, result);
    }
    return napi_call_function(env, receiver, func, argc, argv, result);
}

napi_status napi_open_callback_scope(napi_env env, napi_value, napi_async_context context,
                                     napi_callback_scope* result) {
    ENTER(env);
    REQUIRE(env, result && context && context->env == env);
    auto scope = std::make_unique<napi_callback_scope__>();
    scope->env = env;
    scope->context = context;
    scope->python_context = Ref(PyContext_Copy(context->python_context.get()));
    if (!scope->python_context || PyContext_Enter(scope->python_context.get()) < 0)
        return failed(env);
    *result = scope.release();
    return status(env, napi_ok);
}

napi_status napi_close_callback_scope(napi_env env, napi_callback_scope scope) {
    ENTER(env);
    REQUIRE(env, scope && scope->env == env);
    if (PyContext_Exit(scope->python_context.get()) < 0) return failed(env);
    delete scope;
    return status(env, napi_ok);
}

napi_status napi_create_async_work(napi_env env, napi_value, napi_value name,
                                   napi_async_execute_callback execute,
                                   napi_async_complete_callback complete, void* data,
                                   napi_async_work* result) {
    VALUE(env, name, label);
    REQUIRE(env, execute && complete && result);
    Ref resource_name = call_model("_string", label);
    if (!resource_name) return failed(env);
    auto work = std::make_shared<napi_async_work__>();
    work->env = env;
    work->execute = execute;
    work->complete = complete;
    work->data = data;
    work->python_context = Ref(PyContext_CopyCurrent());
    if (!work->python_context) return failed(env);
    *result = work.get();
    std::lock_guard lock(registry_mutex);
    works.emplace(work.get(), std::move(work));
    return status(env, napi_ok);
}

napi_status napi_delete_async_work(napi_env env, napi_async_work handle) {
    REQUIRE(env, env && handle && env->owner == std::this_thread::get_id());
    auto work = lookup(handle);
    REQUIRE(env, work && work->env == env);
    auto state = work->state.load();
    REQUIRE(env, state == 0 || state == 4);
    std::lock_guard lock(registry_mutex);
    works.erase(handle);
    return status(env, napi_ok);
}

napi_status napi_queue_async_work(napi_env env, napi_async_work handle) {
    auto work = lookup(handle);
    REQUIRE(env, env && work && work->env == env && !env->closing);
    int idle = 0;
    REQUIRE(env, work->state.compare_exchange_strong(idle, 1));
    submit_native_work([work] {
        int queued = 1;
        bool executed = work->state.compare_exchange_strong(queued, 2);
        if (executed) work->execute(work->env, work->data);
        {
            std::lock_guard lock(registry_mutex);
            work->state = 3;
            enqueue(work->env, [work, executed] {
                work->state = 4;
                Context context(work->python_context.get());
                work->python_context = Ref();
                if (!context.ok()) {
                    failed(work->env);
                    return;
                }
                work->complete(work->env, executed ? napi_ok : napi_cancelled, work->data);
            });
        }
        workers_changed.notify_all();
    });
    return status(env, napi_ok);
}

napi_status napi_cancel_async_work(napi_env env, napi_async_work handle) {
    auto work = lookup(handle);
    REQUIRE(env, env && work && work->env == env);
    int queued = 1;
    if (!work->state.compare_exchange_strong(queued, 5)) return status(env, napi_generic_failure);
    return status(env, napi_ok);
}

napi_status napi_create_threadsafe_function(napi_env env, napi_value func, napi_value,
                                            napi_value name, size_t max_queue_size,
                                            size_t initial_thread_count, void* finalize_data,
                                            napi_finalize finalize, void* context,
                                            napi_threadsafe_function_call_js call_js,
                                            napi_threadsafe_function* result) {
    VALUE(env, name, label);
    REQUIRE(env, result && initial_thread_count && (func || call_js));
    Ref resource_name = call_model("_string", label);
    if (!resource_name) return failed(env);
    auto function = std::make_shared<napi_threadsafe_function__>();
    function->env = env;
    function->python_context = Ref(PyContext_CopyCurrent());
    if (!function->python_context) return failed(env);
    if (func) {
        auto value = get(env, func);
        REQUIRE(env, value);
        if (!PyCallable_Check(value)) return status(env, napi_function_expected);
        function->function = Ref::borrow(value);
    }
    function->max_queue_size = max_queue_size;
    function->threads = initial_thread_count;
    function->finalize_data = finalize_data;
    function->finalize = finalize;
    function->context = context;
    function->call_js = call_js;
    *result = function.get();
    std::lock_guard lock(registry_mutex);
    functions.emplace(function.get(), std::move(function));
    return status(env, napi_ok);
}

napi_status napi_get_threadsafe_function_context(napi_threadsafe_function handle, void** result) {
    auto function = lookup(handle);
    if (!function || !result) return napi_invalid_arg;
    *result = function->context;
    return napi_ok;
}

napi_status napi_call_threadsafe_function(napi_threadsafe_function handle, void* data,
                                          napi_threadsafe_function_call_mode mode) {
    auto function = lookup(handle);
    if (!function) return napi_invalid_arg;
    std::unique_lock lock(function->mutex);
    if (function->closing || function->env->closing) return napi_closing;
    while (function->max_queue_size && function->queued >= function->max_queue_size) {
        if (mode == napi_tsfn_nonblocking || function->env->owner == std::this_thread::get_id())
            return napi_queue_full;
        function->space.wait(lock);
        if (function->closing || function->env->closing) return napi_closing;
    }
    ++function->queued;
    enqueue(function->env, [function, data] {
        bool aborted;
        {
            std::lock_guard guard(function->mutex);
            aborted = function->aborted;
            --function->queued;
            function->space.notify_one();
        }
        auto env = function->env;
        Context context(function->python_context.get());
        if (!context.ok()) failed(env);
        if (aborted || !context.ok()) {
            if (function->call_js) function->call_js(nullptr, nullptr, function->context, data);
        } else if (function->call_js) {
            function->call_js(env,
                              function->function ? hold(env, function->function.get()) : nullptr,
                              function->context, data);
        } else if (function->function) {
            napi_call_function(env, hold(env, undefined()), hold(env, function->function.get()), 0,
                               nullptr, nullptr);
        }
        std::lock_guard guard(function->mutex);
        finish_tsfn(function);
    });
    return napi_ok;
}

napi_status napi_acquire_threadsafe_function(napi_threadsafe_function handle) {
    auto function = lookup(handle);
    if (!function) return napi_invalid_arg;
    std::lock_guard lock(function->mutex);
    if (function->closing || function->env->closing) return napi_closing;
    ++function->threads;
    return napi_ok;
}

napi_status napi_release_threadsafe_function(napi_threadsafe_function handle,
                                             napi_threadsafe_function_release_mode mode) {
    auto function = lookup(handle);
    if (!function) return napi_invalid_arg;
    std::lock_guard lock(function->mutex);
    if (!function->threads) return napi_invalid_arg;
    --function->threads;
    if (mode == napi_tsfn_abort || !function->threads) {
        function->closing = true;
        function->aborted = function->aborted || mode == napi_tsfn_abort;
        function->space.notify_all();
    }
    finish_tsfn(function);
    return napi_ok;
}

napi_status napi_ref_threadsafe_function(napi_env env, napi_threadsafe_function handle) {
    auto function = lookup(handle);
    REQUIRE(env, env && function && function->env == env);
    std::lock_guard lock(function->mutex);
    function->referenced = true;
    return status(env, napi_ok);
}

napi_status napi_unref_threadsafe_function(napi_env env, napi_threadsafe_function handle) {
    auto function = lookup(handle);
    REQUIRE(env, env && function && function->env == env);
    std::lock_guard lock(function->mutex);
    function->referenced = false;
    return status(env, napi_ok);
}

napi_status napi_add_async_cleanup_hook(napi_env env, napi_async_cleanup_hook hook, void* data,
                                        napi_async_cleanup_hook_handle* result) {
    REQUIRE(env, env && hook && env->owner == std::this_thread::get_id());
    auto handle = new napi_async_cleanup_hook_handle__{env, hook, data};
    env->async_cleanup.push_back(handle);
    if (result) *result = handle;
    return status(env, napi_ok);
}

napi_status napi_remove_async_cleanup_hook(napi_async_cleanup_hook_handle handle) {
    if (!handle) return napi_invalid_arg;
    auto env = handle->env;
    if (handle->removed.exchange(true)) return napi_invalid_arg;
    return status(env, napi_ok);
}

void pineapple::shutdown_async(napi_env env) {
    std::vector<std::shared_ptr<napi_threadsafe_function__>> closing;
    {
        std::lock_guard lock(registry_mutex);
        for (auto& entry : functions) {
            if (entry.second->env == env) closing.push_back(entry.second);
        }
        for (auto& entry : works) {
            if (entry.second->env == env) {
                int queued = 1;
                entry.second->state.compare_exchange_strong(queued, 5);
            }
        }
    }
    for (auto& function : closing) {
        std::lock_guard lock(function->mutex);
        function->closing = true;
        function->aborted = true;
        function->space.notify_all();
        finish_tsfn(function);
    }

    Py_BEGIN_ALLOW_THREADS {
        std::unique_lock lock(registry_mutex);
        workers_changed.wait(lock, [&] {
            for (auto& entry : works) {
                auto state = entry.second->state.load();
                if (entry.second->env == env && (state == 1 || state == 2 || state == 5))
                    return false;
            }
            return true;
        });
    }
    Py_END_ALLOW_THREADS

        auto hooks = env->async_cleanup;
    for (auto it = hooks.rbegin(); it != hooks.rend(); ++it) {
        auto handle = *it;
        if (!handle->removed) handle->hook(handle, handle->data);
    }
    while (std::any_of(hooks.begin(), hooks.end(), [](auto handle) { return !handle->removed; })) {
        poll_uv(env);
        drain(env, 256);
        if (PyErr_Occurred()) PyErr_WriteUnraisable(Py_None);
        Py_BEGIN_ALLOW_THREADS std::this_thread::sleep_for(std::chrono::milliseconds(1));
        Py_END_ALLOW_THREADS
    }
    for (auto handle : hooks) delete handle;
    env->async_cleanup.clear();
}
