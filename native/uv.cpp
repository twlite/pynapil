#include "runtime.hpp"

#include <uv.h>

#include <chrono>
#include <climits>
#include <fcntl.h>
#include <poll.h>
#include <unordered_map>

using namespace pineapple;

namespace {

using Clock = std::chrono::steady_clock;

uint64_t monotonic_ms() {
    return std::chrono::duration_cast<std::chrono::milliseconds>(Clock::now().time_since_epoch())
        .count();
}

uint64_t add_timeout(uint64_t now, uint64_t timeout) {
    return timeout > UINT64_MAX - now ? UINT64_MAX : now + timeout;
}

struct Handle;
struct Work;

struct Loop {
    uv_loop_t* address;
    napi_env env;
    std::thread::id owner = std::this_thread::get_id();
    std::condition_variable wake;
    std::vector<std::shared_ptr<Handle>> handles;
    std::vector<std::shared_ptr<Work>> work;
    uint64_t now = monotonic_ms();
    uint64_t sequence = 0;
    bool stopped = false;
    bool running = false;
    bool owned = false;
    bool closing = false;
};

struct Handle {
    uv_handle_t* address;
    std::shared_ptr<Loop> loop;
    uv_handle_type type;
    bool active = false;
    bool referenced = true;
    bool closing = false;
    bool closed = false;
    bool pending = false;
    uv_close_cb close_cb = nullptr;
    uv_async_cb async_cb = nullptr;
    uv_timer_cb timer_cb = nullptr;
    uv_idle_cb idle_cb = nullptr;
    uv_prepare_cb prepare_cb = nullptr;
    uv_check_cb check_cb = nullptr;
    uv_poll_cb poll_cb = nullptr;
    uint64_t deadline = 0;
    uint64_t repeat = 0;
    uint64_t order = 0;
    int fd = -1;
    int events = 0;
};

enum class WorkState { queued, running, cancelled, ready };

struct Work {
    uv_work_t* address;
    std::shared_ptr<Loop> loop;
    uv_work_cb execute;
    uv_after_work_cb complete;
    WorkState state = WorkState::queued;
    int result = 0;
};

struct Registry {
    std::mutex mutex;
    std::unordered_map<uv_loop_t*, std::shared_ptr<Loop>> loops;
    std::unordered_map<const uv_handle_t*, std::shared_ptr<Handle>> handles;
    std::unordered_map<const uv_req_t*, std::shared_ptr<Work>> work;
};

Registry& registry() {
    // Addon workers may still release notifications during process teardown.
    static auto* instance = new Registry;
    return *instance;
}

std::shared_ptr<Loop> find_loop(const uv_loop_t* address) {
    auto& loops = registry().loops;
    auto it = loops.find(const_cast<uv_loop_t*>(address));
    return it == loops.end() ? nullptr : it->second;
}

std::shared_ptr<Handle> find_handle(const uv_handle_t* address) {
    auto& handles = registry().handles;
    auto it = handles.find(address);
    return it == handles.end() ? nullptr : it->second;
}

template <typename T> std::shared_ptr<Handle> find_handle(const T* address, uv_handle_type type) {
    auto handle = find_handle(reinterpret_cast<const uv_handle_t*>(address));
    return handle && handle->type == type ? handle : nullptr;
}

bool owner(const std::shared_ptr<Loop>& loop) {
    return loop && loop->owner == std::this_thread::get_id();
}

bool usable(const std::shared_ptr<Handle>& handle) {
    return handle && owner(handle->loop) && !handle->closing && !handle->loop->closing;
}

void refresh_counts(const std::shared_ptr<Loop>& loop) {
    auto count = std::count_if(loop->handles.begin(), loop->handles.end(), [](const auto& handle) {
        return handle->active && handle->referenced && !handle->closing;
    });
    loop->address->active_handles = static_cast<unsigned int>(count);
    loop->address->active_reqs.count = static_cast<unsigned int>(loop->work.size());
}

bool alive(const std::shared_ptr<Loop>& loop) {
    if (!loop->work.empty()) return true;
    return std::any_of(loop->handles.begin(), loop->handles.end(), [](const auto& handle) {
        return handle->closing || (handle->active && handle->referenced);
    });
}

std::shared_ptr<Loop> create_loop(uv_loop_t* address, napi_env env, bool owned) {
    auto loop = std::make_shared<Loop>();
    loop->address = address;
    loop->env = env;
    loop->owned = owned;
    address->data = nullptr;
    address->active_handles = 0;
    address->active_reqs.count = 0;
    address->stop_flag = 0;
    registry().loops.emplace(address, loop);
    return loop;
}

uv_loop_t* ensure_loop(napi_env env) {
    auto& state = registry();
    std::lock_guard lock(state.mutex);
    if (!env->uv_loop) {
        auto address = std::make_unique<uv_loop_t>();
        create_loop(address.get(), env, true);
        env->uv_loop = address.release();
    }
    return env->uv_loop;
}

int init_handle(uv_loop_t* address, uv_handle_t* raw, uv_handle_type type,
                std::shared_ptr<Handle>* result = nullptr) {
    auto loop = find_loop(address);
    if (!raw || !owner(loop) || loop->closing) return UV_EINVAL;
    auto previous = find_handle(raw);
    if (previous && !previous->closed) return UV_EBUSY;

    auto handle = std::make_shared<Handle>();
    handle->address = raw;
    handle->loop = loop;
    handle->type = type;
    // Only touch the stable public prefix of addon-owned storage.
    raw->loop = address;
    raw->type = type;
    loop->handles.push_back(handle);
    registry().handles.insert_or_assign(raw, handle);
    if (result) *result = handle;
    return 0;
}

int timeout_ms(const std::shared_ptr<Loop>& loop) {
    if (loop->stopped || !alive(loop)) return 0;
    auto now = monotonic_ms();
    uint64_t deadline = UINT64_MAX;
    for (auto& handle : loop->handles) {
        if (handle->closing || handle->pending) return 0;
        if (!handle->active) continue;
        if (handle->type == UV_IDLE) return 0;
        if (handle->type == UV_TIMER) deadline = std::min(deadline, handle->deadline);
        // File descriptor readiness is sampled without blocking the Python owner.
        if (handle->type == UV_POLL) deadline = std::min(deadline, add_timeout(now, 5));
    }
    for (auto& work : loop->work) {
        if (work->state == WorkState::ready) return 0;
    }
    if (deadline == UINT64_MAX) return -1;
    if (deadline <= now) return 0;
    return static_cast<int>(std::min<uint64_t>(deadline - now, INT_MAX));
}

void wait_for_events(const std::shared_ptr<Loop>& loop, std::unique_lock<std::mutex>& lock,
                     int timeout) {
    if (timeout == 0) return;
    // Never reacquire the GIL while holding the registry lock.
    PyThreadState* python = PyGILState_Check() ? PyEval_SaveThread() : nullptr;
    if (timeout < 0)
        loop->wake.wait(lock);
    else
        loop->wake.wait_for(lock, std::chrono::milliseconds(timeout));
    lock.unlock();
    if (python) PyEval_RestoreThread(python);
    lock.lock();
}

template <typename Callback>
void run_phase(const std::shared_ptr<Loop>& loop, uv_handle_type type, Callback call) {
    auto& state = registry();
    std::vector<std::shared_ptr<Handle>> handles;
    {
        std::lock_guard lock(state.mutex);
        handles = loop->handles;
    }
    for (auto& handle : handles) {
        {
            std::lock_guard lock(state.mutex);
            if (handle->type != type || !handle->active || handle->closing) continue;
        }
        call(handle);
    }
}

void run_timers(const std::shared_ptr<Loop>& loop) {
    auto& state = registry();
    std::vector<std::pair<std::shared_ptr<Handle>, uint64_t>> due;
    {
        std::lock_guard lock(state.mutex);
        loop->now = monotonic_ms();
        for (auto& handle : loop->handles) {
            if (handle->type == UV_TIMER && handle->active && !handle->closing &&
                handle->deadline <= loop->now)
                due.emplace_back(handle, handle->order);
        }
        std::sort(due.begin(), due.end(), [](const auto& a, const auto& b) {
            if (a.first->deadline != b.first->deadline)
                return a.first->deadline < b.first->deadline;
            return a.second < b.second;
        });
    }
    for (auto& item : due) {
        auto& handle = item.first;
        uv_timer_cb callback;
        {
            std::lock_guard lock(state.mutex);
            if (!handle->active || handle->closing || handle->order != item.second ||
                handle->deadline > loop->now)
                continue;
            callback = handle->timer_cb;
            if (handle->repeat) {
                handle->deadline = add_timeout(loop->now, handle->repeat);
                handle->order = ++loop->sequence;
            } else {
                handle->active = false;
                refresh_counts(loop);
            }
        }
        callback(reinterpret_cast<uv_timer_t*>(handle->address));
    }
}

void run_async(const std::shared_ptr<Loop>& loop) {
    run_phase(loop, UV_ASYNC, [](const auto& handle) {
        uv_async_cb callback;
        {
            std::lock_guard lock(registry().mutex);
            if (handle->closing || !handle->pending) return;
            handle->pending = false;
            callback = handle->async_cb;
        }
        if (callback) callback(reinterpret_cast<uv_async_t*>(handle->address));
    });
}

void run_work(const std::shared_ptr<Loop>& loop) {
    auto& state = registry();
    std::vector<std::shared_ptr<Work>> ready;
    {
        std::lock_guard lock(state.mutex);
        for (auto& work : loop->work) {
            if (work->state == WorkState::ready) ready.push_back(work);
        }
        for (auto& work : ready) {
            state.work.erase(reinterpret_cast<uv_req_t*>(work->address));
            loop->work.erase(std::find(loop->work.begin(), loop->work.end(), work));
        }
        refresh_counts(loop);
    }
    for (auto& work : ready) {
        if (work->complete) work->complete(work->address, work->result);
    }
}

void run_poll(const std::shared_ptr<Loop>& loop) {
    run_phase(loop, UV_POLL, [](const auto& handle) {
        short requested = 0;
        if (handle->events & UV_READABLE) requested |= POLLIN;
        if (handle->events & UV_WRITABLE) requested |= POLLOUT;
        if (handle->events & UV_PRIORITIZED) requested |= POLLPRI;
        pollfd fd{handle->fd, requested, 0};
        int result = ::poll(&fd, 1, 0);
        if (result <= 0 && (result == 0 || errno == EINTR)) return;

        int status = result < 0 ? -errno : 0;
        int events = 0;
        if (fd.revents & POLLNVAL) status = UV_EBADF;
        if (fd.revents & POLLERR) status = UV_EIO;
        if (fd.revents & POLLIN) events |= UV_READABLE;
        if (fd.revents & POLLOUT) events |= UV_WRITABLE;
        if (fd.revents & POLLPRI) events |= UV_PRIORITIZED;
        if (fd.revents & POLLHUP) {
            if (handle->events & UV_DISCONNECT)
                events |= UV_DISCONNECT;
            else
                events |= handle->events & (UV_READABLE | UV_WRITABLE);
        }
        if (status < 0) events = 0;
        if (status || events) {
            handle->poll_cb(reinterpret_cast<uv_poll_t*>(handle->address), status, events);
        }
    });
}

void run_closing(const std::shared_ptr<Loop>& loop) {
    auto& state = registry();
    std::vector<std::shared_ptr<Handle>> closing;
    {
        std::lock_guard lock(state.mutex);
        for (auto& handle : loop->handles) {
            if (handle->closing) closing.push_back(handle);
        }
        for (auto& handle : closing) {
            loop->handles.erase(std::find(loop->handles.begin(), loop->handles.end(), handle));
            handle->closed = true;
        }
        refresh_counts(loop);
    }
    for (auto& handle : closing) {
        if (handle->close_cb) handle->close_cb(handle->address);
        std::lock_guard lock(state.mutex);
        // A close callback may reuse the address for a new handle.
        if (find_handle(handle->address) == handle) state.handles.erase(handle->address);
    }
}

void iteration(const std::shared_ptr<Loop>& loop, uv_run_mode mode) {
    run_phase(loop, UV_IDLE,
              [](const auto& h) { h->idle_cb(reinterpret_cast<uv_idle_t*>(h->address)); });
    run_phase(loop, UV_PREPARE,
              [](const auto& h) { h->prepare_cb(reinterpret_cast<uv_prepare_t*>(h->address)); });
    if (mode != UV_RUN_NOWAIT) {
        std::unique_lock lock(registry().mutex);
        if (!loop->stopped) wait_for_events(loop, lock, timeout_ms(loop));
    }
    run_async(loop);
    run_work(loop);
    run_poll(loop);
    run_phase(loop, UV_CHECK,
              [](const auto& h) { h->check_cb(reinterpret_cast<uv_check_t*>(h->address)); });
    run_closing(loop);
    run_timers(loop);
}

int run_loop(const std::shared_ptr<Loop>& loop, uv_run_mode mode, bool host_poll) {
    auto& state = registry();
    std::unique_lock lock(state.mutex);
    if (!owner(loop) || loop->running) return loop && alive(loop) ? 1 : 0;
    loop->running = true;
    bool first = true;
    if (mode == UV_RUN_DEFAULT && !loop->stopped) {
        lock.unlock();
        run_timers(loop);
        lock.lock();
    }
    while (!loop->stopped && (alive(loop) || (host_poll && first))) {
        lock.unlock();
        iteration(loop, mode);
        lock.lock();
        first = false;
        if (mode != UV_RUN_DEFAULT) break;
    }
    loop->running = false;
    loop->stopped = false;
    loop->address->stop_flag = 0;
    return alive(loop) ? 1 : 0;
}

int stop_handle(uv_handle_t* address, uv_handle_type type) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address);
    if (!usable(handle) || handle->type != type) return UV_EINVAL;
    handle->active = false;
    refresh_counts(handle->loop);
    return 0;
}

} // namespace

