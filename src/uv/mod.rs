use crate::{abi::*, runtime::*};
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::{Condvar, LazyLock, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
mod backend;
mod platform;
macro_rules! export {
    (fn $name:ident($($arg:ident : $ty:ty),* $(,)?) -> $ret:ty $body:block) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name($($arg: $ty),*) -> $ret $body
    };
}
use export;

#[derive(Clone, Copy)]
enum Callback {
    None,
    Async(uv_async_cb),
    Timer(uv_timer_cb),
    Idle(uv_idle_cb),
    Prepare(uv_prepare_cb),
    Check(uv_check_cb),
    Poll(uv_poll_cb),
}

struct Loop {
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    backend: Option<backend::Backend>,
    owner: ThreadId,
    env: usize,
    owned: bool,
    handles: Vec<usize>,
    work: Vec<usize>,
    now: u64,
    sequence: u64,
    stopped: bool,
    running: bool,
    closing: bool,
}

#[derive(Clone, Copy)]
struct Handle {
    loop_: usize,
    typ: uv_handle_type,
    active: bool,
    referenced: bool,
    closing: bool,
    closed: bool,
    pending: bool,
    close: uv_close_cb,
    callback: Callback,
    deadline: u64,
    repeat: u64,
    order: u64,
    fd: usize,
    events: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkState {
    Queued,
    Running,
    Cancelled,
    Ready,
}

struct Work {
    execute: uv_work_cb,
    complete: uv_after_work_cb,
    state: WorkState,
    result: i32,
}

/// Stores emulated loop, handle and request state separately from the public C layouts.
#[derive(Default)]
struct Registry {
    loops: HashMap<usize, Loop>,
    handles: HashMap<usize, Handle>,
    work: HashMap<usize, Work>,
}
static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(|| Mutex::new(Registry::default()));
static WAKE: Condvar = Condvar::new();
static START: LazyLock<Instant> = LazyLock::new(Instant::now);
fn monotonic_ms() -> u64 {
    START.elapsed().as_millis() as u64
}

fn owned(loop_: &Loop) -> bool {
    loop_.owner == thread::current().id()
}

impl Registry {
    fn create(&mut self, address: usize, env: usize, owned: bool) {
        self.loops.insert(
            address,
            Loop {
                #[cfg(any(
                    target_os = "linux",
                    target_os = "android",
                    target_os = "macos",
                    target_os = "ios",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "netbsd",
                    target_os = "dragonfly"
                ))]
                backend: backend::Backend::new().ok(),
                owner: thread::current().id(),
                env,
                owned,
                handles: vec![],
                work: vec![],
                now: monotonic_ms(),
                sequence: 0,
                stopped: false,
                running: false,
                closing: false,
            },
        );
        unsafe {
            let raw = address as *mut uv_loop_t;
            (*raw).data = null_mut();
            (*raw).active_handles = 0;
            (*raw).active_reqs.count = 0;
            (*raw).stop_flag = 0;
        }
    }

    fn wake(&self, address: usize) {
        #[cfg(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        if let Some(backend) = self.loops.get(&address).and_then(|l| l.backend.as_ref()) {
            backend.wake();
        }
        let _ = address;
        WAKE.notify_all();
    }

    fn alive(&self, address: usize) -> bool {
        self.loops.get(&address).is_some_and(|l| {
            !l.work.is_empty()
                || l.handles.iter().any(|id| {
                    self.handles
                        .get(id)
                        .is_some_and(|h| h.closing || (h.active && h.referenced))
                })
        })
    }

    fn counts(&self, address: usize) {
        if let Some(l) = self.loops.get(&address) {
            let count = l
                .handles
                .iter()
                .filter(|id| {
                    self.handles
                        .get(id)
                        .is_some_and(|h| h.active && h.referenced && !h.closing)
                })
                .count();
            unsafe {
                (*(address as *mut uv_loop_t)).active_handles = count as _;
                (*(address as *mut uv_loop_t)).active_reqs.count = l.work.len() as _;
            }
        }
    }

    fn init(&mut self, loop_: usize, address: usize, typ: uv_handle_type) -> i32 {
        let Some(l) = self.loops.get_mut(&loop_) else {
            return UV_EINVAL;
        };
        if address == 0 || !owned(l) || l.closing {
            return UV_EINVAL;
        }
        if self.handles.get(&address).is_some_and(|h| !h.closed) {
            return UV_EBUSY;
        }
        unsafe {
            let raw = address as *mut uv_handle_t;
            (*raw).loop_ = loop_ as _;
            (*raw).type_ = typ;
        }
        l.handles.push(address);
        self.handles.insert(
            address,
            Handle {
                loop_,
                typ,
                active: false,
                referenced: true,
                closing: false,
                closed: false,
                pending: false,
                close: None,
                callback: Callback::None,
                deadline: 0,
                repeat: 0,
                order: 0,
                fd: usize::MAX,
                events: 0,
            },
        );
        0
    }

    fn usable(&self, id: usize, typ: uv_handle_type) -> bool {
        self.handles.get(&id).is_some_and(|h| {
            h.typ == typ
                && !h.closing
                && self
                    .loops
                    .get(&h.loop_)
                    .is_some_and(|l| owned(l) && !l.closing)
        })
    }

    fn timeout(&self, address: usize) -> i32 {
        let Some(l) = self.loops.get(&address) else {
            return 0;
        };
        if l.stopped || !self.alive(address) {
            return 0;
        }
        let now = monotonic_ms();
        let mut deadline = u64::MAX;
        for id in &l.handles {
            let Some(h) = self.handles.get(id) else {
                continue;
            };
            if h.closing || h.pending {
                return 0;
            }
            if !h.active {
                continue;
            }
            if h.typ == UV_IDLE {
                return 0;
            }
            if h.typ == UV_TIMER {
                deadline = deadline.min(h.deadline);
            }
            if h.typ == UV_POLL {
                deadline = deadline.min(now.saturating_add(5));
            }
        }
        if l.work.iter().any(|id| {
            self.work
                .get(id)
                .is_some_and(|w| w.state == WorkState::Ready)
        }) {
            return 0;
        }
        if deadline == u64::MAX {
            -1
        } else {
            deadline.saturating_sub(now).min(i32::MAX as u64) as i32
        }
    }
}

