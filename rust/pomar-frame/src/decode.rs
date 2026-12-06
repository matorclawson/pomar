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
//! What the reference does with an array element of the wrong type is not
//! pinned by the contract: the element reads as empty and is reported.

use crate::json;
use crate::{AgentState, ControlMsg, PresenceMsg};

/// What was read, and whether a member didn't fit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decoded<T> {
    pub message: T,
    pub bad_field: bool,
}

enum Value {
    Null,
    Bool,
    Number(String),
    Text(String),
    List(Vec<Value>),
    Object(Vec<(String, Value)>),
}

/// Far past what a meta frame's bound allows.
const MAX_DEPTH: usize = 4096;

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    while matches!(bytes.get(at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        at += 1;
    }
    at
}

/// The value starting at `at` (after space), and the index past it.
fn parse(bytes: &[u8], at: usize, depth: usize) -> Option<(Value, usize)> {
    if depth > MAX_DEPTH {
        return None;
    }
    let at = skip_space(bytes, at);
    match *bytes.get(at)? {
        b'{' => {
            let mut members = Vec::new();
            let mut at = skip_space(bytes, at + 1);
            if bytes.get(at) == Some(&b'}') {
                return Some((Value::Object(members), at + 1));
            }
            loop {
                at = skip_space(bytes, at);
                if bytes.get(at) != Some(&b'"') {
                    return None;
                }
                let end = json::string(bytes, at)?;
                let name = unquote(&bytes[at + 1..end - 1]);
                at = skip_space(bytes, end);
                if bytes.get(at) != Some(&b':') {
                    return None;
                }
                let (value, end) = parse(bytes, at + 1, depth + 1)?;
                members.push((name, value));
                at = skip_space(bytes, end);
                match bytes.get(at)? {
                    b',' => at += 1,
                    b'}' => return Some((Value::Object(members), at + 1)),
                    _ => return None,
                }
            }
        }
        b'[' => {
            let mut items = Vec::new();
            let mut at = skip_space(bytes, at + 1);
            if bytes.get(at) == Some(&b']') {
                return Some((Value::List(items), at + 1));
            }
            loop {
                let (value, end) = parse(bytes, at, depth + 1)?;
                items.push(value);
                at = skip_space(bytes, end);
                match bytes.get(at)? {
                    b',' => at += 1,
                    b']' => return Some((Value::List(items), at + 1)),
                    _ => return None,
                }
            }
        }
        b'"' => {
            let end = json::string(bytes, at)?;
            Some((Value::Text(unquote(&bytes[at + 1..end - 1])), end))
        }
        b'-' | b'0'..=b'9' => {
            let end = json::number(bytes, at)?;
            let text = String::from_utf8_lossy(&bytes[at..end]).into_owned();
            Some((Value::Number(text), end))
        }
        b't' => Some((Value::Bool, json::literal(bytes, at, b"true")?)),
        b'f' => Some((Value::Bool, json::literal(bytes, at, b"false")?)),
        b'n' => Some((Value::Null, json::literal(bytes, at, b"null")?)),
        _ => None,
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

fn list(slot: &mut Option<Vec<String>>, value: &Value, bad: &mut bool) {
    match value {
        Value::Null => *slot = None,
        Value::List(items) => {
            *slot = Some(
                items
                    .iter()
                    .map(|item| match item {
                        Value::Text(text) => text.clone(),
                        Value::Null => String::new(),
                        _ => {
                            *bad = true;
                            String::new()
                        }
                    })
                    .collect(),
            );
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
    match parse(payload, 0, 0) {
        Some((Value::Object(members), end)) if skip_space(payload, end) == payload.len() => {
            for (name, value) in &members {
                member(&mut message, name, value, &mut bad);
            }
        }
        // not a frame's payload: nothing is read
        _ => bad = true,
    }
    Decoded {
        message,
        bad_field: bad,
    }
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
    read(payload, PresenceMsg::default(), |m, name, value, bad| {
        if named(name, "session") {
            text(&mut m.session, value, bad);
        } else if named(name, "viewers") {
            list(&mut m.viewers, value, bad);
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
    read(payload, AgentState::default(), |m, name, value, bad| {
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
    fn counts_are_digits_that_fit() {
        let read = |text: &str| read_control(format!("{{\"epoch\":{text}}}").as_bytes());
        assert_eq!(read("7").message.epoch, 7);
        for bad in ["-0", "1e2", "1.0", "18446744073709551616"] {
            assert!(read(bad).bad_field, "{bad}");
        }
    }
}
