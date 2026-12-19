// Runs as the root supervisor in a dedicated disposable VM. No shell interpolation.
use super::*;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
unsafe extern "C" {
    fn prctl(option: i32, arg: u64, b: u64, c: u64, d: u64) -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
}
// Store no free-form guest text. Keep up to 32 exact event names per stream.
fn count(mut reader: impl Read) -> io::Result<(u64, Vec<&'static str>)> {
    let mut total = 0;
    let mut events = Vec::new();
    let mut buf = [0; 8192];
    let mut line = Vec::with_capacity(32);
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        for &b in &buf[..n] {
            if events.len() == 32 {
                break;
            }
            if b == b'\n' {
                let event = match line.as_slice() {
                    b"POMAR_CI build" => Some("build"),
                    b"POMAR_CI test" => Some("test"),
                    b"POMAR_CI lint" => Some("lint"),
                    b"POMAR_CI package" => Some("package"),
                    b"POMAR_CI warning" => Some("warning"),
                    b"POMAR_CI error" => Some("error"),
                    _ => None,
                };
                if let Some(event) = event {
                    events.push(event)
                }
                line.clear()
            } else if line.len() < 32 {
                line.push(b);
            }
        }
    }
    Ok((total, events))
}
pub fn run(a: &[String]) -> io::Result<()> {
    require(a.len() >= 3)?;
    let seconds = a[0].parse::<u64>().map_err(io::Error::other)?;
    let n = a[1].parse::<usize>().map_err(io::Error::other)?;
    require((1..=3600).contains(&seconds) && n <= 15 && a.len() > n + 2)?;
    let names = &a[2..2 + n];
    for s in names {
        require(
            !s.is_empty()
                && s.len() <= 128
                && !s.contains("..")
                && s.as_bytes()[0].is_ascii_alphanumeric()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                && s != "ci.json",
        )?;
    }
    let cmd = &a[2 + n..];
    let stage = Path::new("/pomar/outputs/.pomar-stage");
    let out = Path::new("/pomar/out");
    let m = stage.symlink_metadata()?;
    require(m.is_dir() && m.uid() == 0 && m.mode() & 0o777 == 0o700 && remaining()? == 0)?;
    // Linux PR_SET_CHILD_SUBREAPER and PR_SET_NO_NEW_PRIVS.
    unsafe {
        require(prctl(36, 1, 0, 0, 0) == 0 && prctl(38, 1, 0, 0, 0) == 0)?;
        umask(0o077);
    }
    if Path::new("/run/pomar/cancel").exists() {
        let path = stage.join("ci.json");
        let mut f = fs::File::create_new(&path)?;
        f.write_all(br#"{"exit":137,"reason":"cancelled","remaining":0,"stdout_bytes":0,"stderr_bytes":0,"duration_ns":0}"#)?;
        f.sync_all()?;
        chown(path, Some(1000), Some(1000))?;
        std::process::exit(10)
    }
    let start = Instant::now();
    let mut child = Command::new(&cmd[0])
        .args(&cmd[1..])
        .env_clear()
        .env("PATH", "/usr/local/go/bin:/usr/local/bin:/usr/bin:/bin")
        .env("CI", "true")
        .env("HOME", "/pomar/job")
        .env("POMAR_OUTPUTS", out)
        .current_dir("/work")
        .uid(1000)
        .gid(1000)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let so = std::thread::spawn(move || count(stdout));
    let se = std::thread::spawn(move || count(stderr));
    let mut reason = "exit";
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        if Path::new("/run/pomar/cancel").exists() {
            reason = "cancelled"
        } else if start.elapsed() >= Duration::from_secs(seconds) {
            reason = "timeout"
        }
        if reason != "exit" {
            child.kill()?;
            break child.wait()?;
        }
        sleep(Duration::from_millis(30))
    };
    // Kill only this job's group. Refuse export if a detached worker remains.
    unsafe {
        kill(-(child.id() as i32), 9);
    }
    for _ in 0..100 {
        while unsafe { waitpid(-1, std::ptr::null_mut(), 1) } > 0 {}
        if remaining()? == 0 {
            break;
        }
        sleep(Duration::from_millis(20))
    }
    require(remaining()? == 0)?;
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    let (stdout, out_events) = so.join().map_err(|_| io::Error::other("stdout"))??;
    let (stderr, err_events) = se.join().map_err(|_| io::Error::other("stderr"))??;
    let mut report = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(stage.join("ci.json"))?;
    writeln!(report,"{{\"exit\":{code},\"reason\":\"{reason}\",\"remaining\":0,\"stdout_events\":{out_events:?},\"stderr_events\":{err_events:?},\"stdout_bytes\":{stdout},\"stderr_bytes\":{stderr},\"duration_ns\":{}}}",start.elapsed().as_nanos())?;
    report.sync_all()?;
    chown(stage.join("ci.json"), Some(1000), Some(1000))?;
    if code != 0 || reason != "exit" {
        std::process::exit(10)
    }
    let mut total = 0;
    for name in names {
        let p = out.join(name);
        let m = p.symlink_metadata()?;
        require(m.is_file() && m.uid() == 1000 && m.nlink() == 1 && m.len() <= 8 << 20)?;
        total += m.len();
        require(total <= 16 << 20)?;
        fs::rename(p, stage.join(name))?;
    }
    Ok(())
}
