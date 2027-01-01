//! The production entry point runs its child as the seat user, or not at all.
#![cfg(target_os = "linux")]
use pomar_frame::*;
use pomar_guest_pty::Supervisor;
use std::{
    io::{self, Read},
    os::unix::net::UnixStream,
    process::Command,
    time::{Duration, Instant},
};

/// Root may take any identity. Anyone else needs 1000 already among both its
/// user and its group ids.
fn can_become_seat_user() -> bool {
    let (mut uid, mut gid) = ([0; 3], [0; 3]);
    // SAFETY: each call writes three ids into distinct elements of a live array.
    unsafe {
        assert_eq!(libc::getresuid(&mut uid[0], &mut uid[1], &mut uid[2]), 0);
        assert_eq!(libc::getresgid(&mut gid[0], &mut gid[1], &mut gid[2]), 0);
        libc::geteuid() == 0 || (uid.contains(&1000) && gid.contains(&1000))
    }
}

#[test]
fn spawn_drops_to_the_seat_user_or_refuses() {
    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-c",
        r"awk '/^[UG]id:/ {print $1 $2 $3 $4 $5}' /proc/self/status; echo END; sleep 30",
    ]);
    let permitted = can_become_seat_user();
    let spawned = Supervisor::spawn(cmd, 80, 24);
    if !permitted {
        let refused = spawned.err().expect("spawned without becoming uid 1000");
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
        return;
    }
    let mut supervisor = spawned.unwrap();
    let (mut viewer, peer) = UnixStream::pair().unwrap();
    viewer.set_nonblocking(true).unwrap();
    supervisor.attach(peer).unwrap();
    let (mut wire, mut seen) = (Vec::new(), String::new());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !seen.contains("END") {
        assert!(Instant::now() < deadline, "no identity: {seen:?}");
        supervisor.tick(Duration::from_millis(3)).unwrap();
        let mut chunk = [0; 4096];
        match viewer.read(&mut chunk) {
            Ok(n) => wire.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => panic!("{e}"),
        }
        while wire.len() >= 3 {
            let len = 3 + usize::from(u16::from_be_bytes([wire[1], wire[2]]));
            if wire.len() < len {
                break;
            }
            if wire[0] == DATA {
                seen.push_str(&String::from_utf8_lossy(&wire[3..len]));
            }
            wire.drain(..len);
        }
    }
    for line in ["Uid:1000100010001000", "Gid:1000100010001000"] {
        assert!(seen.contains(line), "{line} missing: {seen:?}");
    }
}
