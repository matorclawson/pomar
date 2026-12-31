//! Incident records of ended turns, kept under their own limits so that newer
//! turns leaving the turn history do not take them along. They are committed
//! with the turn state, in the same index write.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const COUNT: usize = 1024;
const AGE_MS: u64 = 30 * 24 * 60 * 60 * 1000;
pub(super) const BYTES: usize = 1 << 20;
/// More than any record takes: two names of 128 bytes, a turn id and its facts.
const RECORD: usize = 1024;

use std::collections::{BTreeMap, BTreeSet, HashMap};
struct Entry {
    value: Value,
    bytes: usize,
    encoded: Box<[u8]>,
}
const PER_SEAT: usize = 4;
#[derive(Default)]
pub(super) struct Store {
    // All indexes are transient. The v2 wire cursor remains a turn ID.
    next: u64,
    records: BTreeMap<u64, Entry>,
    by_turn: HashMap<String, u64>,
    // An ordered FIFO supports immediate arbitrary deletion on failed publish.
    evictable: BTreeSet<u64>,
    // Wall-clock order can differ from insertion order.
    expires: BTreeSet<(u64, u64)>,
    bytes: usize,
    protected_bytes: usize,
    // A scope key is (seat, stable session or empty for legacy, incarnation).
    pending: HashMap<(String, String), HashMap<String, usize>>,
    // One reserved key per protected scope, including unresolved ones.
    owners: HashMap<(String, String, String), (usize, usize)>,
    reconciled: BTreeSet<(String, String, String)>,
    /// Until then, a record the age limit would still hold is missing.
    lost_until_ms: u64,
    /// An unconfirmed stop may be missing: a daemon restart interrupted a turn,
    /// a lost connection's watch could not read the seat, or a history from before
    /// the store was full. Unconfirmed stops have no
    /// age limit, so no passage of time clears this.
    prior_unknown: bool,
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
/// A stop nobody could confirm is unresolved evidence: it is never removed. It
/// goes by the teardown's outcome, which stands when the history does not.
fn protected(r: &Value) -> bool {
    r["teardown"] == "uncertain"
}
#[cfg(test)]
thread_local! {static MEASURES: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};}
fn encode(r: &Value) -> Result<Box<[u8]>> {
    #[cfg(test)]
    MEASURES.with(|n| n.set(n.get() + 1));
    Ok(serde_json::to_vec(r)?.into_boxed_slice())
}
fn expired(r: &Value, now: u64) -> bool {
    !protected(r)
        && r["ended_ms"]
            .as_u64()
            .is_some_and(|ended| now.saturating_sub(ended) >= AGE_MS)
}
fn record(t: &Value, ended: Option<u64>) -> Value {
    json!({
        "turn_id":t["turn_id"],
        "seat":t["seat"],
        "incarnation":t["incarnation"],
        "teardown":t["teardown"],
        incident::FACTS:t[incident::FACTS],
        "ended_ms":ended,
    })
}

