#include "runtime.hpp"

#include <cmath>
#include <limits>

using namespace pineapple;

namespace {

napi_status create_string(napi_env env, const void* data, size_t length, napi_value* result,
                          int encoding) {
    ENTER(env);
    REQUIRE(env, result && (data || length == 0));
    if (length == NAPI_AUTO_LENGTH) {
        if (encoding == 2) {
            const auto* chars = static_cast<const char16_t*>(data);
            length = std::char_traits<char16_t>::length(chars);
        } else {
            length = strlen(static_cast<const char*>(data));
        }
    }
    if (length > static_cast<size_t>(PY_SSIZE_T_MAX) / (encoding == 2 ? 2 : 1))
        return status(env, napi_invalid_arg);
    const char* bytes = static_cast<const char*>(data);
    Ref value;
    if (encoding == 2) {
        int order = 0;
#if PY_BIG_ENDIAN
        order = 1;
#else
        order = -1;
#endif
        value = Ref(PyUnicode_DecodeUTF16(bytes, static_cast<Py_ssize_t>(length * 2),
                                          "surrogatepass", &order));
    } else if (encoding == 1) {
        value = Ref(PyUnicode_DecodeLatin1(bytes, static_cast<Py_ssize_t>(length), nullptr));
    } else {
        value = Ref(PyUnicode_DecodeUTF8(bytes, static_cast<Py_ssize_t>(length), "replace"));
    }
    return save(env, result, std::move(value));
}

napi_status get_string(napi_env env, napi_value value, void* buffer, size_t size, size_t* result,
                       int encoding) {
    VALUE(env, value, object);
    REQUIRE(env, buffer || result);
    if (!PyUnicode_Check(object)) return status(env, napi_string_expected);
    Ref bytes;
    if (encoding == 2 || encoding == 1) {
#if PY_BIG_ENDIAN
        constexpr const char* utf16_encoding = "utf-16-be";
        constexpr size_t low_byte = 1;
#else
        constexpr const char* utf16_encoding = "utf-16-le";
        constexpr size_t low_byte = 0;
#endif
        Ref utf16(PyUnicode_AsEncodedString(object, utf16_encoding, "surrogatepass"));
        if (!utf16) return failed(env);
        if (encoding == 2) {
            bytes = std::move(utf16);
        } else {
            const auto count = PyBytes_GET_SIZE(utf16.get()) / 2;
            bytes = Ref(PyBytes_FromStringAndSize(nullptr, count));
            if (bytes) {
                for (Py_ssize_t i = 0; i < count; ++i) {
                    PyBytes_AS_STRING(bytes.get())[i] =
                        PyBytes_AS_STRING(utf16.get())[i * 2 + low_byte];
                }
            }
        }
    } else {
        bytes = Ref(PyUnicode_AsUTF8String(object));
        if (!bytes && PyErr_ExceptionMatches(PyExc_UnicodeEncodeError)) {
            PyErr_Clear();
            Ref utf16(PyUnicode_AsEncodedString(object, "utf-16-le", "surrogatepass"));
            int order = -1;
            Ref replaced(utf16 ? PyUnicode_DecodeUTF16(PyBytes_AS_STRING(utf16.get()),
                                                       PyBytes_GET_SIZE(utf16.get()), "replace",
                                                       &order)
                               : nullptr);
            if (replaced) bytes = Ref(PyUnicode_AsUTF8String(replaced.get()));
        }
    }
    if (!bytes) return failed(env);
    size_t unit = encoding == 2 ? 2 : 1;
    size_t length = static_cast<size_t>(PyBytes_GET_SIZE(bytes.get())) / unit;
    if (buffer) {
        length = size ? std::min(length, size - 1) : 0;
        const char* data = PyBytes_AS_STRING(bytes.get());
        if (encoding == 0 && length < static_cast<size_t>(PyBytes_GET_SIZE(bytes.get()))) {
            while (length && (static_cast<unsigned char>(data[length]) & 0xc0) == 0x80) --length;
        }
        if (size) {
            memcpy(buffer, data, length * unit);
            memset(static_cast<char*>(buffer) + length * unit, 0, unit);
        }
    }
    if (result) *result = length;
    return status(env, napi_ok);
}

napi_status number(napi_env env, napi_value value, double* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    if (value_type(object) != napi_number) return status(env, napi_number_expected);
    *result = PyFloat_AsDouble(object);
    if (PyErr_Occurred()) return failed(env);
    return status(env, napi_ok);
}

uint32_t uint32(double value) {
    if (!std::isfinite(value)) return 0;
    double modulo = std::fmod(std::trunc(value), 4294967296.0);
    return static_cast<uint32_t>(modulo < 0 ? modulo + 4294967296.0 : modulo);
}

napi_status coerce(napi_env env, napi_value value, napi_value* result, const char* function) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    return save(env, result, call_model(function, object));
}