napi_status napi_get_uv_event_loop(napi_env env, uv_loop_s** result) {
    REQUIRE(env, env && result && env->owner == std::this_thread::get_id());
    *result = ensure_loop(env);
    return status(env, napi_ok);
}

void pineapple::poll_uv(napi_env env) {
    if (!env->uv_loop) return;
    std::shared_ptr<Loop> loop;
    {
        std::lock_guard lock(registry().mutex);
        loop = find_loop(env->uv_loop);
    }
    if (loop) run_loop(loop, UV_RUN_NOWAIT, true);
}

void pineapple::close_uv(napi_env env) {
    if (!env->uv_loop) return;
    auto& state = registry();
    std::unique_lock lock(state.mutex);
    auto loop = find_loop(env->uv_loop);
    if (!loop) return;
    loop->closing = true;
    while (!loop->work.empty()) {
        if (!std::any_of(loop->work.begin(), loop->work.end(),
                         [](const auto& work) { return work->state == WorkState::ready; }))
            wait_for_events(loop, lock, 5);
        lock.unlock();
        run_async(loop);
        run_work(loop);
        run_closing(loop);
        lock.lock();
    }
    while (std::any_of(loop->handles.begin(), loop->handles.end(),
                       [](const auto& handle) { return handle->closing; })) {
        lock.unlock();
        run_closing(loop);
        lock.lock();
    }
    for (auto& handle : loop->handles) state.handles.erase(handle->address);
    loop->handles.clear();
    state.loops.erase(loop->address);
    delete env->uv_loop;
    env->uv_loop = nullptr;
}

