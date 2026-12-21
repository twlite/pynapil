#include "runtime.hpp"

using namespace pineapple;

namespace {

struct Wrapped {
    void* data;
    Ref finalizer;
};

void destroy_wrap(PyObject* capsule) {
    delete static_cast<Wrapped*>(PyCapsule_GetPointer(capsule, "pineapple.wrap"));
}

Wrapped* unwrap(PyObject* object, Ref& capsule) {
    capsule = Ref(PyObject_GetAttrString(object, "_napi_wrap"));
    if (!capsule) {
        PyErr_Clear();
        return nullptr;
    }
    return static_cast<Wrapped*>(PyCapsule_GetPointer(capsule.get(), "pineapple.wrap"));
}

void destroy_external(PyObject* capsule) {
    delete static_cast<void**>(PyCapsule_GetPointer(capsule, "pineapple.external"));
}

napi_status open_scope(napi_env env, Scope** result, bool escapable) {
    ENTER(env);
    REQUIRE(env, result);
    auto scope = std::make_unique<Scope>();
    scope->escapable = escapable;
    *result = scope.get();
    env->scopes.push_back(std::move(scope));
    return status(env, napi_ok);
}

napi_status close_scope(napi_env env, Scope* scope, bool escapable) {
    ENTER(env);
    REQUIRE(env, scope);
    if (env->scopes.back().get() != scope || scope->implicit || scope->escapable != escapable)
        return status(env, napi_handle_scope_mismatch);
    close_top_scope(env);
    return status(env, napi_ok);
}

PyObject* ref_value(napi_ref ref) {
    if (ref->strong) return ref->strong.get();
    if (!ref->weak) return nullptr;
    auto value = PyWeakref_GetObject(ref->weak.get());
    return value == Py_None ? nullptr : value;
}

void destroy_tag(PyObject* capsule) {
    delete static_cast<napi_type_tag*>(PyCapsule_GetPointer(capsule, "pineapple.type_tag"));
}

} // namespace

napi_status napi_open_handle_scope(napi_env env, napi_handle_scope* result) {
    REQUIRE(env, result);
    Scope* scope = nullptr;
    auto ret = open_scope(env, &scope, false);
    if (ret == napi_ok) *result = reinterpret_cast<napi_handle_scope>(scope);
    return ret;
}

napi_status napi_close_handle_scope(napi_env env, napi_handle_scope scope) {
    return close_scope(env, reinterpret_cast<Scope*>(scope), false);
}

napi_status napi_open_escapable_handle_scope(napi_env env, napi_escapable_handle_scope* result) {
    REQUIRE(env, result);
    Scope* scope = nullptr;
    auto ret = open_scope(env, &scope, true);
    if (ret == napi_ok) *result = reinterpret_cast<napi_escapable_handle_scope>(scope);
    return ret;
}

napi_status napi_close_escapable_handle_scope(napi_env env, napi_escapable_handle_scope scope) {
    return close_scope(env, reinterpret_cast<Scope*>(scope), true);
}

napi_status napi_escape_handle(napi_env env, napi_escapable_handle_scope scope, napi_value value,
                               napi_value* result) {
    VALUE(env, value, object);
    REQUIRE(env, scope && result && env->scopes.size() >= 2);
    auto current = reinterpret_cast<Scope*>(scope);
    if (env->scopes.back().get() != current || !current->escapable)
        return status(env, napi_handle_scope_mismatch);
    if (current->escaped) return status(env, napi_escape_called_twice);
    *result = hold_in(env, env->scopes[env->scopes.size() - 2].get(), object);
    current->escaped = true;
    return status(env, napi_ok);
}

napi_status napi_create_reference(napi_env env, napi_value value, uint32_t count,
                                  napi_ref* result) {
    VALUE(env, value, object);
    REQUIRE(env, result);
    auto ref = std::make_unique<napi_ref__>();
    ref->env = env;
    ref->count = count;
    ref->weak = Ref(PyWeakref_NewRef(object, nullptr));
    if (!ref->weak) {
        PyErr_Clear();
        if (env->api_version < 10) return status(env, napi_invalid_arg);
    }
    if (count) ref->strong = Ref::borrow(object);
    *result = ref.release();
    return status(env, napi_ok);
}

