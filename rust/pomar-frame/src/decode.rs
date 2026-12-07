//! Reading a version 2 meta frame's JSON object into its message, as the
//! reference's `json.Unmarshal` does (`contracts/v1/terminal/meta-decode.json`):
//!
//! - names match by simple case folding, so `OP` and `op` are one name, as
//!   are `ſtate` (long s) and `state`, but `stateseq` is not `state_seq`;
//! - a member that is given again takes the last value that fits, in order;
//! - a member nobody asked for is ignored, and `null` leaves a text or count
//!   as it was and empties a list;
//! - a value that doesn't fit its member is skipped and reported, and the
//!   members around it are still read;
//! - a count is only digits, and fits 64 bits;
//! - a lone surrogate escape reads as U+FFFD, and so does each byte of a
//!   string that isn't UTF-8.
//!
//! A list read where one was read already reuses its storage by position, so
//! a null or a wrong-typed element keeps what was there, even past a shorter
//! list read in between; only null or an empty list starts afresh.
//!
//! Nothing here recurses: a list is one level of text and nulls, and any other
//! nested value is only measured, so no input costs more than its length.

use crate::json;
use crate::{AgentState, ControlMsg, PresenceMsg};

/// What was read, and whether a member didn't fit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decoded<T> {
    pub message: T,
    pub bad_field: bool,
}

/// A member's value. Only what a message can use is kept: a list is one level
/// of text and nulls, and any other container is only measured, so nothing
/// recurses and nothing nested is built, however deep the input.
enum Value {
    Null,
    Bool(bool),
    Other,
    Number(String),
    Text(String),
    List(Vec<Item>),
    /// An object, as its own bytes, for the reader of what it holds.
    Object(Vec<u8>),
}

enum Item {
    Null,
    Text(String),
    Object(Vec<u8>),
    Other,
}

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while matches!(bytes.get(at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        at += 1;
    }
    at
}

/// A string's text, and the index past it.
fn string(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    let end = json::string(bytes, at)?;
    Some((unquote(&bytes[at + 1..end - 1]), end))
}

/// The member value starting at `at` (after space), and the index past it.
fn value(bytes: &[u8], at: usize) -> Option<(Value, usize)> {
    match *bytes.get(at)? {
        b'"' => {
            let (text, end) = string(bytes, at)?;
            Some((Value::Text(text), end))
        }
        b'-' | b'0'..=b'9' => {
            let end = json::number(bytes, at)?;
            let text = String::from_utf8_lossy(&bytes[at..end]).into_owned();
            Some((Value::Number(text), end))
        }
        b'n' => Some((Value::Null, json::literal(bytes, at, b"null")?)),
        b't' => Some((Value::Bool(true), json::literal(bytes, at, b"true")?)),
        b'f' => Some((Value::Bool(false), json::literal(bytes, at, b"false")?)),
        b'[' => {
            let mut items = Vec::new();
            let mut at = skip_space(bytes, at + 1);
            if bytes.get(at) == Some(&b']') {
                return Some((Value::List(items), at + 1));
            }
            loop {
                at = skip_space(bytes, at);
                let (item, end) = match *bytes.get(at)? {
                    b'"' => {
                        let (text, end) = string(bytes, at)?;
                        (Item::Text(text), end)
                    }
                    b'n' => (Item::Null, json::literal(bytes, at, b"null")?),
                    b'{' => {
                        let end = json::value_end(bytes, at)?;
                        (Item::Object(bytes[at..end].to_vec()), end)
                    }
                    _ => (Item::Other, json::value_end(bytes, at)?),
                };
                items.push(item);
                at = skip_space(bytes, end);
                match bytes.get(at)? {
                    b',' => at += 1,
                    b']' => return Some((Value::List(items), at + 1)),
                    _ => return None,
                }
            }
        }
        b'{' => {
            let end = json::value_end(bytes, at)?;
            Some((Value::Object(bytes[at..end].to_vec()), end))
        }
        _ => Some((Value::Other, json::value_end(bytes, at)?)),
    }
}

fn hex4(digits: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(digits).ok()?;
    if digits.len() == 4 {
        u32::from_str_radix(text, 16).ok()
    } else {
        None
    }
}

