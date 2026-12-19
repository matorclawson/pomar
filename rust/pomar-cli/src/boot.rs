use super::*;

// Shared with Swift. Instant's origin is not part of its API.
pub fn now() -> Result<u64> {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: t is a live timespec.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64)
}
const STAGES: [&str; 7] = [
    "seed_check",
    "store_clone",
    "rootfs_clone",
    "vz_create_start",
    "guest_setup",
    "guestd_ready",
    "total_boot_to_ready",
];
fn row(v: &Value, vendor: &str, i: &str) -> Result<String> {
    ensure(
        v["agent"] == vendor && harness(vendor) && v["incarnation"] == i,
        "boot identity mismatch",
    )?;
    let num = |k: &str| {
        v[k].as_u64()
            .ok_or_else(|| io::Error::other("incomplete boot metrics"))
    };
    let mode = match num("mode")? {
        0 => "base",
        1 => "sealed",
        2 => "full",
        _ => return Err(io::Error::other("invalid verification mode")),
    };
    let mut s = format!(
        "Pomar-Delta-v3,{vendor},{mode},{},{}",
        num("cloned")?,
        num("copied")?
    );
    let mut sum = 0u128;
    for k in STAGES {
        let n = num(k)?;
        if k == "total_boot_to_ready" {
            ensure(n > 0 && u128::from(n) >= sum, "invalid boot duration")?
        }
        sum += u128::from(n);
        s.push_str(&format!(",{}.{:06}", n / 1_000_000, n % 1_000_000));
    }
    Ok(s)
}
pub fn record(root: &Path, d: &Path, vendor: &str, i: &str, first: bool) -> Result {
    let line = row(&read(&d.join("boot.json"))?, vendor, i)?;

    let mut f = File::options()
        .append(true)
        .create_new(first)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .mode(0o600)
        .open(root.join("Pomar-Delta-v3-Boot.csv"))?;
    let m = f.metadata()?;
    ensure(
        m.is_file() && m.nlink() == 1 && m.uid() == pomar_local::effective_uid(),
        "invalid boot report",
    )?;
    if first {
        writeln!(
            f,
            "schema,harness,verification,store_cloned_files,store_copied_files,{}_ms",
            STAGES.join("_ms,")
        )?
    }
    writeln!(f, "{line}")?;
    f.sync_all()
}
#[test]
fn boot_receipt_checks_identity_precision_and_total() {
    let mut v = json!({"agent":"claude","incarnation":"id","mode":1,"cloned":2,"copied":0,"private":"excluded"});
    for k in STAGES {
        v[k] = json!(1)
    }
    assert!(row(&v, "claude", "id").is_err());
    v["total_boot_to_ready"] = json!(12000001);
    assert!(row(&v, "codex", "id").is_err());
    assert!(row(&v, "claude", "old").is_err());
    assert_eq!(row(&v,"claude","id").unwrap(),"Pomar-Delta-v3,claude,sealed,2,0,0.000001,0.000001,0.000001,0.000001,0.000001,0.000001,12.000001");
}

#[test]
fn agy_first_header_and_append() -> Result {
    let dir = std::env::temp_dir().join(format!("pomar-boot-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let mut v = json!({"agent":"agy","incarnation":"i","mode":0,"cloned":1,"copied":0});
    for k in STAGES {
        v[k] = json!(1)
    }
    v["total_boot_to_ready"] = json!(7);
    save(&dir.join("boot.json"), &v)?;
    record(&dir, &dir, "agy", "i", true)?;
    let csv = dir.join("Pomar-Delta-v3-Boot.csv");
    let one = fs::read_to_string(&csv)?;
    assert_eq!(one.lines().count(), 2);
    assert!(one.contains("Pomar-Delta-v3,agy,"));
    assert!(record(&dir, &dir, "agy", "i", true).is_err());
    v["agent"] = json!("claude");
    fs::remove_file(dir.join("boot.json"))?;
    save(&dir.join("boot.json"), &v)?;
    record(&dir, &dir, "claude", "i", false)?;
    let both = fs::read_to_string(csv)?;
    assert_eq!(both.lines().count(), 3);
    assert_eq!(both.matches("schema,harness").count(), 1);
    fs::remove_dir_all(dir)
}
