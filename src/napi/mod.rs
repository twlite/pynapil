/// Defines an unmangled C ABI entry point matching the upstream Node-API signature.
macro_rules! export {
    (fn $name:ident($($arg:ident : $ty:ty),* $(,)?) -> $ret:ty $body:block) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name($($arg: $ty),*) -> $ret $body
    };
}
macro_rules! require {
    ($env:expr, $condition:expr) => {
        if !($condition) {
            return status($env, napi_invalid_arg);
        }
    };
}
/// Checks that the environment has an active owner-thread scope.
macro_rules! enter {
    ($env:expr) => {
        require!($env, entered($env));
    };
}
/// Resolves a handle and rejects invalid or expired values.
macro_rules! value {
    ($env:expr, $handle:expr, $name:ident) => {
        let $name = get($env, $handle);
        require!($env, !$name.is_null());
    };
}

pub mod async_work;
pub mod lifecycle;
pub mod memory;
pub mod objects;
pub mod values;
