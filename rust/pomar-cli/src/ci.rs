//! Disposable CI. No host execution fallback. Only the owner signs a closed attempt.
pub(crate) mod host;
use super::*;
use ring::{
    rand::{SecureRandom, SystemRandom},
    signature::{self, Ed25519KeyPair, KeyPair},
};
use sha2::{Digest, Sha256};
use std::{
    env,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
};
use venue::Venue;
const LIMIT: u64 = 16 << 20;
const SCHEMA: &str = "pomar.ci/v1";
fn venue() -> Result<Venue> {
    Venue::open(&PathBuf::from(
        env::var_os("POMAR_VENUE").ok_or_else(|| io::Error::other("set POMAR_VENUE"))?,
    ))
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn bytes(s: &str, n: usize) -> Result<Vec<u8>> {
    ensure(
        s.len() == 2 * n && s.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid hex",
    )?;
    (0..n)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(io::Error::other))
        .collect()
}
fn hash(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}
fn key(v: &Venue, init: bool) -> Result<Ed25519KeyPair> {
    let p = v.root.join("ci-key.pk8");
    if init && !p.try_exists()? {
        let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| io::Error::other("keygen"))?;
        let mut f = File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&p)?;
        f.write_all(doc.as_ref())?;
        f.sync_all()?;
        File::open(&v.root)?.sync_all()?;
    }
    let f = owner::input(&p)?;
    let m = f.metadata()?;
    ensure(
        m.uid() == pomar_local::effective_uid()
            && m.mode() & 0o7777 == 0o600
            && m.nlink() == 1
            && m.len() < 1024,
        "invalid key custody",
    )?;
    let mut b = vec![];
    f.take(1024).read_to_end(&mut b)?;
    Ed25519KeyPair::from_pkcs8(&b).map_err(|_| io::Error::other("invalid key"))
}
fn sign(k: &Ed25519KeyPair, r: &Value) -> Value {
    json!({"body":r,"signature":hex(k.sign(r.to_string().as_bytes()).as_ref())})
}
fn verify<'a>(pk: &[u8], doc: &'a Value) -> Result<&'a Value> {
    let r = &doc["body"];
    ensure(
        doc.as_object().is_some_and(|m| m.len() == 2)
            && r["schema"] == SCHEMA
            && r["vm_stopped"] == true
            && r["remaining"] == 0,
        "invalid result",
    )?;
    authenticated(pk, doc)
}
fn authenticated<'a>(pk: &[u8], doc: &'a Value) -> Result<&'a Value> {
    let r = &doc["body"];
    signature::UnparsedPublicKey::new(&signature::ED25519, pk)
        .verify(
            r.to_string().as_bytes(),
            &bytes(field(doc, "signature")?, 64)?,
        )
        .map_err(|_| io::Error::other("signature mismatch"))?;
    Ok(r)
}
fn leaf(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "ci.json" | "original-result.json" | "ready.json" | "failed.json"
        )
}
fn payload(p: &Path) -> Result<Vec<u8>> {
    let f = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)?;
    let m = f.metadata()?;
    ensure(
        m.is_file() && m.nlink() == 1 && m.len() <= 8 << 20,
        "invalid output",
    )?;
    let mut b = vec![];
    f.take((8 << 20) + 1).read_to_end(&mut b)?;
    ensure(b.len() as u64 == m.len(), "output changed")?;
    Ok(b)
}
fn artifact(dir: &Path, name: &str, want: &Value) -> Result<Vec<u8>> {
    ensure(leaf(name) && want.is_object(), "undeclared output")?;
    let b = payload(&dir.join(name))?;
    ensure(
        want["sha256"] == hash(&b) && want["bytes"] == b.len(),
        "artifact mismatch",
    )?;
    Ok(b)
}
fn offline(file: &str, keyfile: &str, dir: Option<&str>, host_domain: bool) -> Result {
    let pk = bytes(
        std::str::from_utf8(&payload(Path::new(keyfile))?)
            .map_err(io::Error::other)?
            .trim(),
        32,
    )?;
    let raw = payload(Path::new(file))?;
    ensure(raw.len() <= 65536, "oversize result")?;
    let doc: Value = serde_json::from_slice(&raw).map_err(io::Error::other)?;
    ensure(
        raw.strip_suffix(b"\n").unwrap_or(&raw) == doc.to_string().as_bytes(),
        "noncanonical result",
    )?;
    if host_domain {
        ensure(
            doc.as_object().is_some_and(|m| m.len() == 2)
                && doc["body"]["schema"] == host::SCHEMA
                && doc["body"]["execution_domain"] == "host-allowlisted",
            "invalid host result",
        )?;
        let r = authenticated(&pk, &doc)?;
        println!("{}", json!({"verified":true,"body":r}));
        return Ok(());
    }
    let r = verify(&pk, &doc)?;
    if let Some(d) = dir {
        let artifacts = r["artifacts"]
            .as_object()
            .ok_or_else(|| io::Error::other("missing manifest"))?;
        ensure(
            fs::read_dir(d)?.count() == artifacts.len(),
            "unexpected output set",
        )?;
        for (n, w) in artifacts {
            artifact(Path::new(d), n, w)?;
        }
    }
    println!(
        "{}",
        json!({"verified":true,"id":r["id"],"phase":r["phase"],"artifacts_checked":dir.is_some()})
    );
    Ok(())
}
fn parse(a: &[&str]) -> Result<Value> {
    let mut rest = a;
    let mut outputs = Vec::<String>::new();
    let mut seconds = None;
    while let [k, x, tail @ ..] = rest {
        match *k {
            "--output"
                if leaf(x)
                    && outputs.len() < 15
                    && !outputs.iter().any(|s| s.eq_ignore_ascii_case(x)) =>
            {
                outputs.push(x.to_string())
            }
            "--timeout" if seconds.is_none() => {
                seconds = Some(x.parse::<u64>().map_err(io::Error::other)?)
            }
            "--" => break,
            _ => return Err(io::Error::other("invalid attempt flags")),
        }
        rest = tail;
    }
    let seconds = seconds.unwrap_or(600);
    let ["--", argv @ ..] = rest else {
        return Err(io::Error::other("expected -- PROGRAM [ARG...]"));
    };
    ensure(
        (1..=3600).contains(&seconds)
            && !argv.is_empty()
            && !argv[0].is_empty()
            && argv.len() <= 128
            && argv.iter().map(|s| s.len()).sum::<usize>() <= 16384,
        "command or timeout out of bounds",
    )?;
    Ok(json!({"argv":argv,"outputs":outputs,"seconds":seconds}))
}
fn pins(o: &Value, spec: &Value) -> Result<Value> {
    for k in [
        "initRef",
        "imageRef",
        "kernel",
        "sourceBundle",
        "sourceSHA",
        "base",
        "store",
    ] {
        field(o, k)?;
    }
    for k in ["initDigest", "imageDigest"] {
        bytes(field(o, k)?.strip_prefix("sha256:").unwrap_or(""), 32)?;
    }
    bytes(field(o, "baseSHA256")?, 32)?;
    ensure(
        matches!(o["cpus"].as_u64(), Some(1..=4))
            && matches!(o["memoryBytes"].as_u64(), Some(536870912..=8589934592)),
        "invalid budget",
    )?;
    let mut b = owner::input(Path::new(field(o, "sourceBundle")?))?;
    owner::branch(&mut b, field(o, "sourceSHA")?)?;
    io::Seek::rewind(&mut b)?;
    let kit = owner::kit()?;
    let guest = owner::digest(&mut owner::input(&kit.join("guestd"))?)?;
    ensure(
        guest == "32ee78bb5de2517600001bb327760b8e0ca94d10389b83c1d3e4585407cb64b2",
        "guest mismatch",
    )?;
    Ok(
        json!({"guestSHA256":guest,"launcherSHA256":owner::digest(&mut owner::input(&kit.join("launch"))?)?,"kernelSHA256":owner::digest(&mut owner::input(Path::new(field(o,"kernel")?))?)?,"baseSHA256":o["baseSHA256"],"sourceSHA":o["sourceSHA"],"bundleSHA256":owner::digest(&mut b)?,"imageDigest":o["imageDigest"],"initDigest":o["initDigest"],"specSHA256":hash(spec.to_string().as_bytes()),"cpus":o["cpus"],"memoryBytes":o["memoryBytes"]}),
    )
}
fn load(v: &Venue, id: &str) -> Result<(PathBuf, Value)> {
    ensure(id.starts_with("ci-") && valid(id), "bad attempt ID")?;
    let p = v.object("ci", id)?;
    owner::private(&p)?;
    let m = p.metadata()?;
    let r = v.item("ci", id)?;
    ensure(
        r["state"] == "ready" && r["ino"] == m.ino() && r["dev"] == m.dev(),
        "attempt identity changed",
    )?;
    Ok((p, r))
}
fn start(file: &str, args: &[&str]) -> Result {
    let spec = parse(args)?;
    let root = venue()?.root;
    venue::ci_sockets(&root)?;
    let mut o = read(Path::new(file))?;
    ensure(
        o.get("mounts").is_none_or(|m| m == &json!([])),
        "CI rejects directory shares",
    )?;
    ensure(
        o.get("diskSync").is_none(),
        "CI rejects disk synchronization overrides",
    )?;
    venue::clone_volume(&owner::input(Path::new(field(&o, "base")?))?, &root)?;
    let keep = [
        "cpus",
        "memoryBytes",
        "base",
        "baseSHA256",
        "store",
        "sourceBundle",
        "sourceSHA",
        "kernel",
        "imageRef",
        "imageDigest",
        "initRef",
        "initDigest",
    ];
    o.as_object_mut()
        .ok_or_else(|| io::Error::other("invalid profile"))?
        .retain(|k, _| keep.contains(&k.as_str()));
    let request = json!({"profile":o,"spec":spec});
    ensure(request.to_string().len() < 65536, "request too large")?;
    let pins = pins(&o, &spec)?;
    let (base, stamp) = owner::seed(None, &o)?;
    let mut request = request;
    request["profile"]["baseSealSHA256"] = json!(owner::token(&o, &stamp));
    ensure(request.to_string().len() < 65536, "request too large")?;
    let logical = base.metadata()?.len();
    let disk = venue::ACTIVE_DISK_HEADROOM + venue::CI_EXPORT;
    let mut b = [0; 12];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| io::Error::other("random"))?;
    let id = format!("ci-{}", hex(&b));
    let exe = env::current_exe()?;
    let v = venue()?;
    let parent = v.root.join("attempts");
    if !parent.try_exists()? {
        owner::mkdir(&parent)?
    }
    owner::private(&parent)?;
    ensure(
        parent.metadata()?.dev() == v.root.metadata()?.dev(),
        "wrong filesystem",
    )?;
    venue::sockets(&parent.join(&id).join("vm"), false)?;
    venue::clone_volume(&base, &parent)?;
    let k = key(&v, true)?;
    v.admit(
        o["cpus"].as_u64().unwrap(),
        o["memoryBytes"].as_u64().unwrap(),
        disk,
    )?;
    let mut r = v.begin("ci", &id, disk)?;
    let p = v.object("ci", &id)?;
    r["logical_disk"] = json!(logical);
    r["class"] = json!("attempt");
    r["phase"] = json!("starting");
    r["pins"] = pins;
    r["cpus"] = o["cpus"].clone();
    r["memory"] = o["memoryBytes"].clone();
    r["public_key"] = json!(hex(k.public_key().as_ref()));
    r["request_hash"] = json!(hash(request.to_string().as_bytes()));
    if let Err(e) = save(&p.join("request"), &request) {
        v.abort(&r)?;
        return Err(e);
    }
    v.finish(r)?;
    let mut cmd = Command::new(exe);
    cmd.args(["__ci", &id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    match cmd.spawn() {
        Ok(_) => println!("{id}"),
        Err(e) => {
            fs::remove_dir_all(&p)?;
            v.remove(&format!("ci-{id}"))?;
            return Err(e);
        }
    }
    Ok(())
}
fn receipt(p: &Path, id: &str) -> Result<Value> {
    let st = read(&p.join("vm").join(format!("vm-status-{id}.json")))?;
    ensure(
        ["environment", "session", "incarnation"]
            .iter()
            .all(|k| st[k] == id),
        "stale receipt",
    )?;
    Ok(st)
}
// The owner removes vm/ even on rejected output. Preserve only the
// matched child's stop evidence, never its raw status or diagnostics.
fn teardown(id: &str, pid: u32, st: &Value, report: &Value) -> Result<Value> {
    ensure(
        st["incarnation"] == id
            && field(st, "pid")?.parse::<u32>().ok() == Some(pid)
            && st["vm_stopped"] == "true"
            && report["remaining"].is_u64(),
        "invalid teardown evidence",
    )?;
    let phase = match st["phase"].as_str() {
        Some("stopped") => "stopped",
        Some("failed-stopped") => "failed-stopped",
        _ => "other",
    };
    Ok(json!({
        "id": id, "host_pid": pid, "host_phase": phase,
        "vm_stopped": st["vm_stopped"] == "true", "remaining": report["remaining"]
    }))
}
fn dispatch(p: &Path, r: &Value, request: &Value, safe: &mut bool) -> Result {
    let id = field(r, "id")?;
    let d = p.join("vm");
    owner::mkdir(&d)?;
    let mut o = request["profile"].clone();
    let spec = &request["spec"];
    ensure(pins(&o, spec)? == r["pins"], "pin drift")?;
    let (base, m) = owner::seed(Some(&d), &o)?;
    venue::clone_volume(&base, &d)?;
    for n in ["store", "tmp", "goproxy-cache"] {
        owner::mkdir(&d.join(n))?;
    }
    owner::copy_store(Path::new(field(&o, "store")?), &d.join("store"), 0)?;
    owner::unchanged(Path::new(field(&o, "base")?), &base, &m)?;
    for k in ["incarnation", "session", "environment"] {
        o[k] = json!(id)
    }
    for (k, n) in [
        ("store", "store"),
        ("controlSocket", "agent.sock"),
        ("goProxySocket", "go.sock"),
        ("egressSocket", "egress.sock"),
        ("rootfs", "work.img"),
    ] {
        o[k] = json!(d.join(n))
    }
    o["directory"] = json!(d);
    o["codexArchive"] = o["sourceBundle"].clone();
    o["codexArchiveSHA256"] = r["pins"]["bundleSHA256"].clone();
    let kit = owner::kit()?;
    let cfg = json!({"options":o,"guestd":kit.join("guestd"),"launcher":kit.join("launch"),"launcherSHA256":r["pins"]["launcherSHA256"],"scratchRoot":d,"baseSHA256":o["baseSHA256"],"baseStamp":m,"disposable":true,"keepFailedScratch":false,"ci":spec});
    let mut cmd = Command::new(kit.join("pomar-host"));
    cmd.args([
        "rust-ci",
        "-actor",
        "rust-seat",
        "--config",
        "-",
        "--scratch-root",
    ])
    .arg(&d)
    .env_clear()
    .process_group(0);
    for n in [
        "HOME",
        "USER",
        "LOGNAME",
        "PATH",
        "LANG",
        "ZEO_ROOT",
        "POMAR_HOME",
        "POMAR_ROOT",
        "POMAR_VENUE",
        "POMAR_SESSION_ROOT",
        "POMAR_AGENT_ROOT",
        "POMAR_STORE",
    ] {
        if let Some(x) = env::var_os(n) {
            cmd.env(n, x);
        }
    }
    for n in ["TMPDIR", "TMP", "TEMP"] {
        cmd.env(n, d.join("tmp"));
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    *safe = false;
    recovery::pin_host(p, id, child.id())?;
    let sent = serde_json::to_writer(child.stdin.take().unwrap(), &cfg);
    let status = child.wait()?;
    let st = receipt(p, id)?;
    *safe = st["vm_stopped"] == "true"
        && st["pid"].as_str().and_then(|s| s.parse::<u32>().ok()) == Some(child.id());
    if *safe {
        if let Ok(report) = read(&d.join("export/ci.json")) {
            let proof = teardown(id, child.id(), &st, &report)?;
            save(&p.join("teardown.json"), &proof)?;
        }
    }
    ensure(
        *safe
            && st["phase"] == "stopped"
            && status.success()
            && sent.is_ok()
            && !d.join("work.img").try_exists()?,
        "VM not cleanly closed",
    )
}
fn events(v: &Value) -> Result<Value> {
    if v.is_null() {
        return Ok(json!([]));
    }
    ensure(
        v.as_array().is_some_and(|a| {
            a.len() <= 32
                && a.iter().all(|x| {
                    matches!(
                        x.as_str(),
                        Some("build" | "test" | "lint" | "package" | "warning" | "error")
                    )
                })
        }),
        "unclassified guest event",
    )?;
    Ok(v.clone())
}
fn collect(p: &Path, r: &Value, spec: &Value, elapsed: u64) -> Result<Value> {
    let dir = p.join("vm/export");
    owner::private(&dir)?;
    let report = read(&dir.join("ci.json"))?;
    let code = report["exit"]
        .as_u64()
        .filter(|n| *n <= 255)
        .ok_or_else(|| io::Error::other("invalid exit"))?;
    ensure(
        report["remaining"] == 0
            && ["stdout_bytes", "stderr_bytes", "duration_ns"]
                .iter()
                .all(|k| report[k].is_u64()),
        "invalid guest fence",
    )?;
    let phase = match field(&report, "reason")? {
        "exit" if code == 0 => "passed",
        "exit" => "failed",
        "cancelled" => "cancelled",
        "timeout" => "timeout",
        _ => return Err(io::Error::other("invalid reason")),
    };
    let stdout_events = events(&report["stdout_events"])?;
    let stderr_events = events(&report["stderr_events"])?;
    let mut artifacts = json!({});
    let mut total = 0;
    if phase == "passed" {
        for name in spec["outputs"]
            .as_array()
            .ok_or_else(|| io::Error::other("invalid outputs"))?
        {
            let n = name
                .as_str()
                .filter(|s| leaf(s))
                .ok_or_else(|| io::Error::other("invalid name"))?;
            let b = payload(&dir.join(n))?;
            total += b.len();
            ensure(total <= LIMIT as usize, "artifact set limit")?;
            artifacts[n] = json!({"bytes":b.len(),"sha256":hash(&b)});
        }
    }
    ensure(
        dir.read_dir()?.count() == 1 + artifacts.as_object().unwrap().len(),
        "unexpected export",
    )?;
    fs::remove_file(dir.join("ci.json"))?;
    fs::rename(dir, p.join("artifacts"))?;
    Ok(
        json!({"id":r["id"],"schema":SCHEMA,"phase":phase,"exit":code,"pins":r["pins"],"vm_stopped":true,"remaining":0,"elapsed_ms":elapsed,"duration_ns":report["duration_ns"],"stdout_bytes":report["stdout_bytes"],"stderr_bytes":report["stderr_bytes"],"stdout_events":stdout_events,"stderr_events":stderr_events,"artifacts":artifacts}),
    )
}
fn own(id: &str) -> Result {
    let v = venue()?;
    let (p, mut r) = load(&v, id)?;
    ensure(r["phase"] == "starting", "already claimed")?;
    let lock = File::open(&p)?;
    lock.try_lock().map_err(io::Error::other)?;
    let k = key(&v, false)?;
    ensure(
        r["public_key"] == hex(k.public_key().as_ref()),
        "key changed",
    )?;
    r["phase"] = json!("preparing");
    let original = r.clone();
    v.put(&r)?;
    drop(v);
    let start = Instant::now();
    let mut safe = true;
    let elapsed = || start.elapsed().as_millis() as u64;
    let result = (|| -> Result<Value> {
        let req = read(&p.join("request"))?;
        ensure(
            hash(req.to_string().as_bytes()) == r["request_hash"],
            "request changed",
        )?;
        dispatch(&p, &r, &req, &mut safe)?;
        collect(&p, &r, &req["spec"], elapsed())
    })();
    let _ = fs::remove_file(p.join("request"));
    r["elapsed_ms"] = json!(elapsed());
    if safe {
        let st = receipt(&p, id).ok();
        if st.as_ref().is_some_and(|s| s["vm_stopped"] == "true") {
            r["vm_stopped"] = json!(true);
        }
        let vm = p.join("vm");
        owner::annotate(&mut r, &vm, st);
        let clean = !vm.try_exists()? || fs::remove_dir_all(vm).is_ok();
        r["memory"] = json!(0);
        r["cpus"] = json!(0);
        if clean {
            r["disk"] = json!(0)
        }
        r["phase"] = json!("error");
        if let Ok(body) = result.and_then(|b| {
            if clean {
                Ok(b)
            } else {
                Err(io::Error::other("cleanup"))
            }
        }) {
            r["disk"] = json!(body["artifacts"]
                .as_object()
                .unwrap()
                .values()
                .map(|a| a["bytes"].as_u64().unwrap())
                .sum::<u64>());
            if save(&p.join("signed.json"), &sign(&k, &body)).is_ok() {
                for n in [
                    "phase",
                    "exit",
                    "remaining",
                    "vm_stopped",
                    "stdout_events",
                    "stderr_events",
                    "stdout_bytes",
                    "stderr_bytes",
                    "duration_ns",
                ] {
                    r[n] = body[n].clone();
                }
            }
        }
    } else {
        r["phase"] = json!("uncertain")
    }
    let v = venue()?;
    let (_, old) = load(&v, id)?;
    ensure(old == original, "owner fenced")?;
    v.put(&r)
}
fn terminal(r: &Value) -> bool {
    matches!(
        r["phase"].as_str(),
        Some("passed" | "failed" | "cancelled" | "timeout" | "error")
    )
}
fn inspect(v: &Venue, id: &str) -> Result<(PathBuf, Value)> {
    let (p, mut r) = load(v, id)?;
    if r["phase"] == "preparing" {
        if File::open(&p)?.try_lock().is_ok() {
            r["phase"] = json!("uncertain")
        } else if p.join("cancel").exists() {
            r["phase"] = json!("stopping")
        } else if let Ok(st) = receipt(&p, id) {
            if matches!(
                st["phase"].as_str(),
                Some("booting" | "running" | "exporting" | "stopping")
            ) {
                r["phase"] = st["phase"].clone()
            }
        }
    }
    Ok((p, r))
}
fn wait(id: &str, stop: bool) -> Result {
    let start = Instant::now();
    loop {
        let v = venue()?;
        let (p, r) = inspect(&v, id)?;
        if terminal(&r) {
            println!("{r}");
            return ensure(
                if stop {
                    r["phase"] != "error"
                } else {
                    r["phase"] == "passed"
                },
                "attempt did not complete successfully",
            );
        }
        ensure(
            r["phase"] != "uncertain",
            "unconfirmed VM stop; reservation held",
        )?;
        if stop && !p.join("cancel").exists() {
            File::create_new(p.join("cancel"))?;
        }
        drop(v);
        ensure(
            start.elapsed() < Duration::from_secs(if stop { 300 } else { 4200 }),
            "wait timeout; check attempt status",
        )?;
        thread::sleep(Duration::from_millis(150));
    }
}
pub fn command(args: &[&str]) -> Result {
    let args = match args {
        ["attempt", rest @ ..] => rest,
        other => other,
    };
    match args {
        ["__ci", id] => own(id),
        ["recover", id] => {
            println!("{}", recover(id)?);
            Ok(())
        }
        ["run" | "start", "--config", file, rest @ ..] => start(file, rest),
        ["result", "verify", file, "--key", pk, "--domain", "host-allowlisted"] => {
            offline(file, pk, None, true)
        }
        ["result", "verify", file, "--key", pk]
        | ["result", "verify", file, "--key", pk, "--domain", "ci"] => {
            offline(file, pk, None, false)
        }
        ["result", "verify", file, "--key", pk, "--artifacts", d] => {
            offline(file, pk, Some(d), false)
        }
        ["signing-key"] => {
            println!("{}", hex(key(&venue()?, true)?.public_key().as_ref()));
            Ok(())
        }
        ["jobs" | "list"] => {
            let v = venue()?;
            let mut rows = vec![];
            for e in v.root.join("ledger").read_dir()? {
                if let Some(id) = e?.file_name().to_string_lossy().strip_prefix("ci-") {
                    rows.push(inspect(&v, id)?.1)
                }
            }
            rows.sort_by_key(|r| r["id"].to_string());
            println!("{}", json!(rows));
            Ok(())
        }
        [op @ ("wait" | "stop"), id] => wait(id, *op == "stop"),
        [op, id, extra @ ..] => {
            let v = venue()?;
            let (p, r) = inspect(&v, id)?;
            match (*op, extra) {
                ("get" | "progress", []) => {
                    let mut out = r.clone();
                    let vm = p.join("vm");
                    if owner::private(&vm).is_ok() {
                        owner::annotate(&mut out, &vm, receipt(&p, id).ok());
                    }
                    println!("{out}");
                }
                ("pins", []) => println!("{}", r["pins"]),
                ("logs" | "log", []) => println!(
                    "{}",
                    json!({"id":id,"phase":r["phase"],"exit":r["exit"],"stdout_bytes":r["stdout_bytes"],"stderr_bytes":r["stderr_bytes"],"elapsed_ms":r["elapsed_ms"],"remaining":r["remaining"],"stdout_events":r["stdout_events"],"stderr_events":r["stderr_events"],"host_phase":r["host_phase"],"vm_stopped":r["vm_stopped"]})
                ),
                ("rm", []) => {
                    ensure(terminal(&r), "active or uncertain attempt")?;
                    fs::remove_dir_all(p)?;
                    v.remove(&format!("ci-{id}"))?;
                }
                ("result" | "artifact-set" | "signing-key", []) | ("output", [_]) => {
                    if *op == "signing-key" {
                        println!("{}", field(&r, "public_key")?);
                        return Ok(());
                    }
                    ensure(
                        terminal(&r) && r["phase"] != "error",
                        "signed result unavailable",
                    )?;
                    let doc = read(&p.join("signed.json"))?;
                    let body = verify(&bytes(field(&r, "public_key")?, 32)?, &doc)?;
                    ensure(
                        body["id"] == *id
                            && body["pins"] == r["pins"]
                            && body["phase"] == r["phase"],
                        "result identity mismatch",
                    )?;
                    drop(v);
                    match *op {
                        "output" => io::stdout().write_all(&artifact(
                            &p.join("artifacts"),
                            extra[0],
                            &body["artifacts"][extra[0]],
                        )?)?,
                        "result" => println!("{doc}"),
                        _ => println!("{}", body["artifacts"]),
                    }
                }
                _ => return Err(io::Error::other("invalid attempt command")),
            };
            Ok(())
        }
        _ => Err(io::Error::other("see pomar help")),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn teardown_requires_matched_host_and_report() {
        let st = json!({"incarnation":"ci-a","pid":"123","vm_stopped":"true",
                        "phase":"failed-stopped","error":"private"});
        let report = json!({"remaining":2,"stdout":"private"});
        let proof = teardown("ci-a", 123, &st, &report).unwrap();
        assert_eq!(proof["remaining"], 2);
        assert_eq!(proof["host_phase"], "failed-stopped");
        assert!(!proof.to_string().contains("private"));
        assert!(teardown("ci-b", 123, &st, &report).is_err());
        assert!(teardown("ci-a", 456, &st, &report).is_err());
        assert!(teardown("ci-a", 123, &st, &json!({})).is_err());
    }
    #[test]
    fn bounded_events() {
        assert!(events(&json!(["build", "test"])).is_ok());
        assert!(events(&json!(["private"])).is_err());
        assert!(events(&json!(vec!["test"; 33])).is_err());
    }
    #[test]
    fn bounds() {
        assert!(parse(&["--output", "a", "--", "true"]).is_ok());
        for s in ["ci.json", "Ci.JSON", "../escape", "a/b", "ready.json", ""] {
            assert!(!leaf(s))
        }
        assert!(parse(&["--output", "a", "--output", "A", "--", "x"]).is_err());
        assert!(parse(&["--timeout", "3601", "--", "x"]).is_err());
    }
    #[test]
    fn signature_fences() {
        let k = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
        let mut doc = sign(
            &k,
            &json!({"schema":SCHEMA,"vm_stopped":true,"remaining":0,"exit":0}),
        );
        let pk = k.public_key().as_ref();
        assert!(verify(pk, &doc).is_ok());
        assert!(verify(&[0; 32], &doc).is_err());
        doc["body"]["exit"] = json!(9);
        assert!(verify(pk, &doc).is_err());
    }
    #[test]
    fn artifact_custody() -> Result {
        let dir = env::temp_dir().join(format!("pm-ci-{}", std::process::id()));
        owner::mkdir(&dir)?;
        let p = dir.join("output");
        fs::write(&p, b"abc")?;
        let want = json!({"bytes":3,"sha256":hash(b"abc")});
        assert!(artifact(&dir, "output", &want).is_ok());
        fs::write(&p, b"bad")?;
        assert!(artifact(&dir, "output", &want).is_err());
        std::os::unix::fs::symlink(&p, dir.join("link"))?;
        assert!(payload(&dir.join("link")).is_err());
        fs::hard_link(&p, dir.join("alias"))?;
        assert!(payload(&p).is_err());
        fs::remove_dir_all(dir)
    }
}

fn recover(id: &str) -> Result<Value> {
    let v = venue()?;
    let (p, mut row) = load(&v, id)?;
    let _owner = recovery::exclusive(File::open(&p)?)?;
    ensure(
        matches!(row["phase"].as_str(), Some("preparing" | "uncertain")),
        "attempt is not uncertain",
    )?;
    let vm = p.join("vm");
    let present = vm.try_exists()? || vm.is_symlink();
    if present {
        owner::private(&vm)?;
        ensure(
            vm.metadata()?.dev() == p.metadata()?.dev(),
            "wrong VM filesystem",
        )?;
    }
    let path = vm.join("work.img");
    let _image = if path.try_exists()? || path.is_symlink() {
        let file = recovery::exclusive(owner::input(&path)?)?;
        let m = file.metadata()?;
        ensure(
            m.nlink() == 1
                && m.dev() == p.metadata()?.dev()
                && m.uid() == pomar_local::effective_uid(),
            "invalid work image",
        )?;
        Some(file)
    } else {
        None
    };
    let st = receipt(&p, id);
    owner::annotate(&mut row, &vm, st.as_ref().ok().cloned());
    let mut audit = recovery::evidence(&row, st)?;
    recovery::check_host(&p, id, &mut audit)?;
    recovery::publish(&v, &mut row, &p, audit)?;
    if present {
        fs::remove_dir_all(vm)?;
    }
    File::open(&p)?.sync_all()?;
    row["disk"] = json!(0);
    row["phase"] = json!("error");
    recovery::finish(&v, row)
}
