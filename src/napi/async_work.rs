use crate::{abi::*, runtime::*};
use pyo3_ffi::*;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{
    Arc, Condvar, LazyLock, Mutex,
    atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
};
use std::thread;
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;
/// Shared native worker pool for Node-API and libuv requests.
struct Pool {
    tasks: Mutex<VecDeque<Job>>,
    ready: Condvar,
}
static POOL: LazyLock<Arc<Pool>> = LazyLock::new(|| {
    let pool = Arc::new(Pool {
        tasks: Mutex::new(VecDeque::new()),
        ready: Condvar::new(),
    });
    for _ in 0..4 {
        let pool = pool.clone();
        thread::spawn(move || {
            loop {
                let task = {
                    let mut tasks = pool.tasks.lock().unwrap();
                    while tasks.is_empty() {
                        tasks = pool.ready.wait(tasks).unwrap();
                    }
                    tasks.pop_front().unwrap()
                };
                task();
            }
        });
    }
    pool
});
/// Schedules native work on the shared worker pool.
pub fn submit(run: impl FnOnce() + Send + 'static) {
    POOL.tasks.lock().unwrap().push_back(Box::new(run));
    POOL.ready.notify_one();
}

struct Context {
    object: Ref,
    entered: bool,
}

impl Context {
    unsafe fn new(context: *mut PyObject) -> Self {
        let object = Ref::new(PyContext_Copy(context));
        let entered = !object.is_null() && PyContext_Enter(object.get()) == 0;
        Self { object, entered }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            if self.entered && PyContext_Exit(self.object.get()) < 0 {
                PyErr_WriteUnraisable(Py_None());
            }
        }
    }
}

struct Deferred {
    promise: Ref,
}

/// Rejects outstanding promises and releases their environment-owned references.
///
/// # Safety
/// The environment must be live, on its owner thread, with the GIL held.
pub unsafe fn clear_deferred(env: napi_env) {
    for address in std::mem::take(&mut (*state(env)).deferred) {
        let deferred = Box::from_raw(address as *mut Deferred);
        let error = call(
            PyExc_RuntimeError,
            &[text(c"Addon environment has shut down").get()],
        );
        if method(
            deferred.promise.get(),
            c"_settle",
            &[Py_True(), error.get()],
        )
        .is_null()
        {
            PyErr_WriteUnraisable(deferred.promise.get());
        }
    }
}

export!(
    fn napi_create_promise(
        env: napi_env,
        deferred: *mut napi_deferred,
        promise: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        require!(env, !deferred.is_null() && !promise.is_null());
        let value = make(c"Promise", &[]);
        if value.is_null() {
            return failed(env);
        }
        let handle = Box::new(Deferred {
            promise: Ref::borrow(value.get()),
        });
        let ret = save(env, promise, value);
        if ret == napi_ok {
            let address = Box::into_raw(handle);
            (*state(env)).deferred.insert(address as usize);
            *deferred = address.cast();
        }
        ret
    }
);

unsafe fn settle(
    env: napi_env,
    deferred: napi_deferred,
    value: napi_value,
    rejected: bool,
) -> napi_status {
    value!(env, value, resolution);
    let deferred = deferred.cast::<Deferred>();
    require!(env, (*state(env)).deferred.contains(&(deferred as usize)));
    let answer = method(
        (*deferred).promise.get(),
        c"_settle",
        &[if rejected { Py_True() } else { Py_False() }, resolution],
    );
    if answer.is_null() {
        return failed(env);
    }
    (*state(env)).deferred.remove(&(deferred as usize));
    drop(Box::from_raw(deferred));
    status(env, napi_ok)
}

export!(
    fn napi_resolve_deferred(
        env: napi_env,
        deferred: napi_deferred,
        value: napi_value,
    ) -> napi_status {
        settle(env, deferred, value, false)
    }
);

