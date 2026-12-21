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

fn dead(value: &Value) -> Result<i32> {
    let pid = value
        .as_str()
        .and_then(|s| s.parse::<i32>().ok())
        .or_else(|| value.as_u64().and_then(|n| i32::try_from(n).ok()))
        .filter(|n| *n > 0)
        .ok_or_else(|| io::Error::other("invalid host PID"))?;
    // SAFETY: signal zero checks existence without delivering a signal.
    ensure(
        unsafe { libc::kill(pid, 0) } == -1
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH),
        "host PID live or unverifiable",
    )?;
    Ok(pid)
}

pub fn evidence(row: &Value, status: Result<Value>) -> Result<Value> {
    let recorded = row.get("host_pid").map(dead).transpose()?;
    let (previous, checked) = match status {
        Ok(st) => {
            ensure(
                phase(&st) != "other" && (row["kind"] == "ci" || st["vm_stopped"] != "true"),
                "invalid or stopped host status",
            )?;
            let pid = dead(&st["pid"])?;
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
            dead(&old["host_pid_checked"])?;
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
    assert!(evidence(&row, Err(io::ErrorKind::PermissionDenied.into())).is_err());
    assert!(evidence(&row, Ok(json!({"phase":"running"}))).is_err());
    let audit = evidence(&row, Err(io::ErrorKind::NotFound.into())).unwrap();
    assert!(audit["host_pid_checked"].is_null());
}

// Publish before writing configuration to the child's stdin. A new host
// cannot boot in the gap between owner death and Swift's first status.
// Keep this outside the strict runtime directory checked by Swift.
pub fn pin_host(dir: &Path, inc: &str, pid: u32) -> Result {
    save(
        &dir.join(format!("host-{inc}.json")),
        &json!({"incarnation": inc, "pid":pid}),
    )?;
    File::open(dir)?.sync_all()
}

pub fn check_host(dir: &Path, inc: &str, audit: &mut Value) -> Result {
    match read(&dir.join(format!("host-{inc}.json"))) {
        Ok(pin) => {
            ensure(pin["incarnation"] == inc, "stale host PID record")?;
            let pid = dead(&pin["pid"])?;
            ensure(
                audit["host_pid_checked"].is_null() || audit["host_pid_checked"] == pid,
                "host PID mismatch",
            )?;
            audit["host_pid_checked"] = json!(pid);
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()), // pre-Slice 22
        Err(e) => Err(e),
    }
}
