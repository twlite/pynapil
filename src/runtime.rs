use crate::abi::*;
use pyo3_ffi::*;
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::thread::{self, ThreadId};

/// Owns a CPython reference and releases it on drop. Drop must run with the GIL held.
pub struct Ref(*mut PyObject);

impl Ref {
    /// Takes ownership of a new reference without incrementing its count.
    pub fn new(object: *mut PyObject) -> Self {
        Self(object)
    }

    /// Creates an owned reference from a borrowed pointer.
    ///
    /// # Safety
    /// The GIL must be held and the pointer must be null or a live Python object.
    pub unsafe fn borrow(object: *mut PyObject) -> Self {
        Py_XINCREF(object);
        Self(object)
    }

    pub fn get(&self) -> *mut PyObject {
        self.0
    }

    pub fn is_null(&self) -> bool {
        self.0.is_null()
    }

    /// Transfers the owned reference to the caller without decrementing its count.
    pub fn release(mut self) -> *mut PyObject {
        std::mem::replace(&mut self.0, null_mut())
    }
}

impl Default for Ref {
    fn default() -> Self {
        Self(null_mut())
    }
}

impl Drop for Ref {
    fn drop(&mut self) {
        unsafe { Py_XDECREF(self.0) }
    }
}

/// Owns the Python references associated with a Node-API handle scope.
pub struct Scope {
    pub handles: Vec<(usize, Ref)>,
    pub escapable: bool,
    pub escaped: bool,
    pub implicit: bool,
}

impl Scope {
    pub fn new(implicit: bool, escapable: bool) -> Self {
        Self {
            handles: vec![],
            escapable,
            escaped: false,
            implicit,
        }
    }
}

/// Tracks the addon environment and its owner thread.
pub struct Env {
    pub filename: CString,
    pub owner: ThreadId,
    pub closing: AtomicBool,
    pub state: std::cell::UnsafeCell<EnvState>,
}

/// Mutable environment state, accessed on the owner thread.
pub struct EnvState {
    pub scopes: Vec<Box<Scope>>,
    pub handles: HashMap<usize, *mut PyObject>,
    pub singletons: HashMap<usize, usize>,
    pub pending: Ref,
    pub global: Ref,
    pub last_error: napi_extended_error_info,
    pub api_version: u32,
    pub cleanup: Vec<(napi_cleanup_hook, usize)>,
    pub async_cleanup: Vec<usize>,
    pub finalizers: HashMap<usize, Ref>,
    pub references: HashSet<usize>,
    pub deferred: HashSet<usize>,
    pub async_contexts: HashSet<usize>,
    pub callback_scopes: Vec<usize>,
    pub instance_data: usize,
    pub instance_finalizer: napi_finalize,
    pub instance_hint: usize,
    pub external_memory: i64,
    pub uv_loop: usize,
}

pub struct CallbackInfo {
    pub env: napi_env,
    pub recv: napi_value,
    pub target: napi_value,
    pub args: Vec<napi_value>,
    pub data: *mut c_void,
}

static NEXT_HANDLE: AtomicUsize = AtomicUsize::new(1);
static ENVIRONMENTS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
type Task = Box<dyn FnOnce() + Send>;
static TASKS: Mutex<VecDeque<(usize, Task)>> = Mutex::new(VecDeque::new());
thread_local! {
    static ACTIVE_ENV: Cell<napi_env> = const { Cell::new(null_mut()) };
    static LEGACY: Cell<napi_addon_register_func> = const { Cell::new(None) };
}

pub fn current_env() -> napi_env {
    ACTIVE_ENV.get()
}

pub unsafe fn owner(env: napi_env) -> bool {
    !env.is_null() && (*env.cast::<Env>()).owner == thread::current().id()
}

pub unsafe fn closing(env: napi_env) -> bool {
    env.is_null() || (*env.cast::<Env>()).closing.load(Ordering::Acquire)
}

/// Returns the mutable state pointer without creating a Rust reference.
///
/// # Safety
/// The environment must be live. Access to its state must remain on the owner thread.
pub unsafe fn state(env: napi_env) -> *mut EnvState {
    (*env.cast::<Env>()).state.get()
}

pub unsafe fn entered(env: napi_env) -> bool {
    owner(env) && !(*state(env)).scopes.is_empty()
}

