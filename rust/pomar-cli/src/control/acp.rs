//! A single ACP client attached to a single retained RPC incarnation.
//! Only the daemon owns the guest stream. Neither prompts nor callbacks go to stderr.
use super::*;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
mod claude;
mod codex;
const MAX: usize = rpc_call::MAX_LINE;
/// The seat agents `acp-bridge` serves: agy speaks ACP itself, the others are translated.
pub(crate) const AGENTS: [&str; 3] = ["agy", "claude", "codex"];
const DIRTY: &str = "workspace has uncommitted changes; inspect diff or recreate seat";
const STOPPED: &str = "seat stopped; start it or enable --auto-wake";
const RESTART: &str = "seat requires restart";
const UNCONFIRMED: &str = "turn start unconfirmed; the turn may still be running";
const CANCEL: &str = "cancellation unconfirmed; inspect seat status";
const UNRECORDED: &str = "turn answered but not recorded; inspect seat status";
const BAD: &str = "invalid ACP or daemon frame";
fn bad() -> io::Error {
    io::Error::other(BAD)
}

#[derive(Default)]
struct Options {
    seat: String,
    cred: Option<String>,
    wake: bool,
    park: bool,
    dirty: bool,
    timeout: Option<u64>,
    // The only incarnation a supervising caller allows; never wakes another.
    incarnation: Option<String>,
}
fn parse(mut args: &[&str]) -> Result<(Options, PathBuf)> {
    let mut opts = Options::default();
    let mut seen = BTreeSet::new();
    let (mut venue, mut socket) = (None, None);
    while let Some((&key, tail)) = args.split_first() {
        ensure(seen.insert(key), "duplicate bridge option")?;
        args = tail;
        match key {
            "--auto-wake" => opts.wake = true,
            "--park-on-exit" => opts.park = true,
            _ => {
                let (&val, rest) = args.split_first().ok_or_else(bad)?;
                args = rest;
                match key {
                    "--seat" => {
                        persistent::name(val)?;
                        opts.seat = val.into()
                    }
                    "--socket" => socket = Some(PathBuf::from(val)),
                    "--venue" => venue = Some(PathBuf::from(val)),
                    "--cred" if valid(val) => opts.cred = Some(val.into()),
                    "--incarnation" if valid(val) => opts.incarnation = Some(val.into()),
                    "--work-policy" if matches!(val, "verify-clean" | "allow-dirty") => {
                        opts.dirty = val == "allow-dirty"
                    }
                    "--turn-timeout-ms" => {
                        opts.timeout = Some(
                            val.parse()
                                .ok()
                                .filter(|n| (1..=86400000).contains(n))
                                .ok_or_else(bad)?,
                        )
                    }
                    _ => return Err(io::Error::other("invalid bridge option")),
                }
            }
        }
    }
    ensure(!opts.seat.is_empty(), "--seat NAME required")?;
    let path = socket
        .or_else(|| venue.map(|v| v.join("pomar.sock")))
        .or_else(|| env::var_os("POMAR_SOCKET").map(PathBuf::from))
        .or_else(|| env::var_os("POMAR_VENUE").map(|v| PathBuf::from(v).join("pomar.sock")))
        .ok_or_else(|| io::Error::other("set --socket or --venue"))?;
    Ok((opts, path))
}

