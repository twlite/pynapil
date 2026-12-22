use super::export;
use crate::abi::*;
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ERRORS: &[(i32, &CStr, &CStr)] = include!(concat!(env!("OUT_DIR"), "/errors.rs"));
export!(
    fn uv_version() -> u32 {
        UV_VERSION_HEX
    }
);

export!(
    fn uv_version_string() -> *const c_char {
        c"1.51.0-pynapil".as_ptr()
    }
);

export!(
    fn uv_err_name(error: i32) -> *const c_char {
        ERRORS
            .iter()
            .find(|item| item.0 == error)
            .map_or(c"UNKNOWN".as_ptr(), |item| item.1.as_ptr())
    }
);

export!(
    fn uv_strerror(error: i32) -> *const c_char {
        ERRORS
            .iter()
            .find(|item| item.0 == error)
            .map_or(c"Unknown system error".as_ptr(), |item| item.2.as_ptr())
    }
);

unsafe fn copy_error(message: *const c_char, buffer: *mut c_char, size: usize) -> *mut c_char {
    if !buffer.is_null() && size != 0 {
        let len = CStr::from_ptr(message).to_bytes().len().min(size - 1);
        std::ptr::copy_nonoverlapping(message, buffer, len);
        *buffer.add(len) = 0;
    }
    buffer
}

export!(
    fn uv_strerror_r(error: i32, buffer: *mut c_char, size: usize) -> *mut c_char {
        copy_error(uv_strerror(error), buffer, size)
    }
);

export!(
    fn uv_err_name_r(error: i32, buffer: *mut c_char, size: usize) -> *mut c_char {
        copy_error(uv_err_name(error), buffer, size)
    }
);

export!(
    fn uv_buf_init(base: *mut c_char, length: u32) -> uv_buf_t {
        uv_buf_t {
            base,
            len: length as _,
        }
    }
);

export!(
    fn uv_sleep(ms: u32) -> () {
        thread::sleep(Duration::from_millis(ms.into()));
    }
);

export!(
    fn uv_gettimeofday(result: *mut uv_timeval64_t) -> i32 {
        if result.is_null() {
            return UV_EINVAL;
        }
        let Ok(time) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return UV_EINVAL;
        };
        (*result).tv_sec = time.as_secs() as _;
        (*result).tv_usec = time.subsec_micros() as _;
        0
    }
);

export!(
    fn uv_clock_gettime(clock: uv_clock_id, result: *mut uv_timespec64_t) -> i32 {
        if result.is_null() {
            return UV_EINVAL;
        }
        let time = if clock == UV_CLOCK_MONOTONIC {
            super::START.elapsed()
        } else if clock == UV_CLOCK_REALTIME {
            match SystemTime::now().duration_since(UNIX_EPOCH) {
                Ok(t) => t,
                Err(_) => return UV_EINVAL,
            }
        } else {
            return UV_EINVAL;
        };
        (*result).tv_sec = time.as_secs() as _;
        (*result).tv_nsec = time.subsec_nanos() as _;
        0
    }
);

