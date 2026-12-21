//! Dialling a local owner-only socket, corresponding to `Dial` in
//! `internal/localclient` (`contracts/v1/local/dial.json`): the endpoint's
//! custody is checked before connecting, and the kernel's record of who is at
//! the other end, and the endpoint's identity, before anything is sent.
//!
//! The path must be absolute: the reference accepts a relative one that has
//! no link in it, which this port refuses.

use std::fs::{self, Metadata};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

/// How long a connection may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Why a socket was not dialled, by the contract's closed codes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DialError {
    /// The socket or its directory can't be examined, or the directory is
    /// reached through a link.
    CustodyUnavailable,
    /// Not a socket, not the expected user's, or open to others.
    OwnershipOrPrivacy,
    /// The endpoint is in order but the connection failed.
    ConnectFailed,
    /// The kernel's peer is not the expected user, or the endpoint changed.
    PeerOrIdentity,
}

impl DialError {
    /// The contract's name for the refusal.
    pub fn code(self) -> &'static str {
        match self {
            Self::CustodyUnavailable => "custody_unavailable",
            Self::OwnershipOrPrivacy => "ownership_or_privacy",
            Self::ConnectFailed => "connect_failed",
            Self::PeerOrIdentity => "peer_or_identity",
        }
    }
}

impl std::fmt::Display for DialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::CustodyUnavailable => "socket custody unavailable",
            Self::OwnershipOrPrivacy => "socket ownership or privacy refused",
            Self::ConnectFailed => "owner socket connection failed",
            Self::PeerOrIdentity => "kernel socket peer or endpoint identity refused",
        })
    }
}

impl std::error::Error for DialError {}

extern "C" {
    fn geteuid() -> u32;
    fn socket(domain: i32, kind: i32, protocol: i32) -> i32;
    fn connect(socket: i32, address: *const core::ffi::c_void, length: u32) -> i32;
    fn fcntl(descriptor: i32, command: i32, ...) -> i32;
    fn poll(descriptors: *mut PollFd, count: PollCount, timeout: i32) -> i32;
    fn getsockopt(
        socket: i32,
        level: i32,
        name: i32,
        value: *mut core::ffi::c_void,
        length: *mut u32,
    ) -> i32;
}

/// `nfds_t`: an unsigned long on Linux, an unsigned int on macOS.
#[cfg(target_os = "linux")]
type PollCount = core::ffi::c_ulong;
#[cfg(not(target_os = "linux"))]
type PollCount = core::ffi::c_uint;

#[repr(C)]
struct PollFd {
    descriptor: i32,
    events: i16,
    revents: i16,
}

/// The effective user of this process.
pub fn effective_uid() -> u32 {
    // SAFETY: geteuid takes no arguments and cannot fail.
    unsafe { geteuid() }
}

/// The uid the kernel recorded for the process at the other end of a Unix
/// socket when it connected: never anything that process says of itself.
#[cfg(target_os = "linux")]
pub fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    const SOL_SOCKET: i32 = 1;
    const SO_PEERCRED: i32 = 17;
    #[repr(C)]
    #[derive(Default)]
    struct Ucred {
        pid: i32,
        uid: u32,
        gid: u32,
    }
    let mut cred = Ucred::default();
    let mut length = std::mem::size_of::<Ucred>() as u32;
    // SAFETY: the pointers are to a live struct and its length, and the
    // descriptor belongs to `stream`.
    let status = unsafe {
        getsockopt(
            stream.as_raw_fd(),
            SOL_SOCKET,
            SO_PEERCRED,
            std::ptr::addr_of_mut!(cred).cast(),
            &mut length,
        )
    };
    let whole = length as usize == std::mem::size_of::<Ucred>();
    (status == 0 && whole).then_some(cred.uid)
}

