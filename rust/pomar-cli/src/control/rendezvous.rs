//! Compiled only into explicit qualification builds. No new RPC or writer.
//! Wait outside the hub mutex for the real cancel handler's atomic flag.
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{fs, thread};

pub(super) fn observe(
    root: &Path,
    seat: &str,
    turn: &str,
    flag: &AtomicBool,
    timeout: Duration,
) -> bool {
    if seat != "r0"
        || root.file_name().and_then(|v| v.to_str()) != Some("v")
        || turn.len() != 18
        || !turn.starts_with("t-")
        || !turn[2..].bytes().all(|b| b.is_ascii_hexdigit())
        || flag.load(Ordering::Acquire)
    {
        return false;
    }
    let Some(work) = root.parent() else {
        return false;
    };
    let marker = work.join(format!("synced-{turn}"));
    if fs::create_dir(&marker).is_err() {
        return false;
    }
    let start = Instant::now();
    while start.elapsed() < timeout {
        if flag.load(Ordering::Acquire) {
            return fs::create_dir(work.join(format!("observed-{turn}"))).is_ok();
        }
        thread::sleep(Duration::from_millis(1));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_real_cancel_after_ready_releases_the_wait() {
        let dir = std::env::temp_dir().join(format!("prv-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let root = dir.join("v");
        let flag = AtomicBool::new(false);
        let id = "t-aaaaaaaaaaaaaaaa";
        assert!(!observe(&root, "other", id, &flag, Duration::ZERO));
        assert!(!observe(&root, "r0", "t-../bad", &flag, Duration::ZERO));
        assert!(!observe(
            &root,
            "r0",
            "t-bbbbbbbbbbbbbbbb",
            &flag,
            Duration::ZERO
        ));
        assert!(!flag.load(Ordering::Acquire));
        thread::scope(|scope| {
            let handle = scope.spawn(|| observe(&root, "r0", id, &flag, Duration::from_secs(3)));
            let now = Instant::now();
            while !dir.join(format!("synced-{id}")).is_dir() {
                assert!(now.elapsed() < Duration::from_secs(2));
                thread::yield_now();
            }
            assert!(!handle.is_finished());
            flag.store(true, Ordering::Release);
            assert!(handle.join().unwrap());
        });
        assert!(dir.join(format!("observed-{id}")).is_dir());
        flag.store(false, Ordering::Release);
        assert!(!observe(&root, "r0", id, &flag, Duration::ZERO));
        fs::remove_dir_all(dir).unwrap();
    }
}
// An absolute alias is valid only if both names still resolve to the same
// existing venue directory. Two failures can never constitute a match.
pub(super) fn same_venue(root: &Path, pin: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    fn identity(path: &Path) -> Option<(u64, u64)> {
        if !path.is_absolute() {
            return None;
        }
        let m = fs::metadata(fs::canonicalize(path).ok()?).ok()?;
        m.is_dir().then_some((m.dev(), m.ino()))
    }
    matches!((identity(root),identity(pin)),(Some(a),Some(b)) if a==b)
}

#[test]
fn qualification_root_aliases_and_mismatches() {
    use std::os::unix::fs::symlink;
    let d = std::env::temp_dir().join(format!("pqid-{}", std::process::id()));
    fs::create_dir(&d).unwrap();
    let v = d.join("v");
    let alt = d.join("alias");
    let f = d.join("file");
    assert!(!same_venue(&v, &alt));
    fs::create_dir(&v).unwrap();
    fs::write(&f, b"").unwrap();
    symlink(&v, &alt).unwrap();
    assert!(same_venue(&v, &alt));
    assert!(!same_venue(&v, &d));
    assert!(!same_venue(&f, &f));
    assert!(!same_venue(&v, Path::new("v")));
    fs::remove_dir(&v).unwrap();
    assert!(!same_venue(&v, &alt));
    fs::remove_dir_all(d).unwrap();
}