fn frame(input: &mut impl BufRead, cap: usize) -> Result<Option<Value>> {
    let mut b = vec![];
    if input.take((cap + 1) as u64).read_until(b'\n', &mut b)? == 0 {
        return Ok(None);
    }
    ensure(b.len() <= cap && b.ends_with(b"\n"), BAD)?;
    let v: Value = serde_json::from_slice(&b).map_err(|_| bad())?;
    ensure(v.is_object(), BAD)?;
    Ok(Some(v))
}
fn id(v: &Value) -> bool {
    v.is_i64() || v.is_u64() || v.is_string()
}
fn response(v: &Value) -> bool {
    v.get("method").is_none()
        && id(&v["id"])
        && (v.get("result").is_some() ^ v.get("error").is_some())
}
fn error(i: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":i,"error":{"code":code,"message":message}})
}
fn cancelled(v: &Value, request: &Value) -> bool {
    match v["method"].as_str() {
        Some("session/cancel") => {
            request["method"] == "session/prompt"
                && v["params"]["sessionId"] == request["params"]["sessionId"]
        }
        Some("$/cancelRequest") => v["params"]["id"] == request["id"],
        _ => false,
    }
}
fn constrain(v: &mut Value) -> Result {
    let method = field(v, "method")?.to_owned();
    if method == "initialize" && v["params"].is_object() {
        // Host file and terminal callbacks would bypass the VM's share policy.
        if let Some(m) = v["params"]["clientCapabilities"].as_object_mut() {
            m.remove("fs");
            m.remove("terminal");
        }
    }
    if matches!(
        method.as_str(),
        "session/new" | "session/load" | "session/resume" | "session/fork"
    ) {
        ensure(v.get("params").is_none_or(Value::is_object), BAD)?;
        ensure(
            v["params"]
                .get("mcpServers")
                .is_none_or(|a| a.as_array().is_some_and(Vec::is_empty)),
            "external MCP servers unavailable",
        )?;
        v["params"]["cwd"] = json!("/work");
    }
    Ok(())
}

type Dial = Arc<dyn Fn() -> Result<UnixStream> + Send + Sync>;
struct Bridge {
    opts: Options,
    dial: Dial,
    inc: Option<String>,
    checked: bool,
    // Set when a turn.start outcome could not be confirmed. A fresh request
    // could repeat a turn the daemon already accepted, so refuse them all.
    unconfirmed: bool,
    // Set for a seat whose guest speaks something other than ACP.
    adapter: Option<Box<dyn Adapter>>,
}
/// Translates between ACP and a guest's own protocol.
trait Adapter: Send {
    /// What a client request becomes: an answer, or the fields of one turn.
    fn request(&mut self, q: &Value) -> Result<claude::Request>;
    /// One frame from the guest during the turn for ACP id `key`.
    fn inbound(&mut self, v: &Value, key: &Value) -> Result<Vec<claude::Out>>;
    /// Whether this answers a request of ours that is no longer open.
    fn late(&self, v: &Value) -> bool;
    /// The client's answer to a permission request; None if it came too late.
    fn answer(&mut self, v: &Value) -> Result<Option<Value>>;
}
#[derive(Debug)]
enum Started {
    Turn(String),
    // Answered by the bridge; nothing reached the guest.
    Local(Value),
}
enum Event {
    Input(Result<Option<Value>>),
    Journal(Result<Value>),
}
fn pump(mut input: impl BufRead, tx: SyncSender<Event>) {
    loop {
        let x = frame(&mut input, MAX);
        let end = !matches!(x, Ok(Some(_)));
        if tx.send(Event::Input(x)).is_err() || end {
            return;
        }
    }
}

