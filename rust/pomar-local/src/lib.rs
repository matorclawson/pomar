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
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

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
    fn getsockopt(
        socket: i32,
        level: i32,
        name: i32,
        value: *mut core::ffi::c_void,
        length: *mut u32,
    ) -> i32;
}

/// The effective user of this process.
pub fn effective_uid() -> u32 {
    // SAFETY: geteuid takes no arguments and cannot fail.
    unsafe { geteuid() }
}

/// The uid the kernel recorded for the process at the other end of a Unix
/// socket when it connected: never anything that process says of itself.
#[cfg(target_os = "linux")]
fn peer_uid(stream: &UnixStream) -> Option<u32> {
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
    (status == 0).then_some(cred.uid)
}

#[cfg(target_os = "macos")]
fn peer_uid(stream: &UnixStream) -> Option<u32> {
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
    (status == 0 && cred.version == XUCRED_VERSION).then_some(cred.uid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn peer_uid(_: &UnixStream) -> Option<u32> {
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
    let stream = connect(socket).ok_or(ConnectFailed)?;
    let after = fs::symlink_metadata(socket);
    if peer_uid(&stream) != Some(uid) || !after.is_ok_and(|after| same_file(&endpoint, &after)) {
        return Err(PeerOrIdentity);
    }
    Ok(stream)
}

/// A connection, abandoned after [`CONNECT_TIMEOUT`].
fn connect(socket: &Path) -> Option<UnixStream> {
    let (done, result) = mpsc::channel();
    let socket = socket.to_path_buf();
    thread::spawn(move || {
        let _ = done.send(UnixStream::connect(socket).ok());
    });
    result.recv_timeout(CONNECT_TIMEOUT).ok().flatten()
}