napi_status create_error(napi_env env, napi_value code, napi_value message, napi_value* result,
                         PyObject* type) {
    VALUE(env, message, text);
    REQUIRE(env, result);
    if (!PyUnicode_Check(text)) return status(env, napi_string_expected);
    auto code_value = code ? get(env, code) : nullptr;
    if (code && (!code_value || !PyUnicode_Check(code_value)))
        return status(env, napi_string_expected);
    return save(env, result, make_error(type, text, code_value));
}

napi_status throw_error(napi_env env, const char* code, const char* message, PyObject* type) {
    ENTER(env);
    REQUIRE(env, message);
    Ref text(PyUnicode_DecodeUTF8(message, strlen(message), "replace"));
    Ref code_value(code ? PyUnicode_FromString(code) : nullptr);
    if (!text || (code && !code_value)) return failed(env);
    env->pending = make_error(type, text.get(), code_value.get());
    if (!env->pending) return failed(env);
    return status(env, napi_ok);
}

napi_status create_bigint(napi_env env, Ref integer, napi_value* result) {
    if (!integer) return failed(env);
    return save(env, result, make("BigInt", integer.get()));
}

} // namespace

napi_status napi_get_last_error_info(napi_env env, const napi_extended_error_info** result) {
    if (!env || !result) return napi_invalid_arg;
    *result = &env->last_error;
    return napi_ok;
}

napi_status napi_get_undefined(napi_env env, napi_value* result) {
    return save_borrowed(env, result, undefined());
}

napi_status napi_get_null(napi_env env, napi_value* result) {
    return save_borrowed(env, result, Py_None);
}

napi_status napi_get_global(napi_env env, napi_value* result) {
    ENTER(env);
    return save_borrowed(env, result, env->global.get());
}

napi_status napi_get_boolean(napi_env env, bool value, napi_value* result) {
    return save_borrowed(env, result, value ? Py_True : Py_False);
}

napi_status napi_create_object(napi_env env, napi_value* result) {
    ENTER(env);
    return save(env, result, make("Object"));
}

napi_status napi_create_array(napi_env env, napi_value* result) {
    return napi_create_array_with_length(env, 0, result);
}

napi_status napi_create_array_with_length(napi_env env, size_t length, napi_value* result) {
    ENTER(env);
    REQUIRE(env, length <= UINT32_MAX);
    Ref count(PyLong_FromSize_t(length));
    return save(env, result, count ? make("Array", count.get()) : Ref());
}

napi_status napi_create_double(napi_env env, double value, napi_value* result) {
    ENTER(env);
    return save(env, result, Ref(PyFloat_FromDouble(value)));
}

napi_status napi_create_int32(napi_env env, int32_t value, napi_value* result) {
    ENTER(env);
    return save(env, result, Ref(PyLong_FromLong(value)));
}

napi_status napi_create_uint32(napi_env env, uint32_t value, napi_value* result) {
    ENTER(env);
    return save(env, result, Ref(PyLong_FromUnsignedLong(value)));
}

napi_status napi_create_int64(napi_env env, int64_t value, napi_value* result) {
    ENTER(env);
    if (value > 9007199254740991LL || value < -9007199254740991LL) {
        return napi_create_double(env, static_cast<double>(value), result);
    }
    return save(env, result, Ref(PyLong_FromLongLong(value)));
}

napi_status napi_create_string_latin1(napi_env env, const char* str, size_t length,
                                      napi_value* result) {
    return create_string(env, str, length, result, 1);
}

napi_status napi_create_string_utf8(napi_env env, const char* str, size_t length,
                                    napi_value* result) {
    return create_string(env, str, length, result, 0);
}

napi_status napi_create_string_utf16(napi_env env, const char16_t* str, size_t length,
                                     napi_value* result) {
    return create_string(env, str, length, result, 2);
}

