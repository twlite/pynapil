use libloading::Library;
use std::ffi::CStr;

#[cfg(unix)]
pub unsafe fn open(path: &CStr) -> Result<Library, String> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::OsStr::from_bytes(path.to_bytes());
    libloading::os::unix::Library::open(Some(path), libc::RTLD_NOW | libc::RTLD_LOCAL)
        .map(Into::into)
        .map_err(|err| format!("Cannot load {}: {err}", path.to_string_lossy()))
}

#[cfg(windows)]
pub unsafe fn open(path: &CStr) -> Result<Library, String> {
    super::loader_windows::open(path)
}
