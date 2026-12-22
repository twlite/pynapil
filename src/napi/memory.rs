use crate::{abi::*, runtime::*};
use pyo3_ffi::*;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Stores native memory exposed through the Python buffer protocol.
#[repr(C)]
struct Backing {
    head: PyObject,
    env: napi_env,
    data: *mut c_void,
    size: usize,
    owned: bool,
    finalizer: napi_finalize,
    hint: *mut c_void,
}
static BACKING: AtomicUsize = AtomicUsize::new(0);
const ARRAYBUFFER: i32 = -1;
const DATAVIEW: i32 = -2;
const BUFFER: i32 = -3;

unsafe extern "C" fn dealloc(object: *mut PyObject) {
    let backing = object.cast::<Backing>();
    if (*backing).owned {
        libc::free((*backing).data);
    } else {
        run_finalizer(
            (*backing).env,
            (*backing).finalizer,
            (*backing).data,
            (*backing).hint,
        );
    }
    let ty = Py_TYPE(object);
    let free: unsafe extern "C" fn(*mut c_void) =
        std::mem::transmute(PyType_GetSlot(ty, Py_tp_free));
    free(object.cast());
    Py_DECREF(ty.cast());
}

unsafe extern "C" fn get_buffer(object: *mut PyObject, view: *mut Py_buffer, flags: i32) -> i32 {
    let backing = object.cast::<Backing>();
    PyBuffer_FillInfo(
        view,
        object,
        (*backing).data,
        (*backing).size as isize,
        0,
        flags,
    )
}

pub unsafe fn initialize(module: *mut PyObject) -> bool {
    let mut slots = [
        PyType_Slot {
            slot: Py_tp_dealloc,
            pfunc: dealloc as *mut c_void,
        },
        PyType_Slot {
            slot: Py_bf_getbuffer,
            pfunc: get_buffer as *mut c_void,
        },
        PyType_Slot {
            slot: 0,
            pfunc: null_mut(),
        },
    ];
    let mut spec = PyType_Spec {
        name: c"pynapil._native.Backing".as_ptr(),
        basicsize: std::mem::size_of::<Backing>() as i32,
        itemsize: 0,
        flags: Py_TPFLAGS_DEFAULT as u32,
        slots: slots.as_mut_ptr(),
    };
    let ty = PyType_FromSpec(&mut spec);
    if ty.is_null() {
        return false;
    }
    BACKING.store(ty as usize, Ordering::Release);
    PyModule_AddObjectRef(module, c"Backing".as_ptr(), ty) == 0
}

unsafe fn backing(
    env: napi_env,
    size: usize,
    address: *mut c_void,
    owned: bool,
    finalizer: napi_finalize,
    hint: *mut c_void,
) -> Ref {
    if size > isize::MAX as usize {
        PyErr_SetString(PyExc_OverflowError, c"Buffer is too large".as_ptr());
        return Ref::default();
    }
    let memory = PyType_GenericAlloc(BACKING.load(Ordering::Acquire) as *mut PyTypeObject, 0)
        .cast::<Backing>();
    if memory.is_null() {
        return Ref::default();
    }
    (*memory).env = env;
    (*memory).size = size;
    (*memory).owned = owned;
    (*memory).finalizer = finalizer;
    (*memory).hint = hint;
    (*memory).data = if owned {
        libc::calloc(size.max(1), 1)
    } else {
        address
    };
    if owned && (*memory).data.is_null() {
        Py_DECREF(memory.cast());
        PyErr_NoMemory();
        return Ref::default();
    }
    Ref::new(memory.cast())
}

unsafe fn binary(
    memory: *mut PyObject,
    kind: i32,
    length: usize,
    offset: usize,
    parent: *mut PyObject,
) -> Ref {
    make(
        c"_Binary",
        &[
            memory,
            Ref::new(PyLong_FromLongLong(kind.into())).get(),
            Ref::new(PyLong_FromSize_t(length)).get(),
            Ref::new(PyLong_FromSize_t(offset)).get(),
            parent,
        ],
    )
}