export!(
    fn napi_reject_deferred(
        env: napi_env,
        deferred: napi_deferred,
        value: napi_value,
    ) -> napi_status {
        settle(env, deferred, value, true)
    }
);

export!(
    fn napi_is_promise(env: napi_env, value: napi_value, result: *mut bool) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        *result = instance(object, c"Promise");
        status(env, napi_ok)
    }
);

struct AsyncContext {
    _resource: Ref,
    _name: Ref,
    python: Ref,
}

struct CallbackScope {
    python: Ref,
}

export!(
    fn napi_async_init(
        env: napi_env,
        resource: napi_value,
        name: napi_value,
        result: *mut napi_async_context,
    ) -> napi_status {
        value!(env, name, label);
        require!(env, !result.is_null());
        let name = make(c"_string", &[label]);
        let resource = Ref::borrow(if resource.is_null() {
            undefined()
        } else {
            get(env, resource)
        });
        let python = Ref::new(PyContext_CopyCurrent());
        if name.is_null() || resource.is_null() || python.is_null() {
            return failed(env);
        }
        let context = Box::into_raw(Box::new(AsyncContext {
            _resource: resource,
            _name: name,
            python,
        }));
        (*state(env)).async_contexts.insert(context as usize);
        *result = context.cast();
        status(env, napi_ok)
    }
);

export!(
    fn napi_async_destroy(env: napi_env, context: napi_async_context) -> napi_status {
        enter!(env);
        let context = context.cast::<AsyncContext>();
        require!(
            env,
            (*state(env)).async_contexts.contains(&(context as usize))
        );
        (*state(env)).async_contexts.remove(&(context as usize));
        drop(Box::from_raw(context));
        status(env, napi_ok)
    }
);

export!(
    fn napi_make_callback(
        env: napi_env,
        context: napi_async_context,
        receiver: napi_value,
        func: napi_value,
        argc: usize,
        argv: *const napi_value,
        result: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        let context = context.cast::<AsyncContext>();
        require!(
            env,
            context.is_null() || (*state(env)).async_contexts.contains(&(context as usize))
        );
        let _context = if context.is_null() {
            None
        } else {
            let entered = Context::new((*context).python.get());
            if !entered.entered {
                return failed(env);
            }
            Some(entered)
        };
        super::objects::napi_call_function(env, receiver, func, argc, argv, result)
    }
);

export!(
    fn napi_open_callback_scope(
        env: napi_env,
        _resource: napi_value,
        context: napi_async_context,
        result: *mut napi_callback_scope,
    ) -> napi_status {
        enter!(env);
        let context = context.cast::<AsyncContext>();
        require!(
            env,
            !result.is_null() && (*state(env)).async_contexts.contains(&(context as usize))
        );
        let python = Ref::new(PyContext_Copy((*context).python.get()));
        if python.is_null() || PyContext_Enter(python.get()) < 0 {
            return failed(env);
        }
        let scope = Box::into_raw(Box::new(CallbackScope { python }));
        (*state(env)).callback_scopes.push(scope as usize);
        *result = scope.cast();
        status(env, napi_ok)
    }
);

export!(
    fn napi_close_callback_scope(env: napi_env, scope: napi_callback_scope) -> napi_status {
        enter!(env);
        let scope = scope.cast::<CallbackScope>();
        if (*state(env)).callback_scopes.last() != Some(&(scope as usize)) {
            return status(env, napi_callback_scope_mismatch);
        }
        if PyContext_Exit((*scope).python.get()) < 0 {
            return failed(env);
        }
        (*state(env)).callback_scopes.pop();
        drop(Box::from_raw(scope));
        status(env, napi_ok)
    }
);

