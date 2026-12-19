// A single persistent child, one attached NDJSON client. No PTY or replay.
use super::*;
use std::{
    os::{fd::OwnedFd, unix::process::CommandExt},
    process::Stdio,
};
const MAX: usize = 1024 * 1024;
fn pump(s: &mut UnixStream, b: &mut Vec<u8>) -> io::Result<()> {
    if b.is_empty() {
        return Ok(());
    }
    match s.write(b) {
        Ok(0) => Err(io::ErrorKind::BrokenPipe.into()),
        Ok(n) => {
            b.drain(..n);
            Ok(())
        }
        Err(e) if transient(&e) => Ok(()),
        Err(e) => Err(e),
    }
}
fn read(s: &mut UnixStream, buf: &mut Vec<u8>) -> io::Result<bool> {
    let mut tmp = [0; 8192];
    match s.read(&mut tmp) {
        Ok(0) => Ok(false),
        Ok(n) => {
            buf.extend_from_slice(&tmp[..n]);
            Ok(true)
        }
        Err(e) if transient(&e) => Ok(true),
        Err(e) => Err(e),
    }
}
pub fn serve(mut cmd: Command, listener: UnixListener, signals: &Signals) -> io::Result<()> {
    let (mut vendor, io) = UnixStream::pair()?;
    vendor.set_nonblocking(true)?;
    cmd.stdin(Stdio::from(OwnedFd::from(io.try_clone()?)))
        .stdout(Stdio::from(OwnedFd::from(io)))
        .stderr(Stdio::null());
    // SAFETY: reset the signal mask, create a dedicated group and drop privileges before exec.
    unsafe {
        cmd.pre_exec(|| {
            let mut empty = std::mem::zeroed();
            libc::sigemptyset(&mut empty);
            if libc::sigprocmask(libc::SIG_SETMASK, &empty, std::ptr::null_mut()) < 0
                || libc::setsid() < 0
                || libc::setgroups(0, std::ptr::null()) < 0
                || libc::setresgid(1000, 1000, 1000) < 0
                || libc::setresuid(1000, 1000, 1000) < 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    drop(cmd);
    let result = (|| -> io::Result<()> {
        let mut client: Option<UnixStream> = None;
        let (mut partial, mut input, mut output) = (vec![], vec![], vec![]);
        let mut scanned = 0;
        loop {
            let mut fds = [
                pollfd(signals.0.as_raw_fd(), false),
                pollfd(listener.as_raw_fd(), false),
                pollfd(vendor.as_raw_fd(), !input.is_empty()),
                pollfd(
                    client.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                    !output.is_empty(),
                ),
            ];
            if output.len() >= MAX {
                fds[2].events &= !libc::POLLIN
            }
            if input.len() >= MAX {
                fds[3].events &= !libc::POLLIN
            }
            if unsafe { libc::poll(fds.as_mut_ptr(), 4, -1) } < 0 {
                let e = io::Error::last_os_error();
                if transient(&e) {
                    continue;
                }
                return Err(e);
            }
            if signals.stop()? {
                return Ok(());
            }
            if let Some(status) = child.try_wait()? {
                if let Some(c) = client.as_mut() {
                    let _ = read(&mut vendor, &mut output);
                    let _ = pump(c, &mut output);
                }
                return if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other("rpc exit"))
                };
            }
            if fds[1].revents != 0 {
                if let Ok((c, _)) = listener.accept() {
                    if client.is_none() {
                        c.set_nonblocking(true)?;
                        client = Some(c)
                    }
                }
            }
            if fds[2].revents != 0 {
                pump(&mut vendor, &mut input)?;
                if output.len() < MAX && !read(&mut vendor, &mut output)? {
                    return Ok(());
                }
            }
            if let Some(c) = client.as_mut() {
                let ok = pump(c, &mut output).is_ok()
                    && (input.len() >= MAX || read(c, &mut partial).unwrap_or(false));
                if partial.len() > MAX || !ok {
                    client = None;
                    partial.clear();
                    scanned = 0;
                    output.clear();
                    continue;
                }
                // Bytes before `scanned` were already checked and contain no newline.
                if let Some(end) = partial[scanned..].iter().rposition(|b| *b == b'\n') {
                    let end = scanned + end;
                    input.extend(partial.drain(..=end));
                }
                scanned = partial.len();
            }
        }
    })();
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.wait();
    for _ in 0..100 {
        let pid = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
        if pid < 0 {
            break;
        }
        if pid == 0 {
            std::thread::sleep(Duration::from_millis(10))
        }
    }
    result
}
