mod exit_record;
mod headless;
mod ci_guest {
    include!("ci-guest.rs");
}
// Linux-only disposable guest bootstrap. No terminal data crosses this process.
use std::{
    fs,
    io::{self, Read, Write},
    net::TcpStream,
    os::{
        fd::AsRawFd,
        unix::{
            fs::{chown, FileTypeExt, MetadataExt, PermissionsExt},
            net::UnixListener,
            process::CommandExt,
        },
    },
    path::Path,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn dup2(old: i32, new: i32) -> i32;
    fn fcntl(fd: i32, cmd: i32, arg: i32) -> i32;
    fn kill(pid: i32, sig: i32) -> i32;
    fn umask(mode: u32) -> u32;
}
fn require(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other("trial invariant failed"))
    }
}
const AGENT: &str = "/run/pomar-agent.sock";

// The guest relay resolves the rootfs path, outside the private tmpfs.
// Never replace an existing entry or unlink a different socket on cleanup.
struct AgentPath(Option<(u64, u64)>, &'static str);
impl AgentPath {
    fn bind(rpc: bool) -> io::Result<(UnixListener, Self)> {
        let path = if rpc { "/run/pomar-rpc.sock" } else { AGENT };
        let parent = fs::symlink_metadata("/run")?;
        require(parent.is_dir() && parent.uid() == 0 && parent.mode() & 0o022 == 0)?;
        let listener = UnixListener::bind(path)?;
        let m = fs::symlink_metadata(path)?;
        require(m.file_type().is_socket() && m.uid() == 0)?;
        let guard = Self(Some((m.dev(), m.ino())), path);
        // Unix sockets start at 0777 minus umask. Strip execute explicitly.
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        if rpc {
            chown(path, Some(1000), Some(1000))?;
        }
        let after = fs::symlink_metadata(path)?;
        require(
            guard.owns(&after)
                && after.gid() == if rpc { 1000 } else { 0 }
                && after.mode() & 0o7777 == 0o600,
        )?;
        Ok((listener, guard))
    }
    fn owns(&self, m: &fs::Metadata) -> bool {
        m.file_type().is_socket()
            && m.uid() == if self.1 == AGENT { 0 } else { 1000 }
            && self.0 == Some((m.dev(), m.ino()))
    }
    fn remove(&mut self) -> io::Result<()> {
        if self.0.is_some() {
            require(self.owns(&fs::symlink_metadata(self.1)?))?;
            fs::remove_file(self.1)?;
            self.0 = None;
        }
        Ok(())
    }
}
impl Drop for AgentPath {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

fn proxy() -> io::Result<u128> {
    let start = Instant::now();
    let limit = Duration::from_secs(3);
    let mut s = TcpStream::connect_timeout(&"127.0.0.1:7070".parse().unwrap(), limit)?;
    s.set_write_timeout(Some(limit))?;
    s.write_all(b"GET /sumdb/sum.golang.org/supported HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    s.set_read_timeout(Some(limit))?;
    let mut b = [0; 13];
    s.read_exact(&mut b)?;
    require(&b == b"HTTP/1.1 200 ")?;
    Ok(start.elapsed().as_nanos())
}
fn remaining() -> io::Result<usize> {
    let mut n = 0;
    for e in fs::read_dir("/proc")? {
        let e = e?;
        if e.file_name().to_string_lossy().parse::<u32>().is_err() {
            continue;
        }
        let status = match fs::read_to_string(e.path().join("status")) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            other => other?,
        };
        let ids = status
            .lines()
            .find_map(|l| l.strip_prefix("Uid:"))
            .ok_or(io::ErrorKind::InvalidData)?;
        n += usize::from(ids.split_whitespace().any(|v| v == "1000"));
    }
    Ok(n)
}
// `signalled` remembers that the launcher sent the signal, whatever is checked
// afterwards: the exit record must not call that end spontaneous.
fn stop_child(child: &mut Child, signalled: &mut bool) -> io::Result<std::process::ExitStatus> {
    require(unsafe { kill(child.id() as i32, 15) } == 0)?;
    *signalled = true;
    child.wait()
}
/// Ends and reaps the supervisor after a failure, and says whether the launcher
/// had signalled it, here or earlier.
fn reap(child: &mut Child, signalled: bool) -> Option<(std::process::ExitStatus, bool)> {
    let running = matches!(child.try_wait(), Ok(None));
    if running {
        unsafe {
            kill(child.id() as i32, 15);
        }
    }
    Some((child.wait().ok()?, signalled || running))
}
fn monitor(child: &mut Child, agent: &mut AgentPath, signalled: &mut bool) -> io::Result<()> {
    let start = Instant::now();
    while !Path::new("go.ready").is_file() || !Path::new("egress.ready").is_file() {
        require(child.try_wait()?.is_none() && start.elapsed() < Duration::from_secs(10))?;
        sleep(Duration::from_millis(10));
    }
    let proxy_ns = proxy()?;
    let sample = |pid: u32| -> io::Result<u64> {
        let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
        status
            .lines()
            .find_map(|l| l.strip_prefix("VmHWM:"))
            .and_then(|s| s.split_whitespace().next()?.parse::<u64>().ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
    };
    let mut peak = sample(child.id())?;
    require(child.try_wait()?.is_none())?;
    fs::write("live", child.id().to_string())?;
    let mut sampled = Instant::now();
    let (natural, t) = loop {
        let observed = Instant::now();
        if let Some(end) = child.try_wait()? {
            require(end.success())?;
            break (true, observed);
        }
        let stop = Path::new("stop").try_exists()?;
        if stop || sampled.elapsed() >= Duration::from_millis(250) {
            // VmHWM disappears at exit, even before the zombie is reaped.
            match sample(child.id()) {
                Ok(n) => peak = peak.max(n),
                Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                    let t = Instant::now();
                    require(child.wait()?.success())?;
                    break (true, t);
                }
                Err(e) => return Err(e),
            }
            sampled = Instant::now();
        }
        if stop {
            let t = Instant::now();
            if let Some(end) = child.try_wait()? {
                require(end.success())?;
                break (true, t);
            }
            // Only signal our unreaped child. A requested stop kills its PTY group.
            let end = stop_child(child, signalled)?;
            require(matches!(end.code(), Some(0 | 1)))?;
            break (false, t);
        }
        sleep(Duration::from_millis(25));
    };
    fs::remove_file("live")?;
    agent.remove()?;
    for path in ["go.ready", "egress.ready"] {
        require(matches!(fs::symlink_metadata(path),Err(e) if e.kind()==io::ErrorKind::NotFound))?;
    }
    let left = remaining()?;
    require(left == 0)?;
    // Natural exits are timed from observation, not from an unknown last keystroke.
    let stop_ns = t.elapsed().as_nanos();
    let path = "/pomar/outputs/.pomar-stage/trial.json";
    let mut f = fs::File::create_new(path)?;
    writeln!(f,"{{\"natural\":{natural},\"proxy_ns\":{proxy_ns},\"teardown_ns\":{stop_ns},\"peak\":{peak},\"remaining\":{left}}}")?;
    f.sync_all()?;
    chown(path, Some(1000), Some(1000))?;
    // This root-only marker is published after the artifact and both teardown fences.
    fs::File::create_new("complete")?;
    Ok(())
}
fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "--ci") {
        return ci_guest::run(&args[2..]);
    }
    if args.len() == 4 && args[1] == "--stage" {
        return headless::stage(&args[2], args[3].parse().map_err(io::Error::other)?);
    }
    if args.len() == 3 && args[1] == "--diff" {
        return headless::diff(&args[2]);
    }
    require(args.len() == 5 || args.len() == 7)?;
    let rpc = args.get(5).is_some_and(|x| x == "rpc");
    let auth = args.get(6).is_some_and(|x| x == "auth");
    let (bin, vars): (&str, &[&str]) = match args[1].as_str() {
        "codex" => (
            "/opt/pomar-codex/codex-path",
            &["CODEX_HOME=/pomar/job/.codex"],
        ),
        "agy" => (
            "/opt/pomar-agy/bin:/opt/pomar-agy",
            &["AGY_CLI_DISABLE_AUTO_UPDATE=true"],
        ),
        "claude" => (
            "/opt/pomar-claude/bin",
            &[
                "CLAUDE_CONFIG_DIR=/pomar/job/.claude",
                "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
                "DISABLE_TELEMETRY=1",
                "DISABLE_ERROR_REPORTING=1",
                "DISABLE_AUTOUPDATER=1",
            ],
        ),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    unsafe {
        umask(0o077);
    }
    std::env::set_current_dir("/run/pomar")?;
    let dir = fs::symlink_metadata("/run/pomar")?;
    require(
        dir.is_dir()
            && dir.uid() == 0
            && dir.mode() & 0o777 == 0o700
            && fs::read_to_string("/proc/mounts")?.lines().any(|l| {
                l.split_whitespace()
                    .skip(1)
                    .take(2)
                    .eq(["/run/pomar", "tmpfs"])
            }),
    )?;
    let (listener, mut agent) = AgentPath::bind(rpc)?;
    let fd = listener.as_raw_fd();
    let mut c = Command::new("/pomar/guestd");
    c.env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .arg("--seat")
        .args(&args[2..5])
        .args([
            "--proxies",
            "--cwd",
            "/work",
            "--env",
            "HOME=/pomar/job",
            "--env",
            "TERM=xterm-256color",
            "--env",
            "GOTOOLCHAIN=local",
            "--env",
            "GOFLAGS=-mod=readonly",
            "--env",
        ])
        .arg(format!(
            "PATH={bin}:/pomar/job/.local/bin:/usr/local/go/bin:/usr/local/bin:/usr/bin:/bin"
        ));
    for var in vars {
        c.args(["--env", var]);
    }
    if auth {
        c.args(["--auth", "--env", "HOME=/run/pomar-cred/home"]);
        if args[1] == "codex" {
            c.args(["--env", "CODEX_HOME=/run/pomar-cred/home/.codex"]);
        }
        if args[1] == "claude" {
            c.args(["--env", "CLAUDE_CONFIG_DIR=/run/pomar-cred/home/.claude"]);
        }
    }
    if rpc {
        c.arg("--rpc");
    }
    c.arg("--")
        .arg(format!("{}/{}", bin.split(':').next().unwrap(), args[1]));
    if rpc {
        match args[1].as_str() {
            "agy" => {
                c.arg("acp");
            }
            "codex" => {
                c.arg("app-server");
            }
            _ => {
                c.args([
                    "-p",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                    // Without this the CLI refuses tools instead of asking.
                    "--permission-prompt-tool",
                    "stdio",
                ]);
            }
        }
    }
    // Only async-signal-safe calls between fork and exec. dup2(fd,fd) preserves CLOEXEC.
    unsafe {
        c.pre_exec(move || {
            if dup2(fd, 3) < 0 || fcntl(3, 2, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let oom_before = exit_record::read_oom_kills();
    let mut child = c.spawn()?;
    drop(listener);
    let mut signalled = false;
    let result = monitor(&mut child, &mut agent, &mut signalled);
    if result.is_err() {
        let _ = fs::remove_file("live");
        if let Some((end, terminated)) = reap(&mut child, signalled) {
            // Before the agent socket goes. Renamed into place: a check may be waiting for it.
            let _ = fs::write(
                "exit.tmp",
                exit_record::line(
                    end,
                    terminated,
                    exit_record::children_max_rss(),
                    oom_before,
                    exit_record::read_oom_kills(),
                ),
            )
            .and_then(|()| fs::rename("exit.tmp", "exit"));
        }
    }
    result
}

#[cfg(test)]
mod exit_stop_tests {
    use super::*;

    fn sleeper() -> Child {
        Command::new("/bin/sleep").arg("30").spawn().unwrap()
    }
    #[test]
    fn exit_record_keeps_the_launchers_signal() {
        // A requested stop whose later teardown check fails reaches `reap`
        // with the child already gone.
        let (mut child, mut signalled) = (sleeper(), false);
        stop_child(&mut child, &mut signalled).unwrap();
        assert!(reap(&mut child, signalled).unwrap().1);
        // A failure with the supervisor still running: `reap` signals it.
        assert!(reap(&mut sleeper(), false).unwrap().1);
        // One that ended by itself was not signalled.
        let mut child = Command::new("/bin/sh").args(["-c", "exit 1"]).spawn().unwrap();
        child.wait().unwrap();
        assert!(!reap(&mut child, false).unwrap().1);
    }
}
