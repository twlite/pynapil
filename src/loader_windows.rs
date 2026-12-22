use libloading::{Library, os::windows::Library as WindowsLibrary};
use std::collections::HashSet;
use std::ffi::{CStr, OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{LazyLock, Mutex};
use windows_sys::Win32::{
    Foundation::{ERROR_BAD_EXE_FORMAT, FARPROC, HMODULE, SetLastError},
    System::{
        LibraryLoader::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
            GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
            GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        },
        Memory::{PAGE_READWRITE, VirtualProtect},
    },
};

unsafe fn host_module() -> HMODULE {
    let mut module = null_mut();
    GetModuleHandleExW(
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        crate::runtime::PyInit__native as *const u16,
        &mut module,
    );
    module
}

// The hook is installed only in the loaded addon's import table. Python's
// executable and every other DLL retain their original symbol resolution.
unsafe extern "system" fn resolve(module: HMODULE, symbol: *const u8) -> FARPROC {
    if symbol as usize > u16::MAX as usize {
        let name = CStr::from_ptr(symbol.cast()).to_bytes();
        if name == b"napi_register_module_v1" && GetProcAddress(module, symbol).is_some() {
            if patch_nested_addon(module).is_err() {
                SetLastError(ERROR_BAD_EXE_FORMAT);
                return None;
            }
        }
        if module == GetModuleHandleW(null())
            && (name.starts_with(b"napi_")
                || name.starts_with(b"node_api_")
                || name.starts_with(b"uv_"))
        {
            return GetProcAddress(host_module(), symbol);
        }
    }
    GetProcAddress(module, symbol)
}

static NESTED_ADDONS: LazyLock<Mutex<HashSet<usize>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// Redirects a nested addon's imports before its caller invokes the registration export.
/// Only images exporting the Node-API initializer reach this path. Pinning keeps
/// native functions valid even when the outer addon releases its library handle.
///
/// # Safety
/// The module must remain mapped and export a Node-API registration function.
unsafe fn patch_nested_addon(module: HMODULE) -> Result<(), String> {
    let mut patched = NESTED_ADDONS.lock().unwrap();
    if patched.contains(&(module as usize)) {
        return Ok(());
    }
    let mut filename = vec![0u16; 32768];
    let length = GetModuleFileNameW(module, filename.as_mut_ptr(), filename.len() as u32) as usize;
    if length == 0 || length >= filename.len() {
        return Err("Cannot resolve the nested addon path".into());
    }
    let filename = OsString::from_wide(&filename[..length]);
    let file = std::fs::read(filename).map_err(|err| err.to_string())?;
    let image = Image::new(module, &file)?;
    image.patch_imports()?;
    image.patch_delay_imports()?;

    let mut retained = null_mut();
    if GetModuleHandleExW(
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
        module.cast(),
        &mut retained,
    ) == 0
    {
        return Err("Cannot retain the nested addon library".into());
    }
    patched.insert(module as usize);
    Ok(())
}

struct Image {
    base: *mut u8,
    size: usize,
    directories: usize,
    directory_count: usize,
    pointer_size: usize,
}

impl Image {
    unsafe fn new(module: HMODULE, file: &[u8]) -> Result<Self, String> {
        fn word(bytes: &[u8], pos: usize) -> Option<u16> {
            Some(u16::from_le_bytes(
                bytes.get(pos..pos.checked_add(2)?)?.try_into().ok()?,
            ))
        }

        fn dword(bytes: &[u8], pos: usize) -> Option<u32> {
            Some(u32::from_le_bytes(
                bytes.get(pos..pos.checked_add(4)?)?.try_into().ok()?,
            ))
        }
        let parse = || -> Option<Self> {
            if file.get(..2)? != b"MZ" {
                return None;
            }
            let nt = dword(file, 0x3c)? as usize;
            if file.get(nt..nt.checked_add(4)?)? != b"PE\0\0" {
                return None;
            }
            let opt = nt.checked_add(24)?;
            let (pointer_size, directories, count) = match word(file, opt)? {
                0x10b => (4, opt + 96, opt + 92),
                0x20b => (8, opt + 112, opt + 108),
                _ => return None,
            };
            if pointer_size != std::mem::size_of::<usize>() {
                return None;
            }
            let size = dword(file, opt + 56)? as usize;
            let directory_count = dword(file, count)? as usize;
            if size < opt + 112 || directories.checked_add(directory_count.checked_mul(8)?)? > size
            {
                return None;
            }
            Some(Self {
                base: module.cast(),
                size,
                directories,
                directory_count,
                pointer_size,
            })
        };
        parse().ok_or_else(|| "Invalid or incompatible PE image".into())
    }

    fn region(&self, rva: usize, size: usize) -> Result<*mut u8, String> {
        if rva.checked_add(size).is_none_or(|end| end > self.size) {
            return Err("PE import table is outside the image".into());
        }
        Ok(unsafe { self.base.add(rva) })
    }

    unsafe fn u32(&self, rva: usize) -> Result<u32, String> {
        Ok(self.region(rva, 4)?.cast::<u32>().read_unaligned())
    }

    unsafe fn address(&self, rva: usize) -> Result<usize, String> {
        Ok(self
            .region(rva, self.pointer_size)?
            .cast::<usize>()
            .read_unaligned())
    }