const IDLE: u8 = 0;
const QUEUED: u8 = 1;
const RUNNING: u8 = 2;
const READY: u8 = 3;
const DONE: u8 = 4;
const CANCELLED: u8 = 5;
/// Tracks a native async request across execution and owner-thread completion.
struct Work {
    id: usize,
    env: usize,
    execute: napi_async_execute_callback,
    complete: napi_async_complete_callback,
    data: usize,
    python: AtomicUsize,
    state: AtomicU8,
}
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
static WORKS: LazyLock<Mutex<HashMap<usize, Arc<Work>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
fn work(handle: napi_async_work) -> Option<Arc<Work>> {
    WORKS.lock().unwrap().get(&(handle as usize)).cloned()
}

export!(
    fn napi_create_async_work(
        env: napi_env,
        _resource: napi_value,
        name: napi_value,
        execute: napi_async_execute_callback,
        complete: napi_async_complete_callback,
        data: *mut c_void,
        result: *mut napi_async_work,
    ) -> napi_status {
        value!(env, name, label);
        require!(
            env,
            execute.is_some() && complete.is_some() && !result.is_null()
        );
        if make(c"_string", &[label]).is_null() {
            return failed(env);
        }
        let python = Ref::new(PyContext_CopyCurrent());
        if python.is_null() {
            return failed(env);
        }
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let work = Arc::new(Work {
            id,
            env: env as usize,
            execute,
            complete,
            data: data as usize,
            python: AtomicUsize::new(python.release() as usize),
            state: AtomicU8::new(IDLE),
        });
        WORKS.lock().unwrap().insert(id, work);
        *result = id as napi_async_work;
        status(env, napi_ok)
    }
);

export!(
    fn napi_delete_async_work(env: napi_env, handle: napi_async_work) -> napi_status {
        require!(env, owner(env));
        let Some(work) = work(handle).filter(|work| work.env == env as usize) else {
            return status(env, napi_invalid_arg);
        };
        require!(
            env,
            [IDLE, DONE].contains(&work.state.load(Ordering::Acquire))
        );
        WORKS.lock().unwrap().remove(&work.id);
        Py_XDECREF(work.python.swap(0, Ordering::AcqRel) as *mut PyObject);
        status(env, napi_ok)
    }
);

