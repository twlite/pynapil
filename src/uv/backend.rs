//! Pollable Unix backend. The wake socket makes cross-thread notifications
//! visible to external run loops without dispatching callbacks off the owner thread.

#[cfg(not(any(target_os = "linux", target_os = "android")))]
mod kqueue;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(crate) use kqueue::Backend;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod epoll;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) use epoll::Backend;