    unsafe fn name(&self, rva: usize) -> Result<&CStr, String> {
        let start = self.region(rva, 1)?;
        let bytes = std::slice::from_raw_parts(start, self.size - rva);
        let length = bytes
            .iter()
            .position(|byte| *byte == 0)
            .ok_or("Unterminated PE import name")?;
        CStr::from_bytes_with_nul(&bytes[..=length]).map_err(|e| e.to_string())
    }

    unsafe fn directory(&self, index: usize) -> Result<Option<(usize, usize)>, String> {
        if index >= self.directory_count {
            return Ok(None);
        }
        let rva = self.u32(self.directories + index * 8)? as usize;
        let size = self.u32(self.directories + index * 8 + 4)? as usize;
        if rva == 0 || size == 0 {
            return Ok(None);
        }
        self.region(rva, size)?;
        Ok(Some((rva, size)))
    }

    unsafe fn replace(&self, rva: usize, value: usize) -> Result<(), String> {
        let ptr = self.region(rva, self.pointer_size)?.cast::<usize>();
        let mut previous = 0;
        if VirtualProtect(
            ptr.cast::<c_void>(),
            self.pointer_size,
            PAGE_READWRITE,
            &mut previous,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        ptr.write_unaligned(value);
        let mut ignored = 0;
        if VirtualProtect(
            ptr.cast::<c_void>(),
            self.pointer_size,
            previous,
            &mut ignored,
        ) == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }

    unsafe fn patch_imports(&self) -> Result<(), String> {
        let Some((rva, size)) = self.directory(1)? else {
            return Ok(());
        };
        for descriptor in (rva..rva + size).step_by(20).take(size / 20) {
            let lookup = self.u32(descriptor)? as usize;
            let name = self.u32(descriptor + 12)? as usize;
            let iat = self.u32(descriptor + 16)? as usize;
            if name == 0 {
                break;
            }
            if lookup == 0 || iat == 0 {
                continue;
            }
            let dll = self.name(name)?.to_bytes().to_ascii_lowercase();
            if !dll.starts_with(b"kernel32")
                && !dll.starts_with(b"kernelbase")
                && !dll.starts_with(b"api-ms-win-core-libraryloader")
            {
                continue;
            }
            let mut offset = 0;
            loop {
                let item = self.address(lookup + offset)?;
                if item == 0 {
                    break;
                }
                let ordinal = 1usize << (self.pointer_size * 8 - 1);
                if item & ordinal == 0 && self.name(item + 2)?.to_bytes() == b"GetProcAddress" {
                    self.replace(iat + offset, resolve as *const () as usize)?;
                }
                offset += self.pointer_size;
            }
        }
        Ok(())
    }

    unsafe fn patch_delay_imports(&self) -> Result<(), String> {
        let Some((rva, size)) = self.directory(13)? else {
            return Ok(());
        };
        let host = host_module();
        if host.is_null() {
            return Err("Cannot find the Pynapil native module".into());
        }
        for descriptor in (rva..rva + size).step_by(32).take(size / 32) {
            let flags = self.u32(descriptor)?;
            let name = self.u32(descriptor + 4)? as usize;
            if name == 0 {
                break;
            }
            if flags & 1 == 0 {
                return Err("Legacy VA-based delay imports are not supported".into());
            }
            let dll = self.name(name)?.to_bytes().to_ascii_lowercase();
            if ![b"node.exe".as_slice(), b"node.dll", b"libnode.dll"].contains(&dll.as_slice()) {
                continue;
            }
            let iat = self.u32(descriptor + 12)? as usize;
            let lookup = self.u32(descriptor + 16)? as usize;
            if lookup == 0 || iat == 0 {
                return Err("Invalid Node-API delay import table".into());
            }
            let mut offset = 0;
            loop {
                let item = self.address(lookup + offset)?;
                if item == 0 {
                    break;
                }
                let ordinal = 1usize << (self.pointer_size * 8 - 1);
                if item & ordinal != 0 {
                    return Err("Node-API ordinal imports are not supported".into());
                }
                let symbol = self.name(item + 2)?;
                let Some(proc) = GetProcAddress(host, symbol.as_ptr().cast()) else {
                    return Err(format!(
                        "Unsupported native import: {}",
                        symbol.to_string_lossy()
                    ));
                };
                self.replace(iat + offset, proc as usize)?;
                offset += self.pointer_size;
            }
        }
        Ok(())
    }
}

/// Loads a Windows addon using the host's Node-API symbol resolution.
///
/// # Safety
/// The caller must trust the native library and uphold its initialization and lifetime contracts.
pub unsafe fn open(filename: &CStr) -> Result<Library, String> {
    let path = Path::new(filename.to_str().map_err(|err| err.to_string())?);
    let file = std::fs::read(path).map_err(|err| err.to_string())?;
    let library = WindowsLibrary::load_with_flags(
        path,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
    )
    .map_err(|err| format!("Cannot load {}: {err}", path.display()))?;
    let raw = library.into_raw();
    let library = WindowsLibrary::from_raw(raw);
    let image = Image::new(raw as HMODULE, &file)?;
    image.patch_imports()?;
    image.patch_delay_imports()?;
    Ok(library.into())
}