/// Describes the backing memory and view metadata of a binary value.
struct BinaryInfo {
    memory: Ref,
    arraybuffer: Ref,
    kind: i32,
    length: usize,
    offset: usize,
    detached: bool,
}

impl BinaryInfo {
    unsafe fn data(&self) -> *mut c_void {
        let address = (*self.memory.get().cast::<Backing>()).data;
        if self.detached || address.is_null() {
            null_mut()
        } else {
            address.cast::<u8>().add(self.offset).cast()
        }
    }
}

unsafe fn inspect(object: *mut PyObject) -> Option<BinaryInfo> {
    if !instance(object, c"_Binary") {
        return None;
    }
    let memory = attr(object, c"_backing");
    let arraybuffer = attr(object, c"_arraybuffer");
    let kind = attr(object, c"_kind");
    let length = attr(object, c"_length");
    let offset = attr(object, c"_offset");
    let detached = attr(object, c"_detached");
    if [&memory, &arraybuffer, &kind, &length, &offset, &detached]
        .iter()
        .any(|r| r.is_null())
    {
        return None;
    }
    if Py_TYPE(memory.get()) as usize != BACKING.load(Ordering::Acquire) {
        return None;
    }
    let kind = PyLong_AsLong(kind.get()) as i32;
    let mut length = PyLong_AsSize_t(length.get());
    let mut offset = PyLong_AsSize_t(offset.get());
    let mut detached = detached.get() == Py_True();
    if arraybuffer.get() != Py_None() {
        let parent_detached = attr(arraybuffer.get(), c"_detached");
        if parent_detached.is_null() {
            return None;
        }
        detached |= parent_detached.get() == Py_True();
    }
    if detached {
        length = 0;
        offset = 0;
    }
    if !PyErr_Occurred().is_null() {
        return None;
    }
    let size = (*memory.get().cast::<Backing>()).size;
    if offset > size || length > (size - offset) / width(kind) {
        return None;
    }
    Some(BinaryInfo {
        memory,
        arraybuffer,
        kind,
        length,
        offset,
        detached,
    })
}

unsafe fn make_binary(
    env: napi_env,
    size: usize,
    address: *mut c_void,
    owned: bool,
    finalize: napi_finalize,
    hint: *mut c_void,
    kind: i32,
    data: *mut *mut c_void,
    result: *mut napi_value,
) -> napi_status {
    enter!(env);
    require!(
        env,
        !result.is_null() && (owned || !address.is_null() || size == 0)
    );
    let storage = backing(env, size, address, owned, finalize, hint);
    if storage.is_null() {
        return failed(env);
    }
    let object = if kind == BUFFER {
        let parent = binary(storage.get(), ARRAYBUFFER, size, 0, Py_None());
        if parent.is_null() {
            return failed(env);
        }
        binary(storage.get(), kind, size, 0, parent.get())
    } else {
        binary(storage.get(), kind, size, 0, Py_None())
    };
    if object.is_null() {
        return failed(env);
    }
    if !data.is_null() {
        *data = (*storage.get().cast::<Backing>()).data;
    }
    save(env, result, object)
}

pub unsafe extern "C" fn python_buffer(_: *mut PyObject, arg: *mut PyObject) -> *mut PyObject {
    let mut input: Py_buffer = std::mem::zeroed();
    if PyObject_GetBuffer(arg, &mut input, PyBUF_CONTIG_RO) < 0 {
        return null_mut();
    }
    let size = input.len as usize;
    let storage = backing(null_mut(), size, null_mut(), true, None, null_mut());
    if !storage.is_null() && size != 0 {
        std::ptr::copy_nonoverlapping(
            input.buf.cast::<u8>(),
            (*storage.get().cast::<Backing>()).data.cast(),
            size,
        );
    }
    PyBuffer_Release(&mut input);
    if storage.is_null() {
        return null_mut();
    }
    let parent = binary(storage.get(), ARRAYBUFFER, size, 0, Py_None());
    if parent.is_null() {
        return null_mut();
    }
    binary(storage.get(), BUFFER, size, 0, parent.get()).release()
}

