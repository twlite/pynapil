use crate::{abi::*, runtime::*};
use pyo3_ffi::*;
use std::ffi::{c_char, c_void};

unsafe fn property_get(
    env: napi_env,
    object: napi_value,
    key: *mut PyObject,
    result: *mut napi_value,
) -> napi_status {
    value!(env, object, receiver);
    require!(env, !key.is_null() && !result.is_null());
    if !object_like(receiver) {
        return status(env, napi_object_expected);
    }
    save(env, result, make(c"_get_property", &[receiver, key]))
}

unsafe fn property_set(
    env: napi_env,
    object: napi_value,
    key: *mut PyObject,
    value: napi_value,
) -> napi_status {
    value!(env, object, receiver);
    value!(env, value, item);
    require!(env, !key.is_null());
    if !object_like(receiver) {
        return status(env, napi_object_expected);
    }
    let answer = make(c"_set_property", &[receiver, key, item]);
    if answer.is_null() {
        failed(env)
    } else {
        status(env, napi_ok)
    }
}

unsafe fn property_has(
    env: napi_env,
    object: napi_value,
    key: *mut PyObject,
    own: bool,
    result: *mut bool,
) -> napi_status {
    value!(env, object, receiver);
    require!(env, !key.is_null() && !result.is_null());
    if !object_like(receiver) {
        return status(env, napi_object_expected);
    }
    let answer = make(
        c"_has_property",
        &[receiver, key, if own { Py_True() } else { Py_False() }],
    );
    if answer.is_null() {
        return failed(env);
    }
    *result = answer.get() == Py_True();
    status(env, napi_ok)
}

unsafe fn property_delete(
    env: napi_env,
    object: napi_value,
    key: *mut PyObject,
    result: *mut bool,
) -> napi_status {
    value!(env, object, receiver);
    require!(env, !key.is_null());
    if !object_like(receiver) {
        return status(env, napi_object_expected);
    }
    let answer = make(c"_delete_property", &[receiver, key]);
    if answer.is_null() {
        return failed(env);
    }
    if !result.is_null() {
        *result = answer.get() == Py_True();
    }
    status(env, napi_ok)
}

export!(
    fn napi_get_property(
        env: napi_env,
        object: napi_value,
        key: napi_value,
        result: *mut napi_value,
    ) -> napi_status {
        value!(env, key, name);
        property_get(env, object, name, result)
    }
);

export!(
    fn napi_set_property(
        env: napi_env,
        object: napi_value,
        key: napi_value,
        value: napi_value,
    ) -> napi_status {
        value!(env, key, name);
        property_set(env, object, name, value)
    }
);

export!(
    fn napi_has_property(
        env: napi_env,
        object: napi_value,
        key: napi_value,
        result: *mut bool,
    ) -> napi_status {
        value!(env, key, name);
        property_has(env, object, name, false, result)
    }
);

export!(
    fn napi_has_own_property(
        env: napi_env,
        object: napi_value,
        key: napi_value,
        result: *mut bool,
    ) -> napi_status {
        value!(env, key, name);
        if PyUnicode_Check(name) == 0 && !instance(name, c"Symbol") {
            return status(env, napi_name_expected);
        }
        property_has(env, object, name, true, result)
    }
);

export!(
    fn napi_delete_property(
        env: napi_env,
        object: napi_value,
        key: napi_value,
        result: *mut bool,
    ) -> napi_status {
        value!(env, key, name);
        property_delete(env, object, name, result)
    }
);
macro_rules! named {
    ($name:ident, $arg:ty, $call:ident $(, $extra:expr)?) => {
        export!(fn $name(env: napi_env, object: napi_value, name: *const c_char, result: $arg) -> napi_status {
            enter!(env); require!(env, !name.is_null());
            let key = Ref::new(PyUnicode_FromString(name));
            if key.is_null() { return failed(env); }
            $call(env, object, key.get(), $($extra,)? result)
        });
    }
}
named!(napi_get_named_property, *mut napi_value, property_get);
named!(napi_set_named_property, napi_value, property_set);
named!(napi_has_named_property, *mut bool, property_has, false);
macro_rules! indexed {
    ($name:ident, $arg:ty, $call:ident $(, $extra:expr)?) => {
        export!(fn $name(env: napi_env, object: napi_value, index: u32, result: $arg) -> napi_status {
            enter!(env);
            let key = Ref::new(PyLong_FromUnsignedLongLong(index.into()));
            if key.is_null() { return failed(env); }
            $call(env, object, key.get(), $($extra,)? result)
        });
    }
}
indexed!(napi_get_element, *mut napi_value, property_get);
indexed!(napi_set_element, napi_value, property_set);
indexed!(napi_has_element, *mut bool, property_has, false);
indexed!(napi_delete_element, *mut bool, property_delete);
export!(
    fn napi_get_prototype(
        env: napi_env,
        object: napi_value,
        result: *mut napi_value,
    ) -> napi_status {
        value!(env, object, receiver);
        require!(env, !result.is_null());
        if !object_like(receiver) {
            return status(env, napi_object_expected);
        }
        if !instance(receiver, c"Object") {
            return borrowed(env, result, Py_None());
        }
        save(env, result, attr(receiver, c"_prototype"))
    }
);

