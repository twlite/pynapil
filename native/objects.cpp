#include "runtime.hpp"

using namespace pineapple;

namespace {

napi_status property_get(napi_env env, napi_value object, PyObject* key, napi_value* result) {
    VALUE(env, object, receiver);
    REQUIRE(env, key && result);
    if (!object_like(receiver)) return status(env, napi_object_expected);
    return save(env, result, call_model("_get_property", receiver, key));
}

napi_status property_set(napi_env env, napi_value object, PyObject* key, napi_value value) {
    VALUE(env, object, receiver);
    VALUE(env, value, item);
    REQUIRE(env, key);
    if (!object_like(receiver)) return status(env, napi_object_expected);
    Ref ret = call_model("_set_property", receiver, key, item);
    return ret ? status(env, napi_ok) : failed(env);
}

napi_status property_has(napi_env env, napi_value object, PyObject* key, bool own, bool* result) {
    VALUE(env, object, receiver);
    REQUIRE(env, key && result);
    if (!object_like(receiver)) return status(env, napi_object_expected);
    Ref ret = call_model("_has_property", receiver, key, own ? Py_True : Py_False);
    if (!ret) return failed(env);
    *result = ret.get() == Py_True;
    return status(env, napi_ok);
}

napi_status property_delete(napi_env env, napi_value object, PyObject* key, bool* result) {
    VALUE(env, object, receiver);
    REQUIRE(env, key);
    if (!object_like(receiver)) return status(env, napi_object_expected);
    Ref ret = call_model("_delete_property", receiver, key);
    if (!ret) return failed(env);
    if (result) *result = ret.get() == Py_True;
    return status(env, napi_ok);
}

napi_status define(napi_env env, PyObject* object, const napi_property_descriptor& property) {
    Ref key(property.utf8name ? PyUnicode_FromString(property.utf8name)
                              : Py_XNewRef(get(env, property.name)));
    REQUIRE(env, key);
    if (!PyUnicode_Check(key.get()) && !instance(key.get(), "Symbol"))
        return status(env, napi_name_expected);
    const char* name = property.utf8name;
    if (!name && PyUnicode_Check(key.get())) name = PyUnicode_AsUTF8(key.get());
    Ref value = Ref::borrow(property.value ? get(env, property.value) : undefined());
    if (property.method)
        value = make_function(env, name, NAPI_AUTO_LENGTH, property.method, property.data);
    Ref getter = property.getter
                     ? make_function(env, name, NAPI_AUTO_LENGTH, property.getter, property.data)
                     : Ref::borrow(Py_None);
    Ref setter = property.setter
                     ? make_function(env, name, NAPI_AUTO_LENGTH, property.setter, property.data)
                     : Ref::borrow(Py_None);
    if (!value || !getter || !setter) return failed(env);
    Ref ret(PyObject_CallMethod(object, "_define", "OOOOi", key.get(), value.get(), getter.get(),
                                setter.get(), static_cast<int>(property.attributes) & 7));
    return ret ? status(env, napi_ok) : failed(env);
}

} // namespace

napi_status napi_get_prototype(napi_env env, napi_value object, napi_value* result) {
    VALUE(env, object, receiver);
    REQUIRE(env, result);
    if (!object_like(receiver)) return status(env, napi_object_expected);
    if (!instance(receiver, "Object")) return save_borrowed(env, result, Py_None);
    return save(env, result, Ref(PyObject_GetAttrString(receiver, "_prototype")));
}

napi_status napi_get_property_names(napi_env env, napi_value object, napi_value* result) {
    return napi_get_all_property_names(
        env, object, napi_key_include_prototypes,
        static_cast<napi_key_filter>(napi_key_enumerable | napi_key_skip_symbols),
        napi_key_numbers_to_strings, result);
}

napi_status napi_get_all_property_names(napi_env env, napi_value object,
                                        napi_key_collection_mode mode, napi_key_filter filters,
                                        napi_key_conversion conversion, napi_value* result) {
    VALUE(env, object, receiver);
    REQUIRE(env, result && (mode == napi_key_include_prototypes || mode == napi_key_own_only));
    if (!instance(receiver, "Object")) return status(env, napi_object_expected);
    return save(env, result,
                Ref(PyObject_CallMethod(receiver, "_keys", "iii", mode, filters, conversion)));
}