/// Creates or retrieves the loop associated with an addon environment.
unsafe fn ensure_loop(env: napi_env) -> *mut uv_loop_t {
    if !owner(env) {
        return null_mut();
    }
    if (*state(env)).uv_loop == 0 {
        let address = Box::into_raw(Box::new(std::mem::zeroed::<uv_loop_t>())) as usize;
        REGISTRY.lock().unwrap().create(address, env as usize, true);
        (*state(env)).uv_loop = address;
    }
    (*state(env)).uv_loop as _
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_get_uv_event_loop(
    env: napi_env,
    result: *mut *mut uv_loop_s,
) -> napi_status {
    if !owner(env) || result.is_null() {
        return status(env, napi_invalid_arg);
    }
    *result = ensure_loop(env);
    status(env, napi_ok)
}

/// Wakes embedded GUI loops as well as blocking uv_run when Node-API work arrives.
/// This uses registry data only and is safe to call from native workers.
pub fn wake_env(env: napi_env) {
    let registry = REGISTRY.lock().unwrap();
    for (&address, loop_) in &registry.loops {
        if loop_.env == env as usize {
            registry.wake(address);
        }
    }
}

/// Pumps the environment's native loop from the Python owner thread.
///
/// # Safety
/// The environment must be live and accessed on its owner thread.
pub unsafe fn poll_uv(env: napi_env) {
    let address = (*state(env)).uv_loop;
    if address != 0 {
        run_loop(address, UV_RUN_NOWAIT, true);
    }
}

pub unsafe fn close_uv(env: napi_env) {
    let address = (*state(env)).uv_loop;
    if address == 0 {
        return;
    }
    {
        let mut registry = REGISTRY.lock().unwrap();
        let Some(l) = registry.loops.get_mut(&address) else {
            return;
        };
        l.closing = true;
    }
    loop {
        run_work(address);
        run_closing(address);
        let pending = {
            let registry = REGISTRY.lock().unwrap();
            let l = &registry.loops[&address];
            !l.work.is_empty()
                || l.handles
                    .iter()
                    .any(|id| registry.handles.get(id).is_some_and(|h| h.closing))
        };
        if !pending {
            break;
        }
        without_gil(|| thread::sleep(Duration::from_millis(1)));
    }
    let mut registry = REGISTRY.lock().unwrap();
    if let Some(l) = registry.loops.remove(&address) {
        for id in l.handles {
            registry.handles.remove(&id);
        }
    }
    drop(Box::from_raw(address as *mut uv_loop_t));
    (*state(env)).uv_loop = 0;
}

fn active_handles(address: usize, typ: uv_handle_type) -> Vec<usize> {
    let registry = REGISTRY.lock().unwrap();
    registry
        .loops
        .get(&address)
        .map(|l| {
            l.handles
                .iter()
                .copied()
                .filter(|id| {
                    registry
                        .handles
                        .get(id)
                        .is_some_and(|h| h.typ == typ && h.active && !h.closing)
                })
                .collect()
        })
        .unwrap_or_default()
}

unsafe fn run_phase(address: usize, typ: uv_handle_type) {
    for id in active_handles(address, typ) {
        let handle = REGISTRY.lock().unwrap().handles.get(&id).copied();
        let Some(h) =
            handle.filter(|h| h.active && !h.closing && h.typ == typ && h.loop_ == address)
        else {
            continue;
        };
        match h.callback {
            Callback::Idle(Some(cb)) => cb(id as _),
            Callback::Prepare(Some(cb)) => cb(id as _),
            Callback::Check(Some(cb)) => cb(id as _),
            Callback::Poll(Some(cb)) => {
                if let Some((status, events)) = platform::poll_fd(h.fd, h.events) {
                    cb(id as _, status, events);
                }
            }
            Callback::Async(Some(cb)) => {
                let pending = {
                    let mut registry = REGISTRY.lock().unwrap();
                    registry
                        .handles
                        .get_mut(&id)
                        .is_some_and(|h| std::mem::replace(&mut h.pending, false))
                };
                if pending {
                    cb(id as _);
                }
            }
            Callback::Async(None) => {
                if let Some(h) = REGISTRY.lock().unwrap().handles.get_mut(&id) {
                    h.pending = false;
                }
            }
            _ => {}
        }
    }
}

unsafe fn run_timers(address: usize) {
    let due = {
        let mut registry = REGISTRY.lock().unwrap();
        let now = monotonic_ms();
        registry.loops.get_mut(&address).unwrap().now = now;
        let mut due: Vec<_> = registry.loops[&address]
            .handles
            .iter()
            .filter_map(|id| {
                let h = registry.handles.get(id)?;
                (h.typ == UV_TIMER && h.active && !h.closing && h.deadline <= now)
                    .then_some((h.deadline, h.order, *id))
            })
            .collect();
        due.sort_unstable();
        due
    };
    for (_, order, id) in due {
        let cb = {
            let mut registry = REGISTRY.lock().unwrap();
            let now = registry.loops[&address].now;
            let Some(h) = registry.handles.get(&id).copied().filter(|h| {
                h.active
                    && !h.closing
                    && h.order == order
                    && h.deadline <= now
                    && h.loop_ == address
            }) else {
                continue;
            };
            let next_order = {
                let l = registry.loops.get_mut(&address).unwrap();
                l.sequence += 1;
                l.sequence
            };
            let timer = registry.handles.get_mut(&id).unwrap();
            if h.repeat > 0 {
                timer.deadline = now.saturating_add(h.repeat);
                timer.order = next_order;
            } else {
                timer.active = false;
            }
            registry.counts(address);
            h.callback
        };
        if let Callback::Timer(Some(cb)) = cb {
            cb(id as _);
        }
    }
}

unsafe fn run_work(address: usize) {
    let ready = {
        let mut registry = REGISTRY.lock().unwrap();
        let ids: Vec<_> = registry.loops[&address]
            .work
            .iter()
            .copied()
            .filter(|id| {
                registry
                    .work
                    .get(id)
                    .is_some_and(|w| w.state == WorkState::Ready)
            })
            .collect();
        let mut ready = Vec::new();
        for id in ids {
            if let Some(work) = registry.work.remove(&id) {
                ready.push((id, work));
            }
            registry
                .loops
                .get_mut(&address)
                .unwrap()
                .work
                .retain(|x| *x != id);
        }
        registry.counts(address);
        ready
    };
    for (id, work) in ready {
        if let Some(cb) = work.complete {
            cb(id as _, work.result);
        }
    }
}

unsafe fn run_closing(address: usize) {
    let closing = {
        let mut registry = REGISTRY.lock().unwrap();
        let ids: Vec<_> = registry.loops[&address]
            .handles
            .iter()
            .copied()
            .filter(|id| registry.handles.get(id).is_some_and(|h| h.closing))
            .collect();
        let mut closing = Vec::new();
        for id in ids {
            let handle = registry.handles.get_mut(&id).unwrap();
            handle.closed = true;
            closing.push((id, handle.close));
            registry
                .loops
                .get_mut(&address)
                .unwrap()
                .handles
                .retain(|x| *x != id);
        }
        registry.counts(address);
        closing
    };
    for (id, cb) in closing {
        if let Some(cb) = cb {
            cb(id as _);
        }
        let mut registry = REGISTRY.lock().unwrap();
        if registry.handles.get(&id).is_some_and(|h| h.closed) {
            registry.handles.remove(&id);
        }
    }
}

/// Runs the requested loop mode, dispatching callbacks outside the registry lock.
unsafe fn run_loop(address: usize, mode: uv_run_mode, host: bool) -> i32 {
    {
        let mut registry = REGISTRY.lock().unwrap();
        let Some(l) = registry.loops.get_mut(&address) else {
            return 0;
        };
        if !owned(l) || l.running {
            return registry.alive(address) as i32;
        }
        l.running = true;
    }
    if mode == UV_RUN_DEFAULT && !REGISTRY.lock().unwrap().loops[&address].stopped {
        run_timers(address);
    }
    let mut first = true;
    loop {
        {
            let registry = REGISTRY.lock().unwrap();
            if registry.loops[&address].stopped || !(registry.alive(address) || (host && first)) {
                break;
            }
        }
        run_phase(address, UV_IDLE);
        run_phase(address, UV_PREPARE);
        if mode != UV_RUN_NOWAIT {
            without_gil(|| {
                let registry = REGISTRY.lock().unwrap();
                let timeout = registry.timeout(address);
                #[cfg(any(
                    target_os = "linux",
                    target_os = "android",
                    target_os = "macos",
                    target_os = "ios",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "netbsd",
                    target_os = "dragonfly"
                ))]
                if let Some(fd) = registry.loops[&address].backend.as_ref().map(|b| b.fd()) {
                    drop(registry);
                    let mut descriptor = libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    libc::poll(&mut descriptor, 1, timeout);
                    return;
                }
                if timeout < 0 {
                    drop(WAKE.wait(registry).unwrap());
                } else if timeout > 0 {
                    drop(
                        WAKE.wait_timeout(registry, Duration::from_millis(timeout as u64))
                            .unwrap(),
                    );
                }
            });
        }
        #[cfg(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        if let Some(backend) = REGISTRY.lock().unwrap().loops[&address].backend.as_ref() {
            backend.drain();
        }
        run_phase(address, UV_ASYNC);
        run_work(address);
        run_phase(address, UV_POLL);
        run_phase(address, UV_CHECK);
        run_closing(address);
        run_timers(address);
        first = false;
        if mode != UV_RUN_DEFAULT {
            break;
        }
    }
    let mut registry = REGISTRY.lock().unwrap();
    let l = registry.loops.get_mut(&address).unwrap();
    l.running = false;
    l.stopped = false;
    (*(address as *mut uv_loop_t)).stop_flag = 0;
    registry.alive(address) as i32
}

