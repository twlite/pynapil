use super::*;
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_TIMEOUT, GetLastError, HANDLE,
    },
    Networking::WinSock::*,
    System::Threading::*,
};

export!(
    fn uv_translate_sys_error(error: i32) -> i32 {
        if error <= 0 {
            return error;
        }
        match error {
            2 | 3 | 123 | 161 => UV_ENOENT,
            5 | 1314 | 10013 => UV_EACCES,
            6 | 10009 => UV_EBADF,
            8 | 14 => UV_ENOMEM,
            32 | 33 | 170 => UV_EBUSY,
            80 | 183 => UV_EEXIST,
            87 | 10022 => UV_EINVAL,
            109 | 232 | 233 => UV_EPIPE,
            112 => UV_ENOSPC,
            145 => UV_ENOTEMPTY,
            206 => UV_ENAMETOOLONG,
            995 => UV_ECANCELED,
            10004 => UV_EINTR,
            10035 => UV_EAGAIN,
            10036 => UV_EAGAIN,
            10048 => UV_EADDRINUSE,
            10049 => UV_EADDRNOTAVAIL,
            10050 => UV_ENETDOWN,
            10051 => UV_ENETUNREACH,
            10053 => UV_ECONNABORTED,
            10054 => UV_ECONNRESET,
            10057 => UV_ENOTCONN,
            10060 | 1460 => UV_ETIMEDOUT,
            10061 => UV_ECONNREFUSED,
            10065 => UV_EHOSTUNREACH,
            _ => UV_UNKNOWN,
        }
    }
);

pub unsafe fn poll_init(fd: usize) -> i32 {
    if fd == usize::MAX {
        return UV_EBADF;
    }
    let mut nonblocking = 1;
    if ioctlsocket(fd, FIONBIO as i32, &mut nonblocking) != 0 {
        uv_translate_sys_error(WSAGetLastError())
    } else {
        0
    }
}

pub unsafe fn poll_fd(fd: usize, events: i32) -> Option<(i32, i32)> {
    let mut requested = 0;
    if events & UV_READABLE as i32 != 0 {
        requested |= POLLRDNORM;
    }
    if events & UV_WRITABLE as i32 != 0 {
        requested |= POLLWRNORM;
    }
    if events & UV_PRIORITIZED as i32 != 0 {
        requested |= POLLRDBAND;
    }
    let mut fd = WSAPOLLFD {
        fd,
        events: requested,
        revents: 0,
    };
    let result = WSAPoll(&mut fd, 1, 0);
    if result == 0 {
        return None;
    }
    if result < 0 {
        let error = WSAGetLastError();
        if error == WSAEINTR {
            return None;
        }
        return Some((uv_translate_sys_error(error), 0));
    }
    let mut status = 0;
    let mut ready = 0;
    if fd.revents & POLLNVAL != 0 {
        status = UV_EBADF;
    }
    if fd.revents & POLLERR != 0 {
        status = UV_EIO;
    }
    if fd.revents & POLLRDNORM != 0 {
        ready |= UV_READABLE;
    }
    if fd.revents & POLLWRNORM != 0 {
        ready |= UV_WRITABLE;
    }
    if fd.revents & POLLRDBAND != 0 {
        ready |= UV_PRIORITIZED;
    }
    if fd.revents & POLLHUP != 0 {
        ready |= if events & UV_DISCONNECT as i32 != 0 {
            UV_DISCONNECT
        } else {
            events & (UV_READABLE | UV_WRITABLE) as i32
        };
    }
    if status != 0 {
        ready = 0;
    }
    (status != 0 || ready != 0).then_some((status, ready as i32))
}

export!(
    fn uv_mutex_init(mutex: *mut uv_mutex_t) -> i32 {
        if mutex.is_null() {
            return UV_EINVAL;
        }
        InitializeCriticalSection(mutex.cast());
        0
    }
);

export!(
    fn uv_mutex_init_recursive(mutex: *mut uv_mutex_t) -> i32 {
        uv_mutex_init(mutex)
    }
);

export!(
    fn uv_mutex_destroy(mutex: *mut uv_mutex_t) -> () {
        DeleteCriticalSection(mutex.cast());
    }
);

