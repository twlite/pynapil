use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;

pub(crate) struct Backend {
    queue: OwnedFd,
    reader: UnixStream,
    writer: UnixStream,
}

impl Backend {
    pub(crate) fn new() -> io::Result<Self> {
        let fd = unsafe { libc::kqueue() };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let queue = unsafe { OwnedFd::from_raw_fd(fd) };
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let (reader, writer) = UnixStream::pair()?;
        reader.set_nonblocking(true)?;
        writer.set_nonblocking(true)?;
        let backend = Self {
            queue,
            reader,
            writer,
        };
        backend.change(
            backend.reader.as_raw_fd(),
            libc::EVFILT_READ as _,
            libc::EV_ADD as _,
        )?;
        Ok(backend)
    }

    pub(crate) fn fd(&self) -> i32 {
        self.queue.as_raw_fd()
    }

    fn change(&self, fd: i32, filter: libc::c_short, flags: libc::c_ushort) -> io::Result<()> {
        let mut event: libc::kevent = unsafe { std::mem::zeroed() };
        event.ident = fd as _;
        event.filter = filter as _;
        event.flags = flags as _;
        let result = unsafe {
            libc::kevent(
                self.fd(),
                &event,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub(crate) fn update(&self, fd: usize, old: i32, new: i32) -> Result<(), i32> {
        let fd = fd as i32;
        let filters = [
            (
                crate::abi::UV_READABLE as i32 | crate::abi::UV_DISCONNECT as i32,
                libc::EVFILT_READ,
            ),
            (crate::abi::UV_WRITABLE as i32, libc::EVFILT_WRITE),
        ];
        let mut applied = Vec::new();
        for (mask, filter) in filters {
            let before = old & mask != 0;
            let after = new & mask != 0;
            if before == after {
                continue;
            }
            let flags = if after { libc::EV_ADD } else { libc::EV_DELETE };
            if let Err(error) = self.change(fd, filter as _, flags as _) {
                if !after && error.raw_os_error() == Some(libc::ENOENT) {
                    continue;
                }
                for (filter, before) in applied.into_iter().rev() {
                    let _ = self.change(
                        fd,
                        filter as _,
                        if before {
                            libc::EV_ADD as _
                        } else {
                            libc::EV_DELETE as _
                        },
                    );
                }
                return Err(-error.raw_os_error().unwrap_or(libc::EIO));
            }
            applied.push((filter, before));
        }
        Ok(())
    }

    pub(crate) fn wake(&self) {
        let mut writer = &self.writer;
        loop {
            match writer.write(&[1]) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                _ => break,
            }
        }
    }

    pub(crate) fn drain(&self) {
        let mut reader = &self.reader;
        let mut buffer = [0; 256];

        loop {
            match reader.read(&mut buffer) {
                Ok(n) if n > 0 => continue,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                _ => break,
            }
        }

        let timeout = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };

        let mut events: [libc::kevent; 64] = unsafe { std::mem::zeroed() };

        loop {
            let result = unsafe {
                libc::kevent(
                    self.fd(),
                    std::ptr::null(),
                    0,
                    events.as_mut_ptr(),
                    events.len() as _,
                    &timeout,
                )
            };

            if result < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }

            break;
        }
    }
}
