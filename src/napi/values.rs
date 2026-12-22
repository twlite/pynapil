use crate::{abi::*, runtime::*};
use pyo3_ffi::*;
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};

export!(
    fn napi_get_last_error_info(
        env: napi_env,
        result: *mut *const napi_extended_error_info,
    ) -> napi_status {
        require!(env, owner(env) && !result.is_null());
        *result = &raw const (*state(env)).last_error;
        napi_ok
    }
);

export!(
    fn napi_get_undefined(env: napi_env, result: *mut napi_value) -> napi_status {
        borrowed(env, result, undefined())
    }
);

export!(
    fn napi_get_null(env: napi_env, result: *mut napi_value) -> napi_status {
        borrowed(env, result, Py_None())
    }
);

export!(
    fn napi_get_global(env: napi_env, result: *mut napi_value) -> napi_status {
        enter!(env);
        borrowed(env, result, (*state(env)).global.get())
    }
);

export!(
    fn napi_get_boolean(env: napi_env, flag: bool, result: *mut napi_value) -> napi_status {
        borrowed(env, result, if flag { Py_True() } else { Py_False() })
    }
);

export!(
    fn napi_create_object(env: napi_env, result: *mut napi_value) -> napi_status {
        enter!(env);
        save(env, result, make(c"Object", &[]))
    }
);

export!(
    fn napi_create_array(env: napi_env, result: *mut napi_value) -> napi_status {
        napi_create_array_with_length(env, 0, result)
    }
);

export!(
    fn napi_create_array_with_length(
        env: napi_env,
        length: usize,
        result: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        require!(env, length <= u32::MAX as usize);
        save(
            env,
            result,
            make(c"Array", &[Ref::new(PyLong_FromSize_t(length)).get()]),
        )
    }
);
macro_rules! create_number {
    ($name:ident, $ty:ty, $convert:ident) => {
        export!(
            fn $name(env: napi_env, value: $ty, result: *mut napi_value) -> napi_status {
                enter!(env);
                save(env, result, Ref::new($convert(value.into())))
            }
        );
    };
}
create_number!(napi_create_double, f64, PyFloat_FromDouble);
create_number!(napi_create_int32, i32, PyLong_FromLongLong);
create_number!(napi_create_uint32, u32, PyLong_FromUnsignedLongLong);
export!(
    fn napi_create_int64(env: napi_env, value: i64, result: *mut napi_value) -> napi_status {
        enter!(env);
        save(
            env,
            result,
            Ref::new(if value.unsigned_abs() > 9007199254740991 {
                PyFloat_FromDouble(value as f64)
            } else {
                PyLong_FromLongLong(value)
            }),
        )
    }
);