#[cfg(unix)]
mod unix {
    use super::*;
    fn errno() -> i32 {
        std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EIO)
    }

    pub unsafe fn poll_init(fd: usize) -> i32 {
        let Ok(fd) = i32::try_from(fd) else {
            return UV_EBADF;
        };
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 {
            return -errno();
        }
        if libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return -errno();
        }
        0
    }

    pub unsafe fn poll_fd(fd: usize, events: i32) -> Option<(i32, i32)> {
        let mut requested = 0;
        if events & UV_READABLE as i32 != 0 {
            requested |= libc::POLLIN;
        }
        if events & UV_WRITABLE as i32 != 0 {
            requested |= libc::POLLOUT;
        }
        if events & UV_PRIORITIZED as i32 != 0 {
            requested |= libc::POLLPRI;
        }
        let mut fd = libc::pollfd {
            fd: fd as i32,
            events: requested,
            revents: 0,
        };
        let result = libc::poll(&mut fd, 1, 0);
        if result == 0 || result < 0 && errno() == libc::EINTR {
            return None;
        }
        let mut status = if result < 0 { -errno() } else { 0 };
        let mut ready = 0;
        if fd.revents & libc::POLLNVAL != 0 {
            status = UV_EBADF;
        }
        if fd.revents & libc::POLLERR != 0 {
            status = UV_EIO;
        }
        if fd.revents & libc::POLLIN != 0 {
            ready |= UV_READABLE;
        }
        if fd.revents & libc::POLLOUT != 0 {
            ready |= UV_WRITABLE;
        }
        if fd.revents & libc::POLLPRI != 0 {
            ready |= UV_PRIORITIZED;
        }
        if fd.revents & libc::POLLHUP != 0 {
            ready |= if events & UV_DISCONNECT as i32 != 0 {
                UV_DISCONNECT
            } else {
                events as u32 & (UV_READABLE | UV_WRITABLE)
            };
        }
        if status != 0 {
            ready = 0;
        }
        (status != 0 || ready != 0).then_some((status, ready as i32))
    }

    export!(
        fn uv_translate_sys_error(error: i32) -> i32 {
            if error <= 0 { error } else { -error }
        }
    );

    export!(
        fn uv_mutex_init(mutex: *mut uv_mutex_t) -> i32 {
            -libc::pthread_mutex_init(mutex.cast(), null())
        }
    );

    export!(
        fn uv_mutex_init_recursive(mutex: *mut uv_mutex_t) -> i32 {
            let mut attr = std::mem::zeroed::<libc::pthread_mutexattr_t>();
            let mut result = libc::pthread_mutexattr_init(&mut attr);
            if result != 0 {
                return -result;
            }
            result = libc::pthread_mutexattr_settype(&mut attr, libc::PTHREAD_MUTEX_RECURSIVE);
            if result == 0 {
                result = libc::pthread_mutex_init(mutex.cast(), &attr);
            }
            libc::pthread_mutexattr_destroy(&mut attr);
            -result
        }
    );
    macro_rules! unit {
        ($name:ident, $ty:ty, $call:ident) => {
            export!(
                fn $name(value: *mut $ty) -> () {
                    libc::$call(value.cast());
                }
            );
        };
    }
    macro_rules! result {
        ($name:ident, $ty:ty, $call:ident) => {
            export!(
                fn $name(value: *mut $ty) -> i32 {
                    -libc::$call(value.cast())
                }
            );
        };
    }
    unit!(uv_mutex_destroy, uv_mutex_t, pthread_mutex_destroy);
    unit!(uv_mutex_lock, uv_mutex_t, pthread_mutex_lock);
    unit!(uv_mutex_unlock, uv_mutex_t, pthread_mutex_unlock);
    result!(uv_mutex_trylock, uv_mutex_t, pthread_mutex_trylock);
    export!(
        fn uv_rwlock_init(lock: *mut uv_rwlock_t) -> i32 {
            -libc::pthread_rwlock_init(lock.cast(), null())
        }
    );
    unit!(uv_rwlock_destroy, uv_rwlock_t, pthread_rwlock_destroy);
    unit!(uv_rwlock_rdlock, uv_rwlock_t, pthread_rwlock_rdlock);
    result!(uv_rwlock_tryrdlock, uv_rwlock_t, pthread_rwlock_tryrdlock);
    unit!(uv_rwlock_rdunlock, uv_rwlock_t, pthread_rwlock_unlock);
    unit!(uv_rwlock_wrlock, uv_rwlock_t, pthread_rwlock_wrlock);
    result!(uv_rwlock_trywrlock, uv_rwlock_t, pthread_rwlock_trywrlock);
    unit!(uv_rwlock_wrunlock, uv_rwlock_t, pthread_rwlock_unlock);
    export!(
        fn uv_cond_init(cond: *mut uv_cond_t) -> i32 {
            #[cfg(target_os = "macos")]
            {
                -libc::pthread_cond_init(cond.cast(), null())
            }

            #[cfg(not(target_os = "macos"))]
            {
                let mut attr = std::mem::zeroed::<libc::pthread_condattr_t>();
                let mut result = libc::pthread_condattr_init(&mut attr);
                if result != 0 {
                    return -result;
                }
                result = libc::pthread_condattr_setclock(&mut attr, libc::CLOCK_MONOTONIC);
                if result == 0 {
                    result = libc::pthread_cond_init(cond.cast(), &attr);
                }
                libc::pthread_condattr_destroy(&mut attr);
                -result
            }
        }
    );
    unit!(uv_cond_destroy, uv_cond_t, pthread_cond_destroy);
    unit!(uv_cond_signal, uv_cond_t, pthread_cond_signal);
    unit!(uv_cond_broadcast, uv_cond_t, pthread_cond_broadcast);
    export!(
        fn uv_cond_wait(cond: *mut uv_cond_t, mutex: *mut uv_mutex_t) -> () {
            libc::pthread_cond_wait(cond.cast(), mutex.cast());
        }
    );

    export!(
        fn uv_cond_timedwait(cond: *mut uv_cond_t, mutex: *mut uv_mutex_t, timeout: u64) -> i32 {
            let time = libc::timespec {
                tv_sec: (timeout / 1_000_000_000) as _,
                tv_nsec: (timeout % 1_000_000_000) as _,
            };

            #[cfg(target_os = "macos")]
            {
                -libc::pthread_cond_timedwait_relative_np(cond.cast(), mutex.cast(), &time)
            }

            #[cfg(not(target_os = "macos"))]
            {
                let mut now = std::mem::zeroed::<libc::timespec>();
                if libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) < 0 {
                    return -errno();
                }
                let mut time = time;
                time.tv_sec += now.tv_sec;
                time.tv_nsec += now.tv_nsec;
                if time.tv_nsec >= 1_000_000_000 {
                    time.tv_nsec -= 1_000_000_000;
                    time.tv_sec += 1;
                }
                -libc::pthread_cond_timedwait(cond.cast(), mutex.cast(), &time)
            }
        }
    );
    unsafe extern "C" {
        fn pthread_once(once: *mut uv_once_t, callback: Option<unsafe extern "C" fn()>) -> i32;
    }

    export!(
        fn uv_once(once: *mut uv_once_t, callback: Option<unsafe extern "C" fn()>) -> () {
            pthread_once(once, callback);
        }
    );

    export!(
        fn uv_key_create(key: *mut uv_key_t) -> i32 {
            -libc::pthread_key_create(key.cast(), None)
        }
    );

    export!(
        fn uv_key_delete(key: *mut uv_key_t) -> () {
            libc::pthread_key_delete(*key as _);
        }
    );

    export!(
        fn uv_key_get(key: *mut uv_key_t) -> *mut c_void {
            libc::pthread_getspecific(*key as _)
        }
    );

    export!(
        fn uv_key_set(key: *mut uv_key_t, value: *mut c_void) -> () {
            libc::pthread_setspecific(*key as _, value);
        }
    );

    struct ThreadEntry {
        callback: uv_thread_cb,
        argument: usize,
    }

    extern "C" fn thread_entry(raw: *mut c_void) -> *mut c_void {
        unsafe {
            let entry = Box::from_raw(raw.cast::<ThreadEntry>());
            entry.callback.unwrap()(entry.argument as _);
            null_mut()
        }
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
            if !options.is_null() && (*options).flags & !UV_THREAD_HAS_STACK_SIZE != 0 {
                return UV_EINVAL;
            }
            let mut attr = std::mem::zeroed::<libc::pthread_attr_t>();
            let mut result = libc::pthread_attr_init(&mut attr);
            if result != 0 {
                return -result;
            }
            if !options.is_null()
                && (*options).flags & UV_THREAD_HAS_STACK_SIZE != 0
                && (*options).stack_size != 0
            {
                result = libc::pthread_attr_setstacksize(&mut attr, (*options).stack_size);
            }
            if result == 0 {
                let entry = Box::into_raw(Box::new(ThreadEntry {
                    callback,
                    argument: argument as usize,
                }));
                result = libc::pthread_create(thread.cast(), &attr, thread_entry, entry.cast());
                if result != 0 {
                    drop(Box::from_raw(entry));
                }
            }
            libc::pthread_attr_destroy(&mut attr);
            -result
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

    export!(
        fn uv_thread_self() -> uv_thread_t {
            libc::pthread_self() as _
        }
    );

    export!(
        fn uv_thread_join(thread: *mut uv_thread_t) -> i32 {
            -libc::pthread_join(*thread as _, null_mut())
        }
    );

    export!(
        fn uv_thread_detach(thread: *mut uv_thread_t) -> i32 {
            -libc::pthread_detach(*thread as _)
        }
    );

    export!(
        fn uv_thread_equal(left: *const uv_thread_t, right: *const uv_thread_t) -> i32 {
            libc::pthread_equal(*left as _, *right as _)
        }
    );
}

#[cfg(unix)]
pub use unix::{poll_fd, poll_init};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{poll_fd, poll_init};
