use crate::{abi::*, runtime::*};
use pyo3_ffi::*;
use std::ffi::c_void;
use std::ptr::null_mut;

unsafe fn open_scope(env: napi_env, result: *mut *mut Scope, escapable: bool) -> napi_status {
    enter!(env);
    require!(env, !result.is_null());
    let mut scope = Box::new(Scope::new(false, escapable));
    *result = &mut *scope;
    (*state(env)).scopes.push(scope);
    status(env, napi_ok)
}

unsafe fn close(env: napi_env, scope: *mut Scope, escapable: bool) -> napi_status {
    enter!(env);
    require!(env, !scope.is_null());
    let current = &mut **(*state(env)).scopes.last_mut().unwrap() as *mut Scope;
    if current != scope || (*current).implicit || (*current).escapable != escapable {
        return status(env, napi_handle_scope_mismatch);
    }
    close_scope(env);
    status(env, napi_ok)
}

export!(
    fn napi_open_handle_scope(env: napi_env, result: *mut napi_handle_scope) -> napi_status {
        open_scope(env, result.cast(), false)
    }
);

export!(
    fn napi_close_handle_scope(env: napi_env, scope: napi_handle_scope) -> napi_status {
        close(env, scope.cast(), false)
    }
);

export!(
    fn napi_open_escapable_handle_scope(
        env: napi_env,
        result: *mut napi_escapable_handle_scope,
    ) -> napi_status {
        open_scope(env, result.cast(), true)
    }
);

export!(
    fn napi_close_escapable_handle_scope(
        env: napi_env,
        scope: napi_escapable_handle_scope,
    ) -> napi_status {
        close(env, scope.cast(), true)
    }
);

export!(
    fn napi_escape_handle(
        env: napi_env,
        scope: napi_escapable_handle_scope,
        value: napi_value,
        result: *mut napi_value,
    ) -> napi_status {
        value!(env, value, object);
        require!(
            env,
            !scope.is_null() && !result.is_null() && (*state(env)).scopes.len() >= 2
        );
        let scopes = &mut (*state(env)).scopes;
        let index = scopes.len() - 1;
        let current = &mut *scopes[index] as *mut Scope;
        if current != scope.cast() || !(*current).escapable {
            return status(env, napi_handle_scope_mismatch);
        }
        if (*current).escaped {
            return status(env, napi_escape_called_twice);
        }
        let parent = &mut *scopes[index - 1] as *mut Scope;
        (*current).escaped = true;
        *result = hold_in(env, parent, object);
        status(env, napi_ok)
    }
);

/// Tracks strong and weak Python references for a Node-API reference.
struct Reference {
    strong: Ref,
    weak: Ref,
    count: u32,
}

/// Releases persistent references still owned by a closing environment.
///
/// # Safety
/// The environment must be live, on its owner thread, with the GIL held.
pub unsafe fn clear_references(env: napi_env) {
    let references = std::mem::take(&mut (*state(env)).references);
    for address in references {
        drop(Box::from_raw(address as *mut Reference));
    }
}

unsafe fn reference_value(reference: *const Reference) -> Ref {
    if !(*reference).strong.is_null() {
        return Ref::borrow((*reference).strong.get());
    }
    if (*reference).weak.is_null() {
        return Ref::default();
    }
    let mut object = null_mut();
    pyo3_ffi::compat::PyWeakref_GetRef((*reference).weak.get(), &mut object);
    Ref::new(object)
}

export!(
    fn napi_create_reference(
        env: napi_env,
        value: napi_value,
        count: u32,
        result: *mut napi_ref,
    ) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        let weak = Ref::new(PyWeakref_NewRef(object, null_mut()));
        if weak.is_null() {
            PyErr_Clear();
            if (*state(env)).api_version < 10 {
                return status(env, napi_invalid_arg);
            }
        }
        let strong = if count != 0 {
            Ref::borrow(object)
        } else {
            Ref::default()
        };
        let reference = Box::into_raw(Box::new(Reference {
            strong,
            weak,
            count,
        }));
        (*state(env)).references.insert(reference as usize);
        *result = reference.cast();
        status(env, napi_ok)
    }
);

export!(
    fn napi_delete_reference(env: napi_env, reference: napi_ref) -> napi_status {
        let reference = reference.cast::<Reference>();
        require!(
            env,
            owner(env) && (*state(env)).references.contains(&(reference as usize))
        );
        (*state(env)).references.remove(&(reference as usize));
        drop(Box::from_raw(reference));
        status(env, napi_ok)
    }
);

