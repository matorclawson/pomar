// Linux, unprivileged UID/GID 1000, real Git. No VM or network needed.
use super::*;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

fn git(repo: &Path, args: &[&str]) -> std::process::Output {
    Command::new("/usr/bin/git")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/nonexistent")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap()
}
fn ok(repo: &Path, args: &[&str]) {
    let out = git(repo, args);
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn tree(dir: &Path, readonly: bool, entries: &mut Vec<(PathBuf, u64, i64, i64, Vec<u8>)>) {
    let mut paths: Vec<_> = dir.read_dir().unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            tree(&p, readonly, entries);
        } else {
            let m = p.metadata().unwrap();
            if readonly && m.mode() & 0o777 != 0o444 {
                fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
            }
            let m = p.metadata().unwrap();
            entries.push((
                p.clone(),
                m.ino(),
                m.ctime(),
                m.ctime_nsec(),
                fs::read(p).unwrap(),
            ));
        }
    }
    if !readonly || dir.metadata().unwrap().mode() & 0o777 != 0o555 {
        let mode = if readonly { 0o555 } else { 0o700 };
        fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
    }
    let m = dir.metadata().unwrap();
    entries.push((dir.to_owned(), m.ino(), m.ctime(), m.ctime_nsec(), vec![]));
}

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        tree(&self.0.join("work/.git"), false, &mut vec![]);
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn readonly_repo_roundtrip_and_limits() {
    let parent = std::env::temp_dir().join(format!("pm21-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&parent).unwrap();
    let m = parent.metadata().unwrap();
    assert_eq!((m.uid(), m.gid()), (1000, 1000), "run as seat UID/GID 1000");
    let work = parent.join("work");
    let scratch = parent.join("scratch");
    let patch = parent.join("patch");
    let target = parent.join("target");
    fs::create_dir(&scratch).unwrap();
    ok(&parent, &["init", "-q", "work"]);
    let _cleanup = Fixture(parent.clone());
    for (name, bytes) in [
        ("edit", "old"),
        ("delete", "gone"),
        (".gitignore", "*.ignored\n"),
    ] {
        fs::write(work.join(name), bytes).unwrap();
    }
    ok(&work, &["add", "-A"]);
    ok(
        &work,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.test",
            "commit",
            "-qm",
            "base",
        ],
    );
    ok(&parent, &["clone", "--no-local", "-q", "work", "target"]);
    export(&work, &scratch, &patch).unwrap();
    assert_eq!(patch.metadata().unwrap().len(), 0);
    fs::remove_file(&patch).unwrap();
    // Reproduce the live failure with only an untracked file.
    fs::write(work.join("only-new"), "hello").unwrap();
    let old = git(
        &work,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "HEAD",
            "--",
        ],
    );
    assert!(old.status.success() && old.stdout.is_empty());
    export(&work, &scratch, &patch).unwrap();
    ok(
        &target,
        &["apply", "--check", "--index", patch.to_str().unwrap()],
    );
    assert!(fs::read_to_string(&patch).unwrap().contains("only-new"));
    fs::remove_file(&patch).unwrap();
    fs::remove_file(work.join("only-new")).unwrap();
    fs::write(work.join("forced.ignored"), "already staged").unwrap();
    ok(&work, &["add", "-f", "forced.ignored"]);
    fs::write(work.join("edit"), "staged").unwrap();
    ok(&work, &["add", "edit"]);
    ok(&work, &["update-index", "--assume-unchanged", "edit"]);
    fs::write(work.join("edit"), "new").unwrap();
    fs::remove_file(work.join("delete")).unwrap();
    fs::create_dir(work.join("nested")).unwrap();
    fs::write(work.join("nested/new"), b"new\0binary").unwrap();
    fs::write(work.join("script"), "echo test").unwrap();
    fs::set_permissions(work.join("script"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink("nested/new", work.join("link")).unwrap();
    fs::write(work.join("skip.ignored"), "must stay private").unwrap();
    let dot = work.join(".git");
    let mut before = vec![];
    tree(&dot, true, &mut before);
    assert!(!git(&work, &["add", "-A"]).status.success());
    export(&work, &scratch, &patch).unwrap();
    assert!(scratch.read_dir().unwrap().next().is_none());
    ok(&target, &["apply", "--index", patch.to_str().unwrap()]);
    assert_eq!(fs::read(target.join("edit")).unwrap(), b"new");
    assert_eq!(fs::read(target.join("nested/new")).unwrap(), b"new\0binary");
    assert_eq!(
        fs::read(target.join("forced.ignored")).unwrap(),
        b"already staged"
    );
    assert_eq!(
        fs::read_link(target.join("link")).unwrap(),
        Path::new("nested/new")
    );
    assert_ne!(target.join("script").metadata().unwrap().mode() & 0o111, 0);
    assert!(!target.join("delete").exists() && !target.join("skip.ignored").exists());
    fs::remove_file(&patch).unwrap();

    fs::write(work.join("huge"), vec![b'x'; PATCH_LIMIT as usize + 1]).unwrap();
    assert!(export(&work, &scratch, &patch).is_err());
    assert!(!patch.exists() && scratch.read_dir().unwrap().next().is_none());
    fs::remove_file(work.join("huge")).unwrap();
    let mut after = vec![];
    tree(&dot, true, &mut after);
    assert!(before == after, "Git metadata or contents changed");

    fs::set_permissions(&dot, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_file(dot.join("index")).unwrap();
    export(&work, &scratch, &patch).unwrap();
    assert!(!dot.join("index").exists());
    let diff = fs::read_to_string(&patch).unwrap();
    assert!(diff.contains("nested/new") && !diff.contains("forced.ignored"));
    fs::remove_file(&patch).unwrap();
    fs::write(dot.join("index"), "invalid index").unwrap();
    assert!(export(&work, &scratch, &patch).is_err());
    assert!(!patch.exists() && scratch.read_dir().unwrap().next().is_none());
}