/// Restores the previous active environment and closes implicit scopes on drop.
pub struct Frame {
    env: napi_env,
    previous: napi_env,
    depth: usize,
}

impl Frame {
    pub unsafe fn new(env: napi_env) -> Self {
        let previous = ACTIVE_ENV.replace(env);
        let depth = (*state(env)).scopes.len();
        (*state(env)).scopes.push(Box::new(Scope::new(true, false)));
        Self {
            env,
            previous,
            depth,
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            while (*state(self.env)).scopes.len() > self.depth {
                close_scope(self.env);
            }
            ACTIVE_ENV.set(self.previous);
        }
    }
}

pub unsafe fn close_scope(env: napi_env) {
    if let Some(scope) = (*state(env)).scopes.pop() {
        for (id, _) in &scope.handles {
            (*state(env)).handles.remove(id);
        }
        drop(scope);
    }
}

/// Registers an opaque handle in the specified scope and retains the object.
///
/// # Safety
/// The environment and scope must be live, the GIL held, and the object null or valid.
pub unsafe fn hold_in(env: napi_env, scope: *mut Scope, object: *mut PyObject) -> napi_value {
    if object.is_null() {
        return null_mut();
    }
    let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    (*state(env)).handles.insert(id, object);
    (*scope).handles.push((id, Ref::borrow(object)));
    id as napi_value
}

pub unsafe fn hold(env: napi_env, object: *mut PyObject) -> napi_value {
    if !entered(env) || object.is_null() {
        return null_mut();
    }
    if [undefined(), Py_None(), Py_True(), Py_False()].contains(&object) {
        let state = &mut *state(env);
        let id = *state
            .singletons
            .entry(object as usize)
            .or_insert_with(|| NEXT_HANDLE.fetch_add(1, Ordering::Relaxed));
        state.handles.insert(id, object);
        return id as napi_value;
    }
    let scope = &mut **(*state(env)).scopes.last_mut().unwrap() as *mut Scope;
    hold_in(env, scope, object)
}

/// Resolves an opaque handle to a borrowed Python reference.
///
/// # Safety
/// A non-null environment must be live. Use the returned reference only while its owning scope or environment remains valid.
pub unsafe fn get(env: napi_env, value: napi_value) -> *mut PyObject {
    if !entered(env) || value.is_null() {
        return null_mut();
    }
    (*state(env))
        .handles
        .get(&(value as usize))
        .copied()
        .unwrap_or(null_mut())
}

pub unsafe fn status(env: napi_env, code: napi_status) -> napi_status {
    const MESSAGES: [&CStr; 24] = [
        c"",
        c"Invalid argument",
        c"Object expected",
        c"String expected",
        c"Name expected",
        c"Function expected",
        c"Number expected",
        c"Boolean expected",
        c"Array expected",
        c"Operation failed",
        c"Exception pending",
        c"Cancelled",
        c"Handle already escaped",
        c"Handle scope mismatch",
        c"Callback scope mismatch",
        c"Queue full",
        c"Environment closing",
        c"BigInt expected",
        c"Date expected",
        c"ArrayBuffer expected",
        c"Detachable ArrayBuffer expected",
        c"Would deadlock",
        c"External buffers not allowed",
        c"Cannot run JavaScript",
    ];
    if owner(env) {
        (*state(env)).last_error = napi_extended_error_info {
            error_message: if code == napi_ok {
                null()
            } else {
                MESSAGES
                    .get(code as usize)
                    .unwrap_or(&c"Operation failed")
                    .as_ptr()
            },
            engine_reserved: null_mut(),
            engine_error_code: 0,
            error_code: code,
        };
    }
    code
}

pub unsafe fn failed(env: napi_env) -> napi_status {
    if !PyErr_Occurred().is_null() {
        let value = PyErr_GetRaisedException();
        if owner(env) {
            (*state(env)).pending = Ref::new(if value.is_null() {
                Py_NewRef(Py_None())
            } else {
                value
            });
        } else {
            Py_XDECREF(value);
        }
        return status(env, napi_pending_exception);
    }
    status(env, napi_generic_failure)
}

pub unsafe fn raise_pending(env: napi_env) -> bool {
    let error = std::mem::take(&mut (*state(env)).pending);
    if error.is_null() {
        return false;
    }
    let typ = if PyExceptionInstance_Check(error.get()) != 0 {
        Py_TYPE(error.get()).cast()
    } else {
        PyExc_RuntimeError
    };
    PyErr_SetObject(typ, error.get());
    true
}