impl Store {
    fn insert(&mut self, v: Value) -> Result {
        let id = field(&v, "turn_id")?;
        let seat = field(&v, "seat")?;
        ensure(!self.by_turn.contains_key(id), "duplicate incident")?;
        let n = self.next;
        self.next = n
            .checked_add(1)
            .ok_or_else(|| io::Error::other("incident ordinal exhausted"))?;
        let encoded = encode(&v)?;
        let bytes = encoded.len() + 1;
        if protected(&v) {
            let inc = field(&v, "incarnation")?;
            let session = if v.get("session").is_some() {
                field(&v, "session")?
            } else {
                ""
            };
            let key = (seat.to_owned(), session.to_owned(), inc.to_owned());
            ensure(
                !self.reconciled.contains(&key),
                "reused recovered incarnation",
            )?;
            // Include punctuation and the entire field header, conservatively
            // per distinct key. Resolving a scope can never grow past BYTES.
            let charge = if self.owners.contains_key(&key) {
                0
            } else {
                serde_json::to_vec(&key)?.len() + br#","reconciled":[]"#.len() + 1
            };
            ensure(
                self.protected_bytes + bytes + charge <= BYTES
                    && self.records.len() - self.evictable.len() < COUNT,
                "protected capacity exceeded",
            )?;
            self.owners.entry(key).or_insert((0, charge)).0 += 1;
            self.protected_bytes += charge;
            self.bytes += charge;
            *self
                .pending
                .entry((seat.into(), session.into()))
                .or_default()
                .entry(inc.into())
                .or_default() += 1;
            self.protected_bytes += bytes;
        } else {
            let ended = v["ended_ms"]
                .as_u64()
                .ok_or_else(|| io::Error::other("invalid incident time"))?;
            self.evictable.insert(n);
            self.expires.insert((ended, n));
        }
        self.by_turn.insert(id.to_owned(), n);
        self.bytes += bytes;
        self.records.insert(
            n,
            Entry {
                value: v,
                bytes,
                encoded,
            },
        );
        Ok(())
    }
    fn remove(&mut self, n: u64) {
        let Some(e) = self.records.remove(&n) else {
            return;
        };
        let v = e.value;
        self.bytes -= e.bytes;
        self.by_turn.remove(v["turn_id"].as_str().unwrap());
        if protected(&v) {
            let seat = v["seat"].as_str().unwrap();
            let key = (
                seat.to_string(),
                v["session"].as_str().unwrap_or("").to_string(),
            );
            let inc = v["incarnation"].as_str().unwrap();
            if let Some(bucket) = self.pending.get_mut(&key) {
                if let Some(n) = bucket.get_mut(inc) {
                    *n -= 1;
                    if *n == 0 {
                        bucket.remove(inc);
                    }
                }
                if bucket.is_empty() {
                    self.pending.remove(&key);
                }
            }
            let scope = (key.0, key.1, inc.to_owned());
            let (refs, charge) = self.owners.get_mut(&scope).expect("protected scope");
            *refs -= 1;
            if *refs == 0 {
                self.protected_bytes -= *charge;
                self.bytes -= *charge;
                self.owners.remove(&scope);
                self.reconciled.remove(&scope);
            }
            self.protected_bytes -= e.bytes;
        } else {
            self.evictable.remove(&n);
            self.expires.remove(&(v["ended_ms"].as_u64().unwrap(), n));
        }
    }
    pub(super) fn load(v: &Value) -> Result<Self> {
        let invalid = || io::Error::other("invalid incident store");
        let rows = v["records"].as_array().ok_or_else(invalid)?;
        ensure(rows.len() <= COUNT, "invalid incident count")?;
        let mut store = Self {
            lost_until_ms: v["lost_until_ms"].as_u64().ok_or_else(invalid)?,
            prior_unknown: v["prior_unknown"].as_bool().ok_or_else(invalid)?,
            ..Self::default()
        };
        for row in rows {
            store.insert(row.clone())?;
            ensure(store.bytes <= BYTES, "invalid incident size")?;
        }
        if let Some(raw) = v.get("reconciled") {
            let keys: Vec<(String, String, String)> = serde_json::from_value(raw.clone())?;
            for (seat, session, inc) in keys {
                ensure(
                    store.resolve(&seat, &session, &inc),
                    "orphan or duplicate recovery",
                )?;
            }
        }
        Ok(store)
    }
    pub(super) fn migrate(history: &VecDeque<Value>, now: u64) -> Result<Self> {
        let mut s = Self {
            lost_until_ms: now.saturating_add(AGE_MS),
            prior_unknown: history.len() >= HISTORY - 1,
            ..Self::default()
        };
        for t in history.iter().filter(|t| protected(t)) {
            s.insert(record(t, None))?;
        }
        ensure(
            s.bytes <= BYTES && s.records.len() <= COUNT,
            "invalid legacy retention",
        )?;
        Ok(s)
    }
    /// Some turn's stop will never be known.
    pub(super) fn mark_unknown(&mut self) {
        self.prior_unknown = true;
    }
    // Canonical serde_json map order. All row bytes originate in encode(), never from callers.
    pub(super) fn write_snapshot(&self, out: &mut impl io::Write) -> Result {
        write!(
            out,
            "{{\"lost_until_ms\":{},\"prior_unknown\":{}",
            self.lost_until_ms, self.prior_unknown
        )?;
        if !self.reconciled.is_empty() {
            out.write_all(b",\"reconciled\":")?;
            serde_json::to_writer(&mut *out, &self.reconciled)?;
        }
        out.write_all(b",\"records\":[")?;
        for (i, e) in self.records.values().enumerate() {
            if i != 0 {
                out.write_all(b",")?;
            }
            out.write_all(&e.encoded)?;
        }
        out.write_all(b"]}")
    }
    #[cfg(test)]
    pub(super) fn snapshot(&self) -> Value {
        let mut bytes = Vec::new();
        self.write_snapshot(&mut bytes).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }
    pub(super) fn try_add(&mut self, t: &Value, now: u64) -> Result {
        if t[incident::FACTS].is_array() || protected(t) {
            let mut v = record(t, Some(now));
            if protected(t) {
                if let Some(id) = t["session"].as_str() {
                    v["session"] = json!(id);
                }
            }
            self.insert(v)?;
        }
        while let Some(&(end, n)) = self.expires.first() {
            if now.saturating_sub(end) < AGE_MS {
                break;
            }
            self.remove(n);
        }
        while self.records.len() > COUNT || self.bytes > BYTES {
            let Some(&n) = self.evictable.first() else {
                break;
            };
            let end = self.records[&n].value["ended_ms"].as_u64().unwrap();
            self.lost_until_ms = self.lost_until_ms.max(end.saturating_add(AGE_MS));
            self.remove(n);
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn add(&mut self, t: &Value, now: u64) {
        self.try_add(t, now).unwrap()
    }
    pub(super) fn withdraw(&mut self, turn: &str) {
        if let Some(&n) = self.by_turn.get(turn) {
            self.remove(n);
        }
        self.mark_unknown();
    }
    pub(super) fn find(&self, p: &Value, now: u64) -> Option<&Value> {
        let r = &self
            .records
            .get(self.by_turn.get(p["turn"].as_str()?)?)?
            .value;
        (r["seat"] == p["seat"] && r["incarnation"] == p["incarnation"] && !expired(r, now))
            .then_some(r)
    }
    /// Up to `limit` retained records after the one naming turn `after`, oldest
    /// first, and the cursor for the rest. None once `after` is expired or not
    /// held. Pages are not a snapshot: a record not yet listed can still be
    /// dropped, which `incomplete` reports when size or count dropped it.
    pub(super) fn page(
        &self,
        after: Option<&str>,
        limit: usize,
        now: u64,
    ) -> Option<(Vec<Value>, Option<String>)> {
        let start = match after {
            // Expired records stay until the next write, so check here too.
            Some(turn) => {
                let &n = self.by_turn.get(turn)?;
                if expired(&self.records.get(&n)?.value, now) {
                    return None;
                }
                n.checked_add(1)?
            }
            None => 0,
        };
        let mut rest = self
            .records
            .range(start..)
            .map(|(_, e)| &e.value)
            .filter(|r| !expired(r, now));
        let rows: Vec<Value> = rest
            .by_ref()
            .take(limit)
            .map(|r| json!({"turn":r["turn_id"],"seat":r["seat"],"incarnation":r["incarnation"]}))
            .collect();
        let next = rest
            .next()
            .and_then(|_| rows.last()?["turn"].as_str().map(str::to_owned));
        Some((rows, next))
    }
    /// Whether one more turn, beside `active` others, could still be retained
    /// if none of them ever had its stop confirmed.
    pub(super) fn has_room(&self, active: usize) -> bool {
        let count = self.records.len() - self.evictable.len();
        self.next < u64::MAX
            && active < COUNT
            && count + active < COUNT
            && self.protected_bytes + (active + 1) * RECORD <= BYTES
    }
    fn resolve(&mut self, seat: &str, session: &str, inc: &str) -> bool {
        let key = (seat.to_owned(), session.to_owned());
        let Some(bucket) = self.pending.get_mut(&key) else {
            return false;
        };
        if bucket.remove(inc).is_none() {
            return false;
        }
        if bucket.is_empty() {
            self.pending.remove(&key);
        }
        self.reconciled.insert((key.0, key.1, inc.to_owned()))
    }
    /// Releases the admission charge for the incarnation a ledger row names as
    /// stopped, however it got there: the same evidence releases its capacity.
    /// Requiring `seat recover` would strand a stop confirmed later, which that
    /// command refuses. The incident record still reads unconfirmed.
    pub(super) fn confirmed_stopped(&mut self, row: &Value) -> bool {
        if row["phase"] != "stopped" || row.get("recovery_pending").is_some() {
            return false;
        }
        let (Ok(seat), Ok(session), Ok(inc)) = (
            field(row, "id"),
            field(row, "session"),
            field(row, "incarnation"),
        ) else {
            return false;
        };
        let live = self.resolve(seat, session, inc);
        let legacy = self.resolve(seat, "", inc);
        live || legacy
    }
    pub(super) fn admit(&self, name: &str, session: &str) -> Result {
        let count = |session: &str| {
            self.pending
                .get(&(name.to_owned(), session.to_owned()))
                .map_or(0, HashMap::len)
        };
        ensure(
            count("")
                + if session.is_empty() {
                    0
                } else {
                    count(session)
                }
                < PER_SEAT,
            "ERR_SEAT_UNRESOLVED_LIMIT",
        )
    }
    #[cfg(test)]
    pub(super) fn admit_seat(&self, name: &str) -> Result {
        self.admit(name, "")
    }
    /// Whether a record that retention should still hold may be missing.
    pub(super) fn incomplete(&self, now: u64) -> bool {
        self.prior_unknown || now < self.lost_until_ms
    }
}

#[cfg(test)]
fn turn(id: usize, last: &str) -> Value {
    let teardown = (last == "unconfirmed").then_some("uncertain");
    json!({"turn_id":format!("t-{id}"),"seat":"s","incarnation":"i-a","teardown":teardown,
        incident::FACTS:["start", last]})
}
#[cfg(test)]
fn scope(id: usize) -> Value {
    json!({"turn":format!("t-{id}"),"seat":"s","incarnation":"i-a"})
}

#[test]
fn pressure_drops_the_oldest_confirmed_record_and_says_so() -> Result {
    let mut store = Store::default();
    store.add(&turn(0, "unconfirmed"), 1);
    for id in 1..COUNT {
        store.add(&turn(id, "completed"), 2);
    }
    assert!(!store.incomplete(3));
    assert!(store.find(&scope(1), 3).is_some());
    store.add(&turn(COUNT, "completed"), 3);
    assert!(store.find(&scope(0), 3).is_some());
    assert!(store.find(&scope(1), 3).is_none());
    assert!(store.find(&scope(COUNT), 3).is_some());
    // Incomplete until the dropped record would have expired anyway.
    let restored = Store::load(&store.snapshot())?;
    assert!(restored.incomplete(1 + AGE_MS));
    assert!(!restored.incomplete(2 + AGE_MS));
    Ok(())
}
#[test]
fn age_expires_only_confirmed_records_and_is_not_pressure() {
    let mut store = Store::default();
    store.add(&turn(0, "unconfirmed"), 0);
    store.add(&turn(1, "completed"), 0);
    assert!(store.find(&scope(1), AGE_MS - 1).is_some());
    // A read past the limit is unavailable before any write removes it.
    assert!(store.find(&scope(1), AGE_MS).is_none());
    store.add(&json!({}), AGE_MS);
    assert_eq!(store.records.len(), 1);
    assert!(store.find(&scope(0), 2 * AGE_MS).is_some());
    assert!(!store.incomplete(AGE_MS));
}
#[test]
fn a_cursor_ends_when_its_record_expires() -> Result {
    let mut store = Store::default();
    store.add(&turn(0, "completed"), 0);
    store.add(&turn(1, "unconfirmed"), 0);
    store.add(&turn(2, "completed"), 1);
    // Nothing is written between these reads, so the expired record is held.
    for store in [&store, &Store::load(&store.snapshot())?] {
        assert!(store.page(Some("t-0"), 8, AGE_MS - 1).is_some());
        assert!(store.page(Some("t-0"), 8, AGE_MS).is_none());
        // An unconfirmed stop has no age limit, as a cursor or as a row.
        let (rows, next) = store.page(Some("t-1"), 8, AGE_MS).unwrap();
        assert_eq!((rows.len(), next), (1, None));
        let (rows, _) = store.page(Some("t-1"), 8, AGE_MS + 1).unwrap();
        assert!(rows.is_empty());
    }
    Ok(())
}
#[test]
fn pressure_between_pages_skips_an_unread_record_and_says_so() -> Result {
    let mut store = Store::default();
    store.add(&turn(0, "unconfirmed"), 1);
    for id in 1..COUNT {
        store.add(&turn(id, "completed"), 2);
    }
    let (_, next) = store.page(None, 1, 3).unwrap();
    assert_eq!(next.as_deref(), Some("t-0"));
    assert!(!store.incomplete(3));
    store.add(&turn(COUNT, "completed"), 3);
    // The protected cursor survives; the oldest unread record does not.
    let store = Store::load(&store.snapshot())?;
    let (rows, _) = store.page(next.as_deref(), 1, 3).unwrap();
    assert_eq!(rows[0]["turn"], "t-2");
    assert!(store.incomplete(3));
    Ok(())
}
#[test]
fn an_index_without_a_store_has_unknown_coverage_and_no_end_times() -> Result {
    let history = VecDeque::from([turn(0, "completed"), turn(1, "unconfirmed")]);
    let store = Store::load(&Store::migrate(&history, 5)?.snapshot())?;
    assert!(store.find(&scope(0), 5).is_none());
    assert_eq!(
        store.find(&scope(1), 9 * AGE_MS).unwrap()["ended_ms"],
        Value::Null
    );
    assert!(store.incomplete(4 + AGE_MS));
    assert!(!store.incomplete(5 + AGE_MS));
    Ok(())
}
#[test]
fn a_full_history_from_before_the_store_stays_incomplete() -> Result {
    for (length, ever) in [(HISTORY - 2, false), (HISTORY - 1, true), (HISTORY, true)] {
        let history = (0..length).map(|id| turn(id, "completed")).collect();
        let mut store = Store::load(&Store::migrate(&history, 0)?.snapshot())?;
        store.add(&turn(length, "completed"), 100 * AGE_MS);
        let store = Store::load(&store.snapshot())?;
        assert_eq!(store.incomplete(100 * AGE_MS), ever, "{length}");
    }
    Ok(())
}
#[test]
fn unconfirmed_records_close_admission_rather_than_be_dropped() {
    let mut store = Store::default();
    assert!(store.has_room(COUNT - 1));
    assert!(!store.has_room(COUNT));
    let mut held = 0;
    while store.has_room(0) {
        store.add(&turn(held, "unconfirmed"), 0);
        held += 1;
    }
    assert!(held > 128 && held <= COUNT);
    assert_eq!(store.records.len(), held);
    assert!(!store.incomplete(1));
}
#[test]
fn steady_pressure_measures_only_new_rows() -> Result {
    let mut s = Store::default();
    for i in 0..COUNT {
        s.add(&turn(i, if i < 4 { "unconfirmed" } else { "completed" }), 1);
    }
    let first = s.by_turn["t-0"];
    MEASURES.with(|n| n.set(0));
    for i in COUNT..COUNT * 5 {
        s.add(&turn(i, "completed"), 2);
    }
    MEASURES.with(|n| assert_eq!(n.get(), COUNT * 4));
    assert_eq!(s.by_turn["t-0"], first);
    assert_eq!(s.evictable.len(), COUNT - 4);
    assert_eq!(s.expires.len(), COUNT - 4);
    assert_eq!(s.records.len(), COUNT);
    assert_eq!(
        s.bytes,
        s.records
            .values()
            .map(|e| e.value.to_string().len() + 1)
            .sum::<usize>()
            + s.owners.values().map(|(_, charge)| charge).sum::<usize>()
    );
    let t = Store::load(&s.snapshot())?;
    assert_eq!(s.snapshot(), t.snapshot());
    assert_eq!(s.page(Some("t-3"), 8, 3), t.page(Some("t-3"), 8, 3));
    assert!(s.page(Some("t-5"), 8, 3).is_none());
    Ok(())
}
#[test]
fn time_reversal_and_withdraw_do_not_leave_tombstones() {
    let mut s = Store::default();
    s.add(&turn(0, "completed"), 10);
    s.add(&turn(1, "completed"), 1);
    s.add(&turn(2, "completed"), AGE_MS + 1);
    assert!(s.find(&scope(1), 0).is_none());
    assert!(s.find(&scope(0), AGE_MS + 1).is_some());
    for i in 3..3000 {
        s.add(&turn(i, "completed"), AGE_MS + 1);
        s.withdraw(&format!("t-{i}"));
    }
    assert_eq!(
        (s.evictable.len(), s.expires.len(), s.by_turn.len()),
        (2, 2, 2)
    );
}
#[test]
fn unresolved_limit_is_local_and_survives_reload() -> Result {
    let mut s = Store::default();
    for i in 0..PER_SEAT {
        s.admit_seat("s")?;
        let mut t = turn(i, "unconfirmed");
        t["incarnation"] = json!(format!("i-{i}"));
        s.add(&t, 0);
    }
    let mut s = Store::load(&s.snapshot())?;
    assert!(s.admit_seat("s").is_err());
    s.admit_seat("other")?;
    assert!(s.has_room(0));
    assert!(s.find(&scope(0), u64::MAX).is_none());
    s.withdraw("t-1");
    s.admit_seat("s")?;
    assert_eq!(s.pending[&("s".into(), "".into())].len(), 3);
    Ok(())
}
#[test]
fn duplicate_and_exhausted_ordinal_fail_closed() {
    let mut s = Store::default();
    s.add(&turn(0, "completed"), 1);
    let original = s.snapshot();
    assert!(s.try_add(&turn(0, "unconfirmed"), 2).is_err());
    let mut bad = original.clone();
    bad["records"]
        .as_array_mut()
        .unwrap()
        .push(original["records"][0].clone());
    assert!(Store::load(&bad).is_err());
    s.next = u64::MAX;
    assert!(!s.has_room(0));
    assert!(s.try_add(&turn(1, "completed"), 2).is_err());
    assert_eq!(s.snapshot(), original);
}
#[test]
fn bytes_can_bind_before_count() {
    let mut s = Store::default();
    for i in 0..4 {
        let mut t = turn(i, "completed");
        t[incident::FACTS] = json!(["start", "a".repeat(BYTES / 3)]);
        s.add(&t, 1);
    }
    assert_eq!(s.records.len(), 2);
    assert!(s.incomplete(1));
    assert!(s.bytes <= BYTES);
}

#[test]
fn recovery_is_scoped_durable_and_does_not_rewrite_history() -> Result {
    let mut s = Store::default();
    for i in 0..5 {
        let mut t = turn(i, "unconfirmed");
        t["incarnation"] = json!(format!("i-{}", i.min(3)));
        t["session"] = json!("old");
        s.try_add(&t, 1)?;
        if i == 2 {
            s.admit("s", "old")?;
        }
    }
    assert!(s.admit("s", "old").is_err());
    s.admit("s", "new")?;
    let before = s.snapshot();
    let proof =
        json!({"id":"s","session":"old","incarnation":"i-3","phase":"stopped","clean":false});
    for (k, v) in [
        ("session", json!("new")),
        ("id", json!("other")),
        ("incarnation", json!("i-9")),
        ("phase", json!("uncertain")),
        ("recovery_pending", json!({})),
    ] {
        let mut wrong = proof.clone();
        wrong[k] = v;
        assert!(!s.confirmed_stopped(&wrong));
    }
    assert_eq!(s.snapshot(), before);
    assert!(s.confirmed_stopped(&proof));
    assert!(!s.confirmed_stopped(&proof));
    let after = s.snapshot();
    assert_eq!(after["records"], before["records"]);
    let mut restored = Store::load(&after)?;
    restored.admit("s", "old")?;
    assert!(!restored.has_room(COUNT - 5));
    restored.add(&json!({}), u64::MAX);
    assert_eq!(restored.snapshot(), after);
    let mut bad = after.clone();
    bad["reconciled"][0][2] = json!("i-missing");
    assert!(Store::load(&bad).is_err());
    let mut bad = after.clone();
    bad["reconciled"] = json!([after["reconciled"][0], after["reconciled"][0]]);
    assert!(Store::load(&bad).is_err());
    Ok(())
}
#[test]
fn repeats_for_one_incarnation_count_once() -> Result {
    let mut s = Store::default();
    for i in 0..8 {
        s.add(&turn(i, "unconfirmed"), 1);
    }
    s.admit_seat("s")?;
    assert!(s.confirmed_stopped(
        &json!({"id":"s","session":"legacy","incarnation":"i-a","phase":"stopped","recovered":true})
    ));
    assert!(s.pending.is_empty());
    assert_eq!(s.records.len(), 8);
    Ok(())
}

#[test]
fn recovery_charge_and_withdrawal_survive_reload() -> Result {
    let mut s = Store::default();
    let mut t = turn(0, "unconfirmed");
    t["session"] = json!("sess");
    s.try_add(&t, 1)?;
    let first = s.bytes;
    t["turn_id"] = json!("t-1");
    s.try_add(&t, 1)?;
    let reserved = s.bytes;
    assert!(s.confirmed_stopped(
        &json!({"id":"s","session":"sess","incarnation":"i-a","phase":"stopped","recovered":true})
    ));
    assert_eq!(reserved, s.bytes);
    assert!(
        s.bytes
            >= s.records.values().map(|e| e.bytes).sum::<usize>()
                + serde_json::to_vec(&s.reconciled)?.len()
    );
    s.withdraw("t-0");
    let mut t = Store::load(&s.snapshot())?;
    assert_eq!(t.bytes, first);
    assert_eq!(t.reconciled.len(), 1);
    t.withdraw("t-1");
    assert_eq!(
        (
            t.bytes,
            t.protected_bytes,
            t.reconciled.len(),
            t.owners.len()
        ),
        (0, 0, 0, 0)
    );
    assert!(Store::load(&t.snapshot())?.records.is_empty());
    Ok(())
}