export!(
    fn uv_mutex_lock(mutex: *mut uv_mutex_t) -> () {
        EnterCriticalSection(mutex.cast());
    }
);

export!(
    fn uv_mutex_trylock(mutex: *mut uv_mutex_t) -> i32 {
        if TryEnterCriticalSection(mutex.cast()) != 0 {
            0
        } else {
            UV_EBUSY
        }
    }
);

export!(
    fn uv_mutex_unlock(mutex: *mut uv_mutex_t) -> () {
        LeaveCriticalSection(mutex.cast());
    }
);

export!(
    fn uv_rwlock_init(lock: *mut uv_rwlock_t) -> i32 {
        if lock.is_null() {
            return UV_EINVAL;
        }
        InitializeSRWLock(lock.cast());
        0
    }
);

export!(
    fn uv_rwlock_destroy(_lock: *mut uv_rwlock_t) -> () {}
);

export!(
    fn uv_rwlock_rdlock(lock: *mut uv_rwlock_t) -> () {
        AcquireSRWLockShared(lock.cast());
    }
);

export!(
    fn uv_rwlock_tryrdlock(lock: *mut uv_rwlock_t) -> i32 {
        if TryAcquireSRWLockShared(lock.cast()) {
            0
        } else {
            UV_EBUSY
        }
    }
);

export!(
    fn uv_rwlock_rdunlock(lock: *mut uv_rwlock_t) -> () {
        ReleaseSRWLockShared(lock.cast());
    }
);

export!(
    fn uv_rwlock_wrlock(lock: *mut uv_rwlock_t) -> () {
        AcquireSRWLockExclusive(lock.cast());
    }
);

export!(
    fn uv_rwlock_trywrlock(lock: *mut uv_rwlock_t) -> i32 {
        if TryAcquireSRWLockExclusive(lock.cast()) {
            0
        } else {
            UV_EBUSY
        }
    }
);

export!(
    fn uv_rwlock_wrunlock(lock: *mut uv_rwlock_t) -> () {
        ReleaseSRWLockExclusive(lock.cast());
    }
);

export!(
    fn uv_cond_init(cond: *mut uv_cond_t) -> i32 {
        if cond.is_null() {
            return UV_EINVAL;
        }
        InitializeConditionVariable(cond.cast());
        0
    }
);

export!(
    fn uv_cond_destroy(_cond: *mut uv_cond_t) -> () {}
);

export!(
    fn uv_cond_signal(cond: *mut uv_cond_t) -> () {
        WakeConditionVariable(cond.cast());
    }
);

export!(
    fn uv_cond_broadcast(cond: *mut uv_cond_t) -> () {
        WakeAllConditionVariable(cond.cast());
    }
);

export!(
    fn uv_cond_wait(cond: *mut uv_cond_t, mutex: *mut uv_mutex_t) -> () {
        SleepConditionVariableCS(cond.cast(), mutex.cast(), INFINITE);
    }
);

export!(
    fn uv_cond_timedwait(cond: *mut uv_cond_t, mutex: *mut uv_mutex_t, timeout: u64) -> i32 {
        let ms = timeout.div_ceil(1_000_000).min((INFINITE - 1) as u64) as u32;
        if SleepConditionVariableCS(cond.cast(), mutex.cast(), ms) != 0 {
            0
        } else if GetLastError() == ERROR_TIMEOUT {
            UV_ETIMEDOUT
        } else {
            uv_translate_sys_error(GetLastError() as i32)
        }
    }
);

unsafe extern "system" fn once_callback(
    _: *mut windows_sys::Win32::System::Threading::INIT_ONCE,
    raw: *mut c_void,
    _: *mut *mut c_void,
) -> i32 {
    let callback: unsafe extern "C" fn() = std::mem::transmute(raw);
    callback();
    1
}

export!(
    fn uv_once(once: *mut uv_once_t, callback: Option<unsafe extern "C" fn()>) -> () {
        if let Some(callback) = callback {
            InitOnceExecuteOnce(
                (&raw mut (*once).init_once).cast(),
                Some(once_callback),
                callback as *mut c_void,
                null_mut(),
            );
        }
    }
);

