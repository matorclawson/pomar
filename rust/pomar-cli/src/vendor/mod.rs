//! Explicit host acquisition. All VM execution remains offline and digest pinned.
use super::*;
use ring::digest::{Context, SHA256, SHA512};
use std::{os::unix::fs::PermissionsExt, path::PathBuf};
mod archive;
mod source;
const PLATFORM: &str = "linux-arm64";
const MAX: u64 = 512 << 20;
const SCHEMA: &str = "pomar.harness/v1";
fn bad() -> io::Error {
    io::Error::other("invalid harness release or lock")
}
pub(super) fn valid_version(v: &str) -> bool {
    v.len() <= 32
        && v.split('.').count() == 3
        && v.split('.')
            .all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
}
fn hex_digest(v: &str, n: usize) -> bool {
    v.len() == n
        && v.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn hex(data: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(data.len() * 2);
    for b in data {
        write!(s, "{b:02x}").unwrap();
    }
    s
}
fn new_file(path: &Path) -> Result<File> {
    File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
}
fn digest(path: &Path, sha512: bool) -> Result<String> {
    let mut f = owner::input(path)?;
    ensure(
        (1..=MAX).contains(&f.metadata()?.len()),
        "invalid payload length",
    )?;
    let mut hash = Context::new(if sha512 { &SHA512 } else { &SHA256 });
    let mut buf = [0; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hex(hash.finish().as_ref()))
}
fn artifact(agent: &str) -> &'static str {
    match agent {
        "agy" => "agy_cli_linux_arm64.tar.gz",
        "codex" => "codex-linux-arm64.tar.gz",
        _ => "claude-linux-arm64.tar.gz",
    }
}
fn integrity(release: &Value, raw: &Path, actual: &str) -> Result {
    if let Some(size) = release.get("size") {
        ensure(size == raw.metadata()?.len(), "vendor size mismatch")?;
    }
    if let Some(hash) = release.get("sha512") {
        ensure(hash == &digest(raw, true)?, "vendor SHA-512 mismatch")
    } else {
        ensure(release["sha256"] == actual, "vendor SHA-256 mismatch")
    }
}
pub(super) fn verify(lock: &Path) -> Result<Value> {
    let parent = lock.parent().ok_or_else(bad)?;
    owner::private(parent)?;
    let doc = read(lock)?;
    let release = &doc["release"];
    let agent = field(release, "agent")?;
    ensure(
        doc["schema"] == SCHEMA
            && harness(agent)
            && valid_version(field(release, "version")?)
            && release["platform"] == PLATFORM
            && doc["archive"] == artifact(agent)
            && hex_digest(field(&doc, "source_sha256")?, 64),
        "invalid harness lock",
    )?;
    let path = parent.join(artifact(agent));
    let sum = digest(&path, false)?;
    ensure(
        doc["archive_sha256"] == sum && doc["binary_sha256"] == archive::check(&path, agent)?,
        "harness archive or executable digest mismatch",
    )?;
    if agent == "agy" {
        ensure(doc["source_sha256"] == sum, "source mismatch")?;
        integrity(release, &path, &sum)?;
    } else {
        ensure(doc["source_sha256"] == release["sha256"], "source mismatch")?;
    }
    Ok(doc)
}
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fetch(agent: &str, version: &str, dir: &Path, pin: Option<&str>) -> Result<Value> {
    if let Some(pin) = pin {
        ensure(hex_digest(pin, 64), "invalid source SHA-256")?
    }
    owner::private(dir)?;
    let release = source::resolve(agent, version)?;
    let version = field(&release, "version")?;
    let dest = dir.join(format!("{agent}-{version}-{PLATFORM}"));
    let lock = dest.join("harness.lock.json");
    let staged = dir.join(persistent::random("fetch")?);
    owner::mkdir(&staged)?;
    let _cleanup = Stage(staged.clone());
    // Cache entries are immutable. Serialize publication only, never HTTP.
    let cached = || -> Result<Value> {
        let doc = verify(&lock)?;
        ensure(
            doc["release"] == release && pin.is_none_or(|h| doc["source_sha256"] == h),
            "release changed, use a separate store and review",
        )?;
        Ok(json!({"lock":lock,"cached":true,"receipt":doc}))
    };
    if dest.try_exists()? {
        return cached();
    }
    if let (Some(pin), Some(hash)) = (pin, release["sha256"].as_str()) {
        ensure(pin == hash, "source pin mismatch")?
    }
    let raw = staged.join("source");
    let mut f = new_file(&raw)?;
    source::download(field(&release, "url")?, MAX, &mut f)?;
    f.sync_all()?;
    drop(f);
    let actual = digest(&raw, false)?;
    ensure(pin.is_none_or(|s| s == actual), "source pin mismatch")?;
    integrity(&release, &raw, &actual)?;
    let path = staged.join(artifact(agent));
    let binary = archive::stage(agent, &raw, &path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400))?;
    File::open(&path)?.sync_all()?;
    let doc = json!({"schema":SCHEMA,"release":release,"source_sha256":actual,"binary_sha256":binary,"archive":artifact(agent),"archive_sha256":digest(&path,false)?});
    let file = staged.join("harness.lock.json");
    save(&file, &doc)?;
    fs::set_permissions(file, fs::Permissions::from_mode(0o400))?;
    File::open(&staged)?.sync_all()?;
    let guard = File::open(dir)?;
    guard.lock()?;
    if dest.try_exists()? {
        return cached();
    }
    fs::rename(&staged, dest)?;
    guard.sync_all()?;
    Ok(json!({"lock":lock,"cached":false,"receipt":doc}))
}
fn bind(mut template: Value, doc: &Value, path: &Path) -> Result<Value> {
    let release = &doc["release"];
    let agent = field(release, "agent")?;
    let map = template.as_object_mut().ok_or_else(bad)?;
    let seal = map.remove("baseSealSHA256");
    if template["agent"] != agent {
        template["allowedHosts"] = json!([]);
    }
    template["agent"] = json!(agent);
    template["codexArchive"] = json!(path);
    template["codexArchiveSHA256"] = doc["archive_sha256"].clone();
    if agent == "codex" {
        template.as_object_mut().unwrap().remove("agentVersion");
    } else {
        template["agentVersion"] = release["version"].clone();
    }
    owner::validate_profile(&template)?;
    ensure(
        template["allowedHosts"]
            .as_array()
            .is_some_and(|names| names.iter().all(|s| s.as_str().is_some_and(proxy::host))),
        "invalid allowed hosts",
    )?;
    if let Some(v) = seal {
        template["baseSealSHA256"] = v;
    }
    Ok(template)
}
fn profile(lock: &Path, template: &Path, out: &Path) -> Result<Value> {
    let doc = verify(lock)?;
    let archive = lock.parent().unwrap().join(field(&doc, "archive")?);
    let config = bind(read(template)?, &doc, &archive)?;
    let parent = out.parent().ok_or_else(bad)?;
    owner::private(parent)?;
    let tmp = parent.join(persistent::random("profile")?);
    save(&tmp, &config)?;
    let result = fs::hard_link(&tmp, out);
    fs::remove_file(tmp)?;
    result?;
    File::open(parent)?.sync_all()?;
    Ok(
        json!({"profile":out,"agent":config["agent"],"version":doc["release"]["version"],"archive_sha256":config["codexArchiveSHA256"],"allowed_host_count":config["allowedHosts"].as_array().unwrap().len()}),
    )
}
fn sync(dir: &Path) -> Result<Value> {
    owner::private(dir)?;
    let mut set = json!({});
    std::thread::scope(|scope| -> Result {
        let jobs = ["agy", "claude", "codex"].map(|agent| {
            (
                agent,
                scope.spawn(move || fetch(agent, "latest", dir, None)),
            )
        });
        for (agent, job) in jobs {
            set[agent] = job
                .join()
                .map_err(|_| bad())?
                .map_err(|e| io::Error::other(format!("{agent}: {e}")))?;
        }
        Ok(())
    })?;
    Ok(set)
}
pub(super) fn command(args: &[&str]) -> Result {
    let result = match args {
        ["sync", "--store", dir] => sync(Path::new(dir))?,
        ["resolve", agent] => source::resolve(agent, "latest")?,
        ["resolve", agent, "--version", version] => source::resolve(agent, version)?,
        ["fetch", agent, "--store", dir] => fetch(agent, "latest", Path::new(dir), None)?,
        ["fetch", agent, "--version", version, "--store", dir, options @ ..] => {
            let pin = match options {
                [] => None,
                ["--source-sha256", s] => Some(*s),
                _ => return Err(bad()),
            };
            fetch(agent, version, Path::new(dir), pin)?
        }
        ["verify", "--lock", path] => verify(Path::new(path))?,
        ["profile", "--lock", path, "--template", base, "--out", out] => {
            profile(Path::new(path), Path::new(base), Path::new(out))?
        }
        _ => {
            return Err(io::Error::other(
                "invalid harness arguments, see pomar help",
            ))
        }
    };
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_and_pin_fences() {
        for bad in [
            "latest",
            "1.2",
            "1.2.3-alpha.1",
            "../../1.2.3",
            "1..2",
            "α.1.2",
        ] {
            assert!(!valid_version(bad));
        }
        assert!(valid_version("1.6.0"));
        assert!(!hex_digest(&"x".repeat(64), 64));
    }
    #[test]
    fn profile_keeps_target_policy_only() -> Result {
        let template = json!({"agent":"agy","agentVersion":"1.5.32","base":"base","store":"store","baseSHA256":"hash","kernel":"kernel","sourceBundle":"bundle","sourceSHA":"commit","imageRef":"i","imageDigest":"d","initRef":"r","initDigest":"d","memoryBytes":1073741824,"cpus":1,"allowedHosts":["test.example.org"],"baseSealSHA256":"seal"});
        for agent in ["agy", "claude", "codex"] {
            let doc =
                json!({"release":{"agent":agent,"version":"1.6.0"},"archive_sha256":"approved"});
            let p = bind(template.clone(), &doc, Path::new("/private/tool.tar.gz"))?;
            assert_eq!(p["codexArchiveSHA256"], "approved");
            assert_eq!(p["baseSealSHA256"], "seal");
            assert_eq!(
                p["allowedHosts"].as_array().unwrap().len(),
                usize::from(agent == "agy")
            );
            assert_eq!(p.get("agentVersion").is_none(), agent == "codex");
        }
        Ok(())
    }
    #[test]
    fn failed_digest_does_not_stage() {
        let release = json!({"sha256":"a".repeat(64)});
        assert!(integrity(&release, Path::new("/unused"), &"b".repeat(64)).is_err());
    }
}