/// Each byte that isn't part of a UTF-8 character reads as U+FFFD.
fn push_bytes(out: &mut String, mut bytes: &[u8]) {
    loop {
        match std::str::from_utf8(bytes) {
            Ok(text) => {
                out.push_str(text);
                return;
            }
            Err(error) => {
                let (valid, rest) = bytes.split_at(error.valid_up_to());
                out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                let bad = error.error_len().unwrap_or(rest.len());
                out.extend(std::iter::repeat('\u{fffd}').take(bad));
                bytes = &rest[bad..];
            }
        }
    }
}

/// The text of a string's body, already known to be well formed.
fn unquote(raw: &[u8]) -> String {
    let mut out = String::new();
    let mut at = 0;
    while at < raw.len() {
        if raw[at] != b'\\' {
            let end = raw[at..]
                .iter()
                .position(|&b| b == b'\\')
                .map_or(raw.len(), |found| at + found);
            push_bytes(&mut out, &raw[at..end]);
            at = end;
            continue;
        }
        let Some(&escape) = raw.get(at + 1) else {
            break;
        };
        at += 2;
        out.push(match escape {
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let unit = raw.get(at..at + 4).and_then(hex4).unwrap_or(0xfffd);
                at += 4;
                match unit {
                    0xd800..=0xdbff => {
                        let low = (raw.get(at..at + 2) == Some(&b"\\u"[..]))
                            .then(|| raw.get(at + 2..at + 6).and_then(hex4))
                            .flatten()
                            .filter(|low| (0xdc00..=0xdfff).contains(low));
                        match low {
                            Some(low) => {
                                at += 6;
                                char::from_u32(0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00))
                                    .unwrap_or('\u{fffd}')
                            }
                            None => '\u{fffd}',
                        }
                    }
                    _ => char::from_u32(unit).unwrap_or('\u{fffd}'),
                }
            }
            other => char::from(other),
        });
    }
    out
}

/// Whether a member's name is `field`, by simple case folding. A field's name
/// is lower-case ASCII, and only the long s and the Kelvin sign fold into it
/// from outside ASCII.
fn named(member: &str, field: &str) -> bool {
    member
        .chars()
        .map(|c| match c {
            '\u{17f}' => 's',
            '\u{212a}' => 'k',
            c => c.to_ascii_lowercase(),
        })
        .eq(field.chars())
}

fn text(slot: &mut String, value: &Value, bad: &mut bool) {
    match value {
        Value::Text(text) => slot.clone_from(text),
        Value::Null => {}
        _ => *bad = true,
    }
}

fn flag(slot: &mut bool, value: &Value, bad: &mut bool) {
    match value {
        Value::Bool(flag) => *slot = *flag,
        Value::Null => {}
        _ => *bad = true,
    }
}

fn count(slot: &mut u64, value: &Value, bad: &mut bool) {
    match value {
        Value::Number(digits) => match digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse::<u64>().ok())
            .flatten()
        {
            Some(number) => *slot = number,
            None => *bad = true,
        },
        Value::Null => {}
        _ => *bad = true,
    }
}

/// A list read where one was read already reuses the storage by position: a
/// slot keeps its text where the new element is null or doesn't fit, and slots
/// past a shorter list are kept for a later longer one. Only null, or an empty
/// list, starts storage afresh. `storage` is that storage, `slot` what is
/// read.
fn list(slot: &mut Option<Vec<String>>, storage: &mut Vec<String>, value: &Value, bad: &mut bool) {
    match value {
        Value::Null => {
            *slot = None;
            storage.clear();
        }
        Value::List(items) if items.is_empty() => {
            *slot = Some(Vec::new());
            storage.clear();
        }
        Value::List(items) => {
            if storage.len() < items.len() {
                storage.resize(items.len(), String::new());
            }
            for (kept, item) in storage.iter_mut().zip(items) {
                match item {
                    Item::Text(text) => kept.clone_from(text),
                    Item::Null => {}
                    Item::Other | Item::Object(_) => *bad = true,
                }
            }
            *slot = Some(storage[..items.len()].to_vec());
        }
        _ => *bad = true,
    }
}

/// Reads each member of the object in `payload` in order into `message`.
fn read<T>(
    payload: &[u8],
    mut message: T,
    mut member: impl FnMut(&mut T, &str, &Value, &mut bool),
) -> Decoded<T> {
    let mut bad = false;
    if !members(payload, &mut |name, value| {
        member(&mut message, name, value, &mut bad)
    }) {
        // not an object: nothing more is read
        bad = true;
    }
    Decoded {
        message,
        bad_field: bad,
    }
}

