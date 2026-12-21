#include "runtime.hpp"

#include <uv.h>

#include <chrono>
#include <cstdio>
#include <sys/time.h>

namespace {

struct ThreadEntry {
    uv_thread_cb callback;
    void* argument;
};

void* thread_entry(void* raw) {
    auto entry = std::unique_ptr<ThreadEntry>(static_cast<ThreadEntry*>(raw));
    entry->callback(entry->argument);
    return nullptr;
}

} // namespace

unsigned int uv_version() {
    return UV_VERSION_HEX;
}

const char* uv_version_string() {
    return "1.51.0-pineapple";
}

int uv_translate_sys_error(int error) {
    return error <= 0 ? error : -error;
}

const char* uv_err_name(int error) {
    switch (error) {
#define XX(code, message)                                                                          \
    case UV_##code:                                                                                \
        return #code;
        UV_ERRNO_MAP(XX)
#undef XX
    default:
        return "UNKNOWN";
    }
}

const char* uv_strerror(int error) {
    switch (error) {
#define XX(code, message)                                                                          \
    case UV_##code:                                                                                \
        return message;
        UV_ERRNO_MAP(XX)
#undef XX
    default:
        return "Unknown system error";
    }
}

char* uv_strerror_r(int error, char* buffer, size_t size) {
    if (buffer && size) std::snprintf(buffer, size, "%s", uv_strerror(error));
    return buffer;
}

char* uv_err_name_r(int error, char* buffer, size_t size) {
    if (buffer && size) std::snprintf(buffer, size, "%s", uv_err_name(error));
    return buffer;
}

uv_buf_t uv_buf_init(char* base, unsigned int length) {
    uv_buf_t buffer;
    buffer.base = base;
    buffer.len = length;
    return buffer;
}

void uv_sleep(unsigned int ms) {
    std::this_thread::sleep_for(std::chrono::milliseconds(ms));
}

int uv_gettimeofday(uv_timeval64_t* result) {
    if (!result) return UV_EINVAL;
    timeval value;
    if (gettimeofday(&value, nullptr) < 0) return -errno;
    result->tv_sec = value.tv_sec;
    result->tv_usec = value.tv_usec;
    return 0;
}

int uv_clock_gettime(uv_clock_id clock, uv_timespec64_t* result) {
    if (!result || (clock != UV_CLOCK_MONOTONIC && clock != UV_CLOCK_REALTIME)) return UV_EINVAL;
    timespec value;
    if (clock_gettime(clock == UV_CLOCK_MONOTONIC ? CLOCK_MONOTONIC : CLOCK_REALTIME, &value) < 0)
        return -errno;
    result->tv_sec = value.tv_sec;
    result->tv_nsec = value.tv_nsec;
    return 0;
}

int uv_mutex_init(uv_mutex_t* mutex) {
    return -pthread_mutex_init(mutex, nullptr);
}

int uv_mutex_init_recursive(uv_mutex_t* mutex) {
    pthread_mutexattr_t attr;
    int result = pthread_mutexattr_init(&attr);
    if (result) return -result;
    result = pthread_mutexattr_settype(&attr, PTHREAD_MUTEX_RECURSIVE);
    if (!result) result = pthread_mutex_init(mutex, &attr);
    pthread_mutexattr_destroy(&attr);
    return -result;
}

void uv_mutex_destroy(uv_mutex_t* mutex) {
    pthread_mutex_destroy(mutex);
}
void uv_mutex_lock(uv_mutex_t* mutex) {
    pthread_mutex_lock(mutex);
}
int uv_mutex_trylock(uv_mutex_t* mutex) {
    return -pthread_mutex_trylock(mutex);
}
void uv_mutex_unlock(uv_mutex_t* mutex) {
    pthread_mutex_unlock(mutex);
}

