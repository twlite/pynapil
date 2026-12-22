#![allow(unsafe_op_in_unsafe_fn, clippy::missing_safety_doc)]

#[allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    dead_code
)]
mod abi {
    include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
}

mod loader;
#[cfg(windows)]
mod loader_windows;
mod napi;
mod resolver;
mod runtime;
mod uv;
