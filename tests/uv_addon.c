#include <node_api.h>
#include <stdatomic.h>
#include <stdlib.h>
#ifndef _WIN32
#include <unistd.h>
#endif
#include <uv.h>
#if defined(__APPLE__) || defined(__linux__) || defined(__FreeBSD__) || defined(__OpenBSD__) || defined(__NetBSD__) || defined(__DragonFly__)
#include <poll.h>
#endif

#define CHECK(call)                                                                                \
    do {                                                                                           \
        if ((call) != 0) abort();                                                                  \
    } while (0)

typedef struct {
    napi_env env;
    napi_deferred deferred;
    int count;
} outcome;

static napi_value promise(napi_env env, outcome* result) {
    napi_value value;
    result->env = env;
    CHECK(napi_create_promise(env, &result->deferred, &value));
    return value;
}

static void resolve(outcome* result) {
    napi_value value;
    CHECK(napi_create_int32(result->env, result->count, &value));
    CHECK(napi_resolve_deferred(result->env, result->deferred, value));
}

static uv_loop_t* loop_for(napi_env env) {
    uv_loop_t* loop;
    CHECK(napi_get_uv_event_loop(env, &loop));
    if (loop != uv_default_loop()) abort();
    return loop;
}

typedef struct {
    outcome result;
    uv_timer_t timer;
} timer_data;

static void close_timer(uv_handle_t* handle) {
    timer_data* data = handle->data;
    if (!uv_is_closing(handle)) abort();
    resolve(&data->result);
    free(data);
}

static void on_timer(uv_timer_t* timer) {
    timer_data* data = timer->data;
    ++data->result.count;
    if (data->result.count == 3) {
        CHECK(uv_timer_stop(timer));
        if (uv_is_active((uv_handle_t*)timer)) abort();
        uv_close((uv_handle_t*)timer, close_timer);
    }
}

static napi_value repeating_timer(napi_env env, napi_callback_info info) {
    (void)info;
    uv_loop_t* loop = loop_for(env);
    timer_data* data = calloc(1, sizeof(*data));
    napi_value value = promise(env, &data->result);
    CHECK(uv_timer_init(loop, &data->timer));
    uv_handle_set_data((uv_handle_t*)&data->timer, data);
    if (uv_handle_get_data((uv_handle_t*)&data->timer) != data) abort();
    if (uv_handle_get_loop((uv_handle_t*)&data->timer) != loop) abort();
    if (uv_handle_get_type((uv_handle_t*)&data->timer) != UV_TIMER) abort();
    if (uv_handle_size(UV_TIMER) != sizeof(uv_timer_t)) abort();
    CHECK(uv_timer_start(&data->timer, on_timer, 1, 2));
    uv_unref((uv_handle_t*)&data->timer);
    if (uv_has_ref((uv_handle_t*)&data->timer)) abort();
    uv_ref((uv_handle_t*)&data->timer);
    if (!uv_has_ref((uv_handle_t*)&data->timer)) abort();
    if (uv_timer_get_repeat(&data->timer) != 2) abort();
    uv_timer_set_repeat(&data->timer, 1);
    CHECK(uv_timer_again(&data->timer));
    return value;
}

typedef struct {
    outcome result;
    uv_async_t async;
    uv_thread_t owner;
} async_data;

static void close_async(uv_handle_t* handle) {
    async_data* data = handle->data;
    resolve(&data->result);
    free(data);
}

static void on_async(uv_async_t* handle) {
    async_data* data = handle->data;
    uv_thread_t current = uv_thread_self();
    if (!uv_thread_equal(&data->owner, &current)) abort();
    ++data->result.count;
    uv_close((uv_handle_t*)handle, close_async);
}

static void send_async(void* raw) {
    async_data* data = raw;
    for (int i = 0; i < 100; ++i) CHECK(uv_async_send(&data->async));
}