unsafe fn create_string(
    env: napi_env,
    data: *const c_void,
    mut length: usize,
    result: *mut napi_value,
    encoding: u8,
) -> napi_status {
    enter!(env);
    require!(env, !result.is_null() && (!data.is_null() || length == 0));
    if length == usize::MAX {
        length = if encoding == 2 {
            let mut n = 0;
            while *data.cast::<u16>().add(n) != 0 {
                n += 1;
            }
            n
        } else {
            CStr::from_ptr(data.cast()).to_bytes().len()
        };
    }
    let unit = if encoding == 2 { 2 } else { 1 };
    require!(env, length <= isize::MAX as usize / unit);
    let bytes = if data.is_null() {
        c"".as_ptr()
    } else {
        data.cast()
    };
    let mut order = if cfg!(target_endian = "little") {
        -1
    } else {
        1
    };
    let value = match encoding {
        2 => PyUnicode_DecodeUTF16(
            bytes,
            (length * 2) as isize,
            c"surrogatepass".as_ptr(),
            &mut order,
        ),
        1 => PyUnicode_DecodeLatin1(bytes, length as isize, null()),
        _ => PyUnicode_DecodeUTF8(bytes, length as isize, c"replace".as_ptr()),
    };
    save(env, result, Ref::new(value))
}
macro_rules! string_create {
    ($name:ident, $ty:ty, $encoding:expr) => {
        export!(
            fn $name(
                env: napi_env,
                data: *const $ty,
                length: usize,
                result: *mut napi_value,
            ) -> napi_status {
                create_string(env, data.cast(), length, result, $encoding)
            }
        );
    };
}
string_create!(napi_create_string_latin1, c_char, 1);
string_create!(napi_create_string_utf8, c_char, 0);
string_create!(napi_create_string_utf16, u16, 2);
string_create!(node_api_create_property_key_latin1, c_char, 1);
string_create!(node_api_create_property_key_utf8, c_char, 0);
string_create!(node_api_create_property_key_utf16, u16, 2);
macro_rules! external_string {
    ($name:ident, $ty:ty, $encoding:expr) => {
        export!(
            fn $name(
                env: napi_env,
                data: *mut $ty,
                length: usize,
                finalize: napi_finalize,
                hint: *mut c_void,
                result: *mut napi_value,
                copied: *mut bool,
            ) -> napi_status {
                let ret = create_string(env, data.cast(), length, result, $encoding);
                if ret == napi_ok {
                    if !copied.is_null() {
                        *copied = true;
                    }
                    if let Some(finalize) = finalize {
                        finalize(env, data.cast(), hint);
                    }
                }
                ret
            }
        );
    };
}
external_string!(node_api_create_external_string_latin1, c_char, 1);
external_string!(node_api_create_external_string_utf16, u16, 2);
unsafe fn get_string(
    env: napi_env,
    value: napi_value,
    buffer: *mut c_void,
    size: usize,
    result: *mut usize,
    encoding: u8,
) -> napi_status {
    value!(env, value, object);
    require!(env, !buffer.is_null() || !result.is_null());
    if PyUnicode_Check(object) == 0 {
        return status(env, napi_string_expected);
    }
    let encoded = make(
        c"_encode_string",
        &[object, Ref::new(PyLong_FromLong(encoding.into())).get()],
    );
    if encoded.is_null() {
        return failed(env);
    }
    let data = PyBytes_AsString(encoded.get()).cast::<u8>();
    let total = PyBytes_Size(encoded.get()) as usize;
    let unit = if encoding == 2 { 2 } else { 1 };
    let mut length = total / unit;
    if !buffer.is_null() {
        length = length.min(size.saturating_sub(1));
        if encoding == 0 && length < total {
            while length > 0 && *data.add(length) & 0xc0 == 0x80 {
                length -= 1;
            }
        }
        if size != 0 {
            std::ptr::copy_nonoverlapping(data, buffer.cast(), length * unit);
            std::ptr::write_bytes(buffer.cast::<u8>().add(length * unit), 0, unit);
        }
    }
    if !result.is_null() {
        *result = length;
    }
    status(env, napi_ok)
}
macro_rules! string_get {
    ($name:ident, $ty:ty, $encoding:expr) => {
        export!(
            fn $name(
                env: napi_env,
                value: napi_value,
                buffer: *mut $ty,
                size: usize,
                result: *mut usize,
            ) -> napi_status {
                get_string(env, value, buffer.cast(), size, result, $encoding)
            }
        );
    };
}
string_get!(napi_get_value_string_latin1, c_char, 1);
string_get!(napi_get_value_string_utf8, c_char, 0);
string_get!(napi_get_value_string_utf16, u16, 2);
export!(
    fn napi_create_symbol(
        env: napi_env,
        description: napi_value,
        result: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        let value = if description.is_null() {
            undefined()
        } else {
            get(env, description)
        };
        require!(env, !value.is_null());
        if value != undefined() && PyUnicode_Check(value) == 0 {
            return status(env, napi_string_expected);
        }
        save(env, result, make(c"Symbol", &[value]))
    }
);

export!(
    fn node_api_symbol_for(
        env: napi_env,
        description: *const c_char,
        length: usize,
        result: *mut napi_value,
    ) -> napi_status {
        let mut name = null_mut();
        let ret = napi_create_string_utf8(env, description, length, &mut name);
        if ret != napi_ok {
            return ret;
        }
        save(env, result, make(c"_symbol_for", &[get(env, name)]))
    }
);

export!(
    fn napi_typeof(env: napi_env, value: napi_value, result: *mut napi_valuetype) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        *result = value_type(object);
        status(env, napi_ok)
    }
);

unsafe fn number(env: napi_env, value: napi_value) -> Result<f64, napi_status> {
    let object = get(env, value);
    if object.is_null() {
        return Err(status(env, napi_invalid_arg));
    }
    if value_type(object) != napi_number {
        return Err(status(env, napi_number_expected));
    }
    let number = PyFloat_AsDouble(object);
    if !PyErr_Occurred().is_null() {
        Err(failed(env))
    } else {
        Ok(number)
    }
}

