//! The session client's attach, corresponding to `Client.Attach` and
//! `AttachExpecting` in internal/sessiond/client.go
//! (`contracts/v1/session/attach-client.json`).
//!
//! It speaks the little HTTP/1.1 the session service speaks over a local
//! socket, written out by hand so the crate needs nothing beyond the standard
//! library and its siblings. A client that names an expected session ID asks
//! the service whether it enforces one, and attaches, over ONE connection; a
//! service that can't say gets no attach. The root must be an absolute path.

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use pomar_frame::{
    read_api_error, read_capabilities, read_created, read_health, read_input_status, read_listing,
    read_op_result, read_outcome, read_screen, read_scrollback, read_session_view, CreateRequest,
    Created, Decoded, Health, InputStatus, Listing, OpResult, Screen, Scrollback, SendRequest,
    SessionView, StopRequest,
};
use pomar_local::{dial, effective_uid};
use pomar_pump::Stream;

/// The session service's socket, in its root.
pub const SOCKET_NAME: &str = "sessions.sock";
/// The upgrade token of the attach stream.
pub const PROTOCOL: &str = "pomar-terminal/v2";
/// Bounds a fenced attach's two replies together, counted from its start.
pub const HANDSHAKE_BOUND: Duration = Duration::from_secs(30);

/// How much of a reply's body is read.
const BODY_LIMIT: usize = 4 << 10;
/// How many trailer lines a chunked reply may carry.
const TRAILER_LIMIT: usize = 64;
/// How much of a reply's head is read.
const HEAD_LIMIT: usize = 64 << 10;

/// A service's refusal, with its closed kind (`stale`, `unsupported`, ...).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Refusal {
    pub status: u16,
    pub kind: String,
    pub message: String,
    /// The reply's body as it came, which a refusal that reports an outcome
    /// carries in full.
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub enum AttachError {
    /// The service can't be reached or didn't answer.
    NoService(String),
    /// The service, or this client for it, refused.
    Refused(Refusal),
}

impl AttachError {
    /// The contract's result: `stale` and `unsupported` by the refusal's kind,
    /// and `unreachable` for anything else.
    pub fn result(&self) -> &'static str {
        match self {
            Self::Refused(refusal) if refusal.kind == "stale" => "stale",
            Self::Refused(refusal) if refusal.kind == "unsupported" => "unsupported",
            _ => "unreachable",
        }
    }
}

impl fmt::Display for AttachError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoService(why) => f.write_str(why),
            Self::Refused(refusal) => f.write_str(&refusal.message),
        }
    }
}

impl std::error::Error for AttachError {}

fn no_service(error: impl fmt::Display) -> AttachError {
    AttachError::NoService(error.to_string())
}

fn unsupported() -> AttachError {
    AttachError::Refused(Refusal {
        status: 501,
        kind: "unsupported".into(),
        message: "this session service can't enforce an expected session ID on attach; it was not attached"
            .into(),
        body: Vec::new(),
    })
}

/// An attached terminal stream, for [`pomar_pump::pump`].
pub struct Attached {
    socket: UnixStream,
    /// What the service sent behind its reply's head.
    ahead: Mutex<VecDeque<u8>>,
}

impl Stream for Attached {
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        {
            let mut ahead = self.ahead.lock().unwrap_or_else(PoisonError::into_inner);
            if !ahead.is_empty() {
                let count = buffer.len().min(ahead.len());
                for (slot, byte) in buffer.iter_mut().zip(ahead.drain(..count)) {
                    *slot = byte;
                }
                return Ok(count);
            }
        }
        (&self.socket).read(buffer)
    }

    fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        (&self.socket).write_all(bytes)?;
        Ok(bytes.len())
    }

    fn close(&self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}

/// A session service's client.
#[derive(Clone, Debug)]
pub struct Client {
    root: PathBuf,
    bound: Duration,
}

