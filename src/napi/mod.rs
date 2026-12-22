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
macro_rules! enter {
    ($env:expr) => {
        require!($env, entered($env));
    };
}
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
