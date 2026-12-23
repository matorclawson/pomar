//! Host adapter metadata only. Never extend the guest proxy's destination list.
use super::*;
use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, Ipv6Addr},
};

fn invalid() -> io::Error {
    io::Error::other("invalid CDP policy")
}
fn host(raw: &str) -> Result<String> {
    if let Some(s) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let ip = s.parse::<Ipv6Addr>().map_err(|_| invalid())?;
        ensure(
            !ip.is_unspecified()
                && !ip.is_multicast()
                && !ip.is_unicast_link_local()
                && ip.to_ipv4().is_none()
                || ip.is_loopback(),
            "invalid CDP IPv6",
        )?;
        return Ok(format!("[{ip}]"));
    }
    if let Ok(ip) = raw.parse::<Ipv4Addr>() {
        ensure(
            ip.octets()[0] != 0 && !ip.is_link_local() && ip.octets()[0] < 224,
            "invalid CDP IPv4",
        )?;
        return Ok(ip.to_string());
    }
    let s = raw.to_ascii_lowercase();
    let last = s.rsplit('.').next().unwrap_or("");
    ensure(
        (proxy::host(&s) || s == "localhost")
            && !last.bytes().all(|c| c.is_ascii_digit())
            && !last.starts_with("0x"),
        "invalid CDP hostname",
    )?;
    Ok(s)
}

fn authority(s: &str) -> Result<(&str, u16)> {
    let (h, p) = s.rsplit_once(':').ok_or_else(invalid)?;
    ensure(
        !h.is_empty() && p.len() <= 5 && p.bytes().all(|c| c.is_ascii_digit()),
        "CDP port required",
    )?;
    Ok((
        h,
        p.parse::<u16>()
            .ok()
            .filter(|x| *x > 0)
            .ok_or_else(invalid)?,
    ))
}

pub(super) fn check(v: &Value) -> Result<Value> {
    ensure(
        v.as_object().is_some_and(|m| m.len() == 2),
        "expected CDP endpoint and allowed_hosts",
    )?;
    let url = field(v, "endpoint")?;
    ensure(
        url.len() <= 4096 && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\'),
        "invalid CDP URL",
    )?;
    let (scheme, rest) = url.split_once("://").ok_or_else(invalid)?;
    ensure(
        matches!(scheme, "http" | "https" | "ws" | "wss"),
        "invalid CDP scheme",
    )?;
    let a = rest.split(['/', '?', '#']).next().ok_or_else(invalid)?;
    ensure(
        !a.contains(['@', '%']),
        "CDP userinfo or escaped authority refused",
    )?;
    let (raw, port) = authority(a)?;
    let h = host(raw)?;
    let mut allow = BTreeSet::new();
    for x in v["allowed_hosts"].as_array().ok_or_else(invalid)? {
        allow.insert(host(x.as_str().ok_or_else(invalid)?)?);
    }
    ensure(allow.contains(&h), "CDP destination denied")?;
    let endpoint = format!("{scheme}://{h}:{port}{}", &rest[a.len()..]);
    Ok(json!({"endpoint":endpoint,"allowed_hosts":allow}))
}

#[test]
fn endpoint_guard() {
    let ok = |url: &str, h: &str| check(&json!({"endpoint":url,"allowed_hosts":[h]})).is_ok();
    for (url, h) in [
        ("ws://[::1]:9222", "[::1]"),
        ("https://ExAmple.org:65535/p@q", "example.org"),
        ("wss://example.org:1?x=@evil", "EXAMPLE.ORG"),
        ("http://127.0.0.1:9222#@other", "127.0.0.1"),
    ] {
        assert!(ok(url, h))
    }
    for prefix in [
        "1.1.1.1)",
        "1.1.1.1]",
        "1.1.1.1<",
        "1.1.1.1>",
        "1.1.1.1)@1.1.1.1]",
        "user:pass",
    ] {
        for scheme in ["http://", "//"] {
            assert!(!ok(
                &format!("{scheme}{prefix}@169.254.169.254/latest/"),
                "1.1.1.1"
            ))
        }
        assert!(!ok(&format!("http://{prefix}@127.0.0.1:9222"), "127.0.0.1"))
    }
    let attack = "127.0.0.1@evil.example:9222";
    let (actual, _) = authority(attack.rsplit_once('@').unwrap().1).unwrap();
    assert_eq!(actual, "evil.example");
    assert!(!ok("http://evil.example:9222", "127.0.0.1"));
    assert!(!ok(&format!("http://{attack}"), actual));
    for url in [
        "http://example.org",
        "http://example.org:0",
        "http://example.org:+1",
        "ws://example.org:65536",
        "http://example.org:1\\@evil",
        "http://example.org:1\n",
        "http://example.org%40evil:80",
        "http://example.org:1:2",
        "file://example.org:8",
        "//example.org:80",
    ] {
        assert!(!ok(url, "example.org"))
    }
    for h in [
        "*",
        "0.0.0.0",
        "[::]",
        "[::ffff:127.0.0.1]",
        "127.1",
        "0177.0.0.1",
        "0x7f.0.0.1",
        "169.254.169.254",
        "[fe80::1]",
    ] {
        assert!(!ok(&format!("ws://{h}:80"), h))
    }
}
