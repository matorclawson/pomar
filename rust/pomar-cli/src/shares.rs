//! Source policy and persisted identity for retained-seat VirtioFS shares.
use super::*;
use std::{collections::BTreeSet, path::PathBuf};
fn bad() -> io::Error {
    io::Error::other("invalid directory share")
}
fn clean(path: &Path) -> Result {
    let s = path.to_str().ok_or_else(bad)?.to_lowercase();
    let mut prev = "";
    for part in s.split('/') {
        ensure(
            !matches!(
                part,
                ".ssh"
                    | ".gnupg"
                    | ".aws"
                    | ".kube"
                    | ".cloudflare"
                    | ".cloudflared"
                    | ".wrangler"
                    | ".docker"
                    | ".netrc"
                    | ".npmrc"
                    | ".pypirc"
                    | ".claude"
                    | ".codex"
                    | ".gemini"
                    | ".pomar"
                    | ".pomar-disposable-trial"
                    | "venue.json"
            ) && !owner::MARKERS.contains(&part)
                && !matches!(
                    (prev, part),
                    (".config", "gcloud" | "gh" | "hcloud")
                        | ("library", "keychains" | "application support")
                        | (".git", "hooks")
                )
                && !(prev == ".cargo" && part.starts_with("credentials")),
            "sensitive mount path",
        )?;
        prev = part;
    }
    Ok(())
}

fn group_path(p: &Path) -> Result {
    clean(p)?;
    for c in p.components() {
        let part = c.as_os_str().to_string_lossy().to_lowercase();
        ensure(
            part != ".env" && !part.starts_with(".env.") && part != ".git",
            "sensitive group state path",
        )?;
    }
    Ok(())
}

// Offline preflight only. The full policy still runs at plan, apply and launch.
pub(super) fn group_state(p: &Path, venue: &Path) -> Result {
    owner::private(p)?;
    group_path(p)?;
    ensure(!owner::overlap(p, venue), "state overlaps venue")?;
    let home = PathBuf::from(std::env::var_os("HOME").ok_or_else(bad)?).canonicalize()?;
    ensure(!home.starts_with(p), "refusing home as state")?;
    production(p, &home, std::env::var_os("ZEO_ROOT").as_deref())?;
    scan(p, p.metadata()?.dev(), false, 0, &mut 100000usize, group_path)
}

fn scan(
    dir: &Path,
    device: u64,
    git: bool,
    depth: usize,
    left: &mut usize,
    check: fn(&Path) -> Result,
) -> Result {
    ensure(depth <= 64, "share tree too deep")?;
    for item in dir.read_dir()? {
        *left = left.checked_sub(1).ok_or_else(bad)?;
        let p = item?.path();
        check(&p)?;
        let m = p.symlink_metadata()?;
        ensure(
            m.dev() == device && (m.is_dir() || m.is_file() && m.nlink() == 1),
            "share crosses device or contains a link or special file",
        )?;
        if !git {
            ensure(
                !p.file_name().unwrap().eq_ignore_ascii_case(".git"),
                "writable Git tree requires allow_git_write",
            )?
        }
        if m.is_dir() {
            scan(&p, device, git, depth + 1, left, check)?
        }
    }
    Ok(())
}