export!(
    fn napi_get_property_names(
        env: napi_env,
        object: napi_value,
        result: *mut napi_value,
    ) -> napi_status {
        napi_get_all_property_names(
            env,
            object,
            napi_key_include_prototypes,
            napi_key_enumerable | napi_key_skip_symbols,
            napi_key_numbers_to_strings,
            result,
        )
    }
);

export!(
    fn napi_get_all_property_names(
        env: napi_env,
        object: napi_value,
        mode: napi_key_collection_mode,
        filters: napi_key_filter,
        conversion: napi_key_conversion,
        result: *mut napi_value,
    ) -> napi_status {
        value!(env, object, receiver);
        require!(
            env,
            !result.is_null() && (mode == napi_key_include_prototypes || mode == napi_key_own_only)
        );
        if !instance(receiver, c"Object") {
            return status(env, napi_object_expected);
        }
        let mode = Ref::new(PyLong_FromLongLong(mode as i64));
        let filters = Ref::new(PyLong_FromLongLong(filters as i64));
        let conversion = Ref::new(PyLong_FromLongLong(conversion as i64));
        save(
            env,
            result,
            method(
                receiver,
                c"_keys",
                &[mode.get(), filters.get(), conversion.get()],
            ),
        )
    }
);

unsafe fn define(
    env: napi_env,
    object: *mut PyObject,
    property: &napi_property_descriptor,
) -> napi_status {
    let key = if property.utf8name.is_null() {
        Ref::borrow(get(env, property.name))
    } else {
        Ref::new(PyUnicode_FromString(property.utf8name))
    };
    require!(env, !key.is_null());
    if PyUnicode_Check(key.get()) == 0 && !instance(key.get(), c"Symbol") {
        return status(env, napi_name_expected);
    }
    let name = if property.utf8name.is_null() && PyUnicode_Check(key.get()) != 0 {
        PyUnicode_AsUTF8(key.get())
    } else {
        property.utf8name
    };
    let value = if property.method.is_some() {
        make_function(env, name, usize::MAX, property.method, property.data, false)
    } else {
        Ref::borrow(if property.value.is_null() {
            undefined()
        } else {
            get(env, property.value)
        })
    };
    let getter = if property.getter.is_some() {
        make_function(env, name, usize::MAX, property.getter, property.data, false)
    } else {
        Ref::borrow(Py_None())
    };
    let setter = if property.setter.is_some() {
        make_function(env, name, usize::MAX, property.setter, property.data, false)
    } else {
        Ref::borrow(Py_None())
    };
    let attrs = Ref::new(PyLong_FromLongLong((property.attributes & 7) as i64));
    if value.is_null() || getter.is_null() || setter.is_null() {
        return failed(env);
    }
    let answer = method(
        object,
        c"_define",
        &[
            key.get(),
            value.get(),
            getter.get(),
            setter.get(),
            attrs.get(),
        ],
    );
    if answer.is_null() {
        failed(env)
    } else {
        status(env, napi_ok)
    }
}

