//! Runs contracts/v1/session/logs.json: a log chunk read raw from a scripted
//! service.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::thread;

use pomar_session::{CallError, Client};
use serde_json::Value;

const CONTRACT: &str = include_str!("../../../contracts/v1/session/logs.json");

/// The reason phrases the contract's statuses carry, as Go's
/// `http.StatusText` gives them.
fn reason(status: u64) -> &'static str {
    match status {
        200 => "OK",
        404 => "Not Found",
        409 => "Conflict",
        500 => "Internal Server Error",
        other => panic!("no reason phrase for {other}"),
    }
}

/// A service that answers one request with `reply`, then closes.
fn once(tag: &str, reply: Vec<u8>) -> PathBuf {
    let parent = std::env::temp_dir()
        .canonicalize()
        .expect("a temporary directory");
    let root = parent.join(format!("pl{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a directory");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("a mode");
    let path = root.join("sessions.sock");
    let listener = UnixListener::bind(&path).expect("a socket");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("a mode");
    thread::spawn(move || {
        let (mut conn, _) = listener.accept().expect("a connection");
        let mut pending = Vec::new();
        while !pending.windows(4).any(|w| w == b"\r\n\r\n") {
            let mut chunk = [0; 1024];
            let count = conn.read(&mut chunk).expect("a read");
            assert!(count > 0, "the request ended early");
            pending.extend_from_slice(&chunk[..count]);
        }
        // the client may stop reading at its bound
        let _ = conn.write_all(&reply);
    });
    root
}

#[test]
fn logs() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let cases = contract["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for (at, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().expect("a name");
        let service = &case["service"];
        let status = service["status"].as_u64().expect("a status");
        let body: Vec<u8> = match service.get("body_repeat") {
            Some(repeat) => {
                let byte = repeat["byte"].as_str().expect("a byte");
                byte.repeat(repeat["count"].as_u64().expect("a count") as usize)
                    .into_bytes()
            }
            None => service["body"]
                .as_str()
                .unwrap_or_default()
                .as_bytes()
                .to_vec(),
        };
        let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
        if let Some(headers) = service.get("headers") {
            for (key, value) in headers.as_object().expect("headers") {
                head.push_str(&format!("{key}: {}\r\n", value.as_str().expect("a value")));
            }
        }
        head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        let mut reply = head.into_bytes();
        reply.extend_from_slice(&body);
        let root = once(&at.to_string(), reply);
        let got = Client::new(root).raw_get("/v1/sessions/w/logs");
        let want = &case["want"];
        match want["result"].as_str().expect("a result") {
            "ok" => {
                let chunk = got.unwrap_or_else(|error| panic!("{name}: refused: {error}"));
                if let Some(data) = want.get("data") {
                    assert_eq!(
                        chunk.data,
                        data.as_str().expect("data").as_bytes(),
                        "{name}: data"
                    );
                }
                if let Some(len) = want.get("data_len") {
                    assert_eq!(
                        chunk.data.len() as u64,
                        len.as_u64().unwrap(),
                        "{name}: length"
                    );
                }
                assert_eq!(chunk.size, want["size"].as_i64().unwrap(), "{name}: size");
                assert_eq!(chunk.from, want["from"].as_i64().unwrap(), "{name}: from");
                assert_eq!(
                    chunk.truncated,
                    want["truncated"].as_bool().unwrap(),
                    "{name}: truncated"
                );
            }
            "refused" => match got {
                Err(CallError::Refused(refusal)) => {
                    assert_eq!(
                        u64::from(refusal.status),
                        want["status"].as_u64().unwrap(),
                        "{name}: status"
                    );
                    assert_eq!(refusal.kind, want["kind"].as_str().unwrap(), "{name}: kind");
                    assert_eq!(
                        refusal.message,
                        want["message"].as_str().unwrap(),
                        "{name}: message"
                    );
                }
                other => panic!("{name}: want a refusal, got {other:?}"),
            },
            other => panic!("{name}: unknown result {other}"),
        }
    }
}

/// A chunk whose size header is `value`, read.
fn size_of(tag: &str, value: &str) -> i64 {
    let reply =
        format!("HTTP/1.1 200 OK\r\nX-Pomar-Log-Size: {value}\r\nContent-Length: 1\r\n\r\nq");
    let root = once(tag, reply.into_bytes());
    Client::new(root)
        .raw_get("/v1/sessions/w/logs")
        .expect("a chunk")
        .size
}

/// Two probes CX ran against Go 1.27.0 (mail 72164), beyond the contract's cases.
#[test]
fn logs_probed_against_go() {
    // the range error comes before the bad byte
    assert_eq!(size_of("p1", "184467440737095516160x"), i64::MAX);
    // only spaces and tabs are trimmed from a header's value
    assert_eq!(size_of("p2", "\u{a0}5\u{a0}"), 0);
    assert_eq!(size_of("p3", " \t5\t "), 5);
}