impl Client {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            bound: HANDSHAKE_BOUND,
        }
    }

    /// Replaces [`HANDSHAKE_BOUND`] in a test.
    #[doc(hidden)]
    pub fn with_handshake_bound(mut self, bound: Duration) -> Self {
        self.bound = bound;
        self
    }

    /// Opens a session's terminal: `view` keeps it read-only, and `take` takes
    /// control from whoever holds it.
    pub fn attach(&self, name: &str, view: bool, take: bool) -> Result<Attached, AttachError> {
        self.attach_expecting(name, "", view, take)
    }

    /// [`Client::attach`] that must reach the session with this ID, when one is
    /// given. An empty ID is a plain attach and asks nothing, so a caller that
    /// was told to fence must refuse an empty ID itself.
    pub fn attach_expecting(
        &self,
        name: &str,
        id: &str,
        view: bool,
        take: bool,
    ) -> Result<Attached, AttachError> {
        let socket = dial(&self.root.join(SOCKET_NAME), effective_uid()).map_err(no_service)?;
        let mut conn = Conn {
            socket,
            ahead: Vec::new(),
            pos: 0,
            deadline: None,
        };
        if !id.is_empty() {
            conn.deadline = Some(Instant::now() + self.bound);
            conn.send(b"GET /v1/capabilities HTTP/1.1\r\nHost: sessions\r\n\r\n")
                .map_err(no_service)?;
            let reply = conn.read_head().map_err(no_service)?;
            let (body, whole) = conn.read_body(&reply);
            let enforced = whole && reply.status == 200 && !reply.close && {
                let read = read_capabilities(&body);
                !read.bad_field && read.message.attach_identity
            };
            if !enforced {
                return Err(unsupported());
            }
        }
        let mut query = Vec::new();
        if !id.is_empty() {
            query.push(format!("session={}", query_escape(id)));
        }
        if take {
            query.push("take=1".to_owned());
        }
        if view {
            query.push("view=1".to_owned());
        }
        let request = format!(
            "POST /v1/sessions/{}/attach?{} HTTP/1.1\r\nHost: sessions\r\nConnection: Upgrade\r\nUpgrade: {PROTOCOL}\r\nContent-Length: 0\r\n\r\n",
            path_escape(name),
            query.join("&")
        );
        conn.send(request.as_bytes()).map_err(no_service)?;
        let reply = conn.read_head().map_err(no_service)?;
        if reply.status == 101 {
            // the terminal stream itself is unbounded
            ignore_closed(conn.socket.set_read_timeout(None)).map_err(no_service)?;
            ignore_closed(conn.socket.set_write_timeout(None)).map_err(no_service)?;
            return Ok(Attached {
                socket: conn.socket,
                ahead: Mutex::new(conn.ahead[conn.pos..].iter().copied().collect()),
            });
        }
        let (body, _) = conn.read_body(&reply);
        let read = read_api_error(&body);
        let (kind, message) = if read.bad_field || read.message.kind.is_empty() {
            ("internal".to_owned(), reply.status_text.clone())
        } else {
            (read.message.kind, read.message.error)
        };
        Err(AttachError::Refused(Refusal {
            status: reply.status,
            kind,
            message,
            body: Vec::new(),
        }))
    }
}

/// How much of a call's reply is read, as the reference reads it.
const CALL_BODY_LIMIT: usize = 4 << 20;
/// A call's default budget.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// What a send that waits is given beyond its waits.
pub const CALL_MARGIN: Duration = Duration::from_secs(15);
/// No call takes longer than this, whatever its budget.
pub const CALL_CEILING: Duration = Duration::from_secs(150);

/// How long a call may take: the default, or, for a send that asks the
/// service to wait, those waits (`ready_wait_ms`, `accept_wait_ms`) plus a
/// margin, so the client's bound is never shorter than what it asked the
/// service to do. That can be under the default.
pub fn call_timeout(send_waits_ms: Option<(u64, u64)>) -> Duration {
    let waits = send_waits_ms.map_or(0, |(ready, accept)| ready.saturating_add(accept));
    if waits == 0 {
        CALL_TIMEOUT
    } else {
        Duration::from_millis(waits).saturating_add(CALL_MARGIN)
    }
}

/// A reply with a status below 300.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub enum CallError {
    /// No service is answering on the root's socket.
    NoService(String),
    /// The service did not reply, or its reply was cut short: the request's
    /// effect is unknown, and is looked up by its operation ID, never resent
    /// under a new one.
    NoReply(String),
    /// A status of 300 or more.
    Refused(Refusal),
}

impl CallError {
    /// The contract's result.
    pub fn result(&self) -> &'static str {
        match self {
            Self::NoService(_) => "no_service",
            Self::NoReply(_) => "no_reply",
            Self::Refused(_) => "refused",
        }
    }
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoService(why) | Self::NoReply(why) => f.write_str(why),
            Self::Refused(refusal) => f.write_str(&refusal.message),
        }
    }
}

impl std::error::Error for CallError {}

impl Client {
    /// Sends one JSON request (`body` as given, with its content type) and
    /// returns the reply of a status below 300. A redirect is not followed.
    /// `timeout` is the call's budget, which no call exceeds by more than
    /// [`CALL_CEILING`]. Decoding the body is the caller's.
    pub fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<Reply, CallError> {
        let (head, data) = self.exchange(method, path, body, timeout, CALL_BODY_LIMIT)?;
        if head.status < 300 {
            return Ok(Reply {
                status: head.status,
                body: data,
            });
        }
        let read = read_api_error(&data);
        let (kind, message) = if !read.bad_field && !read.message.kind.is_empty() {
            (read.message.kind, read.message.error)
        } else {
            // a send or stop that did something reports its outcome, not a
            // refusal: the caller still gets the whole body
            let outcome = read_outcome(&data);
            if !outcome.bad_field && !outcome.message.outcome.is_empty() {
                (
                    "uncertain".to_owned(),
                    format!("{}: {}", outcome.message.outcome, outcome.message.detail),
                )
            } else {
                ("internal".to_owned(), head.status_text.clone())
            }
        };
        Err(CallError::Refused(Refusal {
            status: head.status,
            kind,
            message,
            body: data,
        }))
    }