uv_loop_t* uv_default_loop() {
    auto env = current_env();
    return env ? ensure_loop(env) : nullptr;
}

size_t uv_loop_size() {
    return sizeof(uv_loop_t);
}

int uv_loop_init(uv_loop_t* address) {
    std::lock_guard lock(registry().mutex);
    if (!address) return UV_EINVAL;
    if (find_loop(address)) return UV_EBUSY;
    create_loop(address, nullptr, false);
    return 0;
}

int uv_loop_close(uv_loop_t* address) {
    auto& state = registry();
    std::lock_guard lock(state.mutex);
    auto loop = find_loop(address);
    if (!owner(loop)) return UV_EINVAL;
    if (loop->env || loop->running || !loop->handles.empty() || !loop->work.empty())
        return UV_EBUSY;
    state.loops.erase(address);
    return 0;
}

uv_loop_t* uv_loop_new() {
    auto address = std::make_unique<uv_loop_t>();
    std::lock_guard lock(registry().mutex);
    create_loop(address.get(), nullptr, true);
    return address.release();
}

void uv_loop_delete(uv_loop_t* address) {
    {
        std::lock_guard lock(registry().mutex);
        auto loop = find_loop(address);
        if (!loop || !loop->owned || loop->env) return;
    }
    if (uv_loop_close(address) == 0) delete address;
}

