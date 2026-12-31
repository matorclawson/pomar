//! Offline reconciliation. The caller holds the venue, owner and image
//! locks until the terminal ledger record has been durably replaced.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn phase(st: &Value) -> &str {
    match st["phase"].as_str() {
        Some(
            p @ ("booting"
            | "boot-uncertain"
            | "boot-failed-stopped"
            | "boot-not-created"
            | "running"
            | "exporting"
            | "stopping"
            | "stop-uncertain"
            | "failed-stopped"
            | "cleanup-failed"
            | "stopped"),
        ) => p,
        _ => "other",
    }
}

pub fn exclusive(file: File) -> Result<File> {
    file.try_lock()
        .map_err(|_| io::Error::other("owner or image locked, recovery refused"))?;
    Ok(file)
}

fn parse_pid(value: &Value) -> Result<i32> {
    let pid = value
        .as_str()
        .and_then(|s| s.parse::<i32>().ok())
        .or_else(|| value.as_u64().and_then(|n| i32::try_from(n).ok()))
        .filter(|n| *n > 0)
        .ok_or_else(|| io::Error::other("invalid host PID"))?;
    Ok(pid)
}

fn dead(value: &Value) -> Result<i32> {
    let pid = parse_pid(value)?;
    // SAFETY: signal zero checks existence without delivering a signal.
    ensure(
        unsafe { libc::kill(pid, 0) } == -1
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH),
        "host PID live or unverifiable",
    )?;
    Ok(pid)
}

