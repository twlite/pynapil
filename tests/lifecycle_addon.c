#include <node_api.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <uv.h>
#ifndef _WIN32
#include <poll.h>
#endif

static atomic_bool started;
static atomic_bool released;
static napi_async_work work;

static void record(const char* event) {
    const char* path = getenv("PYNAPIL_LIFECYCLE_LOG");
    if (!path) return;
    FILE* file = fopen(path, "a");
    if (!file) abort();
    fprintf(file, "%s\n", event);
    fclose(file);
}

static void cleanup(void* data) {
    (void)data;
    record("cleanup");
    atomic_store(&released, true);
}

static void execute(napi_env env, void* data) {
    (void)env;
    (void)data;
    atomic_store(&started, true);
    while (!atomic_load(&released))
        uv_sleep(1);
}

static void complete(napi_env env, napi_status status, void* data) {
    (void)data;
    if (status != napi_ok) abort();
    record("complete");
    if (napi_delete_async_work(env, work) != napi_ok) abort();
}

static void finalized(napi_env env, void* data, void* hint) {
    (void)env;
    (void)data;
    (void)hint;
    record("finalize");
}

static void instance_finalized(napi_env env, void* data, void* hint) {
    (void)env;
    (void)data;
    (void)hint;
    record("instance");
}

static void timer_closed(uv_handle_t* handle) {
    record("close");
    free(handle);
}

static void close_timer(void* data) {
    cleanup(NULL);
    uv_close(data, timer_closed);
}

#ifndef _WIN32
static void wake_execute(napi_env env, void* data) {
    (void)env;
    (void)data;
    uv_sleep(30);
}

static napi_value backend_wait(napi_env env, napi_callback_info info) {
    (void)info;
    napi_value name, result;
    uv_loop_t* loop;
    if (napi_get_uv_event_loop(env, &loop) != napi_ok) abort();
    if (napi_create_string_utf8(env, "wake", NAPI_AUTO_LENGTH, &name) != napi_ok) abort();
    if (napi_create_async_work(env, NULL, name, wake_execute, complete, NULL, &work) != napi_ok)
        abort();
    if (napi_queue_async_work(env, work) != napi_ok) abort();
    struct pollfd descriptor = {.fd = uv_backend_fd(loop), .events = POLLIN};
    if (poll(&descriptor, 1, 2000) != 1) abort();
    if (napi_get_boolean(env, true, &result) != napi_ok) abort();
    return result;
}
#endif

static napi_value pending_promise(napi_env env, napi_callback_info info) {
    (void)info;
    napi_value promise;
    napi_deferred deferred;
    if (napi_create_promise(env, &deferred, &promise) != napi_ok) abort();
    return promise;
}

static napi_ref reentrant_reference;

static void delete_reentrant_reference(napi_env env, void* data, void* hint) {
    (void)data;
    (void)hint;
    if (napi_delete_reference(env, reentrant_reference) != napi_ok) abort();
}

static napi_value reference_safety(napi_env env, napi_callback_info info) {
    (void)info;
    napi_value object, result;
    napi_ref reference;
    if (napi_create_object(env, &object) != napi_ok) abort();
    if (napi_create_reference(env, object, 1, &reference) != napi_ok) abort();
    if (napi_delete_reference(env, reference) != napi_ok) abort();
    if (napi_get_reference_value(env, reference, &result) != napi_invalid_arg) abort();
    if (napi_delete_reference(env, reference) != napi_invalid_arg) abort();
    napi_handle_scope scope;
    if (napi_open_handle_scope(env, &scope) != napi_ok) abort();
    if (napi_create_object(env, &object) != napi_ok) abort();
    if (napi_add_finalizer(env, object, NULL, delete_reentrant_reference, NULL, NULL) != napi_ok)
        abort();
    if (napi_create_reference(env, object, 1, &reentrant_reference) != napi_ok) abort();
    if (napi_close_handle_scope(env, scope) != napi_ok) abort();
    uint32_t count = 1;
    if (napi_reference_unref(env, reentrant_reference, &count) != napi_ok || count != 0) abort();
    if (napi_get_reference_value(env, reentrant_reference, &result) != napi_invalid_arg) abort();
    if (napi_create_object(env, &object) != napi_ok) abort();
    napi_async_context context;
    napi_value name;
    if (napi_create_string_utf8(env, "context", NAPI_AUTO_LENGTH, &name) != napi_ok) abort();
    if (napi_async_init(env, object, name, &context) != napi_ok) abort();
    if (napi_async_destroy(env, context) != napi_ok) abort();
    if (napi_async_destroy(env, context) != napi_invalid_arg) abort();
    if (napi_get_boolean(env, true, &result) != napi_ok) abort();
    return result;
}

