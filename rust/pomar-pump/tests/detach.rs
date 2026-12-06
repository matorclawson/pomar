//! Runs contracts/v1/terminal/detach.json.

use std::io::{self, Read, Write};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use pomar_frame::{write_frame, CLOSE, DATA};
use pomar_pump::{pump, Hooks, Stream, DETACH_KEY, DETACH_TIMEOUT};
use serde_json::Value;

const CONTRACT: &str = include_str!("../../../contracts/v1/terminal/detach.json");
const SECOND: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Inner {
    /// The service's next frame, taken when the client reads it.
    offered: Option<Vec<u8>>,
    pending: Vec<u8>,
    stalled: bool,
    released: bool,
    hung_up: bool,
    read_over: bool,
    closed: bool,
    wrote: Vec<u8>,
}

/// A service's end of an attach, scripted around the detach.
struct Fake {
    /// Picks the write that doesn't return until released.
    stall_at: Box<dyn Fn(&[u8]) -> bool + Send + Sync>,
    /// Closing releases the stalled write, as a socket's does.
    close_frees: bool,
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl Fake {
    fn new(close_frees: bool, stall_at: Box<dyn Fn(&[u8]) -> bool + Send + Sync>) -> Self {
        Self {
            stall_at,
            close_frees,
            inner: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Inner)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }

    fn until(&self, what: &str, ready: impl Fn(&Inner) -> bool) {
        let guard = self.lock();
        let (_guard, timeout) = self
            .changed
            .wait_timeout_while(guard, 5 * SECOND, |inner| !ready(inner))
            .unwrap_or_else(PoisonError::into_inner);
        assert!(!timeout.timed_out(), "never happened: {what}");
    }

    /// Completes only when the client has read the frame.
    fn send(&self, frame: Vec<u8>) {
        self.until("the output being read", |i| i.offered.is_none());
        self.change(|i| i.offered = Some(frame));
        self.until("the output being read", |i| i.offered.is_none());
    }

    fn hang_up(&self) {
        self.change(|i| i.hung_up = true);
    }

    fn free(&self) {
        self.change(|i| i.released = true);
    }
}

impl Stream for Fake {
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut inner = self.lock();
        loop {
            if inner.pending.is_empty() {
                if let Some(frame) = inner.offered.take() {
                    inner.pending = frame;
                    self.changed.notify_all();
                } else if inner.hung_up {
                    inner.read_over = true;
                    self.changed.notify_all();
                    return Ok(0);
                } else if inner.closed {
                    inner.read_over = true;
                    self.changed.notify_all();
                    return Err(io::ErrorKind::BrokenPipe.into());
                } else {
                    inner = self
                        .changed
                        .wait(inner)
                        .unwrap_or_else(PoisonError::into_inner);
                    continue;
                }
            }
            let count = buffer.len().min(inner.pending.len());
            buffer[..count].copy_from_slice(&inner.pending[..count]);
            inner.pending.drain(..count);
            return Ok(count);
        }
    }

    fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        if (self.stall_at)(bytes) {
            self.change(|i| i.stalled = true);
            self.until("a release", |i| i.released);
        }
        self.lock().wrote.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn close(&self) {
        let frees = self.close_frees;
        self.change(|i| {
            i.closed = true;
            i.released |= frees;
        });
    }
}

/// What the person types, one read at a time; the pipe stays open until the
/// sender is dropped.
struct Typed {
    chunks: mpsc::Receiver<Vec<u8>>,
    rest: Vec<u8>,
}

impl Read for Typed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.rest.is_empty() {
            match self.chunks.recv() {
                Ok(chunk) => self.rest = chunk,
                Err(_) => return Ok(0),
            }
        }
        let count = buffer.len().min(self.rest.len());
        buffer[..count].copy_from_slice(&self.rest[..count]);
        self.rest.drain(..count);
        Ok(count)
    }
}

#[derive(Clone, Default)]
struct Shown(Arc<Mutex<Vec<u8>>>);

impl Shown {
    fn bytes(&self) -> Vec<u8> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Write for Shown {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len() % 2 == 0 && text.bytes().all(|b| b.is_ascii_hexdigit()));
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    write_frame(&mut out, kind, payload).expect("a frame");
    out
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .expect("an array")
        .iter()
        .map(|v| v.as_str().expect("a string"))
        .collect()
}

fn flag(case: &Value, key: &str) -> bool {
    case[key].as_bool().expect("a flag")
}

