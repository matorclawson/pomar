//! One detached owner per active seat. Venue ledger changes are serialized,
//! but neither a blocking terminal nor a VMM holds the global lock.
use super::*;
use pomar_session::relay::{Grid, Session};
use std::{
    env,
    io::IsTerminal,
    os::unix::{fs::PermissionsExt, net::UnixListener, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
};
use venue::Venue;
fn root() -> Result<PathBuf> {
    env::var_os("POMAR_VENUE")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("set POMAR_VENUE"))
}
pub(crate) fn open() -> Result<Venue> {
    Venue::open(&root()?)
}
pub(super) fn try_open() -> Result<Venue> {
    Venue::try_open(&root()?)
}
pub(super) fn name(s: &str) -> Result {
    ensure(
        valid(s) && s.len() <= 32 && s == s.to_ascii_lowercase(),
        "invalid seat name",
    )
}
pub(super) fn random(prefix: &str) -> Result<String> {
    let mut b = [0; 8];
    File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(format!("{prefix}-{:016x}", u64::from_le_bytes(b)))
}
pub fn disk(dir: &Path, r: &Value) -> Result {
    owner::private(dir)?;
    let m = dir.metadata()?;
    let f = owner::input(&dir.join("workspace.ext4"))?;
    let st = f.metadata()?;
    ensure(
        r["dev"] == m.dev()
            && r["ino"] == m.ino()
            && st.dev() == m.dev()
            && st.nlink() == 1
            && st.uid() == pomar_local::effective_uid()
            && st.mode() & 0o7777 == 0o600
            && r["disk_inode"] == st.ino()
            && r.get("logical_disk").unwrap_or(&r["disk"]) == st.len()
            && st.len() > 0,
        "workspace missing or replaced",
    )
}
pub(super) fn validate(o: &Value) -> Result {
    ensure(
        matches!(o["cpus"].as_u64(), Some(1..=4))
            && matches!(o["memoryBytes"].as_u64(), Some(536870912..=8589934592)),
        "invalid seat resources",
    )?;
    for k in ["initRef", "initDigest", "imageRef", "imageDigest"] {
        field(o, k)?;
    }
    if o["agent"] == "claude" {
        let v = field(o, "agentVersion")?;
        ensure(
            v.len() <= 32
                && v.split('.')
                    .all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit())),
            "invalid Claude version",
        )?;
    }
    Ok(())
}
fn create(id: &str, file: &str) -> Result<Value> {
    provision(id,read(Path::new(file))?,None)
}
pub(super) fn provision(id:&str,o:Value,venue:Option<&str>)->Result<Value>{
    name(id)?;
    preflight(&root()?.join("retained").join(id))?;
    validate(&o)?;
    let path = root()?.join("retained").join(id);
    let mut profile = o.clone();
    profile.as_object_mut().unwrap().remove("baseSealSHA256");
    owner::config(&path, profile, false)?;
    let (base, _) = owner::seed(Some(&path), &o)?;
    let v = open()?;
    if let Some(expected)=venue {ensure(v.rpc_only() && v.policy["venue_id"]==expected,"venue changed")?;}
    enveloped(&o, v.rpc_only())?;
    create_locked(&v,id,&o,base,&Value::Null)
}
// A terminal seat can be attached and typed into, which no envelope allows.
fn enveloped(o: &Value, rpc_only: bool) -> Result {
    ensure(
        o.get("envelope").is_none() || rpc_only,
        "an envelope requires an RPC-only venue",
    )
}
// An envelope is chosen when the seat is created: a later profile can neither
// drop it nor claim it for a workspace that lived without it.
pub(super) fn same_envelope(old: &Value, new: &Value) -> Result {
    ensure(
        old.get("envelope") == new.get("envelope"),
        "a seat's envelope cannot change; remove the seat and create another",
    )
}

