//! Runs the calls and timeouts of contracts/v1/session/calls.json.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use pomar_session::{call_timeout, CallError, Client};
use serde_json::{Map, Value};

const CONTRACT: &str = include_str!("../../../contracts/v1/session/calls.json");

#[derive(Default)]
struct Seen {
    requests: usize,
    method: String,
    path: String,
    content_type: String,
    body: String,
}

fn status_text(status: u64) -> &'static str {
    match status {
        200 => "OK",
        302 => "Found",
        404 => "Not Found",
        409 => "Conflict",
        500 => "Internal Server Error",
        other => panic!("no status text for {other}"),
    }
}

/// Reads one request's head and body.
fn read_request(conn: &mut UnixStream) -> Option<(String, Vec<u8>)> {
    let mut pending = Vec::new();
    let end = loop {
        if let Some(found) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break found;
        }
        let mut chunk = [0; 1024];
        match conn.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(count) => pending.extend_from_slice(&chunk[..count]),
        }
    };
    let head = String::from_utf8_lossy(&pending[..end]).into_owned();
    let length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map_or(0, |(_, value)| value.trim().parse().unwrap_or(0));
    let mut body = pending[end + 4..].to_vec();
    while body.len() < length {
        let mut chunk = [0; 1024];
        match conn.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(count) => body.extend_from_slice(&chunk[..count]),
        }
    }
    Some((head, body))
}

fn serve(mut conn: UnixStream, service: &Value, seen: &Mutex<Seen>) {
    let Some((head, body)) = read_request(&mut conn) else {
        return;
    };
    {
        let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.requests += 1;
        let line = head.lines().next().unwrap_or_default();
        let mut words = line.split(' ');
        seen.method = words.next().unwrap_or_default().to_owned();
        seen.path = words.next().unwrap_or_default().to_owned();
        seen.content_type = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.trim().to_owned())
            .unwrap_or_default();
        seen.body = String::from_utf8_lossy(&body).into_owned();
    }
    if service["drop"].as_bool() == Some(true) {
        return;
    }
    if service["short_body"].as_bool() == Some(true) {
        let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabcde");
        return;
    }
    let status = service["status"].as_u64().expect("a status");
    let body = service["body"].as_str().expect("a body");
    let mut extra = String::new();
    if let Some(headers) = service.get("headers").and_then(Value::as_object) {
        for (name, value) in headers {
            extra += &format!("{name}: {}\r\n", value.as_str().expect("a header"));
        }
    }
    let reply = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        status_text(status),
        body.len()
    );
    let _ = conn.write_all(reply.as_bytes());
}

fn start(index: usize, case: &Value) -> (PathBuf, Arc<Mutex<Seen>>) {
    let parent = std::env::temp_dir()
        .canonicalize()
        .expect("a temporary directory");
    let root = parent.join(format!("pc{}-{index}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a directory");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("a mode");
    let seen = Arc::new(Mutex::new(Seen::default()));
    let socket = case["socket"].as_str().expect("a socket state");
    if socket == "missing" {
        return (root, seen);
    }
    let path = root.join("sessions.sock");
    let listener = UnixListener::bind(&path).expect("a socket");
    let mode = if socket == "open_mode" { 0o666 } else { 0o600 };
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("a mode");
    if socket == "not_listening" {
        return (root, seen); // dropped: the file stays and nobody listens
    }
    let service = Arc::new(case["service"].clone());
    let observed = Arc::clone(&seen);
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (service, seen) = (Arc::clone(&service), Arc::clone(&observed));
            thread::spawn(move || serve(conn, &service, &seen));
        }
    });
    (root, seen)
}

fn as_map(bytes: &[u8]) -> Option<Map<String, Value>> {
    serde_json::from_slice(bytes).ok()
}