    /// One request and its reply's head and up to `limit` bytes of its body,
    /// whatever the status.
    fn exchange(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        timeout: Duration,
        limit: usize,
    ) -> Result<(Head, Vec<u8>), CallError> {
        let socket = self.root.join(SOCKET_NAME);
        let no_service = |why: &dyn fmt::Display| {
            CallError::NoService(format!(
                "no session service is running for this root: {why}"
            ))
        };
        std::fs::symlink_metadata(&socket).map_err(|_| {
            CallError::NoService("no session service is running for this root".into())
        })?;
        let stream = dial(&socket, effective_uid()).map_err(|error| no_service(&error))?;
        let mut conn = Conn {
            socket: stream,
            ahead: Vec::new(),
            pos: 0,
            deadline: Some(Instant::now() + timeout.min(CALL_CEILING)),
        };
        let no_reply = |error: io::Error| {
            CallError::NoReply(format!(
                "the session service didn't reply; the request's effect is unknown: {error}"
            ))
        };
        let mut request = format!("{method} {path} HTTP/1.1\r\nHost: sessions\r\n").into_bytes();
        if let Some(body) = body {
            request.extend(
                format!(
                    "Content-Type: application/json\r\nContent-Length: {}\r\n",
                    body.len()
                )
                .into_bytes(),
            );
        }
        request.extend_from_slice(b"\r\n");
        if let Some(body) = body {
            request.extend_from_slice(body);
        }
        conn.send(&request).map_err(no_reply)?;
        // an interim reply (100 Continue and the like) is not the answer
        let head = loop {
            let head = conn.read_head().map_err(no_reply)?;
            if (100..200).contains(&head.status) && head.status != 101 {
                continue;
            }
            break head;
        };
        let mode = Mode {
            whole: false,
            bodyless: method.eq_ignore_ascii_case("HEAD"),
        };
        let (data, end) = conn.read_body_with(&head, limit, mode);
        if end == End::Failed {
            return Err(no_reply(io::ErrorKind::UnexpectedEof.into()));
        }
        Ok((head, data))
    }

    /// `GET` a session's log chunk as the reference's `RawGet` does: the body
    /// as it came, cut at [`LOG_CHUNK_LIMIT`] without error, and the three
    /// `X-Pomar-Log-*` headers (`contracts/v1/session/logs.json`). A status of
    /// 300 or more is a refusal, read as an API error or else an internal one
    /// named by the status line (no outcome reading, unlike [`Client::call`]).
    pub fn raw_get(&self, path: &str) -> Result<LogChunk, CallError> {
        let (head, data) = self.exchange("GET", path, None, CALL_TIMEOUT, LOG_CHUNK_LIMIT)?;
        if head.status >= 300 {
            let read = read_api_error(&data);
            let (kind, message) = if !read.bad_field && !read.message.kind.is_empty() {
                (read.message.kind, read.message.error)
            } else {
                ("internal".to_owned(), head.status_text.clone())
            };
            return Err(CallError::Refused(Refusal {
                status: head.status,
                kind,
                message,
                body: data,
            }));
        }
        Ok(LogChunk {
            size: parse_int(head.header("x-pomar-log-size")),
            from: parse_int(head.header("x-pomar-log-from")),
            truncated: parse_bool(head.header("x-pomar-log-truncated")),
            data,
        })
    }
}

/// How much of a log chunk's body is read: the reference's 1 MiB bound and
/// 4 KiB beyond it.
pub const LOG_CHUNK_LIMIT: usize = (1 << 20) + (4 << 10);

/// A log chunk: the body, and what the service says of the log it is part of.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LogChunk {
    pub data: Vec<u8>,
    pub size: i64,
    pub from: i64,
    pub truncated: bool,
}

/// `strconv.ParseInt(s, 10, 64)` with its error dropped: a sign and digits,
/// a value out of range the nearest bound, anything else zero.
fn parse_int(header: Option<&str>) -> i64 {
    let text = header.unwrap_or_default();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() {
        return 0;
    }
    // the digits are read in order, so an overflow met before a bad byte is
    // the range error (the nearest bound), after it a syntax error (zero)
    let mut n: u64 = 0;
    for byte in digits.bytes() {
        if !byte.is_ascii_digit() {
            return 0;
        }
        match n
            .checked_mul(10)
            .and_then(|n| n.checked_add(u64::from(byte - b'0')))
        {
            Some(next) => n = next,
            None => return if negative { i64::MIN } else { i64::MAX },
        }
    }
    match n {
        n if negative && n <= 1 << 63 => i64::MIN.wrapping_add_unsigned((1 << 63) - n),
        n if !negative && n <= i64::MAX as u64 => n as i64,
        _ if negative => i64::MIN,
        _ => i64::MAX,
    }
}

/// `strconv.ParseBool` with its error dropped.
fn parse_bool(header: Option<&str>) -> bool {
    matches!(
        header.unwrap_or_default(),
        "1" | "t" | "T" | "TRUE" | "true" | "True"
    )
}

/// A call that was answered with a status below 300, and what its body read
/// as: a member that didn't fit is `bad_field`, the rest is kept.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Answer<T> {
    pub status: u16,
    pub read: Decoded<T>,
}

fn answer<T>(reply: Reply, read: impl FnOnce(&[u8]) -> Decoded<T>) -> Answer<T> {
    Answer {
        status: reply.status,
        read: read(&reply.body),
    }
}