// The caller validates inputs and holds the same ledger lock through publication.
pub(super) fn create_locked(v:&Venue,id:&str,o:&Value,mut base:File,binding:&Value)->Result<Value>{
    let path=v.object("seat",id)?;
    let bytes = base.metadata()?.len();
    ensure(bytes > 0, "empty base")?;
    let parent = v.root.join("retained");
    if !parent.try_exists()? {
        owner::mkdir(&parent)?
    }
    owner::private(&parent)?;
    ensure(
        v.root.metadata()?.dev() == parent.metadata()?.dev(),
        "wrong venue filesystem",
    )?;
    let fallback_free = v.report()?["available"]["disk"].as_u64().unwrap_or(0);
    let mut row = v.begin("seat", id, 0)?;
    row["logical_disk"] = json!(bytes);
    let result = (|| -> Result {
        let p = path.join("workspace.ext4");
        if owner::clone_blob(&base, &p)? {
            fs::set_permissions(&p, fs::Permissions::from_mode(0o600))?
        } else {
            // The creating row is already in the ledger. Preflight full-copy fallback before writing.
            ensure(
                bytes <= fallback_free,
                "insufficient capacity for full copy",
            )?;
            io::Seek::rewind(&mut base)?;
            let mut out = File::options()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&p)?;
            io::copy(&mut base, &mut out)?;
        }
        let mut f = owner::input(&p)?;
        f.sync_all()?;
        ensure(
            owner::digest(&mut f)? == field(&o, "baseSHA256")?,
            "workspace copy mismatch",
        )?;
        row["disk"] = json!(f.metadata()?.blocks().saturating_mul(512));
        row["disk_inode"] = json!(f.metadata()?.ino());
        disk(&path, &row)?;
        save(&path.join("profile.json"), &o)?;
        row["profile_digest"] = json!(owner::digest(&mut owner::input(
            &path.join("profile.json")
        )?)?);
        row["agent"] = o["agent"].clone();
        row["session"] = json!(random("s")?);
        row["environment"] = json!(format!("seat-{id}"));
        row["phase"] = json!("stopped");
        if let Some(map) = binding.as_object() {
            for (k,val) in map { row[k]=val.clone(); }
        }
        File::open(&path)?.sync_all()
    })();
    if let Err(e) = result {
        v.abort(&row)?;
        return Err(e);
    }
    v.finish(row)
}
pub(super) fn load(v: &Venue, id: &str) -> Result<(PathBuf, Value)> {
    name(id)?;
    let dir = v.object("seat", id)?;
    let r = v.item("seat", id)?;
    ensure(
        r["state"] == "ready"
            && r["environment"] == format!("seat-{id}")
            && valid(field(&r, "session")?),
        "seat unavailable",
    )?;
    owner::private(&dir)?;
    let m = dir.metadata()?;
    ensure(
        r["ino"] == m.ino() && r["dev"] == m.dev(),
        "seat directory changed",
    )?;
    Ok((dir, r))
}
pub(super) fn profile(dir: &Path, r: &Value) -> Result<Value> {
    disk(dir, r)?;
    let p = dir.join(
        r["profile_file"]
            .as_str()
            .filter(|s| valid(s))
            .unwrap_or("profile.json"),
    );
    let o = read(&p)?;
    ensure(
        r["profile_digest"] == owner::digest(&mut owner::input(&p)?)? && o["agent"] == r["agent"],
        "profile changed",
    )?;
    validate(&o)?;
    Ok(o)
}
pub(super) fn runtime(dir: &Path, r: &Value) -> Result<PathBuf> {
    let i = field(r, "incarnation")?;
    ensure(valid(i) && i.starts_with("i-"), "invalid incarnation")?;
    let d = dir.join(i);
    owner::private(&d)?;
    Ok(d)
}
fn identity(a: &Value, b: &Value) -> bool {
    ["session", "environment", "incarnation"]
        .iter()
        .all(|k| a[k] == b[k] && a[k].as_str().is_some_and(valid))
}
pub(super) fn status(d: &Path, r: &Value) -> Result<Value> {
    let st = read(&d.join(format!("vm-status-{}.json", field(r, "incarnation")?)))?;
    ensure(identity(&st, r), "stale VM receipt")?;
    Ok(st)
}
fn stopped(r: &mut Value, clean: bool) {
    r["phase"] = json!("stopped");
    r["cpus"] = json!(0);
    r["memory"] = json!(0);
    r["clean"] = json!(clean);
}
pub(super) fn current(v: &Venue, id: &str) -> Result<(PathBuf, Value)> {
    let (dir, mut r) = load(v, id)?;
    if r["phase"] == "stopped" {
        return Ok((dir, r));
    }
    let d = runtime(&dir, &r)?;
    let lock = File::open(&dir)?;
    let st = status(&d, &r).ok();
    if lock.try_lock().is_ok()
        && dir
            .join(format!("claimed-{}", field(&r, "incarnation")?))
            .exists()
    {
        // Owner crash: a stale PID is never proof that a VM stopped.
        if st.as_ref().is_some_and(|s| s["vm_stopped"] == "true") {
            stopped(&mut r, false);
            v.put(&r)?;
        } else {
            r["phase"] = json!("uncertain")
        }
    } else if d.join("stop").exists() {
        r["phase"] = json!("stopping")
    } else if st.is_some_and(|s| s["phase"] == "running" && s["vm_stopped"] == "false")
        && read(&d.join("rust-trial.json"))
            .is_ok_and(|a| identity(&a, &r) && a["agent"] == r["agent"])
    {
        r["phase"] = json!("running")
    }
    Ok((dir, r))
}
/// Removes a stopped seat the caller has checked. The ledger records the removal
/// before anything is deleted, so an interrupted one can be finished.
pub(super) fn remove(v: &Venue, id: &str, mut row: Value) -> Result {
    row["state"] = json!("removing");
    v.put(&row)?;
    finish_removal(v, id)?;
    Ok(())
}
/// Finishes a recorded removal, or answers false if none is recorded. The venue
/// lock the caller holds means no other process is still working on it.
pub(super) fn finish_removal(v: &Venue, id: &str) -> Result<bool> {
    name(id)?;
    let row = v.item("seat", id)?;
    if row["state"] != "removing" {
        return Ok(false);
    }
    let dir = v.object("seat", id)?;
    if dir.try_exists()? || dir.is_symlink() {
        owner::private(&dir)?;
        let m = dir.metadata()?;
        ensure(
            row["ino"] == m.ino() && row["dev"] == m.dev(),
            "seat directory changed",
        )?;
        fs::remove_dir_all(&dir)?;
    }
    File::open(v.root.join("retained"))?.sync_all()?;
    v.remove(&format!("seat-{id}"))?;
    Ok(true)
}
/// The row to show for a seat. A seat being removed is not shown: its removal
/// is finished if it can be, and one that cannot be leaves other seats usable.
pub(super) fn listed(v: &Venue, id: &str) -> Result<Option<Value>> {
    if v.item("seat", id)?["state"] == "removing" {
        let _ = finish_removal(v, id);
        return Ok(None);
    }
    Ok(Some(current(v, id)?.1))
}
pub(super) fn preflight(dir: &Path) -> Result {
    venue::sockets(&dir.join("i-0123456789abcdef"), true)
}
fn up(id: &str, prior: &Value, binding: Value) -> Result<Value> {
    let v = open()?;
    let (dir, mut r) = current(&v, id)?;
    ensure(r["phase"] == "stopped", "seat active or stop unconfirmed")?;
    ensure(&r == prior, "seat changed")?;
    preflight(&dir)?;
    r = binding;
    r.as_object_mut().unwrap().remove("recovered");
    r.as_object_mut().unwrap().remove("disk_headroom");
    vault::check(&v, &r)?;
    let o = profile(&dir, &r)?;
    enveloped(&o, v.rpc_only())?;
    shares::verify(&o, &v.root)?;
    v.admit(
        o["cpus"].as_u64().unwrap(),
        o["memoryBytes"].as_u64().unwrap(),
        venue::ACTIVE_DISK_HEADROOM,
    )?;
    let exe = env::current_exe()?;
    let inc = random("i")?;
    let d = dir.join(&inc);
    owner::mkdir(&d)?;
    r["incarnation"] = json!(inc);
    r["phase"] = json!("starting");
    r["clean"] = Value::Null;
    r["cpus"] = o["cpus"].clone();
    r["memory"] = o["memoryBytes"].clone();
    v.put(&r)?;
    if r.get("profile_file").is_some() {
        let tmp = dir.join(format!("new-{inc}"));
        if save(&tmp, &o).is_ok() {
            let _ = fs::rename(tmp, dir.join("profile.json"));
        }
    }
    let mut cmd = Command::new(exe);
    cmd.args(["__seat-owner", id, &inc])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe and no allocation is needed on success.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            stopped(&mut r, false);
            v.put(&r)?;
            return Err(e);
        }
    };
    drop(v);
    let start = Instant::now();
    loop {
        let (_, now) = current(&open()?, id)?;
        ensure(identity(&r, &now), "incarnation changed")?;
        if now["phase"] == "running"
            && d.join(if now["mode"] == "rpc" {
                "rpc.sock"
            } else {
                "history.sock"
            })
            .exists()
        {
            return Ok(now);
        }
        ensure(
            child.try_wait()?.is_none() && now["phase"] != "stopped",
            "seat startup failed; inspect seat status",
        )?;
        ensure(
            start.elapsed() < Duration::from_secs(300),
            "startup timeout; check seat status and stop",
        )?;
        thread::sleep(Duration::from_millis(100))
    }
}
fn own(id: &str, inc: &str) -> Result {
    let v = open()?;
    let (dir, r) = load(&v, id)?;
    ensure(
        r["phase"] == "starting" && r["incarnation"] == inc,
        "stale owner",
    )?;
    ensure(!v.rpc_only() || r["mode"] == "rpc", "RPC-only venue")?;
    disk(&dir, &r)?;
    let lock = File::open(&dir)?;
    lock.try_lock().map_err(io::Error::other)?;
    let d = runtime(&dir, &r)?;
    // Claim outside the runtime so Swift can validate its exact contents.
    File::create_new(dir.join(format!("claimed-{inc}")))?;
    drop(v);
    let mut safe = true;
    let result =
        profile(&dir, &r).and_then(|o| owner::drive(&d, o, false, false, Some(&r), &mut safe));
    let v = open()?;
    let mut now = v.item("seat", id)?;
    ensure(identity(&r, &now), "owner fenced")?;
    if safe {
        // Written only once setup has finished; the VM status of a failed
        // setup reads the same as a later failure.
        let booted = d.join("rust-trial.json").exists();
        // The check stage is read-only, and passes once a reset has been
        // approved, so its refusal means nothing was ever changed.
        let refused = read(&d.join("diagnostic.json")).is_ok_and(|x| x["stage"] == "seat-refresh");
        settle(&mut now, booted, refused);
        stopped(&mut now, result.is_ok())
    } else {
        now["phase"] = json!("uncertain")
    }
    v.put(&now)?;
    result
}
// A pending refresh ends when setup finishes, or when the check refuses and the
// seat goes back to its profile. Any other failure may have left a part reset,
// so the request stays and the next boot retries it.
fn settle(row: &mut Value, booted: bool, refused: bool) {
    if booted {
        forget_refresh(row);
    } else if refused {
        abandon(row);
    }
}
fn forget_refresh(row: &mut Value) -> Option<Value> {
    row.as_object_mut().and_then(|r| r.remove("refresh"))
}
fn abandon(row: &mut Value) -> bool {
    let Some(pending) = forget_refresh(row) else {
        return false;
    };
    for k in ["profile_file", "profile_digest"] {
        row[k] = pending["previous"][k].clone();
    }
    true
}
fn session(r: &Value) -> Result<Session> {
    Session::new(
        field(r, "environment")?,
        field(r, "session")?,
        field(r, "incarnation")?,
    )
}
pub fn observe(d: &Path, r: &Value) {
    let (d, r) = (d.to_owned(), r.clone());
    thread::spawn(move || {
        let hist = Arc::new(Mutex::new(None::<Grid>));
        let mut listening = false;
        loop {
            if let Ok(joined) = session(&r).and_then(|s| s.join(&d)) {
                if !listening {
                    let socket = d.join("history.sock");
                    let Ok(listener) = UnixListener::bind(&socket) else {
                        return;
                    };
                    if fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).is_err() {
                        return;
                    }
                    let shared = hist.clone();
                    let inc = r["incarnation"].clone();
                    thread::spawn(move || {
                        for mut client in listener.incoming().flatten() {
                            let mut buf = [0; 4];
                            if client
                                .set_read_timeout(Some(Duration::from_secs(1)))
                                .is_err()
                                || client.read_exact(&mut buf).is_err()
                            {
                                continue;
                            }
                            let data = {
                                let mut guard = shared.lock().unwrap();
                                let Some(g) = guard.as_mut() else { continue };
                                if buf != [0; 4] {
                                    let c = u16::from_be_bytes([buf[0], buf[1]]) as usize;
                                    let h = u16::from_be_bytes([buf[2], buf[3]]) as usize;
                                    if c * h <= 16384 {
                                        let _ = g.resize(c, h);
                                    }
                                    continue;
                                }
                                json!({"incarnation":inc,"screen":g.screen(),"scrollback":g.history()})
                            };
                            if client
                                .set_write_timeout(Some(Duration::from_secs(2)))
                                .is_ok()
                            {
                                let _ = serde_json::to_writer(&mut client, &data);
                            }
                        }
                    });
                    listening = true
                }
                let _ = joined.observe(&hist);
                *hist.lock().unwrap() = None;
            }
            thread::sleep(Duration::from_millis(150))
        }
    });
}
pub(super) fn stop(id: &str, r: &Value, d: &Path) -> Result<Value> {
    if r["phase"] == "stopped" {
        return Ok(r.clone());
    }
    let path = d.join("stop");
    if let Err(e) = File::create_new(path) {
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    let start = Instant::now();
    loop {
        let (_, now) = current(&open()?, id)?;
        ensure(identity(&now, r), "incarnation changed")?;
        if now["phase"] == "stopped" {
            return Ok(now);
        }
        ensure(
            start.elapsed() < Duration::from_secs(90),
            "VM stop unconfirmed; reservation retained",
        )?;
        thread::sleep(Duration::from_millis(100))
    }
}
pub(super) fn rpc_socket(id: &str, inc: &str) -> Result<PathBuf> {
    name(id)?;
    let (dir, row) = current(&open()?, id)?;
    ensure(row["incarnation"] == inc && row["phase"] == "running" && row["mode"] == "rpc",
           "expected a running RPC incarnation")?;
    Ok(runtime(&dir, &row)?.join("rpc.sock"))
}
pub fn command(args: &[&str]) -> Result {
    if let ["session" | "seat", op, ..] = args {
        if !matches!(*op, "profile" | "up" | "recover" | "status" | "rotate-cred" | "switch" | "refresh" | "rm" | "diff" | "stop" | "rpc") {
            ensure(!open()?.rpc_only(), "RPC-only venue refuses terminal operations")?;
        }
    }
    match args {
        ["__seat-owner", id, i] => return own(id, i),
        ["seats"] | ["session", "ls"] => {
            let v = open()?;
            let mut rows = vec![];
            for e in v.root.join("ledger").read_dir()? {
                let n = e?.file_name();
                if let Some(id) = n.to_string_lossy().strip_prefix("seat-") {
                    rows.extend(listed(&v, id)?)
                }
            }
            rows.sort_by_key(|r| r["id"].to_string());
            println!("{}", json!(rows));
            return Ok(());
        }
        ["seat", "profile", id, "--config", file, "--create-workspace"] => {
            println!("{}", create(id, file)?);
            return Ok(());
        }
        ["seat", "recover", id, "--incarnation", inc] => {
            println!("{}", recover(id, inc)?);
            return Ok(());
        }
        ["seat", "rm", id] => {
            let v = open()?;
            if finish_removal(&v, id)? {
                return Ok(());
            }
            let (d, r) = current(&v, id)?;
            ensure(r["phase"] == "stopped", "running or uncertain seat")?;
            disk(&d, &r)?;
            remove(&v, id, r)?;
            return Ok(());
        }
        ["seat", "refresh", id, "--abandon"] => {
            let v = open()?;
            let (_, mut row) = current(&v, id)?;
            ensure(row["phase"] == "stopped", "seat active or stop unconfirmed")?;
            ensure(abandon(&mut row), "no refresh is pending")?;
            v.put(&row)?;
            println!("{row}");
            return Ok(());
        }
        ["seat", op @ ("up" | "rotate-cred" | "switch" | "refresh"), id, flags @ ..] => {
            println!("{}", change(id, op, flags)?);
            return Ok(());
        }
        _ => (),
    }
    let [kind, op, id, flags @ ..] = args else {
        return Err(io::Error::other("see pomar help"));
    };
    ensure(
        *kind == "session" || matches!(*op, "status" | "stop" | "attach" | "profile" | "diff"),
        "unknown seat command",
    )?;
    let (dir, r) = current(&open()?, id)?;
    let view = flags.contains(&"-view");
    let mut rest = flags;
    if let ["--incarnation", i, tail @ ..] = rest {
        ensure(r["incarnation"] == *i, "stale incarnation")?;
        rest = tail;
    }
    let (mut epoch, mut seq) = (None, None);
    if matches!(*op, "send" | "paste") {
        while let [key, n, tail @ ..] = rest {
            let slot = match *key {
                "--expect-seq" => &mut seq,
                "--expect-epoch" => &mut epoch,
                _ => break,
            };
            ensure(slot.is_none(), "duplicate fence")?;
            *slot = Some(n.parse::<u64>().map_err(io::Error::other)?);
            rest = tail;
        }
    }
    ensure(
        rest.is_empty() || (*op == "attach" && rest == ["-view"]),
        "invalid flags",
    )?;
    if matches!(*op, "show" | "status" | "profile") {
        if *op == "profile" {
            let o = profile(&dir, &r)?;
            owner::seed(Some(&dir), &o)?;
            let mut copy = o;
            copy.as_object_mut().unwrap().remove("baseSealSHA256");
            owner::config(&dir, copy, false)?;
        }
        let mut out = r.clone();
        if *op == "status" {
            out["denied_hosts"] = json!([]);
            if let Ok(d) = runtime(&dir, &r) {
                out["denied_hosts"] = json!(proxy::denied(&d));
                owner::annotate(&mut out, &d, status(&d, &r).ok());
            }
        }
        println!("{out}");
        return Ok(());
    }
    if *op == "stop" && r["phase"] == "stopped" {
        println!("{r}");
        return Ok(());
    }
    let d = runtime(&dir, &r)?;
    if *op == "stop" {
        println!("{}", stop(id, &r, &d)?);
        return Ok(());
    }
    ensure(r["phase"] == "running", "session inactive")?;
    if *op == "diff" {
        return io::stdout().write_all(&diff(&d)?);
    }
    if r["mode"] == "rpc" {
        match *op {
            "rpc" => return rpc(&d),
            "state" | "health" => {
                println!(
                    "{}",
                    json!({"session":r["session"],"agent":r["agent"],"id":id,"mode":"rpc","incarnation":r["incarnation"],"credential":r["credential"],"listening":d.join("rpc.sock").exists()})
                );
                return Ok(());
            }
            _ => return Err(io::Error::other("requires PTY mode")),
        }
    }
    let s = session(&r)?;
    match *op {
        "state" => {
            let mut joined = s.join(&d)?;
            let (seq, idle, row, col) = joined.snapshot()?;
            let screen = joined.lines();
            let excerpt: Vec<_> = screen
                .iter()
                .filter(|x| !x.trim().is_empty())
                .rev()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            println!(
                "{}",
                json!({"id":id,"agent":r["agent"],"credential":r["credential"],"mode":"pty","session":r["session"],"incarnation":r["incarnation"],"epoch":joined.epoch,"controlled":joined.busy,"output_seq":seq,"idle_ms":idle,"cursor":{"row":row,"col":col},"waiting_kind":classify(&excerpt,idle),"prompt_excerpt":excerpt,"screen":screen})
            );
        }
        "health" => {
            let a = s.join(&d)?;
            println!(
                "{}",
                json!({"session":r["session"],"incarnation":r["incarnation"],"epoch":a.epoch,"controlled":a.busy,"healthy":true})
            )
        }
        "screen" | "scrollback" => {
            let mut w = pomar_local::dial(&d.join("history.sock"), pomar_local::effective_uid())
                .map_err(io::Error::other)?;
            w.write_all(&[0; 4])?;
            w.set_read_timeout(Some(Duration::from_secs(3)))?;
            let a: Value = serde_json::from_reader(w.take(8 << 20)).map_err(io::Error::other)?;
            ensure(a["incarnation"] == r["incarnation"], "observer unavailable")?;
            println!("{}", a[*op]);
        }
        "send" | "paste" => {
            let mut data = vec![];
            io::stdin().take(4097).read_to_end(&mut data)?;
            s.join(&d)?.guarded(&data, *op == "paste", epoch, seq)?;
        }
        "attach" => {
            ensure(
                io::stdin().is_terminal() && io::stdout().is_terminal(),
                "interactive terminal required",
            )?;
            let (w, i) = s.attach(&d)?;
            seat::attach_sized(
                w,
                i,
                view,
                &mut io::stdout().lock(),
                Some(d.join("history.sock")),
            )?;
        }
        _ => return Err(io::Error::other("unknown session command")),
    }
    Ok(())
}
#[test]
fn fencing() {
    let mut a = json!({"session":"s","incarnation":"i-a","environment":"seat-b","disk":42,"cpus":2,"memory":512});
    let mut b = a.clone();
    b["incarnation"] = json!("i-b");
    assert!(!identity(&a, &b));
    stopped(&mut a, true);
    assert_eq!(a["disk"], 42);
    assert_eq!(a["cpus"], 0);
    assert_eq!(a["memory"], 0);
    assert!(name("../a").is_err());
    assert!(name("Foo").is_err());
}

#[test]
fn workspace_is_not_replaceable() -> Result {
    let dir = env::temp_dir().canonicalize()?.join(random("pm-disk")?);
    owner::mkdir(&dir)?;
    let p = dir.join("workspace.ext4");
    let f = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&p)?;
    f.set_len(8)?;
    let v = json!({"logical_disk":8,"disk":4096,"disk_inode":f.metadata()?.ino(),"dev":dir.metadata()?.dev(),"ino":dir.metadata()?.ino()});
    disk(&dir, &v)?;
    let old = dir.join("old");
    fs::hard_link(&p, &old)?;
    assert!(disk(&dir, &v).is_err());
    fs::remove_file(&p)?;
    assert!(disk(&dir, &v).is_err());
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&p)?
        .set_len(8)?;
    assert!(disk(&dir, &v).is_err());
    fs::remove_dir_all(dir)
}
#[test]
fn an_enveloped_seat_needs_an_rpc_only_venue() {
    let reviewer = serde_json::json!({"envelope":"reviewer"});
    assert!(enveloped(&reviewer, true).is_ok());
    assert!(enveloped(&reviewer, false).is_err());
    assert!(enveloped(&serde_json::json!({}), false).is_ok());
}
#[test]
fn profiles_validate_budgets_and_agents() {
    for agent in ["codex", "agy", "claude"] {
        let mut o = json!({"agent":agent,"cpus":2,"memoryBytes":4294967296u64,"initRef":"i","initDigest":"d","imageRef":"r","imageDigest":"d","agentVersion":"1.5.32"});
        assert!(validate(&o).is_ok());
        o["cpus"] = json!(0);
        assert!(validate(&o).is_err());
        o["cpus"] = json!(2);
        o["memoryBytes"] = json!(-1);
        assert!(validate(&o).is_err());
    }
}
fn classify(lines: &[String], idle: u64) -> Option<&'static str> {
    if idle < 250 {
        return None;
    }
    let text = lines.last()?.trim().to_ascii_lowercase();
    if ["[y/n]", "(y/n)", "[yes/no]", "(yes/no)"]
        .iter()
        .any(|s| text.contains(s))
        || ((text.starts_with("approve ") || text.starts_with("allow ")) && text.ends_with('?'))
    {
        Some("yes_no")
    } else if lines.iter().any(|s| {
        s.contains("https://")
            && ["login", "auth", "sign", "device"]
                .iter()
                .any(|p| s.contains(p))
    }) {
        Some("auth_url")
    } else if text.contains("choose") || text.contains("select") || text.contains("❯ ") {
        Some("choice")
    } else if text.ends_with(':') || text.ends_with('>') || text.ends_with('❯') {
        Some("input")
    } else {
        None
    }
}
pub(super) fn change(id: &str, op: &str, args: &[&str]) -> Result<Value> {
    change_scoped(id,op,args,None)
}
pub(super) fn change_scoped(id:&str,op:&str,mut args:&[&str],scope:Option<&Value>)->Result<Value>{
    let v = open()?;
    let (dir, mut before) = current(&v, id)?;
    preflight(&dir)?;
    let mut binding = before.clone();
    if let Some(p)=scope {
        ensure(v.rpc_only() && p["venue"]==v.policy["venue_id"] && p["session"]==before["session"] &&
            p["incarnation"]==before["incarnation"] && before["phase"]=="stopped","stale seat")?;
    }
    let mut new = scope.filter(|_|op=="switch").map(|p|p["profile"].clone());
    let mut mode = None;
    let mut cred = None;
    let mut landed = None;
    while let [k, val, rest @ ..] = args {
        match *k {
            "--config" if matches!(op, "switch" | "refresh") && new.is_none() => {
                new = Some(read(Path::new(val))?)
            }
            "--landed" if op == "refresh" && landed.is_none() => landed = Some(*val),
            "--mode" if op != "refresh" && mode.is_none() && matches!(*val, "rpc" | "pty") => {
                mode = Some(*val)
            }
            "--cred" if op != "refresh" && cred.is_none() => cred = Some(*val),
            _ => return Err(io::Error::other("invalid binding flags")),
        }
        args = rest;
    }
    ensure(
        args.is_empty()
            && (op != "switch" || new.is_some())
            && (op != "refresh" || (new.is_some() && landed.is_some()))
            && (op != "rotate-cred" || cred.is_some()),
        "missing binding",
    )?;
    ensure(
        before["phase"] == "stopped" || (op != "up" && before["phase"] == "running"),
        "active or uncertain seat",
    )?;
    if v.rpc_only() {
        ensure(mode != Some("pty"), "RPC-only venue refuses PTY mode")?;
        mode = Some("rpc");
    }
    let old = profile(&dir, &before)?;
    // Every precondition comes before the first write. The lock keeps turns out
    // from this diff to the stop; the guest repeats the check before it resets.
    let mut _writer = None;
    let mut pending = None;
    let v = match (landed, new.as_ref()) {
        (Some(expected), Some(o)) => {
            ensure(before["phase"] == "running", "wake the seat before refresh")?;
            refreshed(&old, o)?;
            validate(o)?;
            drop(v);
            let d = runtime(&dir, &before)?;
            _writer = Some(rpc_writer(&d)?);
            ensure(
                format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(diff(&d)?)) == expected,
                "seat diff differs from the landed patch; nothing changed",
            )?;
            // A copy of the current profile to return to if the boot fails.
            let file = random("profile")?;
            save(&dir.join(&file), &old)?;
            let digest = owner::digest(&mut owner::input(&dir.join(&file))?)?;
            pending = Some(json!({"from":old["sourceSHA"],"landed":expected,
                "previous":{"profile_file":file,"profile_digest":digest}}));
            open()?
        }
        _ => v,
    };
    ensure(
        op == "up" || before["phase"] != "stopped" || before.get("refresh").is_none(),
        "a refresh is pending; seat up to finish it, or seat refresh NAME --abandon",
    )?;
    // Still recorded on a running seat only if the last caller died after boot.
    if before["phase"] == "running" {
        forget_refresh(&mut binding);
    }
    if let Some(p) = pending {
        binding["refresh"] = p;
    }
    if let Some(o) = new {
        validate(&o)?;
        same_envelope(&old, &o)?;
        for k in [
            "store",
            "base",
            "baseSHA256",
            "sourceSHA",
            "sourceBundle",
            "kernel",
            "initRef",
            "initDigest",
            "imageRef",
            "imageDigest",
        ] {
            ensure(
                o[k] == old[k] || (op == "refresh" && matches!(k, "sourceSHA" | "sourceBundle")),
                "incompatible seat base or source",
            )?
        }
        let mut copy = o.clone();
        copy.as_object_mut().unwrap().remove("baseSealSHA256");
        owner::config(&dir, copy, false)?;
        owner::seed(Some(&dir), &o)?;
        let file = random("profile")?;
        save(&dir.join(&file), &o)?;
        File::open(&dir)?.sync_all()?;
        binding["profile_file"] = json!(file);
        binding["profile_digest"] = json!(owner::digest(&mut owner::input(&dir.join(&file))?)?);
        binding["agent"] = o["agent"].clone();
        if op != "refresh" {
            binding["credential"] = Value::Null;
            binding["credential_digest"] = Value::Null;
        }
    }
    binding["mode"] = json!(mode.or_else(|| before["mode"].as_str()).unwrap_or("pty"));
    if let Some(c) = cred {
        let info = vault::describe(&v, c)?;
        binding["credential"] = json!(c);
        binding["credential_digest"] = info["digest"].clone();
    }
    vault::check(&v, &binding)?;
    drop(v);
    if before["phase"] == "running" {
        let d = runtime(&dir, &before)?;
        before = stop(id, &before, &d)?;
    }
    if op != "up" && before.get("incarnation").is_some() {
        let d = runtime(&dir, &before)?;
        ensure(
            before["clean"] == true
                && status(&d, &before)?["vm_stopped"] == "true"
                && read(&d.join("metrics/trial.json"))?["remaining"] == 0,
            "prior stop or worker fence missing",
        )?;
    }
    let row = up(id, &before, binding)?;
    // Setup is done. Drop the request now, so no later boot repeats its check
    // against work done since.
    let v = open()?;
    let mut now = v.item("seat", id)?;
    if complete(&mut now, &row) {
        v.put(&now)?;
    }
    Ok(row)
}
// The lock was free since the boot, so a newer refresh may own the row by now.
// Only the boot that just finished may drop its own request.
fn complete(now: &mut Value, booted: &Value) -> bool {
    identity(booted, now)
        && now.get("refresh") == booted.get("refresh")
        && forget_refresh(now).is_some()
}
// A refresh may move the source and nothing else.
fn refreshed(old: &Value, new: &Value) -> Result {
    let strip = |v: &Value| {
        let mut v = v.clone();
        if let Some(m) = v.as_object_mut() {
            for k in ["sourceSHA", "sourceBundle"] {
                m.remove(k);
            }
        }
        v
    };
    ensure(
        strip(old) == strip(new),
        "refresh may change only sourceSHA and sourceBundle",
    )?;
    ensure(old["sourceSHA"] != new["sourceSHA"], "seat already at this source")
}
// Serialize both legacy RPC clients and managed turns on this incarnation.
pub(super) fn rpc_writer(d: &Path) -> Result<File> {
    let lock = File::open(d)?;
    lock.try_lock().map_err(|_| io::Error::other("ERR_SEAT_BUSY"))?;
    Ok(lock)
}
fn rpc(d: &Path) -> Result {
    let _writer = rpc_writer(d)?;
    let mut wire = pomar_local::dial(&d.join("rpc.sock"), pomar_local::effective_uid())
        .map_err(io::Error::other)?;
    let mut tx = wire.try_clone()?;
    thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut tx);
    });
    let mut buf = [0; 8192];
    let mut out = io::stdout().lock();
    loop {
        let n = wire.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        out.write_all(&buf[..n])?;
        out.flush()?
    }
}
pub(super) fn diff(d: &Path) -> Result<Vec<u8>> {
    let name = random("patch")?;
    let dir = d.join("diff");
    owner::mkdir(&dir).or_else(|_| owner::private(&dir))?;
    let f = dir.join("request");
    // Publish complete requests exclusively, even with concurrent SDKs.
    let pending = dir.join(format!("pending-{name}"));
    save(&pending, &json!(name))?;
    let published = fs::hard_link(&pending, &f);
    fs::remove_file(pending)?;
    published?;
    let start = Instant::now();
    loop {
        let ready = dir.join(format!("done-{name}"));
        if ready.exists() {
            let path = dir.join(&name).join(&name);
            let mut input = owner::input(&path)?;
            let m = input.metadata()?;
            ensure(
                m.len() <= 8388608 && m.nlink() == 1 && m.uid() == pomar_local::effective_uid(),
                "invalid patch",
            )?;
            let mut b = vec![];
            Read::by_ref(&mut input).take(8388609).read_to_end(&mut b)?;
            ensure(b.len() <= 8388608, "oversize patch")?;
            fs::remove_dir_all(dir.join(&name))?;
            fs::remove_file(ready)?;
            return Ok(b);
        }
        ensure(
            !dir.join(format!("failed-{name}")).exists()
                && start.elapsed() < Duration::from_secs(45),
            "patch unavailable",
        )?;
        thread::sleep(Duration::from_millis(100))
    }
}
#[test]
fn prompt_detection() {
    for p in ["Allow? [y/n]", "Approve file (Y/n)"] {
        assert_eq!(classify(&[p.into()], 300), Some("yes_no"));
        assert_eq!(classify(&[p.into()], 20), None)
    }
    assert_eq!(classify(&["[y/n]".into(), "done".into()], 500), None);
}