fn width(kind: i32) -> usize {
    [1, 1, 1, 2, 2, 4, 4, 4, 8, 8, 8, 2]
        .get(kind as usize)
        .copied()
        .unwrap_or(1)
}

unsafe fn create_view(
    env: napi_env,
    kind: i32,
    arraybuffer: napi_value,
    offset: usize,
    length: usize,
    result: *mut napi_value,
) -> napi_status {
    value!(env, arraybuffer, parent);
    require!(env, !result.is_null());
    let Some(info) = inspect(parent).filter(|i| i.kind == ARRAYBUFFER) else {
        return status(env, napi_arraybuffer_expected);
    };
    let item = width(kind);
    if info.detached
        || offset % item != 0
        || offset > info.length
        || length > (info.length - offset) / item
    {
        super::values::napi_throw_range_error(
            env,
            null(),
            c"View exceeds the ArrayBuffer bounds".as_ptr(),
        );
        return status(env, napi_pending_exception);
    }
    save(
        env,
        result,
        binary(info.memory.get(), kind, length, offset, parent),
    )
}
macro_rules! is_kind {
    ($name:ident, $kind:expr) => {
        export!(
            fn $name(env: napi_env, value: napi_value, result: *mut bool) -> napi_status {
                value!(env, value, object);
                require!(env, !result.is_null());
                *result = inspect(object).is_some_and(|info| {
                    if $kind >= 0 {
                        info.kind >= 0 || info.kind == BUFFER
                    } else {
                        info.kind == $kind
                    }
                });
                if !PyErr_Occurred().is_null() {
                    return failed(env);
                }
                status(env, napi_ok)
            }
        );
    };
}
is_kind!(napi_is_arraybuffer, ARRAYBUFFER);
is_kind!(napi_is_buffer, BUFFER);
is_kind!(napi_is_typedarray, 0);
is_kind!(napi_is_dataview, DATAVIEW);
export!(
    fn napi_create_arraybuffer(
        env: napi_env,
        length: usize,
        data: *mut *mut c_void,
        result: *mut napi_value,
    ) -> napi_status {
        make_binary(
            env,
            length,
            null_mut(),
            true,
            None,
            null_mut(),
            ARRAYBUFFER,
            data,
            result,
        )
    }
);

export!(
    fn napi_create_external_arraybuffer(
        env: napi_env,
        data: *mut c_void,
        length: usize,
        cb: napi_finalize,
        hint: *mut c_void,
        result: *mut napi_value,
    ) -> napi_status {
        make_binary(
            env,
            length,
            data,
            false,
            cb,
            hint,
            ARRAYBUFFER,
            null_mut(),
            result,
        )
    }
);

export!(
    fn napi_create_buffer(
        env: napi_env,
        length: usize,
        data: *mut *mut c_void,
        result: *mut napi_value,
    ) -> napi_status {
        make_binary(
            env,
            length,
            null_mut(),
            true,
            None,
            null_mut(),
            BUFFER,
            data,
            result,
        )
    }
);

