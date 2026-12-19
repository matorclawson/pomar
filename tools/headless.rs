use super::*;
use std::os::unix::fs::DirBuilderExt;
const ROOT: &str = "/run/pomar-cred";
pub fn mount_ok() -> io::Result<()> {
    let st = fs::symlink_metadata(ROOT)?;
    require(
        st.is_dir()
            && st.uid() == 0
            && st.mode() & 0o777 == 0o700
            && fs::read_to_string("/proc/mounts")?.lines().any(|line| {
                let f: Vec<_> = line.split_whitespace().collect();
                f.len() >= 4
                    && f[1] == ROOT
                    && f[2] == "tmpfs"
                    && ["nosuid", "nodev", "noexec"]
                        .iter()
                        .all(|x| f[3].split(',').any(|y| y == *x))
            }),
    )
}
pub fn stage(agent: &str, size: usize) -> io::Result<()> {
    mount_ok()?;
    require(size > 0 && size <= 4194304)?;
    let mut data = vec![0u8; size];
    io::stdin().read_exact(&mut data)?;
    let mut input = &data[..];
    let mut env = vec![];
    let vendor = match agent {
        "agy" => ".gemini/antigravity-cli",
        "codex" => ".codex",
        "claude" => ".claude",
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let home = Path::new(ROOT).join("home");
    let state = home.join(vendor);
    fn mkdir(d: &Path) -> io::Result<()> {
        if d == Path::new(ROOT) || d.exists() {
            return Ok(());
        }
        mkdir(d.parent().unwrap())?;
        fs::DirBuilder::new().mode(0o700).create(d)?;
        chown(d, Some(1000), Some(1000))
    }
    mkdir(&state)?;
    let prefix = format!("PM13 {agent}\n");
    require(input.starts_with(prefix.as_bytes()))?;
    input = &input[prefix.len()..];
    while !input.is_empty() {
        let mut b = [0; 4];
        input.read_exact(&mut b)?;
        let n = u32::from_be_bytes(b) as usize;
        input.read_exact(&mut b)?;
        let m = u32::from_be_bytes(b) as usize;
        require(n > 1 && n <= 512 && input.len() >= n + m)?;
        let key = std::str::from_utf8(&input[..n]).map_err(|_| io::ErrorKind::InvalidData)?;
        let val = &input[n..n + m];
        input = &input[n + m..];
        if let Some(k) = key.strip_prefix('@') {
            require(!val.contains(&0) && !k.contains('='))?;
            env.extend_from_slice(k.as_bytes());
            env.push(b'=');
            env.extend_from_slice(val);
            env.push(0);
        } else {
            let rel = key.strip_prefix('/').ok_or(io::ErrorKind::InvalidData)?;
            require(rel.split('/').all(|x| !matches!(x, "" | "." | "..")))?;
            let p = state.join(rel);
            mkdir(p.parent().unwrap())?;
            let mut f = fs::File::create_new(&p)?;
            f.write_all(val)?;
            fs::set_permissions(&p, fs::Permissions::from_mode(0o600))?;
            chown(p, Some(1000), Some(1000))?;
        }
    }
    let mut f = fs::File::create_new(Path::new(ROOT).join("env"))?;
    f.write_all(&env)?;
    // Root owns the mount and env record. Only the job home is delegated.
    fs::set_permissions(
        Path::new(ROOT).join("env"),
        fs::Permissions::from_mode(0o600),
    )?;
    fs::set_permissions(ROOT, fs::Permissions::from_mode(0o710))?;
    chown(ROOT, None, Some(1000))
}
pub fn diff(name: &str) -> io::Result<()> {
    require(
        name.len() == 22
            && name.starts_with("patch-")
            && name[6..].bytes().all(|b| b.is_ascii_hexdigit()),
    )?;
    let p = Path::new("/pomar/outputs/.pomar-stage").join(name);
    let mut file = fs::File::create_new(&p)?;
    let mut job = Command::new("/usr/bin/git")
        .args([
            "-C",
            "/work",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "HEAD",
            "--",
        ])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", "/nonexistent")
        .uid(1000)
        .gid(1000)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let n = io::copy(&mut job.stdout.take().unwrap().take(8388609), &mut file)?;
    if n > 8388608 {
        let _ = job.kill();
    }
    require(job.wait()?.success() && n <= 8388608)?;
    file.sync_all()?;
    chown(p, Some(1000), Some(1000))
}
