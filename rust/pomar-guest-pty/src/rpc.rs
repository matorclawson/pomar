// A single persistent child, one attached NDJSON client. No PTY or replay.
use super::*;
use std::{
    collections::VecDeque,
    os::{fd::OwnedFd, unix::process::CommandExt},
    process::Stdio,
    time::Instant,
};
const MAX: usize = 1024 * 1024;
use crate::rpc_queue::pump;
fn read(s: &mut UnixStream, buf: &mut impl Extend<u8>) -> io::Result<bool> {
    let mut tmp = [0; 8192];
    match s.read(&mut tmp) {
        Ok(0) => Ok(false),
        Ok(n) => {
            buf.extend(tmp[..n].iter().copied());
            Ok(true)
        }
        Err(e) if transient(&e) => Ok(true),
        Err(e) => Err(e),
    }
}
// Drain bytes already emitted by the leader, but do not wait indefinitely for
// a descendant holding the vendor socket or a client that stops reading.
fn drain_exit(
    vendor: &mut UnixStream,
    client: &mut UnixStream,
    output: &mut VecDeque<u8>,
    signals: &Signals,
) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut eof = false;
    loop {
        if eof && output.is_empty() {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "rpc exit drain"));
        }
        let mut fds = [
            pollfd(signals.0.as_raw_fd(), false),
            pollfd(
                if !eof && output.len() < MAX {
                    vendor.as_raw_fd()
                } else {
                    -1
                },
                false,
            ),
            pollfd(
                if output.is_empty() {
                    -1
                } else {
                    client.as_raw_fd()
                },
                true,
            ),
        ];
        let timeout = remaining
            .as_millis()
            .saturating_add(1)
            .min(i32::MAX as u128) as i32;
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout) } < 0 {
            let e = io::Error::last_os_error();
            if transient(&e) {
                continue;
            }
            return Err(e);
        }
        if signals.stop()? {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "rpc stopped during exit drain",
            ));
        }
        if fds[1].revents != 0 {
            eof = !read(vendor, output)?;
        }
        if fds[2].revents != 0 {
            pump(client, output)?;
        }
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
        let mut partial = VecDeque::new();
        let mut input = VecDeque::new();
        let mut output = VecDeque::new();
        let mut scanned = 0;
        let mut vendor_eof_deadline: Option<Instant> = None;
        loop {
            let mut fds = [
                pollfd(signals.0.as_raw_fd(), false),
                pollfd(listener.as_raw_fd(), false),
                pollfd(
                    if vendor_eof_deadline.is_some() {
                        -1
                    } else {
                        vendor.as_raw_fd()
                    },
                    !input.is_empty(),
                ),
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
            if vendor_eof_deadline.is_some() {
                fds[3].events &= !libc::POLLIN;
            }
            let timeout = if let Some(deadline) = vendor_eof_deadline {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "rpc exit after EOF",
                    ));
                }
                remaining
                    .as_millis()
                    .saturating_add(1)
                    .min(i32::MAX as u128) as i32
            } else {
                -1
            };
            if unsafe { libc::poll(fds.as_mut_ptr(), 4, timeout) } < 0 {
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
                // Stop socket-holding descendants before awaiting EOF. Bytes
                // already written by the leader remain in the socket buffer.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                if let Some(c) = client.as_mut() {
                    drain_exit(&mut vendor, c, &mut output, signals)?;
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
                    vendor_eof_deadline = Some(Instant::now() + Duration::from_secs(2));
                    input.clear();
                }
            }
            if let Some(c) = client.as_mut() {
                let ok = pump(c, &mut output).is_ok()
                    && (vendor_eof_deadline.is_some()
                        || input.len() >= MAX
                        || read(c, &mut partial).unwrap_or(false));
                if partial.len() > MAX || !ok {
                    client = None;
                    partial.clear();
                    scanned = 0;
                    output.clear();
                    continue;
                }
                crate::rpc_input::move_complete(&mut partial, &mut input, &mut scanned);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::Shutdown, thread};

    #[test]
    fn exit_drain_delivers_delayed_output_and_bounds_stalled_client() {
        let signals = Signals::install().unwrap();
        let (mut vendor, mut producer) = UnixStream::pair().unwrap();
        let (mut client, mut reader) = UnixStream::pair().unwrap();
        vendor.set_nonblocking(true).unwrap();
        client.set_nonblocking(true).unwrap();
        let payload = vec![42u8; 256 * 1024];
        let expected = payload.clone();
        let writer = thread::spawn(move || {
            producer.write_all(&payload).unwrap();
            producer.shutdown(Shutdown::Write).unwrap();
        });
        let receiver = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            let mut got = vec![0; expected.len()];
            reader.read_exact(&mut got).unwrap();
            assert_eq!(got, expected);
        });
        drain_exit(&mut vendor, &mut client, &mut VecDeque::new(), &signals).unwrap();
        writer.join().unwrap();
        receiver.join().unwrap();

        let (mut vendor, _producer) = UnixStream::pair().unwrap();
        let (mut client, _reader) = UnixStream::pair().unwrap();
        vendor.set_nonblocking(true).unwrap();
        client.set_nonblocking(true).unwrap();
        let mut pending = VecDeque::from(vec![7; MAX]);
        let start = Instant::now();
        let err = drain_exit(&mut vendor, &mut client, &mut pending, &signals).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(!pending.is_empty());
    }
}