impl Bridge {
    fn open(&self, method: &str, params: Value, timeout: u64) -> Result<BufReader<UnixStream>> {
        let mut sock = (self.dial)()?;
        sock.set_write_timeout(Some(Duration::from_secs(5)))?;
        sock.set_read_timeout(Some(Duration::from_secs(timeout)))?;
        write_line(&mut sock, &json!({"method":method,"params":params}))?;
        Ok(BufReader::new(sock))
    }
    fn call(&self, method: &str, params: Value) -> Result<Value> {
        let secs = match method {
            "seat.wake" => 315,
            "seat.diff" => 55,
            "turn.cancel" | "seat.park" => 105,
            _ => 10,
        };
        let mut reader = self.open(method, params, secs)?;
        let v = frame(
            &mut reader,
            if method == "seat.diff" {
                17 << 20
            } else {
                4 << 20
            },
        )?
        .ok_or_else(bad)?;
        ensure(v.get("error").is_none(), "daemon rejected request")?;
        Ok(v)
    }
    fn pin(&self) -> Value {
        let mut p = json!({"name":self.opts.seat});
        if let Some(i) = &self.inc {
            p["incarnation"] = json!(i)
        }
        p
    }
    fn admit(&mut self, method: &str) -> Result {
        if self.inc.is_none() {
            ensure(
                self.call("venue.status", json!({}))?["rpc_only"] == true,
                "RPC-only venue required",
            )?;
        }
        let mut row = self.call("seat.status", self.pin())?;
        ensure(row["requires_restart"] != true, RESTART)?;
        if row["phase"] == "stopped" {
            ensure(
                self.opts.wake && self.inc.is_none() && self.opts.incarnation.is_none(),
                STOPPED,
            )?;
            let mut p = self.pin();
            p["mode"] = json!("rpc");
            if let Some(c) = &self.opts.cred {
                p["cred"] = json!(c)
            }
            let woke = self.call("seat.wake", p)?;
            self.inc = Some(field(&woke, "incarnation")?.into());
            row = self.call("seat.status", self.pin())?;
        }
        ensure(row["requires_restart"] != true, RESTART)?;
        ensure(
            row["id"] == self.opts.seat
                && row["phase"] == "running"
                && row["mode"] == "rpc"
                && self
                    .opts
                    .cred
                    .as_ref()
                    .is_none_or(|c| row["credential"] == *c)
                && self.inc.as_ref().is_none_or(|i| row["incarnation"] == *i)
                && (self.opts.incarnation.as_ref()).is_none_or(|i| row["incarnation"] == *i),
            "running pinned RPC seat required",
        )?;
        self.inc = Some(field(&row, "incarnation")?.into());
        if self.adapter.is_none() {
            self.adapter = match row["agent"].as_str() {
                Some("claude") => Some(Box::<claude::Claude>::default()),
                Some("codex") => Some(Box::<codex::Codex>::default()),
                _ => None,
            };
        }
        if !self.opts.dirty
            && (!self.checked
                || matches!(
                    method,
                    "initialize"
                        | "session/new"
                        | "session/load"
                        | "session/fork"
                        | "session/resume"
                ))
        {
            self.checked = false;
            let diff = self.call("seat.diff", self.pin())?;
            ensure(diff["patch_hex"] == "", DIRTY)?;
            self.checked = true;
        }
        Ok(())
    }
    fn start(&mut self, v: &Value) -> Result<Started> {
        ensure(!self.unconfirmed, UNCONFIRMED)?;
        let method = field(v, "method")?;
        self.admit(method)?;
        ensure(!owner::stopping(), "bridge stopping")?;
        let mut p =
            json!({"seat":self.opts.seat,"incarnation":self.inc,"expect_id":v["id"],"payload":v});
        if let Some(c) = &mut self.adapter {
            match c.request(v)? {
                claude::Request::Local(answer) => return Ok(Started::Local(answer)),
                claude::Request::Turn(mut turn) => {
                    turn["seat"] = json!(self.opts.seat);
                    turn["incarnation"] = json!(self.inc);
                    p = turn
                }
            }
        }
        if method == "session/prompt" {
            if let Some(ms) = self.opts.timeout {
                p["timeout_ms"] = json!(ms)
            }
        } else {
            let limit = self.call("daemon.status", json!({}))?["max_turn_ms"]
                .as_u64()
                .ok_or_else(bad)?;
            p["timeout_ms"] = json!(limit.min(60000));
        }
        // The daemon starts the turn before it answers. Name the request so a lost
        // or late acknowledgement can be reconciled: the same key returns the
        // original turn instead of starting another.
        p["idempotency_key"] = json!(persistent::random("acp")?);
        let mut last = None;
        for _ in 0..3 {
            match self.call("turn.start", p.clone()) {
                Ok(t) => {
                    ensure(
                        t["incarnation"] == self.inc.as_deref().unwrap()
                            && t["seat"] == self.opts.seat,
                        BAD,
                    )?;
                    return Ok(Started::Turn(field(&t, "turn_id")?.into()));
                }
                // A deliberate rejection started nothing.
                Err(e) if e.to_string() == "daemon rejected request" => return Err(e),
                Err(e) => last = Some(e),
            }
        }
        let _ = last;
        self.unconfirmed = true;
        Err(io::Error::other(UNCONFIRMED))
    }
    fn subscribe(&self, turn: &str, tx: SyncSender<Event>) -> Result {
        let mut r = self.open(
            "turn.subscribe",
            json!({"turn_id":turn,"from_seq":1}),
            86600,
        )?;
        thread::Builder::new().spawn(move || loop {
            let x = frame(&mut r, MAX * 2).and_then(|v| v.ok_or_else(bad));
            let last = !matches!(&x,Ok(v) if v["event"]=="turn.delta");
            if tx.send(Event::Journal(x)).is_err() || last {
                return;
            }
        })?;
        Ok(())
    }
    fn cancel(&self, t: &str) -> Result {
        let v = self
            .call("turn.cancel", json!({"turn_id":t}))
            .map_err(|_| io::Error::other(CANCEL))?;
        ensure(stopped(&v, t, self.inc.as_deref().unwrap()), CANCEL)
    }
}