fn collect(row: &Value, status: Result<Value>) -> Result<Value> {
    let recorded = row.get("host_pid").map(parse_pid).transpose()?;
    let (previous, checked) = match status {
        Ok(st) => {
            ensure(
                phase(&st) != "other" && (row["kind"] == "ci" || st["vm_stopped"] != "true"),
                "invalid or stopped host status",
            )?;
            let pid = parse_pid(&st["pid"])?;
            ensure(recorded.is_none_or(|n| n == pid), "host PID mismatch")?;
            (json!(phase(&st)), Some(pid))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (Value::Null, recorded),
        Err(e) => return Err(e),
    };
    let mut audit = json!({"id":field(row,"id")?, "previous_host_phase":previous,
        "host_pid_checked":checked, "recovered_at_ns":SystemTime::now()
            .duration_since(UNIX_EPOCH).map_err(io::Error::other)?.as_nanos()});
    if row["kind"] == "seat" {
        audit["incarnation"] = json!(field(row, "incarnation")?);
    }
    Ok(audit)
}

// Persist intent with capacity still charged. On a cleanup/commit retry,
// revalidate locks and PID evidence, never overwrite the original audit.
pub fn publish(v: &venue::Venue, row: &mut Value, dir: &Path, mut audit: Value) -> Result {
    let path = dir.join("recovered.json");
    if let Some(old) = row.get("recovery_pending") {
        ensure(
            old["id"] == audit["id"]
                && old["incarnation"] == audit["incarnation"]
                && (audit["previous_host_phase"].is_null()
                    || (old["previous_host_phase"] == audit["previous_host_phase"]
                        && old["host_pid_checked"] == audit["host_pid_checked"])),
            "recovery evidence changed",
        )?;
        if !old["host_pid_checked"].is_null() {
            ensure(
                old["host_pid_checked"] == audit["host_pid_checked"]
                    && old["host_identity"] == audit["host_identity"],
                "host identity changed",
            )?;
        }
        audit = old.clone();
        if path.try_exists()? {
            ensure(
                read(&path)? == audit && path.symlink_metadata()?.mode() & 0o7777 == 0o400,
                "recovery receipt changed",
            )?;
            return File::open(dir)?.sync_all();
        }
    } else {
        ensure(
            !path.try_exists()? && !path.is_symlink(),
            "recovery receipt already exists",
        )?;
        row["recovery_pending"] = audit.clone();
        v.put(row)?;
    }
    let temp = dir.join(format!(".audit-{}", std::process::id()));
    let mut file = File::options()
        .create_new(true)
        .write(true)
        .mode(0o400)
        .open(&temp)?;
    let result = (|| -> Result {
        serde_json::to_writer(&mut file, &audit)?;
        file.sync_all()?;
        fs::hard_link(&temp, path)
    })();
    fs::remove_file(temp)?;
    result?;
    File::open(dir)?.sync_all()
}

pub fn finish(v: &venue::Venue, mut row: Value) -> Result<Value> {
    row.as_object_mut().unwrap().remove("recovery_pending");
    row["cpus"] = json!(0);
    row["memory"] = json!(0);
    row["disk_headroom"] = json!(0);
    row["recovered"] = json!(true);
    v.put(&row)?;
    Ok(row)
}

#[test]
fn live_or_invalid_is_never_dead() {
    for n in [
        json!(std::process::id()),
        json!("0"),
        json!(-1),
        json!(4294967297u64),
        Value::Null,
    ] {
        assert!(dead(&n).is_err());
    }
}

#[test]
fn status_errors_fail_closed() {
    let row = json!({"id":"ci-test","kind":"ci"});
    assert!(collect(&row, Err(io::ErrorKind::PermissionDenied.into())).is_err());
    assert!(collect(&row, Ok(json!({"phase":"running"}))).is_err());
    let audit = collect(&row, Err(io::ErrorKind::NotFound.into())).unwrap();
    assert!(audit["host_pid_checked"].is_null());
}

// Publish before writing configuration to the child's stdin. A new host
// cannot boot in the gap between owner death and Swift's first status.
// Keep this outside the strict runtime directory checked by Swift.
pub fn pin_host(dir: &Path, inc: &str, pid: u32) -> Result {
    let pin = json!({"incarnation":inc,"pid":pid});
    parse_pid(&pin["pid"])?;
    #[cfg(target_os = "macos")]
    let pin = {
        let mut value = pin;
        value["identity"] = identity(pid as i32)?;
        value
    };
    save(&dir.join(format!("host-{inc}.json")), &pin)?;
    File::open(dir)?.sync_all()
}

#[cfg(any(test, target_os = "macos"))]
fn valid_identity(v: &Value) -> Result {
    let boot = field(v, "boot_session_uuid")?;
    ensure(
        boot.len() == 36
            && boot.bytes().enumerate().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    c == b'-'
                } else {
                    c.is_ascii_hexdigit() && !c.is_ascii_uppercase()
                }
            })
            && v["start_tvsec"].as_u64().is_some_and(|n| n > 0)
            && v["start_tvusec"].as_u64().is_some_and(|n| n < 1_000_000)
            && v.as_object().is_some_and(|o| o.len() == 3),
        "invalid host identity",
    )
}

#[cfg(target_os = "macos")]
fn boot() -> Result<String> {
    let mut buf = [0u8; 64];
    let mut n = buf.len();
    // SAFETY: fixed mutable output, exact size and no sysctl write.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut n,
            std::ptr::null_mut(),
            0,
        )
    };
    ensure(
        rc == 0 && n == 37 && buf[36] == 0,
        "unavailable boot identity",
    )?;
    Ok(std::str::from_utf8(&buf[..36])
        .map_err(io::Error::other)?
        .to_ascii_lowercase())
}

#[cfg(target_os = "macos")]
fn identity(pid: i32) -> Result<Value> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: kernel receives a full-size aligned BSD info buffer.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    ensure(n == size, "unavailable host start time")?;
    // SAFETY: checked exact kernel response length.
    let info = unsafe { info.assume_init() };
    ensure(info.pbi_pid == pid as u32, "host PID mismatch")?;
    let value = json!({"boot_session_uuid":boot()?,"start_tvsec":info.pbi_start_tvsec,"start_tvusec":info.pbi_start_tvusec});
    valid_identity(&value)?;
    Ok(value)
}

#[cfg(any(test, target_os = "macos"))]
fn distinguish(
    saved: &Value,
    current_boot: &str,
    lookup: impl FnOnce() -> Result<Value>,
) -> Result {
    valid_identity(saved)?;
    let mut next = saved.clone();
    next["boot_session_uuid"] = json!(current_boot);
    valid_identity(&next)?;
    if next != *saved {
        return Ok(());
    }
    let live = lookup()?;
    valid_identity(&live)?;
    ensure(
        live["boot_session_uuid"] == current_boot && live != *saved,
        "host PID live or unverifiable",
    )
}