pub unsafe fn model(name: &CStr) -> Ref {
    let module = Ref::new(PyImport_ImportModule(c"pynapil._model".as_ptr()));
    if module.is_null() {
        return Ref::default();
    }
    Ref::new(PyObject_GetAttrString(module.get(), name.as_ptr()))
}

pub unsafe fn undefined() -> *mut PyObject {
    // The model owns this singleton for the lifetime of the interpreter.
    static UNDEFINED: AtomicUsize = AtomicUsize::new(0);
    let mut value = UNDEFINED.load(Ordering::Acquire);
    if value == 0 {
        value = model(c"undefined").release() as usize;
        UNDEFINED.store(value, Ordering::Release);
    }
    value as *mut PyObject
}

pub unsafe fn instance(object: *mut PyObject, name: &CStr) -> bool {
    if object.is_null() {
        return false;
    }
    let class = model(name);
    !class.is_null() && PyObject_IsInstance(object, class.get()) == 1
}

pub unsafe fn object_like(object: *mut PyObject) -> bool {
    !object.is_null()
        && (instance(object, c"Object")
            || PyCallable_Check(object) != 0
            || PyExceptionInstance_Check(object) != 0
            || PyDict_Check(object) != 0)
}

pub unsafe fn value_type(object: *mut PyObject) -> napi_valuetype {
    if object == undefined() {
        napi_undefined
    } else if object == Py_None() {
        napi_null
    } else if PyBool_Check(object) != 0 {
        napi_boolean
    } else if instance(object, c"BigInt") {
        napi_bigint
    } else if PyFloat_Check(object) != 0 || PyLong_Check(object) != 0 {
        napi_number
    } else if PyUnicode_Check(object) != 0 {
        napi_string
    } else if instance(object, c"Symbol") {
        napi_symbol
    } else if instance(object, c"_External") {
        napi_external
    } else if PyCallable_Check(object) != 0 {
        napi_function
    } else {
        napi_object
    }
}

pub unsafe fn save(env: napi_env, result: *mut napi_value, value: Ref) -> napi_status {
    if !entered(env) || result.is_null() {
        return status(env, napi_invalid_arg);
    }
    if value.is_null() {
        return failed(env);
    }
    *result = hold(env, value.get());
    status(env, napi_ok)
}

pub unsafe fn borrowed(
    env: napi_env,
    result: *mut napi_value,
    value: *mut PyObject,
) -> napi_status {
    save(env, result, Ref::borrow(value))
}

pub unsafe fn tuple(args: &[*mut PyObject]) -> Ref {
    let result = Ref::new(PyTuple_New(args.len() as isize));
    if result.is_null() {
        return result;
    }
    for (i, arg) in args.iter().enumerate() {
        if arg.is_null() {
            return Ref::default();
        }
        PyTuple_SET_ITEM(result.get(), i as isize, Py_NewRef(*arg));
    }
    result
}

pub unsafe fn call(function: *mut PyObject, args: &[*mut PyObject]) -> Ref {
    if function.is_null() {
        return Ref::default();
    }
    let args = tuple(args);
    if args.is_null() {
        return Ref::default();
    }
    Ref::new(PyObject_CallObject(function, args.get()))
}

pub unsafe fn make(name: &CStr, args: &[*mut PyObject]) -> Ref {
    call(model(name).get(), args)
}

pub unsafe fn attr(object: *mut PyObject, name: &CStr) -> Ref {
    Ref::new(PyObject_GetAttrString(object, name.as_ptr()))
}

pub unsafe fn method(object: *mut PyObject, name: &CStr, args: &[*mut PyObject]) -> Ref {
    call(attr(object, name).get(), args)
}

pub unsafe fn text(value: &CStr) -> Ref {
    Ref::new(PyUnicode_FromString(value.as_ptr()))
}

pub unsafe fn args_tuple(env: napi_env, count: usize, argv: *const napi_value) -> Ref {
    if count > 0 && argv.is_null() {
        PyErr_SetString(PyExc_ValueError, c"Missing argument array".as_ptr());
        return Ref::default();
    }
    let mut values = Vec::with_capacity(count);
    for i in 0..count {
        let value = get(env, *argv.add(i));
        if value.is_null() {
            PyErr_SetString(PyExc_ValueError, c"Invalid argument handle".as_ptr());
            return Ref::default();
        }
        values.push(value);
    }
    tuple(&values)
}

