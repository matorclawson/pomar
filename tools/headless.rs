use super::*;
use std::io::BufRead;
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
    export(
        Path::new("/work"),
        Path::new("/tmp"),
        &Path::new("/pomar/outputs/.pomar-stage").join(name),
    )
}

const PATCH_LIMIT: u64 = 8 * 1024 * 1024;

fn export(work: &Path, scratch: &Path, output: &Path) -> io::Result<()> {
    // Only the launcher opens the protected artifact. Never reuse a previous file.
    let mut file = fs::File::create_new(output)?;
    let result = (|| {
        let mut nonce = [0; 16];
        fs::File::open("/dev/urandom")?.read_exact(&mut nonce)?;
        let dir = scratch.join(format!(".pomar-diff-{:032x}", u128::from_ne_bytes(nonce)));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let result =
            chown(&dir, Some(1000), Some(1000)).and_then(|_| snapshot(work, &dir, &mut file));
        // Remove the index, lock files and loose blobs even if staging failed.
        fs::remove_dir_all(&dir)?;
        result?;
        file.sync_all()?;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        chown(output, Some(1000), Some(1000))
    })();
    if result.is_err() {
        fs::remove_file(output)?;
    }
    result
}

fn snapshot(work: &Path, dir: &Path, file: &mut fs::File) -> io::Result<()> {
    let git_dir = work.join(".git");
    require(fs::symlink_metadata(&git_dir)?.is_dir())?;
    let index = dir.join("index");
    let objects = dir.join("objects");
    let child = |program: &str| {
        let mut cmd = Command::new(program);
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("HOME", "/nonexistent")
            .env("TMPDIR", dir)
            .uid(1000)
            .gid(1000)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::null());
        cmd
    };
    // git add writes blobs as well as the index. Read existing objects through
    // alternates and direct every new object to the private temporary store.
    require(child("/bin/mkdir").arg(&objects).status()?.success())?;
    let git = || {
        let mut cmd = child("/usr/bin/git");
        cmd.arg("-C")
            .arg(work)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.ignorestat=false",
                "-c",
                "core.splitIndex=false",
                "-c",
                "gc.auto=0",
            ])
            .env("GIT_INDEX_FILE", &index)
            .env("GIT_OBJECT_DIRECTORY", &objects)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", git_dir.join("objects"));
        cmd
    };
    let seed = git_dir.join("index");
    match fs::symlink_metadata(&seed) {
        Ok(m) => {
            require(m.is_file())?;
            // Read the agent-controlled index only as the unprivileged seat.
            require(child("/bin/cp").arg(seed).arg(&index).status()?.success())?;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            require(git().args(["read-tree", "HEAD"]).status()?.success())?;
        }
        Err(e) => return Err(e),
    }
    clear_assume_unchanged(&git)?;
    // Even a read-only loose object can have its timestamps refreshed by its
    // owner. Hide alternates during add, then restore them for the HEAD diff.
    require(
        git()
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
            .args(["add", "-A", "--", "."])
            .status()?
            .success(),
    )?;
    let mut job = git()
        .args([
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "HEAD",
            "--",
        ])
        .stdout(Stdio::piped())
        .spawn()?;
    let copied = io::copy(&mut job.stdout.take().unwrap().take(PATCH_LIMIT + 1), file);
    if !matches!(copied, Ok(n) if n <= PATCH_LIMIT) {
        let _ = job.kill();
    }
    let status = job.wait()?;
    require(copied? <= PATCH_LIMIT && status.success())
}

fn clear_assume_unchanged(git: impl Fn() -> Command) -> io::Result<()> {
    // Lowercase ls-files tags identify assume-unchanged entries. Keep paths
    // NUL-delimited so spaces, newlines and non-UTF-8 bytes survive intact.
    let mut list = git()
        .args(["ls-files", "-v", "-z"])
        .stdout(Stdio::piped())
        .spawn()?;
    let result = (|| {
        let mut entries = io::BufReader::new(list.stdout.take().unwrap());
        let mut clear = git()
            .args(["update-index", "--no-assume-unchanged", "-z", "--stdin"])
            .stdin(Stdio::piped())
            .spawn()?;
        let written = (|| {
            let mut input = clear.stdin.take().unwrap();
            let mut entry = Vec::new();
            while entries.read_until(0, &mut entry)? != 0 {
                require(entry.len() >= 4 && entry[1] == b' ' && entry.last() == Some(&0))?;
                if entry[0].is_ascii_lowercase() {
                    input.write_all(&entry[2..])?;
                }
                entry.clear();
            }
            Ok::<(), io::Error>(())
        })();
        let status = clear.wait()?;
        written?;
        require(status.success())
    })();
    let status = list.wait()?;
    result?;
    require(status.success())
}

#[cfg(test)]
#[path = "headless_diff_tests.rs"]
mod diff_tests;
