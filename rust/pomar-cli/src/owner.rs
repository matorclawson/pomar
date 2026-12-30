use super::*;
use sha2::{Digest, Sha256};
use std::{
    env,
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
};
const ENV: &[&str] = &[
    "POMAR_HOME",
    "POMAR_ROOT",
    "POMAR_VENUE",
    "POMAR_SESSION_ROOT",
    "POMAR_AGENT_ROOT",
    "POMAR_STORE",
];
pub(super) const MARKERS: &[&str] = &[
    "sessions.sock",
    "sessions",
    "seats",
    "environments",
    "workspace.ext4",
    "manager.sock",
    "seat.lock",
    "sessions.lock",
    "agent.sock",
    "seat.json",
    "agent-host.sock",
    "live-seats",
];
pub fn private(p: &Path) -> Result {
    let m = p.symlink_metadata()?;
    ensure(
        p.is_absolute()
            && p.canonicalize()?.as_os_str() == p.as_os_str()
            && m.is_dir()
            && m.uid() == pomar_local::effective_uid()
            && m.mode() & 0o7777 == 0o700,
        "expected canonical private 0700 directory",
    )
}
pub(super) fn overlap(a: &Path, b: &Path) -> bool {
    let a = PathBuf::from(a.to_string_lossy().to_lowercase());
    let b = PathBuf::from(b.to_string_lossy().to_lowercase());
    a.starts_with(&b) || b.starts_with(&a)
}
const SCRATCH: &str = "/Users/Shared/zeo/tmp";
fn trusted_parent(root: &Path) -> Result {
    let st = root.symlink_metadata()?;
    ensure(
        root.is_absolute()
            && root.canonicalize()?.as_os_str() == root.as_os_str()
            && st.is_dir()
            && st.uid() == pomar_local::effective_uid()
            && matches!(st.mode() & 0o7777, 0o700 | 0o755),
        "invalid scratch ancestor",
    )
}
fn shared_tree(p: &Path) -> Result {
    let root = Path::new(SCRATCH);
    ensure(
        p.starts_with(root) && p != root,
        "protected shared location",
    )?;
    trusted_parent(root)?;
    let base = root.parent().unwrap().symlink_metadata()?;
    ensure(
        base.is_dir()
            && (base.uid() == 0 || base.uid() == pomar_local::effective_uid())
            && base.mode() & 0o022 == 0,
        "unsafe scratch ancestor",
    )?;
    for a in p.ancestors().skip(1).take_while(|a| *a != root) {
        private(a)?
    }
    Ok(())
}
fn shared(p: &Path) -> bool {
    overlap(p, Path::new("/Users/Shared"))
}
pub(crate) fn before_create(p: &Path) -> Result {
    let parent = p
        .parent()
        .ok_or_else(|| io::Error::other("invalid parent"))?;
    ensure(
        parent.canonicalize()?.as_os_str() == parent.as_os_str(),
        "canonical venue parent required",
    )?;
    if shared(p) {
        shared_tree(p)?;
    }
    Ok(())
}
pub(crate) fn venue_path(p: &Path) -> Result {
    if shared(p) {
        check_location(p, true)?
    }
    Ok(())
}
pub(crate) fn location(p: &Path) -> Result {
    check_location(p, false)
}
fn check_location(p: &Path, venue: bool) -> Result {
    private(p)?;
    if shared(p) {
        shared_tree(p)?;
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("missing home directory"))?;
    let mut roots = vec![
        home.join(".pomar"),
        home.join(".local/state/pomar"),
        home.join("Library/Application Support/Pomar"),
        home.join("Library/Application Support/ac.zeo.pomar"),
        home.join("Library/Logs/ac.zeo/pomar"),
        home.join(".config/ac.zeo/pomar"),
    ];
    roots.extend(
        ENV.iter()
            .filter(|key| {
                !venue
                    || **key != "POMAR_VENUE"
                    || env::var_os("POMAR_VENUE").as_deref() != Some(p.as_os_str())
            })
            .filter_map(env::var_os)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
    );
    if let Some(z) = env::var_os("ZEO_ROOT") {
        roots.push(PathBuf::from(z).join("state/pomar"))
    }
    for r in roots {
        ensure(
            r.is_absolute() && !overlap(p, &r),
            "protected Pomar location",
        )?;
        let mut q = r.as_path();
        while !q.try_exists()? {
            q = q
                .parent()
                .ok_or_else(|| io::Error::other("invalid production root"))?
        }
        let resolved = q
            .canonicalize()?
            .join(r.strip_prefix(q).map_err(io::Error::other)?);
        ensure(!overlap(p, &resolved), "protected Pomar alias")?;
    }
    for a in p.ancestors().filter(|a| a.parent().is_some()) {
        for n in MARKERS {
            ensure(
                matches!(a.join(n).symlink_metadata(),Err(ref e) if e.kind()==io::ErrorKind::NotFound),
                "existing seat state",
            )?;
        }
    }
    Ok(())
}
pub fn empty(d: &Path) -> Result {
    location(d)?;
    venue::sockets(d, false)?;
    ensure(d.read_dir()?.next().is_none(), "scratch root occupied")
}
pub fn mkdir(d: &Path) -> Result {
    fs::DirBuilder::new().mode(0o700).create(d)
}
pub(crate) fn input(p: &Path) -> Result<File> {
    ensure(
        p.is_absolute() && p.canonicalize()?.as_os_str() == p.as_os_str(),
        "input path must be canonical",
    )?;
    let f = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)?;
    ensure(f.metadata()?.is_file(), "regular input required")?;
    Ok(f)
}
pub(crate) fn digest(f: &mut File) -> Result<String> {
    let mut h = Sha256::new();
    io::copy(f, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
fn approved(p: &Path) -> Result<File> {
    let f = input(p)?;
    let m = f.metadata()?;
    ensure(
        m.uid() == pomar_local::effective_uid()
            && m.nlink() == 1
            && m.mode() & 0o222 == 0
            && m.len() > 0,
        "expected read-only single-link seed file",
    )?;
    Ok(f)
}
fn stamp(m: &fs::Metadata) -> Value {
    json!({"dev":m.dev() as u32,"ino":m.ino(),"size":m.len(),"mtime":m.mtime(),"mtimeNs":m.mtime_nsec(),"ctime":m.ctime(),"ctimeNs":m.ctime_nsec(),"mode":m.mode(),"uid":m.uid(),"links":m.nlink()})
}
pub(crate) fn token(o: &Value, m: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(json!(["pomar-seed-v1", o["base"], o["baseSHA256"], m]).to_string())
    )
}
pub fn seal(mut o: Value) -> Result<String> {
    o.as_object_mut()
        .ok_or_else(|| io::Error::other("invalid profile"))?
        .remove("baseSealSHA256");
    let (_fd, m) = seed(None, &o)?;
    Ok(token(&o, &m))
}
pub(crate) fn unchanged(base: &Path, f: &File, m: &Value) -> Result {
    ensure(
        stamp(&f.metadata()?) == *m && stamp(&base.symlink_metadata()?) == *m,
        "seed changed",
    )
}
pub(crate) fn seed(d: Option<&Path>, o: &Value) -> Result<(File, Value)> {
    let base = Path::new(field(o, "base")?);
    let parent = base
        .parent()
        .ok_or_else(|| io::Error::other("missing seed"))?;
    location(parent)?;
    ensure(
        !d.is_some_and(|scratch| overlap(parent, scratch))
            && parent.read_dir()?.count() == 3
            && base == parent.join("base.img")
            && Path::new(field(o, "store")?) == parent.join("store"),
        "invalid seed layout",
    )?;
    private(&parent.join("store"))?;
    let mut pin = String::new();
    approved(&parent.join(".pomar-disposable-trial"))?
        .take(67)
        .read_to_string(&mut pin)?;
    ensure(
        pin.len() <= 66 && pin.trim() == field(o, "baseSHA256")?,
        "base approval mismatch",
    )?;
    let mut f = approved(base)?;
    f.try_lock_shared()
        .map_err(|_| io::Error::other("base is locked"))?;
    let meta = f.metadata()?;
    ensure(meta.mode() & 0o7777 == 0o400, "base must be 0400")?;
    let m = stamp(&meta);
    if o.get("baseSealSHA256").is_some() {
        ensure(
            field(o, "baseSealSHA256")? == token(o, &m),
            "stale seed seal",
        )?;
    } else {
        ensure(digest(&mut f)? == pin.trim(), "base hash mismatch")?;
    }
    unchanged(base, &f, &m)?;
    Ok((f, m))
}
#[cfg(target_os = "macos")]
pub(crate) fn clone_blob(f: &File, target: &Path) -> Result<bool> {
    use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};
    let dir = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(target.parent().unwrap())?;
    let name = std::ffi::CString::new(target.file_name().unwrap().as_bytes())?;
    // SAFETY: both descriptors and the leaf name outlive fclonefileat.
    if unsafe { libc::fclonefileat(f.as_raw_fd(), dir.as_raw_fd(), name.as_ptr(), 0) } == 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::EXDEV | libc::ENOTSUP | libc::EOPNOTSUPP) => Ok(false),
        _ => Err(e),
    }
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn clone_blob(_: &File, _: &Path) -> Result<bool> {
    Ok(false)
}
pub(crate) fn copy_store(src: &Path, dst: &Path, depth: usize) -> Result<(u64, u64)> {
    use std::os::unix::fs::PermissionsExt;
    let (mut cloned, mut copied) = (0, 0);
    ensure(depth < 64, "store nesting limit")?;
    for e in src.read_dir()? {
        let e = e?;
        let name = e.file_name();
        let s = name.to_string_lossy().to_lowercase();
        ensure(
            !MARKERS.contains(&s.as_str()) && !s.starts_with("vm-status-"),
            "retained marker in store",
        )?;
        let m = e.path().symlink_metadata()?;
        ensure(
            m.uid() == pomar_local::effective_uid() && m.mode() & 0o022 == 0,
            "store entry custody",
        )?;
        let target = dst.join(name);
        if m.is_dir() {
            mkdir(&target)?;
            let (c, b) = copy_store(&e.path(), &target, depth + 1)?;
            cloned += c;
            copied += b;
        } else {
            ensure(
                m.is_file() && m.nlink() == 1,
                "special or linked store entry",
            )?;
            let mut f = input(&e.path())?;
            ensure(
                f.metadata()?.ino() == m.ino() && f.metadata()?.dev() == m.dev(),
                "store changed",
            )?;
            let out = if clone_blob(&f, &target)? {
                cloned += 1;
                input(&target)?
            } else {
                let mut out = File::options()
                    .create_new(true)
                    .write(true)
                    .mode(0o600)
                    .open(&target)?;
                io::copy(&mut f, &mut out)?;
                copied += 1;
                out
            };
            let x = out.metadata()?;
            ensure(
                x.is_file()
                    && x.nlink() == 1
                    && x.uid() == m.uid()
                    && x.len() == m.len()
                    && (x.dev(), x.ino()) != (m.dev(), m.ino())
                    && stamp(&m) == stamp(&f.metadata()?),
                "store copy changed",
            )?;
            out.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok((cloned, copied))
}
pub(crate) fn branch(f: impl Read, sha: &str) -> Result {
    let mut header = vec![];
    for byte in io::BufReader::new(f).take(1024 * 1024).bytes() {
        header.push(byte?);
        if header.ends_with(b"\n\n") {
            break;
        }
    }
    let s = std::str::from_utf8(&header).map_err(|_| io::Error::other("bad bundle header"))?;
    ensure(
        sha.len() == 40
            && sha.bytes().all(|b| b.is_ascii_hexdigit())
            && s.ends_with("\n\n")
            && matches!(
                s.lines().next(),
                Some("# v2 git bundle" | "# v3 git bundle")
            )
            && s.lines().any(|l| {
                l.strip_prefix(sha)
                    .and_then(|s| s.strip_prefix(" refs/heads/"))
                    .is_some_and(|b| !b.is_empty())
            }),
        "sourceBundle must advertise sourceSHA under refs/heads/* (HEAD alone is insufficient)",
    )
}
pub fn kit() -> Result<PathBuf> {
    Ok(env::current_exe()?.parent().unwrap().to_owned())
}
/// The only destinations a harness needs to reach its model.
pub(crate) fn vendor_hosts(agent: &str) -> Option<&'static [&'static str]> {
    match agent {
        "agy" => Some(&[
            "cloudcode-pa.googleapis.com",
            "daily-cloudcode-pa.googleapis.com",
            "oauth2.googleapis.com",
            "www.googleapis.com",
        ]),
        "claude" => Some(&["api.anthropic.com"]),
        "codex" => Some(&["api.openai.com", "chatgpt.com"]),
        _ => None,
    }
}
// A profile that names an envelope may hold nothing wider than it allows.
fn envelope(o: &Value, agent: &str) -> Result {
    let Some(name) = o.get("envelope") else {
        return Ok(());
    };
    ensure(name == "reviewer", "unknown envelope")?;
    ensure(
        o.get("mounts").is_none() && o.get("cdp").is_none(),
        "reviewer envelope refuses mounts and cdp",
    )?;
    // Without this a guest can fetch Go modules whatever allowedHosts says.
    ensure(
        o["strictModuleProxy"] == true,
        "reviewer envelope requires strictModuleProxy",
    )?;
    let vendor = vendor_hosts(agent).unwrap_or_default();
    ensure(
        o["allowedHosts"].as_array().is_some_and(|hosts| {
            hosts
                .iter()
                .all(|h| h.as_str().is_some_and(|h| vendor.contains(&h)))
        }),
        "reviewer envelope allows only the model vendor's hosts",
    )
}
pub(crate) fn validate_profile(o: &Value) -> Result {
    let agent = field(o, "agent")?.to_owned();
    ensure(harness(&agent), "unsupported harness")?;
    if agent == "agy" {
        let v = field(o, "agentVersion")?;
        ensure(
            v.len() <= 32
                && v.contains('.')
                && v.split('.')
                    .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())),
            "invalid agy version",
        )?;
    }
    let mut keys = vec![
        "store",
        "base",
        "baseSHA256",
        "kernel",
        "initRef",
        "initDigest",
        "imageRef",
        "imageDigest",
        "codexArchive",
        "codexArchiveSHA256",
        "sourceBundle",
        "sourceSHA",
        "cpus",
        "memoryBytes",
        "agent",
        "allowedHosts",
    ];
    // Older owners reject this extra field rather than enabling unrestricted
    // module fetches when handed a declaratively provisioned profile.
    for key in ["mounts", "cdp", "diskSync", "envelope"] {
        if o.get(key).is_some() {
            keys.push(key);
        }
    }
    if o["strictModuleProxy"] == true {
        keys.push("strictModuleProxy");
    }
    if agent != "codex" {
        keys.push("agentVersion")
    }
    ensure(
        o.as_object()
            .is_some_and(|m| m.len() == keys.len() && keys.iter().all(|k| m.contains_key(*k))),
        "unexpected or missing profile fields",
    )?;
    ensure(
        o.get("diskSync").is_none_or(|m| m == "full"),
        "diskSync must be full",
    )?;
    envelope(o, &agent)?;
    Ok(())
}
pub(crate) fn config(d: &Path, mut o: Value, keep: bool) -> Result<(Value, Vec<String>)> {
    let bin = kit()?;
    if o.get("mounts").is_some() || o.get("cdp").is_some() {
        let root = PathBuf::from(env::var_os("POMAR_VENUE")
            .ok_or_else(|| io::Error::other("retained venue required"))?);
        shares::verify(&o, &root)?;
    }
    let mut names = vec![];
    for v in o["allowedHosts"]
        .as_array()
        .ok_or_else(|| io::Error::other("missing allowedHosts"))?
    {
        let name = v.as_str().unwrap_or("");
        ensure(proxy::host(name), "exact lowercase DNS names required")?;
        names.push(name.to_owned())
    }
    validate_profile(&o)?;
    branch(
        input(Path::new(field(&o, "sourceBundle")?))?,
        field(&o, "sourceSHA")?,
    )?;
    input(Path::new(field(&o, "kernel")?))?;
    ensure(
        digest(&mut input(Path::new(field(&o, "codexArchive")?))?)?
            == field(&o, "codexArchiveSHA256")?,
        "archive digest mismatch",
    )?;
    let guest = bin.join("guestd");
    let launch = bin.join("launch");
    ensure(
        digest(&mut input(&guest)?)?
            == "32ee78bb5de2517600001bb327760b8e0ca94d10389b83c1d3e4585407cb64b2",
        "guest digest mismatch",
    )?;
    let launcher_sha = digest(&mut input(&launch)?)?;
    let mut random = [0; 24];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    for (idx, (key, prefix)) in [
        ("environment", "trial-"),
        ("session", "s-"),
        ("incarnation", "i-"),
    ]
    .iter()
    .enumerate()
    {
        let n = u64::from_le_bytes(random[idx * 8..idx * 8 + 8].try_into().unwrap());
        o[*key] = json!(format!("{prefix}{n:016x}"));
    }
    o["directory"] = json!(d);
    for (k, v) in [
        ("store", "store"),
        ("rootfs", "work.img"),
        ("controlSocket", "agent.sock"),
        ("egressSocket", "egress.sock"),
        ("goProxySocket", "go.sock"),
    ] {
        o[k] = json!(d.join(v))
    }
    let hash = o["baseSHA256"].take();
    o.as_object_mut().unwrap().remove("cdp");
    o.as_object_mut().unwrap().remove("allowedHosts");
    o.as_object_mut().unwrap().remove("strictModuleProxy");
    o.as_object_mut().unwrap().remove("envelope");
    o.as_object_mut().unwrap().remove("baseSHA256");
    Ok((
        json!({"options":o,"baseSHA256":hash,"scratchRoot":d,"disposable":true,"keepFailedScratch":keep,"guestd":guest,"launcher":launch,"launcherSHA256":launcher_sha}),
        names,
    ))
}
static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed)
}
pub fn signals() {
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        unsafe {
            libc::signal(sig, stop as *const () as libc::sighandler_t);
        }
    }
}
pub fn stopping() -> bool {
    STOP.load(Ordering::Relaxed)
}
/// How the reaped guest supervisor ended. Only known names with bounded
/// numbers pass, and the scopes are stated here rather than read.
fn supervisor(v: &Value) -> Option<Value> {
    if v["unavailable"] == 1 {
        return Some(json!({"unavailable":true}));
    }
    let mut out = serde_json::Map::new();
    for (name, max) in [
        ("exit_code", 255),
        ("signal", 128),
        ("max_rss_kib", 1 << 53),
        ("oom_kill_before", 1 << 53),
        ("oom_kill_after", 1 << 53),
        ("terminated_by_launcher", 1),
    ] {
        if let Some(n) = v[name].as_u64().filter(|n| *n <= max) {
            out.insert(name.into(), json!(n));
        }
    }
    if out.is_empty() {
        return None;
    }
    out.insert("reaped".into(), json!("guestd"));
    out.insert("max_rss_scope".into(), json!("launcher_children"));
    out.insert("oom_scope".into(), json!("guest"));
    Some(Value::Object(out))
}
fn classified(d: &Path) -> Option<Value> {
    if let Ok(v) = read(&d.join("diagnostic.json")) {
        let stage = v["stage"].as_str().unwrap_or("");
        let reason = v["reason"].as_str().unwrap_or("");
        if [
            "ci-setup",
            "ci-cancel",
            "retained-prepare",
            "seat-refresh",
            "seat-refresh-apply",
            "agent-setup",
            "trial-prepare",
            "trial-ready",
            "trial-stop",
            "trial-health",
            "share-check",
        ]
        .contains(&stage)
            && [
                "hash-guest",
                "hash-launch",
                "socket-go",
                "socket-egress",
                "socket-agent",
                "mount",
                "link-go",
                "link-egress",
                "output-dir",
                "stage-dir",
                "supervisor",
                "health",
                "health-socket",
                "health-proxy",
                "health-supervisor",
                "setup",
                "stop",
                "unknown",
            ]
            .contains(&reason)
        {
            let code = v["exit"].as_i64().filter(|n| (-1..=255).contains(n))?;
            let detail = match v["detail"].as_str() {
                Some(x @ ("permission" | "missing" | "exists" | "digest" | "timeout" | "git")) => x,
                _ => "failed",
            };
            let mut found = json!({"stage":stage,"reason":reason,"exit":code,"detail":detail});
            if let Some(process) = supervisor(&v["process"]) {
                found["process"] = process;
            }
            return Some(found);
        }
    }
    None
}

