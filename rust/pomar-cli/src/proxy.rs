mod diagnostic;
pub(crate) use diagnostic::denied;
use super::*;
use sha2::{Digest, Sha256};
use std::{
    net::{IpAddr, Shutdown, TcpStream, ToSocketAddrs},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread,
};
pub fn host(name: &str) -> bool {
    name.len() <= 253
        && name.contains('.')
        && name.parse::<IpAddr>().is_err()
        && name.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}
fn public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => {
            let [x, y, z, _] = a.octets();
            !(a.is_private()
                || a.is_link_local()
                || a.is_loopback()
                || a.is_documentation()
                || x == 0
                || x >= 224
                || x == 100 && (64..128).contains(&y)
                || x == 198 && (18..20).contains(&y)
                || x == 192 && ((y == 0 && z == 0) || (y == 88 && z == 99)))
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            (0x2000..0x4000).contains(&s[0])
                && s[0] != 0x2002
                && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8))
        }
    }
}
fn respond(w: &mut UnixStream, code: u16, b: &[u8], head: bool) -> Result {
    let reason = match code {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        410 => "Gone",
        _ => "Bad Gateway",
    };
    write!(
        w,
        "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        b.len()
    )?;
    if !head {
        w.write_all(b)?
    }
    Ok(())
}
fn tunnel(mut w: UnixStream, target: &str, allow: &[String], early: &[u8]) -> Result {
    let Some(h) = target
        .strip_suffix(":443")
        .filter(|h| allow.iter().any(|x| x == h))
    else {
        return respond(&mut w, 403, &[], false);
    };
    let mut remote = None;
    for a in (h, 443)
        .to_socket_addrs()?
        .filter(|a| public(a.ip()))
        .take(4)
    {
        if let Ok(s) = TcpStream::connect_timeout(&a, Duration::from_secs(5)) {
            remote = Some(s);
            break;
        }
    }
    let Some(tcp) = remote else {
        return respond(&mut w, 502, &[], false);
    };
    relay(w, tcp, early)
}
fn relay(mut w: UnixStream, mut tcp: TcpStream, early: &[u8]) -> Result {
    let idle = Some(Duration::from_secs(300));
    tcp.set_read_timeout(idle)?;
    tcp.set_write_timeout(idle)?;
    w.set_read_timeout(idle)?;
    w.set_write_timeout(idle)?;
    let mut upstream = tcp.try_clone()?;
    let mut input = w.try_clone()?;
    w.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    upstream.write_all(early)?;
    thread::scope(|s| {
        s.spawn(move || {
            let _ = io::copy(&mut input, &mut upstream);
            let _ = upstream.shutdown(Shutdown::Write);
        });
        let _ = io::copy(&mut tcp, &mut w);
        let _ = w.shutdown(Shutdown::Both);
        let _ = tcp.shutdown(Shutdown::Both);
    });
    Ok(())
}
fn module_path(m: &str) -> bool {
    m.split('/').all(|s| {
        !matches!(s, "" | "." | "..")
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-_~!".contains(&b))
    })
}
fn version(s: &str) -> bool {
    s.len() > 1
        && s.starts_with('v')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+!".contains(&b))
}
fn route(path: &str) -> Option<(String, bool)> {
    let p = path.strip_prefix('/')?;
    if path.len() > 2048 || p.split('/').any(|s| matches!(s, "" | "." | "..")) {
        return None;
    }
    if let Some(rest) = p.strip_prefix("sumdb/sum.golang.org/") {
        let valid = rest == "latest"
            || rest
                .strip_prefix("lookup/")
                .and_then(|v| v.split_once('@'))
                .is_some_and(|(m, v)| module_path(m) && version(v))
            || rest.strip_prefix("tile/").is_some_and(|s| {
                s.split_once('/').is_some_and(|(n, t)| {
                    n.bytes().all(|b| b.is_ascii_digit())
                        && t.strip_prefix("data/").unwrap_or(t).split('/').all(|part| {
                            let k = part.strip_suffix(".p").unwrap_or(part);
                            !k.is_empty()
                                && k.strip_prefix('x')
                                    .unwrap_or(k)
                                    .bytes()
                                    .all(|b| b.is_ascii_digit())
                        })
                })
            });
        return valid.then(|| (format!("https://sum.golang.org/{rest}"), rest != "latest"));
    }
    let (m, f) = p.split_once("/@")?;
    if !module_path(m) {
        return None;
    }
    let cache = match f {
        "latest" | "v/list" => false,
        _ => {
            let (v, ext) = f.strip_prefix("v/")?.rsplit_once('.')?;
            if !version(v) || !matches!(ext, "zip" | "info" | "mod") {
                return None;
            }
            true
        }
    };
    Some((format!("https://proxy.golang.org/{p}"), cache))
}
const MAX: u64 = 64 * 1024 * 1024;
fn fetch(url: &str, file: &mut File, strict: bool) -> Result<u16> {
    // Use the ring backend so the native build does not need an external generator.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .https_only(true)
        .http_status_as_error(false)
        .max_redirects(if strict { 0 } else { 4 })
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let mut r = agent
        .get(url)
        .call()
        .map_err(|_| io::Error::other("module upstream unavailable"))?;
    match r.status().as_u16() {
        200 => {
            let copied = io::copy(&mut r.body_mut().as_reader().take(MAX + 1), file)?;
            ensure(copied <= MAX, "module over limit")?;
            Ok(200)
        }
        code @ (404 | 410) => Ok(code),
        _ => Ok(502),
    }
}
fn send_file(w: &mut UnixStream, mut f: File, head: bool) -> Result {
    use io::Seek;
    let n = f.metadata()?.len();
    ensure(n <= MAX, "cache entry over limit")?;
    write!(
        w,
        "HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n"
    )?;
    if !head {
        f.rewind()?;
        io::copy(&mut f.take(n), w)?;
    }
    Ok(())
}
fn module(w: &mut UnixStream, path: &str, cache: &Path, head: bool, strict: bool) -> Result {
    module_using(w, path, cache, head, |url,file|fetch(url,file,strict))
}
fn module_using(
    w: &mut UnixStream,
    path: &str,
    cache: &Path,
    head: bool,
    fetch: impl FnOnce(&str, &mut File) -> Result<u16>,
) -> Result {
    if path == "/sumdb/sum.golang.org/supported" {
        return respond(w, 200, &[], head);
    }
    let Some((url, immutable)) = route(path) else {
        return respond(w, 404, &[], head);
    };
    let key = cache.join(format!("{:x}", Sha256::digest(url.as_bytes())));
    if immutable && key.is_file() {
        return send_file(
            w,
            File::options()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(key)?,
            head,
        );
    }
    static ID: AtomicUsize = AtomicUsize::new(0);
    let tmp = cache.join(format!(".part-{}", ID.fetch_add(1, Ordering::Relaxed)));
    let mut file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let code = fetch(&url, &mut file).unwrap_or(502);
    if code == 200 && immutable {
        fs::rename(&tmp, key)?;
    } else {
        fs::remove_file(&tmp)?;
    }
    if code == 200 {
        send_file(w, file, head)
    } else {
        respond(w, code, &[], head)
    }
}
const HEADER_LIMIT: usize = 8192;
fn read_header(
    buf: &mut [u8; HEADER_LIMIT],
    mut read: impl FnMut(&mut [u8]) -> Result<usize>,
) -> Result<(&[u8], &[u8])> {
    let mut used: usize = 0;
    loop {
        ensure(used < buf.len(), "proxy header too large")?;
        let scan = used.saturating_sub(3);
        let n = read(&mut buf[used..])?;
        ensure(n != 0, "incomplete proxy header")?;
        used += n;
        if let Some(pos) = buf[scan..used].windows(4).position(|x| x == b"\r\n\r\n") {
            return Ok(buf[..used].split_at(scan + pos + 4));
        }
    }
}
fn serve(mut w: UnixStream, egress: bool, strict: bool, allow: &[String], cache: &Path) -> Result {
    let started = Instant::now();
    let timeout = Duration::from_secs(5);
    w.set_write_timeout(Some(timeout))?;
    let mut buf = [0; HEADER_LIMIT];
    let (header, early) = read_header(&mut buf, |chunk| {
        let left = timeout.saturating_sub(started.elapsed());
        ensure(!left.is_zero(), "proxy header timed out")?;
        w.set_read_timeout(Some(left))?;
        w.read(chunk)
    })?;
    ensure(started.elapsed() < timeout, "proxy header timed out")?;
    let text = std::str::from_utf8(header).map_err(io::Error::other)?;
    let mut lines = text.split("\r\n");
    let req: Vec<_> = lines.next().unwrap_or("").split(' ').collect();
    let [method, target, "HTTP/1.1" | "HTTP/1.0"] = req.as_slice() else {
        return respond(&mut w, 403, &[], false);
    };
    let approved = *method == "CONNECT"
        && target.strip_suffix(":443").is_some_and(|h| allow.iter().any(|x| x == h));
    if egress && !approved {
        if let Some(dir) = cache.parent() {
            let _ = diagnostic::observe(dir, method, target, allow);
        }
    }
    if lines.any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.eq_ignore_ascii_case("transfer-encoding")
                || k.eq_ignore_ascii_case("content-length") && v.trim() != "0"
        })
    }) {
        return respond(&mut w, 403, &[], false);
    }
    match (egress, *method) {
        (true, "CONNECT") => tunnel(w, target, allow, early),
        (false, "GET" | "HEAD") if strict && *target != "/sumdb/sum.golang.org/supported"
            && !allow.iter().any(|h|h=="proxy.golang.org") => respond(&mut w,403,&[],false),
        (false, "GET" | "HEAD") => module(&mut w, target, cache, *method == "HEAD",strict),
        _ => respond(&mut w, 403, &[], false),
    }
}
pub struct Proxies(Vec<PathBuf>);
impl Drop for Proxies {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}
pub fn start(d: &Path, allow: Vec<String>, strict:bool) -> Result<Proxies> {
    let mut guard = Proxies(vec![]);
    for (name, egress) in [("go.sock", false), ("egress.sock", true)] {
        let path = d.join(name);
        let socket = UnixListener::bind(&path)?;
        guard.0.push(path.clone());
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        let cache = d.join("goproxy-cache");
        let hosts = Arc::new(allow.clone());
        thread::Builder::new().spawn(move || {
            let active = Arc::new(AtomicUsize::new(0));
            for stream in socket.incoming().flatten() {
                if active.load(Ordering::Acquire) >= if egress { 64 } else { 4 } {
                    continue;
                }
                let (a, h, c) = (active.clone(), hosts.clone(), cache.clone());
                active.fetch_add(1, Ordering::AcqRel);
                if thread::Builder::new()
                    .spawn(move || {
                        let _ = serve(stream, egress, strict, &h, &c);
                        a.fetch_sub(1, Ordering::AcqRel);
                    })
                    .is_err()
                {
                    active.fetch_sub(1, Ordering::AcqRel);
                }
            }
        })?;
    }
    Ok(guard)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routing() {
        for p in [
            "/a/@v/v1.zip",
            "/example.org/!pkg/@v/list",
            "/sumdb/sum.golang.org/lookup/pkg@v1.2",
            "/sumdb/sum.golang.org/tile/8/1/001",
        ] {
            assert!(route(p).is_some(), "{p}")
        }
        for p in [
            "/a/../x/@v/v1.mod",
            "/a/@v/v2.zip?x",
            "https://x",
            "/x/@v/file",
            "/sumdb/bad/latest",
        ] {
            assert!(route(p).is_none())
        }
        for ip in [
            "::1",
            "127.0.0.1",
            "169.254.169.254",
            "::ffff:10.0.0.1",
            "100.64.0.1",
            "fd00::1",
        ] {
            assert!(!public(ip.parse().unwrap()))
        }
    }
    #[test]
    fn local_only() -> Result {
        for (e, req, code) in [
            (true, "CONNECT other.example:443", "403"),
            (false, "GET /sumdb/sum.golang.org/supported", "200"),
            (false, "GET /example.org/test/@v/v1.0.0.zip", "403"),
        ] {
            let (mut a, b) = UnixStream::pair()?;
            write!(a, "{req} HTTP/1.1\r\nHost: local\r\n\r\n")?;
            serve(b, e, true, &["approved.example".into()], Path::new("/unused"))?;
            let mut s = String::new();
            a.read_to_string(&mut s)?;
            assert!(s.starts_with(&format!("HTTP/1.1 {code} ")));
        }
        Ok(())
    }
}

