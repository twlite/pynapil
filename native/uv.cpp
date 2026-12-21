#include "runtime.hpp"

#include <cstdlib>
#include <dlfcn.h>

using namespace pineapple;

namespace {

struct Uv {
    void* library = nullptr;
    size_t (*loop_size)() = nullptr;
    int (*loop_init)(uv_loop_s*) = nullptr;
    int (*loop_close)(uv_loop_s*) = nullptr;
    int (*run)(uv_loop_s*, int) = nullptr;
};

Uv uv;
std::once_flag initialized;

} // namespace

void pineapple::initialize_uv() {
    std::call_once(initialized, [] {
        const char* override_path = std::getenv("PINEAPPLE_LIBUV");
        if (override_path) {
            uv.library = dlopen(override_path, RTLD_NOW | RTLD_GLOBAL);
        } else {
#ifdef __APPLE__
            const char* names[] = {"libuv.1.dylib", "libuv.dylib", "/opt/homebrew/lib/libuv.dylib",
                                   "/usr/local/lib/libuv.dylib"};
#else
            const char* names[] = {"libuv.so.1", "libuv.so"};
#endif
            for (auto name : names) {
                uv.library = dlopen(name, RTLD_NOW | RTLD_GLOBAL);
                if (uv.library) break;
            }
        }
        if (!uv.library) return;
        uv.loop_size = reinterpret_cast<decltype(uv.loop_size)>(dlsym(uv.library, "uv_loop_size"));
        uv.loop_init = reinterpret_cast<decltype(uv.loop_init)>(dlsym(uv.library, "uv_loop_init"));
        uv.loop_close =
            reinterpret_cast<decltype(uv.loop_close)>(dlsym(uv.library, "uv_loop_close"));
        uv.run = reinterpret_cast<decltype(uv.run)>(dlsym(uv.library, "uv_run"));
        if (!uv.loop_size || !uv.loop_init || !uv.loop_close || !uv.run) {
            dlclose(uv.library);
            uv = Uv{};
        }
    });
}

napi_status napi_get_uv_event_loop(napi_env env, uv_loop_s** result) {
    REQUIRE(env, env && result && env->owner == std::this_thread::get_id());
    initialize_uv();
    *result = nullptr;
    if (!uv.library) return status(env, napi_generic_failure);
    if (!env->uv_loop) {
        auto loop = static_cast<uv_loop_s*>(std::calloc(1, uv.loop_size()));
        if (!loop) return status(env, napi_generic_failure);
        if (uv.loop_init(loop) != 0) {
            std::free(loop);
            return status(env, napi_generic_failure);
        }
        env->uv_loop = loop;
    }
    *result = env->uv_loop;
    return status(env, napi_ok);
}

void pineapple::poll_uv(napi_env env) {
    if (!env->uv_loop || env->uv_running) return;
    env->uv_running = true;
    // UV_RUN_NOWAIT is the stable libuv enum value 2.
    uv.run(env->uv_loop, 2);
    env->uv_running = false;
}

void pineapple::close_uv(napi_env env) {
    if (!env->uv_loop) return;
    poll_uv(env);
    if (uv.loop_close(env->uv_loop) == 0) {
        std::free(env->uv_loop);
        env->uv_loop = nullptr;
    }
}
