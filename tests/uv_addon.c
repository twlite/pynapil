#include <node_api.h>
#include <stdlib.h>
#include <uv.h>

typedef struct {
    uv_timer_t timer;
    napi_env env;
    napi_deferred deferred;
} timer_data;

static void close_timer(uv_handle_t* handle) {
    free(handle->data);
}

static void on_timer(uv_timer_t* timer) {
    timer_data* data = timer->data;
    napi_value value;
    napi_create_int32(data->env, 42, &value);
    napi_resolve_deferred(data->env, data->deferred, value);
    uv_close((uv_handle_t*)timer, close_timer);
}

static napi_value delay(napi_env env, napi_callback_info info) {
    (void)info;
    uv_loop_t* loop;
    if (napi_get_uv_event_loop(env, &loop) != napi_ok) {
        napi_throw_error(env, NULL, "libuv unavailable");
        return NULL;
    }
    timer_data* data = calloc(1, sizeof(timer_data));
    if (!data) return NULL;
    napi_value promise;
    data->env = env;
    if (napi_create_promise(env, &data->deferred, &promise) != napi_ok) return NULL;
    if (uv_timer_init(loop, &data->timer) != 0) return NULL;
    data->timer.data = data;
    if (uv_timer_start(&data->timer, on_timer, 10, 0) != 0) return NULL;
    return promise;
}

NAPI_MODULE_INIT() {
    napi_value function;
    if (napi_create_function(env, "delay", NAPI_AUTO_LENGTH, delay, NULL, &function) != napi_ok)
        return NULL;
    if (napi_set_named_property(env, exports, "delay", function) != napi_ok) return NULL;
    return exports;
}