fn uint32(value: f64) -> u32 {
    if value.is_finite() {
        value.trunc().rem_euclid(4294967296.0) as u32
    } else {
        0
    }
}
macro_rules! get_number {
    ($name:ident, $ty:ty, $convert:expr) => {
        export!(
            fn $name(env: napi_env, value: napi_value, result: *mut $ty) -> napi_status {
                require!(env, !result.is_null());
                match number(env, value) {
                    Ok(n) => {
                        *result = ($convert)(n);
                        status(env, napi_ok)
                    }
                    Err(code) => code,
                }
            }
        );
    };
}
get_number!(napi_get_value_double, f64, |n| n);
get_number!(napi_get_value_int32, i32, |n| uint32(n) as i32);
get_number!(napi_get_value_uint32, u32, uint32);
get_number!(napi_get_value_int64, i64, |n: f64| if n.is_finite() {
    n as i64
} else {
    0
});
export!(
    fn napi_get_value_bool(env: napi_env, value: napi_value, result: *mut bool) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        if PyBool_Check(object) == 0 {
            return status(env, napi_boolean_expected);
        }
        *result = object == Py_True();
        status(env, napi_ok)
    }
);
macro_rules! coerce {
    ($name:ident, $model:literal) => {
        export!(
            fn $name(env: napi_env, value: napi_value, result: *mut napi_value) -> napi_status {
                value!(env, value, object);
                save(env, result, make($model, &[object]))
            }
        );
    };
}
coerce!(napi_coerce_to_bool, c"_truthy");
coerce!(napi_coerce_to_number, c"_number");
coerce!(napi_coerce_to_object, c"_object");
coerce!(napi_coerce_to_string, c"_string");
unsafe fn create_error(
    env: napi_env,
    code: napi_value,
    message: napi_value,
    result: *mut napi_value,
    typ: *mut PyObject,
) -> napi_status {
    value!(env, message, text);
    require!(env, !result.is_null());
    if PyUnicode_Check(text) == 0 {
        return status(env, napi_string_expected);
    }
    let code_value = if code.is_null() {
        null_mut()
    } else {
        get(env, code)
    };
    if !code.is_null() && (code_value.is_null() || PyUnicode_Check(code_value) == 0) {
        return status(env, napi_string_expected);
    }
    save(env, result, make_error(typ, text, code_value))
}

unsafe fn throw_error(
    env: napi_env,
    code: *const c_char,
    message: *const c_char,
    typ: *mut PyObject,
) -> napi_status {
    enter!(env);
    require!(env, !message.is_null());
    let message = Ref::new(PyUnicode_DecodeUTF8(
        message,
        CStr::from_ptr(message).to_bytes().len() as isize,
        c"replace".as_ptr(),
    ));
    let code = if code.is_null() {
        Ref::default()
    } else {
        text(CStr::from_ptr(code))
    };
    if message.is_null() {
        return failed(env);
    }
    let error = make_error(typ, message.get(), code.get());
    if error.is_null() {
        return failed(env);
    }
    (*state(env)).pending = error;
    status(env, napi_ok)
}
macro_rules! errors {
    ($make:ident, $throw:ident, $class:ident) => {
        export!(
            fn $make(
                env: napi_env,
                code: napi_value,
                msg: napi_value,
                result: *mut napi_value,
            ) -> napi_status {
                create_error(env, code, msg, result, $class)
            }
        );

        export!(
            fn $throw(env: napi_env, code: *const c_char, msg: *const c_char) -> napi_status {
                throw_error(env, code, msg, $class)
            }
        );
    };
}
errors!(napi_create_error, napi_throw_error, PyExc_RuntimeError);
errors!(
    napi_create_type_error,
    napi_throw_type_error,
    PyExc_TypeError
);
errors!(
    napi_create_range_error,
    napi_throw_range_error,
    PyExc_ValueError
);
errors!(
    node_api_create_syntax_error,
    node_api_throw_syntax_error,
    PyExc_SyntaxError
);

export!(
    fn napi_throw(env: napi_env, error: napi_value) -> napi_status {
        value!(env, error, object);
        (*state(env)).pending = Ref::borrow(object);
        status(env, napi_ok)
    }
);

