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

#[derive(Default)]
pub(super) struct Store {
    records: VecDeque<Value>,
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
fn size(r: &Value) -> usize {
    r.to_string().len() + 1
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
    pub(super) fn load(v: &Value) -> Result<Self> {
        let records: VecDeque<Value> = serde_json::from_value(v["records"].clone())?;
        let lost_until_ms = v["lost_until_ms"]
            .as_u64()
            .ok_or_else(|| io::Error::other("invalid incident store"))?;
        let prior_unknown = v["prior_unknown"]
            .as_bool()
            .ok_or_else(|| io::Error::other("invalid incident store"))?;
        ensure(
            records.len() <= COUNT && records.iter().map(size).sum::<usize>() <= BYTES,
            "invalid incident store",
        )?;
        Ok(Self {
            records,
            lost_until_ms,
            prior_unknown,
        })
    }
    /// The store for an index written before there was one. It does not say
    /// when turns ended, so only unconfirmed stops, which have no age limit,
    /// are carried over and coverage is incomplete for one age limit. A history
    /// that reached its limit may also have dropped turns. It drops one only to
    /// admit another, so a shorter history never has.
    pub(super) fn migrate(history: &VecDeque<Value>, now: u64) -> Self {
        Self {
            records: history
                .iter()
                .filter(|t| protected(t))
                .map(|t| record(t, None))
                .collect(),
            lost_until_ms: now.saturating_add(AGE_MS),
            // One short of the limit: a failed admission takes its turn back.
            prior_unknown: history.len() >= HISTORY - 1,
        }
    }
    /// Some turn's stop will never be known.
    pub(super) fn mark_unknown(&mut self) {
        self.prior_unknown = true;
    }
    pub(super) fn snapshot(&self) -> Value {
        json!({"records":self.records,"lost_until_ms":self.lost_until_ms,
            "prior_unknown":self.prior_unknown})
    }
    /// Retains an ended turn's facts, and any unconfirmed stop. Without facts
    /// such a record reads as unavailable.
    pub(super) fn add(&mut self, t: &Value, now: u64) {
        if t[incident::FACTS].is_array() || protected(t) {
            self.records.push_back(record(t, Some(now)));
        }
        self.records.retain(|r| !expired(r, now));
        let mut bytes: usize = self.records.iter().map(size).sum();
        while self.records.len() > COUNT || bytes > BYTES {
            let Some(oldest) = self.records.iter().position(|r| !protected(r)) else {
                break;
            };
            if let Some(r) = self.records.remove(oldest) {
                bytes -= size(&r);
                let until = r["ended_ms"].as_u64().unwrap_or(now).saturating_add(AGE_MS);
                self.lost_until_ms = self.lost_until_ms.max(until);
            }
        }
    }
    /// Takes back a turn's record, whose ending could not be written.
    pub(super) fn withdraw(&mut self, turn: &str) {
        self.records.retain(|r| r["turn_id"] != turn);
        self.mark_unknown();
    }
    pub(super) fn find(&self, p: &Value, now: u64) -> Option<&Value> {
        self.records.iter().find(|r| {
            r["turn_id"] == p["turn"]
                && r["seat"] == p["seat"]
                && r["incarnation"] == p["incarnation"]
                && !expired(r, now)
        })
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
                1 + self
                    .records
                    .iter()
                    .position(|r| r["turn_id"] == turn && !expired(r, now))?
            }
            None => 0,
        };
        let mut rest = self.records.range(start..).filter(|r| !expired(r, now));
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
        let held = self.records.iter().filter(|r| protected(r));
        let (count, bytes) = held.fold((0, 0), |(n, b), r| (n + 1, b + size(r)));
        count + active < COUNT && bytes + (active + 1) * RECORD <= BYTES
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
    let store = Store::load(&Store::migrate(&history, 5).snapshot())?;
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
        let mut store = Store::load(&Store::migrate(&history, 0).snapshot())?;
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
