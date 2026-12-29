use super::*;
use std::os::fd::AsRawFd;
use std::sync::mpsc::{self, Receiver, SyncSender};

pub(super) struct Reply {
    frames: Vec<Value>,
    expect: Option<u64>,
    ack: SyncSender<Result<u64>>,
}

impl Reply {
    pub(super) fn parse(p: &Value) -> Result<(Self, Receiver<Result<u64>>)> {
        let expect = p
            .get("expect_seq")
            .map(|v| {
                v.as_u64()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| io::Error::other("invalid expected sequence"))
            })
            .transpose()?;
        let frames = match &p["payload"] {
            Value::Array(a) => a.clone(),
            v if v.is_object() => vec![v.clone()],
            _ => return Err(io::Error::other("invalid reply payload")),
        };
        ensure((1..=16).contains(&frames.len()), "reply frame limit")?;
        let mut bytes = 0;
        for v in &frames {
            let size = v.to_string().len() + 1;
            bytes += size;
            ensure(
                v.is_object() && size <= rpc_call::MAX_LINE && bytes <= INPUT,
                "invalid reply frame",
            )?;
        }
        let (ack, rx) = mpsc::sync_channel(1);
        Ok((
            Self {
                frames,
                expect,
                ack,
            },
            rx,
        ))
    }
}

/// Why a turn failed without the provider saying so. A closed set: nothing a
/// peer sent can appear in it.
#[derive(Debug)]
struct Fault(&'static str);
impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Fault {}
pub(super) fn fault(reason: &'static str) -> io::Error {
    io::Error::other(Fault(reason))
}
pub(super) fn reason(e: &io::Error) -> &'static str {
    if let Some(f) = e.get_ref().and_then(|e| e.downcast_ref::<Fault>()) {
        return f.0;
    }
    match e.kind() {
        io::ErrorKind::BrokenPipe
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::UnexpectedEof => "peer_eof",
        _ => "transport",
    }
}

pub(super) struct Journal<'a> {
    id: &'a str,
    sink: &'a mut dyn Write,
    pub(super) seq: u64,
    bytes: usize,
    reserved: usize,
    /// Why the provider's own failure frame could not be journaled.
    pub(super) lost: Option<&'static str>,
    /// Set when the frame that ended the turn was the provider's word on it:
    /// whether that frame was written.
    pub(super) ending: Option<bool>,
    /// When the peer last completed a frame, or else when the turn began.
    pub(super) heard: Heard,
    /// Told of the peer's requests and of replies to them.
    pub(super) prompts: Option<Box<dyn FnMut(Prompt) -> Result>>,
}
pub(super) enum Prompt {
    /// The peer sent a request, journaled as this frame.
    Asked(u64, Value),
    /// A reply to these ids is about to be written. An error refuses it.
    Writing(Vec<Value>),
    /// It was written and journaled.
    Written(Vec<Value>),
}
fn answered(frames: &[Value]) -> Vec<Value> {
    frames
        .iter()
        .filter(|f| f.get("method").is_none())
        .filter_map(|f| f.get("id").cloned())
        .collect()
}
pub(super) type Heard = std::sync::Arc<std::sync::Mutex<std::time::Instant>>;
impl<'a> Journal<'a> {
    pub(super) fn new(id: &'a str, sink: &'a mut dyn Write) -> Self {
        Self {
            id,
            sink,
            lost: None,
            ending: None,
            heard: std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now())),
            prompts: None,
            seq: 0,
            bytes: 0,
            reserved: 0,
        }
    }
    #[cfg(test)]
    pub(super) fn line_len(&self, seq: u64, dir: &str, data: &Value) -> usize {
        json!({"turn_id":self.id,"event":"turn.delta","seq":seq,"direction":dir,"data":data})
            .to_string()
            .len()
            + 1
    }
    #[cfg(test)]
    pub(super) fn preload(&mut self, bytes: usize) {
        self.bytes = bytes;
    }
    #[cfg(test)]
    pub(super) fn cost_of(&self, v: &Value) -> usize {
        self.cost(v)
    }
    fn prompt(&mut self, prompt: Prompt) -> Result {
        self.prompts.as_mut().map_or(Ok(()), |tell| tell(prompt))
    }
    fn emit(&mut self, dir: &str, data: &Value) -> Result {
        let frame = json!({"turn_id":self.id,"event":"turn.delta","seq":self.seq+1,"direction":dir,"data":data});
        let mut line = serde_json::to_vec(&frame)?;
        line.push(b'\n');
        if dir == "out" && self.reserved != 0 {
            self.reserved -= self.cost(data);
        }
        if self.bytes + self.reserved + line.len() > LIMIT {
            return Err(fault("journal_limit"));
        }
        self.sink
            .write_all(&line)
            .map_err(|_| fault("journal_write"))?;
        self.bytes += line.len();
        self.seq += 1;
        Ok(())
    }
    fn admit(&mut self, reply: &Reply) -> Result {
        ensure(
            reply.expect.is_none_or(|n| n == self.seq),
            "stale turn sequence",
        )?;
        // Reserve the whole batch before writing. Allow for sequence growth
        // if inbound deltas arrive between partial writes.
        let required: usize = reply.frames.iter().map(|v| self.cost(v)).sum();
        ensure(
            self.bytes + required <= LIMIT,
            "reply exceeds journal budget",
        )?;
        self.reserved = required;
        Ok(())
    }
    fn cost(&self, v: &Value) -> usize {
        let envelope=json!({"turn_id":self.id,"event":"turn.delta","seq":u64::MAX,"direction":"out","data":0}).to_string().len();
        envelope + v.to_string().len()
    }
}