int uv_rwlock_init(uv_rwlock_t* lock) {
    return -pthread_rwlock_init(lock, nullptr);
}
void uv_rwlock_destroy(uv_rwlock_t* lock) {
    pthread_rwlock_destroy(lock);
}
void uv_rwlock_rdlock(uv_rwlock_t* lock) {
    pthread_rwlock_rdlock(lock);
}
int uv_rwlock_tryrdlock(uv_rwlock_t* lock) {
    return -pthread_rwlock_tryrdlock(lock);
}
void uv_rwlock_rdunlock(uv_rwlock_t* lock) {
    pthread_rwlock_unlock(lock);
}
void uv_rwlock_wrlock(uv_rwlock_t* lock) {
    pthread_rwlock_wrlock(lock);
}
int uv_rwlock_trywrlock(uv_rwlock_t* lock) {
    return -pthread_rwlock_trywrlock(lock);
}
void uv_rwlock_wrunlock(uv_rwlock_t* lock) {
    pthread_rwlock_unlock(lock);
}

int uv_cond_init(uv_cond_t* cond) {
#ifdef __APPLE__
    return -pthread_cond_init(cond, nullptr);
#else
    pthread_condattr_t attr;
    int result = pthread_condattr_init(&attr);
    if (result) return -result;
    result = pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    if (!result) result = pthread_cond_init(cond, &attr);
    pthread_condattr_destroy(&attr);
    return -result;
#endif
}

void uv_cond_destroy(uv_cond_t* cond) {
    pthread_cond_destroy(cond);
}
void uv_cond_signal(uv_cond_t* cond) {
    pthread_cond_signal(cond);
}
void uv_cond_broadcast(uv_cond_t* cond) {
    pthread_cond_broadcast(cond);
}
void uv_cond_wait(uv_cond_t* cond, uv_mutex_t* mutex) {
    pthread_cond_wait(cond, mutex);
}

int uv_cond_timedwait(uv_cond_t* cond, uv_mutex_t* mutex, uint64_t timeout) {
    timespec value;
#ifdef __APPLE__
    value.tv_sec = timeout / 1000000000;
    value.tv_nsec = timeout % 1000000000;
    return -pthread_cond_timedwait_relative_np(cond, mutex, &value);
#else
    if (clock_gettime(CLOCK_MONOTONIC, &value) < 0) return -errno;
    value.tv_sec += timeout / 1000000000;
    value.tv_nsec += timeout % 1000000000;
    if (value.tv_nsec >= 1000000000) {
        ++value.tv_sec;
        value.tv_nsec -= 1000000000;
    }
    return -pthread_cond_timedwait(cond, mutex, &value);
#endif
}

void uv_once(uv_once_t* once, void (*callback)(void)) {
    pthread_once(once, callback);
}
int uv_key_create(uv_key_t* key) {
    return -pthread_key_create(key, nullptr);
}
void uv_key_delete(uv_key_t* key) {
    pthread_key_delete(*key);
}
void* uv_key_get(uv_key_t* key) {
    return pthread_getspecific(*key);
}
void uv_key_set(uv_key_t* key, void* value) {
    pthread_setspecific(*key, value);
}

int uv_thread_create_ex(uv_thread_t* thread, const uv_thread_options_t* options,
                        uv_thread_cb callback, void* argument) {
    if (!thread || !callback) return UV_EINVAL;
    if (options && options->flags & ~UV_THREAD_HAS_STACK_SIZE) return UV_EINVAL;
    pthread_attr_t attr;
    int result = pthread_attr_init(&attr);
    if (result) return -result;
    if (options && (options->flags & UV_THREAD_HAS_STACK_SIZE) && options->stack_size) {
        result = pthread_attr_setstacksize(&attr, options->stack_size);
    }
    auto entry = std::make_unique<ThreadEntry>(ThreadEntry{callback, argument});
    if (!result) {
        result = pthread_create(thread, &attr, thread_entry, entry.get());
        if (!result) entry.release();
    }
    pthread_attr_destroy(&attr);
    return -result;
}

int uv_thread_create(uv_thread_t* thread, uv_thread_cb callback, void* argument) {
    return uv_thread_create_ex(thread, nullptr, callback, argument);
}

uv_thread_t uv_thread_self() {
    return pthread_self();
}
int uv_thread_join(uv_thread_t* thread) {
    return -pthread_join(*thread, nullptr);
}
int uv_thread_detach(uv_thread_t* thread) {
    return -pthread_detach(*thread);
}
int uv_thread_equal(const uv_thread_t* left, const uv_thread_t* right) {
    return pthread_equal(*left, *right);
}