#[test]
fn sparse_logical_and_allocated() -> Result {
    let path = env::temp_dir().canonicalize()?.join(random("thin")?);
    let mut file = File::create_new(&path)?;
    file.set_len(1 << 30)?;
    let initial = venue::allocated_file(&path)?;
    assert!(initial < file.metadata()?.len());
    file.write_all(b"dirty")?;
    file.sync_all()?;
    assert_eq!(
        venue::allocated_file(&path)?,
        file.metadata()?.blocks() * 512
    );
    assert_eq!(file.metadata()?.len(), 1 << 30);
    fs::remove_file(path)
}

pub(super) fn recover(id: &str, inc: &str) -> Result<Value> {
    let v = open()?;
    let (dir, mut row) = load(&v, id)?;
    ensure(row["incarnation"] == inc, "stale incarnation")?;
    let runtime = runtime(&dir, &row)?;
    let _owner = recovery::exclusive(File::open(&dir)?)?;
    // Same derived uncertainty as current(), without mutating the ledger
    // or reacquiring an already-held owner lock.
    ensure(
        row["phase"] == "uncertain"
            || (row["phase"] == "starting" && dir.join(format!("claimed-{inc}")).try_exists()?),
        "seat is not uncertain",
    )?;
    let image = recovery::exclusive(owner::input(&dir.join("workspace.ext4"))?)?;
    disk(&dir, &row)?;
    let m = image.metadata()?;
    ensure(
        row["disk_inode"] == m.ino() && row["dev"] == m.dev() && row["logical_disk"] == m.len(),
        "workspace identity changed",
    )?;
    let audit = recovery::evidence(&dir, inc, &row, status(&runtime, &row))?;
    recovery::publish(&v, &mut row, &runtime, audit)?;
    stopped(&mut row, false);
    recovery::finish(&v, row)
}