pub(super) const LIMIT: usize = 8 * 1024 * 1024;
pub(super) const INPUT: usize = 1024 * 1024;

pub(super) fn frames(data: &[u8]) -> Result<Vec<Value>> {
    ensure(data.len() <= INPUT, "input too large")?;
    let mut frames = vec![];
    for raw in data.split(|&b| b == b'\n') {
        if raw.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        ensure(
            raw.len() < rpc_call::MAX_LINE && frames.len() < 256,
            "frame limit",
        )?;
        let v: Value =
            serde_json::from_slice(raw).map_err(|_| io::Error::other("invalid NDJSON"))?;
        ensure(v.is_object(), "object required")?;
        frames.push(v)
    }
    ensure(!frames.is_empty(), "missing frames")?;
    Ok(frames)
}

/// Whether a frame asks Codex to start a turn. One Pomar turn carries one at
/// most, so that its completion cannot leave another turn running.
fn starts(v: &Value) -> bool {
    matches!(v["method"].as_str(), Some("turn/start" | "review/start"))
}
/// Whether the requests already sent and the ones about to be hold at most one
/// start, under an id of its own: answers are told apart by id alone.
fn one_start(sent: &[Value], next: &[Value]) -> bool {
    let requests = || sent.iter().chain(next).filter(|v| v.get("method").is_some());
    let mut found = requests().filter(|v| starts(v));
    let Some(start) = found.next() else {
        return true;
    };
    let id = &start["id"];
    found.next().is_none()
        && (id.is_string() || id.is_number())
        && requests().filter(|v| v.get("id") == Some(id)).count() == 1
}
const ONE_START: &str = "one turn/start per turn, under an id of its own";
#[derive(Debug)]
pub(super) enum End {
    Id(Value),
    /// The id of an ACP `session/prompt`, whose answer must say why it stopped.
    Prompt(Value),
    Field(String, String),
}
impl End {
    pub(super) fn parse(p: &Value, frames: &[Value]) -> Result<Self> {
        ensure(one_start(&[], frames), ONE_START)?;
        if let Some(v) = p.get("until_field") {
            ensure(p.get("expect_id").is_none(), "choose one terminal selector")?;
            let (k, w) = v
                .as_str()
                .and_then(|s| s.split_once('='))
                .ok_or_else(|| io::Error::other("expected KEY=VALUE"))?;
            ensure(!k.is_empty() && !w.is_empty(), "empty selector")?;
            return Ok(Self::Field(k.into(), w.into()));
        }
        let id = p
            .get("expect_id")
            .or_else(|| frames.iter().rev().find_map(|v| v.get("id")));
        if let Some(v) = id {
            ensure(
                v.is_string() || v.is_i64() || v.is_u64(),
                "invalid expected id",
            )?;
            let prompt = frames
                .iter()
                .any(|f| f.get("id") == Some(v) && f["method"] == "session/prompt");
            return Ok(if prompt {
                Self::Prompt(v.clone())
            } else {
                Self::Id(v.clone())
            });
        }
        Ok(Self::Field("type".into(), "result".into()))
    }
    pub(super) fn terminal(&self, v: &Value) -> Option<&'static str> {
        if v.get("method").is_some() && v.get("id").is_some() {
            return None;
        }
        let matched = match self {
            Self::Id(id) | Self::Prompt(id) => {
                v.get("id") == Some(id)
                    && v.get("method").is_none()
                    && (v.get("result").is_some() || v.get("error").is_some())
            }
            Self::Field(key, value) => v.get(key).is_some_and(|x| {
                x.as_str() == Some(value.as_str()) || (!x.is_string() && x.to_string() == *value)
            }),
        };
        if matched {
            // Every field that speaks to the ending must agree that it
            // finished, and a Codex turn and an ACP prompt must each have
            // their own.
            let status = v["params"]["turn"].get("status");
            let stop = v["result"].get("stopReason");
            let finished = status.is_none_or(|s| s == "completed")
                && stop.is_none_or(|s| {
                    matches!(
                        s.as_str(),
                        Some("end_turn" | "max_tokens" | "max_turn_requests" | "refusal")
                    )
                })
                && (status.is_some() || v["method"] != "turn/completed")
                && (stop.is_some() || !matches!(self, Self::Prompt(_)));
            Some(
                if !v["error"].is_null()
                    || v["is_error"] == true
                    || v["type"] == "error"
                    || v["params"]["turn"]["status"] == "failed"
                {
                    "failed"
                } else if !finished {
                    // Neither a success nor a failure the provider reported.
                    "unfinished"
                } else {
                    "completed"
                },
            )
        } else if v["type"] == "error" || (matches!(self, Self::Field(..)) && !v["error"].is_null())
        {
            Some("failed")
        } else {
            None
        }
    }
}