export!(
    fn uv_key_create(key: *mut uv_key_t) -> i32 {
        if key.is_null() {
            return UV_EINVAL;
        }
        let index = TlsAlloc();
        if index == TLS_OUT_OF_INDEXES {
            return UV_ENOMEM;
        }
        (*key).tls_index = index;
        0
    }
);

export!(
    fn uv_key_delete(key: *mut uv_key_t) -> () {
        TlsFree((*key).tls_index);
    }
);

export!(
    fn uv_key_get(key: *mut uv_key_t) -> *mut c_void {
        TlsGetValue((*key).tls_index)
    }
);

export!(
    fn uv_key_set(key: *mut uv_key_t, value: *mut c_void) -> () {
        TlsSetValue((*key).tls_index, value);
    }
);

struct ThreadEntry {
    callback: uv_thread_cb,
    argument: usize,
}

unsafe extern "system" fn thread_entry(raw: *mut c_void) -> u32 {
    let entry = Box::from_raw(raw.cast::<ThreadEntry>());
    entry.callback.unwrap()(entry.argument as _);
    0
}

export!(
    fn uv_thread_create_ex(
        thread: *mut uv_thread_t,
        options: *const uv_thread_options_t,
        callback: uv_thread_cb,
        argument: *mut c_void,
    ) -> i32 {
        if thread.is_null() || callback.is_none() {
            return UV_EINVAL;
        }
        let mut size = 0;
        if !options.is_null() {
            if (*options).flags & !(UV_THREAD_HAS_STACK_SIZE as u32) != 0 {
                return UV_EINVAL;
            }
            if (*options).flags & UV_THREAD_HAS_STACK_SIZE as u32 != 0 {
                size = (*options).stack_size;
            }
        }
        let entry = Box::into_raw(Box::new(ThreadEntry {
            callback,
            argument: argument as usize,
        }));
        let handle = CreateThread(
            null(),
            size,
            Some(thread_entry),
            entry.cast(),
            0,
            null_mut(),
        );
        if handle.is_null() {
            drop(Box::from_raw(entry));
            return uv_translate_sys_error(GetLastError() as i32);
        }
        *thread = handle.cast();
        0
    }
);

export!(
    fn uv_thread_create(
        thread: *mut uv_thread_t,
        callback: uv_thread_cb,
        argument: *mut c_void,
    ) -> i32 {
        uv_thread_create_ex(thread, null(), callback, argument)
    }
);

struct CurrentThread(HANDLE);
impl Drop for CurrentThread {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                CloseHandle(self.0);
            }
        }
    }
}
thread_local! {
    static CURRENT: CurrentThread = unsafe {
        let process = GetCurrentProcess();
        let mut handle = null_mut();
        DuplicateHandle(process, GetCurrentThread(), process, &mut handle, 0, 0, DUPLICATE_SAME_ACCESS);
        CurrentThread(handle)
    };
}

export!(
    fn uv_thread_self() -> uv_thread_t {
        CURRENT.with(|thread| thread.0.cast())
    }
);

export!(
    fn uv_thread_join(thread: *mut uv_thread_t) -> i32 {
        if thread.is_null() {
            return UV_EINVAL;
        }
        if WaitForSingleObject((*thread).cast(), INFINITE) != 0 {
            return uv_translate_sys_error(GetLastError() as i32);
        }
        CloseHandle((*thread).cast());
        *thread = null_mut();
        0
    }
);

export!(
    fn uv_thread_detach(thread: *mut uv_thread_t) -> i32 {
        if thread.is_null() {
            return UV_EINVAL;
        }
        if CloseHandle((*thread).cast()) == 0 {
            return uv_translate_sys_error(GetLastError() as i32);
        }
        *thread = null_mut();
        0
    }
);

export!(
    fn uv_thread_equal(left: *const uv_thread_t, right: *const uv_thread_t) -> i32 {
        if left.is_null() || right.is_null() {
            return 0;
        }
        let left = GetThreadId((*left).cast());
        let right = GetThreadId((*right).cast());
        (left != 0 && left == right) as i32
    }
);
