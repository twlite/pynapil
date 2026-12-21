#include <node_api.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(expression)                                                                          \
    do {                                                                                           \
        napi_status code = (expression);                                                           \
        if (code != napi_ok) {                                                                     \
            bool pending = false;                                                                  \
            napi_is_exception_pending(env, &pending);                                              \
            if (!pending) napi_throw_error(env, NULL, #expression);                                \
            return NULL;                                                                           \
        }                                                                                          \
    } while (0)

static napi_value echo(napi_env env, napi_callback_info info) {
    napi_value value;
    size_t argc = 1;
    CHECK(napi_get_cb_info(env, info, &argc, &value, NULL, NULL));
    return value;
}

static napi_value add(napi_env env, napi_callback_info info) {
    size_t argc = 2;
    napi_value args[2], result;
    double a, b;
    CHECK(napi_get_cb_info(env, info, &argc, args, NULL, NULL));
    if (argc != 2) {
        napi_throw_type_error(env, "ARG_COUNT", "Expected two numbers");
        return NULL;
    }
    CHECK(napi_get_value_double(env, args[0], &a));
    CHECK(napi_get_value_double(env, args[1], &b));
    CHECK(napi_create_double(env, a + b, &result));
    return result;
}

static napi_value call_python(napi_env env, napi_callback_info info) {
    napi_value args[2], recv, result;
    size_t argc = 2;
    CHECK(napi_get_cb_info(env, info, &argc, args, NULL, NULL));
    CHECK(napi_get_undefined(env, &recv));
    CHECK(napi_call_function(env, recv, args[0], 1, &args[1], &result));
    return result;
}

static napi_value value_types(napi_env env, napi_callback_info info) {
    napi_value args[8], result, type;
    size_t argc = 8;
    CHECK(napi_get_cb_info(env, info, &argc, args, NULL, NULL));
    CHECK(napi_create_array(env, &result));
    for (size_t i = 0; i < argc && i < 8; i++) {
        napi_valuetype value;
        CHECK(napi_typeof(env, args[i], &value));
        CHECK(napi_create_int32(env, value, &type));
        CHECK(napi_set_element(env, result, (uint32_t)i, type));
    }
    return result;
}

static napi_value text_roundtrip(napi_env env, napi_callback_info info) {
    napi_value arg, result;
    size_t argc = 1, length;
    CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
    CHECK(napi_get_value_string_utf16(env, arg, NULL, 0, &length));
    char16_t* chars = calloc(length + 1, sizeof(char16_t));
    if (!chars) return NULL;
    napi_status ret = napi_get_value_string_utf16(env, arg, chars, length + 1, &length);
    if (ret == napi_ok) ret = napi_create_string_utf16(env, chars, length, &result);
    free(chars);
    CHECK(ret);
    return result;
}

static napi_value utf8(napi_env env, napi_callback_info info) {
    napi_value arg, result;
    size_t argc = 1, length;
    CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
    CHECK(napi_get_value_string_utf8(env, arg, NULL, 0, &length));
    char* bytes = malloc(length + 1);
    if (!bytes) return NULL;
    napi_status ret = napi_get_value_string_utf8(env, arg, bytes, length + 1, &length);
    if (ret == napi_ok) ret = napi_create_buffer_copy(env, length, bytes, NULL, &result);
    free(bytes);
    CHECK(ret);
    return result;
}

static napi_value latin1(napi_env env, napi_callback_info info) {
    napi_value arg, result;
    size_t argc = 1, length;
    CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
    CHECK(napi_get_value_string_latin1(env, arg, NULL, 0, &length));
    char* bytes = malloc(length + 1);
    if (!bytes) return NULL;
    napi_status ret = napi_get_value_string_latin1(env, arg, bytes, length + 1, &length);
    if (ret == napi_ok) ret = napi_create_buffer_copy(env, length, bytes, NULL, &result);
    free(bytes);
    CHECK(ret);
    return result;
}

static napi_value detach(napi_env env, napi_callback_info info) {
    napi_value view, buffer, result;
    size_t argc = 1;
    bool detached;
    CHECK(napi_get_cb_info(env, info, &argc, &view, NULL, NULL));
    CHECK(napi_get_typedarray_info(env, view, NULL, NULL, NULL, &buffer, NULL));
    CHECK(napi_detach_arraybuffer(env, buffer));
    CHECK(napi_is_detached_arraybuffer(env, buffer, &detached));
    CHECK(napi_get_boolean(env, detached, &result));
    return result;
}

static napi_value scopes(napi_env env, napi_callback_info info) {
    (void)info;
    napi_escapable_handle_scope scope;
    napi_value value, result;
    CHECK(napi_open_escapable_handle_scope(env, &scope));
    CHECK(napi_create_int32(env, 42, &value));
    CHECK(napi_escape_handle(env, scope, value, &result));
    if (napi_escape_handle(env, scope, value, &result) != napi_escape_called_twice) return NULL;
    CHECK(napi_close_escapable_handle_scope(env, scope));
    double number;
    if (napi_get_value_double(env, value, &number) != napi_invalid_arg) return NULL;
    return result;
}

static napi_value bigint(napi_env env, napi_callback_info info) {
    (void)info;
    napi_value value;
    uint64_t input[] = {5, 7};
    CHECK(napi_create_bigint_words(env, 1, 2, input, &value));
    size_t count;
    CHECK(napi_get_value_bigint_words(env, value, NULL, &count, NULL));
    if (count != 2) return NULL;
    uint64_t words[2];
    int sign;
    CHECK(napi_get_value_bigint_words(env, value, &sign, &count, words));
    if (sign != 1 || words[0] != 5 || words[1] != 7) return NULL;
    return value;
}

static napi_value view(napi_env env, napi_callback_info info) {
    (void)info;
    napi_value parent, result;
    uint8_t* data;
    CHECK(napi_create_arraybuffer(env, 8, (void**)&data, &parent));
    data[2] = 42;
    data[3] = 17;
    CHECK(napi_create_typedarray(env, napi_uint8_array, 3, parent, 2, &result));
    return result;
}

static napi_value buffer(napi_env env, napi_callback_info info) {
    napi_value arg, result;
    size_t argc = 1, length;
    void* data;
    CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
    CHECK(napi_get_buffer_info(env, arg, &data, &length));
    CHECK(napi_create_buffer_copy(env, length, data, NULL, &result));
    return result;
}

static int finalized = 0;

static void finalize_external(napi_env env, void* data, void* hint) {
    (void)env;
    (void)hint;
    free(data);
    ++finalized;
}

static napi_value external_buffer(napi_env env, napi_callback_info info) {
    (void)info;
    napi_value result;
    uint8_t* data = malloc(3);
    if (!data) return NULL;
    memcpy(data, "abc", 3);
    CHECK(napi_create_external_buffer(env, 3, data, finalize_external, NULL, &result));
    return result;
}

static napi_value finalized_count(napi_env env, napi_callback_info info) {
    (void)info;
    napi_value result;
    CHECK(napi_create_int32(env, finalized, &result));
    return result;
}

static napi_value constructor(napi_env env, napi_callback_info info) {
    napi_value self, target, arg;
    size_t argc = 1;
    CHECK(napi_get_new_target(env, info, &target));
    if (!target) return NULL;
    CHECK(napi_get_cb_info(env, info, &argc, &arg, &self, NULL));
    int32_t* value = malloc(sizeof(int32_t));
    if (!value) return NULL;
    CHECK(napi_get_value_int32(env, arg, value));
    CHECK(napi_wrap(env, self, value, finalize_external, NULL, NULL));
    const napi_type_tag tag = {12, 34};
    CHECK(napi_type_tag_object(env, self, &tag));
    return self;
}

static napi_value get_value(napi_env env, napi_callback_info info) {
    napi_value self, result;
    int32_t* value;
    bool tagged;
    const napi_type_tag tag = {12, 34};
    CHECK(napi_get_cb_info(env, info, NULL, NULL, &self, NULL));
    CHECK(napi_check_object_type_tag(env, self, &tag, &tagged));
    if (!tagged) return NULL;
    CHECK(napi_unwrap(env, self, (void**)&value));
    CHECK(napi_create_int32(env, *value, &result));
    return result;
}

static napi_value set_value(napi_env env, napi_callback_info info) {
    napi_value self, arg;
    int32_t* value;
    size_t argc = 1;
    CHECK(napi_get_cb_info(env, info, &argc, &arg, &self, NULL));
    CHECK(napi_unwrap(env, self, (void**)&value));
    CHECK(napi_get_value_int32(env, arg, value));
    return NULL;
}

static napi_ref saved_ref;

static napi_value save_ref(napi_env env, napi_callback_info info) {
    napi_value arg;
    size_t argc = 1;
    CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
    if (saved_ref) CHECK(napi_delete_reference(env, saved_ref));
    CHECK(napi_create_reference(env, arg, 0, &saved_ref));
    return NULL;
}

static napi_value load_ref(napi_env env, napi_callback_info info) {
    (void)info;
    napi_value result = NULL;
    if (saved_ref) CHECK(napi_get_reference_value(env, saved_ref, &result));
    return result;
}

typedef struct {
    napi_deferred deferred;
    napi_async_work work;
    napi_threadsafe_function tsfn;
    int number;
} job;

static void execute(napi_env env, void* raw) {
    (void)env;
    job* data = raw;
    data->number = 42;
    if (data->tsfn) {
        napi_call_threadsafe_function(data->tsfn, NULL, napi_tsfn_nonblocking);
        napi_release_threadsafe_function(data->tsfn, napi_tsfn_release);
    }
}

static void complete(napi_env env, napi_status status, void* raw) {
    job* data = raw;
    napi_value result;
    napi_create_int32(env, data->number, &result);
    if (status == napi_ok)
        napi_resolve_deferred(env, data->deferred, result);
    else
        napi_reject_deferred(env, data->deferred, result);
    napi_delete_async_work(env, data->work);
    free(data);
}

static napi_value asynchronous(napi_env env, napi_callback_info info) {
    napi_value arg, name, promise;
    size_t argc = 1;
    CHECK(napi_get_cb_info(env, info, &argc, &arg, NULL, NULL));
    CHECK(napi_create_string_utf8(env, "job", NAPI_AUTO_LENGTH, &name));
    job* data = calloc(1, sizeof(job));
    if (!data) return NULL;
    CHECK(napi_create_promise(env, &data->deferred, &promise));
    if (argc) {
        CHECK(napi_create_threadsafe_function(env, arg, NULL, name, 1, 1, NULL, NULL, NULL, NULL,
                                              &data->tsfn));
    }
    CHECK(napi_create_async_work(env, NULL, name, execute, complete, data, &data->work));
    CHECK(napi_queue_async_work(env, data->work));
    return promise;
}

static napi_value version(napi_env env, napi_callback_info info) {
    (void)info;
    uint32_t version;
    napi_value result;
    CHECK(napi_get_version(env, &version));
    CHECK(napi_create_uint32(env, version, &result));
    return result;
}

NAPI_MODULE_INIT() {
    const napi_property_descriptor properties[] = {
        {"echo", NULL, echo, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"add", NULL, add, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"callPython", NULL, call_python, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"valueTypes", NULL, value_types, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"textRoundtrip", NULL, text_roundtrip, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"utf8", NULL, utf8, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"latin1", NULL, latin1, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"detach", NULL, detach, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"scopes", NULL, scopes, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"bigint", NULL, bigint, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"view", NULL, view, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"buffer", NULL, buffer, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"externalBuffer", NULL, external_buffer, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"finalizedCount", NULL, finalized_count, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"saveRef", NULL, save_ref, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"loadRef", NULL, load_ref, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"asynchronous", NULL, asynchronous, NULL, NULL, NULL, napi_default_jsproperty, NULL},
        {"version", NULL, version, NULL, NULL, NULL, napi_default_jsproperty, NULL},
    };
    CHECK(
        napi_define_properties(env, exports, sizeof(properties) / sizeof(*properties), properties));
    const napi_property_descriptor members[] = {
        {"value", NULL, NULL, get_value, set_value, NULL, napi_configurable, NULL},
        {"get", NULL, get_value, NULL, NULL, NULL, napi_default_method, NULL},
    };
    napi_value cls;
    CHECK(napi_define_class(env, "Counter", NAPI_AUTO_LENGTH, constructor, NULL,
                            sizeof(members) / sizeof(*members), members, &cls));
    CHECK(napi_set_named_property(env, exports, "Counter", cls));
    return exports;
}