int uv_loop_alive(const uv_loop_t* address) {
    std::lock_guard lock(registry().mutex);
    auto loop = find_loop(address);
    return loop && alive(loop);
}

int uv_loop_configure(uv_loop_t*, uv_loop_option, ...) {
    return UV_ENOSYS;
}
int uv_loop_fork(uv_loop_t*) {
    return UV_ENOSYS;
}

int uv_run(uv_loop_t* address, uv_run_mode mode) {
    std::shared_ptr<Loop> loop;
    {
        std::lock_guard lock(registry().mutex);
        loop = find_loop(address);
    }
    return loop ? run_loop(loop, mode, false) : 0;
}

void uv_stop(uv_loop_t* address) {
    std::lock_guard lock(registry().mutex);
    auto loop = find_loop(address);
    if (loop) {
        loop->stopped = true;
        address->stop_flag = 1;
        loop->wake.notify_all();
    }
}

void* uv_loop_get_data(const uv_loop_t* address) {
    return address ? address->data : nullptr;
}
void uv_loop_set_data(uv_loop_t* address, void* data) {
    if (address) address->data = data;
}

uint64_t uv_hrtime() {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now().time_since_epoch())
        .count();
}

uint64_t uv_now(const uv_loop_t* address) {
    std::lock_guard lock(registry().mutex);
    auto loop = find_loop(address);
    return loop ? loop->now : 0;
}