napi_status napi_delete_reference(napi_env env, napi_ref ref) {
    REQUIRE(env, env && ref && ref->env == env && env->owner == std::this_thread::get_id());
    delete ref;
    return status(env, napi_ok);
}

napi_status napi_reference_ref(napi_env env, napi_ref ref, uint32_t* result) {
    ENTER(env);
    REQUIRE(env, ref && ref->env == env && ref->count != UINT32_MAX);
    if (!ref->count) {
        auto value = ref_value(ref);
        if (!value) return status(env, napi_generic_failure);
        ref->strong = Ref::borrow(value);
    }
    ++ref->count;
    if (result) *result = ref->count;
    return status(env, napi_ok);
}

napi_status napi_reference_unref(napi_env env, napi_ref ref, uint32_t* result) {
    ENTER(env);
    REQUIRE(env, ref && ref->env == env && ref->count > 0);
    --ref->count;
    if (!ref->count) ref->strong = Ref();
    if (result) *result = ref->count;
    return status(env, napi_ok);
}

napi_status napi_get_reference_value(napi_env env, napi_ref ref, napi_value* result) {
    ENTER(env);
    REQUIRE(env, ref && ref->env == env && result);
    auto value = ref_value(ref);
    *result = value ? hold(env, value) : nullptr;
    return status(env, napi_ok);
}

napi_status napi_wrap(napi_env env, napi_value object, void* data, napi_finalize cb, void* hint,
                      napi_ref* result) {
    VALUE(env, object, receiver);
    if (!instance(receiver, "Object")) return status(env, napi_object_expected);
    Ref previous;
    if (unwrap(receiver, previous)) return status(env, napi_invalid_arg);
    auto wrapped = std::make_unique<Wrapped>();
    wrapped->data = data;
    auto ret = attach_finalizer(env, receiver, data, cb, hint, &wrapped->finalizer);
    if (ret != napi_ok) return ret;
    Ref capsule(PyCapsule_New(wrapped.get(), "pineapple.wrap", destroy_wrap));
    if (!capsule) return failed(env);
    wrapped.release();
    if (PyObject_SetAttrString(receiver, "_napi_wrap", capsule.get()) < 0) return failed(env);
    return result ? napi_create_reference(env, object, 0, result) : status(env, napi_ok);
}

napi_status napi_unwrap(napi_env env, napi_value object, void** result) {
    VALUE(env, object, receiver);
    REQUIRE(env, result);
    Ref capsule;
    auto wrapped = unwrap(receiver, capsule);
    REQUIRE(env, wrapped);
    *result = wrapped->data;
    return status(env, napi_ok);
}

napi_status napi_remove_wrap(napi_env env, napi_value object, void** result) {
    VALUE(env, object, receiver);
    REQUIRE(env, result);
    Ref capsule;
    auto wrapped = unwrap(receiver, capsule);
    REQUIRE(env, wrapped);
    if (wrapped->finalizer) {
        Ref detached(PyObject_CallMethod(wrapped->finalizer.get(), "detach", nullptr));
        if (!detached) return failed(env);
    }
    *result = wrapped->data;
    if (PyObject_DelAttrString(receiver, "_napi_wrap") < 0) return failed(env);
    return status(env, napi_ok);
}

napi_status napi_create_external(napi_env env, void* data, napi_finalize cb, void* hint,
                                 napi_value* result) {
    ENTER(env);
    REQUIRE(env, result);
    auto pointer = std::make_unique<void*>(data);
    Ref capsule(PyCapsule_New(pointer.get(), "pineapple.external", destroy_external));
    if (!capsule) return failed(env);
    pointer.release();
    Ref object = make("_External", capsule.get());
    if (!object) return failed(env);
    auto ret = attach_finalizer(env, object.get(), data, cb, hint);
    if (ret != napi_ok) return ret;
    return save(env, result, std::move(object));
}