export!(
    fn napi_reference_ref(env: napi_env, reference: napi_ref, result: *mut u32) -> napi_status {
        enter!(env);
        let reference = reference.cast::<Reference>();
        require!(
            env,
            (*state(env)).references.contains(&(reference as usize))
                && (*reference).count != u32::MAX
        );
        if (*reference).count == 0 {
            let value = reference_value(reference);
            if value.is_null() {
                return status(env, napi_generic_failure);
            }
            (*reference).strong = value;
        }
        (*reference).count += 1;
        if !result.is_null() {
            *result = (*reference).count;
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_reference_unref(env: napi_env, reference: napi_ref, result: *mut u32) -> napi_status {
        enter!(env);
        let reference = reference.cast::<Reference>();
        require!(
            env,
            (*state(env)).references.contains(&(reference as usize)) && (*reference).count > 0
        );
        (*reference).count -= 1;
        let count = (*reference).count;
        let released = if count == 0 {
            std::mem::take(&mut (*reference).strong)
        } else {
            Ref::default()
        };
        if !result.is_null() {
            *result = count;
        }
        // Releasing the last strong reference can run a finalizer that deletes this napi_ref.
        drop(released);
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_reference_value(
        env: napi_env,
        reference: napi_ref,
        result: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        let reference = reference.cast::<Reference>();
        require!(
            env,
            (*state(env)).references.contains(&(reference as usize)) && !result.is_null()
        );
        let value = reference_value(reference);
        *result = hold(env, value.get());
        status(env, napi_ok)
    }
);

struct Wrapped {
    env: napi_env,
    data: *mut c_void,
    finalizer: Ref,
}

unsafe extern "C" fn destroy_wrap(capsule: *mut PyObject) {
    drop(Box::from_raw(
        PyCapsule_GetPointer(capsule, c"pynapil.wrap".as_ptr()).cast::<Wrapped>(),
    ));
}

unsafe fn unwrap(object: *mut PyObject) -> (Ref, *mut Wrapped) {
    let capsule = attr(object, c"_napi_wrap");
    if capsule.is_null() {
        PyErr_Clear();
        return (capsule, null_mut());
    }
    let wrapped = PyCapsule_GetPointer(capsule.get(), c"pynapil.wrap".as_ptr()).cast::<Wrapped>();
    (capsule, wrapped)
}

export!(
    fn napi_wrap(
        env: napi_env,
        object: napi_value,
        data: *mut c_void,
        callback: napi_finalize,
        hint: *mut c_void,
        result: *mut napi_ref,
    ) -> napi_status {
        value!(env, object, receiver);
        if !instance(receiver, c"Object") {
            return status(env, napi_object_expected);
        }
        if !unwrap(receiver).1.is_null() {
            return status(env, napi_invalid_arg);
        }
        let mut wrapped = Box::new(Wrapped {
            env,
            data,
            finalizer: Ref::default(),
        });
        let ret = attach_finalizer(
            env,
            receiver,
            data,
            callback,
            hint,
            Some(&mut wrapped.finalizer),
        );
        if ret != napi_ok {
            return ret;
        }
        let raw = Box::into_raw(wrapped);
        let capsule = Ref::new(PyCapsule_New(
            raw.cast(),
            c"pynapil.wrap".as_ptr(),
            Some(destroy_wrap),
        ));
        if capsule.is_null() {
            drop(Box::from_raw(raw));
            return failed(env);
        }
        if PyObject_SetAttrString(receiver, c"_napi_wrap".as_ptr(), capsule.get()) < 0 {
            return failed(env);
        }
        if result.is_null() {
            status(env, napi_ok)
        } else {
            napi_create_reference(env, object, 0, result)
        }
    }
);

export!(
    fn napi_unwrap(env: napi_env, object: napi_value, result: *mut *mut c_void) -> napi_status {
        value!(env, object, receiver);
        require!(env, !result.is_null());
        let (_capsule, wrapped) = unwrap(receiver);
        require!(env, !wrapped.is_null() && (*wrapped).env == env);
        *result = (*wrapped).data;
        status(env, napi_ok)
    }
);

export!(
    fn napi_remove_wrap(
        env: napi_env,
        object: napi_value,
        result: *mut *mut c_void,
    ) -> napi_status {
        value!(env, object, receiver);
        require!(env, !result.is_null());
        let (_capsule, wrapped) = unwrap(receiver);
        require!(env, !wrapped.is_null() && (*wrapped).env == env);
        if !(*wrapped).finalizer.is_null()
            && method((*wrapped).finalizer.get(), c"detach", &[]).is_null()
        {
            return failed(env);
        }
        (*state(env))
            .finalizers
            .retain(|_, registration| registration.get() != (*wrapped).finalizer.get());
        *result = (*wrapped).data;
        if PyObject_DelAttrString(receiver, c"_napi_wrap".as_ptr()) < 0 {
            return failed(env);
        }
        status(env, napi_ok)
    }
);

unsafe extern "C" fn destroy_external(capsule: *mut PyObject) {
    drop(Box::from_raw(
        PyCapsule_GetPointer(capsule, c"pynapil.external".as_ptr()).cast::<usize>(),
    ));
}

export!(
    fn napi_create_external(
        env: napi_env,
        data: *mut c_void,
        callback: napi_finalize,
        hint: *mut c_void,
        result: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        require!(env, !result.is_null());
        let raw = Box::into_raw(Box::new(data as usize));
        let capsule = Ref::new(PyCapsule_New(
            raw.cast(),
            c"pynapil.external".as_ptr(),
            Some(destroy_external),
        ));
        if capsule.is_null() {
            drop(Box::from_raw(raw));
            return failed(env);
        }
        let object = make(c"_External", &[capsule.get()]);
        if object.is_null() {
            return failed(env);
        }
        let ret = attach_finalizer(env, object.get(), data, callback, hint, None);
        if ret != napi_ok {
            return ret;
        }
        save(env, result, object)
    }
);

export!(
    fn napi_get_value_external(
        env: napi_env,
        value: napi_value,
        result: *mut *mut c_void,
    ) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null() && instance(object, c"_External"));
        let capsule = attr(object, c"_capsule");
        if capsule.is_null() {
            return failed(env);
        }
        let raw = PyCapsule_GetPointer(capsule.get(), c"pynapil.external".as_ptr()).cast::<usize>();
        if raw.is_null() {
            return failed(env);
        }
        *result = *raw as _;
        status(env, napi_ok)
    }
);

export!(
    fn napi_add_finalizer(
        env: napi_env,
        object: napi_value,
        data: *mut c_void,
        callback: napi_finalize,
        hint: *mut c_void,
        result: *mut napi_ref,
    ) -> napi_status {
        value!(env, object, receiver);
        require!(env, callback.is_some());
        let ret = attach_finalizer(env, receiver, data, callback, hint, None);
        if ret != napi_ok {
            return ret;
        }
        if result.is_null() {
            status(env, napi_ok)
        } else {
            napi_create_reference(env, object, 0, result)
        }
    }
);

unsafe extern "C" fn destroy_tag(capsule: *mut PyObject) {
    drop(Box::from_raw(
        PyCapsule_GetPointer(capsule, c"pynapil.tag".as_ptr()).cast::<napi_type_tag>(),
    ));
}

export!(
    fn napi_type_tag_object(
        env: napi_env,
        value: napi_value,
        tag: *const napi_type_tag,
    ) -> napi_status {
        value!(env, value, object);
        require!(env, !tag.is_null() && object_like(object));
        if PyObject_HasAttrString(object, c"_napi_type_tag".as_ptr()) != 0 {
            return status(env, napi_invalid_arg);
        }
        let raw = Box::into_raw(Box::new(*tag));
        let capsule = Ref::new(PyCapsule_New(
            raw.cast(),
            c"pynapil.tag".as_ptr(),
            Some(destroy_tag),
        ));
        if capsule.is_null() {
            drop(Box::from_raw(raw));
            return failed(env);
        }
        if PyObject_SetAttrString(object, c"_napi_type_tag".as_ptr(), capsule.get()) < 0 {
            return failed(env);
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_check_object_type_tag(
        env: napi_env,
        value: napi_value,
        tag: *const napi_type_tag,
        result: *mut bool,
    ) -> napi_status {
        value!(env, value, object);
        require!(env, !tag.is_null() && !result.is_null());
        let capsule = attr(object, c"_napi_type_tag");
        if capsule.is_null() {
            PyErr_Clear();
            *result = false;
        } else {
            let stored = PyCapsule_GetPointer(capsule.get(), c"pynapil.tag".as_ptr())
                .cast::<napi_type_tag>();
            if stored.is_null() {
                return failed(env);
            }
            *result = (*stored).lower == (*tag).lower && (*stored).upper == (*tag).upper;
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_set_instance_data(
        env: napi_env,
        data: *mut c_void,
        callback: napi_finalize,
        hint: *mut c_void,
    ) -> napi_status {
        require!(env, owner(env));
        let state = &mut *state(env);
        state.instance_data = data as usize;
        state.instance_finalizer = callback;
        state.instance_hint = hint as usize;
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_instance_data(env: napi_env, result: *mut *mut c_void) -> napi_status {
        require!(env, owner(env) && !result.is_null());
        *result = (*state(env)).instance_data as _;
        status(env, napi_ok)
    }
);

export!(
    fn napi_add_env_cleanup_hook(
        env: napi_env,
        callback: napi_cleanup_hook,
        data: *mut c_void,
    ) -> napi_status {
        require!(env, owner(env) && callback.is_some());
        let hooks = &mut (*state(env)).cleanup;
        require!(
            env,
            !hooks.iter().any(
                |(cb, ptr)| cb.map(|f| f as usize) == callback.map(|f| f as usize)
                    && *ptr == data as usize
            )
        );
        hooks.push((callback, data as usize));
        status(env, napi_ok)
    }
);

export!(
    fn napi_remove_env_cleanup_hook(
        env: napi_env,
        callback: napi_cleanup_hook,
        data: *mut c_void,
    ) -> napi_status {
        require!(env, owner(env) && callback.is_some());
        let hooks = &mut (*state(env)).cleanup;
        let Some(index) = hooks.iter().position(|(cb, ptr)| {
            cb.map(|f| f as usize) == callback.map(|f| f as usize) && *ptr == data as usize
        }) else {
            return status(env, napi_invalid_arg);
        };
        hooks.remove(index);
        status(env, napi_ok)
    }
);