void uv_update_time(uv_loop_t* address) {
    std::lock_guard lock(registry().mutex);
    auto loop = find_loop(address);
    if (owner(loop)) loop->now = monotonic_ms();
}

int uv_backend_fd(const uv_loop_t*) {
    return -1;
}

int uv_backend_timeout(const uv_loop_t* address) {
    std::lock_guard lock(registry().mutex);
    auto loop = find_loop(address);
    return loop ? timeout_ms(loop) : 0;
}

void uv_ref(uv_handle_t* address) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address);
    if (usable(handle)) {
        handle->referenced = true;
        refresh_counts(handle->loop);
    }
}

void uv_unref(uv_handle_t* address) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address);
    if (usable(handle)) {
        handle->referenced = false;
        refresh_counts(handle->loop);
    }
}

int uv_has_ref(const uv_handle_t* address) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address);
    return handle && handle->referenced;
}

int uv_is_active(const uv_handle_t* address) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address);
    return handle && handle->active && !handle->closing;
}

int uv_is_closing(const uv_handle_t* address) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address);
    return handle && handle->closing;
}

void uv_close(uv_handle_t* address, uv_close_cb callback) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address);
    if (!handle || !owner(handle->loop) || handle->closing) return;
    handle->closing = true;
    handle->active = false;
    handle->pending = false;
    handle->close_cb = callback;
    refresh_counts(handle->loop);
    handle->loop->wake.notify_all();
}

void uv_walk(uv_loop_t* address, uv_walk_cb callback, void* arg) {
    if (!callback) return;
    std::vector<std::shared_ptr<Handle>> handles;
    {
        std::lock_guard lock(registry().mutex);
        auto loop = find_loop(address);
        if (!owner(loop)) return;
        handles = loop->handles;
    }
    for (auto& handle : handles) {
        {
            std::lock_guard lock(registry().mutex);
            if (handle->closed) continue;
        }
        callback(handle->address, arg);
    }
}

