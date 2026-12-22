//! Resolve installed npm packages and discover native bindings without executing JS.

use object::{Architecture, BinaryFormat, Object, ObjectSymbol};
use pyo3_ffi::*;
use rayon::prelude::*;
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};
use std::ffi::{CStr, CString};
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

#[derive(Debug)]
enum Error {
    Missing(String),
    Ambiguous(String),
    Invalid(String),
}

fn valid_module(name: &str) -> bool {
    let parts: Vec<_> = name.split('/').collect();
    let valid = |part: &str| {
        !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':', '\0'])
    };
    match parts.as_slice() {
        [name] => valid(name) && !name.starts_with('@'),
        [scope, name] => scope.starts_with('@') && scope.len() > 1 && valid(scope) && valid(name),
        _ => false,
    }
}

/// Resolve from the importing package's physical directory, including pnpm symlinks.
fn package(name: &str, cwd: &Path) -> Option<PathBuf> {
    if !valid_module(name) {
        return None;
    }
    cwd.ancestors()
        .map(|dir| dir.join("node_modules").join(name))
        .find_map(|dir| {
            if dir.join("package.json").is_file() {
                dir.canonicalize().ok()
            } else {
                None
            }
        })
}

fn manifest(dir: &Path) -> Value {
    fs::read(dir.join("package.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}

fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        other => other,
    }
}

fn libc_name() -> &'static str {
    if cfg!(target_env = "musl") {
        "musl"
    } else {
        "glibc"
    }
}

fn constraint(value: &Value, current: &str) -> bool {
    let Some(items) = value.as_array() else {
        return true;
    };
    let items: Vec<_> = items.iter().filter_map(Value::as_str).collect();
    !items
        .iter()
        .any(|item| item.strip_prefix('!') == Some(current))
        && (items.iter().all(|item| item.starts_with('!')) || items.contains(&current))
}

fn compatible(meta: &Value) -> bool {
    constraint(&meta["os"], platform())
        && constraint(&meta["cpu"], arch())
        && (platform() != "linux" || constraint(&meta["libc"], libc_name()))
}

/// Reject incompatible object formats and architectures before loading any code.
fn compatible_binary(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let Ok(file) = object::File::parse(bytes.as_slice()) else {
        return false;
    };
    let format = match platform() {
        "darwin" => BinaryFormat::MachO,
        "win32" => BinaryFormat::Pe,
        _ => BinaryFormat::Elf,
    };
    let architecture = match arch() {
        "x64" => Architecture::X86_64,
        "arm64" => Architecture::Aarch64,
        "ia32" => Architecture::I386,
        "arm" => Architecture::Arm,
        _ => return false,
    };
    if file.format() != format || file.architecture() != architecture {
        return false;
    }
    let registration = |name: &str| {
        matches!(
            name.trim_start_matches('_'),
            "napi_register_module_v1" | "napi_module_register"
        )
    };
    file.exports()
        .unwrap_or_default()
        .iter()
        .any(|symbol| std::str::from_utf8(symbol.name()).is_ok_and(registration))
        || file
            .imports()
            .unwrap_or_default()
            .iter()
            .any(|symbol| std::str::from_utf8(symbol.name()).is_ok_and(registration))
        || file
            .dynamic_symbols()
            .any(|symbol| symbol.name().is_ok_and(registration))
}

/// Walk package-local directories in parallel, without entering dependency trees
/// or following directory symlinks.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries
        .into_par_iter()
        .flat_map_iter(|entry| {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                return Vec::new();
            };
            if kind.is_dir() && entry.file_name() != "node_modules" && entry.file_name() != ".git" {
                walk(&path)
            } else if path.extension().is_some_and(|ext| ext == "node") && path.is_file() {
                vec![path]
            } else {
                Vec::new()
            }
        })
        .collect()
}

fn matches_name(path: &Path, name: &str) -> bool {
    let name = name.strip_suffix(".node").unwrap_or(name);
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| {
            stem == name
                || stem
                    .strip_prefix(name)
                    .is_some_and(|tail| tail.starts_with('.'))
        })
}

fn rank(path: &Path, root: &Path, meta: &Value) -> u8 {
    let relative = path.strip_prefix(root).unwrap_or(path);
    if meta["main"]
        .as_str()
        .is_some_and(|main| root.join(main) == path)
    {
        return 0;
    }
    let text = relative.to_string_lossy();
    if text.contains("build/Release") || text.contains("build\\Release") {
        1
    } else if text.contains("Debug") {
        3
    } else {
        2
    }
}

fn local(dir: &Path, meta: &Value, name: Option<&str>) -> Vec<PathBuf> {
    let name = name
        .or_else(|| meta["napi"]["binaryName"].as_str())
        .or_else(|| meta["binary"]["module_name"].as_str());
    let mut paths: Vec<_> = walk(dir)
        .into_par_iter()
        .filter(|path| {
            if name.is_some_and(|name| !matches_name(path, name)) {
                return false;
            }
            let text = path.strip_prefix(dir).unwrap_or(path).to_string_lossy();
            if platform() == "linux" {
                if libc_name() == "musl" && (text.contains("-gnu") || text.contains("-glibc")) {
                    return false;
                }
                if libc_name() == "glibc" && text.contains("-musl") {
                    return false;
                }
            }
            compatible_binary(path)
        })
        .filter_map(|path| path.canonicalize().ok())
        .collect();
    paths.sort();
    paths.dedup();
    if let Some(best) = paths.iter().map(|path| rank(path, dir, meta)).min() {
        paths.retain(|path| rank(path, dir, meta) == best);
    }
    paths
}

