#include <node_api.h>
#include <stdlib.h>
#include <windows.h>

static napi_value load_nested(napi_env env, napi_callback_info info) {
    napi_value filename;
    size_t argc = 1;
    size_t length;
    if (napi_get_cb_info(env, info, &argc, &filename, NULL, NULL) != napi_ok || argc != 1)
        return NULL;
    if (napi_get_value_string_utf16(env, filename, NULL, 0, &length) != napi_ok) return NULL;
    wchar_t* path = calloc(length + 1, sizeof(wchar_t));
    if (!path) return NULL;
    napi_status status =
        napi_get_value_string_utf16(env, filename, (char16_t*)path, length + 1, NULL);
    if (status != napi_ok) {
        free(path);
        return NULL;
    }
    HMODULE library = LoadLibraryExW(
        path, NULL, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    free(path);
    if (!library) {
        napi_throw_error(env, NULL, "Cannot load nested addon");
        return NULL;
    }
    napi_addon_register_func registration =
        (napi_addon_register_func)GetProcAddress(library, "napi_register_module_v1");
    napi_value exports = NULL;
    if (!registration) {
        napi_throw_error(env, NULL, "Cannot resolve nested initializer");
    } else if (napi_create_object(env, &exports) == napi_ok) {
        exports = registration(env, exports);
    }
    /* The host must retain the nested library while its exports remain callable. */
    FreeLibrary(library);
    return exports;
}

NAPI_MODULE_INIT() {
    napi_value function;
    if (napi_create_function(env, "loadNested", NAPI_AUTO_LENGTH, load_nested, NULL, &function) !=
        napi_ok)
        return NULL;
    if (napi_set_named_property(env, exports, "loadNested", function) != napi_ok) return NULL;
    return exports;
}