/// How long a send may take: as the reference sums its two waits (an `int`,
/// so a sum that is not above zero is no wait) and adds the margin.
///
/// A deliberate divergence, for waits no caller sets: the reference converts
/// the sum to a `Duration` and adds its margin in 64-bit arithmetic that wraps
/// past about 9.2e12 ms, so a sum of 9,223,372,036,855 ms gives it 30 s and
/// 9,223,372,036,854 ms an already expired bound. Here both give the
/// ceiling, [`CALL_CEILING`], which is what a wait that long can only mean.
/// The sum of the two waits itself wraps as the reference's does.
fn send_timeout(request: &SendRequest) -> Duration {
    let sum = request.ready_wait_ms.wrapping_add(request.accept_wait_ms);
    match u64::try_from(sum) {
        Ok(waits) if waits > 0 => call_timeout(Some((waits, 0))),
        _ => CALL_TIMEOUT,
    }
}

/// The calls of the session service, each as the reference makes it. A
/// refusal is `CallError::Refused`, whose body the caller reads as
/// [`read_op_result`] for a send or a stop that still carries a result. A
/// request whose reply never came is looked up by its operation ID, never
/// resent under a new one.
impl Client {
    /// `GET /v1/sessions`: the listing.
    pub fn list(&self) -> Result<Answer<Listing>, CallError> {
        let reply = self.call("GET", "/v1/sessions", None, CALL_TIMEOUT)?;
        Ok(answer(reply, read_listing))
    }

    /// `GET /v1/sessions/{name}`: one session as `show` gives it.
    pub fn show(&self, name: &str) -> Result<Answer<SessionView>, CallError> {
        let path = format!("/v1/sessions/{}", path_escape(name));
        let reply = self.call("GET", &path, None, CALL_TIMEOUT)?;
        Ok(answer(reply, read_session_view))
    }

    /// `POST /v1/sessions`: creates a session.
    pub fn create(&self, request: &CreateRequest) -> Result<Answer<Created>, CallError> {
        let body = request.to_json();
        let reply = self.call("POST", "/v1/sessions", Some(body.as_bytes()), CALL_TIMEOUT)?;
        Ok(answer(reply, read_created))
    }

    /// `POST /v1/sessions/{name}/send`: sends text to a session. A send that
    /// waits is given its waits plus a margin.
    pub fn send(&self, name: &str, request: &SendRequest) -> Result<Answer<OpResult>, CallError> {
        let path = format!("/v1/sessions/{}/send", path_escape(name));
        let body = request.to_json();
        let reply = self.call("POST", &path, Some(body.as_bytes()), send_timeout(request))?;
        Ok(answer(reply, read_op_result))
    }

    /// `GET /v1/sessions/{name}/health`: a passive, heuristic read of the
    /// screen and its recent scrollback. Diagnostic only, never authoritative.
    pub fn health(&self, name: &str) -> Result<Answer<Health>, CallError> {
        let path = format!("/v1/sessions/{}/health", path_escape(name));
        let reply = self.call("GET", &path, None, CALL_TIMEOUT)?;
        Ok(answer(reply, read_health))
    }

    /// `GET /v1/sessions/{name}/screen`: the screen as text, now.
    pub fn screen(&self, name: &str) -> Result<Answer<Screen>, CallError> {
        let path = format!("/v1/sessions/{}/screen", path_escape(name));
        let reply = self.call("GET", &path, None, CALL_TIMEOUT)?;
        Ok(answer(reply, read_screen))
    }

    /// `GET /v1/sessions/{name}/scrollback`: history without attaching. With
    /// `lines` above zero, at most that many of the most recent lines
    /// (`?lines=N`); otherwise all that is kept.
    pub fn scrollback(&self, name: &str, lines: i64) -> Result<Answer<Scrollback>, CallError> {
        let mut path = format!("/v1/sessions/{}/scrollback", path_escape(name));
        if lines > 0 {
            path.push_str(&format!("?lines={lines}"));
        }
        let reply = self.call("GET", &path, None, CALL_TIMEOUT)?;
        Ok(answer(reply, read_scrollback))
    }

    /// `GET /v1/sessions/{name}/logs`: a page of the session's durable log,
    /// read raw. `from` and `limit` above zero are sent as `?from=N&limit=N`
    /// (in that order, as the reference's `url.Values.Encode` sorts them).
    pub fn logs(&self, name: &str, from: i64, limit: i64) -> Result<LogChunk, CallError> {
        let mut query = Vec::new();
        if from > 0 {
            query.push(format!("from={from}"));
        }
        if limit > 0 {
            query.push(format!("limit={limit}"));
        }
        let mut path = format!("/v1/sessions/{}/logs", path_escape(name));
        if !query.is_empty() {
            path.push('?');
            path.push_str(&query.join("&"));
        }
        self.raw_get(&path)
    }

