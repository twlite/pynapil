use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=vendor/node-api");
    println!("cargo:rerun-if-changed=vendor/libuv");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let header = std::fs::read_to_string("vendor/libuv/include/uv.h").unwrap();
    let errors = header
        .split_once("#define UV_ERRNO_MAP(XX)")
        .unwrap()
        .1
        .split_once("#define UV_HANDLE_TYPE_MAP")
        .unwrap()
        .0;
    let mut entries = String::from("&[\n");
    for line in errors.lines() {
        if let Some(entry) = line
            .trim()
            .strip_prefix("XX(")
            .and_then(|s| s.split_once(", "))
        {
            let message = entry.1.trim_end_matches('\\').trim().trim_end_matches(')');
            entries.push_str(&format!(
                "(UV_{}, c\"{}\", c{}),\n",
                entry.0, entry.0, message
            ));
        }
    }
    entries.push_str("]\n");
    std::fs::write(out.join("errors.rs"), entries).unwrap();
    bindgen::Builder::default()
        .header_contents(
            "bindings.h",
            "#define NAPI_VERSION 10\n#include <node_api.h>\n#include <uv.h>\n",
        )
        .clang_args(["-Ivendor/node-api", "-Ivendor/libuv/include"])
        .allowlist_type("napi_.*|node_api_.*|uv_.*")
        .allowlist_var("napi_.*|NAPI_.*|UV_.*")
        .ignore_functions()
        .prepend_enum_name(false)
        .layout_tests(false)
        .derive_debug(false)
        .generate_comments(false)
        .generate()
        .expect("generate ABI bindings")
        .write_to_file(out.join("bindings.rs"))
        .expect("write ABI bindings");
}