napi_status node_api_create_external_string_latin1(napi_env env, char* str, size_t length,
                                                   napi_finalize cb, void* hint, napi_value* result,
                                                   bool* copied) {
    auto ret = napi_create_string_latin1(env, str, length, result);
    if (ret == napi_ok) {
        if (copied) *copied = true;
        if (cb) cb(env, str, hint);
    }
    return ret;
}

napi_status node_api_create_external_string_utf16(napi_env env, char16_t* str, size_t length,
                                                  napi_finalize cb, void* hint, napi_value* result,
                                                  bool* copied) {
    auto ret = napi_create_string_utf16(env, str, length, result);
    if (ret == napi_ok) {
        if (copied) *copied = true;
        if (cb) cb(env, str, hint);
    }
    return ret;
}

napi_status node_api_create_property_key_latin1(napi_env env, const char* str, size_t length,
                                                napi_value* result) {
    return napi_create_string_latin1(env, str, length, result);
}

napi_status node_api_create_property_key_utf8(napi_env env, const char* str, size_t length,
                                              napi_value* result) {
    return napi_create_string_utf8(env, str, length, result);
}

napi_status node_api_create_property_key_utf16(napi_env env, const char16_t* str, size_t length,
                                               napi_value* result) {
    return napi_create_string_utf16(env, str, length, result);
}

napi_status napi_create_symbol(napi_env env, napi_value description, napi_value* result) {
    ENTER(env);
    auto value = description ? get(env, description) : undefined();
    REQUIRE(env, value);
    if (value != undefined() && !PyUnicode_Check(value)) return status(env, napi_string_expected);
    return save(env, result, make("Symbol", value));
}

napi_status node_api_symbol_for(napi_env env, const char* description, size_t length,
                                napi_value* result) {
    napi_value name;
    auto ret = napi_create_string_utf8(env, description, length, &name);
    if (ret != napi_ok) return ret;
    return save(env, result, call_model("_symbol_for", get(env, name)));
}

napi_status napi_typeof(napi_env env, napi_value value, napi_valuetype* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    *result = value_type(object);
    return status(env, napi_ok);
}

napi_status napi_get_value_double(napi_env env, napi_value value, double* result) {
    return number(env, value, result);
}

napi_status napi_get_value_int32(napi_env env, napi_value value, int32_t* result) {
    REQUIRE(env, result);
    double n = 0;
    auto ret = number(env, value, &n);
    if (ret == napi_ok) *result = static_cast<int32_t>(uint32(n));
    return ret;
}

napi_status napi_get_value_uint32(napi_env env, napi_value value, uint32_t* result) {
    REQUIRE(env, result);
    double n = 0;
    auto ret = number(env, value, &n);
    if (ret == napi_ok) *result = uint32(n);
    return ret;
}

napi_status napi_get_value_int64(napi_env env, napi_value value, int64_t* result) {
    REQUIRE(env, result);
    double n = 0;
    auto ret = number(env, value, &n);
    if (ret != napi_ok) return ret;
    *result = !std::isfinite(n)             ? 0
              : n >= 9223372036854775808.0  ? INT64_MAX
              : n <= -9223372036854775808.0 ? INT64_MIN
                                            : static_cast<int64_t>(n);
    return ret;
}

napi_status napi_get_value_bool(napi_env env, napi_value value, bool* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    if (!PyBool_Check(object)) return status(env, napi_boolean_expected);
    *result = object == Py_True;
    return status(env, napi_ok);
}

napi_status napi_get_value_string_latin1(napi_env env, napi_value value, char* buf, size_t size,
                                         size_t* result) {
    return get_string(env, value, buf, size, result, 1);
}

napi_status napi_get_value_string_utf8(napi_env env, napi_value value, char* buf, size_t size,
                                       size_t* result) {
    return get_string(env, value, buf, size, result, 0);
}

napi_status napi_get_value_string_utf16(napi_env env, napi_value value, char16_t* buf, size_t size,
                                        size_t* result) {
    return get_string(env, value, buf, size, result, 2);
}

napi_status napi_coerce_to_bool(napi_env env, napi_value value, napi_value* result) {
    return coerce(env, value, result, "_truthy");
}

napi_status napi_coerce_to_number(napi_env env, napi_value value, napi_value* result) {
    return coerce(env, value, result, "_number");
}

napi_status napi_coerce_to_object(napi_env env, napi_value value, napi_value* result) {
    return coerce(env, value, result, "_object");
}

napi_status napi_coerce_to_string(napi_env env, napi_value value, napi_value* result) {
    return coerce(env, value, result, "_string");
}