    /// `GET /v1/sessions/{name}/input?id=ID`: whether the program has
    /// accepted an input, as its adapter reports it now (yes, pending,
    /// unsupported or unknown).
    pub fn input_status(
        &self,
        name: &str,
        input_id: &str,
    ) -> Result<Answer<InputStatus>, CallError> {
        let path = format!(
            "/v1/sessions/{}/input?id={}",
            path_escape(name),
            query_escape(input_id)
        );
        let reply = self.call("GET", &path, None, CALL_TIMEOUT)?;
        Ok(answer(reply, read_input_status))
    }

    /// `POST /v1/sessions/{name}/stop`: stops a session.
    pub fn stop(&self, name: &str, request: &StopRequest) -> Result<Answer<OpResult>, CallError> {
        let path = format!("/v1/sessions/{}/stop", path_escape(name));
        let body = request.to_json();
        let reply = self.call("POST", &path, Some(body.as_bytes()), CALL_TIMEOUT)?;
        Ok(answer(reply, read_op_result))
    }
}

/// `url.QueryEscape`: everything but unreserved characters is escaped, in
/// upper-case hex, and a space is a plus.
fn query_escape(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `url.PathEscape`: everything but unreserved characters and `$&+=:@` is
/// escaped, in upper-case hex.
fn path_escape(segment: &str) -> String {
    let mut out = String::new();
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~$&+=:@".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

struct Head {
    status: u16,
    /// The status line after the version, as `resp.Status`.
    status_text: String,
    /// The service ends the connection after this reply.
    close: bool,
    length: Option<u64>,
    chunked: bool,
    /// Every header, as sent, names as given and values trimmed.
    headers: Vec<(String, String)>,
}

impl Head {
    /// The first value of a header, its name matched without regard to case.
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(have, _)| have.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Setting a timeout on a socket whose peer has closed is refused with
/// `EINVAL` on macOS. Such a socket never blocks a read or a write, which
/// return what is buffered, the end of the stream or an error at once, so
/// the refusal is not a failure.
fn ignore_closed(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => Ok(()),
        other => other,
    }
}

/// One connection, with what it has read ahead and the bound on its replies.
struct Conn {
    socket: UnixStream,
    ahead: Vec<u8>,
    pos: usize,
    deadline: Option<Instant>,
}

impl Conn {
    fn bound(&self) -> io::Result<Option<Duration>> {
        match self.deadline {
            None => Ok(None),
            Some(deadline) => match deadline.checked_duration_since(Instant::now()) {
                Some(left) if !left.is_zero() => Ok(Some(left)),
                _ => Err(io::ErrorKind::TimedOut.into()),
            },
        }
    }

    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        let bound = self.bound()?;
        ignore_closed(self.socket.set_write_timeout(bound))?;
        self.socket.write_all(bytes)
    }

    /// Reads more into `ahead`; zero at the end of the stream.
    fn fill(&mut self) -> io::Result<usize> {
        let bound = self.bound()?;
        ignore_closed(self.socket.set_read_timeout(bound))?;
        let mut chunk = [0; 4096];
        loop {
            match self.socket.read(&mut chunk) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    return Err(io::ErrorKind::TimedOut.into())
                }
                Err(error) => return Err(error),
                Ok(count) => {
                    if self.pos > 0 && self.pos >= self.ahead.len() - self.pos {
                        self.ahead.drain(..self.pos);
                        self.pos = 0;
                    }
                    self.ahead.extend_from_slice(&chunk[..count]);
                    return Ok(count);
                }
            }
        }
    }

    fn take(&mut self, count: usize) -> Vec<u8> {
        let data = self.remaining()[..count].to_vec();
        self.pos += count;
        data
    }

    fn remaining(&self) -> &[u8] {
        &self.ahead[self.pos..]
    }
    fn delimiter(&mut self, marker: &[u8]) -> io::Result<usize> {
        let mut scanned = 0;
        loop {
            let bytes = self.remaining();
            if let Some(end) = find_new(bytes, marker, &mut scanned) {
                if end > HEAD_LIMIT {
                    return Err(over_the_limit());
                }
                return Ok(end);
            }
            if bytes.len() >= HEAD_LIMIT + marker.len() {
                return Err(over_the_limit());
            }
            if self.fill()? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
    }
    fn read_head(&mut self) -> io::Result<Head> {
        let end = self.delimiter(b"\r\n\r\n")?;
        let head = self.take(end + 4);
        let text = String::from_utf8_lossy(&head[..end]).into_owned();
        let mut lines = text.split("\r\n");
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "malformed reply");
        let status_line = lines.next().ok_or_else(bad)?;
        let (version, status_text) = status_line.split_once(' ').ok_or_else(bad)?;
        if version != "HTTP/1.0" && version != "HTTP/1.1" {
            return Err(bad());
        }
        // three digits, then the end of the line or a space and a reason
        let code = status_text.as_bytes().get(..3).ok_or_else(bad)?;
        if !code.iter().all(u8::is_ascii_digit)
            || status_text.as_bytes().get(3).is_some_and(|&b| b != b' ')
        {
            return Err(bad());
        }
        let status: u16 = status_text[..3].parse().map_err(|_| bad())?;
        let mut head = Head {
            status,
            status_text: status_text.to_owned(),
            close: version == "HTTP/1.0",
            length: None,
            chunked: false,
            headers: Vec::new(),
        };
        for line in lines {
            let (name, value) = line.split_once(':').ok_or_else(bad)?;
            // as the reference's header parsing trims: spaces and tabs only
            let held = value.trim_matches(|c| c == ' ' || c == '\t');
            head.headers.push((name.to_owned(), held.to_owned()));
            let value = value.trim();
            if name.eq_ignore_ascii_case("connection") {
                for token in value.split(',').map(|t| t.trim().to_ascii_lowercase()) {
                    match token.as_str() {
                        "close" => head.close = true,
                        "keep-alive" if version == "HTTP/1.0" => head.close = false,
                        _ => {}
                    }
                }
            } else if name.eq_ignore_ascii_case("content-length") {
                head.length = Some(value.parse().map_err(|_| bad())?);
            } else if name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                head.chunked = true;
            }
        }
        Ok(head)
    }

    /// Up to [`BODY_LIMIT`] bytes of a reply's body, and whether it was read
    /// whole: false for a body over the limit or a failed read.
    fn read_body(&mut self, head: &Head) -> (Vec<u8>, bool) {
        let (body, end) = self.read_body_with(head, BODY_LIMIT, Mode::WHOLE);
        (body, end == End::Whole)
    }

    /// Up to `limit` bytes of a reply's body, and how the read ended.
    fn read_body_with(&mut self, head: &Head, limit: usize, mode: Mode) -> (Vec<u8>, End) {
        if mode.bodyless
            || head.status == 101
            || head.status == 204
            || head.status == 304
            || head.status < 200
        {
            return (Vec::new(), End::Whole);
        }
        let mut body = Vec::new();
        let outcome = if head.chunked {
            self.read_chunks(&mut body, limit, mode)
        } else if let Some(length) = head.length {
            let want = usize::try_from(length).map_or(limit, |n| n.min(limit));
            self.read_exactly(&mut body, want).and_then(|()| {
                if !mode.whole || usize::try_from(length).is_ok_and(|n| n <= limit) {
                    Ok(())
                } else {
                    Err(over_the_limit())
                }
            })
        } else {
            self.read_to_end(&mut body, limit, mode)
        };
        let end = match outcome {
            Ok(()) => End::Whole,
            Err(error) if is_over_the_limit(&error) => End::OverLimit,
            Err(_) => End::Failed,
        };
        (body, end)
    }

    fn read_exactly(&mut self, body: &mut Vec<u8>, want: usize) -> io::Result<()> {
        while self.remaining().len() < want {
            if self.fill()? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        body.extend(self.take(want));
        Ok(())
    }

    fn read_to_end(&mut self, body: &mut Vec<u8>, limit: usize, mode: Mode) -> io::Result<()> {
        // a whole body shows there is more than the limit with one byte past
        // it; a body read only to the limit stops at the limit
        let stop = if mode.whole { limit + 1 } else { limit };
        while self.remaining().len() < stop {
            if self.fill()? == 0 {
                break;
            }
        }
        let count = self.remaining().len().min(limit);
        let over = mode.whole && self.remaining().len() > limit;
        body.extend(self.take(count));
        if over {
            return Err(over_the_limit());
        }
        Ok(())
    }

    fn read_line(&mut self) -> io::Result<String> {
        let found = self.delimiter(b"\r\n")?;
        let line = self.take(found + 2);
        Ok(String::from_utf8_lossy(&line[..found]).into_owned())
    }

    /// Consumes what follows the last chunk, up to the empty line that ends the
    /// reply, so the next reply on the connection starts clean.
    fn read_trailers(&mut self) -> io::Result<()> {
        for _ in 0..TRAILER_LIMIT {
            if self.read_line()?.is_empty() {
                return Ok(());
            }
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "too many trailers",
        ))
    }

    /// A chunked body, whole: every chunk, then the last chunk's trailers and
    /// the empty line, so the next reply starts clean. A body of more than
    /// the limit is read to the limit and refused.
    fn read_chunks(&mut self, body: &mut Vec<u8>, limit: usize, mode: Mode) -> io::Result<()> {
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "malformed chunk");
        loop {
            let line = self.read_line()?;
            let size = line.split(';').next().unwrap_or_default().trim();
            if size.is_empty() || size.len() > 8 || !size.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(bad());
            }
            let size = usize::from_str_radix(size, 16).map_err(|_| bad())?;
            if size == 0 {
                return self.read_trailers();
            }
            let want = size.min(limit - body.len());
            self.read_exactly(body, want)?;
            if !mode.whole && body.len() >= limit {
                // read to the limit: nothing more is asked of the stream
                return Ok(());
            }
            if want < size {
                return Err(over_the_limit());
            }
            if !self.read_line()?.is_empty() {
                return Err(bad());
            }
        }
    }
}