size_t uv_handle_size(uv_handle_type type) {
    switch (type) {
#define XX(upper, lower)                                                                           \
    case UV_##upper:                                                                               \
        return sizeof(uv_##lower##_t);
        UV_HANDLE_TYPE_MAP(XX)
#undef XX
    default:
        return static_cast<size_t>(-1);
    }
}

const char* uv_handle_type_name(uv_handle_type type) {
    switch (type) {
#define XX(upper, lower)                                                                           \
    case UV_##upper:                                                                               \
        return #lower;
        UV_HANDLE_TYPE_MAP(XX)
#undef XX
    default:
        return nullptr;
    }
}

size_t uv_req_size(uv_req_type type) {
    switch (type) {
#define XX(upper, lower)                                                                           \
    case UV_##upper:                                                                               \
        return sizeof(uv_##lower##_t);
        UV_REQ_TYPE_MAP(XX)
#undef XX
    default:
        return static_cast<size_t>(-1);
    }
}

const char* uv_req_type_name(uv_req_type type) {
    switch (type) {
#define XX(upper, lower)                                                                           \
    case UV_##upper:                                                                               \
        return #lower;
        UV_REQ_TYPE_MAP(XX)
#undef XX
    default:
        return nullptr;
    }
}

uv_handle_type uv_handle_get_type(const uv_handle_t* handle) {
    return handle ? handle->type : UV_UNKNOWN_HANDLE;
}
void* uv_handle_get_data(const uv_handle_t* handle) {
    return handle ? handle->data : nullptr;
}
uv_loop_t* uv_handle_get_loop(const uv_handle_t* handle) {
    return handle ? handle->loop : nullptr;
}
void uv_handle_set_data(uv_handle_t* handle, void* data) {
    if (handle) handle->data = data;
}
uv_req_type uv_req_get_type(const uv_req_t* req) {
    return req ? req->type : UV_UNKNOWN_REQ;
}
void* uv_req_get_data(const uv_req_t* req) {
    return req ? req->data : nullptr;
}
void uv_req_set_data(uv_req_t* req, void* data) {
    if (req) req->data = data;
}

int uv_async_init(uv_loop_t* loop, uv_async_t* address, uv_async_cb callback) {
    std::lock_guard lock(registry().mutex);
    std::shared_ptr<Handle> handle;
    int result = init_handle(loop, reinterpret_cast<uv_handle_t*>(address), UV_ASYNC, &handle);
    if (result) return result;
    handle->async_cb = callback;
    handle->active = true;
    refresh_counts(handle->loop);
    return 0;
}

int uv_async_send(uv_async_t* address) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address, UV_ASYNC);
    if (!handle || handle->closing) return UV_EINVAL;
    handle->pending = true;
    handle->loop->wake.notify_one();
    return 0;
}

int uv_timer_init(uv_loop_t* loop, uv_timer_t* address) {
    std::lock_guard lock(registry().mutex);
    return init_handle(loop, reinterpret_cast<uv_handle_t*>(address), UV_TIMER);
}

int uv_timer_start(uv_timer_t* address, uv_timer_cb callback, uint64_t timeout, uint64_t repeat) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address, UV_TIMER);
    if (!usable(handle) || !callback) return UV_EINVAL;
    handle->timer_cb = callback;
    handle->repeat = repeat;
    handle->deadline = add_timeout(handle->loop->now, timeout);
    handle->order = ++handle->loop->sequence;
    handle->active = true;
    refresh_counts(handle->loop);
    return 0;
}

int uv_timer_stop(uv_timer_t* address) {
    return stop_handle(reinterpret_cast<uv_handle_t*>(address), UV_TIMER);
}

int uv_timer_again(uv_timer_t* address) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address, UV_TIMER);
    if (!usable(handle) || !handle->timer_cb) return UV_EINVAL;
    if (handle->repeat) {
        handle->deadline = add_timeout(handle->loop->now, handle->repeat);
        handle->order = ++handle->loop->sequence;
        handle->active = true;
        refresh_counts(handle->loop);
    }
    return 0;
}

void uv_timer_set_repeat(uv_timer_t* address, uint64_t repeat) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address, UV_TIMER);
    if (usable(handle)) handle->repeat = repeat;
}

uint64_t uv_timer_get_repeat(const uv_timer_t* address) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address, UV_TIMER);
    return handle ? handle->repeat : 0;
}

uint64_t uv_timer_get_due_in(const uv_timer_t* address) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address, UV_TIMER);
    if (!handle || !handle->active) return 0;
    return handle->deadline > handle->loop->now ? handle->deadline - handle->loop->now : 0;
}

#define PHASE_API(name, TYPE)                                                                      \
    int uv_##name##_init(uv_loop_t* loop, uv_##name##_t* address) {                                \
        std::lock_guard lock(registry().mutex);                                                    \
        return init_handle(loop, reinterpret_cast<uv_handle_t*>(address), UV_##TYPE);              \
    }                                                                                              \
    int uv_##name##_start(uv_##name##_t* address, uv_##name##_cb callback) {                       \
        std::lock_guard lock(registry().mutex);                                                    \
        auto handle = find_handle(address, UV_##TYPE);                                             \
        if (!usable(handle) || !callback) return UV_EINVAL;                                        \
        handle->name##_cb = callback;                                                              \
        handle->active = true;                                                                     \
        refresh_counts(handle->loop);                                                              \
        return 0;                                                                                  \
    }                                                                                              \
    int uv_##name##_stop(uv_##name##_t* address) {                                                 \
        return stop_handle(reinterpret_cast<uv_handle_t*>(address), UV_##TYPE);                    \
    }

