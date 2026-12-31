//! Local control only. VM ownership stays in the detached seat processes.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    env,
    io::{BufRead, BufReader},
    os::unix::{
        fs::{FileTypeExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
};
pub(crate) mod acp;
mod client;
mod orchard;
mod incident;
mod retention;
#[cfg(feature = "qualification-rendezvous")]
mod rendezvous;
mod wire;
pub(crate) use client::cli;

const HISTORY: usize = 128;
// Open requests tracked per turn; more than this are not announced.
const PROMPTS: usize = 32;
const SNAPSHOT_TRIES: usize = 8;
const MAX_EVENTS: usize = 256;
/// How long a turn that lost its connection watches its machine. An owner whose
/// machine died takes a moment to exit, and only then does the seat say so.
const LOSS_WATCH: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 5000 });

/// A watch that ends unable to read the seat for this long does not know how
/// the machine fared. The watch samples, and measures from the first read that
/// failed, so a hold of about this long at the end can still go uncounted.
const BLIND_END: Duration = Duration::from_millis(if cfg!(test) { 60 } else { 1000 });

#[derive(Default)]
struct State {
    turns: VecDeque<Value>,
    events: VecDeque<Value>,
    // The highest event sequence in an index known to be on disk. `persist`
    // holds the state by shared reference, hence the cell.
    durable: std::cell::Cell<u64>,
    // Names this run of sequence numbers; kept as long as the index is.
    generation: String,
    orchard_instance: String,
    // The last harness state each seat's events announced, for the snapshot.
    harness: BTreeMap<String, Value>,
    busy: BTreeSet<String>,
    waking: BTreeSet<String>,
    wake_epoch: u64,
    starting: BTreeMap<String, Value>,
    last: BTreeMap<String, Instant>,
    replies: BTreeMap<String, std::sync::mpsc::SyncSender<wire::Reply>>,
    cancels: BTreeMap<String, Arc<AtomicBool>>,
    // For running turns only: ages are computed here, so readers compare no
    // clocks, and nothing is persisted.
    heard: BTreeMap<String, wire::Heard>,
    blocked: BTreeMap<String, String>,
    // Refused destinations already announced, by incarnation. Not persisted.
    refused: BTreeSet<(String, String)>,
    // Incarnations seen running and not yet read after stopping.
    watched: BTreeSet<String>,
    // Incarnations already announced as `seat.uncertain`. Not persisted.
    uncertain: BTreeSet<String>,
    incidents: retention::Store,
    turn_sessions: BTreeMap<String,String>,
}
/// A turn's open requests, held by its worker: ids are payload. Bounded in
/// number, and each id to a digest.
#[derive(Default)]
struct Asked {
    ids: Vec<(u64, [u8; 32])>,
    overflowed: bool,
}
fn digest(id: &Value) -> [u8; 32] {
    Sha256::digest(id.to_string()).into()
}
struct Hub {
    #[cfg(test)]
    test_rpc: Mutex<Option<UnixStream>>,
    #[cfg(test)]
    test_unsynced_journal: AtomicBool,
    #[cfg(test)]
    test_unsynced_home: AtomicBool,
    // Events to publish between a snapshot's two reads.
    #[cfg(test)]
    test_snapshot_events: std::sync::atomic::AtomicU32,
    home: PathBuf,
    ttl: u64,
    max: usize,
    deadline: u64,
    state: Mutex<State>,
    stopping: AtomicBool,
}

