//! Runs contracts/v1/session/attach-client.json against a scripted service.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use pomar_pump::Stream;
use pomar_session::{Client, HANDSHAKE_BOUND};
use serde_json::Value;

const CONTRACT: &str = include_str!("../../../contracts/v1/session/attach-client.json");
const ID: &str = "00000000000000000000000000000000";

#[derive(Default)]
struct Seen {
    capabilities: AtomicUsize,
    attaches: AtomicUsize,
    connections: AtomicUsize,
    query: Mutex<String>,
}

struct Script {
    capabilities: String,
    attach: String,
    bound: Duration,
}

fn wait_for(release: &AtomicBool) {
    for _ in 0..3000 {
        if release.load(Ordering::SeqCst) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn json(out: &mut UnixStream, status: &str, body: &str, extra: &str) {
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = out.write_all(reply.as_bytes());
}

fn serve(mut conn: UnixStream, script: &Script, seen: &Seen, release: &AtomicBool) {
    let mut pending = Vec::new();
    loop {
        let end = loop {
            if let Some(found) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
                break found;
            }
            let mut chunk = [0; 1024];
            match conn.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(count) => pending.extend_from_slice(&chunk[..count]),
            }
        };
        let request: Vec<u8> = pending.drain(..end + 4).collect();
        let text = String::from_utf8_lossy(&request).into_owned();
        let line = text.lines().next().unwrap_or_default().to_owned();
        if line.starts_with("GET /v1/capabilities ") {
            seen.capabilities.fetch_add(1, Ordering::SeqCst);
            let yes = r#"{"attach_identity":true}"#;
            match script.capabilities.as_str() {
                "absent" => {
                    let body = "404 page not found\n";
                    let reply = format!(
                        "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = conn.write_all(reply.as_bytes());
                }
                "yes" => json(&mut conn, "200 OK", yes, ""),
                "no" => json(&mut conn, "200 OK", r#"{"attach_identity":false}"#, ""),
                "garbled" => json(&mut conn, "200 OK", "not json", ""),
                "closes" => {
                    json(&mut conn, "200 OK", yes, "Connection: close\r\n");
                    return;
                }
                "slow_yes" => {
                    thread::sleep(script.bound * 3 / 4);
                    json(&mut conn, "200 OK", yes, "");
                }
                "stalled" => {
                    wait_for(release);
                    return;
                }
                other => panic!("no capabilities answer {other}"),
            }
        } else if line.starts_with("POST /v1/sessions/work/attach?") {
            seen.attaches.fetch_add(1, Ordering::SeqCst);
            let query = line
                .split_once('?')
                .and_then(|(_, rest)| rest.split(' ').next())
                .unwrap_or_default();
            *seen.query.lock().unwrap_or_else(PoisonError::into_inner) = query.to_owned();
            let upgrade =
                "HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: pomar-terminal/v2\r\n\r\n";
            match script.attach.as_str() {
                "upgrade" => {
                    let _ = conn.write_all(upgrade.as_bytes());
                    wait_for(release);
                    return;
                }
                "slow_upgrade" => {
                    thread::sleep(script.bound * 3 / 4);
                    let _ = conn.write_all(upgrade.as_bytes());
                    wait_for(release);
                    return;
                }
                "upgrade_then_late" => {
                    let _ = conn.write_all(upgrade.as_bytes());
                    thread::sleep(script.bound * 3);
                    let _ = conn.write_all(b"late");
                    wait_for(release);
                    return;
                }
                "stale" => json(
                    &mut conn,
                    "409 Conflict",
                    r#"{"error":"stale on purpose","kind":"stale"}"#,
                    "",
                ),
                "stalled" => {
                    wait_for(release);
                    return;
                }
                other => panic!("no attach answer {other}"),
            }
        } else {
            return;
        }
    }
}

fn start(index: usize, script: Script) -> (PathBuf, Arc<Seen>, Arc<AtomicBool>) {
    let parent = std::env::temp_dir()
        .canonicalize()
        .expect("a temporary directory");
    let root = parent.join(format!("ps{}-{index}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a directory");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("a mode");
    let socket = root.join("sessions.sock");
    let listener = UnixListener::bind(&socket).expect("a socket");
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).expect("a mode");
    let seen = Arc::new(Seen::default());
    let release = Arc::new(AtomicBool::new(false));
    let script = Arc::new(script);
    let (accepting, held, scripted) = (Arc::clone(&seen), Arc::clone(&release), script);
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            accepting.connections.fetch_add(1, Ordering::SeqCst);
            let (script, seen, release) = (
                Arc::clone(&scripted),
                Arc::clone(&accepting),
                Arc::clone(&held),
            );
            thread::spawn(move || serve(conn, &script, &seen, &release));
        }
    });
    (root, seen, release)
}