napi_status napi_get_value_external(napi_env env, napi_value value, void** result) {
    VALUE(env, value, object);
    REQUIRE(env, result && instance(object, "_External"));
    Ref capsule(PyObject_GetAttrString(object, "_capsule"));
    if (!capsule) return failed(env);
    auto pointer = static_cast<void**>(PyCapsule_GetPointer(capsule.get(), "pineapple.external"));
    if (!pointer) return failed(env);
    *result = *pointer;
    return status(env, napi_ok);
}

napi_status napi_add_finalizer(napi_env env, napi_value object, void* data, napi_finalize cb,
                               void* hint, napi_ref* result) {
    VALUE(env, object, receiver);
    REQUIRE(env, cb);
    auto ret = attach_finalizer(env, receiver, data, cb, hint);
    if (ret != napi_ok) return ret;
    return result ? napi_create_reference(env, object, 0, result) : status(env, napi_ok);
}

napi_status napi_type_tag_object(napi_env env, napi_value value, const napi_type_tag* tag) {
    VALUE(env, value, object);
    REQUIRE(env, tag && object_like(object));
    if (PyObject_HasAttrString(object, "_napi_type_tag")) return status(env, napi_invalid_arg);
    auto copy = std::make_unique<napi_type_tag>(*tag);
    Ref capsule(PyCapsule_New(copy.get(), "pineapple.type_tag", destroy_tag));
    if (!capsule) return failed(env);
    copy.release();
    if (PyObject_SetAttrString(object, "_napi_type_tag", capsule.get()) < 0) return failed(env);
    return status(env, napi_ok);
}

napi_status napi_check_object_type_tag(napi_env env, napi_value value, const napi_type_tag* tag,
                                       bool* result) {
    VALUE(env, value, object);
    REQUIRE(env, tag && result);
    Ref capsule(PyObject_GetAttrString(object, "_napi_type_tag"));
    if (!capsule) {
        PyErr_Clear();
        *result = false;
    } else {
        auto stored =
            static_cast<napi_type_tag*>(PyCapsule_GetPointer(capsule.get(), "pineapple.type_tag"));
        if (!stored) return failed(env);
        *result = stored->lower == tag->lower && stored->upper == tag->upper;
    }
    return status(env, napi_ok);
}

napi_status napi_set_instance_data(napi_env env, void* data, napi_finalize cb, void* hint) {
    REQUIRE(env, env && env->owner == std::this_thread::get_id());
    env->instance_data = data;
    env->instance_finalizer = cb;
    env->instance_hint = hint;
    return status(env, napi_ok);
}

napi_status napi_get_instance_data(napi_env env, void** result) {
    REQUIRE(env, env && result);
    *result = env->instance_data;
    return status(env, napi_ok);
}

napi_status napi_add_env_cleanup_hook(napi_env env, napi_cleanup_hook callback, void* data) {
    REQUIRE(env, env && callback && env->owner == std::this_thread::get_id());
    auto found = std::find_if(env->cleanup.begin(), env->cleanup.end(), [&](const Cleanup& hook) {
        return hook.callback == callback && hook.data == data;
    });
    REQUIRE(env, found == env->cleanup.end());
    env->cleanup.push_back({callback, data});
    return status(env, napi_ok);
}

napi_status napi_remove_env_cleanup_hook(napi_env env, napi_cleanup_hook callback, void* data) {
    REQUIRE(env, env && callback && env->owner == std::this_thread::get_id());
    auto found = std::find_if(env->cleanup.begin(), env->cleanup.end(), [&](const Cleanup& hook) {
        return hook.callback == callback && hook.data == data;
    });
    REQUIRE(env, found != env->cleanup.end());
    env->cleanup.erase(found);
    return status(env, napi_ok);
}