pub unsafe fn make_error(typ: *mut PyObject, message: *mut PyObject, code: *mut PyObject) -> Ref {
    let error = call(typ, &[message]);
    if error.is_null() || PyObject_SetAttrString(error.get(), c"message".as_ptr(), message) < 0 {
        return Ref::default();
    }
    if !code.is_null() && PyObject_SetAttrString(error.get(), c"code".as_ptr(), code) < 0 {
        return Ref::default();
    }
    error
}

struct Function {
    env: napi_env,
    callback: napi_callback,
    data: *mut c_void,
}

unsafe extern "C" fn destroy_function(capsule: *mut PyObject) {
    drop(Box::from_raw(
        PyCapsule_GetPointer(capsule, c"pynapil.function".as_ptr()).cast::<Function>(),
    ));
}

pub unsafe fn make_function(
    env: napi_env,
    name: *const c_char,
    length: usize,
    callback: napi_callback,
    data: *mut c_void,
    constructor: bool,
) -> Ref {
    let raw = Box::into_raw(Box::new(Function {
        env,
        callback,
        data,
    }));
    let capsule = Ref::new(PyCapsule_New(
        raw.cast(),
        c"pynapil.function".as_ptr(),
        Some(destroy_function),
    ));
    if capsule.is_null() {
        drop(Box::from_raw(raw));
        return Ref::default();
    }
    let length = if name.is_null() {
        0
    } else if length == usize::MAX {
        CStr::from_ptr(name).to_bytes().len()
    } else {
        length
    };
    let label = Ref::new(PyUnicode_DecodeUTF8(
        if name.is_null() { c"".as_ptr() } else { name },
        length as isize,
        c"replace".as_ptr(),
    ));
    make(
        c"_NativeFunction",
        &[
            capsule.get(),
            label.get(),
            if constructor { Py_True() } else { Py_False() },
        ],
    )
}

unsafe extern "C" fn invoke(_: *mut PyObject, args: *mut PyObject) -> *mut PyObject {
    if PyTuple_Size(args) != 4 {
        PyErr_SetString(PyExc_TypeError, c"Expected four arguments".as_ptr());
        return null_mut();
    }
    let capsule = PyTuple_GetItem(args, 0);
    let receiver = PyTuple_GetItem(args, 1);
    let argv = PyTuple_GetItem(args, 2);
    let target = PyTuple_GetItem(args, 3);
    if PyTuple_Check(argv) == 0 {
        PyErr_SetString(
            PyExc_TypeError,
            c"Native arguments must be a tuple".as_ptr(),
        );
        return null_mut();
    }
    let function = PyCapsule_GetPointer(capsule, c"pynapil.function".as_ptr()).cast::<Function>();
    if function.is_null() {
        return null_mut();
    }
    let env = (*function).env;
    if !owner(env) || closing(env) {
        PyErr_SetString(
            PyExc_RuntimeError,
            c"Addon calls must run on the loading thread".as_ptr(),
        );
        return null_mut();
    }
    let _frame = Frame::new(env);
    let mut info = CallbackInfo {
        env,
        recv: hold(env, receiver),
        target: if target == undefined() {
            null_mut()
        } else {
            hold(env, target)
        },
        args: vec![],
        data: (*function).data,
    };
    for i in 0..PyTuple_Size(argv) {
        info.args.push(hold(env, PyTuple_GetItem(argv, i)));
    }
    let result = (*function).callback.unwrap()(env, (&mut info as *mut CallbackInfo).cast());
    if raise_pending(env) {
        return null_mut();
    }
    let value = if result.is_null() {
        undefined()
    } else {
        get(env, result)
    };
    if value.is_null() {
        PyErr_SetString(
            PyExc_RuntimeError,
            c"Native callback returned an invalid handle".as_ptr(),
        );
        return null_mut();
    }
    Py_NewRef(value)
}

struct Finalizer {
    env: usize,
    data: usize,
    callback: napi_finalize,
    hint: usize,
    active: bool,
}

unsafe extern "C" fn destroy_finalizer(capsule: *mut PyObject) {
    drop(Box::from_raw(
        PyCapsule_GetPointer(capsule, c"pynapil.finalizer".as_ptr()).cast::<Finalizer>(),
    ));
}