export!(
    fn uv_default_loop() -> *mut uv_loop_t {
        let env = current_env();
        if env.is_null() {
            null_mut()
        } else {
            ensure_loop(env)
        }
    }
);

export!(
    fn uv_loop_size() -> usize {
        std::mem::size_of::<uv_loop_t>()
    }
);

export!(
    fn uv_loop_init(address: *mut uv_loop_t) -> i32 {
        if address.is_null() {
            return UV_EINVAL;
        }
        let mut registry = REGISTRY.lock().unwrap();
        if registry.loops.contains_key(&(address as usize)) {
            return UV_EBUSY;
        }
        registry.create(address as usize, 0, false);
        0
    }
);

export!(
    fn uv_loop_close(address: *mut uv_loop_t) -> i32 {
        let mut registry = REGISTRY.lock().unwrap();
        let Some(l) = registry.loops.get(&(address as usize)) else {
            return UV_EINVAL;
        };
        if !owned(l) {
            return UV_EINVAL;
        }
        if l.env != 0 || l.running || !l.handles.is_empty() || !l.work.is_empty() {
            return UV_EBUSY;
        }
        registry.loops.remove(&(address as usize));
        0
    }
);

export!(
    fn uv_loop_new() -> *mut uv_loop_t {
        let address = Box::into_raw(Box::new(std::mem::zeroed::<uv_loop_t>()));
        REGISTRY.lock().unwrap().create(address as usize, 0, true);
        address
    }
);