#[test]
fn refresh_moves_only_the_source() {
    let old = json!({"agent":"agy","sourceSHA":"a","sourceBundle":"x","cpus":2});
    let mut new = old.clone();
    assert!(refreshed(&old, &new).is_err());
    new["sourceSHA"] = json!("b");
    new["sourceBundle"] = json!("y");
    assert!(refreshed(&old, &new).is_ok());
    new["cpus"] = json!(4);
    assert!(refreshed(&old, &new).is_err());
}

#[test]
fn a_late_caller_leaves_a_newer_refresh_pending() {
    let booted = json!({"session":"s","environment":"seat-a","incarnation":"i-1",
        "refresh":{"from":"a","landed":"x"}});
    let mut same = booted.clone();
    assert!(complete(&mut same, &booted));
    assert!(same.get("refresh").is_none());
    for (incarnation, from) in [("i-2", "b"), ("i-2", "a"), ("i-1", "b")] {
        let mut newer = booted.clone();
        newer["incarnation"] = json!(incarnation);
        newer["refresh"]["from"] = json!(from);
        let before = newer.clone();
        assert!(!complete(&mut newer, &booted));
        assert_eq!(newer, before);
    }
}

#[test]
fn only_a_refused_refresh_restores_the_profile() {
    let pending = json!({"previous":{"profile_file":"old","profile_digest":"d0"}});
    let row = json!({"profile_file":"new","profile_digest":"d1","refresh":pending});
    for (booted, refused, file, held) in [
        (true, false, "new", false),
        (false, true, "old", false),
        (false, false, "new", true),
    ] {
        let mut r = row.clone();
        settle(&mut r, booted, refused);
        assert_eq!(r["profile_file"], file);
        assert_eq!(r.get("refresh").is_some(), held);
    }
}
