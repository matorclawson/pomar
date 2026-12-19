//! The typed calls: each makes the request the reference makes and reads its
//! reply as the contract for that reply says.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;

use pomar_frame::{CreateRequest, SendRequest, StopRequest};
use pomar_session::{CallError, Client};

/// What a one-request service saw.
struct Seen {
    method: String,
    path: String,
    content_type: String,
    body: String,
}

fn read_request(conn: &mut UnixStream) -> Seen {
    let mut pending = Vec::new();
    let end = loop {
        if let Some(found) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break found;
        }
        let mut chunk = [0; 1024];
        let count = conn.read(&mut chunk).expect("a read");
        assert!(count > 0, "the request ended early");
        pending.extend_from_slice(&chunk[..count]);
    };
    let head = String::from_utf8_lossy(&pending[..end]).into_owned();
    let header = |wanted: &str| {
        head.lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
            .map(|(_, value)| value.trim().to_owned())
            .unwrap_or_default()
    };
    let length: usize = header("content-length").parse().unwrap_or(0);
    let mut body = pending[end + 4..].to_vec();
    while body.len() < length {
        let mut chunk = [0; 1024];
        let count = conn.read(&mut chunk).expect("a read");
        assert!(count > 0, "the body ended early");
        body.extend_from_slice(&chunk[..count]);
    }
    let line = head.lines().next().unwrap_or_default();
    let mut words = line.split(' ');
    Seen {
        method: words.next().unwrap_or_default().to_owned(),
        path: words.next().unwrap_or_default().to_owned(),
        content_type: header("content-type"),
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

/// A service that answers one request with `status` and `body`.
fn once(tag: &str, status: u16, body: &'static str) -> (PathBuf, mpsc::Receiver<Seen>) {
    let parent = std::env::temp_dir()
        .canonicalize()
        .expect("a temporary directory");
    let root = parent.join(format!("pt{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a directory");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("a mode");
    let path = root.join("sessions.sock");
    let listener = UnixListener::bind(&path).expect("a socket");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("a mode");
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let (mut conn, _) = listener.accept().expect("a connection");
        let seen = read_request(&mut conn);
        let reply = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = conn.write_all(reply.as_bytes());
        let _ = send.send(seen);
    });
    (root, receive)
}

#[test]
fn list_asks_for_the_listing() {
    let (root, seen) = once("list", 200, r#"{"serve":"s","host":"h"}"#);
    let answer = Client::new(root).list().expect("an answer");
    let seen = seen.recv().expect("a request");
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("GET", "/v1/sessions")
    );
    assert_eq!(seen.body, "");
    assert_eq!(answer.status, 200);
    assert!(!answer.read.bad_field);
    assert_eq!(answer.read.message.serve, "s");
    assert_eq!(answer.read.message.host, "h");
}

#[test]
fn show_escapes_the_name_as_a_path_segment() {
    let (root, seen) = once("show", 200, r#"{"name":"a b/c","running":true}"#);
    let answer = Client::new(root).show("a b/c").expect("an answer");
    let seen = seen.recv().expect("a request");
    assert_eq!(seen.method, "GET");
    assert_eq!(seen.path, "/v1/sessions/a%20b%2Fc");
    assert_eq!(answer.read.message.name, "a b/c");
    assert!(answer.read.message.running);
}

#[test]
fn create_posts_its_request_and_reads_created() {
    let (root, seen) = once("create", 200, r#"{"name":"w","created":true}"#);
    let request = CreateRequest {
        operation: "op-1".into(),
        name: "w".into(),
        kind: "shell".into(),
        path: "/bin/sh".into(),
        cols: 80,
        rows: 24,
        ..CreateRequest::default()
    };
    let answer = Client::new(root).create(&request).expect("an answer");
    let seen = seen.recv().expect("a request");
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("POST", "/v1/sessions")
    );
    assert_eq!(seen.content_type, "application/json");
    assert_eq!(seen.body, request.to_json());
    assert!(answer.read.message.created);
    assert_eq!(answer.read.message.view.name, "w");
}

#[test]
fn send_posts_its_request_and_reads_the_result() {
    let (root, seen) = once(
        "send",
        200,
        r#"{"session":"s","outcome":"sent","written":true,"epoch":4}"#,
    );
    let request = SendRequest {
        operation: "op-2".into(),
        text: "echo hi\n".into(),
        ..SendRequest::default()
    };
    let answer = Client::new(root).send("w", &request).expect("an answer");
    let seen = seen.recv().expect("a request");
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("POST", "/v1/sessions/w/send")
    );
    assert_eq!(seen.body, request.to_json());
    assert_eq!(answer.read.message.outcome, "sent");
    assert!(answer.read.message.written);
    assert_eq!(answer.read.message.epoch, 4);
}