/// The Codex turns this request started. Every request id sent is kept, with
/// its thread until it is answered, and each binding with the answer that made it.
#[derive(Default)]
struct Started {
    /// Claude user messages sent.
    users: usize,
    /// The method and id of every request sent, starts or not.
    requests: Vec<Value>,
    asked: Vec<(Value, Option<Value>)>,
    /// The thread, the turn and the whole answer, which carries its id.
    turns: Vec<(Value, Value, Value)>,
}
impl Started {
    /// An id used twice binds nothing, even if it was already answered.
    fn sent(&mut self, v: &Value) {
        self.users += usize::from(v["type"] == "user");
        if let Some(method) = v.get("method") {
            let mut request = json!({ "method": method });
            if let Some(id) = v.get("id") {
                request["id"] = id.clone();
            }
            self.requests.push(request);
        }
        if !starts(v) {
            return;
        }
        let id = &v["id"];
        if let Some(used) = self.asked.iter_mut().find(|(asked, _)| asked == id) {
            used.1 = None;
            self.turns.retain(|(_, _, answer)| answer["id"] != *id);
        } else {
            let thread = v["params"]["threadId"].clone();
            self.asked.push((id.clone(), Some(thread)));
        }
    }
    /// Only a clean first answer binds: no error, and no other thread. A later
    /// answer that differs in anything takes the binding away.
    fn answered(&mut self, v: &Value) {
        if v.get("method").is_some() {
            return;
        }
        let Some((id, thread)) = self
            .asked
            .iter_mut()
            .find(|(asked, _)| v.get("id") == Some(asked))
        else {
            return;
        };
        let turn = &v["result"]["turn"]["id"];
        let Some(thread) = thread.take() else {
            self.turns
                .retain(|(_, _, first)| first["id"] != *id || first == v);
            return;
        };
        // Codex reviews run on the thread supplied to them.
        let review = v["result"].get("reviewThreadId");
        if v["error"].is_null() && turn.is_string() && review.is_none_or(|r| *r == thread) {
            self.turns.push((thread, turn.clone(), v.clone()));
        }
    }
    /// Whether this is the first answer to a start and an error. Ask before
    /// `answered` records it.
    fn refused(&self, v: &Value) -> bool {
        v.get("method").is_none()
            && !v["error"].is_null()
            && self
                .asked
                .iter()
                .any(|(id, thread)| thread.is_some() && v.get("id") == Some(id))
    }
    /// Whether a terminal frame is the provider's own word on the turn this
    /// request asked for, not merely what the selector matched: a bound Codex
    /// completion, the answer to an ACP prompt, or Claude's result for its
    /// one user message.
    fn authoritative(&self, end: &End, v: &Value) -> bool {
        if v["method"] == "turn/completed" {
            return self.owns(v) == Some(true);
        }
        if !self.asked.is_empty() {
            return false;
        }
        if let End::Prompt(id) = end {
            let same = self.requests.iter().filter(|r| r.get("id") == Some(id));
            if v.get("method").is_none() && v.get("id") == Some(id) {
                return same.count() == 1;
            }
        }
        v["type"] == "result" && self.users == 1
    }
    /// Whether a `turn/completed` is for one of these turns. `None` when the
    /// request started none, so nothing can say whose it is.
    fn owns(&self, v: &Value) -> Option<bool> {
        let (thread, turn) = (&v["params"]["threadId"], &v["params"]["turn"]["id"]);
        (!self.asked.is_empty()).then(|| {
            thread.is_string()
                && self
                    .turns
                    .iter()
                    .any(|(a, b, _)| a == thread && b == turn)
        })
    }
}