// The production Pomar state the owner policy already protects: both the
// configured spelling and the canonical one, even when the root is missing.
fn production(p: &Path, home: &Path, zeo_root: Option<&std::ffi::OsStr>) -> Result {
    let mut roots = vec![
        home.join(".pomar"),
        home.join(".local/state/pomar"),
        home.join("Library/Application Support/Pomar"),
        home.join("Library/Application Support/ac.zeo.pomar"),
        home.join("Library/Logs/ac.zeo/pomar"),
        home.join(".config/ac.zeo/pomar"),
    ];
    if let Some(z) = zeo_root.filter(|z| !z.is_empty()) {
        roots.push(PathBuf::from(z).join("state/pomar"));
    }
    for r in roots {
        ensure(
            r.is_absolute() && !owner::overlap(p, &r),
            "share overlaps production state",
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
        ensure(
            !owner::overlap(p, &resolved),
            "share overlaps production state",
        )?;
    }
    Ok(())
}

fn eligible(p: &Path, home: &Path, venue: &Path, seed: &Path, git: bool) -> Result<fs::Metadata> {
    let s = p.to_str().ok_or_else(bad)?;
    ensure(
        p.is_absolute()
            && p.canonicalize()?.as_os_str() == p.as_os_str()
            && !s.chars().any(char::is_control)
            && !s.contains('\\'),
        "canonical directory required",
    )?;
    let nested = p.starts_with(home) && p != home && home != Path::new("/");
    let volume = p
        .strip_prefix("/Volumes")
        .is_ok_and(|r| r.components().count() >= 2);
    ensure(
        (nested || volume) && p != home && !home.starts_with(p),
        "share must be below home or volume",
    )?;
    for root in [
        "/System",
        "/Library",
        "/Applications",
        "/etc",
        "/private/etc",
        "/var",
        "/private/var",
        "/tmp",
        "/private/tmp",
        "/Users/Shared",
    ] {
        ensure(!owner::overlap(p, Path::new(root)), "protected system path")?;
    }
    ensure(
        !owner::overlap(p, venue) && !owner::overlap(p, seed),
        "share overlaps venue or seed",
    )?;
    for key in [
        "POMAR_HOME",
        "POMAR_ROOT",
        "POMAR_SESSION_ROOT",
        "POMAR_AGENT_ROOT",
        "POMAR_STORE",
    ] {
        if let Some(raw) = std::env::var_os(key).filter(|s| !s.is_empty()) {
            let dir = PathBuf::from(raw);
            ensure(
                dir.is_absolute()
                    && !owner::overlap(p, &dir)
                    && (!dir.try_exists()? || !owner::overlap(p, &dir.canonicalize()?)),
                "share overlaps protected state",
            )?;
        }
    }
    ensure(
        !owner::overlap(p, &home.join(".local/state/pomar")),
        "protected home state",
    )?;
    production(p, home, std::env::var_os("ZEO_ROOT").as_deref())?;
    clean(p)?;
    for a in p.ancestors().take_while(|a| a.parent().is_some()) {
        for name in owner::MARKERS
            .iter()
            .copied()
            .chain(["venue.json", ".pomar-disposable-trial"])
        {
            ensure(
                matches!(a.join(name).symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound),
                "share near Pomar state",
            )?;
        }
        if !git && a != home {
            ensure(
                matches!(a.join(".git").symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound),
                "writable Git tree requires allow_git_write",
            )?;
        }
    }
    let m = p.symlink_metadata()?;
    ensure(
        m.is_dir() && m.uid() == pomar_local::effective_uid() && m.mode() & 0o022 == 0,
        "unsafe directory ownership or mode",
    )?;
    scan(p, m.dev(), git, 0, &mut 100000usize, clean)?;
    let after = p.symlink_metadata()?;
    ensure(
        after.dev() == m.dev()
            && after.ino() == m.ino()
            && after.uid() == m.uid()
            && after.mode() == m.mode()
            && p.canonicalize()?.as_os_str() == p.as_os_str(),
        "share changed during validation",
    )?;
    Ok(m)
}

fn alias<'a>(v: &'a Value, a: &str, b: &str) -> Result<(&'a str, bool)> {
    match (v.get(a), v.get(b)) {
        (Some(_), None) => Ok((field(v, a)?, false)),
        (None, Some(_)) => Ok((field(v, b)?, true)),
        _ => Err(bad()),
    }
}
pub(super) fn resolve(raw: &Value, venue: &Path, seed: &Path, pinned: bool) -> Result<Value> {
    let mounts = raw.as_array().ok_or_else(bad)?;
    ensure(mounts.len() <= 8, "maximum eight shares")?;
    let home = PathBuf::from(std::env::var_os("HOME").ok_or_else(bad)?).canonicalize()?;
    let mut targets = BTreeSet::new();
    let mut sources: Vec<&Path> = vec![];
    let mut result = vec![];
    for x in mounts {
        let (source, destination, ro, git) = if pinned {
            (
                field(x, "source")?,
                field(x, "destination")?.to_owned(),
                x["readOnly"].as_bool().ok_or_else(bad)?,
                x["allowGitWrite"].as_bool().ok_or_else(bad)?,
            )
        } else {
            ensure(
                x.as_object().is_some_and(|m| {
                    m.keys().all(|k| {
                        matches!(
                            k.as_str(),
                            "source" | "hostPath" | "name" | "target" | "mode" | "allow_git_write"
                        )
                    })
                }),
                "unknown mount key",
            )?;
            let (src, _) = alias(x, "source", "hostPath")?;
            let (dst, short) = alias(x, "target", "name")?;
            let mode = if x.get("mode").is_some() {
                field(x, "mode")?
            } else {
                "ro"
            };
            ensure(matches!(mode, "ro" | "rw"), "invalid mount mode")?;
            (
                src,
                if short {
                    format!("/mnt/{dst}")
                } else {
                    dst.into()
                },
                mode == "ro",
                x.get("allow_git_write")
                    .unwrap_or(&Value::Bool(false))
                    .as_bool()
                    .ok_or_else(bad)?,
            )
        };
        let slug = destination.strip_prefix("/mnt/").ok_or_else(bad)?;
        ensure(
            valid(slug)
                && slug.len() <= 32
                && slug == slug.to_ascii_lowercase()
                && targets.insert(destination.clone()),
            "invalid or repeated target",
        )?;
        let p = Path::new(source);
        ensure(
            !sources.iter().any(|q| owner::overlap(p, q)),
            "overlapping mount roots",
        )?;
        sources.push(p);
        let m = eligible(p, &home, venue, seed, ro || git)?;
        let desc = json!({"source":source,"destination":destination,"readOnly":ro,"allowGitWrite":git,"device":m.dev(),"inode":m.ino()});
        ensure(!pinned || x == &desc, "share identity changed")?;
        result.push(desc);
    }
    result.sort_by(|a, b| a["destination"].as_str().cmp(&b["destination"].as_str()));
    Ok(Value::Array(result))
}
pub(super) fn verify(o: &Value, venue: &Path) -> Result {
    if let Some(m) = o.get("mounts") {
        resolve(
            m,
            venue,
            Path::new(field(o, "base")?).parent().ok_or_else(bad)?,
            true,
        )?;
    }
    if let Some(c) = o.get("cdp") {
        ensure(cdp::check(c)? == *c, "noncanonical CDP policy")?
    }
    Ok(())
}