/// Whether a `turn.cancel` answer confirms this turn's machine stopped. That
/// confirms the cancel, whatever the provider had established before it.
fn stopped(v: &Value, turn: &str, inc: &str) -> bool {
    v["turn_id"] == turn && v["incarnation"] == inc && v["teardown"] == "stopped"
}

#[test]
fn a_confirmed_stop_confirms_a_cancel() {
    let answer = |status: &str, teardown: &str| json!({"turn_id":"t","incarnation":"i","status":status,"teardown":teardown});
    for status in ["cancelled", "timed_out", "completed", "failed"] {
        assert!(stopped(&answer(status, "stopped"), "t", "i"));
        assert!(!stopped(&answer(status, "uncertain"), "t", "i"));
    }
    assert!(!stopped(&answer("cancelled", "stopped"), "other", "i"));
    assert!(!stopped(&answer("cancelled", "stopped"), "t", "other"));
}

type Emit<'a> = dyn FnMut(&Value) -> Result + 'a;
fn next(rx: &Receiver<Event>) -> Result<Event> {
    loop {
        if owner::stopping() {
            return Ok(Event::Input(Ok(None)));
        }
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(e) => return Ok(e),
            Err(RecvTimeoutError::Timeout) => continue,
            _ => return Err(bad()),
        }
    }
}
enum End {
    Terminal(Value),
    Cancel(bool),
}
impl Bridge {
    // The request id names what is answered; the journal may have moved since
    // it arrived, so the receipt only has to come after `after`.
    fn reply(&self, t: &str, payload: Value, after: Option<u64>) -> Result {
        let ack = self.call("turn.reply", json!({"turn_id":t,"payload":payload}))?;
        ensure(
            ack["turn_id"] == t && after.is_none_or(|s| ack["seq"].as_u64() > Some(s)),
            BAD,
        )
    }
    fn stream(
        &mut self,
        t: &str,
        q: &Value,
        rx: &Receiver<Event>,
        tx: &SyncSender<Event>,
        emit: &mut Emit,
    ) -> Result<End> {
        self.subscribe(t, tx.clone())?;
        let mut pending: Vec<(Value, u64)> = vec![];
        let mut done = None;
        let mut seq = 0u64;
        loop {
            match next(rx)? {
                Event::Input(x) => {
                    let Some(v) = x? else {
                        return Ok(End::Cancel(false));
                    };
                    ensure(v["jsonrpc"] == "2.0", BAD)?;
                    if cancelled(&v, q) {
                        return Ok(End::Cancel(true));
                    }
                    if response(&v) {
                        if let Some(c) = &mut self.adapter {
                            // The guest matches answers by request id, and may emit
                            // other frames while it waits, so no sequence fence.
                            if let Some(answer) = c.answer(&v)? {
                                pending.retain(|(key, _)| key != &v["id"]);
                                self.reply(t, answer, None)?;
                            }
                            continue;
                        }
                        let pos = pending
                            .iter()
                            .position(|(key, _)| key == &v["id"])
                            .ok_or_else(bad)?;
                        let (_, s) = pending.remove(pos);
                        self.reply(t, v, Some(s))?;
                    } else if v.get("method").is_some() && id(&v["id"]) {
                        emit(&error(&v["id"], -32002, "another request is active"))?;
                    }
                }
                Event::Journal(event) => {
                    let e = event?;
                    seq += 1;
                    ensure(e["turn_id"] == t && e["seq"] == seq, BAD)?;
                    if e["event"] != "turn.delta" {
                        ensure(
                            e["incarnation"] == self.inc.as_deref().unwrap()
                                && e["seat"] == self.opts.seat,
                            BAD,
                        )?;
                        let terminal = match e["event"].as_str() {
                            Some("turn.completed") => {
                                done.unwrap_or_else(|| error(&q["id"], -32001, "guest turn failed"))
                            }
                            // The daemon can fail a turn the guest answered, such as
                            // when its journal did not sync. An unfinished one is the
                            // guest's own word, a cancelled stop included.
                            Some("turn.failed") => match done {
                                Some(answer)
                                    if answer.get("error").is_some()
                                        || e["reason"] == "unfinished_turn" =>
                                {
                                    answer
                                }
                                Some(_) => error(&q["id"], -32001, UNRECORDED),
                                None => error(&q["id"], -32001, "guest turn failed"),
                            },
                            Some("turn.cancelled" | "turn.timed_out") => {
                                if e["teardown"] == "stopped" {
                                    error(
                                        &q["id"],
                                        -32003,
                                        "turn cancelled or timed out, seat stopped",
                                    )
                                } else {
                                    error(&q["id"], -32004, CANCEL)
                                }
                            }
                            _ => return Err(bad()),
                        };
                        return Ok(End::Terminal(terminal));
                    }
                    if e["direction"] == "out" {
                        continue;
                    }
                    let v = &e["data"];
                    ensure(e["direction"] == "in", BAD)?;
                    if let Some(c) = &mut self.adapter {
                        // Frames that trail the result carry nothing the client needs.
                        if done.is_some() {
                            continue;
                        }
                        for out in c.inbound(v, &q["id"])? {
                            match out {
                                claude::Out::Update(u) => emit(&u)?,
                                claude::Out::Ask(key, request) => {
                                    pending.push((json!(key), seq));
                                    emit(&request)?;
                                }
                                claude::Out::Withdraw(key) => pending.retain(|(k, _)| *k != key),
                                claude::Out::Refuse(frame) => self.reply(t, frame, None)?,
                                claude::Out::Done(answer) => done = Some(answer),
                            }
                        }
                        continue;
                    }
                    ensure(v["jsonrpc"] == "2.0" && done.is_none(), BAD)?;
                    if response(v) {
                        ensure(v["id"] == q["id"] && pending.is_empty(), BAD)?;
                        // Wait for the terminal record before letting the client start another turn.
                        done = Some(v.clone());
                        continue;
                    }
                    let method = field(v, "method")?;
                    if let Some(key) = v.get("id") {
                        ensure(
                            id(key) && pending.len() < 16 && !pending.iter().any(|(k, _)| k == key),
                            BAD,
                        )?;
                        if method.starts_with("fs/") || method.starts_with("terminal/") {
                            let denied = error(key, -32601, "host capability disabled");
                            self.reply(t, denied, Some(seq))?;
                            continue;
                        }
                        pending.push((key.clone(), seq));
                    }
                    emit(v)?;
                }
            }
        }
    }
    fn run(&mut self, rx: Receiver<Event>, tx: SyncSender<Event>, emit: &mut Emit) -> Result {
        loop {
            let Event::Input(event) = next(&rx)? else {
                return Err(bad());
            };
            let mut q = match event {
                Ok(Some(q)) => q,
                Ok(None) => {
                    if self.opts.park && self.inc.is_some() {
                        let row = self.call("seat.park", self.pin())?;
                        let ours = row["phase"] == "stopped"
                            && row["incarnation"] == self.inc.as_deref().unwrap();
                        ensure(!(ours && row["clean"] == false), "seat stopped unclean")?;
                        ensure(ours && row["clean"] == true, "park unconfirmed")?;
                    }
                    return Ok(());
                }
                Err(_) => {
                    emit(&error(&Value::Null, -32700, "invalid or oversized input"))?;
                    return Err(bad());
                }
            };
            // A permission answered after its turn ended.
            if response(&q) && self.adapter.as_ref().is_some_and(|c| c.late(&q)) {
                continue;
            }
            if q["jsonrpc"] != "2.0"
                || !q["method"].is_string()
                || q.get("id").is_some_and(|k| !id(k))
            {
                emit(&error(&Value::Null, -32600, "invalid JSON-RPC request"))?;
                continue;
            }
            if q.get("id").is_none() {
                continue;
            }
            let key = q["id"].clone();
            if constrain(&mut q).is_err() {
                emit(&error(&key, -32602, "unsupported session parameters"))?;
                continue;
            }
            let t = match self.start(&q) {
                Ok(Started::Turn(t)) => t,
                Ok(Started::Local(answer)) => {
                    emit(&answer)?;
                    continue;
                }
                Err(e) => {
                    let s = e.to_string();
                    let message = match s.as_str() {
                        DIRTY
                        | STOPPED
                        | RESTART
                        | UNCONFIRMED
                        | "RPC-only venue required"
                        | "running pinned RPC seat required" => &s,
                        _ => "cannot start pinned turn; check daemon and seat",
                    };
                    emit(&error(&key, -32001, message))?;
                    continue;
                }
            };
            match self.stream(&t, &q, &rx, &tx, emit) {
                Ok(End::Terminal(v)) => emit(&v)?,
                end => {
                    // All active exits (including broken pipes and invalid replies)
                    // cancel only the turn we own. Never stop a successor by name.
                    if self.cancel(&t).is_err() {
                        let _ = emit(&error(&key, -32004, CANCEL));
                        return Err(io::Error::other(CANCEL));
                    }
                    match end {
                        Ok(End::Cancel(true)) if q["method"] == "session/prompt" => emit(
                            &json!({"jsonrpc":"2.0","id":key,"result":{"stopReason":"cancelled"}}),
                        )?,
                        Ok(End::Cancel(true)) => emit(&error(&key, -32800, "request cancelled"))?,
                        Err(_) => {
                            emit(&error(&key, -32005, "ACP stream failed; turn cancelled"))?;
                            return Err(bad());
                        }
                        _ => (),
                    }
                    return Ok(());
                }
            }
        }
    }
}