static napi_value cross_thread(napi_env env, napi_callback_info info) {
    (void)info;
    uv_loop_t* loop = loop_for(env);
    async_data* data = calloc(1, sizeof(*data));
    data->owner = uv_thread_self();
    napi_value value = promise(env, &data->result);
    CHECK(uv_async_init(loop, &data->async, on_async));
    data->async.data = data;
    uv_unref((uv_handle_t*)&data->async);
    uv_thread_t thread;
    CHECK(uv_thread_create(&thread, send_async, data));
    CHECK(uv_thread_join(&thread));
    return value;
}

typedef struct {
    outcome result;
    uv_work_t work;
    uv_thread_t owner;
} work_data;

static void execute_work(uv_work_t* req) {
    work_data* data = req->data;
    uv_thread_t current = uv_thread_self();
    if (uv_thread_equal(&data->owner, &current)) abort();
    data->result.count = 42;
}

static void complete_work(uv_work_t* req, int status) {
    CHECK(status);
    work_data* data = req->data;
    uv_thread_t current = uv_thread_self();
    if (!uv_thread_equal(&data->owner, &current)) abort();
    resolve(&data->result);
    free(data);
}

static napi_value work(napi_env env, napi_callback_info info) {
    (void)info;
    work_data* data = calloc(1, sizeof(*data));
    data->owner = uv_thread_self();
    napi_value value = promise(env, &data->result);
    uv_req_set_data((uv_req_t*)&data->work, data);
    CHECK(uv_queue_work(loop_for(env), &data->work, execute_work, complete_work));
    if (uv_req_get_type((uv_req_t*)&data->work) != UV_WORK) abort();
    if (uv_req_get_data((uv_req_t*)&data->work) != data) abort();
    if (uv_req_size(UV_WORK) != sizeof(uv_work_t)) abort();
    return value;
}

typedef struct {
    outcome result;
    uv_work_t requests[5];
    atomic_bool release;
    int completed;
} cancel_data;

static void block_worker(uv_work_t* req) {
    cancel_data* data = req->data;
    while (!atomic_load(&data->release)) uv_sleep(1);
}

static void cancelled_worker(uv_work_t* req) {
    (void)req;
    abort();
}

static void after_cancel(uv_work_t* req, int status) {
    cancel_data* data = req->data;
    if (req == &data->requests[4]) {
        if (status != UV_ECANCELED) abort();
        data->result.count = 1;
    } else {
        CHECK(status);
    }
    if (++data->completed == 5) {
        resolve(&data->result);
        free(data);
    }
}

static napi_value cancel_work(napi_env env, napi_callback_info info) {
    (void)info;
    uv_loop_t* loop = loop_for(env);
    cancel_data* data = calloc(1, sizeof(*data));
    atomic_init(&data->release, false);
    napi_value value = promise(env, &data->result);
    for (int i = 0; i < 5; ++i) {
        data->requests[i].data = data;
        CHECK(uv_queue_work(loop, &data->requests[i], i == 4 ? cancelled_worker : block_worker,
                            after_cancel));
    }
    CHECK(uv_cancel((uv_req_t*)&data->requests[4]));
    atomic_store(&data->release, true);
    return value;
}

static atomic_bool gate_open = true;

typedef struct {
    outcome result;
    uv_work_t requests[4];
} gate_data;

static void gated_work(uv_work_t* req) {
    (void)req;
    while (!atomic_load(&gate_open)) uv_sleep(1);
}

static void gated_complete(uv_work_t* req, int status) {
    CHECK(status);
    gate_data* data = req->data;
    if (++data->result.count == 4) {
        resolve(&data->result);
        free(data);
    }
}

static napi_value hold_workers(napi_env env, napi_callback_info info) {
    (void)info;
    if (!atomic_exchange(&gate_open, false)) abort();
    gate_data* data = calloc(1, sizeof(*data));
    napi_value value = promise(env, &data->result);
    uv_loop_t* loop = loop_for(env);
    for (int i = 0; i < 4; ++i) {
        data->requests[i].data = data;
        CHECK(uv_queue_work(loop, &data->requests[i], gated_work, gated_complete));
    }
    return value;
}