export!(
    fn uv_loop_delete(address: *mut uv_loop_t) -> () {
        let owned = REGISTRY
            .lock()
            .unwrap()
            .loops
            .get(&(address as usize))
            .is_some_and(|l| l.owned && l.env == 0);
        if owned && uv_loop_close(address) == 0 {
            drop(Box::from_raw(address));
        }
    }
);

export!(
    fn uv_loop_alive(address: *const uv_loop_t) -> i32 {
        REGISTRY.lock().unwrap().alive(address as usize) as i32
    }
);

export!(
    fn uv_loop_configure(_address: *mut uv_loop_t, _option: uv_loop_option) -> i32 {
        UV_ENOSYS
    }
);

export!(
    fn uv_loop_fork(_address: *mut uv_loop_t) -> i32 {
        UV_ENOSYS
    }
);

export!(
    fn uv_run(address: *mut uv_loop_t, mode: uv_run_mode) -> i32 {
        run_loop(address as usize, mode, false)
    }
);

export!(
    fn uv_stop(address: *mut uv_loop_t) -> () {
        let mut registry = REGISTRY.lock().unwrap();
        if let Some(l) = registry.loops.get_mut(&(address as usize)) {
            l.stopped = true;
            (*address).stop_flag = 1;
            registry.wake(address as usize);
        }
    }
);

export!(
    fn uv_loop_get_data(address: *const uv_loop_t) -> *mut c_void {
        if address.is_null() {
            null_mut()
        } else {
            (*address).data
        }
    }
);

export!(
    fn uv_loop_set_data(address: *mut uv_loop_t, data: *mut c_void) -> () {
        if !address.is_null() {
            (*address).data = data;
        }
    }
);