pub(crate) fn command(args: &[&str]) -> Result {
    let (opts, path) = parse(args)?;
    owner::signals();
    let dial = Arc::new(move || {
        endpoint(&path)?;
        pomar_local::dial(&path, pomar_local::effective_uid()).map_err(io::Error::other)
    });
    let mut bridge = Bridge {
        opts,
        dial,
        inc: None,
        checked: false,
        unconfirmed: false,
        adapter: None,
    };
    let (tx, rx) = mpsc::sync_channel(8);
    let input = tx.clone();
    thread::Builder::new().spawn(move || pump(io::stdin().lock(), input))?;
    // Bound downstream backpressure so a stalled client cannot keep a turn alive.
    let (out, reader) = mpsc::sync_channel::<Value>(1);
    let (ack, flushed) = mpsc::sync_channel(1);
    thread::Builder::new().spawn(move || {
        for v in reader {
            let mut stdout = io::stdout().lock();
            if write_line(&mut stdout, &v)
                .and_then(|_| stdout.flush())
                .is_err()
                || ack.send(()).is_err()
            {
                break;
            }
        }
    })?;
    bridge.run(rx, tx, &mut |v| {
        out.try_send(v.clone()).map_err(|_| bad())?;
        flushed
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| bad())
    })
}

#[cfg(test)]
mod tests;