#[test]
fn detach() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let size: Vec<u16> = contract["size"]
        .as_array()
        .expect("a size")
        .iter()
        .map(|n| u16::try_from(n.as_u64().expect("a number")).expect("a size"))
        .collect();
    let cases = contract["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    assert_eq!(
        Duration::from_millis(contract["bound_ms"].as_u64().expect("a bound")),
        DETACH_TIMEOUT
    );
    for case in cases {
        let name = case["name"].as_str().expect("a name");
        run(name, case, (size[0], size[1]));
    }
}

fn run(name: &str, case: &Value, size: (u16, u16)) {
    let typed = hex(case["typed"].as_str().expect("typed"));
    let hold = case["hold"].as_str().expect("hold");
    let service = strings(&case["service"]);
    let (released, close_releases) = (flag(case, "released"), flag(case, "close_releases"));
    let want = &case["want"];

    let stall_at: Box<dyn Fn(&[u8]) -> bool + Send + Sync> = match hold {
        "none" => Box::new(|_| false),
        "typed" => {
            let at = typed.iter().position(|&b| b == DETACH_KEY).expect("a key");
            assert!(at > 0, "{name}: nothing typed before the key to hold");
            let before = typed[..at].to_vec();
            Box::new(move |p| p == before)
        }
        "close" => Box::new(|p| p.len() == 3 && p[0] == CLOSE),
        other => panic!("{name}: no write {other} to hold"),
    };
    let fake = Arc::new(Fake::new(close_releases, stall_at));
    let (typing, chunks) = mpsc::channel();
    let input = Typed {
        chunks,
        rest: Vec::new(),
    };
    // a write that is released, or none held, must not meet the bound
    let mut wait = Duration::from_secs(60);
    if hold != "none" && !released {
        wait = Duration::from_millis(50);
        if service.contains(&"most_of_bound") {
            wait = 4 * SECOND; // long enough to tell one bound from two
        }
    }
    let shown = Shown::default();
    let (done, ended) = mpsc::channel();
    {
        let (fake, mut out) = (Arc::clone(&fake), shown.clone());
        thread::spawn(move || {
            let hooks = Hooks {
                detach_wait: Some(wait),
                ..Hooks::default()
            };
            let result = pump(fake, input, &mut out, size.0, size.1, None, hooks);
            let _ = done.send(result.map_err(|error| error.to_string()));
        });
    }

    for step in strings(&case["before"]) {
        assert_eq!(step, "output", "{name}: no step {step} before the key");
        fake.send(frame(DATA, b"early"));
        let end = Instant::now() + 5 * SECOND;
        while !shown.bytes().windows(5).any(|w| w == b"early") {
            assert!(
                Instant::now() < end,
                "{name}: output before the key was never shown"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }
    let keyed = Instant::now(); // no later than the client's reading of the key
    if !typed.is_empty() {
        typing.send(typed).expect("the client reads its input");
    }
    if hold != "none" {
        fake.until("the held write", |i| i.stalled);
    }
    for step in service {
        match step {
            "hangup" => {
                fake.hang_up();
                fake.until("the read of the hang-up", |i| i.read_over);
            }
            "output" => fake.send(frame(DATA, b"late")),
            "close" => fake.send(frame(CLOSE, &[])),
            "most_of_bound" => {
                thread::sleep((keyed + wait * 3 / 4).saturating_duration_since(Instant::now()))
            }
            other => panic!("{name}: no step {other}"),
        }
    }
    if released {
        assert!(
            matches!(
                ended.recv_timeout(Duration::from_millis(100)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ),
            "{name}: returned before the held write was taken"
        );
        fake.free();
    }
    match ended.recv_timeout(10 * SECOND) {
        Ok(Ok(detached)) => assert_eq!(detached, flag(want, "detached"), "{name}: detached"),
        other => panic!("{name}: {other:?}"),
    }
    // a second bound started at a late end of stream would end at one and
    // three quarters
    if case["service"]
        .as_array()
        .expect("service")
        .contains(&Value::from("most_of_bound"))
    {
        assert!(
            keyed.elapsed() <= wait * 3 / 2,
            "{name}: returned {:?} after the key",
            keyed.elapsed()
        );
    }
    if flag(want, "closed") {
        fake.until("the stream's close", |i| i.closed);
    } else {
        assert!(!fake.lock().closed, "{name}: the client closed the stream");
    }
    assert_eq!(
        shown.bytes(),
        hex(want["shown"].as_str().expect("shown")),
        "{name}: shown"
    );
    if let Some(sent) = want.get("sent") {
        let expected: Vec<u8> = strings(sent).into_iter().flat_map(hex).collect();
        assert_eq!(fake.lock().wrote, expected, "{name}: sent");
    }
    drop(typing);
}