static napi_async_cleanup_hook_handle async_hook;

static void async_closed(uv_handle_t* handle) {
    record("async_close");
    if (napi_remove_async_cleanup_hook(async_hook) != napi_ok) abort();
    free(handle);
}

static void release_worker(uv_timer_t* timer) {
    record("release");
    atomic_store(&released, true);
    uv_close((uv_handle_t*)timer, async_closed);
}

static void async_cleanup(napi_async_cleanup_hook_handle hook, void* data) {
    record("async_cleanup");
    async_hook = hook;
    if (uv_timer_start(data, release_worker, 1, 0) != 0) abort();
}

NAPI_MODULE_INIT() {
    const char* mode = getenv("PYNAPIL_LIFECYCLE_MODE");
    if (mode && (strcmp(mode, "worker") == 0 || strcmp(mode, "async_worker") == 0)) {
        napi_value name;
        if (napi_create_string_utf8(env, "shutdown", NAPI_AUTO_LENGTH, &name) != napi_ok) abort();
        if (napi_create_async_work(env, NULL, name, execute, complete, NULL, &work) != napi_ok)
            abort();
        if (strcmp(mode, "async_worker") == 0) {
            uv_loop_t* loop;
            uv_timer_t* timer = calloc(1, sizeof(*timer));
            if (!timer) abort();
            if (napi_get_uv_event_loop(env, &loop) != napi_ok) abort();
            if (uv_timer_init(loop, timer) != 0) abort();
            if (napi_add_async_cleanup_hook(env, async_cleanup, timer, NULL) != napi_ok) abort();
        } else {
            if (napi_add_env_cleanup_hook(env, cleanup, NULL) != napi_ok) abort();
        }
        if (napi_queue_async_work(env, work) != napi_ok) abort();
        while (!atomic_load(&started))
            uv_sleep(1);
    } else if (mode && strcmp(mode, "failure") == 0) {
        uv_loop_t* loop;
        uv_timer_t* timer = calloc(1, sizeof(*timer));
        if (!timer) abort();
        if (napi_get_uv_event_loop(env, &loop) != napi_ok) abort();
        if (uv_timer_init(loop, timer) != 0) abort();
        if (napi_add_env_cleanup_hook(env, close_timer, timer) != napi_ok) abort();
        napi_throw_error(env, NULL, "Initialization failed");
        return NULL;
    } else if (mode && strcmp(mode, "finalizer") == 0) {
        if (napi_add_env_cleanup_hook(env, cleanup, NULL) != napi_ok) abort();
        if (napi_add_finalizer(env, exports, NULL, finalized, NULL, NULL) != napi_ok) abort();
        if (napi_set_instance_data(env, NULL, instance_finalized, NULL) != napi_ok) abort();
    }
#ifndef _WIN32
    napi_value function;
    if (napi_create_function(env, "backendWait", NAPI_AUTO_LENGTH, backend_wait, NULL, &function) !=
        napi_ok)
        abort();
    if (napi_set_named_property(env, exports, "backendWait", function) != napi_ok) abort();
#endif
    const napi_property_descriptor properties[] = {
        {"pendingPromise", NULL, pending_promise, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"referenceSafety", NULL, reference_safety, NULL, NULL, NULL, napi_default_jsproperty,
         NULL},
    };
    if (napi_define_properties(env, exports, sizeof(properties) / sizeof(*properties),
                               properties) != napi_ok)
        abort();
    return exports;
}