export!(
    fn napi_fatal_exception(env: napi_env, error: napi_value) -> napi_status {
        napi_throw(env, error)
    }
);

export!(
    fn napi_is_error(env: napi_env, value: napi_value, result: *mut bool) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        *result = PyExceptionInstance_Check(object) != 0;
        status(env, napi_ok)
    }
);

export!(
    fn napi_is_exception_pending(env: napi_env, result: *mut bool) -> napi_status {
        enter!(env);
        require!(env, !result.is_null());
        *result = !(*state(env)).pending.is_null();
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_and_clear_last_exception(env: napi_env, result: *mut napi_value) -> napi_status {
        enter!(env);
        require!(env, !result.is_null());
        let error = std::mem::take(&mut (*state(env)).pending);
        save(
            env,
            result,
            if error.is_null() {
                Ref::borrow(undefined())
            } else {
                error
            },
        )
    }
);

export!(
    fn napi_strict_equals(
        env: napi_env,
        lhs: napi_value,
        rhs: napi_value,
        result: *mut bool,
    ) -> napi_status {
        value!(env, lhs, left);
        value!(env, rhs, right);
        require!(env, !result.is_null());
        let typ = value_type(left);
        *result = if typ != value_type(right) {
            false
        } else if [napi_number, napi_bigint, napi_string, napi_boolean].contains(&typ) {
            if typ == napi_number
                && ((PyFloat_Check(left) != 0 && PyFloat_AsDouble(left).is_nan())
                    || (PyFloat_Check(right) != 0 && PyFloat_AsDouble(right).is_nan()))
            {
                false
            } else {
                let equal = PyObject_RichCompareBool(left, right, Py_EQ);
                if equal < 0 {
                    return failed(env);
                }
                equal == 1
            }
        } else {
            left == right
        };
        status(env, napi_ok)
    }
);
macro_rules! bigint {
    ($name:ident, $ty:ty, $convert:ident) => {
        export!(
            fn $name(env: napi_env, value: $ty, result: *mut napi_value) -> napi_status {
                enter!(env);
                save(
                    env,
                    result,
                    make(c"BigInt", &[Ref::new($convert(value)).get()]),
                )
            }
        );
    };
}
bigint!(napi_create_bigint_int64, i64, PyLong_FromLongLong);
bigint!(napi_create_bigint_uint64, u64, PyLong_FromUnsignedLongLong);
export!(
    fn napi_create_bigint_words(
        env: napi_env,
        sign: i32,
        count: usize,
        words: *const u64,
        result: *mut napi_value,
    ) -> napi_status {
        enter!(env);
        require!(
            env,
            (count == 0 || !words.is_null()) && (sign == 0 || sign == 1)
        );
        let mut integer = Ref::new(PyLong_FromLong(0));
        let shift = Ref::new(PyLong_FromLong(64));
        for i in (0..count).rev() {
            let shifted = Ref::new(PyNumber_Lshift(integer.get(), shift.get()));
            let word = Ref::new(PyLong_FromUnsignedLongLong(*words.add(i)));
            if shifted.is_null() || word.is_null() {
                return failed(env);
            }
            integer = Ref::new(PyNumber_Or(shifted.get(), word.get()));
            if integer.is_null() {
                return failed(env);
            }
        }
        if sign != 0 {
            integer = Ref::new(PyNumber_Negative(integer.get()));
        }
        save(env, result, make(c"BigInt", &[integer.get()]))
    }
);

export!(
    fn napi_get_value_bigint_int64(
        env: napi_env,
        value: napi_value,
        result: *mut i64,
        lossless: *mut bool,
    ) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null() && !lossless.is_null());
        if !instance(object, c"BigInt") {
            return status(env, napi_bigint_expected);
        }
        let mut overflow = 0;
        PyLong_AsLongLongAndOverflow(object, &mut overflow);
        *lossless = overflow == 0;
        *result = PyLong_AsUnsignedLongLongMask(object) as i64;
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_value_bigint_uint64(
        env: napi_env,
        value: napi_value,
        result: *mut u64,
        lossless: *mut bool,
    ) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null() && !lossless.is_null());
        if !instance(object, c"BigInt") {
            return status(env, napi_bigint_expected);
        }
        PyLong_AsUnsignedLongLong(object);
        *lossless = PyErr_Occurred().is_null();
        PyErr_Clear();
        *result = PyLong_AsUnsignedLongLongMask(object);
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_value_bigint_words(
        env: napi_env,
        value: napi_value,
        sign: *mut i32,
        count: *mut usize,
        words: *mut u64,
    ) -> napi_status {
        value!(env, value, object);
        require!(
            env,
            !count.is_null() && (words.is_null() || !sign.is_null())
        );
        if !instance(object, c"BigInt") {
            return status(env, napi_bigint_expected);
        }
        let mut magnitude = Ref::new(PyNumber_Absolute(object));
        if magnitude.is_null() {
            return failed(env);
        }
        let bits = method(magnitude.get(), c"bit_length", &[]);
        if bits.is_null() {
            return failed(env);
        }
        let length = PyLong_AsSize_t(bits.get()).div_ceil(64);
        if !PyErr_Occurred().is_null() {
            return failed(env);
        }
        if !sign.is_null() {
            *sign = PyObject_RichCompareBool(object, Ref::new(PyLong_FromLong(0)).get(), Py_LT);
        }
        if !words.is_null() {
            let shift = Ref::new(PyLong_FromLong(64));
            for i in 0..(*count).min(length) {
                *words.add(i) = PyLong_AsUnsignedLongLongMask(magnitude.get());
                magnitude = Ref::new(PyNumber_Rshift(magnitude.get(), shift.get()));
                if magnitude.is_null() {
                    return failed(env);
                }
            }
        }
        *count = length;
        status(env, napi_ok)
    }
);