pub fn annotate(r: &mut Value, d: &Path, status: Option<Value>) {
    if let Some(diag) = classified(d) {
        r["diagnostic"] = diag;
    }
    if let Some(st) = status {
        r["host_phase"] = json!(recovery::phase(&st));
    }
}

pub fn diagnostic(d: &Path) {
    if let Some(v) = classified(d) {
        let stage = v["stage"].as_str().unwrap();
        let reason = v["reason"].as_str().unwrap();
        let code = &v["exit"];
        let detail = match v["detail"].as_str() {
            Some("permission") => "permission denied",
            Some("missing") => "missing file or command",
            Some("exists") => "already exists",
            Some("digest") => "checksum mismatch",
            Some("timeout") => "timeout",
            Some("git") => "source checkout failed",
            _ => "command failed",
        };
        eprintln!("pomar: {stage}/{reason}, exit {code}, {detail}");
    }
}
pub fn run(d: &Path, o: Value, keep: bool, full: bool) -> Result {
    drive(d, o, keep, full, None, &mut true)
}
pub fn drive(
    d: &Path,
    mut o: Value,
    keep: bool,
    full: bool,
    retained: Option<&Value>,
    safe: &mut bool,
) -> Result {
    ensure(
        retained.is_some() || (o.get("mounts").is_none() && o.get("cdp").is_none()),
        "shares and CDP require retained seat",
    )?;
    let start = boot::now()?;
    signals();
    if retained.is_none() {
        empty(d)?;
        venue::clone_volume(&input(Path::new(field(&o, "base")?))?, d)?;
    } else {
        private(d)?;
        ensure(d.read_dir()?.next().is_none(), "runtime occupied")?;
    }
    let mut profile = o.clone();
    let sealed = profile
        .as_object_mut()
        .ok_or_else(|| io::Error::other("invalid profile"))?
        .remove("baseSealSHA256")
        .is_some();
    let (mut cfg, hosts) = config(d, profile, keep)?;
    if full && sealed {
        o.as_object_mut().unwrap().remove("baseSealSHA256");
    }
    let check = boot::now()?;
    let (base, m) = seed(Some(d), &o)?;
    if retained.is_none() {
        venue::clone_volume(&base, d)?;
    }
    let seed_ns = boot::now()? - check;
    cfg["baseStamp"] = m.clone();
    cfg["verifyFullDigest"] = json!(full);
    if retained.is_none() {
        empty(d)?
    } else {
        private(d)?;
        ensure(d.read_dir()?.next().is_none(), "runtime occupied")?;
    }
    if let Some(row) = retained {
        cfg["disposable"] = json!(false);
        for k in ["environment", "session", "incarnation"] {
            cfg["options"][k] = row[k].clone();
        }
        cfg["options"]["rootfs"] = json!(d.parent().unwrap().join("workspace.ext4"));
        cfg["options"]["requireRetainedDisk"] = json!(true);
        cfg["rpc"] = json!(row["mode"] == "rpc");
        cfg["credentialID"] = row["credential"].clone();
        cfg["credentialDigest"] = row["credential_digest"].clone();
        cfg["diskInode"] = row["disk_inode"].clone();
        // Only the ledger can ask for a refresh; no profile field can.
        if let Some(r) = row.get("refresh") {
            cfg["options"]["refreshFrom"] = r["from"].clone();
            cfg["options"]["refreshLanded"] = r["landed"].clone();
        }
    }
    let opts = &cfg["options"].clone();
    let inc = field(opts, "incarnation")?;
    let reservation = if retained.is_none() {
        venue::Reservation::start(d, opts, base.metadata()?.len())?
    } else {
        None
    };
    let mut created = vec![];
    let result = (|| -> Result {
        for n in ["tmp", "goproxy-cache", "store"] {
            let p = d.join(n);
            mkdir(&p)?;
            created.push(p)
        }
        let store = boot::now()?;
        let (cloned, copied) = copy_store(Path::new(field(&o, "store")?), &d.join("store"), 0)?;
        cfg["boot"] = json!({"start":start,"seed_check":seed_ns,"store_clone":boot::now()?-store,"cloned":cloned,"copied":copied,"mode":if full{2}else if sealed{1}else{0}});
        unchanged(Path::new(field(&o, "base")?), &base, &m)?;
        let strict = o["strictModuleProxy"] == true;
        let _proxy = proxy::start(d, hosts, strict)?;
        let mut cmd = Command::new(kit()?.join("pomar-host"));
        cmd.args([
            if retained.is_some() {
                "rust-seat-retained"
            } else {
                "rust-seat-trial"
            },
            "-actor",
            "rust-seat",
            "--config",
            "-",
            "--scratch-root",
        ])
        .arg(d)
        .env_clear()
        .process_group(0);
        for key in ENV
            .iter()
            .copied()
            .chain(["HOME", "PATH", "USER", "LANG", "LOGNAME", "ZEO_ROOT"])
        {
            if let Some(v) = env::var_os(key) {
                cmd.env(key, v);
            }
        }
        for key in ["TMPDIR", "TMP", "TEMP"] {
            cmd.env(key, d.join("tmp"));
        }
        ensure(!stopping(), "cancelled before boot")?;
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        *safe = false;
        if let Some(row) = retained {
            recovery::pin_host(d.parent().unwrap(), inc, child.id())?;
            if row["mode"] != "rpc" {
                crate::persistent::observe(d, row);
            }
        }
        let sent = serde_json::to_writer(child.stdin.take().unwrap(), &cfg);
        let mut notified = false;
        let status = loop {
            if let Some(exit) = child.try_wait()? {
                break exit;
            }
            if (stopping() || sent.is_err()) && !notified {
                let _ = File::create_new(d.join("stop"));
                notified = true
            }
            thread::sleep(Duration::from_millis(100));
        };
        let st = read(&d.join(format!("vm-status-{inc}.json")))?;
        *safe = st["vm_stopped"] == "true"
            && ["environment", "incarnation", "session"]
                .iter()
                .all(|k| st[k] == opts[k]);
        ensure(
            *safe && status.success() && sent.is_ok(),
            "VM did not complete cleanly",
        )?;
        if retained.is_some() {
            return ensure(st["phase"] == "stopped", "unclean stop");
        }
        trial::state(d, inc, "stopped")?;
        ensure(
            !d.join("work.img").try_exists()?,
            "clone cleanup incomplete",
        )?;
        Ok(())
    })();
    if result.is_err() {
        diagnostic(d)
    }
    if *safe {
        if let Some(lease) = reservation {
            lease.release()?;
        }
        for p in created {
            if keep && result.is_err() && p.ends_with("store") {
                continue;
            }
            fs::remove_dir_all(p)?
        }
        for socket in ["agent.sock", "rpc.sock"] {
            if let Ok(m) = d.join(socket).symlink_metadata() {
                use std::os::unix::fs::FileTypeExt;
                if m.file_type().is_socket() && m.uid() == pomar_local::effective_uid() {
                    fs::remove_file(d.join(socket))?
                }
            }
        }
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refs() {
        let h = "a".repeat(40);
        for (r, ok) in [
            ("HEAD", false),
            ("refs/tags/main", false),
            ("refs/heads/main", true),
        ] {
            assert_eq!(
                branch(format!("# v2 git bundle\n{h} {r}\n\nPACK").as_bytes(), &h).is_ok(),
                ok
            )
        }
    }
    #[test]
    fn paths() {
        assert!(overlap(Path::new("/a/b"), Path::new("/A")));
        assert!(!overlap(Path::new("/a/b"), Path::new("/a/bad")));
    }
}

#[test]
fn private_seed_guards() -> Result {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = env::temp_dir()
        .canonicalize()?
        .join(format!("pomar-seed-{}", std::process::id()));
    mkdir(&root)?;
    let d = root.join("trial");
    let source = root.join("seed");
    mkdir(&d)?;
    mkdir(&source)?;
    let store = source.join("store");
    mkdir(&store)?;
    let base = source.join("base.img");
    let pin = source.join(".pomar-disposable-trial");
    let hash = format!("{:x}", Sha256::digest(b"base"));
    let o = json!({"base":base,"baseSHA256":hash,"store":store});
    fs::write(&base, "base")?;
    fs::write(&pin, &hash)?;
    let mode = |path: &Path, m| fs::set_permissions(path, fs::Permissions::from_mode(m));
    mode(&pin, 0o400)?;
    assert!(seed(Some(&d), &o).is_err());
    let writer = File::options().write(true).open(&base)?;
    mode(&base, 0o400)?;
    writer.try_lock().unwrap();
    assert!(seed(Some(&d), &o).is_err());
    drop(writer);
    let mut sealed = o.clone();
    sealed["baseSealSHA256"] = json!(seal(o.clone())?);
    drop(seed(Some(&d), &sealed)?);
    fs::write(store.join("blob"), "immutable")?;
    let (c, b) = copy_store(&store, &d, 0)?;
    assert_eq!(c + b, 1);
    fs::write(d.join("blob"), "fork")?;
    assert_eq!(fs::read(store.join("blob"))?, b"immutable");
    fs::remove_file(d.join("blob"))?;
    fs::remove_file(store.join("blob"))?;
    fs::rename(&base, root.join("old"))?;
    fs::write(&base, "base")?;
    mode(&base, 0o400)?;
    assert!(seed(Some(&d), &sealed).is_err());
    drop(seed(Some(&d), &o)?);
    mode(&d, 0o755)?;
    assert!(private(&d).is_err());
    mode(&d, 0o700)?;
    symlink(&d, root.join("alias"))?;
    assert!(private(&root.join("alias")).is_err());
    fs::write(root.join("sessions.sock"), "")?;
    assert!(location(&d).is_err());
    symlink(&base, store.join("foreign"))?;
    assert!(copy_store(&store, &d, 0).is_err());
    fs::remove_file(&base)?;
    fs::write(&base, "changed")?;
    mode(&base, 0o400)?;
    assert!(seed(Some(&d), &o).is_err());
    fs::remove_dir_all(root)
}

#[test]
fn agy_profile_requires_numeric_components() {
    let mut o = json!({"agent":"agy","store":"s","base":"b","baseSHA256":"h","kernel":"k","initRef":"i","initDigest":"d","imageRef":"r","imageDigest":"d","codexArchive":"a","codexArchiveSHA256":"h","sourceBundle":"s","sourceSHA":"s","cpus":1,"memoryBytes":1,"allowedHosts":[]});
    assert!(validate_profile(&o).is_err());
    for v in [
        "",
        "1",
        "1.",
        "1..2",
        ".1",
        "1.2-beta",
        "１.２",
        "1.234567890123456789012345678901234",
    ] {
        o["agentVersion"] = json!(v);
        assert!(validate_profile(&o).is_err())
    }
    o["agentVersion"] = json!("1.5.32");
    // A profile cannot ask for the destructive reset.
    for k in ["refreshSource", "refreshFrom", "refreshLanded"] {
        let mut asked = o.clone();
        asked[k] = json!(true);
        assert!(validate_profile(&asked).is_err());
    }
    validate_profile(&o).unwrap();
    o["seatLaunch"] = json!({});
    assert!(validate_profile(&o).is_err());
}

#[test]
fn shared_boundary() {
    for p in [
        "/Users/Shared",
        "/users/shared/ZEO/jobs",
        "/Users/Shared/zeo/state",
        "/Users/Shared/zeo/tmp2",
    ] {
        assert!(shared(Path::new(p)) && !Path::new(p).starts_with(SCRATCH))
    }
    assert!(!shared(Path::new("/Users/Shared-other")));
}

#[test]
fn parent_mode_is_not_child_mode() -> Result {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let temp = env::temp_dir()
        .canonicalize()?
        .join(format!("scratch-parent-{}", std::process::id()));
    mkdir(&temp)?;
    let child = temp.join("owned");
    mkdir(&child)?;
    let alias = temp.join("alias");
    symlink(&child, &alias)?;
    trusted_parent(&temp)?;
    fs::set_permissions(&temp, fs::Permissions::from_mode(0o755))?;
    trusted_parent(&temp)?;
    private(&child)?;
    assert!(private(&temp).is_err() && trusted_parent(&alias).is_err());
    for mode in [0o775, 0o777, 0o1777, 0o750] {
        fs::set_permissions(&temp, fs::Permissions::from_mode(mode))?;
        assert!(trusted_parent(&temp).is_err());
    }
    fs::remove_dir_all(temp)
}

#[test]
fn reviewer_envelope_refuses_anything_wider() {
    let o = json!({"agent":"agy","agentVersion":"1.6.0","store":"s","base":"b","baseSHA256":"h","kernel":"k","initRef":"i","initDigest":"d","imageRef":"r","imageDigest":"d","codexArchive":"a","codexArchiveSHA256":"h","sourceBundle":"s","sourceSHA":"s","cpus":1,"memoryBytes":1,"allowedHosts":["oauth2.googleapis.com"],"strictModuleProxy":true,"envelope":"reviewer"});
    validate_profile(&o).unwrap();
    for (key, value) in [
        ("envelope", json!("architect")),
        ("envelope", json!(null)),
        ("allowedHosts", json!(["github.com"])),
        ("allowedHosts", json!(["api.anthropic.com"])),
        ("allowedHosts", json!(null)),
        ("strictModuleProxy", json!(false)),
        ("mounts", json!([])),
        ("cdp", json!({})),
    ] {
        let mut wider = o.clone();
        wider[key] = value;
        assert!(validate_profile(&wider).is_err(), "{key}");
    }
    let mut unproxied = o.clone();
    unproxied.as_object_mut().unwrap().remove("strictModuleProxy");
    assert!(validate_profile(&unproxied).is_err());
}

#[test]
fn disk_sync_is_optional_and_only_full() {
    let mut o = json!({"agent":"agy","agentVersion":"1.6.0","store":"s","base":"b","baseSHA256":"h","kernel":"k","initRef":"i","initDigest":"d","imageRef":"r","imageDigest":"d","codexArchive":"a","codexArchiveSHA256":"h","sourceBundle":"s","sourceSHA":"s","cpus":1,"memoryBytes":1,"allowedHosts":[]});
    assert!(validate_profile(&o).is_ok());
    o["diskSync"] = json!("full");
    assert!(validate_profile(&o).is_ok());
    for bad in [json!("fsync"), json!("none"), json!(true), json!(null)] {
        o["diskSync"] = bad;
        assert!(validate_profile(&o).is_err());
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;

    #[test]
    fn supervisor_evidence_is_numbers_with_stated_scopes() {
        let read = supervisor(&json!({"exit_code":1,"signal":null,"max_rss_kib":2048,
            "oom_kill_before":0,"oom_kill_after":1,"terminated_by_launcher":0,
            "reaped":"PRIVATE","raw":"PRIVATE"}))
        .unwrap();
        assert_eq!(read["reaped"], "guestd");
        assert_eq!(read["oom_scope"], "guest");
        assert_eq!(read["oom_kill_after"], 1);
        assert!(read.get("signal").is_none());
        assert!(!read.to_string().contains("PRIVATE"));
        assert_eq!(
            supervisor(&json!({"unavailable":1,"raw":"PRIVATE"})),
            Some(json!({"unavailable":true}))
        );
        for bad in [json!(null), json!({}), json!({"exit_code":256}), json!({"signal":"PRIVATE"})] {
            assert!(supervisor(&bad).is_none(), "{bad}");
        }
    }
}