#[test]
fn attach_client() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    assert_eq!(
        Duration::from_millis(contract["bound_ms"].as_u64().expect("a bound")),
        HANDSHAKE_BOUND
    );
    let cases = contract["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for (index, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().expect("a name").to_owned();
        let bound = Duration::from_millis(500);
        let script = Script {
            capabilities: case["service"]["capabilities"]
                .as_str()
                .expect("a script")
                .into(),
            attach: case["service"]["attach"].as_str().expect("a script").into(),
            bound,
        };
        let (root, seen, release) = start(index, script);
        let expected = if case["expecting"].as_bool().expect("a flag") {
            ID
        } else {
            ""
        };
        let (view, take) = (
            case["view"].as_bool().expect("a flag"),
            case["take"].as_bool().expect("a flag"),
        );
        let (done, ended) = mpsc::channel();
        thread::spawn({
            let client = Client::new(root.clone()).with_handshake_bound(bound);
            move || {
                let _ = done.send(client.attach_expecting("work", expected, view, take));
            }
        });
        let outcome = ended
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("{name}: the client is still waiting"));
        let (result, stream) = match outcome {
            Ok(stream) => ("attached", Some(stream)),
            Err(error) => (error.result(), None),
        };
        let want = &case["want"];
        assert_eq!(
            result,
            want["result"].as_str().expect("a result"),
            "{name}: result"
        );
        let count =
            |key: &str| usize::try_from(want[key].as_u64().expect("a count")).expect("a count");
        assert_eq!(
            seen.capabilities.load(Ordering::SeqCst),
            count("capability_requests"),
            "{name}"
        );
        assert_eq!(
            seen.attaches.load(Ordering::SeqCst),
            count("attach_requests"),
            "{name}"
        );
        assert_eq!(
            seen.connections.load(Ordering::SeqCst),
            count("connections"),
            "{name}"
        );
        if let Some(query) = want.get("attach_query") {
            let query = query.as_str().expect("a query").replace("{id}", ID);
            let got = seen
                .query
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            assert_eq!(got, query, "{name}: attach query");
        }
        if let Some(late) = want.get("reads_after_the_bound") {
            let late = late.as_str().expect("bytes").as_bytes().to_vec();
            let stream = stream
                .as_ref()
                .unwrap_or_else(|| panic!("{name}: no stream to read"));
            let mut got = Vec::new();
            let end = std::time::Instant::now() + Duration::from_secs(10);
            while got.len() < late.len() {
                assert!(
                    std::time::Instant::now() < end,
                    "{name}: the stream never delivered"
                );
                let mut chunk = [0; 16];
                let count = stream.read(&mut chunk).expect("a read");
                assert!(count > 0, "{name}: the stream ended");
                got.extend_from_slice(&chunk[..count]);
            }
            assert_eq!(got, late, "{name}: read after the handshake bound");
        }
        release.store(true, Ordering::SeqCst);
        drop(stream);
        let _ = fs::remove_dir_all(&root);
    }
}