/// Calls `each` with every member of the object that is all of `bytes`, and
/// says whether it was one. Members before a fault have been handed over.
fn members(bytes: &[u8], each: &mut dyn FnMut(&str, &Value)) -> bool {
    let mut at = skip_space(bytes, 0);
    if bytes.get(at) != Some(&b'{') {
        return false;
    }
    at = skip_space(bytes, at + 1);
    if bytes.get(at) == Some(&b'}') {
        return skip_space(bytes, at + 1) == bytes.len();
    }
    loop {
        at = skip_space(bytes, at);
        if bytes.get(at) != Some(&b'"') {
            return false;
        }
        let Some((name, end)) = string(bytes, at) else {
            return false;
        };
        at = skip_space(bytes, end);
        if bytes.get(at) != Some(&b':') {
            return false;
        }
        at = skip_space(bytes, at + 1);
        let Some((value, end)) = value(bytes, at) else {
            return false;
        };
        each(&name, &value);
        at = skip_space(bytes, end);
        match bytes.get(at) {
            Some(b',') => at += 1,
            Some(b'}') => return skip_space(bytes, at + 1) == bytes.len(),
            _ => return false,
        }
    }
}

/// What a session service advertises at `GET /v1/capabilities`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    /// An attach enforces an expected session ID.
    pub attach_identity: bool,
}

/// A session service's refusal, the body of a non-success reply.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ApiError {
    pub error: String,
    pub kind: String,
}

/// What a send or stop that did something reports of itself, the part of its
/// reply a refusal is told by. Its other members are not read here.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Outcome {
    pub outcome: String,
    pub detail: String,
}

/// An operation result's JSON object, as far as its outcome and detail.
pub fn read_outcome(payload: &[u8]) -> Decoded<Outcome> {
    read(payload, Outcome::default(), |m, name, value, bad| {
        if named(name, "outcome") {
            text(&mut m.outcome, value, bad);
        } else if named(name, "detail") {
            text(&mut m.detail, value, bad);
        }
    })
}

/// A capabilities reply's JSON object.
pub fn read_capabilities(payload: &[u8]) -> Decoded<Capabilities> {
    read(payload, Capabilities::default(), |m, name, value, bad| {
        if named(name, "attach_identity") {
            flag(&mut m.attach_identity, value, bad);
        }
    })
}

/// A refusal's JSON object.
pub fn read_api_error(payload: &[u8]) -> Decoded<ApiError> {
    read(payload, ApiError::default(), |m, name, value, bad| {
        if named(name, "error") {
            text(&mut m.error, value, bad);
        } else if named(name, "kind") {
            text(&mut m.kind, value, bad);
        }
    })
}

/// A control frame's payload.
pub fn read_control(payload: &[u8]) -> Decoded<ControlMsg> {
    read(payload, ControlMsg::default(), |m, name, value, bad| {
        if named(name, "op") {
            text(&mut m.op, value, bad);
        } else if named(name, "event") {
            text(&mut m.event, value, bad);
        } else if named(name, "epoch") {
            count(&mut m.epoch, value, bad);
        } else if named(name, "reason") {
            text(&mut m.reason, value, bad);
        }
    })
}

/// A presence frame's payload.
pub fn read_presence(payload: &[u8]) -> Decoded<PresenceMsg> {
    let mut storage = Vec::new();
    read(payload, PresenceMsg::default(), |m, name, value, bad| {
        if named(name, "session") {
            text(&mut m.session, value, bad);
        } else if named(name, "viewers") {
            list(&mut m.viewers, &mut storage, value, bad);
        } else if named(name, "controller") {
            text(&mut m.controller, value, bad);
        } else if named(name, "epoch") {
            count(&mut m.epoch, value, bad);
        } else if named(name, "you") {
            text(&mut m.you, value, bad);
        }
    })
}

/// A state frame's payload.
pub fn read_state(payload: &[u8]) -> Decoded<AgentState> {
    read(payload, AgentState::default(), state_member)
}