#[test]
fn directory_policy() -> Result {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let home = PathBuf::from(std::env::var_os("HOME").ok_or_else(bad)?).canonicalize()?;
    let root = home.join(persistent::random("pomar-acl")?);
    owner::mkdir(&root)?;
    let data = root.join("data");
    owner::mkdir(&data)?;
    let venue = root.join("venue");
    let seed = root.join("seed");
    let read = json!([{"name":"data","source":data}]);
    let write = json!([{"target":"/mnt/data","source":data,"mode":"rw"}]);
    let check = |v: &Value| resolve(v, &venue, &seed, false);
    let pinned = check(&read)?;
    assert_eq!(pinned[0]["readOnly"], true);
    assert_eq!(check(&write)?[0]["readOnly"], false);
    assert!(resolve(&read, &data, &seed, false).is_err());
    assert!(resolve(&read, &venue, &data.join("seed"), false).is_err());
    assert!(check(&json!([read[0], write[0]])).is_err());
    for target in [
        "/",
        "/mnt/../etc",
        "/work",
        "/mnt/UP",
        "/mnt/-bad",
        "/mnt/a/b",
    ] {
        assert!(check(&json!([{"source":data,"target":target}])).is_err())
    }
    let link = root.join("link");
    symlink(&data, &link)?;
    for p in [&link, &home, &data.join("../data"), &data.join(".")] {
        assert!(check(&json!([{"name":"data","source":p}])).is_err())
    }
    fs::set_permissions(&data, fs::Permissions::from_mode(0o777))?;
    assert!(check(&read).is_err());
    fs::set_permissions(&data, fs::Permissions::from_mode(0o700))?;
    for s in [
        ".ssh",
        ".claude",
        "workspace.ext4",
        ".gemini",
        ".aws",
        ".config/gcloud",
        ".config/hcloud",
        ".config/.wrangler",
        ".cloudflare",
        ".cloudflared",
        ".wrangler",
        "Library/Keychains",
        ".cargo/credentials.toml",
    ] {
        let child = data.join(s);
        fs::create_dir_all(&child)?;
        assert!(check(&read).is_err(), "{s}");
        fs::remove_dir_all(data.join(s.split('/').next().unwrap()))?;
    }
    owner::mkdir(&data.join(".git"))?;
    assert!(check(&write).is_err());
    let mut git = write.clone();
    git[0]["allow_git_write"] = json!(true);
    check(&git)?;
    owner::mkdir(&data.join(".git/hooks"))?;
    assert!(check(&git).is_err() && check(&read).is_err());
    fs::rename(&data, root.join("prior"))?;
    owner::mkdir(&data)?;
    assert!(resolve(&pinned, &venue, &seed, true).is_err());
    fs::remove_dir_all(root)
}

#[test]
fn directory_policy_protects_production_state() -> Result {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or_else(bad)?).canonicalize()?;
    let zeo = home.join(persistent::random("zeo-root")?);
    let state = zeo.join("state/pomar");
    let z = Some(zeo.as_os_str());
    // A missing production root is still protected, and so is anything
    // inside or around it.
    for p in [&zeo, &state, &state.join("venue"), &zeo.join("state")] {
        assert!(production(p, &home, z).is_err(), "{}", p.display());
    }
    assert!(production(&zeo.join("work"), &home, z).is_ok());
    assert!(production(&home.join(".pomar/x"), &home, None).is_err());
    for legacy_or_canonical in [
        "Library/Application Support/Pomar",
        "Library/Application Support/ac.zeo.pomar",
        "Library/Logs/ac.zeo/pomar",
        ".config/ac.zeo/pomar",
    ] {
        let root = home.join(legacy_or_canonical);
        for p in [root.clone(), root.join("venue"), root.parent().unwrap().into()] {
            assert!(production(&p, &home, None).is_err(), "{}", p.display());
        }
    }
    // Another product's ac.zeo directory is not Pomar's.
    assert!(production(&home.join(".config/ac.zeo/orchard"), &home, None).is_ok());
    // The canonical spelling of an aliased root is protected too.
    let real = home.join(persistent::random("zeo-real")?);
    owner::mkdir(&real)?;
    owner::mkdir(&real.join("state"))?;
    std::os::unix::fs::symlink(&real, &zeo)?;
    assert!(production(&real.join("state/pomar/venue"), &home, z).is_err());
    fs::remove_file(&zeo)?;
    fs::remove_dir_all(&real)?;
    Ok(())
}