const OVER_THE_LIMIT: &str = "reply body over the limit";

fn over_the_limit() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, OVER_THE_LIMIT)
}

fn is_over_the_limit(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|inner| inner.to_string() == OVER_THE_LIMIT)
}

/// What a body read must do.
#[derive(Clone, Copy)]
struct Mode {
    /// A whole body: a body over the limit is refused and the framing after
    /// the last chunk is consumed. Otherwise the read stops at the limit.
    whole: bool,
    /// The reply has no body whatever its headers say (to a HEAD request).
    bodyless: bool,
}

impl Mode {
    const WHOLE: Self = Self {
        whole: true,
        bodyless: false,
    };
}

/// How reading a reply's body ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum End {
    Whole,
    /// More than the limit: the first part was read.
    OverLimit,
    Failed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    /// A connection over bytes a service has already sent, and then ended.
    fn conn_over(bytes: &[u8]) -> Conn {
        let (client, mut service) = UnixStream::pair().expect("a pair");
        // written from another thread: more than a socket buffer holds would
        // block the writer before the reader starts
        let bytes = bytes.to_vec();
        thread::spawn(move || {
            let _ = service.write_all(&bytes);
        });
        Conn {
            socket: client,
            ahead: Vec::new(),
            pos: 0,
            deadline: Some(Instant::now() + Duration::from_secs(5)),
        }
    }

    #[test]
    fn a_chunked_reply_is_consumed_whole_before_the_next() {
        let mut conn = conn_over(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\nX-Trailer: a\r\n\r\nHTTP/1.1 409\r\nContent-Length: 2\r\n\r\nok",
        );
        let first = conn.read_head().expect("a head");
        let (body, whole) = conn.read_body(&first);
        assert!(whole);
        assert_eq!(body, b"hello");
        let second = conn.read_head().expect("the next reply's head");
        assert_eq!(second.status, 409);
        assert_eq!(second.status_text, "409");
        assert_eq!(conn.read_body(&second), (b"ok".to_vec(), true));
    }

    /// A reply with a body of `length` bytes, then another reply.
    fn with_length(length: usize) -> Conn {
        let mut bytes = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n").into_bytes();
        bytes.extend(std::iter::repeat_n(b'a', length));
        bytes.extend_from_slice(b"HTTP/1.1 409\r\nContent-Length: 0\r\n\r\n");
        conn_over(&bytes)
    }

    #[test]
    fn a_body_at_the_limit_is_whole_and_over_it_is_refused() {
        let mut conn = with_length(BODY_LIMIT);
        let head = conn.read_head().expect("a head");
        let (body, whole) = conn.read_body(&head);
        assert!(whole);
        assert_eq!(body.len(), BODY_LIMIT);
        assert_eq!(conn.read_head().expect("the next reply").status, 409);

        let mut conn = with_length(BODY_LIMIT + 1);
        let head = conn.read_head().expect("a head");
        let (body, whole) = conn.read_body(&head);
        assert!(!whole);
        assert_eq!(body.len(), BODY_LIMIT);
    }

    /// A chunked reply of `size` bytes in chunks of at most `chunk`, with a
    /// trailer, then another reply.
    fn chunked(size: usize, chunk: usize) -> Conn {
        let mut bytes = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        let mut left = size;
        while left > 0 {
            let part = left.min(chunk);
            bytes.extend(format!("{part:x}\r\n").into_bytes());
            bytes.extend(std::iter::repeat_n(b'a', part));
            bytes.extend_from_slice(b"\r\n");
            left -= part;
        }
        bytes.extend_from_slice(b"0\r\nX-T: 1\r\n\r\nHTTP/1.1 409\r\nContent-Length: 0\r\n\r\n");
        conn_over(&bytes)
    }

    #[test]
    fn a_chunked_body_at_the_limit_is_consumed_to_its_end_and_over_it_is_refused() {
        for chunk in [BODY_LIMIT, 1000, 1] {
            let mut conn = chunked(BODY_LIMIT, chunk);
            let head = conn.read_head().expect("a head");
            let (body, whole) = conn.read_body(&head);
            assert!(whole, "chunks of {chunk}");
            assert_eq!(body.len(), BODY_LIMIT);
            assert_eq!(
                conn.read_head().expect("the next reply").status,
                409,
                "chunks of {chunk}"
            );
        }
        for chunk in [BODY_LIMIT + 1, 1000] {
            let mut conn = chunked(BODY_LIMIT + 1, chunk);
            let head = conn.read_head().expect("a head");
            let (body, whole) = conn.read_body(&head);
            assert!(!whole, "chunks of {chunk}");
            assert_eq!(body.len(), BODY_LIMIT);
        }
    }

    /// A connection over bytes a service has sent, with the service still
    /// connected and silent: a read that asks for more would wait.
    fn open_conn(bytes: &[u8]) -> (Conn, UnixStream) {
        let (client, mut service) = UnixStream::pair().expect("a pair");
        service.write_all(bytes).expect("written");
        let conn = Conn {
            socket: client,
            ahead: Vec::new(),
            pos: 0,
            deadline: Some(Instant::now() + Duration::from_secs(3)),
        };
        (conn, service)
    }

    const READ_TO_THE_LIMIT: Mode = Mode {
        whole: false,
        bodyless: false,
    };

    #[test]
    fn a_body_read_to_the_limit_stops_there_whatever_is_pending() {
        let limit = 1024;
        let data = "a".repeat(limit);
        // a length beyond the limit, a body to the end of the stream, and a
        // chunk to the limit with its framing still to come
        for reply in [
            format!("HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\n{data}"),
            format!("HTTP/1.1 200 OK\r\n\r\n{data}"),
            format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n400\r\n{data}"),
        ] {
            let (mut conn, _service) = open_conn(reply.as_bytes());
            let head = conn.read_head().expect("a head");
            let started = Instant::now();
            let (body, end) = conn.read_body_with(&head, limit, READ_TO_THE_LIMIT);
            assert_eq!(end, End::Whole, "{reply:.60}");
            assert_eq!(body.len(), limit);
            assert!(started.elapsed() < Duration::from_secs(2), "{reply:.60}");
        }
    }

    #[test]
    fn a_reply_to_head_has_no_body() {
        let (mut conn, _service) = open_conn(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n");
        let head = conn.read_head().expect("a head");
        let mode = Mode {
            whole: false,
            bodyless: true,
        };
        let started = Instant::now();
        assert_eq!(
            conn.read_body_with(&head, 1024, mode),
            (Vec::new(), End::Whole)
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_status_line_is_validated() {
        for bad in [
            "HTTP/2.0 200 OK",
            "HTTP/1.1 2000 OK",
            "HTTP/1.1 20 OK",
            "HTTP/1.1 2x0 OK",
            "HTP/1.1 200 OK",
            "HTTP/1.1200 OK",
        ] {
            let mut conn = conn_over(format!("{bad}\r\n\r\n").as_bytes());
            assert!(conn.read_head().is_err(), "{bad}");
        }
        for good in [
            "HTTP/1.1 200 OK",
            "HTTP/1.0 404",
            "HTTP/1.1 101 Switching Protocols",
        ] {
            let mut conn = conn_over(format!("{good}\r\n\r\n").as_bytes());
            assert!(conn.read_head().is_ok(), "{good}");
        }
    }

    #[test]
    fn a_chunk_size_is_hex_digits() {
        for bad in ["+5", "-1", "", "g", "123456789"] {
            let mut conn = conn_over(
                format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{bad}\r\nhello\r\n0\r\n\r\n").as_bytes(),
            );
            let head = conn.read_head().expect("a head");
            assert!(!conn.read_body(&head).1, "{bad:?}");
        }
    }

    #[test]
    fn a_query_value_is_encoded_as_the_reference_encodes() {
        assert_eq!(query_escape("0123456789abcdef"), "0123456789abcdef");
        assert_eq!(query_escape("a b&c=d/e+f~"), "a+b%26c%3Dd%2Fe%2Bf~");
    }

    #[test]
    fn a_name_is_escaped_as_a_path_segment() {
        assert_eq!(path_escape("work"), "work");
        assert_eq!(path_escape("a b/c?d;e,f"), "a%20b%2Fc%3Fd%3Be%2Cf");
        assert_eq!(path_escape("x$&+=:@y"), "x$&+=:@y");
        assert_eq!(path_escape("\u{e9}"), "%C3%A9");
    }
}

pub mod health;
pub use health::{health, PATTERN_VERSION};

/// Positions before the cursor have already been ruled out, even across fills.
#[doc(hidden)]
pub fn scan_header_end(bytes: &[u8], cursor: &mut usize) -> Option<usize> {
    find_new(bytes, b"\r\n\r\n", cursor)
}

fn find_new(bytes: &[u8], marker: &[u8], cursor: &mut usize) -> Option<usize> {
    while *cursor + marker.len() <= bytes.len() {
        if bytes[*cursor..].starts_with(marker) {
            return Some(*cursor);
        }
        *cursor += 1;
    }
    None
}
#[test]
fn fragmented_delimiters() {
    for marker in [b"\r\n".as_slice(), b"\r\n\r\n"] {
        let mut b = vec![b'x'; HEAD_LIMIT];
        b.extend_from_slice(marker);
        b.extend_from_slice(b"payload");
        let mut cursor = 0;
        for n in 0..HEAD_LIMIT + marker.len() {
            assert_eq!(find_new(&b[..n], marker, &mut cursor), None);
            assert_eq!(cursor, (n + 1).saturating_sub(marker.len()));
        }
        assert_eq!(find_new(&b, marker, &mut cursor), Some(HEAD_LIMIT));
    }
}

#[test]
fn fragmented_reply_keeps_next_frame_and_limits_header() {
    use std::io::Write;
    let (socket, mut peer) = UnixStream::pair().unwrap();
    let mut c = Conn {
        socket,
        ahead: Vec::new(),
        pos: 0,
        deadline: Some(Instant::now() + Duration::from_secs(3)),
    };
    let bytes = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: pomar\r\n\r\ndata";
    c.ahead.extend_from_slice(&bytes[..bytes.len() - 5]);
    peer.write_all(&bytes[bytes.len() - 5..]).unwrap();
    c.read_head().unwrap();
    assert_eq!(c.remaining(), b"data");
    c.take(4);
    c.ahead.extend(std::iter::repeat_n(b'x', HEAD_LIMIT + 1));
    c.ahead.extend_from_slice(b"\r\n\r\n");
    assert!(c.delimiter(b"\r\n\r\n").is_err());
}
pub mod relay;