fn state_member(m: &mut AgentState, name: &str, value: &Value, bad: &mut bool) {
    if named(name, "state") {
        text(&mut m.state, value, bad);
    } else if named(name, "detail") {
        text(&mut m.detail, value, bad);
    } else if named(name, "seen") {
        text(&mut m.seen, value, bad);
    } else if named(name, "seq") {
        count(&mut m.seq, value, bad);
    } else if named(name, "state_seq") {
        count(&mut m.state_seq, value, bad);
    } else if named(name, "accepted_input") {
        text(&mut m.accepted_input, value, bad);
    }
}

/// An operation an adapter's effect has left with an unknown outcome.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HeldOp {
    pub id: String,
    pub age_seconds: i64,
}

/// A session as `show` and `ls` give it
/// (`contracts/v1/session/view.json`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SessionView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub running: bool,
    pub exit_code: Option<i64>,
    pub last_output: String,
    pub cols: u16,
    pub rows: u16,
    pub controller: String,
    pub epoch: u64,
    pub viewers: Option<Vec<String>>,
    pub program: String,
    pub dir: String,
    pub agent: AgentState,
    pub host: String,
    pub uid: i64,
    pub user: String,
    pub generation: i64,
    pub outcome: String,
    pub state_channel: bool,
    pub held_operations: Option<Vec<HeldOp>>,
}

/// A whole number that fits 64 bits, as a Go `int` is read: digits and an
/// optional sign, no fraction or exponent.
fn whole(text: &str) -> Option<i64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn int(slot: &mut i64, value: &Value, bad: &mut bool) {
    match value {
        Value::Number(text) => match whole(text) {
            Some(number) => *slot = number,
            None => *bad = true,
        },
        Value::Null => {}
        _ => *bad = true,
    }
}

fn width(slot: &mut u16, value: &Value, bad: &mut bool) {
    match value {
        Value::Number(text) => match text
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| text.parse::<u16>().ok())
            .flatten()
        {
            Some(number) => *slot = number,
            None => *bad = true,
        },
        Value::Null => {}
        _ => *bad = true,
    }
}

/// A number behind a pointer: null clears it, and any other value first
/// allocates it (to zero), whether or not it then fits.
fn exit_code(slot: &mut Option<i64>, value: &Value, bad: &mut bool) {
    if matches!(value, Value::Null) {
        *slot = None;
        return;
    }
    let held = slot.get_or_insert(0);
    int(held, value, bad);
    if !matches!(value, Value::Number(_)) {
        *bad = true;
    }
}

/// An object read into a struct that may already hold one: member by member.
fn nested(value: &Value, bad: &mut bool, mut member: impl FnMut(&str, &Value, &mut bool)) {
    match value {
        Value::Object(bytes) => {
            let mut inner_bad = false;
            if !members(bytes, &mut |name, value| {
                member(name, value, &mut inner_bad)
            }) {
                inner_bad = true;
            }
            *bad |= inner_bad;
        }
        Value::Null => {}
        _ => *bad = true,
    }
}

fn held_member(m: &mut HeldOp, name: &str, value: &Value, bad: &mut bool) {
    if named(name, "id") {
        text(&mut m.id, value, bad);
    } else if named(name, "age_seconds") {
        int(&mut m.age_seconds, value, bad);
    }
}

/// A list of operations, reusing the slots a list given before left, as the
/// reference does for any list.
fn held_list(
    slot: &mut Option<Vec<HeldOp>>,
    storage: &mut Vec<HeldOp>,
    value: &Value,
    bad: &mut bool,
) {
    match value {
        Value::Null => {
            *slot = None;
            storage.clear();
        }
        Value::List(items) if items.is_empty() => {
            *slot = Some(Vec::new());
            storage.clear();
        }
        Value::List(items) => {
            if storage.len() < items.len() {
                storage.resize(items.len(), HeldOp::default());
            }
            for (kept, item) in storage.iter_mut().zip(items) {
                match item {
                    Item::Null => {}
                    Item::Object(bytes) => {
                        let mut inner_bad = false;
                        if !members(bytes, &mut |name, value| {
                            held_member(kept, name, value, &mut inner_bad)
                        }) {
                            inner_bad = true;
                        }
                        *bad |= inner_bad;
                    }
                    _ => *bad = true,
                }
            }
            *slot = Some(storage[..items.len()].to_vec());
        }
        _ => *bad = true,
    }
}