#[test]
fn calls() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let cases = contract["calls"].as_array().expect("calls");
    assert!(!cases.is_empty());
    for (index, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().expect("a name");
        let (root, seen) = start(index, case);
        let body = case["body"].as_str().map(str::as_bytes);
        let outcome = Client::new(root.clone()).call(
            case["method"].as_str().expect("a method"),
            case["path"].as_str().expect("a path"),
            body,
            Duration::from_secs(10),
        );
        let wants_out = case["out"].as_bool().expect("a flag");
        let want = &case["want"];
        // what the caller gets, as the contract's result
        let (result, out) = match &outcome {
            Ok(reply) if wants_out && as_map(&reply.body).is_none() => ("decode_error", None),
            Ok(reply) => ("ok", as_map(&reply.body)),
            Err(error) => (
                error.result(),
                match error {
                    CallError::Refused(refusal) if wants_out => as_map(&refusal.body),
                    _ => None,
                },
            ),
        };
        assert_eq!(result, want["result"].as_str().expect("a result"), "{name}");
        if let CallError::Refused(refusal) = outcome
            .as_ref()
            .err()
            .unwrap_or(&CallError::NoReply(String::new()))
        {
            assert_eq!(
                u64::from(refusal.status),
                want["status"].as_u64().expect("a status"),
                "{name}"
            );
            assert_eq!(
                refusal.kind,
                want["kind"].as_str().expect("a kind"),
                "{name}"
            );
            assert_eq!(
                refusal.message,
                want["message"].as_str().expect("a message"),
                "{name}"
            );
        }
        if let Some(expected) = want.get("out") {
            let expected = expected.as_object().expect("an object").clone();
            assert_eq!(out, Some(expected), "{name}: out");
        }
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(requests) = want.get("requests") {
            assert_eq!(
                seen.requests as u64,
                requests.as_u64().expect("a count"),
                "{name}"
            );
        }
        if let Some(request) = case.get("request") {
            assert_eq!(
                seen.method,
                request["method"].as_str().expect("a method"),
                "{name}"
            );
            assert_eq!(
                seen.path,
                request["path"].as_str().expect("a path"),
                "{name}"
            );
            assert_eq!(
                seen.content_type,
                request["content_type"].as_str().expect("a type"),
                "{name}"
            );
            assert_eq!(
                seen.body,
                request["body"].as_str().expect("a body"),
                "{name}"
            );
        }
        drop(seen);
        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn timeouts() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let cases = contract["timeouts"].as_array().expect("timeouts");
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().expect("a name");
        let waits = match &case["body"] {
            Value::String(kind) if matches!(kind.as_str(), "none" | "stop" | "send") => None,
            Value::Object(send) => {
                let send = &send["send"];
                Some((
                    send["ready_wait_ms"].as_u64().expect("a wait"),
                    send["accept_wait_ms"].as_u64().expect("a wait"),
                ))
            }
            other => panic!("{name}: no body {other}"),
        };
        assert_eq!(
            call_timeout(waits),
            Duration::from_millis(case["want_ms"].as_u64().expect("a bound")),
            "{name}"
        );
    }
}

/// A service that reads one request and sends `reply` whole.
fn raw(index: usize, reply: &'static [u8]) -> PathBuf {
    let parent = std::env::temp_dir()
        .canonicalize()
        .expect("a temporary directory");
    let root = parent.join(format!("pr{}-{index}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a directory");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("a mode");
    let path = root.join("sessions.sock");
    let listener = UnixListener::bind(&path).expect("a socket");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("a mode");
    thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            thread::spawn(move || {
                if read_request(&mut conn).is_some() {
                    let _ = conn.write_all(reply);
                    thread::sleep(Duration::from_secs(5));
                }
            });
        }
    });
    root
}

#[test]
fn an_interim_reply_is_not_the_answer() {
    let root = raw(
        1000,
        b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
    );
    let error = Client::new(root.clone())
        .call(
            "POST",
            "/v1/sessions/x/stop",
            Some(b"{}"),
            Duration::from_secs(3),
        )
        .expect_err("a refusal");
    match error {
        CallError::Refused(refusal) => assert_eq!(refusal.status, 404),
        other => panic!("{other:?}"),
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_reply_to_head_is_bodyless() {
    let root = raw(1001, b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n");
    let reply = Client::new(root.clone())
        .call("HEAD", "/v1/sessions/x", None, Duration::from_secs(3))
        .expect("a reply");
    assert_eq!((reply.status, reply.body), (200, Vec::new()));
    let _ = fs::remove_dir_all(&root);
}