export!(
    fn uv_hrtime() -> u64 {
        START.elapsed().as_nanos() as u64
    }
);

export!(
    fn uv_now(address: *const uv_loop_t) -> u64 {
        REGISTRY
            .lock()
            .unwrap()
            .loops
            .get(&(address as usize))
            .map_or(0, |l| l.now)
    }
);

export!(
    fn uv_update_time(address: *mut uv_loop_t) -> () {
        if let Some(l) = REGISTRY
            .lock()
            .unwrap()
            .loops
            .get_mut(&(address as usize))
            .filter(|l| owned(l))
        {
            l.now = monotonic_ms();
        }
    }
);

export!(
    fn uv_backend_fd(address: *const uv_loop_t) -> i32 {
        #[cfg(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        {
            return REGISTRY
                .lock()
                .unwrap()
                .loops
                .get(&(address as usize))
                .and_then(|l| l.backend.as_ref())
                .map_or(-1, |backend| backend.fd());
        }
        #[cfg(not(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )))]
        {
            let _ = address;
            -1
        }
    }
);

export!(
    fn uv_backend_timeout(address: *const uv_loop_t) -> i32 {
        REGISTRY.lock().unwrap().timeout(address as usize)
    }
);

unsafe fn set_reference(address: *mut uv_handle_t, reference: bool) {
    let mut registry = REGISTRY.lock().unwrap();
    if let Some(h) = registry.handles.get(&(address as usize)).copied() {
        if registry.usable(address as usize, h.typ) {
            registry
                .handles
                .get_mut(&(address as usize))
                .unwrap()
                .referenced = reference;
            registry.counts(h.loop_);
        }
    }
}

export!(
    fn uv_ref(address: *mut uv_handle_t) -> () {
        set_reference(address, true)
    }
);

export!(
    fn uv_unref(address: *mut uv_handle_t) -> () {
        set_reference(address, false)
    }
);

export!(
    fn uv_has_ref(address: *const uv_handle_t) -> i32 {
        REGISTRY
            .lock()
            .unwrap()
            .handles
            .get(&(address as usize))
            .is_some_and(|h| h.referenced) as i32
    }
);

export!(
    fn uv_is_active(address: *const uv_handle_t) -> i32 {
        REGISTRY
            .lock()
            .unwrap()
            .handles
            .get(&(address as usize))
            .is_some_and(|h| h.active && !h.closing) as i32
    }
);

export!(
    fn uv_is_closing(address: *const uv_handle_t) -> i32 {
        REGISTRY
            .lock()
            .unwrap()
            .handles
            .get(&(address as usize))
            .is_some_and(|h| h.closing) as i32
    }
);

export!(
    fn uv_close(address: *mut uv_handle_t, callback: uv_close_cb) -> () {
        let mut registry = REGISTRY.lock().unwrap();
        let id = address as usize;
        let Some(handle) = registry.handles.get(&id).copied() else {
            return;
        };
        if handle.closing || !registry.loops.get(&handle.loop_).is_some_and(owned) {
            return;
        }
        #[cfg(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        if handle.typ == UV_POLL && handle.active {
            if let Some(backend) = registry.loops[&handle.loop_].backend.as_ref() {
                let _ = backend.update(handle.fd, handle.events, 0);
            }
        }
        let h = registry.handles.get_mut(&id).unwrap();
        h.closing = true;
        h.active = false;
        h.pending = false;
        h.close = callback;
        registry.counts(handle.loop_);
        registry.wake(handle.loop_);
    }
);

