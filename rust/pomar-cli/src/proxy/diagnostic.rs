//! Diagnostics never authorize traffic. Retain only validated request authorities.
use super::*;
const FILE: &str = "denied-hosts.json";
fn authority(s: &str, default: Option<u16>) -> Option<String> {
    let (name, port) = match s.split_once(':') {
        Some((n, p)) if p.bytes().all(|c| c.is_ascii_digit()) && p.len() <= 5 => {
            (n, p.parse::<u16>().ok()?)
        }
        Some(_) => return None,
        None => (s, default?),
    };
    let h = name.to_ascii_lowercase();
    if port == 0
        || !host(&h)
        || !h
            .rsplit('.')
            .next()?
            .bytes()
            .all(|c| c.is_ascii_alphabetic())
    {
        return None;
    }
    Some(format!("{h}:{port}"))
}
pub(crate) fn denied(dir: &Path) -> Vec<String> {
    let mut result = vec![];
    if let Ok(Value::Array(items)) = read(&dir.join(FILE)) {
        for v in items.into_iter().take(16) {
            if let Value::String(s) = v {
                if authority(&s, None).as_ref() == Some(&s) && !result.contains(&s) {
                    result.push(s)
                }
            }
        }
    }
    result
}
pub(super) fn observe(dir: &Path, method: &str, target: &str, allow: &[String]) -> Result {
    let parsed = if method == "CONNECT" {
        authority(target, None)
    } else {
        target.split_once("://").and_then(|(scheme, rest)| {
            let port = match scheme {
                "http" => 80,
                "https" => 443,
                _ => return None,
            };
            authority(rest.split(['/', '?', '#']).next()?, Some(port))
        })
    };
    let Some(s) = parsed else { return Ok(()) };
    if allow.iter().any(|x| x == s.split(':').next().unwrap()) {
        return Ok(());
    }
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK
        .lock()
        .map_err(|_| io::Error::other("diagnostic lock"))?;
    owner::private(dir)?;
    let mut hosts = denied(dir);
    if hosts.len() == 16 || hosts.contains(&s) {
        return Ok(());
    }
    hosts.push(s);
    let tmp = dir.join(persistent::random("denial")?);
    save(&tmp, &json!(hosts))?;
    fs::rename(tmp, dir.join(FILE))
}
#[test]
fn private_denials() -> Result {
    let d = std::env::temp_dir()
        .canonicalize()?
        .join(persistent::random("denials")?);
    owner::mkdir(&d)?;
    for target in [
        "127.0.0.1:443",
        "[::1]:443",
        "user@private.test:443",
        "0x7f.1:443",
        "a.test:0",
        "host.test:443/path",
    ] {
        observe(&d, "CONNECT", target, &[])?
    }
    assert!(denied(&d).is_empty());
    for req in [
        "CONNECT CAT.TEST:443",
        "GET https://cat.test/private?q=foo",
        "GET http://dog.test/hidden",
    ] {
        let (mut a, b) = UnixStream::pair()?;
        write!(a, "{req} HTTP/1.1\r\nX-Private: secret\r\n\r\n")?;
        serve(b, true, true, &[], &d.join("goproxy-cache"))?;
        let mut r = String::new();
        a.read_to_string(&mut r)?;
        assert!(r.starts_with("HTTP/1.1 403"));
    }
    assert_eq!(read(&d.join(FILE))?, json!(["cat.test:443", "dog.test:80"]));
    for i in 0..20 {
        observe(&d, "CONNECT", &format!("h{i}.test:443"), &[])?
    }
    assert_eq!(denied(&d).len(), 16);
    assert_eq!(d.join(FILE).metadata()?.mode() & 0o777, 0o600);
    fs::remove_dir_all(d)
}