napi_status napi_create_error(napi_env env, napi_value code, napi_value msg, napi_value* result) {
    return create_error(env, code, msg, result, PyExc_RuntimeError);
}

napi_status napi_create_type_error(napi_env env, napi_value code, napi_value msg,
                                   napi_value* result) {
    return create_error(env, code, msg, result, PyExc_TypeError);
}

napi_status napi_create_range_error(napi_env env, napi_value code, napi_value msg,
                                    napi_value* result) {
    return create_error(env, code, msg, result, PyExc_ValueError);
}

napi_status node_api_create_syntax_error(napi_env env, napi_value code, napi_value msg,
                                         napi_value* result) {
    return create_error(env, code, msg, result, PyExc_SyntaxError);
}

napi_status napi_throw(napi_env env, napi_value error) {
    VALUE(env, error, object);
    env->pending = Ref::borrow(object);
    return status(env, napi_ok);
}

napi_status napi_throw_error(napi_env env, const char* code, const char* msg) {
    return throw_error(env, code, msg, PyExc_RuntimeError);
}

napi_status napi_throw_type_error(napi_env env, const char* code, const char* msg) {
    return throw_error(env, code, msg, PyExc_TypeError);
}

napi_status napi_throw_range_error(napi_env env, const char* code, const char* msg) {
    return throw_error(env, code, msg, PyExc_ValueError);
}

napi_status node_api_throw_syntax_error(napi_env env, const char* code, const char* msg) {
    return throw_error(env, code, msg, PyExc_SyntaxError);
}

napi_status napi_is_error(napi_env env, napi_value value, bool* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    *result = PyExceptionInstance_Check(object);
    return status(env, napi_ok);
}

napi_status napi_is_exception_pending(napi_env env, bool* result) {
    ENTER(env);
    REQUIRE(env, result);
    *result = static_cast<bool>(env->pending);
    return status(env, napi_ok);
}

napi_status napi_get_and_clear_last_exception(napi_env env, napi_value* result) {
    ENTER(env);
    REQUIRE(env, result);
    return save(env, result, env->pending ? std::move(env->pending) : Ref::borrow(undefined()));
}

napi_status napi_strict_equals(napi_env env, napi_value lhs, napi_value rhs, bool* result) {
    VALUE(env, lhs, left);
    VALUE(env, rhs, right);
    REQUIRE(env, result);
    auto type = value_type(left);
    if (type != value_type(right))
        *result = false;
    else if (type == napi_number || type == napi_bigint || type == napi_string ||
             type == napi_boolean) {
        if (type == napi_number &&
            ((PyFloat_Check(left) && std::isnan(PyFloat_AS_DOUBLE(left))) ||
             (PyFloat_Check(right) && std::isnan(PyFloat_AS_DOUBLE(right))))) {
            *result = false;
        } else {
            int equal = PyObject_RichCompareBool(left, right, Py_EQ);
            if (equal < 0) return failed(env);
            *result = equal == 1;
        }
    } else
        *result = left == right;
    return status(env, napi_ok);
}

napi_status napi_create_bigint_int64(napi_env env, int64_t value, napi_value* result) {
    ENTER(env);
    return create_bigint(env, Ref(PyLong_FromLongLong(value)), result);
}

napi_status napi_create_bigint_uint64(napi_env env, uint64_t value, napi_value* result) {
    ENTER(env);
    return create_bigint(env, Ref(PyLong_FromUnsignedLongLong(value)), result);
}

napi_status napi_create_bigint_words(napi_env env, int sign, size_t count, const uint64_t* words,
                                     napi_value* result) {
    ENTER(env);
    REQUIRE(env, (count == 0 || words) && (sign == 0 || sign == 1));
    Ref integer(PyLong_FromLong(0));
    Ref shift(PyLong_FromLong(64));
    for (size_t i = count; i > 0 && integer; --i) {
        Ref shifted(PyNumber_Lshift(integer.get(), shift.get()));
        Ref word(PyLong_FromUnsignedLongLong(words[i - 1]));
        integer = Ref(shifted && word ? PyNumber_Or(shifted.get(), word.get()) : nullptr);
    }
    if (integer && sign) integer = Ref(PyNumber_Negative(integer.get()));
    return create_bigint(env, std::move(integer), result);
}