#[cfg(target_os = "macos")]
pub fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    const SOL_LOCAL: i32 = 0;
    const LOCAL_PEERCRED: i32 = 1;
    const XUCRED_VERSION: u32 = 0;
    /// struct xucred (sys/ucred.h): a version, the effective uid, the groups.
    #[repr(C)]
    struct Xucred {
        version: u32,
        uid: u32,
        ngroups: i16,
        _pad: [u8; 2],
        groups: [u32; 16],
    }
    let mut cred = Xucred {
        version: 0,
        uid: 0,
        ngroups: 0,
        _pad: [0; 2],
        groups: [0; 16],
    };
    let mut length = std::mem::size_of::<Xucred>() as u32;
    // SAFETY: the pointers are to a live struct and its length, and the
    // descriptor belongs to `stream`.
    let status = unsafe {
        getsockopt(
            stream.as_raw_fd(),
            SOL_LOCAL,
            LOCAL_PEERCRED,
            std::ptr::addr_of_mut!(cred).cast(),
            &mut length,
        )
    };
    let whole = length as usize == std::mem::size_of::<Xucred>();
    (status == 0 && whole && cred.version == XUCRED_VERSION).then_some(cred.uid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn peer_uid(_: &UnixStream) -> Option<u32> {
    None
}

fn same_file(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// Connects to an owner-only socket of `uid`: the endpoint's custody before
/// connecting, then the kernel peer and the endpoint's identity before
/// anything is sent.
pub fn dial(socket: &Path, uid: u32) -> Result<UnixStream, DialError> {
    use DialError::{ConnectFailed, CustodyUnavailable, OwnershipOrPrivacy, PeerOrIdentity};
    let directory = socket.parent().ok_or(CustodyUnavailable)?;
    let endpoint = fs::symlink_metadata(socket).map_err(|_| CustodyUnavailable)?;
    let parent = fs::symlink_metadata(directory).map_err(|_| CustodyUnavailable)?;
    let resolved = fs::canonicalize(directory).map_err(|_| CustodyUnavailable)?;
    if resolved != directory {
        return Err(CustodyUnavailable);
    }
    if !endpoint.file_type().is_socket()
        || endpoint.uid() != uid
        || endpoint.mode() & 0o007 != 0
        || !parent.is_dir()
        || parent.uid() != uid
        || parent.mode() & 0o022 != 0
    {
        return Err(OwnershipOrPrivacy);
    }
    let stream = connect_stream(socket).ok_or(ConnectFailed)?;
    let after = fs::symlink_metadata(socket);
    if peer_uid(&stream) != Some(uid) || !after.is_ok_and(|after| same_file(&endpoint, &after)) {
        return Err(PeerOrIdentity);
    }
    Ok(stream)
}

const AF_UNIX: i32 = 1;
const SOCK_STREAM: i32 = 1;
const F_GETFL: i32 = 3;
const F_SETFD: i32 = 2;
const F_SETFL: i32 = 4;
const FD_CLOEXEC: i32 = 1;
const EINTR: i32 = 4;
const POLLOUT: i16 = 4;
#[cfg(target_os = "linux")]
mod platform {
    pub const O_NONBLOCK: i32 = 0o4000;
    /// Made close-on-exec by the call that makes the socket, with no interval.
    pub const SOCK_CLOEXEC: i32 = 0o2000000;
    pub const EINPROGRESS: i32 = 115;
    pub const SOL_SOCKET: i32 = 1;
    pub const SO_ERROR: i32 = 4;
    pub const PATH: usize = 108;
    #[repr(C)]
    pub struct SockaddrUn {
        pub family: u16,
        pub path: [u8; PATH],
    }
    pub fn address(path: [u8; PATH]) -> SockaddrUn {
        SockaddrUn {
            family: super::AF_UNIX as u16,
            path,
        }
    }
}
#[cfg(not(target_os = "linux"))]
mod platform {
    pub const O_NONBLOCK: i32 = 4;
    /// macOS has no such flag: close-on-exec is set right after (see the notes).
    pub const SOCK_CLOEXEC: i32 = 0;
    pub const EINPROGRESS: i32 = 36;
    pub const SOL_SOCKET: i32 = 0xffff;
    pub const SO_ERROR: i32 = 0x1007;
    pub const PATH: usize = 104;
    #[repr(C)]
    pub struct SockaddrUn {
        pub length: u8,
        pub family: u8,
        pub path: [u8; PATH],
    }
    pub fn address(path: [u8; PATH]) -> SockaddrUn {
        SockaddrUn {
            length: 0,
            family: super::AF_UNIX as u8,
            path,
        }
    }
}

fn last_error() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// A connection that must be made by [`CONNECT_TIMEOUT`]: the connect itself
/// is non-blocking and waited for, so nothing is left outstanding. Any
/// failure, a path too long for a socket address included, is `None`.
fn connect_stream(endpoint: &Path) -> Option<UnixStream> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    let bytes = endpoint.as_os_str().as_bytes();
    if bytes.len() >= platform::PATH || bytes.contains(&0) {
        return None;
    }
    let mut path = [0; platform::PATH];
    path[..bytes.len()].copy_from_slice(bytes);
    let address = platform::address(path);
    let length = (std::mem::size_of_val(&address) - platform::PATH + bytes.len() + 1) as u32;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    // SAFETY: plain system calls on a descriptor made here and owned by `owned`
    // from the moment it exists, so every exit closes it.
    unsafe {
        let descriptor = socket(AF_UNIX, SOCK_STREAM | platform::SOCK_CLOEXEC, 0);
        if descriptor < 0 {
            return None;
        }
        let owned = OwnedFd::from_raw_fd(descriptor);
        let flags = fcntl(descriptor, F_GETFL);
        if flags < 0
            || fcntl(descriptor, F_SETFD, FD_CLOEXEC) < 0
            || fcntl(descriptor, F_SETFL, flags | platform::O_NONBLOCK) < 0
        {
            return None;
        }
        loop {
            // an interrupted connect is retried only within the deadline
            if Instant::now() >= deadline {
                return None;
            }
            if connect(descriptor, std::ptr::addr_of!(address).cast(), length) == 0 {
                break;
            }
            match last_error() {
                EINTR => continue,
                platform::EINPROGRESS => {
                    wait_writable(descriptor, deadline)?;
                    break;
                }
                _ => return None,
            }
        }
        if fcntl(owned.as_raw_fd(), F_SETFL, flags) < 0 {
            return None;
        }
        Some(UnixStream::from(owned))
    }
}

/// Waits until a connecting socket settles, and succeeds only if it connected.
///
/// # Safety
///
/// `descriptor` must be an open socket.
unsafe fn wait_writable(descriptor: i32, deadline: Instant) -> Option<()> {
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        let mut waiting = PollFd {
            descriptor,
            events: POLLOUT,
            revents: 0,
        };
        let timeout = i32::try_from(left.as_millis().saturating_add(1)).unwrap_or(i32::MAX);
        match poll(&mut waiting, 1, timeout) {
            0 => return None,
            1 => break,
            _ if last_error() == EINTR => continue,
            _ => return None,
        }
    }
    let mut failure = 0i32;
    let mut length = std::mem::size_of::<i32>() as u32;
    let status = getsockopt(
        descriptor,
        platform::SOL_SOCKET,
        platform::SO_ERROR,
        std::ptr::addr_of_mut!(failure).cast(),
        &mut length,
    );
    (status == 0 && failure == 0).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_too_long_for_a_socket_address_is_refused() {
        assert!(connect_stream(Path::new(&format!("/{}", "a".repeat(200)))).is_none());
    }

    #[test]
    fn nothing_is_listening_at_a_missing_path() {
        assert!(connect_stream(Path::new("/nonexistent-pomar-socket")).is_none());
    }
}