export!(
    fn uv_walk(address: *mut uv_loop_t, callback: uv_walk_cb, arg: *mut c_void) -> () {
        let Some(callback) = callback else {
            return;
        };
        let ids = REGISTRY
            .lock()
            .unwrap()
            .loops
            .get(&(address as usize))
            .filter(|l| owned(l))
            .map(|l| l.handles.clone())
            .unwrap_or_default();
        for id in ids {
            let valid = REGISTRY
                .lock()
                .unwrap()
                .handles
                .get(&id)
                .is_some_and(|h| !h.closed && h.loop_ == address as usize);
            if valid {
                callback(id as _, arg);
            }
        }
    }
);
macro_rules! type_info {
    ($size:ident, $name:ident, $enum:ty, $(($constant:ident, $type:ty, $text:literal)),+ $(,)?) => {
        export!(fn $size(typ: $enum) -> usize { match typ { $($constant => std::mem::size_of::<$type>(),)+ _ => usize::MAX } });
        export!(fn $name(typ: $enum) -> *const c_char { match typ { $($constant => concat!($text, "\0").as_ptr().cast(),)+ _ => null() } });
    };
}
type_info!(
    uv_handle_size,
    uv_handle_type_name,
    uv_handle_type,
    (UV_ASYNC, uv_async_t, "async"),
    (UV_CHECK, uv_check_t, "check"),
    (UV_FS_EVENT, uv_fs_event_t, "fs_event"),
    (UV_FS_POLL, uv_fs_poll_t, "fs_poll"),
    (UV_HANDLE, uv_handle_t, "handle"),
    (UV_IDLE, uv_idle_t, "idle"),
    (UV_NAMED_PIPE, uv_pipe_t, "pipe"),
    (UV_POLL, uv_poll_t, "poll"),
    (UV_PREPARE, uv_prepare_t, "prepare"),
    (UV_PROCESS, uv_process_t, "process"),
    (UV_STREAM, uv_stream_t, "stream"),
    (UV_TCP, uv_tcp_t, "tcp"),
    (UV_TIMER, uv_timer_t, "timer"),
    (UV_TTY, uv_tty_t, "tty"),
    (UV_UDP, uv_udp_t, "udp"),
    (UV_SIGNAL, uv_signal_t, "signal")
);
type_info!(
    uv_req_size,
    uv_req_type_name,
    uv_req_type,
    (UV_REQ, uv_req_t, "req"),
    (UV_CONNECT, uv_connect_t, "connect"),
    (UV_WRITE, uv_write_t, "write"),
    (UV_SHUTDOWN, uv_shutdown_t, "shutdown"),
    (UV_UDP_SEND, uv_udp_send_t, "udp_send"),
    (UV_FS, uv_fs_t, "fs"),
    (UV_WORK, uv_work_t, "work"),
    (UV_GETADDRINFO, uv_getaddrinfo_t, "getaddrinfo"),
    (UV_GETNAMEINFO, uv_getnameinfo_t, "getnameinfo"),
    (UV_RANDOM, uv_random_t, "random")
);

export!(
    fn uv_handle_get_type(address: *const uv_handle_t) -> uv_handle_type {
        if address.is_null() {
            UV_UNKNOWN_HANDLE
        } else {
            (*address).type_
        }
    }
);

export!(
    fn uv_handle_get_data(address: *const uv_handle_t) -> *mut c_void {
        if address.is_null() {
            null_mut()
        } else {
            (*address).data
        }
    }
);

export!(
    fn uv_handle_set_data(address: *mut uv_handle_t, data: *mut c_void) -> () {
        if !address.is_null() {
            (*address).data = data;
        }
    }
);

export!(
    fn uv_handle_get_loop(address: *const uv_handle_t) -> *mut uv_loop_t {
        if address.is_null() {
            null_mut()
        } else {
            (*address).loop_
        }
    }
);

export!(
    fn uv_req_get_type(address: *const uv_req_t) -> uv_req_type {
        if address.is_null() {
            UV_UNKNOWN_REQ
        } else {
            (*address).type_
        }
    }
);

export!(
    fn uv_req_get_data(address: *const uv_req_t) -> *mut c_void {
        if address.is_null() {
            null_mut()
        } else {
            (*address).data
        }
    }
);

export!(
    fn uv_req_set_data(address: *mut uv_req_t, data: *mut c_void) -> () {
        if !address.is_null() {
            (*address).data = data;
        }
    }
);

export!(
    fn uv_async_init(
        loop_: *mut uv_loop_t,
        address: *mut uv_async_t,
        callback: uv_async_cb,
    ) -> i32 {
        let mut registry = REGISTRY.lock().unwrap();
        let result = registry.init(loop_ as usize, address as usize, UV_ASYNC);
        if result != 0 {
            return result;
        }
        let handle = registry.handles.get_mut(&(address as usize)).unwrap();
        handle.callback = Callback::Async(callback);
        handle.active = true;
        registry.counts(loop_ as usize);
        0
    }
);

export!(
    fn uv_async_send(address: *mut uv_async_t) -> i32 {
        let mut registry = REGISTRY.lock().unwrap();
        let Some(handle) = registry
            .handles
            .get_mut(&(address as usize))
            .filter(|h| h.typ == UV_ASYNC && !h.closing)
        else {
            return UV_EINVAL;
        };
        handle.pending = true;
        let loop_ = handle.loop_;
        registry.wake(loop_);
        0
    }
);

fn stop_handle(address: usize, typ: uv_handle_type) -> i32 {
    let mut registry = REGISTRY.lock().unwrap();
    if !registry.usable(address, typ) {
        return UV_EINVAL;
    }
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    if typ == UV_POLL {
        let h = registry.handles[&address];
        if h.active {
            if let Some(backend) = registry.loops[&h.loop_].backend.as_ref() {
                if let Err(error) = backend.update(h.fd, h.events, 0) {
                    return error;
                }
            }
        }
    }
    let handle = registry.handles.get_mut(&address).unwrap();
    handle.active = false;
    let loop_ = handle.loop_;
    registry.counts(loop_);
    0
}

