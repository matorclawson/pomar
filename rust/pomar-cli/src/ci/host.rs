//! Explicit native execution of trusted source only. Never a fallback for VM CI.
use super::*;
use std::{collections::BTreeMap, os::unix::process::ExitStatusExt};
pub(super) const SCHEMA: &str = "pomar.host-verify/v1";
const PROTECTED: &[&str] = &[
    "Makefile",
    "GNUmakefile",
    "tools/**",
    "scripts/**",
    ".githooks/**",
    ".github/**",
    "host/Package.swift",
    "host/Package.resolved",
    "rust/**/build.rs",
    "Cargo.lock",
    "rust/Cargo.lock",
];
fn invalid() -> io::Error {
    io::Error::other("invalid host verification arguments or policy")
}
fn sha(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn strings(v: &Value) -> Result<Vec<&str>> {
    v.as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|s| {
            s.as_str()
                .filter(|s| !s.is_empty() && !s.contains('\0'))
                .ok_or_else(invalid)
        })
        .collect()
}
// Component-wise matching, including zero directories for **.
fn matches_path(pattern: &str, path: &str) -> bool {
    let parts: Vec<_> = pattern.split('/').collect();
    let mut dp = vec![false; parts.len() + 1];
    dp[0] = true;
    for (i, p) in parts.iter().enumerate() {
        dp[i + 1] = dp[i] && *p == "**"
    }
    for segment in path.split('/') {
        let mut prev = dp[0];
        dp[0] = false;
        for (i, p) in parts.iter().enumerate() {
            let old = dp[i + 1];
            dp[i + 1] = if *p == "**" {
                dp[i] || old
            } else {
                prev && wild(p.as_bytes(), segment.as_bytes())
            };
            prev = old;
        }
    }
    dp[parts.len()]
}
fn wild(p: &[u8], s: &[u8]) -> bool {
    let (mut i, mut j, mut last, mut retry) = (0, 0, None, 0);
    while j < s.len() {
        if p.get(i) == Some(&b'*') {
            i += 1;
            last = Some(i);
            retry = j
        } else if p.get(i) == Some(&s[j]) || p.get(i) == Some(&b'?') {
            i += 1;
            j += 1
        } else if let Some(k) = last {
            retry += 1;
            j = retry;
            i = k
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == b'*')
}
struct Scratch(Option<PathBuf>);
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}
fn git(root: &Path, args: &[&str]) -> Result<String> {
    let mut child = Command::new("/usr/bin/git")
        .current_dir(root.join("work"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root.join("home"))
        .env("TMPDIR", root.join("tmp"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "fetch.fsckObjects=true",
            "-c",
            "gc.auto=0",
            "-c",
            "core.protectHFS=true",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut out = vec![];
    let res = child
        .stdout
        .take()
        .unwrap()
        .take(LIMIT + 1)
        .read_to_end(&mut out);
    let status = child.wait()?;
    ensure(
        res? <= LIMIT as usize && status.success(),
        "bundle or git operation failed",
    )?;
    String::from_utf8(out).map_err(|_| invalid())
}
fn checkout(
    root: &Path,
    commit: &str,
    base: Option<&str>,
    allow_root: bool,
    ack: bool,
    patterns: &[&str],
) -> Result<Option<String>> {
    git(root, &["init", "-q", "--template="])?;
    git(
        root,
        &[
            "fetch",
            "-q",
            "--no-tags",
            "--no-recurse-submodules",
            "../source.bundle",
            "+refs/heads/*:refs/remotes/source/*",
        ],
    )?;
    ensure(
        !git(
            root,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "--contains",
                commit,
                "refs/remotes/source/",
            ],
        )?
        .trim()
        .is_empty(),
        "commit outside bundle branches",
    )?;
    let line = git(root, &["rev-list", "--parents", "-n", "1", commit])?;
    let parent = line.split_whitespace().nth(1);
    let selected = base.or(parent);
    if let Some(b) = selected {
        ensure(sha(b) && b != commit, "invalid base")?;
        git(root, &["merge-base", "--is-ancestor", b, commit])?;
        let paths = git(
            root,
            &[
                "diff",
                "--no-renames",
                "--no-ext-diff",
                "--name-only",
                "-z",
                b,
                commit,
                "--",
            ],
        )?;
        if !ack {
            for path in paths.split_terminator('\0') {
                let folded = path.to_ascii_lowercase();
                ensure(
                    !patterns
                        .iter()
                        .any(|p| matches_path(&p.to_ascii_lowercase(), &folded)),
                    "protected build file changed, review and acknowledge exact commit",
                )?;
            }
        }
    } else {
        ensure(allow_root, "root commit requires --allow-root-commit")?
    }
    git(root, &["checkout", "--detach", "-q", commit])?;
    ensure(
        git(root, &["rev-parse", "HEAD"])?.trim() == commit,
        "checkout mismatch",
    )?;
    Ok(selected.map(str::to_owned))
}
fn execute(mut command: Command, seconds: u64) -> Result<(i32, bool, u128)> {
    #[cfg(target_os = "linux")]
    ensure(
        unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } == 0,
        "cannot supervise host group",
    )?;
    let start = Instant::now();
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let pg = -(child.id() as i32);
    let (exit, timed) = loop {
        if let Some(s) = child.try_wait()? {
            break (s.code().unwrap_or(128 + s.signal().unwrap_or(0)), false);
        }
        if start.elapsed() >= Duration::from_secs(seconds) {
            break (124, true);
        }
        thread::sleep(Duration::from_millis(10));
    };
    unsafe {
        libc::kill(pg, libc::SIGKILL);
    }
    child.wait()?;
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        while unsafe { libc::waitpid(pg, std::ptr::null_mut(), libc::WNOHANG) } > 0 {}
        if unsafe { libc::kill(pg, 0) } < 0
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            break;
        }
        ensure(Instant::now() < end, "host process group still alive")?;
        thread::sleep(Duration::from_millis(10));
    }
    Ok((exit, timed, start.elapsed().as_nanos()))
}
pub(crate) fn run(mut args: &[&str]) -> Result {
    let mut opts = BTreeMap::new();
    while let Some((&k, rest)) = args.split_first() {
        let v = match k {
            "--allow-root-commit" => {
                args = rest;
                "true"
            }
            "--bundle"
            | "--commit"
            | "--out"
            | "--host-profile"
            | "--base-commit"
            | "--ack-build-script-change"
            | "--timeout" => {
                let (&v, next) = rest.split_first().ok_or_else(invalid)?;
                args = next;
                v
            }
            _ => return Err(invalid()),
        };
        ensure(opts.insert(k, v).is_none(), "duplicate option")?;
    }
    let get = |k| opts.get(k).copied().ok_or_else(invalid);
    let commit = get("--commit")?;
    let ack = opts.get("--ack-build-script-change").copied();
    ensure(
        sha(commit) && ack.is_none_or(|a| a == commit),
        "expected exact commit",
    )?;
    let out = Path::new(get("--out")?);
    let parent = out.parent().ok_or_else(invalid)?;
    owner::private(parent)?;
    ensure(out.symlink_metadata().is_err(), "output exists")?;
    let file = owner::input(Path::new(get("--host-profile")?))?;
    let m = file.metadata()?;
    ensure(
        m.nlink() == 1
            && m.uid() == pomar_local::effective_uid()
            && matches!(m.mode() & 0o7777, 0o600 | 0o400)
            && m.len() <= 16384,
        "invalid profile custody",
    )?;
    let mut bytes = vec![];
    file.take(16385).read_to_end(&mut bytes)?;
    let profile: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    ensure(
        bytes.strip_suffix(b"\n").unwrap_or(&bytes) == profile.to_string().as_bytes()
            && profile.as_object().is_some_and(|m| {
                m.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "argv" | "env" | "timeout_seconds" | "rosetta" | "protected_globs"
                    )
                })
            }),
        "expected canonical host profile JSON",
    )?;
    let argv = strings(&profile["argv"])?;
    ensure(
        argv.first().is_some_and(|s| Path::new(s).is_absolute()),
        "absolute executable required",
    )?;
    let max = profile["timeout_seconds"].as_u64().ok_or_else(invalid)?;
    let seconds = opts
        .get("--timeout")
        .map(|s| s.parse::<u64>().map_err(|_| invalid()))
        .transpose()?
        .unwrap_or(max);
    ensure(
        (1..=3600).contains(&max) && (1..=max).contains(&seconds),
        "invalid timeout",
    )?;
    let ros = profile
        .get("rosetta")
        .map(|v| v.as_bool().ok_or_else(invalid))
        .transpose()?
        .unwrap_or(false);
    ensure(!ros || cfg!(target_os = "macos"), "Rosetta requires macOS")?;
    let mut patterns = PROTECTED.to_vec();
    if let Some(list) = profile.get("protected_globs") {
        for p in strings(list)? {
            ensure(
                !p.starts_with('/')
                    && !p.contains(['[', ']', '\\'])
                    && !p.split('/').any(|v| matches!(v, "" | "." | "..")),
                "invalid protected glob",
            )?;
            patterns.push(p);
        }
    }
    let mut cmd = if ros {
        let mut c = Command::new("/usr/bin/arch");
        c.args(["-x86_64", argv[0]]);
        c
    } else {
        Command::new(argv[0])
    };
    cmd.env_clear().args(&argv[1..]);
    for name in strings(&profile["env"])? {
        ensure(
            matches!(
                name,
                "PATH"
                    | "DEVELOPER_DIR"
                    | "SDKROOT"
                    | "LANG"
                    | "LC_ALL"
                    | "MACOSX_DEPLOYMENT_TARGET"
            ),
            "unauthorized host environment key",
        )?;
        let val = env::var_os(name).ok_or_else(invalid)?;
        if name == "PATH" {
            ensure(
                env::split_paths(&val).all(|p| p.is_absolute()),
                "relative PATH entry",
            )?
        }
        cmd.env(name, val);
    }
    let v = venue()?;
    let signing = key(&v, true)?;
    let dir = PathBuf::from(
        env::var_os("POMAR_TEST_TMP_ROOT")
            .or_else(|| env::var_os("TMPDIR"))
            .ok_or_else(invalid)?,
    );
    owner::private(&dir)?;
    let root = dir.join(persistent::random("verify")?);
    owner::before_create(&root)?;
    owner::mkdir(&root)?;
    let mut scratch = Scratch(Some(root.clone()));
    owner::location(&root)?;
    for sub in ["work", "home", "tmp"] {
        owner::mkdir(&root.join(sub))?
    }
    let mut src = owner::input(Path::new(get("--bundle")?))?;
    let mut copy = File::options()
        .create_new(true)
        .write(true)
        .read(true)
        .mode(0o600)
        .open(root.join("source.bundle"))?;
    io::copy(&mut src, &mut copy)?;
    std::io::Seek::rewind(&mut copy)?;
    let bundle = owner::digest(&mut copy)?;
    drop(copy);
    let base = checkout(
        &root,
        commit,
        opts.get("--base-commit").copied(),
        opts.contains_key("--allow-root-commit"),
        ack.is_some(),
        &patterns,
    )?;
    cmd.current_dir(root.join("work"))
        .env("HOME", root.join("home"))
        .env("TMPDIR", root.join("tmp"));
    let (exit, timed, duration) = execute(cmd, seconds)?;
    fs::remove_dir_all(&root)?;
    scratch.0 = None;
    let body = json!({"schema":SCHEMA,"execution_domain":"host-allowlisted","host_profile_sha256":hash(&bytes),"bundleSHA256":bundle,"sourceSHA":commit,"baseSHA":base,"argv":argv,"rosetta":ros,"exit":exit,"duration_ns":duration,"timeout_seconds":seconds,"timed_out":timed,"acknowledged_commit":ack});
    let doc = sign(&signing, &body);
    let tmp = parent.join(persistent::random("receipt")?);
    save(&tmp, &doc)?;
    let link = fs::hard_link(&tmp, out);
    fs::remove_file(tmp)?;
    link?;
    File::open(parent)?.sync_all()?;
    println!(
        "{}",
        json!({"execution_domain":"host-allowlisted","exit":exit,"timed_out":timed,"receipt":out})
    );
    ensure(exit == 0, "host check failed, signed receipt saved")
}
#[test]
fn glob_edges() {
    for p in ["rust/build.rs", "rust/a/b/build.rs"] {
        assert!(matches_path("rust/**/build.rs", p))
    }
    assert!(!matches_path("rust/*/build.rs", "rust/a/b/build.rs"));
    assert!(matches_path("tools/**", "tools"));
    assert!(matches_path("a/b?.*", "a/b1.foo"));
}