// All PID sources must agree before considering reuse. Old pins remain ESRCH-only.
fn bind(audit: &mut Value, pin: &Value, inc: &str) -> Result {
    ensure(pin["incarnation"] == inc, "stale host PID record")?;
    let pid = parse_pid(&pin["pid"])?;
    ensure(
        audit["host_pid_checked"].is_null() || audit["host_pid_checked"] == pid,
        "host PID mismatch",
    )?;
    audit["host_pid_checked"] = json!(pid);
    if let Some(saved) = pin.get("identity") {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = saved;
            return Err(io::Error::other("foreign host identity"));
        }
        #[cfg(target_os = "macos")]
        {
            valid_identity(saved)?;
            if dead(&pin["pid"]).is_err() {
                distinguish(saved, &boot()?, || identity(pid))?;
            }
            audit["host_identity"] = saved.clone();
            return Ok(());
        }
    }
    dead(&pin["pid"])?;
    Ok(())
}

pub fn evidence(dir: &Path, inc: &str, row: &Value, status: Result<Value>) -> Result<Value> {
    let mut audit = collect(row, status)?;
    let prior = &row["recovery_pending"]["host_pid_checked"];
    if !prior.is_null() {
        let pid = parse_pid(prior)?;
        ensure(
            audit["host_pid_checked"].is_null() || audit["host_pid_checked"] == pid,
            "retry PID mismatch",
        )?;
        audit["host_pid_checked"] = json!(pid);
    }
    match read(&dir.join(format!("host-{inc}.json"))) {
        Ok(pin) => bind(&mut audit, &pin, inc)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !audit["host_pid_checked"].is_null() {
                dead(&audit["host_pid_checked"])?;
            }
        }
        Err(e) => return Err(e),
    }
    Ok(audit)
}

#[test]
fn reuse_requires_complete_process_identity() -> Result {
    let id = json!({"boot_session_uuid":"12345678-1234-1234-1234-123456789abc","start_tvsec":1,"start_tvusec":4});
    let boot = field(&id, "boot_session_uuid")?;
    assert!(distinguish(&id, boot, || Ok(id.clone())).is_err());
    assert!(distinguish(&id, boot, || Err(io::ErrorKind::PermissionDenied.into())).is_err());
    assert!(distinguish(&id, "bad", || unreachable!()).is_err());
    distinguish(
        &id,
        "12345678-1234-1234-1234-123456789abd",
        || unreachable!(),
    )?;
    let mut other = id.clone();
    other["start_tvusec"] = json!(5);
    distinguish(&id, boot, || Ok(other.clone()))?;
    other["start_tvusec"] = json!(1_000_000);
    assert!(distinguish(&id, boot, || Ok(other)).is_err());
    Ok(())
}
#[test]
fn recovery_checks_all_pid_sources() -> Result {
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(persistent::random("pid-test")?);
    owner::mkdir(&dir)?;
    let row = json!({"kind":"ci","id":"c","host_pid":pid});
    let missing = || Err(io::ErrorKind::NotFound.into());
    assert!(evidence(&dir, "c", &row, missing()).is_err());
    assert!(evidence(&dir, "c", &row, Ok(json!({"pid":pid+1,"phase":"running"}))).is_err());
    pin_host(&dir, "c", pid)?;
    let pin = read(&dir.join("host-c.json"))?;
    assert!(bind(&mut json!({}), &pin, "wrong").is_err());
    assert!(evidence(&dir, "c", &row, missing()).is_err());
    #[cfg(target_os = "macos")]
    {
        let mut stale = pin.clone();
        stale["identity"]["start_tvusec"] =
            json!((pin["identity"]["start_tvusec"].as_u64().unwrap() + 1) % 1_000_000);
        bind(&mut json!({}), &stale, "c")?;
    }
    fs::remove_dir_all(dir)
}