PHASE_API(idle, IDLE)
PHASE_API(prepare, PREPARE)
PHASE_API(check, CHECK)
#undef PHASE_API

int uv_poll_init(uv_loop_t* loop, uv_poll_t* address, int fd) {
    if (fd < 0) return UV_EBADF;
    std::lock_guard lock(registry().mutex);
    auto state = find_loop(loop);
    if (!address || !owner(state) || state->closing) return UV_EINVAL;
    auto previous = find_handle(reinterpret_cast<uv_handle_t*>(address));
    if (previous && !previous->closed) return UV_EBUSY;
    if (std::any_of(state->handles.begin(), state->handles.end(), [fd](const auto& handle) {
            return handle->type == UV_POLL && handle->fd == fd && !handle->closing;
        }))
        return UV_EEXIST;
    int flags = fcntl(fd, F_GETFL);
    if (flags < 0) return -errno;
    if (fcntl(fd, F_SETFL, flags | O_NONBLOCK) < 0) return -errno;
    std::shared_ptr<Handle> handle;
    int result = init_handle(loop, reinterpret_cast<uv_handle_t*>(address), UV_POLL, &handle);
    if (!result) handle->fd = fd;
    return result;
}

int uv_poll_init_socket(uv_loop_t* loop, uv_poll_t* address, uv_os_sock_t fd) {
    return uv_poll_init(loop, address, fd);
}

int uv_poll_start(uv_poll_t* address, int events, uv_poll_cb callback) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address, UV_POLL);
    if (!usable(handle) || !callback ||
        (events & ~(UV_READABLE | UV_WRITABLE | UV_DISCONNECT | UV_PRIORITIZED)))
        return UV_EINVAL;
    handle->events = events;
    handle->poll_cb = callback;
    handle->active = events != 0;
    refresh_counts(handle->loop);
    return 0;
}

int uv_poll_stop(uv_poll_t* address) {
    return stop_handle(reinterpret_cast<uv_handle_t*>(address), UV_POLL);
}

int uv_fileno(const uv_handle_t* address, uv_os_fd_t* result) {
    std::lock_guard lock(registry().mutex);
    auto handle = find_handle(address);
    if (!handle || !result || handle->type != UV_POLL || handle->closing) return UV_EINVAL;
    *result = handle->fd;
    return 0;
}

int uv_queue_work(uv_loop_t* address, uv_work_t* req, uv_work_cb callback, uv_after_work_cb after) {
    auto& state = registry();
    std::shared_ptr<Work> work;
    {
        std::lock_guard lock(state.mutex);
        auto loop = find_loop(address);
        auto raw = reinterpret_cast<uv_req_t*>(req);
        if (!owner(loop) || loop->closing || !req || !callback) return UV_EINVAL;
        if (state.work.count(raw)) return UV_EBUSY;
        work = std::make_shared<Work>();
        work->address = req;
        work->loop = loop;
        work->execute = callback;
        work->complete = after;
        req->type = UV_WORK;
        req->loop = address;
        loop->work.push_back(work);
        state.work.emplace(raw, work);
        refresh_counts(loop);
    }
    submit_native_work([work] {
        auto& state = registry();
        bool cancelled;
        {
            std::lock_guard lock(state.mutex);
            cancelled = work->state == WorkState::cancelled;
            if (!cancelled) work->state = WorkState::running;
        }
        if (!cancelled) work->execute(work->address);
        {
            std::lock_guard lock(state.mutex);
            work->result = cancelled ? UV_ECANCELED : 0;
            work->state = WorkState::ready;
            work->loop->wake.notify_one();
        }
    });
    return 0;
}

int uv_cancel(uv_req_t* address) {
    auto& state = registry();
    std::lock_guard lock(state.mutex);
    auto it = state.work.find(address);
    if (it == state.work.end()) return UV_EINVAL;
    if (it->second->state != WorkState::queued) return UV_EBUSY;
    it->second->state = WorkState::cancelled;
    return 0;
}