napi_status napi_set_property(napi_env env, napi_value object, napi_value key, napi_value value) {
    VALUE(env, key, name);
    return property_set(env, object, name, value);
}

napi_status napi_get_property(napi_env env, napi_value object, napi_value key, napi_value* result) {
    VALUE(env, key, name);
    return property_get(env, object, name, result);
}

napi_status napi_has_property(napi_env env, napi_value object, napi_value key, bool* result) {
    VALUE(env, key, name);
    return property_has(env, object, name, false, result);
}

napi_status napi_has_own_property(napi_env env, napi_value object, napi_value key, bool* result) {
    VALUE(env, key, name);
    if (!PyUnicode_Check(name) && !instance(name, "Symbol")) return status(env, napi_name_expected);
    return property_has(env, object, name, true, result);
}

napi_status napi_delete_property(napi_env env, napi_value object, napi_value key, bool* result) {
    VALUE(env, key, name);
    return property_delete(env, object, name, result);
}

napi_status napi_set_named_property(napi_env env, napi_value object, const char* name,
                                    napi_value value) {
    ENTER(env);
    REQUIRE(env, name);
    Ref key(PyUnicode_FromString(name));
    return key ? property_set(env, object, key.get(), value) : failed(env);
}

napi_status napi_get_named_property(napi_env env, napi_value object, const char* name,
                                    napi_value* result) {
    ENTER(env);
    REQUIRE(env, name);
    Ref key(PyUnicode_FromString(name));
    return key ? property_get(env, object, key.get(), result) : failed(env);
}

napi_status napi_has_named_property(napi_env env, napi_value object, const char* name,
                                    bool* result) {
    ENTER(env);
    REQUIRE(env, name);
    Ref key(PyUnicode_FromString(name));
    return key ? property_has(env, object, key.get(), false, result) : failed(env);
}

napi_status napi_set_element(napi_env env, napi_value object, uint32_t index, napi_value value) {
    ENTER(env);
    Ref key(PyLong_FromUnsignedLong(index));
    return key ? property_set(env, object, key.get(), value) : failed(env);
}

napi_status napi_get_element(napi_env env, napi_value object, uint32_t index, napi_value* result) {
    ENTER(env);
    Ref key(PyLong_FromUnsignedLong(index));
    return key ? property_get(env, object, key.get(), result) : failed(env);
}

napi_status napi_has_element(napi_env env, napi_value object, uint32_t index, bool* result) {
    ENTER(env);
    Ref key(PyLong_FromUnsignedLong(index));
    return key ? property_has(env, object, key.get(), false, result) : failed(env);
}

napi_status napi_delete_element(napi_env env, napi_value object, uint32_t index, bool* result) {
    ENTER(env);
    Ref key(PyLong_FromUnsignedLong(index));
    return key ? property_delete(env, object, key.get(), result) : failed(env);
}

napi_status napi_define_properties(napi_env env, napi_value object, size_t count,
                                   const napi_property_descriptor* properties) {
    VALUE(env, object, receiver);
    REQUIRE(env, !count || properties);
    if (!instance(receiver, "Object")) return status(env, napi_object_expected);
    for (size_t i = 0; i < count; ++i) {
        auto ret = define(env, receiver, properties[i]);
        if (ret != napi_ok) return ret;
    }
    return status(env, napi_ok);
}

napi_status napi_is_array(napi_env env, napi_value value, bool* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    *result = instance(object, "Array");
    return status(env, napi_ok);
}

napi_status napi_get_array_length(napi_env env, napi_value value, uint32_t* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    if (!instance(object, "Array")) return status(env, napi_array_expected);
    auto length = PyObject_Length(object);
    if (length < 0) return failed(env);
    *result = static_cast<uint32_t>(length);
    return status(env, napi_ok);
}

napi_status napi_create_function(napi_env env, const char* name, size_t length,
                                 napi_callback callback, void* data, napi_value* result) {
    ENTER(env);
    REQUIRE(env, callback && result);
    return save(env, result, make_function(env, name, length, callback, data));
}