#[test]
fn immutable_cache_and_head() -> Result {
    let d = std::env::temp_dir().join(format!("pomar-cache-{}", std::process::id()));
    super::owner::mkdir(&d)?;
    let path = "/example.org/pkg/@v/v1.0.0.mod";
    let (url, _) = route(path).unwrap();
    let key = d.join(format!("{:x}", Sha256::digest(url.as_bytes())));
    fs::write(&key, b"module fixture")?;
    for head in [false, true] {
        let (mut a, mut b) = UnixStream::pair()?;
        module(&mut a, path, &d, head,false)?;
        drop(a);
        let mut data = String::new();
        b.read_to_string(&mut data)?;
        assert!(data.contains("Content-Length: 14"));
        assert_eq!(data.ends_with("module fixture"), !head);
    }
    fs::remove_dir_all(d)
}

#[test]
fn miss_publish_rewind_and_uncached_body() -> Result {
    let d = std::env::temp_dir().join(format!("pomar-miss-{}", std::process::id()));
    super::owner::mkdir(&d)?;
    for (path, immutable) in [
        ("/example.org/pkg/@v/v1.0.0.zip", true),
        ("/example.org/pkg/@v/list", false),
    ] {
        let (url, _) = route(path).unwrap();
        let key = d.join(format!("{:x}", Sha256::digest(url.as_bytes())));
        assert!(!key.exists());
        let body = b"binary\x00\xff";
        let (mut w, mut reader) = UnixStream::pair()?;
        module_using(&mut w, path, &d, false, |u, f| {
            assert_eq!(u, url);
            f.write_all(body)?;
            Ok(200)
        })?;
        drop(w);
        let mut data = vec![];
        reader.read_to_end(&mut data)?;
        assert_eq!(
            data,
            [
                b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\n".as_slice(),
                body
            ]
            .concat()
        );
        if immutable {
            assert_eq!(fs::read(&key)?, body);
            fs::remove_file(key)?;
        }
        assert_eq!(d.read_dir()?.count(), 0);
    }
    fs::remove_dir(d)
}
#[test]
fn split_and_bounded_headers() -> Result {
    let mut buf = [0; HEADER_LIMIT];
    for width in 1..=9 {
        let mut raw = b"GET / HTTP/1.0\r\n\r\nextra".as_slice();
        let (h, tail) = read_header(&mut buf, |b| raw.read(&mut b[..width]))?;
        assert_eq!(h, b"GET / HTTP/1.0\r\n\r\n");
        assert_eq!([tail, raw].concat(), b"extra");
    }
    let mut bytes = [b'x'; HEADER_LIMIT];
    assert!(read_header(&mut buf, |b| bytes.as_slice().read(b)).is_err());
    bytes[HEADER_LIMIT - 4..].copy_from_slice(b"\r\n\r\n");
    assert_eq!(
        read_header(&mut buf, |b| bytes.as_slice().read(b))?.0.len(),
        HEADER_LIMIT
    );
    assert!(read_header(&mut buf, |_| Ok(0)).is_err());
    Ok(())
}
#[test]
fn single_read_preserves_early_binary_and_order() -> Result {
    use std::net::TcpListener;
    let mut buf = [0; HEADER_LIMIT];
    let head = format!(
        "CONNECT example.org:443 HTTP/1.1\r\nX: {}\r\n\r\n",
        "x".repeat(500)
    );
    let hello = b"\x16\x03\x01\0\xff";
    let data = [head.as_bytes(), hello].concat();
    let mut calls = 0;
    let (h, early) = read_header(&mut buf, |b| {
        calls += 1;
        data.as_slice().read(b)
    })?;
    assert_eq!(calls, 1);
    assert_eq!(h, head.as_bytes());
    assert_eq!(early, hello);
    let server = TcpListener::bind("127.0.0.1:0")?;
    let remote = TcpStream::connect(server.local_addr()?)?;
    let (mut peer, _) = server.accept()?;
    peer.set_read_timeout(Some(Duration::from_secs(3)))?;
    let (mut client, w) = UnixStream::pair()?;
    client.write_all(b"later")?;
    client.shutdown(Shutdown::Write)?;
    let worker = thread::spawn(move || {
        let mut bytes = vec![];
        peer.read_to_end(&mut bytes).unwrap();
        bytes
    });
    relay(w, remote, early)?;
    assert_eq!(
        worker.join().unwrap(),
        [hello.as_slice(), b"later"].concat()
    );
    Ok(())
}