// Keep incomplete lines across poll ticks. A silent peer or a blocked writer
// cannot extend the turn deadline. Never allocate a line of unbounded size.
pub(super) fn exchange(
    mut sock: UnixStream,
    input: &[Value],
    end: End,
    deadline: Instant,
    cancel: &AtomicBool,
    replies: Receiver<Reply>,
    log: &mut Journal<'_>,
) -> Result<&'static str> {
    sock.set_nonblocking(true)?;
    let mut buf = Vec::new();
    let mut pending = Vec::new();
    let mut reply: Option<Reply> = None;
    let mut initial = true;
    let mut started = Started::default();
    let (mut index, mut sent) = (0, 0);
    loop {
        if cancel.load(Ordering::Acquire) {
            return Ok("cancelled");
        }
        if Instant::now() >= deadline {
            return Ok("timed_out");
        }
        if !initial && reply.is_none() {
            if let Ok(batch) = replies.try_recv() {
                if !one_start(&started.requests, &batch.frames) {
                    let _ = batch.ack.send(Err(io::Error::other(ONE_START)));
                    continue;
                }
                if let Err(e) = log.admit(&batch) {
                    let _ = batch.ack.send(Err(e));
                    continue;
                }
                if let Err(e) = log.prompt(Prompt::Writing(answered(&batch.frames))) {
                    log.reserved = 0;
                    let _ = batch.ack.send(Err(e));
                    continue;
                }
                reply = Some(batch);
                index = 0;
            }
        }
        let input = if initial {
            input
        } else {
            reply.as_ref().map_or(&[][..], |r| r.frames.as_slice())
        };
        if index < input.len() && pending.is_empty() {
            pending = serde_json::to_vec(&input[index])?;
            pending.push(b'\n');
            if pending.len() > rpc_call::MAX_LINE {
                return Err(fault("input_frame_too_large"));
            }
        }
        let mut fd = libc::pollfd {
            fd: sock.as_raw_fd(),
            events: libc::POLLIN
                | if !pending.is_empty() {
                    libc::POLLOUT
                } else {
                    0
                },
            revents: 0,
        };
        // SAFETY: fd is live throughout this bounded poll.
        let n = unsafe {
            libc::poll(
                &mut fd,
                1,
                deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .min(100) as i32,
            )
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if n == 0 || cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            continue;
        }
        if fd.revents & libc::POLLOUT != 0 {
            match sock.write(&pending[sent..]) {
                Ok(0) => return Err(fault("peer_eof")),
                Ok(n) => {
                    sent += n;
                    if sent == pending.len() {
                        log.emit("out", &input[index])?;
                        started.sent(&input[index]);
                        // Each reply counts as soon as it is out: the harness
                        // may reuse its id before the batch finishes. Written
                        // either way; a failure to record that leaves it
                        // unknown.
                        let replied = answered(std::slice::from_ref(&input[index]));
                        if !initial && !replied.is_empty() {
                            let _ = log.prompt(Prompt::Written(replied));
                        }
                        index += 1;
                        pending.clear();
                        sent = 0;
                        if index == input.len() {
                            initial = false;
                            if let Some(batch) = reply.take() {
                                let _ = batch.ack.send(Ok(log.seq));
                            }
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e),
            }
        }
        if fd.revents & !libc::POLLOUT != 0 {
            let mut chunk = [0u8; 8192];
            let n = match sock.read(&mut chunk) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                other => other?,
            };
            if n == 0 {
                return Err(fault("peer_eof"));
            }
            for part in chunk[..n].split_inclusive(|b| *b == b'\n') {
                if buf.len() + part.len() > rpc_call::MAX_LINE {
                    return Err(fault("frame_too_large"));
                }
                buf.extend_from_slice(part);
                if buf.ends_with(b"\n") {
                    let v: Value =
                        serde_json::from_slice(&buf).map_err(|_| fault("invalid_frame"))?;
                    if !v.is_object() {
                        return Err(fault("invalid_frame"));
                    }
                    buf.clear();
                    let refused = started.refused(&v);
                    started.answered(&v);
                    let mut done = end.terminal(&v);
                    if v["method"] == "turn/completed" {
                        done = match started.owns(&v) {
                            // Its own completion ends the turn, whatever the
                            // selector names.
                            Some(true) => {
                                End::Field("method".into(), "turn/completed".into()).terminal(&v)
                            }
                            // Another thread's or turn's: keep waiting.
                            Some(false) => None,
                            None => done.map(|_| "unfinished"),
                        };
                    } else if !started.asked.is_empty() {
                        // Only the started turn speaks for itself: besides
                        // its completion, just a refusal of the start ends it.
                        // Another request's answer, good or bad, does not.
                        done = refused.then_some("refused");
                    }
                    if done.is_some() {
                        // An initial frame still unsent, or a reply partly
                        // written, makes the outcome ambiguous: fail the turn,
                        // but keep the peer's frame in the journal if it fits.
                        if initial || (reply.is_some() && (index != 0 || sent != 0)) {
                            // The reply is abandoned with the turn: drop it
                            // and its reservation so they cannot crowd out
                            // the frame being journaled.
                            drop(reply.take());
                            log.reserved = 0;
                            let _ = log.emit("in", &v);
                            return Err(fault("early_terminal_frame"));
                        }
                        if let Some(batch) = reply.take() {
                            // A reply that lost the race and wrote no bytes
                            // fails by itself, and gives back its journal
                            // reservation before the terminal frame is
                            // journaled. The terminal result stands.
                            log.reserved = 0;
                            let _ = batch.ack.send(Err(io::Error::other("turn already ended")));
                        }
                    }
                    let bound = done.is_some() && started.authoritative(&end, &v);
                    // Heard even if the journal cannot keep it.
                    *log.heard.lock().unwrap() = Instant::now();
                    let saved = log.emit("in", &v);
                    if bound {
                        log.ending = Some(saved.is_ok());
                    }
                    if saved.is_ok()
                        && done.is_none()
                        && v.get("method").is_some()
                        && v.get("id").is_some()
                    {
                        log.prompt(Prompt::Asked(log.seq, v["id"].clone()))?;
                        // A reply still queued in this batch may reach it.
                        let queued = reply.as_ref().map_or(&[][..], |r| &r.frames[index..]);
                        if answered(queued).contains(&v["id"]) {
                            log.prompt(Prompt::Writing(vec![v["id"].clone()]))?;
                        }
                    }
                    if let Err(e) = saved {
                        // The provider has already said the turn failed: that
                        // stands, and the journal's failure travels beside it.
                        if !matches!(done, Some("failed" | "refused")) {
                            return Err(e);
                        }
                        log.lost = Some(reason(&e));
                    }
                    if let Some(done) = done {
                        return Ok(done);
                    }
                }
            }
        }
    }
}