napi_status napi_call_function(napi_env env, napi_value recv, napi_value func, size_t argc,
                               const napi_value* argv, napi_value* result) {
    VALUE(env, recv, receiver);
    VALUE(env, func, function);
    if (!PyCallable_Check(function)) return status(env, napi_function_expected);
    Ref args = args_tuple(env, argc, argv);
    if (!args) return failed(env);
    Ref ret = call_model("_call", function, receiver, args.get());
    if (!ret) return failed(env);
    return result ? save(env, result, std::move(ret)) : status(env, napi_ok);
}

napi_status napi_new_instance(napi_env env, napi_value ctor, size_t argc, const napi_value* argv,
                              napi_value* result) {
    VALUE(env, ctor, function);
    REQUIRE(env, result);
    if (!PyCallable_Check(function)) return status(env, napi_function_expected);
    Ref args = args_tuple(env, argc, argv);
    if (!args) return failed(env);
    return save(env, result, call_model("_construct", function, args.get()));
}

napi_status napi_instanceof(napi_env env, napi_value object, napi_value ctor, bool* result) {
    VALUE(env, object, receiver);
    VALUE(env, ctor, constructor);
    REQUIRE(env, result);
    if (!PyCallable_Check(constructor)) return status(env, napi_function_expected);
    Ref ret = call_model("_instanceof", receiver, constructor);
    if (!ret) return failed(env);
    *result = ret.get() == Py_True;
    return status(env, napi_ok);
}

napi_status napi_get_cb_info(napi_env env, napi_callback_info info, size_t* argc, napi_value* argv,
                             napi_value* recv, void** data) {
    ENTER(env);
    REQUIRE(env, info && info->env == env && (!argv || argc));
    if (argc) {
        auto capacity = *argc;
        if (argv) {
            for (size_t i = 0; i < capacity; ++i) {
                argv[i] = i < info->args.size() ? info->args[i] : hold(env, undefined());
            }
        }
        *argc = info->args.size();
    }
    if (recv) *recv = info->recv;
    if (data) *data = info->data;
    return status(env, napi_ok);
}

napi_status napi_get_new_target(napi_env env, napi_callback_info info, napi_value* result) {
    ENTER(env);
    REQUIRE(env, info && info->env == env && result);
    *result = info->target;
    return status(env, napi_ok);
}

napi_status napi_define_class(napi_env env, const char* name, size_t length, napi_callback ctor,
                              void* data, size_t count, const napi_property_descriptor* properties,
                              napi_value* result) {
    ENTER(env);
    REQUIRE(env, name && ctor && result && (!count || properties));
    Ref function = make_function(env, name, length, ctor, data, true);
    if (!function) return failed(env);
    Ref prototype(PyObject_CallMethod(function.get(), "_get", "s", "prototype"));
    if (!prototype) return failed(env);
    Ref ctor_name(PyUnicode_FromString("constructor"));
    Ref ret(PyObject_CallMethod(prototype.get(), "_define", "OOOOi", ctor_name.get(),
                                function.get(), Py_None, Py_None, 5));
    if (!ret) return failed(env);
    for (size_t i = 0; i < count; ++i) {
        auto& property = properties[i];
        auto code = define(
            env, property.attributes & napi_static ? function.get() : prototype.get(), property);
        if (code != napi_ok) return code;
    }
    return save(env, result, std::move(function));
}

napi_status napi_object_freeze(napi_env env, napi_value object) {
    VALUE(env, object, receiver);
    if (!instance(receiver, "Object")) return status(env, napi_object_expected);
    Ref ret(PyObject_CallMethod(receiver, "_seal", "O", Py_True));
    return ret ? status(env, napi_ok) : failed(env);
}

napi_status napi_object_seal(napi_env env, napi_value object) {
    VALUE(env, object, receiver);
    if (!instance(receiver, "Object")) return status(env, napi_object_expected);
    Ref ret(PyObject_CallMethod(receiver, "_seal", "O", Py_False));
    return ret ? status(env, napi_ok) : failed(env);
}