unsafe extern "C" fn finalizer_call(_: *mut PyObject, capsule: *mut PyObject) -> *mut PyObject {
    let finalizer =
        PyCapsule_GetPointer(capsule, c"pynapil.finalizer".as_ptr()).cast::<Finalizer>();
    if finalizer.is_null() {
        return null_mut();
    }
    if (*finalizer).active {
        (*finalizer).active = false;
        let env = (*finalizer).env as napi_env;
        let address = finalizer as usize;
        if owner(env) {
            (*state(env)).finalizers.remove(&address);
        } else {
            let environment = env as usize;
            enqueue(env, move || {
                (*state(environment as napi_env))
                    .finalizers
                    .remove(&address);
            });
        }
        run_finalizer(
            (*finalizer).env as napi_env,
            (*finalizer).callback,
            (*finalizer).data as _,
            (*finalizer).hint as _,
        );
    }
    Py_NewRef(Py_None())
}

pub unsafe fn attach_finalizer(
    env: napi_env,
    object: *mut PyObject,
    data: *mut c_void,
    callback: napi_finalize,
    hint: *mut c_void,
    token: Option<&mut Ref>,
) -> napi_status {
    if callback.is_none() {
        return status(env, napi_ok);
    }
    let raw = Box::into_raw(Box::new(Finalizer {
        env: env as usize,
        data: data as usize,
        callback,
        hint: hint as usize,
        active: true,
    }));
    let capsule = Ref::new(PyCapsule_New(
        raw.cast(),
        c"pynapil.finalizer".as_ptr(),
        Some(destroy_finalizer),
    ));
    if capsule.is_null() {
        drop(Box::from_raw(raw));
        return failed(env);
    }
    let weakref = Ref::new(PyImport_ImportModule(c"weakref".as_ptr()));
    let native = Ref::new(PyImport_ImportModule(c"pynapil._native".as_ptr()));
    if weakref.is_null() || native.is_null() {
        return failed(env);
    }
    let registration = call(
        attr(weakref.get(), c"finalize").get(),
        &[
            object,
            attr(native.get(), c"_finalize").get(),
            capsule.get(),
        ],
    );
    if registration.is_null() {
        return failed(env);
    }
    if PyObject_SetAttrString(registration.get(), c"atexit".as_ptr(), Py_False()) < 0 {
        return failed(env);
    }
    (*state(env))
        .finalizers
        .insert(raw as usize, Ref::borrow(registration.get()));
    if let Some(token) = token {
        *token = registration;
    }
    status(env, napi_ok)
}

pub unsafe fn run_finalizer(
    env: napi_env,
    callback: napi_finalize,
    data: *mut c_void,
    hint: *mut c_void,
) {
    let Some(callback) = callback else {
        return;
    };
    if !owner(env) {
        if !closing(env) {
            let (e, d, h) = (env as usize, data as usize, hint as usize);
            enqueue(env, move || callback(e as _, d as _, h as _));
        }
        return;
    }
    let _frame = Frame::new(env);
    callback(env, data, hint);
    if raise_pending(env) {
        PyErr_WriteUnraisable(Py_None());
    }
}

/// Queues work for execution on the environment's owner thread.
pub fn enqueue(env: napi_env, run: impl FnOnce() + Send + 'static) {
    TASKS
        .lock()
        .unwrap()
        .push_back((env as usize, Box::new(run)));
    crate::uv::wake_env(env);
}

pub unsafe fn drain(env: napi_env, limit: usize) -> usize {
    let mut completed = 0;
    while completed < limit {
        let task = {
            let mut tasks = TASKS.lock().unwrap();
            let pos = tasks
                .iter()
                .position(|(e, _)| owner(*e as napi_env) && (env.is_null() || env as usize == *e));
            pos.and_then(|pos| tasks.remove(pos))
        };
        let Some((env, run)) = task else {
            break;
        };
        let env = env as napi_env;
        let _frame = Frame::new(env);
        run();
        completed += 1;
        if raise_pending(env) {
            break;
        }
    }
    completed
}