export!(
    fn napi_queue_async_work(env: napi_env, handle: napi_async_work) -> napi_status {
        require!(env, owner(env));
        let Some(work) = work(handle).filter(|work| work.env == env as usize) else {
            return status(env, napi_invalid_arg);
        };
        require!(
            env,
            !closing(env)
                && work
                    .state
                    .compare_exchange(IDLE, QUEUED, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
        );
        submit(move || {
            let executed = work
                .state
                .compare_exchange(QUEUED, RUNNING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok();
            if executed {
                work.execute.unwrap()(work.env as _, work.data as _);
            }
            let _registry = WORKS.lock().unwrap();
            work.state.store(READY, Ordering::Release);
            enqueue(work.env as _, move || {
                let env = work.env as napi_env;
                work.state.store(DONE, Ordering::Release);
                let original = Ref::new(work.python.swap(0, Ordering::AcqRel) as *mut PyObject);
                let context = Context::new(original.get());
                if !context.entered {
                    failed(env);
                    return;
                }
                work.complete.unwrap()(
                    env,
                    if executed { napi_ok } else { napi_cancelled },
                    work.data as _,
                );
            });
        });
        status(env, napi_ok)
    }
);

export!(
    fn napi_cancel_async_work(env: napi_env, handle: napi_async_work) -> napi_status {
        require!(env, owner(env));
        let Some(work) = work(handle).filter(|work| work.env == env as usize) else {
            return status(env, napi_invalid_arg);
        };
        status(
            env,
            if work
                .state
                .compare_exchange(QUEUED, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                napi_ok
            } else {
                napi_generic_failure
            },
        )
    }
);

/// Shared state for a thread-safe function and its pending callbacks.
struct Threadsafe {
    id: usize,
    env: usize,
    function: AtomicUsize,
    python: AtomicUsize,
    max_queue_size: usize,
    finalize_data: usize,
    finalize: napi_finalize,
    context: usize,
    call_js: napi_threadsafe_function_call_js,
    state: Mutex<ThreadsafeState>,
    space: Condvar,
}

struct ThreadsafeState {
    threads: usize,
    queued: usize,
    closing: bool,
    aborted: bool,
    finalized: bool,
    referenced: bool,
}
static FUNCTIONS: LazyLock<Mutex<HashMap<usize, Arc<Threadsafe>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
fn function(handle: napi_threadsafe_function) -> Option<Arc<Threadsafe>> {
    FUNCTIONS.lock().unwrap().get(&(handle as usize)).cloned()
}

unsafe fn finish(function: &Arc<Threadsafe>, state: &mut ThreadsafeState) {
    if state.finalized
        || !state.closing
        || state.queued != 0
        || (state.threads != 0 && !closing(function.env as _))
    {
        return;
    }
    state.finalized = true;
    let function = function.clone();
    enqueue(function.env as _, move || {
        if let Some(finalize) = function.finalize {
            finalize(
                function.env as _,
                function.finalize_data as _,
                function.context as _,
            );
        }
        Py_XDECREF(function.function.swap(0, Ordering::AcqRel) as *mut PyObject);
        Py_XDECREF(function.python.swap(0, Ordering::AcqRel) as *mut PyObject);
        FUNCTIONS.lock().unwrap().remove(&function.id);
    });
}

export!(
    fn napi_create_threadsafe_function(
        env: napi_env,
        func: napi_value,
        _resource: napi_value,
        name: napi_value,
        max_queue_size: usize,
        initial_thread_count: usize,
        finalize_data: *mut c_void,
        finalize: napi_finalize,
        context: *mut c_void,
        call_js: napi_threadsafe_function_call_js,
        result: *mut napi_threadsafe_function,
    ) -> napi_status {
        value!(env, name, label);
        require!(
            env,
            !result.is_null()
                && initial_thread_count != 0
                && (!func.is_null() || call_js.is_some())
        );
        if make(c"_string", &[label]).is_null() {
            return failed(env);
        }
        let func = if func.is_null() {
            null_mut()
        } else {
            let value = get(env, func);
            require!(env, !value.is_null());
            if PyCallable_Check(value) == 0 {
                return status(env, napi_function_expected);
            }
            value
        };
        let python = Ref::new(PyContext_CopyCurrent());
        if python.is_null() {
            return failed(env);
        }
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let function = Arc::new(Threadsafe {
            id,
            env: env as usize,
            function: AtomicUsize::new(Ref::borrow(func).release() as usize),
            python: AtomicUsize::new(python.release() as usize),
            max_queue_size,
            finalize_data: finalize_data as usize,
            finalize,
            context: context as usize,
            call_js,
            state: Mutex::new(ThreadsafeState {
                threads: initial_thread_count,
                queued: 0,
                closing: false,
                aborted: false,
                finalized: false,
                referenced: true,
            }),
            space: Condvar::new(),
        });
        FUNCTIONS.lock().unwrap().insert(id, function);
        *result = id as _;
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_threadsafe_function_context(
        handle: napi_threadsafe_function,
        result: *mut *mut c_void,
    ) -> napi_status {
        let Some(function) = function(handle) else {
            return napi_invalid_arg;
        };
        if result.is_null() {
            return napi_invalid_arg;
        }
        *result = function.context as _;
        napi_ok
    }
);

export!(
    fn napi_call_threadsafe_function(
        handle: napi_threadsafe_function,
        data: *mut c_void,
        mode: napi_threadsafe_function_call_mode,
    ) -> napi_status {
        let Some(function) = function(handle) else {
            return napi_invalid_arg;
        };
        let env = function.env as napi_env;
        let mut state = function.state.lock().unwrap();
        loop {
            if state.closing || closing(env) {
                return napi_closing;
            }
            if function.max_queue_size == 0 || state.queued < function.max_queue_size {
                break;
            }
            if mode == napi_tsfn_nonblocking || owner(env) {
                return napi_queue_full;
            }
            state = function.space.wait(state).unwrap();
        }
        state.queued += 1;
        let task = function.clone();
        let data = data as usize;
        enqueue(env, move || {
            let function = task;
            let aborted = {
                let mut state = function.state.lock().unwrap();
                state.queued -= 1;
                function.space.notify_one();
                state.aborted
            };
            let env = function.env as napi_env;
            let context = Context::new(function.python.load(Ordering::Acquire) as _);
            if !context.entered {
                failed(env);
            }
            if aborted || !context.entered {
                if let Some(call_js) = function.call_js {
                    call_js(null_mut(), null_mut(), function.context as _, data as _);
                }
            } else {
                let func = function.function.load(Ordering::Acquire) as *mut PyObject;
                if let Some(call_js) = function.call_js {
                    call_js(env, hold(env, func), function.context as _, data as _);
                } else if !func.is_null() {
                    super::objects::napi_call_function(
                        env,
                        hold(env, undefined()),
                        hold(env, func),
                        0,
                        std::ptr::null(),
                        null_mut(),
                    );
                }
            }
            let mut state = function.state.lock().unwrap();
            finish(&function, &mut state);
        });
        napi_ok
    }
);

export!(
    fn napi_acquire_threadsafe_function(handle: napi_threadsafe_function) -> napi_status {
        let Some(function) = function(handle) else {
            return napi_invalid_arg;
        };
        let mut state = function.state.lock().unwrap();
        if state.closing || closing(function.env as _) {
            return napi_closing;
        }
        state.threads += 1;
        napi_ok
    }
);

export!(
    fn napi_release_threadsafe_function(
        handle: napi_threadsafe_function,
        mode: napi_threadsafe_function_release_mode,
    ) -> napi_status {
        let Some(function) = function(handle) else {
            return napi_invalid_arg;
        };
        let mut state = function.state.lock().unwrap();
        if state.threads == 0 {
            return napi_invalid_arg;
        }
        state.threads -= 1;
        if mode == napi_tsfn_abort || state.threads == 0 {
            state.closing = true;
            state.aborted |= mode == napi_tsfn_abort;
            function.space.notify_all();
        }
        finish(&function, &mut state);
        napi_ok
    }
);
macro_rules! reference {
    ($name:ident, $value:expr) => {
        export!(
            fn $name(env: napi_env, handle: napi_threadsafe_function) -> napi_status {
                let Some(function) = function(handle).filter(|f| f.env == env as usize) else {
                    return status(env, napi_invalid_arg);
                };
                function.state.lock().unwrap().referenced = $value;
                status(env, napi_ok)
            }
        );
    };
}
reference!(napi_ref_threadsafe_function, true);
reference!(napi_unref_threadsafe_function, false);

struct AsyncCleanup {
    env: usize,
    hook: napi_async_cleanup_hook,
    data: usize,
    removed: AtomicBool,
}

export!(
    fn napi_add_async_cleanup_hook(
        env: napi_env,
        hook: napi_async_cleanup_hook,
        data: *mut c_void,
        result: *mut napi_async_cleanup_hook_handle,
    ) -> napi_status {
        require!(env, owner(env) && hook.is_some());
        let handle = Box::into_raw(Box::new(AsyncCleanup {
            env: env as usize,
            hook,
            data: data as usize,
            removed: AtomicBool::new(false),
        }));
        (*state(env)).async_cleanup.push(handle as usize);
        if !result.is_null() {
            *result = handle.cast();
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_remove_async_cleanup_hook(handle: napi_async_cleanup_hook_handle) -> napi_status {
        let handle = handle.cast::<AsyncCleanup>();
        if handle.is_null() || (*handle).removed.swap(true, Ordering::AcqRel) {
            return napi_invalid_arg;
        }
        status((*handle).env as _, napi_ok)
    }
);

/// Aborts thread-safe functions and wakes blocked producers before cleanup hooks run.
///
/// # Safety
/// The environment must be live, on its owner thread, with the GIL held.
pub unsafe fn begin_shutdown(env: napi_env) {
    let functions: Vec<_> = FUNCTIONS
        .lock()
        .unwrap()
        .values()
        .filter(|f| f.env == env as usize)
        .cloned()
        .collect();
    for function in functions {
        let mut state = function.state.lock().unwrap();
        state.closing = true;
        state.aborted = true;
        function.space.notify_all();
        finish(&function, &mut state);
    }
}

/// Runs asynchronous cleanup and waits for native workers while pumping both queues.
///
/// # Safety
/// The environment must be live, on its owner thread, with the GIL held.
pub unsafe fn shutdown(env: napi_env) {
    let hooks = std::mem::take(&mut (*state(env)).async_cleanup);
    for handle in hooks.iter().rev() {
        let ptr = *handle as *mut AsyncCleanup;
        if !(*ptr).removed.load(Ordering::Acquire) {
            (*ptr).hook.unwrap()(ptr.cast(), (*ptr).data as _);
        }
    }
    {
        let works = WORKS.lock().unwrap();
        for work in works.values().filter(|w| w.env == env as usize) {
            let _ =
                work.state
                    .compare_exchange(QUEUED, CANCELLED, Ordering::AcqRel, Ordering::Acquire);
        }
    }
    loop {
        let pending = WORKS.lock().unwrap().values().any(|work| {
            work.env == env as usize
                && [QUEUED, RUNNING, CANCELLED].contains(&work.state.load(Ordering::Acquire))
        });
        // Completions and cleanup hooks can depend on each other across both queues.
        crate::uv::poll_uv(env);
        drain(env, 256);
        if !PyErr_Occurred().is_null() {
            PyErr_WriteUnraisable(Py_None());
        }
        if !pending {
            break;
        }
        without_gil(|| thread::sleep(Duration::from_millis(1)));
    }
    while hooks.iter().any(|handle| {
        !(*(*handle as *mut AsyncCleanup))
            .removed
            .load(Ordering::Acquire)
    }) {
        crate::uv::poll_uv(env);
        drain(env, 256);
        if !PyErr_Occurred().is_null() {
            PyErr_WriteUnraisable(Py_None());
        }
        without_gil(|| thread::sleep(Duration::from_millis(1)));
    }
    for handle in hooks {
        drop(Box::from_raw(handle as *mut AsyncCleanup));
    }
}

/// Releases contexts for requests the addon never queued or deleted.
///
/// # Safety
/// The environment must be live, on its owner thread, with the GIL held.
pub unsafe fn clear_work(env: napi_env) {
    let abandoned: Vec<_> = {
        let mut works = WORKS.lock().unwrap();
        let ids: Vec<_> = works
            .values()
            .filter(|work| work.env == env as usize)
            .map(|work| work.id)
            .collect();
        ids.into_iter().filter_map(|id| works.remove(&id)).collect()
    };
    for work in abandoned {
        Py_XDECREF(work.python.swap(0, Ordering::AcqRel) as *mut PyObject);
    }
}

/// Releases async contexts retained by addons until environment teardown.
///
/// # Safety
/// The environment must be live, on its owner thread, with the GIL held.
pub unsafe fn clear_contexts(env: napi_env) {
    while let Some(address) = (*state(env)).callback_scopes.pop() {
        let scope = Box::from_raw(address as *mut CallbackScope);
        if PyContext_Exit(scope.python.get()) < 0 {
            PyErr_WriteUnraisable(Py_None());
        }
    }
    for address in std::mem::take(&mut (*state(env)).async_contexts) {
        drop(Box::from_raw(address as *mut AsyncContext));
    }
}
