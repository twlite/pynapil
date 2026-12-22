use crate::abi::*;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

pub(crate) struct Backend {
    queue: OwnedFd,
    signal: OwnedFd,
}

impl Backend {
    pub(crate) fn new() -> io::Result<Self> {
        let queue = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if queue < 0 {
            return Err(io::Error::last_os_error());
        }
        let queue = unsafe { OwnedFd::from_raw_fd(queue) };
        let signal = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if signal < 0 {
            return Err(io::Error::last_os_error());
        }
        let signal = unsafe { OwnedFd::from_raw_fd(signal) };
        let backend = Self { queue, signal };
        backend.control(
            libc::EPOLL_CTL_ADD,
            backend.signal.as_raw_fd(),
            libc::EPOLLIN as u32,
        )?;
        Ok(backend)
    }

    pub(crate) fn fd(&self) -> i32 {
        self.queue.as_raw_fd()
    }

    fn control(&self, op: i32, fd: i32, events: u32) -> io::Result<()> {
        let mut event = libc::epoll_event {
            events,
            u64: fd as u64,
        };
        if unsafe { libc::epoll_ctl(self.fd(), op, fd, &mut event) } < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub(crate) fn update(&self, fd: usize, old: i32, new: i32) -> Result<(), i32> {
        if old == 0 && new == 0 {
            return Ok(());
        }
        let op = if new == 0 {
            libc::EPOLL_CTL_DEL
        } else if old == 0 {
            libc::EPOLL_CTL_ADD
        } else {
            libc::EPOLL_CTL_MOD
        };
        let mut events = 0;
        for (uv, epoll) in [
            (UV_READABLE, libc::EPOLLIN),
            (UV_WRITABLE, libc::EPOLLOUT),
            (UV_DISCONNECT, libc::EPOLLRDHUP),
            (UV_PRIORITIZED, libc::EPOLLPRI),
        ] {
            if new & uv as i32 != 0 {
                events |= epoll as u32;
            }
        }
        match self.control(op, fd as i32, events) {
            Ok(()) => Ok(()),
            Err(error) if new == 0 && error.raw_os_error() == Some(libc::ENOENT) => Ok(()),
            Err(error) => Err(-error.raw_os_error().unwrap_or(libc::EIO)),
        }
    }

    pub(crate) fn wake(&self) {
        let value = 1u64;
        loop {
            let result =
                unsafe { libc::write(self.signal.as_raw_fd(), (&value as *const u64).cast(), 8) };
            if result >= 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break;
            }
        }
    }

    pub(crate) fn drain(&self) {
        let mut value = 0u64;
        loop {
            let result =
                unsafe { libc::read(self.signal.as_raw_fd(), (&mut value as *mut u64).cast(), 8) };
            if result < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
    }
}