/// The lists a view's members read into, kept between members so a later list
/// reuses an earlier one's slots.
#[derive(Default)]
struct ViewStorage {
    viewers: Vec<String>,
    held: Vec<HeldOp>,
}

/// One member of a session's JSON object.
fn view_member(
    m: &mut SessionView,
    storage: &mut ViewStorage,
    name: &str,
    value: &Value,
    bad: &mut bool,
) {
    if named(name, "id") {
        text(&mut m.id, value, bad);
    } else if named(name, "name") {
        text(&mut m.name, value, bad);
    } else if named(name, "kind") {
        text(&mut m.kind, value, bad);
    } else if named(name, "running") {
        flag(&mut m.running, value, bad);
    } else if named(name, "exit_code") {
        exit_code(&mut m.exit_code, value, bad);
    } else if named(name, "last_output") {
        text(&mut m.last_output, value, bad);
    } else if named(name, "cols") {
        width(&mut m.cols, value, bad);
    } else if named(name, "rows") {
        width(&mut m.rows, value, bad);
    } else if named(name, "controller") {
        text(&mut m.controller, value, bad);
    } else if named(name, "epoch") {
        count(&mut m.epoch, value, bad);
    } else if named(name, "viewers") {
        list(&mut m.viewers, &mut storage.viewers, value, bad);
    } else if named(name, "program") {
        text(&mut m.program, value, bad);
    } else if named(name, "dir") {
        text(&mut m.dir, value, bad);
    } else if named(name, "agent") {
        nested(value, bad, |name, value, bad| {
            state_member(&mut m.agent, name, value, bad)
        });
    } else if named(name, "host") {
        text(&mut m.host, value, bad);
    } else if named(name, "uid") {
        int(&mut m.uid, value, bad);
    } else if named(name, "user") {
        text(&mut m.user, value, bad);
    } else if named(name, "generation") {
        int(&mut m.generation, value, bad);
    } else if named(name, "outcome") {
        text(&mut m.outcome, value, bad);
    } else if named(name, "state_channel") {
        flag(&mut m.state_channel, value, bad);
    } else if named(name, "held_operations") {
        held_list(&mut m.held_operations, &mut storage.held, value, bad);
    }
}

/// A session's JSON object, as the service gives it.
pub fn read_session_view(payload: &[u8]) -> Decoded<SessionView> {
    let mut storage = ViewStorage::default();
    read(payload, SessionView::default(), |m, name, value, bad| {
        view_member(m, &mut storage, name, value, bad)
    })
}

/// A create's reply: the session as `show` gives it, with `created` beside its
/// members (`contracts/v1/session/created.json`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Created {
    pub view: SessionView,
    /// True: this call created the session. False is the service saying this
    /// operation had already created it, but also what a reply that gives no
    /// `created`, or a null one, reads as: don't infer a replay from false alone.
    pub created: bool,
}

/// A create's JSON reply.
pub fn read_created(payload: &[u8]) -> Decoded<Created> {
    let mut storage = ViewStorage::default();
    read(payload, Created::default(), |m, name, value, bad| {
        if named(name, "created") {
            flag(&mut m.created, value, bad);
        } else {
            view_member(&mut m.view, &mut storage, name, value, bad);
        }
    })
}

/// What a send or a stop did, as the service replies
/// (`contracts/v1/session/result.json`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OpResult {
    pub session: String,
    pub outcome: String,
    pub detail: String,
    /// A send's: how it was written, and its input's ID.
    pub mode: String,
    pub input_id: String,
    /// A send's grant epoch after it.
    pub epoch: u64,
    pub queued: bool,
    pub written: bool,
    /// A send's acceptance: yes, pending or unsupported.
    pub accepted: String,
    /// A stop's readback.
    pub leader: String,
    pub group: String,
    pub group_killed: bool,
}