export!(
    fn uv_timer_init(loop_: *mut uv_loop_t, address: *mut uv_timer_t) -> i32 {
        REGISTRY
            .lock()
            .unwrap()
            .init(loop_ as usize, address as usize, UV_TIMER)
    }
);

export!(
    fn uv_timer_start(
        address: *mut uv_timer_t,
        callback: uv_timer_cb,
        timeout: u64,
        repeat: u64,
    ) -> i32 {
        let mut registry = REGISTRY.lock().unwrap();
        let id = address as usize;
        if !registry.usable(id, UV_TIMER) || callback.is_none() {
            return UV_EINVAL;
        }
        let loop_ = registry.handles[&id].loop_;
        let (now, sequence) = {
            let l = registry.loops.get_mut(&loop_).unwrap();
            l.sequence += 1;
            (l.now, l.sequence)
        };
        let h = registry.handles.get_mut(&id).unwrap();
        h.callback = Callback::Timer(callback);
        h.repeat = repeat;
        h.deadline = now.saturating_add(timeout);
        h.order = sequence;
        h.active = true;
        registry.counts(loop_);
        registry.wake(loop_);
        0
    }
);

export!(
    fn uv_timer_stop(address: *mut uv_timer_t) -> i32 {
        stop_handle(address as usize, UV_TIMER)
    }
);

export!(
    fn uv_timer_again(address: *mut uv_timer_t) -> i32 {
        let (callback, repeat) = {
            let registry = REGISTRY.lock().unwrap();
            let id = address as usize;
            if !registry.usable(id, UV_TIMER) {
                return UV_EINVAL;
            }
            let h = registry.handles[&id];
            let Callback::Timer(callback) = h.callback else {
                return UV_EINVAL;
            };
            (callback, h.repeat)
        };
        if repeat != 0 {
            uv_timer_start(address, callback, repeat, repeat)
        } else {
            0
        }
    }
);

export!(
    fn uv_timer_set_repeat(address: *mut uv_timer_t, repeat: u64) -> () {
        let mut registry = REGISTRY.lock().unwrap();
        if registry.usable(address as usize, UV_TIMER) {
            registry
                .handles
                .get_mut(&(address as usize))
                .unwrap()
                .repeat = repeat;
        }
    }
);

export!(
    fn uv_timer_get_repeat(address: *const uv_timer_t) -> u64 {
        REGISTRY
            .lock()
            .unwrap()
            .handles
            .get(&(address as usize))
            .filter(|h| h.typ == UV_TIMER)
            .map_or(0, |h| h.repeat)
    }
);

export!(
    fn uv_timer_get_due_in(address: *const uv_timer_t) -> u64 {
        let registry = REGISTRY.lock().unwrap();
        registry
            .handles
            .get(&(address as usize))
            .filter(|h| h.typ == UV_TIMER && h.active)
            .map_or(0, |h| {
                h.deadline.saturating_sub(registry.loops[&h.loop_].now)
            })
    }
);
macro_rules! phase {
    ($init:ident, $start:ident, $stop:ident, $ty:ty, $cb:ty, $kind:expr, $variant:ident) => {
        export!(
            fn $init(loop_: *mut uv_loop_t, address: *mut $ty) -> i32 {
                REGISTRY
                    .lock()
                    .unwrap()
                    .init(loop_ as usize, address as usize, $kind)
            }
        );

        export!(
            fn $start(address: *mut $ty, callback: $cb) -> i32 {
                let mut registry = REGISTRY.lock().unwrap();
                let id = address as usize;
                if !registry.usable(id, $kind) || callback.is_none() {
                    return UV_EINVAL;
                }
                let h = registry.handles.get_mut(&id).unwrap();
                h.active = true;
                h.callback = Callback::$variant(callback);
                let loop_ = h.loop_;
                registry.counts(loop_);
                0
            }
        );

        export!(
            fn $stop(address: *mut $ty) -> i32 {
                stop_handle(address as usize, $kind)
            }
        );
    };
}
phase!(
    uv_idle_init,
    uv_idle_start,
    uv_idle_stop,
    uv_idle_t,
    uv_idle_cb,
    UV_IDLE,
    Idle
);
phase!(
    uv_prepare_init,
    uv_prepare_start,
    uv_prepare_stop,
    uv_prepare_t,
    uv_prepare_cb,
    UV_PREPARE,
    Prepare
);
phase!(
    uv_check_init,
    uv_check_start,
    uv_check_stop,
    uv_check_t,
    uv_check_cb,
    UV_CHECK,
    Check
);