static napi_value release_workers(napi_env env, napi_callback_info info) {
    (void)info;
    atomic_store(&gate_open, true);
    napi_value value;
    CHECK(napi_get_undefined(env, &value));
    return value;
}

typedef struct {
    outcome result;
    uv_idle_t idle;
    uv_prepare_t prepare;
    uv_check_t check;
    int closed;
} phase_data;

static void phase_closed(uv_handle_t* handle) {
    phase_data* data = handle->data;
    if (++data->closed == 3) {
        resolve(&data->result);
        free(data);
    }
}

static void idle_phase(uv_idle_t* handle) {
    phase_data* data = handle->data;
    data->result.count = data->result.count * 10 + 1;
    uv_close((uv_handle_t*)handle, phase_closed);
}

static void prepare_phase(uv_prepare_t* handle) {
    phase_data* data = handle->data;
    data->result.count = data->result.count * 10 + 2;
    uv_close((uv_handle_t*)handle, phase_closed);
}

static void check_phase(uv_check_t* handle) {
    phase_data* data = handle->data;
    data->result.count = data->result.count * 10 + 3;
    uv_close((uv_handle_t*)handle, phase_closed);
}

static void walk(uv_handle_t* handle, void* arg) {
    (void)handle;
    ++*(int*)arg;
}

static napi_value phases(napi_env env, napi_callback_info info) {
    (void)info;
    uv_loop_t* loop = loop_for(env);
    phase_data* data = calloc(1, sizeof(*data));
    napi_value value = promise(env, &data->result);
    CHECK(uv_idle_init(loop, &data->idle));
    CHECK(uv_prepare_init(loop, &data->prepare));
    CHECK(uv_check_init(loop, &data->check));
    data->idle.data = data;
    data->prepare.data = data;
    data->check.data = data;
    CHECK(uv_idle_start(&data->idle, idle_phase));
    CHECK(uv_prepare_start(&data->prepare, prepare_phase));
    CHECK(uv_check_start(&data->check, check_phase));
    int count = 0;
    uv_walk(loop, walk, &count);
    if (count < 3 || !uv_loop_alive(loop)) abort();
    return value;
}

typedef struct {
    outcome result;
    uv_poll_t poll;
#ifdef _WIN32
    SOCKET descriptors[2];
#else
    int descriptors[2];
#endif
} poll_data;

static void poll_closed(uv_handle_t* handle) {
    poll_data* data = handle->data;
#ifdef _WIN32
    closesocket(data->descriptors[0]);
    closesocket(data->descriptors[1]);
    WSACleanup();
#else
    close(data->descriptors[0]);
    close(data->descriptors[1]);
#endif
    resolve(&data->result);
    free(data);
}

static void readable(uv_poll_t* handle, int status, int events) {
    CHECK(status);
    poll_data* data = handle->data;
    if (!(events & UV_READABLE)) abort();
    unsigned char byte;
#ifdef _WIN32
    if (recv(data->descriptors[0], (char*)&byte, 1, 0) != 1) abort();
#else
    if (read(data->descriptors[0], &byte, 1) != 1) abort();
#endif
    data->result.count = byte;
    CHECK(uv_poll_stop(handle));
    uv_close((uv_handle_t*)handle, poll_closed);
}