/// Temporarily releases the GIL while running a native operation.
///
/// # Safety
/// The caller must hold the GIL. The operation must not access Python objects without reacquiring it.
pub unsafe fn without_gil<R>(call: impl FnOnce() -> R) -> R {
    let thread = if PyGILState_Check() != 0 {
        PyEval_SaveThread()
    } else {
        null_mut()
    };
    let result = call();
    if !thread.is_null() {
        PyEval_RestoreThread(thread);
    }
    result
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_module_register(module: *mut napi_module) {
    if !module.is_null() {
        LEGACY.set((*module).nm_register_func);
    }
}

unsafe extern "C" fn load(_: *mut PyObject, filename: *mut PyObject) -> *mut PyObject {
    if SHUTTING_DOWN.load(Ordering::Acquire) {
        PyErr_SetString(PyExc_RuntimeError, c"Pynapil is shutting down".as_ptr());
        return null_mut();
    }
    let filename = PyUnicode_AsUTF8(filename);
    if filename.is_null() {
        return null_mut();
    }
    let path = CStr::from_ptr(filename);
    LEGACY.set(None);
    let library = match crate::loader::open(path) {
        Ok(value) => value,
        Err(error) => {
            let message =
                CString::new(error).unwrap_or_else(|_| CString::new("Cannot load addon").unwrap());
            PyErr_SetString(PyExc_ImportError, message.as_ptr());
            return null_mut();
        }
    };
    let registration = library
        .get::<unsafe extern "C" fn(napi_env, napi_value) -> napi_value>(
            b"napi_register_module_v1\0",
        )
        .ok()
        .map(|f| *f)
        .or_else(|| LEGACY.replace(None));
    let Some(registration) = registration else {
        PyErr_SetString(
            PyExc_ImportError,
            c"Addon does not export a Node-API initializer".as_ptr(),
        );
        return null_mut();
    };
    let version = library
        .get::<unsafe extern "C" fn() -> i32>(b"node_api_module_get_api_version_v1\0")
        .map(|f| f())
        .unwrap_or(1);
    if !(1..=10).contains(&version) {
        PyErr_SetString(PyExc_ImportError, c"Unsupported Node-API version".as_ptr());
        return null_mut();
    }
    let global = make(c"_global", &[]);
    if global.is_null() {
        return null_mut();
    }
    std::mem::forget(library);
    let env = Box::into_raw(Box::new(Env {
        filename: path.to_owned(),
        owner: thread::current().id(),
        closing: AtomicBool::new(false),
        state: std::cell::UnsafeCell::new(EnvState {
            scopes: vec![],
            handles: HashMap::new(),
            singletons: HashMap::new(),
            pending: Ref::default(),
            global,
            last_error: std::mem::zeroed(),
            api_version: version as u32,
            cleanup: vec![],
            async_cleanup: vec![],
            finalizers: HashMap::new(),
            references: HashSet::new(),
            deferred: HashSet::new(),
            async_contexts: HashSet::new(),
            callback_scopes: Vec::new(),
            instance_data: 0,
            instance_finalizer: None,
            instance_hint: 0,
            external_memory: 0,
            uv_loop: 0,
        }),
    }))
    .cast::<napi_env__>();
    ENVIRONMENTS.lock().unwrap().push(env as usize);
    let result = initialize_addon(env, registration);
    if result.is_null() {
        let error = Ref::new(PyErr_GetRaisedException());
        close_environment(env);
        PyErr_SetRaisedException(error.release());
    }
    result
}

unsafe fn initialize_addon(
    env: napi_env,
    registration: unsafe extern "C" fn(napi_env, napi_value) -> napi_value,
) -> *mut PyObject {
    let _frame = Frame::new(env);
    let exports = make(c"Object", &[]);
    if exports.is_null() {
        return null_mut();
    }
    let result = registration(env, hold(env, exports.get()));
    if raise_pending(env) {
        return null_mut();
    }
    let value = if result.is_null() {
        exports.get()
    } else {
        get(env, result)
    };
    if value.is_null() {
        PyErr_SetString(PyExc_ImportError, c"Invalid exports handle".as_ptr());
        return null_mut();
    }
    Py_NewRef(value)
}

unsafe extern "C" fn poll(_: *mut PyObject, arg: *mut PyObject) -> *mut PyObject {
    let limit = PyLong_AsSize_t(arg);
    if !PyErr_Occurred().is_null() {
        return null_mut();
    }
    let loaded = ENVIRONMENTS.lock().unwrap().clone();
    for address in loaded {
        let env = address as napi_env;
        if owner(env) && !closing(env) {
            let _frame = Frame::new(env);
            crate::uv::poll_uv(env);
            if raise_pending(env) {
                return null_mut();
            }
        }
    }
    let completed = drain(null_mut(), limit);
    if !PyErr_Occurred().is_null() {
        return null_mut();
    }
    PyLong_FromSize_t(completed)
}

/// Tears down native state while keeping the environment address and library mapping valid.
/// Escaped Python functions and external memory can outlive shutdown.
unsafe fn close_environment(env: napi_env) {
    if !owner(env) || (*env.cast::<Env>()).closing.swap(true, Ordering::AcqRel) {
        return;
    }
    let _frame = Frame::new(env);
    crate::napi::async_work::begin_shutdown(env);
    // Hooks must be able to signal workers before teardown waits for them.
    while let Some((callback, data)) = (*state(env)).cleanup.pop() {
        if let Some(callback) = callback {
            callback(data as _);
        }
    }
    crate::napi::async_work::shutdown(env);
    drain(env, usize::MAX);
    if !PyErr_Occurred().is_null() {
        PyErr_WriteUnraisable(Py_None());
    }
    let finalizers = std::mem::take(&mut (*state(env)).finalizers);
    for registration in finalizers.into_values() {
        if call(registration.get(), &[]).is_null() {
            PyErr_WriteUnraisable(registration.get());
        }
    }
    crate::napi::lifecycle::clear_references(env);
    crate::napi::async_work::clear_deferred(env);
    crate::napi::async_work::clear_work(env);
    crate::napi::async_work::clear_contexts(env);
    drain(env, usize::MAX);
    crate::uv::close_uv(env);
    if let Some(callback) = (*state(env)).instance_finalizer.take() {
        callback(
            env,
            (*state(env)).instance_data as _,
            (*state(env)).instance_hint as _,
        );
    }
    if raise_pending(env) {
        PyErr_WriteUnraisable(Py_None());
    }
    (*state(env)).global = Ref::default();
}

unsafe extern "C" fn shutdown(_: *mut PyObject, _: *mut PyObject) -> *mut PyObject {
    SHUTTING_DOWN.store(true, Ordering::Release);
    let loaded = ENVIRONMENTS.lock().unwrap().clone();
    for address in loaded.into_iter().rev() {
        close_environment(address as napi_env);
    }
    Py_NewRef(Py_None())
}

macro_rules! method_def {
    ($name:literal, $func:ident, $flags:expr) => {
        PyMethodDef {
            ml_name: concat!($name, "\0").as_ptr().cast(),
            ml_meth: PyMethodDefPointer { PyCFunction: $func },
            ml_flags: $flags,
            ml_doc: null(),
        }
    };
}

static mut METHODS: [PyMethodDef; 9] = [
    method_def!("load", load, METH_O),
    method_def!("find_binding", find_binding, METH_VARARGS),
    method_def!("resolve_package", resolve_package, METH_VARARGS),
    method_def!("buffer", buffer, METH_O),
    method_def!("invoke", invoke, METH_VARARGS),
    method_def!("poll", poll, METH_O),
    method_def!("shutdown", shutdown, METH_NOARGS),
    method_def!("_finalize", finalizer_call, METH_O),
    unsafe { std::mem::zeroed() },
];
use crate::napi::memory::python_buffer as buffer;
use crate::resolver::{find_binding, resolve_package};
static mut MODULE: PyModuleDef = PyModuleDef {
    m_base: PyModuleDef_HEAD_INIT,
    m_name: c"_native".as_ptr(),
    m_doc: null(),
    m_size: -1,
    m_methods: &raw mut METHODS as *mut PyMethodDef,
    m_slots: null_mut(),
    m_traverse: None,
    m_clear: None,
    m_free: None,
};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn PyInit__native() -> *mut PyObject {
    if PyInterpreterState_Get() != PyInterpreterState_Main() {
        PyErr_SetString(
            PyExc_ImportError,
            c"Pynapil requires the main CPython interpreter".as_ptr(),
        );
        return null_mut();
    }
    let module = PyModule_Create(&raw mut MODULE);
    if module.is_null() {
        return null_mut();
    }
    if !crate::napi::memory::initialize(module) {
        Py_DECREF(module);
        return null_mut();
    }
    module
}