unsafe fn poll_init(loop_: *mut uv_loop_t, address: *mut uv_poll_t, fd: usize) -> i32 {
    let mut registry = REGISTRY.lock().unwrap();
    let Some(l) = registry.loops.get(&(loop_ as usize)) else {
        return UV_EINVAL;
    };
    if address.is_null() || !owned(l) || l.closing {
        return UV_EINVAL;
    }
    if l.handles.iter().any(|id| {
        registry
            .handles
            .get(id)
            .is_some_and(|h| h.typ == UV_POLL && h.fd == fd && !h.closing)
    }) {
        return UV_EEXIST;
    }
    let ret = platform::poll_init(fd);
    if ret != 0 {
        return ret;
    }
    let result = registry.init(loop_ as usize, address as usize, UV_POLL);
    if result == 0 {
        registry.handles.get_mut(&(address as usize)).unwrap().fd = fd;
    }
    result
}

export!(
    fn uv_poll_init(loop_: *mut uv_loop_t, address: *mut uv_poll_t, fd: i32) -> i32 {
        if fd < 0 {
            return UV_EBADF;
        }

        #[cfg(windows)]
        {
            let _ = (loop_, address, fd);
            UV_ENOTSUP
        }

        #[cfg(unix)]
        {
            poll_init(loop_, address, fd as usize)
        }
    }
);

export!(
    fn uv_poll_init_socket(
        loop_: *mut uv_loop_t,
        address: *mut uv_poll_t,
        fd: uv_os_sock_t,
    ) -> i32 {
        poll_init(loop_, address, fd as usize)
    }
);

export!(
    fn uv_poll_start(address: *mut uv_poll_t, events: i32, callback: uv_poll_cb) -> i32 {
        let mut registry = REGISTRY.lock().unwrap();
        let id = address as usize;
        if !registry.usable(id, UV_POLL)
            || callback.is_none()
            || events & !((UV_READABLE | UV_WRITABLE | UV_DISCONNECT | UV_PRIORITIZED) as i32) != 0
        {
            return UV_EINVAL;
        }
        #[cfg(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        {
            let h = registry.handles[&id];
            if let Some(backend) = registry.loops[&h.loop_].backend.as_ref() {
                if let Err(error) =
                    backend.update(h.fd, if h.active { h.events } else { 0 }, events)
                {
                    return error;
                }
            }
        }
        let h = registry.handles.get_mut(&id).unwrap();
        h.events = events;
        h.callback = Callback::Poll(callback);
        h.active = events != 0;
        let loop_ = h.loop_;
        registry.counts(loop_);
        0
    }
);

export!(
    fn uv_poll_stop(address: *mut uv_poll_t) -> i32 {
        stop_handle(address as usize, UV_POLL)
    }
);

export!(
    fn uv_fileno(address: *const uv_handle_t, result: *mut uv_os_fd_t) -> i32 {
        let registry = REGISTRY.lock().unwrap();
        let Some(h) = registry
            .handles
            .get(&(address as usize))
            .filter(|h| h.typ == UV_POLL && !h.closing)
        else {
            return UV_EINVAL;
        };
        if result.is_null() {
            return UV_EINVAL;
        }
        *result = h.fd as _;
        0
    }
);

export!(
    fn uv_queue_work(
        address: *mut uv_loop_t,
        req: *mut uv_work_t,
        callback: uv_work_cb,
        after: uv_after_work_cb,
    ) -> i32 {
        let id = req as usize;
        let loop_ = address as usize;
        {
            let mut registry = REGISTRY.lock().unwrap();
            let Some(l) = registry.loops.get(&loop_) else {
                return UV_EINVAL;
            };
            if !owned(l) || l.closing || req.is_null() || callback.is_none() {
                return UV_EINVAL;
            }
            if registry.work.contains_key(&id) {
                return UV_EBUSY;
            }
            (*req).type_ = UV_WORK;
            (*req).loop_ = address;
            registry.work.insert(
                id,
                Work {
                    execute: callback,
                    complete: after,
                    state: WorkState::Queued,
                    result: 0,
                },
            );
            registry.loops.get_mut(&loop_).unwrap().work.push(id);
            registry.counts(loop_);
        }
        crate::napi::async_work::submit(move || {
            let callback = {
                let mut registry = REGISTRY.lock().unwrap();
                let work = registry.work.get_mut(&id).unwrap();
                if work.state == WorkState::Cancelled {
                    None
                } else {
                    work.state = WorkState::Running;
                    work.execute
                }
            };
            if let Some(callback) = callback {
                callback(id as _);
            }
            let mut registry = REGISTRY.lock().unwrap();
            let work = registry.work.get_mut(&id).unwrap();
            work.result = if callback.is_none() { UV_ECANCELED } else { 0 };
            work.state = WorkState::Ready;
            registry.wake(loop_);
        });
        0
    }
);

export!(
    fn uv_cancel(address: *mut uv_req_t) -> i32 {
        let mut registry = REGISTRY.lock().unwrap();
        let Some(work) = registry.work.get_mut(&(address as usize)) else {
            return UV_EINVAL;
        };
        if work.state != WorkState::Queued {
            return UV_EBUSY;
        }
        work.state = WorkState::Cancelled;
        0
    }
);