#[test]
fn stop_posts_its_operation_and_reads_the_readback() {
    let (root, seen) = once(
        "stop",
        200,
        r#"{"session":"s","outcome":"stopped","leader":"reaped","group":"gone"}"#,
    );
    let request = StopRequest {
        operation: "op-3".into(),
    };
    let answer = Client::new(root).stop("w", &request).expect("an answer");
    let seen = seen.recv().expect("a request");
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("POST", "/v1/sessions/w/stop")
    );
    assert_eq!(seen.body, r#"{"operation":"op-3"}"#);
    assert_eq!(answer.read.message.leader, "reaped");
    assert_eq!(answer.read.message.group, "gone");
}

#[test]
fn a_refusal_that_carries_a_result_keeps_its_body() {
    let (root, _seen) = once(
        "refused",
        409,
        r#"{"session":"s","outcome":"partial","detail":"left a straggler","leader":"reaped"}"#,
    );
    let request = StopRequest {
        operation: "op-4".into(),
    };
    match Client::new(root).stop("w", &request) {
        Err(CallError::Refused(refusal)) => {
            assert_eq!(refusal.status, 409);
            assert_eq!(refusal.kind, "uncertain");
            let read = pomar_frame::read_op_result(&refusal.body);
            assert!(!read.bad_field);
            assert_eq!(read.message.outcome, "partial");
            assert_eq!(read.message.leader, "reaped");
        }
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_reply_with_a_member_that_does_not_fit_is_read_with_the_rest_kept() {
    let (root, _seen) = once(
        "badfield",
        200,
        r#"{"name":"w","running":"yes","host":"h"}"#,
    );
    let answer = Client::new(root).show("w").expect("an answer");
    assert!(answer.read.bad_field);
    assert_eq!(answer.read.message.name, "w");
    assert_eq!(answer.read.message.host, "h");
    assert!(!answer.read.message.running);
}

#[test]
fn health_asks_for_the_report() {
    let (root, seen) = once(
        "health",
        200,
        r#"{"possible_panic":true,"last_output":"panic: x","pattern_version":"v1"}"#,
    );
    let answer = Client::new(root).health("w").expect("an answer");
    let seen = seen.recv().expect("a request");
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("GET", "/v1/sessions/w/health")
    );
    assert!(answer.read.message.possible_panic);
    assert!(!answer.read.message.possible_approval_prompt);
    assert_eq!(answer.read.message.last_output, "panic: x");
}

#[test]
fn input_status_escapes_the_name_and_the_id() {
    let (root, seen) = once(
        "input",
        200,
        r#"{"input_id":"op 1&x","accepted":"pending"}"#,
    );
    let answer = Client::new(root)
        .input_status("a b", "op 1&x")
        .expect("an answer");
    let seen = seen.recv().expect("a request");
    assert_eq!(seen.method, "GET");
    assert_eq!(seen.path, "/v1/sessions/a%20b/input?id=op+1%26x");
    assert_eq!(answer.read.message.input_id, "op 1&x");
    assert_eq!(answer.read.message.accepted, "pending");
}

#[test]
fn screen_asks_for_the_screen() {
    let (root, seen) = once("screen", 200, r#"{"cols":80,"rows":24,"cursor":[3,4]}"#);
    let answer = Client::new(root).screen("w x").expect("an answer");
    let seen = seen.recv().expect("a request");
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("GET", "/v1/sessions/w%20x/screen")
    );
    assert_eq!(answer.read.message.cols, 80);
    assert_eq!(answer.read.message.cursor, [3, 4]);
}

#[test]
fn scrollback_asks_for_the_lines_given() {
    for (tag, lines, path) in [
        ("sb0", 0, "/v1/sessions/w/scrollback"),
        ("sb-1", -1, "/v1/sessions/w/scrollback"),
        ("sb2", 2, "/v1/sessions/w/scrollback?lines=2"),
    ] {
        let (root, seen) = once(tag, 200, r#"{"lines":["a"],"truncated":true}"#);
        let answer = Client::new(root).scrollback("w", lines).expect("an answer");
        assert_eq!(seen.recv().expect("a request").path, path, "{tag}");
        assert!(answer.read.message.truncated);
    }
}

#[test]
fn logs_asks_for_the_page_given() {
    for (tag, from, limit, path) in [
        ("lg0", 0, 0, "/v1/sessions/w/logs"),
        ("lg1", 5, 0, "/v1/sessions/w/logs?from=5"),
        ("lg2", 0, 9, "/v1/sessions/w/logs?limit=9"),
        ("lg3", 5, 9, "/v1/sessions/w/logs?from=5&limit=9"),
        ("lg4", -5, -9, "/v1/sessions/w/logs"),
    ] {
        let (root, seen) = once(tag, 200, "abc");
        let chunk = Client::new(root).logs("w", from, limit).expect("a chunk");
        assert_eq!(seen.recv().expect("a request").path, path, "{tag}");
        assert_eq!(chunk.data, b"abc");
    }
}