napi_status napi_get_value_bigint_int64(napi_env env, napi_value value, int64_t* result,
                                        bool* lossless) {
    VALUE(env, value, object);
    REQUIRE(env, result && lossless);
    if (!instance(object, "BigInt")) return status(env, napi_bigint_expected);
    int overflow = 0;
    PyLong_AsLongLongAndOverflow(object, &overflow);
    *lossless = overflow == 0;
    *result = static_cast<int64_t>(PyLong_AsUnsignedLongLongMask(object));
    return status(env, napi_ok);
}

napi_status napi_get_value_bigint_uint64(napi_env env, napi_value value, uint64_t* result,
                                         bool* lossless) {
    VALUE(env, value, object);
    REQUIRE(env, result && lossless);
    if (!instance(object, "BigInt")) return status(env, napi_bigint_expected);
    PyLong_AsUnsignedLongLong(object);
    *lossless = !PyErr_Occurred();
    PyErr_Clear();
    *result = PyLong_AsUnsignedLongLongMask(object);
    return status(env, napi_ok);
}

napi_status napi_get_value_bigint_words(napi_env env, napi_value value, int* sign, size_t* count,
                                        uint64_t* words) {
    VALUE(env, value, object);
    REQUIRE(env, count && (!words || sign));
    if (!instance(object, "BigInt")) return status(env, napi_bigint_expected);
    Ref magnitude(PyNumber_Absolute(object));
    Ref bits(magnitude ? PyObject_CallMethod(magnitude.get(), "bit_length", nullptr) : nullptr);
    if (!bits) return failed(env);
    size_t length = (PyLong_AsSize_t(bits.get()) + 63) / 64;
    if (PyErr_Occurred()) return failed(env);
    if (sign) {
        Ref zero(PyLong_FromLong(0));
        *sign = PyObject_RichCompareBool(object, zero.get(), Py_LT);
    }
    if (words) {
        Ref shift(PyLong_FromLong(64));
        size_t capacity = std::min(*count, length);
        for (size_t i = 0; i < capacity; ++i) {
            words[i] = PyLong_AsUnsignedLongLongMask(magnitude.get());
            magnitude = Ref(PyNumber_Rshift(magnitude.get(), shift.get()));
            if (!magnitude) return failed(env);
        }
    }
    *count = length;
    return status(env, napi_ok);
}

napi_status napi_create_date(napi_env env, double time, napi_value* result) {
    ENTER(env);
    Ref number(PyFloat_FromDouble(time));
    return save(env, result, number ? make("Date", number.get()) : Ref());
}

napi_status napi_is_date(napi_env env, napi_value value, bool* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    *result = instance(object, "Date");
    return status(env, napi_ok);
}

napi_status napi_get_date_value(napi_env env, napi_value value, double* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    if (!instance(object, "Date")) return status(env, napi_date_expected);
    Ref number(PyObject_GetAttrString(object, "_milliseconds"));
    if (!number) return failed(env);
    *result = PyFloat_AsDouble(number.get());
    return status(env, napi_ok);
}

napi_status napi_get_version(napi_env env, uint32_t* result) {
    REQUIRE(env, env && result);
    *result = 10;
    return status(env, napi_ok);
}

napi_status napi_get_node_version(napi_env env, const napi_node_version** result) {
    REQUIRE(env, env && result);
    static const napi_node_version version{0, 1, 0, "pineapple"};
    *result = &version;
    return status(env, napi_ok);
}

napi_status node_api_get_module_file_name(napi_env env, const char** result) {
    REQUIRE(env, env && result);
    *result = env->filename.c_str();
    return status(env, napi_ok);
}

napi_status napi_run_script(napi_env env, napi_value script, napi_value* result) {
    VALUE(env, script, object);
    REQUIRE(env, result);
    if (!PyUnicode_Check(object)) return status(env, napi_string_expected);
    return status(env, napi_cannot_run_js);
}

napi_status napi_adjust_external_memory(napi_env env, int64_t change, int64_t* result) {
    REQUIRE(env, env && result);
    auto old = env->external_memory;
    if (change > 0 && old > INT64_MAX - change)
        env->external_memory = INT64_MAX;
    else if (change < 0 && old < INT64_MIN - change)
        env->external_memory = INT64_MIN;
    else
        env->external_memory += change;
    *result = env->external_memory;
    return status(env, napi_ok);
}

napi_status napi_fatal_exception(napi_env env, napi_value error) {
    return napi_throw(env, error);
}