#[test]
fn journal_budget_is_shared() -> Result {
    let mut buf = Vec::new();
    let mut log = Journal::new("test", &mut buf);
    let (batch, _) = Reply::parse(&json!({"payload":[{},{}]}))?;
    log.bytes = LIMIT - 1;
    assert!(log.admit(&batch).is_err());
    log.bytes = LIMIT - 2 * log.cost(&json!({}));
    log.admit(&batch)?;
    assert!(log.emit("in", &json!({})).is_err());
    log.emit("out", &json!({}))?;
    log.emit("out", &json!({}))?;
    assert_eq!(log.reserved, 0);
    assert!(log.bytes <= LIMIT);
    Ok(())
}

#[test]
fn a_contradicted_start_binds_no_turn() {
    let start = json!({"id":2,"method":"turn/start","params":{"threadId":"t"}});
    let answer = |turn: &str| json!({"id":2,"result":{"turn":{"id":turn}}});
    let completed = |turn: &str| json!({"params":{"threadId":"t","turn":{"id":turn}}});
    let mut failed = Started::default();
    failed.sent(&start);
    failed.answered(&json!({"id":2,"error":{},"result":{"turn":{"id":"u"}}}));
    failed.answered(&answer("u"));
    assert_eq!(failed.owns(&completed("u")), Some(false));
    let mut reused = Started::default();
    reused.sent(&start);
    reused.answered(&answer("u"));
    assert_eq!(reused.owns(&completed("u")), Some(true));
    reused.sent(&start);
    reused.answered(&answer("w"));
    for turn in ["u", "w"] {
        assert_eq!(reused.owns(&completed(turn)), Some(false));
    }
    let mut answered_twice = Started::default();
    answered_twice.sent(&start);
    answered_twice.answered(&answer("u"));
    answered_twice.answered(&answer("u"));
    assert_eq!(answered_twice.owns(&completed("u")), Some(true));
    answered_twice.answered(&answer("w"));
    for turn in ["u", "w"] {
        assert_eq!(answered_twice.owns(&completed(turn)), Some(false));
    }
    // Any other difference contradicts the first answer just as much.
    for second in [
        json!({"id":2,"result":{"turn":{"id":"u"},"reviewThreadId":"b"}}),
        json!({"id":2,"error":{},"result":{"turn":{"id":"u"}}}),
        json!({"id":2,"result":{}}),
    ] {
        let mut contradicted = Started::default();
        contradicted.sent(&start);
        contradicted.answered(&answer("u"));
        contradicted.answered(&second);
        assert_eq!(contradicted.owns(&completed("u")), Some(false));
    }
}
