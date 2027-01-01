use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

fn check(rc: i32) -> io::Result<i32> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(rc)
    }
}
fn window(cols: u16, rows: u16) -> libc::winsize {
    libc::winsize {
        ws_col: cols,
        ws_row: rows,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}
pub fn resize(master: &File, cols: u16, rows: u16, first: bool) -> io::Result<()> {
    // SAFETY: master is live and the kernel copies one initialized winsize.
    unsafe {
        let fd = master.as_raw_fd();
        // TIOCSWINSZ suppresses SIGWINCH for identical geometry. Only the
        // first sync after transfer may request an extra foreground redraw.
        let mut old = window(0, 0);
        if first {
            check(libc::ioctl(fd, libc::TIOCGWINSZ, &mut old))?;
        }
        check(libc::ioctl(fd, libc::TIOCSWINSZ, &window(cols, rows)))?;
        if first
            && old.ws_col == cols
            && old.ws_row == rows
            && old.ws_xpixel == 0
            && old.ws_ypixel == 0
        {
            let group = libc::tcgetpgrp(fd);
            if group > 1 && libc::kill(-group, libc::SIGWINCH) < 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::ESRCH) {
                    return Err(err);
                }
            }
        }
    }
    Ok(())
}

pub fn spawn(
    mut cmd: Command,
    cols: u16,
    rows: u16,
    (uid, gid): (u32, u32),
) -> io::Result<(File, Child)> {
    // Use atomic CLOEXEC on both ends, including when embedded in a threaded
    // launcher. TIOCGPTPEER opens the slave belonging to this exact master.
    // SAFETY: every successful descriptor is moved into one File exactly once.
    let (master, slave) = unsafe {
        let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
        let fd = check(libc::posix_openpt(flags | libc::O_NONBLOCK))?;
        let master = File::from_raw_fd(fd);
        check(libc::grantpt(fd))?;
        check(libc::unlockpt(fd))?;
        let slave = File::from_raw_fd(check(libc::ioctl(fd, libc::TIOCGPTPEER, flags))?);
        (master, slave)
    };
    resize(&master, cols, rows, false)?;
    cmd.env("TERM", "xterm-256color")
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave));
    // SAFETY: after fork only async-signal-safe system calls and errno access.
    unsafe {
        cmd.pre_exec(move || {
            let mut empty = std::mem::zeroed();
            libc::sigemptyset(&mut empty);
            check(libc::sigprocmask(
                libc::SIG_SETMASK,
                &empty,
                std::ptr::null_mut(),
            ))?;
            check(libc::setsid())?;
            check(libc::ioctl(0, libc::TIOCSCTTY, 0))?;
            if libc::geteuid() == 0 {
                check(libc::setgroups(0, std::ptr::null()))?;
            }
            check(libc::setresgid(gid, gid, gid))?;
            check(libc::setresuid(uid, uid, uid))?;
            check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0))?;
            Ok(())
        });
    }
    Ok((master, cmd.spawn()?))
}