static napi_value pipe_poll(napi_env env, napi_callback_info info) {
    (void)info;
    poll_data* data = calloc(1, sizeof(*data));
    napi_value value = promise(env, &data->result);
#ifdef _WIN32
    WSADATA ws;
    CHECK(WSAStartup(MAKEWORD(2, 2), &ws));
    SOCKET listener = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (listener == INVALID_SOCKET) abort();
    struct sockaddr_in address = {0};
    address.sin_family = AF_INET;
    address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    CHECK(bind(listener, (struct sockaddr*)&address, sizeof(address)));
    CHECK(listen(listener, 1));
    int length = sizeof(address);
    CHECK(getsockname(listener, (struct sockaddr*)&address, &length));
    data->descriptors[1] = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (data->descriptors[1] == INVALID_SOCKET) abort();
    CHECK(connect(data->descriptors[1], (struct sockaddr*)&address, length));
    data->descriptors[0] = accept(listener, NULL, NULL);
    if (data->descriptors[0] == INVALID_SOCKET) abort();
    closesocket(listener);
    CHECK(uv_poll_init_socket(loop_for(env), &data->poll, data->descriptors[0]));
#else
    CHECK(pipe(data->descriptors));
    CHECK(uv_poll_init(loop_for(env), &data->poll, data->descriptors[0]));
#endif
    data->poll.data = data;
    uv_os_fd_t fd;
    CHECK(uv_fileno((uv_handle_t*)&data->poll, &fd));
    if ((uintptr_t)fd != (uintptr_t)data->descriptors[0]) abort();
    CHECK(uv_poll_start(&data->poll, UV_READABLE, readable));
#ifdef _WIN32
    if (send(data->descriptors[1], "*", 1, 0) != 1) abort();
#else
    if (write(data->descriptors[1], "*", 1) != 1) abort();
#endif
    return value;
}

static void standalone_timer(uv_timer_t* timer) {
    int* count = timer->data;
    ++*count;
    uv_close((uv_handle_t*)timer, NULL);
}

#if defined(__APPLE__) || defined(__linux__) || defined(__FreeBSD__) || defined(__OpenBSD__) || defined(__NetBSD__) || defined(__DragonFly__)
static napi_value backend_fd(napi_env env, napi_callback_info info) {
    (void)info;
    uv_loop_t loop;
    uv_async_t async;
    CHECK(uv_loop_init(&loop));
    int fd = uv_backend_fd(&loop);
    if (fd < 0) abort();
    CHECK(uv_async_init(&loop, &async, NULL));
    CHECK(uv_async_send(&async));
    struct pollfd descriptor = { .fd = fd, .events = POLLIN };
    if (poll(&descriptor, 1, 1000) != 1 || !(descriptor.revents & POLLIN)) abort();
    uv_run(&loop, UV_RUN_NOWAIT);
    descriptor.revents = 0;
    if (poll(&descriptor, 1, 0) != 0) abort();
    uv_close((uv_handle_t*)&async, NULL);
    CHECK(uv_run(&loop, UV_RUN_DEFAULT));
    CHECK(uv_loop_close(&loop));
    napi_value result;
    CHECK(napi_get_boolean(env, true, &result));
    return result;
}
#endif

static napi_value standalone(napi_env env, napi_callback_info info) {
    (void)info;
    uv_loop_t loop;
    uv_timer_t timer;
    int count = 0;
    CHECK(uv_loop_init(&loop));
    CHECK(uv_timer_init(&loop, &timer));
    timer.data = &count;
    CHECK(uv_timer_start(&timer, standalone_timer, 1, 0));
    CHECK(uv_run(&loop, UV_RUN_DEFAULT));
    CHECK(uv_loop_close(&loop));
    napi_value result;
    CHECK(napi_create_int32(env, count, &result));
    return result;
}

NAPI_MODULE_INIT() {
    const napi_property_descriptor properties[] = {
        {"repeatingTimer", NULL, repeating_timer, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"crossThread", NULL, cross_thread, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"work", NULL, work, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"cancelWork", NULL, cancel_work, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"holdWorkers", NULL, hold_workers, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"releaseWorkers", NULL, release_workers, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"phases", NULL, phases, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"pipePoll", NULL, pipe_poll, NULL, NULL, NULL, napi_default_jsproperty, NULL},
#if defined(__APPLE__) || defined(__linux__) || defined(__FreeBSD__) || defined(__OpenBSD__) || defined(__NetBSD__) || defined(__DragonFly__)
        {"backendFd", NULL, backend_fd, NULL, NULL, NULL, napi_default_jsproperty, NULL},
#endif
        {"standalone", NULL, standalone, NULL, NULL, NULL, napi_default_jsproperty, NULL},
    };
    CHECK(
        napi_define_properties(env, exports, sizeof(properties) / sizeof(*properties), properties));
    return exports;
}