export!(
    fn napi_create_date(env: napi_env, time: f64, result: *mut napi_value) -> napi_status {
        enter!(env);
        save(
            env,
            result,
            make(c"Date", &[Ref::new(PyFloat_FromDouble(time)).get()]),
        )
    }
);

export!(
    fn napi_is_date(env: napi_env, value: napi_value, result: *mut bool) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        *result = instance(object, c"Date");
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_date_value(env: napi_env, value: napi_value, result: *mut f64) -> napi_status {
        value!(env, value, object);
        require!(env, !result.is_null());
        if !instance(object, c"Date") {
            return status(env, napi_date_expected);
        }
        let number = attr(object, c"_milliseconds");
        if number.is_null() {
            return failed(env);
        }
        *result = PyFloat_AsDouble(number.get());
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_version(env: napi_env, result: *mut u32) -> napi_status {
        require!(env, !env.is_null() && !result.is_null());
        *result = 10;
        status(env, napi_ok)
    }
);

export!(
    fn napi_get_node_version(env: napi_env, result: *mut *const napi_node_version) -> napi_status {
        require!(env, !env.is_null() && !result.is_null());
        static mut VERSION: napi_node_version = napi_node_version {
            major: 0,
            minor: 1,
            patch: 0,
            release: c"pynapil".as_ptr(),
        };
        *result = &raw const VERSION;
        status(env, napi_ok)
    }
);

export!(
    fn node_api_get_module_file_name(env: napi_env, result: *mut *const c_char) -> napi_status {
        require!(env, !env.is_null() && !result.is_null());
        *result = (*env.cast::<Env>()).filename.as_ptr();
        status(env, napi_ok)
    }
);

export!(
    fn napi_run_script(env: napi_env, script: napi_value, result: *mut napi_value) -> napi_status {
        value!(env, script, object);
        require!(env, !result.is_null());
        status(
            env,
            if PyUnicode_Check(object) != 0 {
                napi_cannot_run_js
            } else {
                napi_string_expected
            },
        )
    }
);

export!(
    fn napi_adjust_external_memory(env: napi_env, change: i64, result: *mut i64) -> napi_status {
        require!(env, owner(env) && !result.is_null());
        (*state(env)).external_memory = (*state(env)).external_memory.saturating_add(change);
        *result = (*state(env)).external_memory;
        status(env, napi_ok)
    }
);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_fatal_error(
    location: *const c_char,
    location_len: usize,
    message: *const c_char,
    message_len: usize,
) -> ! {
    unsafe fn read(ptr: *const c_char, len: usize) -> String {
        if ptr.is_null() {
            String::new()
        } else if len == usize::MAX {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        } else {
            String::from_utf8_lossy(std::slice::from_raw_parts(ptr.cast(), len)).into_owned()
        }
    }
    eprintln!(
        "{}: {}",
        read(location, location_len),
        read(message, message_len)
    );
    std::process::abort()
}