fn choose(paths: BTreeSet<PathBuf>) -> Result<Option<PathBuf>, Error> {
    if paths.len() > 1 {
        return Err(Error::Ambiguous(format!(
            "Multiple compatible bindings: {:?}",
            paths
        )));
    }
    Ok(paths.into_iter().next())
}

fn dependencies(meta: &Value, key: &str) -> Vec<String> {
    meta[key]
        .as_object()
        .map(|items| items.keys().cloned().collect())
        .unwrap_or_default()
}

fn resolve(module: &str, cwd: &Path, name: Option<&str>) -> Result<PathBuf, Error> {
    if !valid_module(module)
        || name.is_some_and(|name| name.is_empty() || name.contains(['/', '\\', '\0']))
    {
        return Err(Error::Invalid("Invalid module or binding name".into()));
    }
    let root = package(module, cwd).ok_or_else(|| {
        Error::Missing(format!(
            "Cannot resolve npm package {module} from {}",
            cwd.display()
        ))
    })?;
    let mut visited = HashSet::new();
    let mut level = vec![root];
    while !level.is_empty() {
        level.retain(|dir| visited.insert(dir.clone()));
        let packages: Vec<_> = level
            .into_par_iter()
            .filter_map(|dir| {
                let meta = manifest(&dir);
                compatible(&meta).then_some((dir, meta))
            })
            .collect();
        let paths: BTreeSet<_> = packages
            .par_iter()
            .flat_map_iter(|(dir, meta)| local(dir, meta, name))
            .collect();
        if let Some(path) = choose(paths)? {
            return Ok(path);
        }
        let optional: Vec<_> = packages
            .iter()
            .flat_map(|(dir, meta)| {
                dependencies(meta, "optionalDependencies")
                    .into_iter()
                    .filter_map(|dep| package(&dep, dir))
            })
            .filter(|dir| !visited.contains(dir))
            .collect();
        let paths: BTreeSet<_> = optional
            .par_iter()
            .flat_map_iter(|dir| {
                let meta = manifest(dir);
                if compatible(&meta) {
                    local(dir, &meta, name)
                } else {
                    Vec::new()
                }
            })
            .collect();
        if let Some(path) = choose(paths)? {
            return Ok(path);
        }
        level = optional;
        for (dir, meta) in packages {
            level.extend(
                dependencies(&meta, "dependencies")
                    .into_iter()
                    .filter_map(|dep| package(&dep, &dir)),
            );
        }
    }
    Err(Error::Missing(format!(
        "No compatible Node-API binding found for {module}"
    )))
}

unsafe fn string(value: *mut PyObject) -> Option<String> {
    let ptr = PyUnicode_AsUTF8(value);
    if ptr.is_null() {
        return None;
    }
    Some(CStr::from_ptr(ptr).to_string_lossy().into_owned())
}

/// Python entry point. All filesystem work runs without the GIL.
pub unsafe extern "C" fn find_binding(_: *mut PyObject, args: *mut PyObject) -> *mut PyObject {
    if PyTuple_Size(args) != 3 {
        PyErr_SetString(
            PyExc_TypeError,
            c"Expected module, cwd and binding_name".as_ptr(),
        );
        return null_mut();
    }
    let Some(module) = string(PyTuple_GetItem(args, 0)) else {
        return null_mut();
    };
    let Some(cwd) = string(PyTuple_GetItem(args, 1)) else {
        return null_mut();
    };
    let name = PyTuple_GetItem(args, 2);
    let name = if name == Py_None() {
        None
    } else {
        let Some(name) = string(name) else {
            return null_mut();
        };
        Some(name)
    };
    let result = crate::runtime::without_gil(|| resolve(&module, Path::new(&cwd), name.as_deref()));
    match result {
        Ok(path) => {
            let path = path.to_string_lossy();
            PyUnicode_FromStringAndSize(path.as_ptr().cast(), path.len() as _)
        }
        Err(error) => {
            let (kind, message) = match error {
                Error::Missing(message) => (PyExc_FileNotFoundError, message),
                Error::Ambiguous(message) => (PyExc_ImportError, message),
                Error::Invalid(message) => (PyExc_ValueError, message),
            };
            let message = CString::new(message)
                .unwrap_or_else(|_| CString::new("Binding resolution failed").unwrap());
            PyErr_SetString(kind, message.as_ptr());
            null_mut()
        }
    }
}

/// Resolve a package directory for the Python module loader.
pub unsafe extern "C" fn resolve_package(_: *mut PyObject, args: *mut PyObject) -> *mut PyObject {
    if PyTuple_Size(args) != 2 {
        PyErr_SetString(PyExc_TypeError, c"Expected module and cwd".as_ptr());
        return null_mut();
    }
    let Some(module) = string(PyTuple_GetItem(args, 0)) else {
        return null_mut();
    };
    let Some(cwd) = string(PyTuple_GetItem(args, 1)) else {
        return null_mut();
    };
    if !valid_module(&module) {
        PyErr_SetString(PyExc_ValueError, c"Invalid npm package name".as_ptr());
        return null_mut();
    }
    match package(&module, Path::new(&cwd)) {
        Some(path) => {
            let path = path.to_string_lossy();
            PyUnicode_FromStringAndSize(path.as_ptr().cast(), path.len() as _)
        }
        None => {
            PyErr_SetString(
                PyExc_ModuleNotFoundError,
                c"Cannot resolve npm package".as_ptr(),
            );
            null_mut()
        }
    }
}