export!(
    fn napi_define_properties(
        env: napi_env,
        object: napi_value,
        count: usize,
        properties: *const napi_property_descriptor,
    ) -> napi_status {
        value!(env, object, receiver);
        require!(env, count == 0 || !properties.is_null());
        if !instance(receiver, c"Object") {
            return status(env, napi_object_expected);
        }
        for i in 0..count {
            let ret = define(env, receiver, &*properties.add(i));
            if ret != napi_ok {
                return ret;
            }
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_is_array(env: napi_env, value: napi_value, result: *mut bool) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        *result = instance(object, c"Array");
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_array_length(env: napi_env, value: napi_value, result: *mut u32) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        if !instance(object, c"Array") {
            return status(env, napi_array_expected);
        }
        let len = PyObject_Length(object);
        if len < 0 {
            return failed(env);
        }
        *result = len as u32;
        status(env, napi_ok)
    }
);

export!(
    fn napi_create_function(
        env: napi_env,
        name: *const c_char,
        length: usize,
        callback: napi_callback,
        data: *mut c_void,
        result: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        require!(env, callback.is_some() && !result.is_null());
        save(
            env,
            result,
            make_function(env, name, length, callback, data, false),
        )
    }
);

export!(
    fn napi_call_function(
        env: napi_env,
        recv: napi_value,
        func: napi_value,
        argc: usize,
        argv: *const napi_value,
        result: *mut napi_value,
    ) -> napi_status {
        value!(env, recv, receiver);
        value!(env, func, function);
        if PyCallable_Check(function) == 0 {
            return status(env, napi_function_expected);
        }
        let args = args_tuple(env, argc, argv);
        if args.is_null() {
            return failed(env);
        }
        let answer = make(c"_call", &[function, receiver, args.get()]);
        if answer.is_null() {
            return failed(env);
        }
        if result.is_null() {
            status(env, napi_ok)
        } else {
            save(env, result, answer)
        }
    }
);

export!(
    fn napi_new_instance(
        env: napi_env,
        ctor: napi_value,
        argc: usize,
        argv: *const napi_value,
        result: *mut napi_value,
    ) -> napi_status {
        value!(env, ctor, function);
        require!(env, !result.is_null());
        if PyCallable_Check(function) == 0 {
            return status(env, napi_function_expected);
        }
        let args = args_tuple(env, argc, argv);
        if args.is_null() {
            return failed(env);
        }
        save(env, result, make(c"_construct", &[function, args.get()]))
    }
);

export!(
    fn napi_instanceof(
        env: napi_env,
        object: napi_value,
        ctor: napi_value,
        result: *mut bool,
    ) -> napi_status {
        value!(env, object, receiver);
        value!(env, ctor, constructor);
        require!(env, !result.is_null());
        if PyCallable_Check(constructor) == 0 {
            return status(env, napi_function_expected);
        }
        let answer = make(c"_instanceof", &[receiver, constructor]);
        if answer.is_null() {
            return failed(env);
        }
        *result = answer.get() == Py_True();
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_cb_info(
        env: napi_env,
        info: napi_callback_info,
        argc: *mut usize,
        argv: *mut napi_value,
        recv: *mut napi_value,
        data: *mut *mut c_void,
    ) -> napi_status {
        enter!(env);
        let info = info.cast::<CallbackInfo>();
        require!(
            env,
            !info.is_null() && (*info).env == env && (argv.is_null() || !argc.is_null())
        );
        if !argc.is_null() {
            if !argv.is_null() {
                for i in 0..*argc {
                    *argv.add(i) = (&(*info).args)
                        .get(i)
                        .copied()
                        .unwrap_or_else(|| hold(env, undefined()));
                }
            }
            *argc = (*info).args.len();
        }
        if !recv.is_null() {
            *recv = (*info).recv;
        }
        if !data.is_null() {
            *data = (*info).data;
        }
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_new_target(
        env: napi_env,
        info: napi_callback_info,
        result: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        let info = info.cast::<CallbackInfo>();
        require!(
            env,
            !info.is_null() && (*info).env == env && !result.is_null()
        );
        *result = (*info).target;
        status(env, napi_ok)
    }
);

export!(
    fn napi_define_class(
        env: napi_env,
        name: *const c_char,
        length: usize,
        ctor: napi_callback,
        data: *mut c_void,
        count: usize,
        properties: *const napi_property_descriptor,
        result: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        require!(
            env,
            !name.is_null()
                && ctor.is_some()
                && !result.is_null()
                && (count == 0 || !properties.is_null())
        );
        let function = make_function(env, name, length, ctor, data, true);
        if function.is_null() {
            return failed(env);
        }
        let prototype = method(function.get(), c"_get", &[text(c"prototype").get()]);
        if prototype.is_null() {
            return failed(env);
        }
        let answer = method(
            prototype.get(),
            c"_define",
            &[
                text(c"constructor").get(),
                function.get(),
                Py_None(),
                Py_None(),
                Ref::new(PyLong_FromLong(5)).get(),
            ],
        );
        if answer.is_null() {
            return failed(env);
        }
        for i in 0..count {
            let property = &*properties.add(i);
            let ret = define(
                env,
                if property.attributes & napi_static != 0 {
                    function.get()
                } else {
                    prototype.get()
                },
                property,
            );
            if ret != napi_ok {
                return ret;
            }
        }
        save(env, result, function)
    }
);
macro_rules! seal {
    ($name:ident, $freeze:expr) => {
        export!(
            fn $name(env: napi_env, object: napi_value) -> napi_status {
                value!(env, object, receiver);
                if !instance(receiver, c"Object") {
                    return status(env, napi_object_expected);
                }
                let answer = method(
                    receiver,
                    c"_seal",
                    &[if $freeze { Py_True() } else { Py_False() }],
                );
                if answer.is_null() {
                    failed(env)
                } else {
                    status(env, napi_ok)
                }
            }
        );
    };
}
seal!(napi_object_freeze, true);
seal!(napi_object_seal, false);
