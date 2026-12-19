use super::*;
use std::os::{fd::FromRawFd, unix::process::ExitStatusExt};
pub struct Signals(pub(crate) File);
impl Signals {
    /// Call once at startup, before any threads or children.
    pub fn install() -> io::Result<Self> {
        // SAFETY: initialized mask, single-threaded launcher, owned signalfd.
        unsafe {
            let mut set = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for sig in [libc::SIGCHLD, libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                libc::sigaddset(&mut set, sig);
            }
            if libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) < 0
                || libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) < 0
            {
                return Err(io::Error::last_os_error());
            }
            let fd = libc::signalfd(-1, &set, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(File::from_raw_fd(fd)))
        }
    }
    pub(crate) fn stop(&self) -> io::Result<bool> {
        let mut stop = false;
        let mut buf = [0u8; 128 * 8];
        loop {
            match (&self.0).read(&mut buf) {
                Ok(n) if n > 0 && n % 128 == 0 => {
                    for info in buf[..n].chunks_exact(128) {
                        stop |= u32::from_ne_bytes(info[..4].try_into().unwrap()) as i32
                            != libc::SIGCHLD;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(stop),
                Err(e) => return Err(e),
                _ => return Err(io::Error::other("incomplete signalfd record")),
            }
        }
    }
}
impl Supervisor {
    pub(crate) fn kill_group(&self) -> io::Result<()> {
        // SAFETY: setsid establishes a dedicated process group before exec.
        if unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL) } < 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::ESRCH) {
                return Err(e);
            }
        }
        Ok(())
    }
    pub fn stop(&self) -> io::Result<()> {
        if self.status.is_none() {
            self.kill_group()?
        }
        Ok(())
    }
    pub(crate) fn reap(&mut self) -> io::Result<bool> {
        loop {
            let mut raw = 0;
            // SAFETY: dedicated launcher owns all child statuses.
            let pid = unsafe { libc::waitpid(-1, &mut raw, libc::WNOHANG) };
            if pid < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                if e.raw_os_error() == Some(libc::ECHILD) {
                    return Ok(true);
                }
                return Err(e);
            }
            if pid == 0 {
                if self.status.is_some() {
                    kill_adopted()?;
                }
                return Ok(false);
            }
            if pid as u32 == self.child.id() {
                self.status = Some(ExitStatus::from_raw(raw));
                self.kill_group()?;
            }
        }
    }
}

// Called only after the leader exits in the exclusive launcher. A detached
// worker may have started its own process group. Signal only our direct
// children, repeating on SIGCHLD as the kernel reparents deeper workers.
// A child cannot have its PID reused until this same thread reaps it.
fn kill_adopted() -> io::Result<()> {
    let parent = std::process::id();
    for entry in std::fs::read_dir("/proc")? {
        let entry = entry?;
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        if pid <= 1 {
            continue;
        }
        let Ok(status) = std::fs::read_to_string(entry.path().join("status")) else {
            continue;
        };
        let ppid = status
            .lines()
            .find_map(|line| line.strip_prefix("PPid:")?.trim().parse::<u32>().ok());
        if ppid == Some(parent) && unsafe { libc::kill(pid, libc::SIGKILL) } < 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::ESRCH) {
                return Err(e);
            }
        }
    }
    Ok(())
}