/// A send's or a stop's JSON reply. A member it doesn't know is ignored.
pub fn read_op_result(payload: &[u8]) -> Decoded<OpResult> {
    read(payload, OpResult::default(), |m, name, value, bad| {
        if named(name, "session") {
            text(&mut m.session, value, bad);
        } else if named(name, "outcome") {
            text(&mut m.outcome, value, bad);
        } else if named(name, "detail") {
            text(&mut m.detail, value, bad);
        } else if named(name, "mode") {
            text(&mut m.mode, value, bad);
        } else if named(name, "input_id") {
            text(&mut m.input_id, value, bad);
        } else if named(name, "epoch") {
            count(&mut m.epoch, value, bad);
        } else if named(name, "queued") {
            flag(&mut m.queued, value, bad);
        } else if named(name, "written") {
            flag(&mut m.written, value, bad);
        } else if named(name, "accepted") {
            text(&mut m.accepted, value, bad);
        } else if named(name, "leader") {
            text(&mut m.leader, value, bad);
        } else if named(name, "group") {
            text(&mut m.group, value, bad);
        } else if named(name, "group_killed") {
            flag(&mut m.group_killed, value, bad);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fold_as_the_reference_folds() {
        assert!(named("OP", "op"));
        assert!(named("\u{17f}tate", "state"));
        assert!(!named("stateseq", "state_seq"));
        assert!(!named("state-seq", "state_seq"));
        assert!(!named("\u{fffd}p", "op"));
    }

    #[test]
    fn strings_read_as_the_reference_reads_them() {
        let read = |raw: &[u8]| unquote(raw);
        assert_eq!(read(b"\\ud83d\\ude00"), "\u{1f600}");
        assert_eq!(read(b"\\ud800x"), "\u{fffd}x");
        assert_eq!(read(b"\\udc00\\ud800"), "\u{fffd}\u{fffd}");
        assert_eq!(read(b"\\ud800\\u0041"), "\u{fffd}A");
        // two bytes of a cut-off character read as two replacements
        assert_eq!(read(b"a\xe2\x82b"), "a\u{fffd}\u{fffd}b");
    }

    #[test]
    fn nesting_costs_no_stack() {
        // far deeper than a frame can carry, in members nobody asked for
        let depth = 1_000_000;
        let nested = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        let payload = format!("{{\"op\":\"take\",\"x\":{nested},\"y\":[{nested}]}}");
        let read = read_control(payload.as_bytes());
        assert_eq!(read.message.op, "take");
        assert!(!read.bad_field);
        let unclosed = format!("{{\"x\":{}", "[".repeat(depth));
        assert!(read_control(unclosed.as_bytes()).bad_field);
    }

    #[test]
    fn a_list_keeps_its_storage_past_a_shorter_one() {
        let read = read_presence(
            br#"{"viewers":["a","b","c"],"viewers":["x"],"viewers":[null,null,null]}"#,
        );
        assert_eq!(
            read.message.viewers,
            Some(vec!["x".into(), "b".into(), "c".into()])
        );
        let read = read_presence(br#"{"viewers":["a","b"],"viewers":[],"viewers":[null,null]}"#);
        assert_eq!(
            read.message.viewers,
            Some(vec![String::new(), String::new()])
        );
    }

    #[test]
    fn a_list_reuses_its_elements() {
        let read = read_presence(br#"{"viewers":["a","b"],"viewers":[null,1]}"#);
        assert_eq!(
            read.message.viewers,
            Some(vec!["a".to_owned(), "b".to_owned()])
        );
        assert!(read.bad_field);
    }

    #[test]
    fn capabilities_and_refusals_read_as_the_reference_reads_them() {
        let yes = read_capabilities(br#"{"attach_identity":true}"#);
        assert!(yes.message.attach_identity && !yes.bad_field);
        let spelled = read_capabilities(br#"{"Attach_Identity":true,"x":[1]}"#);
        assert!(spelled.message.attach_identity && !spelled.bad_field);
        for bad in [
            &br#"{"attach_identity":"yes"}"#[..],
            b"not json",
            b"[]",
            b"",
        ] {
            let read = read_capabilities(bad);
            assert!(read.bad_field && !read.message.attach_identity);
        }
        let refusal = read_api_error(br#"{"error":"stale on purpose","kind":"stale"}"#);
        assert_eq!(refusal.message.kind, "stale");
        assert_eq!(refusal.message.error, "stale on purpose");
        assert!(!refusal.bad_field);
    }

    #[test]
    fn counts_are_digits_that_fit() {
        let read = |text: &str| read_control(format!("{{\"epoch\":{text}}}").as_bytes());
        assert_eq!(read("7").message.epoch, 7);
        for bad in ["-0", "1e2", "1.0", "18446744073709551616"] {
            assert!(read(bad).bad_field, "{bad}");
        }
    }
}