export!(
    fn napi_create_buffer_copy(
        env: napi_env,
        length: usize,
        data: *const c_void,
        copy: *mut *mut c_void,
        result: *mut napi_value,
    ) -> napi_status {
        require!(env, !data.is_null() || length == 0);
        let mut address = null_mut();
        let ret = napi_create_buffer(env, length, &mut address, result);
        if ret != napi_ok {
            return ret;
        }
        if length != 0 {
            std::ptr::copy_nonoverlapping(data.cast::<u8>(), address.cast(), length);
        }
        if !copy.is_null() {
            *copy = address;
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_create_external_buffer(
        env: napi_env,
        length: usize,
        data: *mut c_void,
        cb: napi_finalize,
        hint: *mut c_void,
        result: *mut napi_value,
    ) -> napi_status {
        make_binary(
            env,
            length,
            data,
            false,
            cb,
            hint,
            BUFFER,
            null_mut(),
            result,
        )
    }
);

export!(
    fn node_api_create_buffer_from_arraybuffer(
        env: napi_env,
        arraybuffer: napi_value,
        offset: usize,
        length: usize,
        result: *mut napi_value,
    ) -> napi_status {
        create_view(env, BUFFER, arraybuffer, offset, length, result)
    }
);
macro_rules! info {
    ($name:ident, $kind:expr, $error:expr) => {
        export!(
            fn $name(
                env: napi_env,
                value: napi_value,
                data: *mut *mut c_void,
                length: *mut usize,
            ) -> napi_status {
                value!(env, value, object);
                let Some(info) = inspect(object).filter(|i| i.kind == $kind) else {
                    return status(env, $error);
                };
                if !data.is_null() {
                    *data = info.data();
                }
                if !length.is_null() {
                    *length = info.length;
                }
                status(env, napi_ok)
            }
        );
    };
}
info!(napi_get_buffer_info, BUFFER, napi_invalid_arg);
info!(
    napi_get_arraybuffer_info,
    ARRAYBUFFER, napi_arraybuffer_expected
);

export!(
    fn napi_create_typedarray(
        env: napi_env,
        typ: napi_typedarray_type,
        length: usize,
        arraybuffer: napi_value,
        offset: usize,
        result: *mut napi_value,
    ) -> napi_status {
        require!(env, typ <= napi_float16_array);
        create_view(env, typ as i32, arraybuffer, offset, length, result)
    }
);

export!(
    fn napi_get_typedarray_info(
        env: napi_env,
        value: napi_value,
        typ: *mut napi_typedarray_type,
        length: *mut usize,
        data: *mut *mut c_void,
        arraybuffer: *mut napi_value,
        offset: *mut usize,
    ) -> napi_status {
        value!(env, value, object);
        let Some(info) = inspect(object).filter(|i| i.kind >= 0 || i.kind == BUFFER) else {
            return status(env, napi_invalid_arg);
        };
        if !typ.is_null() {
            *typ = if info.kind == BUFFER {
                napi_uint8_array
            } else {
                info.kind as _
            };
        }
        if !length.is_null() {
            *length = info.length;
        }
        if !data.is_null() {
            *data = info.data();
        }
        if !arraybuffer.is_null() {
            *arraybuffer = hold(env, info.arraybuffer.get());
        }
        if !offset.is_null() {
            *offset = info.offset;
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_create_dataview(
        env: napi_env,
        length: usize,
        arraybuffer: napi_value,
        offset: usize,
        result: *mut napi_value,
    ) -> napi_status {
        create_view(env, DATAVIEW, arraybuffer, offset, length, result)
    }
);

export!(
    fn napi_get_dataview_info(
        env: napi_env,
        value: napi_value,
        length: *mut usize,
        data: *mut *mut c_void,
        arraybuffer: *mut napi_value,
        offset: *mut usize,
    ) -> napi_status {
        value!(env, value, object);
        let Some(info) = inspect(object).filter(|i| i.kind == DATAVIEW) else {
            return status(env, napi_invalid_arg);
        };
        if !length.is_null() {
            *length = info.length;
        }
        if !data.is_null() {
            *data = info.data();
        }
        if !arraybuffer.is_null() {
            *arraybuffer = hold(env, info.arraybuffer.get());
        }
        if !offset.is_null() {
            *offset = info.offset;
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_detach_arraybuffer(env: napi_env, value: napi_value) -> napi_status {
        value!(env, value, object);
        if !inspect(object).is_some_and(|i| i.kind == ARRAYBUFFER) {
            return status(env, napi_arraybuffer_expected);
        }
        if PyObject_SetAttrString(object, c"_detached".as_ptr(), Py_True()) < 0 {
            return failed(env);
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_is_detached_arraybuffer(
        env: napi_env,
        value: napi_value,
        result: *mut bool,
    ) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        *result = inspect(object).is_some_and(|i| i.kind == ARRAYBUFFER && i.detached);
        status(env, napi_ok)
    }
);
