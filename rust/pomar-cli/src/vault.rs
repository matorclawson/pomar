//! Owner-authorized, per-vendor bundles. The venue must be on private storage.
use super::*;
use std::{collections::BTreeSet, path::PathBuf};
use venue::Venue;
const MAX: usize = 4 << 20;
fn allowed(a: &str, k: &str) -> bool {
    matches!(
        (a, k),
        ("codex", "OPENAI_API_KEY")
            | ("agy", "GEMINI_API_KEY" | "GOOGLE_API_KEY" | "AGY_ADC_AUTH")
            | ("claude", "ANTHROPIC_API_KEY" | "CLAUDE_CODE_OAUTH_TOKEN")
    )
}
fn path(v: &Venue, id: &str) -> Result<PathBuf> {
    ensure(
        valid(id) && id == id.to_ascii_lowercase(),
        "invalid credential name",
    )?;
    let d = v.root.join("credentials");
    owner::private(&d)?;
    Ok(d.join(id))
}
pub fn describe(v: &Venue, id: &str) -> Result<Value> {
    let p = path(v, id)?;
    let mut f = owner::input(&p)?;
    let m = f.metadata()?;
    ensure(
        m.uid() == pomar_local::effective_uid()
            && m.mode() & 0o7777 == 0o600
            && m.nlink() == 1
            && m.len() <= MAX as u64,
        "invalid credential custody",
    )?;
    let mut head = [0; 12];
    f.read_exact(&mut head)?;
    let agent = ["agy", "claude", "codex"]
        .into_iter()
        .find(|a| head.starts_with(format!("PM13 {a}\n").as_bytes()))
        .ok_or_else(|| io::Error::other("bad credential header"))?;
    io::Seek::rewind(&mut f)?;
    Ok(json!({"id":id,"agent":agent,"bytes":m.len(),"digest":owner::digest(&mut f)?}))
}
fn add(buf: &mut Vec<u8>, key: &str, value: &[u8]) -> Result {
    ensure(
        key.len() <= 512 && buf.len() + 8 + key.len() + value.len() <= MAX,
        "bundle exceeds bounds",
    )?;
    buf.extend((key.len() as u32).to_be_bytes());
    buf.extend((value.len() as u32).to_be_bytes());
    buf.extend(key.as_bytes());
    buf.extend(value);
    Ok(())
}
fn tree(base: &Path, d: &Path, buf: &mut Vec<u8>, count: &mut usize) -> Result {
    owner::private(d)?;
    for entry in d.read_dir()? {
        *count += 1;
        ensure(*count <= 256, "too many entries")?;
        let p = entry?.path();
        let m = p.symlink_metadata()?;
        let name = p
            .strip_prefix(base)
            .unwrap()
            .to_str()
            .ok_or_else(|| io::Error::other("invalid filename"))?;
        ensure(
            name.len() < 512 && name.split('/').count() <= 16,
            "auth path too deep",
        )?;
        if m.is_dir() {
            tree(base, &p, buf, count)?;
            continue;
        }
        ensure(
            m.is_file()
                && m.nlink() == 1
                && m.uid() == pomar_local::effective_uid()
                && m.mode() & 0o077 == 0,
            "private regular auth files required",
        )?;
        let mut b = vec![];
        owner::input(&p)?.take(MAX as u64 + 1).read_to_end(&mut b)?;
        add(buf, &format!("/{name}"), &b)?;
    }
    Ok(())
}
pub fn check(v: &Venue, r: &Value) -> Result {
    if let Some(id) = r["credential"].as_str() {
        let m = describe(v, id)?;
        ensure(
            m["agent"] == r["agent"] && m["digest"] == r["credential_digest"],
            "credential changed or wrong vendor",
        )?;
    }
    Ok(())
}
pub fn command(a: &[&str]) -> Result {
    let v = crate::persistent::open()?;
    let d = v.root.join("credentials");
    if !d.try_exists()? {
        owner::mkdir(&d)?
    }
    owner::private(&d)?;
    match a {
        ["ls"] => {
            let mut rows = vec![];
            for f in d.read_dir()? {
                rows.push(describe(&v, &f?.file_name().to_string_lossy())?)
            }
            println!("{}", json!(rows));
        }
        ["rm", id] => {
            for e in v.root.join("ledger").read_dir()? {
                let r = read(&e?.path())?;
                ensure(
                    r["kind"] != "seat" || r["credential"] != *id || r["phase"] == "stopped",
                    "credential in use",
                )?;
            }
            describe(&v, id)?;
            fs::remove_file(path(&v, id)?)?;
        }
        ["put", id, "--agent", agent, rest @ ..] if harness(agent) => {
            let p = path(&v, id)?;
            let mut b = format!("PM13 {agent}\n").into_bytes();
            let start = b.len();
            let mut seen = BTreeSet::new();
            ensure(rest.len() % 2 == 0, "incomplete credential flags")?;
            for pair in rest.chunks_exact(2) {
                match pair[0] {
                    "--dir" if seen.insert("/") => {
                        let dir = Path::new(pair[1]);
                        tree(dir, dir, &mut b, &mut 0)?;
                    }
                    "--env" => {
                        let (k, val) = pair[1]
                            .split_once('=')
                            .map_or((pair[1], None), |(k, v)| (k, Some(v)));
                        ensure(
                            allowed(agent, k) && seen.insert(k),
                            "invalid credential key",
                        )?;
                        let value = val
                            .map(str::to_owned)
                            .or_else(|| std::env::var(k).ok())
                            .filter(|s| !s.is_empty() && s.len() <= 32768)
                            .ok_or_else(|| io::Error::other("missing or oversized value"))?;
                        add(&mut b, &format!("@{k}"), value.as_bytes())?;
                    }
                    _ => return Err(io::Error::other("invalid credential flags")),
                }
            }
            ensure(b.len() > start, "empty credential")?;
            let mut f = File::options()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&p)?;
            if let Err(e) = f.write_all(&b).and_then(|_| f.sync_all()) {
                let _ = fs::remove_file(p);
                return Err(e);
            }
            println!("{}", describe(&v, id)?);
        }
        _ => return Err(io::Error::other("invalid credential command")),
    }
    File::open(d)?.sync_all()
}
#[test]
fn vendor_keys() {
    assert!(allowed("agy", "GEMINI_API_KEY"));
    assert!(!allowed("codex", "GEMINI_API_KEY"));
    assert!(!allowed("agy", "PATH"));
    assert!(add(&mut vec![], "@a", &vec![0; MAX]).is_err());
}