/// The turn's status, and for a failed turn whose word that is: the provider's
/// (`provider_error`) or the first thing that went wrong on the way to it.
fn verdict(
    outcome: Result<&'static str>,
    journal_synced: bool,
) -> (&'static str, Option<&'static str>) {
    match outcome {
        Ok(status @ ("timed_out" | "cancelled")) => (status, None),
        Ok("failed") => ("failed", Some("provider_error")),
        // No turn ran, so this is not the provider's verdict on one.
        Ok("refused") => ("failed", Some("start_refused")),
        Ok("unfinished") => ("failed", Some("unfinished_turn")),
        Ok(status) if journal_synced => (status, None),
        Ok(_) => ("failed", Some("journal_sync")),
        Err(e) => ("failed", Some(wire::reason(&e))),
    }
}
/// A turn's verdict, what its journal is missing, and whether the incarnation
/// can be trusted to take another turn.
fn settle(
    outcome: Result<&'static str>,
    lost: Option<&'static str>,
    journal_synced: bool,
) -> (
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    bool,
) {
    // A journal that is short or unsynced cannot vouch for what the seat did.
    let ambiguous = outcome.is_err()
        || lost.is_some()
        || !journal_synced
        || matches!(outcome, Ok("cancelled" | "timed_out"));
    let (status, reason) = verdict(outcome, journal_synced);
    let unsynced =
        !journal_synced && matches!(reason, Some("provider_error" | "start_refused"));
    let journal_error = lost.or(unsynced.then_some("journal_sync"));
    (status, reason, journal_error, ambiguous)
}
/// Whether this incarnation is found uncertain: its owner gone without saying
/// the machine stopped. A stopped, replaced or unreadable seat, or one still
/// running when the watch ends, shows nothing of the kind. Nor does anything
/// seen after it ends, so the watch never waits for a held venue. None when it
/// never read the seat, or could not for the last part of the watch: then
/// nothing is known either way.
fn machine_uncertain(name: &str, inc: &str) -> Option<bool> {
    let start = Instant::now();
    let mut looked = false;
    let mut blind: Option<Instant> = None;
    loop {
        let seen = persistent::try_open().and_then(|v| persistent::current(&v, name));
        if start.elapsed() >= LOSS_WATCH {
            let blind = blind.is_some_and(|since| since.elapsed() >= BLIND_END);
            return (looked && !blind).then_some(false);
        }
        if seen.is_err() {
            blind.get_or_insert_with(Instant::now);
        }
        if let Ok((_, row)) = seen {
            looked = true;
            blind = None;
            if row["incarnation"] != inc || row["phase"] == "stopped" {
                return Some(false);
            }
            if row["phase"] == "uncertain" {
                return Some(true);
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
}
fn active(t: &Value) -> bool {
    t["status"] == "running"
}
fn summary(t: &Value) -> Value {
    let mut s = t.clone();
    let o = s.as_object_mut().unwrap();
    o.remove("key_hash");
    o.remove(incident::FACTS);
    o.remove("prompts");
    s
}
fn num(v: &Value, k: &str, default: u64, max: u64) -> Result<u64> {
    match v.get(k) {
        None => Ok(default),
        Some(x) => x
            .as_u64()
            .filter(|n| *n <= max)
            .ok_or_else(|| io::Error::other("invalid numeric option")),
    }
}
fn write_line(out: &mut impl Write, v: &Value) -> Result {
    let mut bytes = serde_json::to_vec(v)?;
    bytes.push(b'\n');
    out.write_all(&bytes)
}

fn seats() -> Result<Vec<Value>> {
    let v = persistent::open()?;
    let mut rows = vec![];
    for entry in v.root.join("ledger").read_dir()? {
        if let Some(id) = entry?.file_name().to_string_lossy().strip_prefix("seat-") {
            rows.push(persistent::current(&v, id)?.1);
        }
    }
    rows.sort_by_key(|r| r["id"].to_string());
    Ok(rows)
}

impl State {
    fn write_index(&self,out:&mut impl io::Write)->Result {
        out.write_all(b"{\"blocked\":")?;
        serde_json::to_writer(&mut *out,&self.blocked)?;
        out.write_all(b",\"events\":")?;
        serde_json::to_writer(&mut *out,&self.events)?;
        out.write_all(b",\"generation\":")?;
        serde_json::to_writer(&mut *out,&self.generation)?;
        out.write_all(b",\"harness\":")?;
        serde_json::to_writer(&mut *out,&self.harness)?;
        out.write_all(b",\"incidents\":")?;
        self.incidents.write_snapshot(out)?;
        out.write_all(b",\"turns\":")?;
        serde_json::to_writer(&mut *out,&self.turns)?;
        out.write_all(b"}")
    }

    fn find(&self, id: &str) -> Result<&Value> {
        self.turns
            .iter()
            .find(|t| t["turn_id"] == id)
            .ok_or_else(|| io::Error::other("unknown turn"))
    }
    fn note_harness(&mut self, kind: &str, name: &str, inc: &Value) {
        let state = kind.strip_prefix("harness.");
        if let Some(state) = state.filter(|s| !s.starts_with("prompt_")) {
            self.harness
                .insert(name.into(), json!({"incarnation":inc,"state":state}));
        }
    }
    fn event(&mut self, kind: &str, name: &str, inc: &Value, turn: &Value) {
        self.note_harness(kind, name, inc);
        let seq = self
            .events
            .back()
            .and_then(|v| v["seq"].as_u64())
            .unwrap_or(0)
            + 1;
        self.events.push_back(
            json!({"event":kind,"seat":name,"incarnation":inc,"turn_id":turn,"seq":seq,"at_ms":retention::now_ms()}),
        );
        if self.events.len() > MAX_EVENTS {
            self.events.pop_front();
        }
    }
    /// Announces each seat of `lost` that is still uncertain. The rows were read
    /// without the state lock, so a call may have recovered one since: each is
    /// read again under it. A held venue leaves the seat for the next look.
    fn announce_uncertain(&mut self, lost: Vec<(String, String)>) -> bool {
        let mut published = false;
        for (name, inc) in lost {
            // A turn or call holding the seat reports what it finds itself.
            if self.busy.contains(&name) || self.uncertain.contains(&inc) {
                continue;
            }
            let still = persistent::try_open()
                .and_then(|v| persistent::current(&v, &name))
                .is_ok_and(|(_, r)| r["incarnation"] == *inc && r["phase"] == "uncertain");
            if still {
                self.event("seat.uncertain", &name, &json!(inc), &Value::Null);
                self.uncertain.insert(inc);
                published = true;
            }
        }
        published
    }
    /// A prompt event names the journal frame of the request, never its id.
    fn prompt(&mut self, kind: &str, turn: &Value, frame: &Value) {
        let Some(t) = self.turns.iter().find(|t| t["turn_id"] == *turn) else {
            return;
        };
        let (seat, inc) = (t["seat"].clone(), t["incarnation"].clone());
        self.event(kind, seat.as_str().unwrap_or(""), &inc, turn);
        if let Some(e) = self.events.back_mut() {
            e["frame"] = frame.clone();
        }
    }
    /// Closes what a turn leaves open. `unknown` where a reply may have left.
    fn close_prompts(&mut self, turn: &Value) {
        let open = self
            .turns
            .iter_mut()
            .find(|t| t["turn_id"] == *turn)
            .and_then(|t| t.as_object_mut()?.remove("prompts"));
        for p in open.iter().filter_map(Value::as_array).flatten() {
            self.prompt("harness.prompt_closed", turn, &p["frame"]);
            if let Some(e) = self.events.back_mut() {
                e["unknown"] = p["writing"].clone();
            }
        }
    }
    fn decorate(&self, mut row: Value) -> Value {
        row["active_turn_id"] = self
            .turns
            .iter()
            .find(|t| t["seat"] == row["id"] && active(t))
            .map_or(Value::Null, |t| t["turn_id"].clone());
        let name = row["id"].as_str().unwrap_or("");
        let idle = if self.busy.contains(name) {
            0
        } else {
            self.last.get(name).map_or(0, |t| t.elapsed().as_secs())
        };
        let reset = self
            .blocked
            .get(name)
            .is_some_and(|inc| row["incarnation"] == *inc && row["phase"] != "stopped");
        row["requires_restart"] = json!(reset);
        row["idle_sec"] = json!(idle);
        row
    }
    fn idle(&self, name: &str, ttl: u64) -> bool {
        ttl > 0
            && !self.busy.contains(name)
            && self
                .last
                .get(name)
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(ttl))
    }
    fn prior(&self, name: &str, key: &Value) -> Option<Value> {
        if key.is_null() {
            return None;
        }
        self.turns
            .iter()
            .find(|t| t["seat"] == name && t["key_hash"] == *key)
            .map(summary)
    }
    fn enter(&mut self, name: &str) -> Result {
        ensure(self.busy.insert(name.into()), "ERR_SEAT_BUSY")
    }
    fn leave(&mut self, name: &str) {
        self.busy.remove(name);
        if self.waking.remove(name) { self.wake_epoch += 1; }
        self.starting.remove(name);
        self.last.insert(name.into(), Instant::now());
    }
}
impl Hub {
    fn dial(&self, path: &Path) -> Result<UnixStream> {
        #[cfg(test)]
        if let Some(socket) = self.test_rpc.lock().unwrap().take() {
            return Ok(socket);
        }
        pomar_local::dial(path, pomar_local::effective_uid()).map_err(io::Error::other)
    }
    fn journal(&self, t: &Value) -> Result<PathBuf> {
        let name = field(t, "seat")?;
        let inc = field(t, "incarnation")?;
        let id = field(t, "turn_id")?;
        ensure(
            valid(name) && valid(inc) && valid(id),
            "invalid journal identity",
        )?;
        let mut d = self.home.parent().unwrap().join("retained");
        for part in [name, inc] {
            d.push(part);
            owner::private(&d)?;
        }
        Ok(d.join(format!("{id}.ndjson")))
    }
    /// Records a request or a reply while its turn runs.
    fn prompted(&self, turn: &str, asked: &mut Asked, prompt: wire::Prompt) -> Result {
        let mut s = self.state.lock().unwrap();
        let turn = json!(turn);
        let Some(i) = s.turns.iter().position(|t| t["turn_id"] == turn) else {
            return Ok(());
        };
        let mut open = s.turns[i]["prompts"].as_array().cloned().unwrap_or_default();
        let mut announce = vec![];
        match prompt {
            wire::Prompt::Asked(frame, id) => {
                if asked.ids.len() >= PROMPTS {
                    // An untracked request may share a tracked one's id.
                    asked.overflowed = true;
                    return Ok(());
                }
                asked.ids.push((frame, digest(&id)));
                open.push(json!({"frame":frame,"writing":false}));
                announce.push(("harness.prompt_waiting", json!(frame)));
            }
            wire::Prompt::Writing(answers) => {
                let answers: Vec<_> = answers.iter().map(digest).collect();
                for (frame, _) in asked.ids.iter().filter(|(_, id)| answers.contains(id)) {
                    for p in open.iter_mut().filter(|p| p["frame"] == *frame) {
                        p["writing"] = json!(true);
                    }
                }
            }
            wire::Prompt::Written(answers) => {
                let answers: Vec<_> = answers.iter().map(digest).collect();
                // A reply to an id that several open requests share cannot
                // say which it answered: they stay open, and close unknown.
                let ids = &asked.ids;
                let shared: Vec<_> = ids
                    .iter()
                    .enumerate()
                    .filter(|(i, (_, id))| ids[..*i].iter().any(|(_, other)| other == id))
                    .map(|(_, (_, id))| *id)
                    .collect();
                asked.ids.retain(|(frame, id)| {
                    let done = !asked.overflowed && answers.contains(id) && !shared.contains(id);
                    if done {
                        open.retain(|p| p["frame"] != *frame);
                        announce.push(("harness.prompt_reply_written", json!(frame)));
                    }
                    !done
                });
            }
        }
        s.turns[i]["prompts"] = Value::Array(open);
        for (kind, frame) in announce {
            s.prompt(kind, &turn, &frame);
        }
        let saved = self.persist(&s);
        if saved.is_err() {
            self.stopping.store(true, Ordering::Release);
        }
        saved
    }
    // Publish one snapshot of cursors, key hashes and lifecycle metadata.
    // Payloads stay exclusively in the corresponding runtime directory.
    fn persist(&self, s: &State) -> Result {
        let tmp = self.home.join(persistent::random("pending")?);
        let mut file=File::options().create_new(true).write(true).mode(0o600).open(&tmp)?;
        let result=(|| -> Result {
            let mut out=io::BufWriter::new(&mut file);
            s.write_index(&mut out)?;
            out.flush()?;
            drop(out);
            file.sync_all()
        })();
        if let Err(e)=result { let _=fs::remove_file(&tmp); return Err(e); }
        fs::rename(tmp, self.home.join("index"))?;
        #[cfg(test)]
        ensure(
            !self.test_unsynced_home.load(Ordering::Acquire),
            "directory sync",
        )?;
        File::open(&self.home)?.sync_all()?;
        let newest = s.events.back().and_then(|e| e["seq"].as_u64());
        s.durable.set(newest.unwrap_or(0));
        Ok(())
    }
    fn restore(&self, rows: &[Value]) -> Result {
        let mut s = self.state.lock().unwrap();
        let p = self.home.join("index");
        s.orchard_instance = persistent::random("g")?;
        s.generation = persistent::random("g")?;
        if p.try_exists()? {
            let f = owner::input(&p)?;
            // The turn state and events, and beside them the incident store.
            let limit = (2 * 1024 * 1024 + 2 * retention::BYTES) as u64;
            ensure(f.metadata()?.len() <= limit, "invalid control index")?;
            let doc: Value = serde_json::from_reader(f.take(limit))?;
            // An index from before generations starts one.
            if let Some(g) = doc["generation"].as_str() {
                s.generation = g.into();
            }
            if let Some(harness) = doc.get("harness") {
                s.harness = serde_json::from_value(harness.clone())?;
            }
            s.turns = serde_json::from_value(doc["turns"].clone())?;
            s.events = serde_json::from_value(doc["events"].clone())?;
            s.blocked = serde_json::from_value(doc["blocked"].clone())?;
            ensure(
                s.turns.len() <= HISTORY && s.events.len() <= MAX_EVENTS,
                "invalid history",
            )?;
            // An index from before the map says the same in its events.
            if doc.get("harness").is_none() {
                for e in s.events.clone() {
                    if let (Some(kind), Some(seat)) = (e["event"].as_str(), e["seat"].as_str()) {
                        s.note_harness(kind, seat, &e["incarnation"]);
                    }
                }
            }
            for i in 0..s.turns.len() {
                if active(&s.turns[i]) {
                    let t = &mut s.turns[i];
                    // A torn tail is never replayed as a frame.
                    // Its journal may hold an ending the daemon died before
                    // recording, so the history is incomplete.
                    t.as_object_mut().unwrap().remove(incident::FACTS);
                    if let Ok(f) = self.journal(t).and_then(|path| owner::input(&path)) {
                        let mut data = Vec::new();
                        f.take(wire::LIMIT as u64).read_to_end(&mut data)?;
                        t["seq"] = json!(data.iter().filter(|&&b| b == b'\n').count() + 1);
                    }
                    t["status"] = json!("failed");
                    t["reason"] = json!("daemon_restart");
                    let seat = field(t, "seat")?.to_owned();
                    let inc = field(t, "incarnation")?.to_owned();
                    let id = t["turn_id"].clone();
                    s.blocked.insert(seat.clone(), inc.clone());
                    s.event("turn.failed", &seat, &json!(inc), &id);
                    s.close_prompts(&id);
                    // The restart says nothing about the harness.
                    s.event("harness.state_unknown", &seat, &json!(inc), &id);
                }
            }
            s.event("daemon.restarted", "", &Value::Null, &Value::Null);
            match doc.get("incidents") {
                Some(store) => s.incidents = retention::Store::load(store)?,
                None => s.incidents = retention::Store::migrate(&s.turns, retention::now_ms())?,
            }
            // Such a turn has no record, and nothing says how its stop went.
            if s.turns.iter().any(|t| t["reason"] == "daemon_restart") {
                s.incidents.mark_unknown();
            }
        }
        s.blocked.retain(|name, inc| {
            rows.iter().any(|r| {
                r["id"] == name.as_str()
                    && r["incarnation"] == inc.as_str()
                    && r["phase"] != "stopped"
            })
        });
        for row in rows {
            s.incidents.confirmed_stopped(row);
            s.last.insert(field(row, "id")?.to_owned(), Instant::now());
        }
        self.persist(&s)
    }
    fn venue_id(&self) -> Option<String> {
        let root = self.home.parent()?;
        let policy = crate::read(&root.join("venue.json")).ok()?;
        policy["venue_id"].as_str().map(str::to_owned)
    }
    /// Answers from the persisted record alone: no wake, no provider call and
    /// no write. Every part of the scope must match it.
    fn incident(&self, p: &Value) -> Result<Value> {
        let unavailable = || io::Error::other("unavailable");
        ensure(
            p.as_object().is_some_and(|o| o.len() == 5)
                && p["schema"] == "pomar.incident/v2",
            "unavailable",
        )?;
        let venue = self.venue_id().ok_or_else(unavailable)?;
        ensure(p["venue"] == venue.as_str(), "unavailable")?;
        let s = self.state.lock().unwrap();
        // A daemon that failed to persist may hold facts no restart will have.
        // The flag is raised under this lock, so read it under it too.
        ensure(!self.stopping.load(Ordering::Acquire), "unavailable")?;
        // Only ended turns are retained. Frames saved by a running turn are not
        // recorded yet, so a snapshot of one would read as complete.
        let record = s
            .incidents
            .find(p, retention::now_ms())
            .ok_or_else(unavailable)?;
        incident::project(&venue, record)
    }
    /// Lists the scopes `turn.incident` can be asked about, a page at a time.
    /// Like it, this reads the persisted records and nothing else.
    fn incidents(&self, p: &Value) -> Result<Value> {
        let unavailable = || io::Error::other("unavailable");
        let after = p.get("after").map(|a| a.as_str().ok_or_else(unavailable));
        ensure(
            p.as_object()
                .is_some_and(|o| o.len() == 3 + usize::from(after.is_some()))
                && p["schema"] == "pomar.incident/v2",
            "unavailable",
        )?;
        let after = after.transpose()?;
        let limit = p["limit"]
            .as_u64()
            .filter(|n| (1..=256).contains(n))
            .ok_or_else(unavailable)?;
        let venue = self.venue_id().ok_or_else(unavailable)?;
        ensure(p["venue"] == venue.as_str(), "unavailable")?;
        let now = retention::now_ms();
        let s = self.state.lock().unwrap();
        ensure(!self.stopping.load(Ordering::Acquire), "unavailable")?;
        let (rows, next) = s
            .incidents
            .page(after, limit as usize, now)
            .ok_or_else(unavailable)?;
        let mut answer = json!({"incidents":rows,
            "coverage":if s.incidents.incomplete(now) { "incomplete" } else { "complete" }});
        if let Some(next) = next {
            answer["next"] = json!(next);
        }
        Ok(answer)
    }
    fn decorate(&self, row: Value) -> Value {
        self.state.lock().unwrap().decorate(row)
    }
    fn admit_row(&self, s: &mut State, name: &str, row: &Value) -> Result {
        ensure(row["id"] == name, "seat mismatch")?;
        let session = field(row, "session")?;
        if s.incidents.confirmed_stopped(row) {
            if let Err(error) = self.persist(s) {
                self.stopping.store(true, Ordering::Release);
                return Err(error);
            }
        }
        s.incidents.admit(name, session)
    }

    fn wake(&self, name: &str, p: &Value) -> Result<Value> {
        self.reserve_wake(name, seats)?;
        let mut flags = vec!["--mode", p["mode"].as_str().unwrap_or("rpc")];
        if let Some(cred) = p["cred"].as_str() {
            flags.extend(["--cred", cred]);
        }
        let row = if p.get("orchard_scope").is_some(){
            let scope=&p["orchard_scope"];
            persistent::change_scoped(name, if scope["op"]=="switch" {"switch"} else {"up"}, &flags,Some(scope))?
        } else {persistent::change(name,"up",&flags)?};
        let mut s = self.state.lock().unwrap();
        s.blocked.remove(name);
        s.event("seat.up", name, &row["incarnation"], &Value::Null);
        self.persist(&s)?;
        Ok(row)
    }

    fn reserve_wake(&self, name: &str, mut scan: impl FnMut()->Result<Vec<Value>>) -> Result {
        // A boot finishing during the unlocked read may already have left waking.
        // Retry instead of charging a stale free slot. New boots are in waking.
        loop {
            let epoch = self.state.lock().unwrap().wake_epoch;
            let rows = scan()?;
            let mut s = self.state.lock().unwrap();
            ensure(!self.stopping.load(Ordering::Acquire), "daemon stopping")?;
            if epoch != s.wake_epoch { continue; }
            let occupied = rows
                .iter()
                .filter(|r| {
                    r["phase"] != "stopped" && !s.waking.contains(r["id"].as_str().unwrap_or(""))
                })
                .count();
            ensure(occupied + s.waking.len() < self.max, "ERR_SEAT_LIMIT")?;
            let row = rows.iter().find(|r|r["id"]==name)
                .ok_or_else(||io::Error::other("missing seat"))?;
            self.admit_row(&mut s, name, row)?;
            s.waking.insert(name.into());
            return Ok(());
        }
    }
    fn lifecycle(&self, op: &str, p: &Value, automatic: bool) -> Result<Value> {
        let name = field(p, "name")?;
        ensure(valid(name), "invalid seat")?;
        {
            let mut s = self.state.lock().unwrap();
            ensure(!self.stopping.load(Ordering::Acquire), "daemon stopping")?;
            if automatic {
                ensure(s.idle(name, p["idle_ttl"].as_u64().unwrap_or(self.ttl)), "seat active")?;
            }
            s.enter(name)?;
        }
        let result = (|| {
            let (dir, row) = persistent::current(&persistent::open()?, name)?;
            if let Some(scope)=p.get("orchard_scope"){orchard::scope(scope,&row)?;}
            if let Some(i) = p.get("incarnation") {
                ensure(row["incarnation"] == *i, "stale incarnation")?;
            }
            let (next, event) = match op {
                "seat.up" | "seat.wake" => {
                    return if row["phase"] == "running" {
                        Ok(row)
                    } else {
                        self.wake(name, p)
                    }
                }
                "seat.recover" => (
                    persistent::recover(name, field(p, "incarnation")?)?,
                    "seat.recovered",
                ),
                "seat.stop" | "seat.park" | "seat.hibernate" => {
                    if row["phase"] == "stopped" {
                        return Ok(row);
                    }
                    ensure(row["phase"] == "running", "seat not running")?;
                    let _lease = if automatic {
                        Some(persistent::rpc_writer(&persistent::runtime(&dir, &row)?)?)
                    } else {
                        None
                    };
                    let next = persistent::stop(name, &row, &persistent::runtime(&dir, &row)?)?;
                    let event = if op == "seat.stop" || next["clean"] != true {
                        "seat.stopped"
                    } else {
                        "seat.parked"
                    };
                    (next, event)
                }
                "seat.diff" => {
                    ensure(row["phase"] == "running", "seat inactive")?;
                    let bytes = persistent::diff(&persistent::runtime(&dir, &row)?)?;
                    let mut hex = String::with_capacity(bytes.len() * 2);
                    for b in bytes {
                        use std::fmt::Write;
                        write!(hex, "{b:02x}").unwrap();
                    }
                    return Ok(json!({"patch_hex":hex}));
                }
                _ => return Err(io::Error::other("unknown action")),
            };
            let mut s = self.state.lock().unwrap();
            s.blocked.remove(name);
            s.incidents.confirmed_stopped(&next);
            s.event(event, name, &next["incarnation"], &Value::Null);
            if let Err(e)=self.persist(&s) {
                self.stopping.store(true,Ordering::Release);
                return Err(e);
            }
            Ok(next)
        })();
        self.state.lock().unwrap().leave(name);
        result
    }
    /// One look at every seat. Publishes a machine found uncertain, and each
    /// destination a seat's egress proxy has refused while the seat runs and
    /// once more after it stops.
    fn look(&self) -> Result {
        // What was announced before the list was read: only that may be
        // forgotten for being missing from it.
        let known = self.state.lock().unwrap().uncertain.clone();
        // `seats` takes the venue lock itself, so it goes first.
        self.look_at(known, seats()?)
    }
    fn look_at(&self, known: BTreeSet<String>, rows: Vec<Value>) -> Result {
        let v = persistent::open()?;
        let mut found = vec![];
        let mut lost = vec![];
        let mut down = vec![];
        let mut present = BTreeSet::new();
        let before = std::mem::take(&mut self.state.lock().unwrap().watched);
        let mut watched = BTreeSet::new();
        for r in rows {
            let name = field(&r, "id")?;
            // An unreadable seat is still there.
            present.insert(field(&r, "incarnation")?.to_owned());
            let Ok((dir, row)) = persistent::current(&v, name) else {
                continue;
            };
            // Judged on the row read under this lock, not the earlier list.
            let inc = field(&row, "incarnation")?.to_owned();
            present.insert(inc.clone());
            if row["phase"] == "uncertain" {
                lost.push((name.to_owned(), inc.clone()));
            }
            // Read now: a later boot replaces the row that proves this stop.
            if row["phase"] == "stopped" {
                down.push(row.clone());
            }
            if row["phase"] != "running" && !before.contains(&inc) {
                continue;
            }
            // Stays watched through `stopping`, until it has been read stopped.
            if row["phase"] != "stopped" {
                watched.insert(inc.clone());
            }
            if let Ok(d) = persistent::runtime(&dir, &row) {
                found.extend(
                    proxy::denied(&d)
                        .into_iter()
                        .map(|host| (name.to_owned(), inc.clone(), host)),
                );
            }
        }
        drop(v);
        let mut s = self.state.lock().unwrap();
        s.watched = watched;
        s.refused
            .retain(|(inc, _)| found.iter().any(|f| f.1 == *inc));
        s.uncertain
            .retain(|inc| present.contains(inc) || !known.contains(inc));
        let mut published = s.announce_uncertain(lost);
        for row in down {
            // A turn or call holding the seat may still be recording its stop.
            if !s.busy.contains(field(&row, "id")?) {
                published |= s.incidents.confirmed_stopped(&row);
            }
        }
        for (name, inc, host) in found {
            if s.refused.insert((inc.clone(), host.clone())) {
                s.event("egress.refused", &name, &json!(inc), &Value::Null);
                if let Some(e) = s.events.back_mut() {
                    e["host"] = json!(host);
                }
                published = true;
            }
        }
        if published {
            self.persist(&s)?;
        }
        Ok(())
    }
    fn park_idle(self: &Arc<Self>) -> Result {
        for r in seats()? {
            let name = field(&r, "id")?;
            let mut s = self.state.lock().unwrap();
            if r["phase"] != "running" {
                s.last.remove(name);
                continue;
            }
            s.last.entry(name.into()).or_insert_with(Instant::now);
            let ttl = r["idle_ttl"].as_u64().unwrap_or(self.ttl);
            if s.idle(name, ttl) {
                let p = json!({"name":name,"incarnation":r["incarnation"],"idle_ttl":ttl});
                let hub = self.clone();
                thread::Builder::new().spawn(move || {
                    let _ = hub.lifecycle("seat.park", &p, true);
                })?;
            }
        }
        Ok(())
    }
}

impl Hub {
    fn start(self: &Arc<Self>, p: &Value) -> Result<Value> {
        let name = field(p, "seat")?;
        ensure(valid(name), "invalid seat")?;
        let ms = num(p, "timeout_ms", self.deadline, self.deadline)?;
        ensure(ms > 0, "invalid timeout")?;
        let input = match &p["payload"] {
            Value::Array(a) => a.clone(),
            x if x.is_object() => vec![x.clone()],
            _ => return Err(io::Error::other("invalid payload")),
        };
        ensure(
            !input.is_empty()
                && input.len() <= 256
                && input
                    .iter()
                    .all(|v| v.is_object() && v.to_string().len() < rpc_call::MAX_LINE),
            "invalid input frames",
        )?;
        let end = wire::End::parse(p, &input)?;
        let key = if p.get("idempotency_key").is_some() {
            let k = field(p, "idempotency_key")?;
            ensure(k.len() <= 256, "invalid key")?;
            json!(format!("{:x}", Sha256::digest(k.as_bytes())))
        } else {
            Value::Null
        };
        loop {
            let mut s = self.state.lock().unwrap();
            ensure(!self.stopping.load(Ordering::Acquire), "daemon stopping")?;
            if !key.is_null() && s.starting.get(name) == Some(&key) {
                drop(s);
                thread::sleep(Duration::from_millis(25));
                continue;
            }
            if let Some(previous) = s.prior(name, &key) {
                if let Some(inc) = p.get("incarnation") {
                    ensure(previous["incarnation"] == *inc, "stale incarnation")?;
                }
                return Ok(previous);
            }
            // Room is reserved before anything is woken: every turn running or
            // being started may yet end with a stop nobody can confirm.
            let others = s.turns.iter().filter(|t| active(t)).count() + s.starting.len();
            ensure(s.incidents.has_room(others), "incident retention limit")?;
            s.enter(name)?;
            s.starting.insert(name.into(), key.clone());
            break;
        }
        let result = (|| {
            let (dir, mut row) = persistent::current(&persistent::open()?, name)?;
            if let Some(scope)=p.get("orchard_scope"){orchard::scope(scope,&row)?;}
            if let Some(inc) = p.get("incarnation") {
                ensure(row["incarnation"] == *inc, "stale incarnation")?;
            }
            if row["phase"] == "stopped" && p["auto_wake"] == true {
                ensure(
                    p.get("incarnation").is_none(),
                    "cannot auto-wake a pinned incarnation",
                )?;
                row = self.wake(name, &json!({}))?;
            } else {
                self.admit_row(&mut self.state.lock().unwrap(), name, &row)?;
            }
            ensure(
                row["phase"] == "running" && row["mode"] == "rpc",
                "expected running RPC seat",
            )?;
            let session=field(&row,"session")?.to_owned();
            let inc = field(&row, "incarnation")?;
            let writer = persistent::rpc_writer(&persistent::runtime(&dir, &row)?)?;
            let id = persistent::random("t")?;
            let t = json!({"turn_id":id,"seat":name,"incarnation":inc,"status":"running","seq":0,"key_hash":key,incident::FACTS:["start"]});
            let cancel = Arc::new(AtomicBool::new(false));
            let mut s = self.state.lock().unwrap();
            ensure(
                !s.blocked.get(name).is_some_and(|i| i == inc),
                "restart interrupted incarnation",
            )?;
            ensure(
                s.turns.len() < HISTORY || s.turns.iter().any(|t| !active(t)),
                "turn limit",
            )?;
            let mut journal = File::options()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(self.journal(&t)?)?;
            File::open(persistent::runtime(&dir, &row)?)?.sync_all()?;
            let mut expired = None;
            if s.turns.len() >= HISTORY {
                let pos = s
                    .turns
                    .iter()
                    .position(|t| !active(t))
                    .ok_or_else(|| io::Error::other("turn limit"))?;
                expired = s.turns.remove(pos);
            }
            s.turns.push_back(t.clone());
            s.event("turn.started", name, &row["incarnation"], &json!(id));
            s.event("harness.busy", name, &row["incarnation"], &json!(id));
            if let Err(e) = self.persist(&s) {
                self.stopping.store(true, Ordering::Release);
                s.turns.pop_back();
                s.events.pop_back();
                s.events.pop_back();
                return Err(e);
            }
            if let Some(path) = expired.and_then(|t| self.journal(&t).ok()) {
                let _ = fs::remove_file(path);
            }
            s.starting.remove(name);
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            s.replies.insert(id.clone(), tx);
            s.turn_sessions.insert(id.clone(),session);
            s.cancels.insert(id.clone(), cancel.clone());
            let heard = wire::Heard::new(Mutex::new(Instant::now()));
            s.heard.insert(id.clone(), heard.clone());
            drop(s);
            let hub = self.clone();
            let name = name.to_owned();
            let inc = inc.to_owned();
            let turn = id.clone();
            let spawn = thread::Builder::new().spawn(move || {
                let start = Instant::now();
                let mut log = wire::Journal::new(&turn, &mut journal);
                log.heard = heard;
                let mut asked = Asked::default();
                let (teller, told) = (hub.clone(), turn.clone());
                log.prompts = Some(Box::new(move |prompt| {
                    teller.prompted(&told, &mut asked, prompt)
                }));
                let outcome = (|| {
                    let sock = persistent::rpc_socket(&name, &inc)
                        .and_then(|path| hub.dial(&path))
                        .map_err(|_| wire::fault("connect"))?;
                    let deadline = start + Duration::from_millis(ms);
                    wire::exchange(sock, &input, end, deadline, &cancel, rx, &mut log)
                })();
                let (seq, lost, ending) = (log.seq, log.lost, log.ending);
                let synced = journal.sync_all().is_ok();
                #[cfg(test)]
                let synced = synced && !hub.test_unsynced_journal.load(Ordering::Acquire);
                let (status, reason, journal_error, ambiguous) = settle(outcome, lost, synced);
                // An incident fact needs its frame saved, not merely seen.
                let cause = (reason, journal_error, ending.map(|written| written && synced));
                #[cfg(feature = "qualification-rendezvous")]
                if cause == (Some("provider_error"), None, Some(true)) && !ambiguous {
                    if let (Some(root), Some(pin)) = (hub.home.parent(), std::env::var_os("POMAR_QUALIFICATION_ROOT")) {
                        if hub.max == 1 && rendezvous::same_venue(root, Path::new(&pin)) {
                            rendezvous::observe(root, &name, &turn, &cancel, Duration::from_secs(5));
                        }
                    }
                }
                hub.finish(&turn, &name, &inc, status, cause, seq, start, ambiguous, Some(writer));
            });
            if let Err(e) = spawn {
                self.finish(
                    &id,
                    field(&t, "seat")?,
                    field(&t, "incarnation")?,
                    "failed",
                    (Some("spawn"), None, None),
                    0,
                    Instant::now(),
                    false,
                    None,
                );
                return Err(e);
            }
            Ok(summary(&t))
        })();
        if result.is_err() {
            self.state.lock().unwrap().leave(name);
        }
        result
    }

    /// The frame fact for a turn's journal, from what is synced to disk.
    fn saved_frames(&self, t: &Value) -> Result<Option<Value>> {
        let mut file = owner::input(&self.journal(t)?)?;
        file.sync_all()?;
        #[cfg(test)]
        ensure(
            !self.test_unsynced_journal.load(Ordering::Acquire),
            "journal sync",
        )?;
        let mut data = Vec::new();
        (&mut file).take(wire::LIMIT as u64).read_to_end(&mut data)?;
        incident::frames(&data)
    }
    fn finish(
        &self,
        id: &str,
        name: &str,
        inc: &str,
        status: &str,
        // The last part is the provider's ending: saved, or seen and lost.
        (reason, journal_error, ending): (Option<&'static str>, Option<&'static str>, Option<bool>),
        seq: u64,
        start: Instant,
        ambiguous: bool,
        writer: Option<File>,
    ) {
        // Read before taking the lock; a journal may be large.
        let frames = if seq == 0 {
            Ok(None)
        } else {
            let t = self.state.lock().unwrap().find(id).cloned();
            t.and_then(|t| self.saved_frames(&t))
        };
        let journal = |e: &Option<&str>| e.is_some_and(|e| e.starts_with("journal_"));
        let lost = ending == Some(false)
            || frames.is_err()
            || journal(&reason)
            || journal(&journal_error);
        let mut s = self.state.lock().unwrap();
        s.replies.remove(id);
        let cancelled = s
            .cancels
            .remove(id)
            .is_some_and(|c| c.load(Ordering::Acquire));
        // A cancel that arrives after the provider finished does not replace
        // what the provider established. It still stops the machine.
        let bound = ending == Some(true);
        let provider = incident::terminal(status, reason, bound)
            .filter(|k| matches!(*k, "completed" | "failed"));
        let status = if cancelled && provider.is_none() {
            "cancelled"
        } else {
            status
        };
        let elapsed = start.elapsed().as_millis();
        let teardown = cancelled || matches!(status, "cancelled" | "timed_out");
        if ambiguous || cancelled || teardown {
            s.blocked.insert(name.into(), inc.into());
        }
        // The turn remains active and owns busy until its specific VM stops.
        // Do not hold either the hub or venue lock across the owner's wait.
        let mut outcome = None;
        // Only a stop the host ties to this turn is known to be clean. Nothing
        // shows that a failed one was this turn's doing, so none reads dirty.
        let mut clean = false;
        if teardown {
            drop(s);
            let stopped = (|| -> Result<bool> {
                let (dir, row) = persistent::current(&persistent::open()?, name)?;
                ensure(row["incarnation"] == inc, "stale incarnation")?;
                if row["phase"] == "stopped" {
                    return Ok(false);
                }
                let d = persistent::runtime(&dir, &row)?;
                // Without an identified venue there is no turn to name.
                let binding = self.venue_id().map(|venue| {
                    json!({"venue":venue,"seat":name,"incarnation":inc,"turn":id}).to_string()
                });
                let asked = binding
                    .as_ref()
                    .is_some_and(|b| incident::request_stop(&d, b).unwrap_or(false));
                let after = persistent::stop(name, &row, &d)?;
                Ok(asked
                    && after["clean"] == true
                    && binding.is_some_and(|b| {
                        incident::stopped_for(&d, &row, &b, |p| File::open(p)?.sync_all())
                    }))
            })();
            s = self.state.lock().unwrap();
            if let Ok(known) = stopped {
                clean = known;
                s.blocked.remove(name);
                outcome = Some("stopped");
                s.event("seat.stopped", name, &json!(inc), &json!(id));
            } else {
                outcome = Some("uncertain");
                s.uncertain.insert(inc.into());
                s.event("seat.uncertain", name, &json!(inc), &json!(id));
            }
        } else if matches!(reason, Some("peer_eof" | "transport")) {
            // Seen while the turn still holds its seat, never looked up later.
            // It says the two coincided, not that one caused the other.
            drop(s);
            let uncertain = machine_uncertain(name, inc);
            s = self.state.lock().unwrap();
            match uncertain {
                Some(true) => {
                    outcome = Some("uncertain");
                    s.uncertain.insert(inc.into());
                    s.event("seat.uncertain", name, &json!(inc), &json!(id));
                }
                Some(false) => (),
                // Could not see the seat, so an unconfirmed stop may be missing.
                None => s.incidents.mark_unknown(),
            }
        }
        let before = s.events.back().and_then(|e| e["seq"].as_u64()).unwrap_or(0);
        s.close_prompts(&json!(id));
        let t = s.turns.iter_mut().find(|t| t["turn_id"] == id).unwrap();
        // What the turn reads if its ending cannot be written.
        let unended = t.clone();
        if let Some(value) = outcome {
            t["teardown"] = json!(value);
        }
        t["seq"] = json!(seq + 1);
        t["status"] = json!(status);
        if let Some(reason) = reason.filter(|_| status == "failed") {
            t["reason"] = json!(reason);
        }
        if let Some(lost) = journal_error.filter(|_| status == "failed") {
            t["journal_error"] = json!(lost);
        }
        t["duration_ms"] = json!(elapsed);
        // A lost observation leaves the history incomplete, which must not read
        // as a turn still open: drop it, so it is unavailable.
        if lost {
            t.as_object_mut().unwrap().remove(incident::FACTS);
        }
        // Facts are appended once, in the order observed. The provider's ending
        // came before any teardown; the engine's comes after its own.
        if let Some(facts) = t.get_mut(incident::FACTS).and_then(Value::as_array_mut) {
            let machine = if outcome == Some("uncertain") {
                Some("unconfirmed")
            } else {
                clean.then_some("clean")
            };
            let observed = match provider {
                Some(end) => [Some(end), machine],
                None => [machine, incident::terminal(status, reason, bound)],
            };
            facts.extend(frames.ok().flatten());
            facts.extend(observed.into_iter().flatten().map(|k| json!(k)));
        }
        let mut ended = t.clone();
        if let Some(session)=s.turn_sessions.remove(id){ended["session"]=json!(session);}
        let retained = s.incidents.try_add(&ended, retention::now_ms()).is_ok();
        s.event(&format!("turn.{status}"), name, &json!(inc), &json!(id));
        // Idle is claimed only for a turn that completed, or that the provider
        // itself ended in failure, on a machine left running. An unfinished or
        // refused turn may leave the harness working. A stopped machine has no
        // harness to report on.
        let over = status == "completed" || (reason == Some("provider_error") && bound);
        let harness = match outcome {
            Some("stopped") => None,
            None if !ambiguous && over => Some("harness.idle"),
            _ => Some("harness.state_unknown"),
        };
        if let Some(kind) = harness {
            s.event(kind, name, &json!(inc), &json!(id));
        }
        if !retained || self.persist(&s).is_err() {
            self.stopping.store(true, Ordering::Release);
            // Publish no ending that a restart could contradict. The lock is
            // still held, so nothing has seen this one. A restart reads what
            // reached the disk, and serves only after writing and syncing it.
            let t = s.turns.iter_mut().find(|t| t["turn_id"] == id).unwrap();
            *t = unended;
            t.as_object_mut().unwrap().remove(incident::FACTS);
            while s.events.back().and_then(|e| e["seq"].as_u64()) > Some(before) {
                s.events.pop_back();
            }
            if retained { s.incidents.withdraw(id); }
        }
        // A turn keeps its output age for as long as it reads running.
        if s.find(id).is_ok_and(|t| !active(t)) {
            s.heard.remove(id);
        }
        drop(writer);
        s.leave(name);
    }
    fn watch(&self, id: &str, p: &Value, out: &mut UnixStream, stream: bool) -> Result {
        let mut next = num(p, "from_seq", 1, u64::MAX)?.max(1);
        let timeout = num(p, "timeout_ms", 0, 86400000)?;
        let start = Instant::now();
        let mut reader = None;
        let mut line = vec![];
        loop {
            let t = summary(self.state.lock().unwrap().find(id)?);
            if stream {
                if reader.is_none() {
                    reader = Some(BufReader::new(owner::input(&self.journal(&t)?)?));
                }
                let file = reader.as_mut().unwrap();
                loop {
                    let n = Read::by_ref(file)
                        .take((2 * rpc_call::MAX_LINE) as u64)
                        .read_until(b'\n', &mut line)?;
                    if n == 0 {
                        break;
                    }
                    ensure(line.len() <= 2 * rpc_call::MAX_LINE, "invalid journal")?;
                    if !line.ends_with(b"\n") {
                        break;
                    }
                    let v: Value = serde_json::from_slice(&line)?;
                    if v["seq"].as_u64().is_some_and(|x| x >= next) {
                        out.write_all(&line)?;
                        next = v["seq"].as_u64().unwrap() + 1;
                    }
                    line.clear();
                }
            }
            if !active(&t) {
                let mut last = t;
                if stream && last["seq"] == 0 {
                    last["seq"] = json!(1);
                }
                if stream {
                    if last["seq"].as_u64().is_some_and(|seq| seq < next) {
                        return write_line(out, &json!({"event":"turn.consumed","turn_id":id,"seq":last["seq"]}));
                    }
                    last["event"] = json!(format!("turn.{}", field(&last, "status")?));
                }
                return write_line(out, &last);
            }
            ensure(!disconnected(out)?, "subscriber gone")?;
            ensure(
                timeout == 0 || start.elapsed() < Duration::from_millis(timeout),
                "wait deadline",
            )?;
            if self.stopping.load(Ordering::Acquire) {
                return Err(io::Error::other("daemon stopping"));
            }
            thread::sleep(Duration::from_millis(40));
        }
    }
    /// Every state an event can announce, as of one sequence number. Seat
    /// rows are read outside the lock and kept only if no event was published
    /// meanwhile. A seat marked busy may still be ahead: its ledger can change
    /// before the event saying so.
    fn snapshot(&self) -> Result<Value> {
        let unavailable = || io::Error::other("unavailable");
        let venue = self.venue_id().ok_or_else(unavailable)?;
        // Memory ahead of the index holds state a restart may not have.
        let committed = |s: &State| -> Result<u64> {
            let newest = s.events.back().and_then(|e| e["seq"].as_u64()).unwrap_or(0);
            ensure(
                !self.stopping.load(Ordering::Acquire) && newest == s.durable.get(),
                "unavailable",
            )?;
            Ok(newest)
        };
        for _ in 0..SNAPSHOT_TRIES {
            let before = committed(&*self.state.lock().unwrap())?;
            let rows = seats()?;
            #[cfg(test)]
            self.interrupt_snapshot()?;
            let s = self.state.lock().unwrap();
            if committed(&s)? != before {
                continue;
            }
            let turns: Vec<Value> = s
                .turns
                .iter()
                .filter(|t| active(t))
                .map(|t| {
                    let age = t["turn_id"]
                        .as_str()
                        .and_then(|id| s.heard.get(id))
                        .map(|heard| heard.lock().unwrap().elapsed().as_millis() as u64);
                    let prompts = t.get("prompts").cloned().unwrap_or_else(|| json!([]));
                    json!({"turn_id":t["turn_id"],"seat":t["seat"],"incarnation":t["incarnation"],"last_output_age_ms":age,"prompts":prompts})
                })
                .collect();
            let seats: Vec<Value> = rows
                .into_iter()
                .map(|row| {
                    let row = s.decorate(row);
                    let name = row["id"].as_str().unwrap_or("");
                    // A state belongs to the machine it was observed on.
                    let state = s
                        .harness
                        .get(name)
                        .filter(|h| h["incarnation"] == row["incarnation"] && row["phase"] != "stopped")
                        .map_or(Value::Null, |h| h["state"].clone());
                    let busy = s.busy.contains(name) || s.waking.contains(name);
                    json!({"seat":row["id"],"incarnation":row["incarnation"],"phase":row["phase"],"busy":busy,
                        "harness":state,"requires_restart":row["requires_restart"],"idle_sec":row["idle_sec"]})
                })
                .collect();
            return Ok(
                json!({"schema":"pomar.events/v1","venue":venue,"generation":s.generation,"seq":before,"seats":seats,"turns":turns}),
            );
        }
        Err(unavailable())
    }
    #[cfg(test)]
    fn interrupt_snapshot(&self) -> Result {
        if self
            .test_snapshot_events
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_ok()
        {
            let mut s = self.state.lock().unwrap();
            s.event("seat.up", "between", &Value::Null, &Value::Null);
            self.persist(&s)?;
        }
        Ok(())
    }
    fn events(&self, p: &Value, out: &mut UnixStream) -> Result {
        let mut cursor = num(p, "since", 0, u64::MAX)?;
        let venue = self.venue_id();
        let generation = self.state.lock().unwrap().generation.clone();
        // A cursor is all three; a reader that names another venue or
        // generation holds sequence numbers that mean nothing here. Naming
        // neither is the earlier form of the call.
        ensure(
            (p["venue"].is_null() && p["generation"].is_null())
                || (venue.is_some()
                    && p["venue"].as_str() == venue.as_deref()
                    && p["generation"] == generation.as_str()),
            "event history expired",
        )?;
        while !self.stopping.load(Ordering::Acquire) {
            if disconnected(out)? {
                break;
            }
            // An event still only in memory is not served: a restart could
            // give its sequence to a different one.
            let events: VecDeque<_> = {
                let s = self.state.lock().unwrap();
                // Against the whole ring: unsent events can push out every
                // durable one, which would leave nothing below to compare.
                let oldest = s.events.front().and_then(|v| v["seq"].as_u64());
                ensure(
                    // Zero asks for whatever is kept, unless the reader
                    // names the generation it is resuming.
                    (cursor == 0 && p["generation"].is_null())
                        || oldest.is_none_or(|n| n <= cursor.saturating_add(1)),
                    "event history expired",
                )?;
                let new = |n: u64| n > cursor && n <= s.durable.get();
                s.events
                    .iter()
                    .filter(|v| v["seq"].as_u64().is_some_and(new))
                    .cloned()
                    .collect()
            };
            for e in events {
                let n = e["seq"].as_u64().unwrap();
                if n <= cursor {
                    continue;
                }
                cursor = n;
                // The daemon's own events name no seat and go to every reader.
                if p["seat"].is_null() || e["seat"] == p["seat"] || e["seat"] == "" {
                    let mut e = e;
                    e["schema"] = json!("pomar.events/v1");
                    e["venue"] = json!(venue);
                    e["generation"] = json!(generation);
                    write_line(out, &e)?;
                }
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }
    fn route(self: &Arc<Self>, q: &Value, out: &mut UnixStream) -> Result {
        let method = field(q, "method")?;
        let p = &q["params"];
        let id = || field(p, "turn_id");
        ensure(p.get("orchard_scope").is_none(),"reserved parameter")?;
        let result = match method {
            "orchard.control" => self.orchard(p)?,
            "daemon.status" => {
                let s = self.state.lock().unwrap();
                json!({"pid":std::process::id(),"active_turns":s.turns.iter().filter(|t| active(t)).count(),"max_active_seats":self.max,"idle_ttl":self.ttl,"max_turn_ms":self.deadline,
                    "incident_coverage":if s.incidents.incomplete(retention::now_ms()) { "incomplete" } else { "complete" }})
            }
            "daemon.stop" => {
                let until = Instant::now() + Duration::from_millis(num(p, "grace_ms", 0, 300000)?);
                loop {
                    let s = self.state.lock().unwrap();
                    if s.busy.is_empty() {
                        self.stopping.store(true, Ordering::Release);
                        break;
                    }
                    drop(s);
                    ensure(Instant::now() < until, "ERR_SEAT_BUSY")?;
                    thread::sleep(Duration::from_millis(25));
                }
                json!({"stopping":true})
            }
            "venue.status" => {
                let mut r = persistent::open()?.report()?;
                r["active_turns"] = json!(self.state.lock().unwrap().turns.iter().filter(|t|active(t)).count());
                r
            }
            "seat.list" => Value::Array(seats()?.into_iter().map(|r| self.decorate(r)).collect()),
            "seat.status" => {
                let (dir, mut row) = persistent::current(&persistent::open()?, field(p, "name")?)?;
                if let Some(inc) = p.get("incarnation") {
                    ensure(row["incarnation"] == *inc, "stale incarnation")?;
                }
                row["denied_hosts"] = json!([]);
                if let Ok(d) = persistent::runtime(&dir, &row) {
                    row["denied_hosts"] = json!(proxy::denied(&d));
                    let st = persistent::status(&d, &row).ok();
                    owner::annotate(&mut row, &d, st);
                }
                self.decorate(row)
            }
            "seat.up" | "seat.wake" | "seat.park" | "seat.hibernate" | "seat.stop"
            | "seat.recover" | "seat.diff" => self.lifecycle(method, p, false)?,
            "turn.start" => self.start(p)?,
            "turn.reply" => {
                let id = id()?;
                let (reply, receipt) = wire::Reply::parse(p)?;
                {
                    let s = self.state.lock().unwrap();
                    ensure(active(s.find(id)?), "turn not running")?;
                    s.replies.get(id).ok_or_else(|| io::Error::other("turn not running"))?
                        .try_send(reply).map_err(|e| match e {
                            std::sync::mpsc::TrySendError::Full(_) => io::Error::other("reply pending"),
                            std::sync::mpsc::TrySendError::Disconnected(_) => io::Error::other("turn not running"),
                        })?;
                }
                // Never wait with the hub locked. Only the stream owner can confirm a write.
                let seq = receipt.recv().map_err(|_| io::Error::other("turn ended before reply confirmation"))??;
                json!({"turn_id":id,"seq":seq})
            }
            "turn.list" => Value::Array(
                self.state
                    .lock()
                    .unwrap()
                    .turns
                    .iter()
                    .filter(|t| {
                        (p["seat"].is_null() || t["seat"] == p["seat"])
                            && (p["active"] != true || active(t))
                    })
                    .map(summary)
                    .collect(),
            ),
            "turn.status" => {
                let s = self.state.lock().unwrap();
                let mut status = summary(s.find(id()?)?);
                if let Some(heard) = s.heard.get(id()?) {
                    let age = heard.lock().unwrap().elapsed().as_millis() as u64;
                    status["last_output_age_ms"] = json!(age);
                }
                status
            }
            "turn.incident" => self.incident(p)?,
            "turn.incidents" => self.incidents(p)?,
            "turn.cancel" => {
                let s = self.state.lock().unwrap();
                s.find(id()?)?;
                if let Some(c) = s.cancels.get(id()?) {
                    c.store(true, Ordering::Release);
                }
                drop(s);
                return self.watch(id()?, &json!({"timeout_ms":100000}), out, false);
            }
            "turn.subscribe" | "turn.wait" => {
                return self.watch(id()?, p, out, method == "turn.subscribe")
            }
            "events.subscribe" => return self.events(p, out),
            "events.snapshot" => self.snapshot()?,
            _ => return Err(io::Error::other("unknown method")),
        };
        write_line(out, &result)
    }
}

fn endpoint(path: &Path) -> Result {
    ensure(
        path.is_absolute() && path.as_os_str().len() < 104 && path.file_name().is_some(),
        "invalid daemon socket path",
    )?;
    owner::private(path.parent().unwrap())
}
struct Listener {
    path: PathBuf,
    ino: u64,
    socket: UnixListener,
}
impl Drop for Listener {
    fn drop(&mut self) {
        if self
            .path
            .symlink_metadata()
            .is_ok_and(|m| m.ino() == self.ino && m.file_type().is_socket())
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}
fn bind(path: &Path, home: &Path) -> Result<Listener> {
    endpoint(path)?;
    let pin = home.join("listener");
    if path.try_exists()? || path.is_symlink() {
        let prev = read(&pin)?;
        let m = path.symlink_metadata()?;
        ensure(
            m.file_type().is_socket()
                && m.uid() == pomar_local::effective_uid()
                && prev["ino"] == m.ino()
                && prev["dev"] == m.dev()
                && prev["path"] == path.to_string_lossy().as_ref(),
            "socket occupied",
        )?;
        fs::remove_file(path)?;
    }
    let socket = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    let m = path.symlink_metadata()?;
    let guard = Listener {
        socket,
        path: path.into(),
        ino: m.ino(),
    };
    let temp = home.join(persistent::random("socket")?);
    save(&temp, &json!({"ino":m.ino(),"dev":m.dev(),"path":path}))?;
    fs::rename(temp, pin)?;
    guard.socket.set_nonblocking(true)?;
    Ok(guard)
}
fn disconnected(sock: &UnixStream) -> Result<bool> {
    use std::os::fd::AsRawFd;
    let mut fd = libc::pollfd {
        fd: sock.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one live descriptor. A control connection accepts one request only.
    let n = unsafe { libc::poll(&mut fd, 1, 0) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(fd.revents & (libc::POLLHUP | libc::POLLERR) != 0)
}
// The listener is non-blocking and macOS gives an accepted socket the same
// flag. A non-blocking write_all of a reply larger than the 8192-byte AF_UNIX
// send buffer fails with WouldBlock and the connection is dropped, and the
// write timeout never applies. Make the connection blocking so the read and
// write timeouts bound it instead.
fn prepare_connection(wire: &UnixStream) -> Result {
    wire.set_nonblocking(false)?;
    wire.set_read_timeout(Some(Duration::from_secs(10)))?;
    wire.set_write_timeout(Some(Duration::from_secs(5)))
}
fn connection(hub: Arc<Hub>, mut wire: UnixStream) -> Result {
    ensure(
        pomar_local::peer_uid(&wire) == Some(pomar_local::effective_uid()),
        "peer refused",
    )?;
    prepare_connection(&wire)?;
    let mut line = Vec::new();
    BufReader::new((&wire).take((wire::INPUT + 4096) as u64)).read_until(b'\n', &mut line)?;
    ensure(line.ends_with(b"\n"), "truncated request")?;
    let request: Value = serde_json::from_slice(&line)?;
    if let Err(e) = hub.route(&request, &mut wire) {
        write_line(&mut wire, &json!({"error":e.to_string()}))?;
    }
    Ok(())
}
fn serve(path: &Path, p: &Value) -> Result {
    let venue=persistent::open()?;
    let policy=venue.policy.clone();
    let root=venue.root.clone();
    drop(venue);
    if path.parent() == Some(root.as_path()) {
        ensure(
            path.extension().is_some_and(|e| e == "sock"),
            "venue listener requires .sock suffix",
        )?;
    }
    let home = root.join(".control");
    if !home.try_exists()? {
        owner::mkdir(&home)?;
    }
    owner::private(&home)?;
    let lock = File::open(&home)?;
    lock.try_lock()
        .map_err(|_| io::Error::other("daemon already running"))?;
    let hub = Arc::new(Hub {
        #[cfg(test)]
        test_rpc: Mutex::new(None),
        #[cfg(test)]
        test_unsynced_journal: AtomicBool::new(false),
        #[cfg(test)]
        test_unsynced_home: AtomicBool::new(false),
        #[cfg(test)]
        test_snapshot_events: Default::default(),
        home,
        ttl: num(p, "idle_ttl", num(&policy,"idle_ttl",0,31536000)?, 31536000)?,
        max: num(p, "max_active_seats", num(&policy,"max_active_seats",128,HISTORY as u64)?, HISTORY as u64)? as usize,
        deadline: num(p, "max_turn_ms", 1800000, 86400000)?,
        state: Mutex::new(State::default()),
        stopping: AtomicBool::new(false),
    });
    ensure(hub.deadline > 0 && hub.max > 0, "invalid daemon limits")?;
    let listener = bind(path, &hub.home)?;
    hub.restore(&seats()?)?;
    owner::signals();
    let mut tick = Instant::now();
    let mut clients = vec![];
    while !hub.stopping.load(Ordering::Acquire) && !owner::stopping() {
        if tick.elapsed() >= Duration::from_secs(1) {
            hub.look()?;
            hub.park_idle()?;
            tick = Instant::now();
        }
        clients.retain(|t: &thread::JoinHandle<()>| !t.is_finished());
        match listener.socket.accept() {
            Ok((wire, _)) if clients.len() < 128 => {
                let h = hub.clone();
                clients.push(thread::Builder::new().spawn(move || {
                    let _ = connection(h, wire);
                })?);
            }
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(15))
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
            Err(e) => return Err(e),
        }
    }
    hub.stopping.store(true, Ordering::Release);
    for client in clients {
        let _ = client.join();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
