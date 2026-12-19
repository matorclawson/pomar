//! Runs contracts/v1/terminal/frames.json.

use pomar_frame::{
    read_frame, write_frame, write_meta, AgentState, ControlMsg, FrameError, Message, PresenceMsg,
    Version,
};
use serde_json::{Map, Value};

const CONTRACT: &str = include_str!("../../../contracts/v1/terminal/frames.json");

fn object<'a>(value: &'a Value, allowed: &[&str]) -> &'a Map<String, Value> {
    let map = value.as_object().expect("an object");
    for key in map.keys() {
        assert!(allowed.contains(&key.as_str()), "unknown member {key}");
    }
    map
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a string")
}

fn list(value: &Value) -> &[Value] {
    value.as_array().expect("an array")
}

fn hex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2) && text.bytes().all(|b| b.is_ascii_hexdigit()),
        "not hex"
    );
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

/// Bytes as contracts/v1 writes them: parts joined in order, each a hex
/// string or one byte repeated.
fn bytes(value: Option<&Value>) -> Vec<u8> {
    let mut out = Vec::new();
    for part in value.map(list).unwrap_or_default() {
        if let Some(s) = part.as_str() {
            out.extend(hex(s));
            continue;
        }
        let repeat = object(part, &["repeat", "count"]);
        let byte = hex(text(&repeat["repeat"]));
        let count = repeat["count"].as_u64().expect("a count");
        assert!(
            byte.len() == 1 && count >= 1,
            "a repeat is one byte, at least once"
        );
        out.extend(std::iter::repeat_n(
            byte[0],
            usize::try_from(count).expect("a count"),
        ));
    }
    out
}

fn sections() -> Value {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    for name in ["decode", "encode", "writes", "messages"] {
        assert!(!list(&contract[name]).is_empty(), "{name} is empty");
    }
    contract
}

#[test]
fn decode() {
    for case in list(&sections()["decode"]) {
        let case = object(case, &["name", "readers", "input", "want"]);
        let name = text(&case["name"]);
        let want = object(&case["want"], &["kind", "rule", "payload", "left"]);
        let readers = list(&case["readers"]);
        assert!(!readers.is_empty(), "{name}: no reader");
        for reader in readers {
            let version = match reader.as_u64() {
                Some(1) => Version::V1,
                Some(2) => Version::V2,
                _ => panic!("{name}: no such version"),
            };
            let input = bytes(case.get("input"));
            let mut rest = input.as_slice();
            let got = read_frame(&mut rest, version);
            let left = want.get("left").and_then(Value::as_u64).unwrap_or(0);
            assert_eq!(rest.len() as u64, left, "{name}: unread bytes");
            match (got, want.get("rule")) {
                (Err(error), Some(rule)) => {
                    assert_eq!(error.rule(), Some(text(rule)), "{name}");
                }
                (Ok(frame), None) => {
                    assert_eq!([frame.kind], text(&want["kind"]).as_bytes(), "{name}");
                    assert_eq!(frame.payload, bytes(want.get("payload")), "{name}");
                }
                (got, rule) => panic!("{name}: got {got:?}, want rule {rule:?}"),
            }
        }
    }
}

fn check_written(name: &str, got: Result<(), FrameError>, written: &[u8], want: &Value) {
    let want = object(want, &["rule", "bytes"]);
    match (got, want.get("rule")) {
        (Err(error), Some(rule)) => {
            assert_eq!(error.rule(), Some(text(rule)), "{name}");
            assert!(written.is_empty(), "{name}: wrote on refusal");
        }
        (Ok(()), None) => assert_eq!(written, bytes(want.get("bytes")), "{name}"),
        (got, rule) => panic!("{name}: got {got:?}, want rule {rule:?}"),
    }
}

#[test]
fn encode() {
    for case in list(&sections()["encode"]) {
        let case = object(case, &["name", "kind", "payload", "want"]);
        let name = text(&case["name"]);
        let kind = text(&case["kind"]).as_bytes()[0];
        let mut written = Vec::new();
        let got = write_frame(&mut written, kind, &bytes(case.get("payload")));
        check_written(name, got, &written, &case["want"]);
    }
}

fn string(map: &Map<String, Value>, key: &str) -> String {
    map.get(key).map(text).unwrap_or_default().to_owned()
}

fn number(map: &Map<String, Value>, key: &str) -> u64 {
    map.get(key)
        .map(|value| value.as_u64().expect("a count"))
        .unwrap_or(0)
}

fn message(kind: &str, value: &Value) -> Message {
    match kind {
        "c" => {
            let m = object(value, &["op", "event", "epoch", "reason"]);
            Message::Control(ControlMsg {
                op: string(m, "op"),
                event: string(m, "event"),
                epoch: number(m, "epoch"),
                reason: string(m, "reason"),
            })
        }
        "p" => {
            let m = object(value, &["session", "viewers", "controller", "epoch", "you"]);
            Message::Presence(PresenceMsg {
                session: string(m, "session"),
                viewers: (!m["viewers"].is_null()).then(|| {
                    list(&m["viewers"])
                        .iter()
                        .map(|v| text(v).to_owned())
                        .collect()
                }),
                controller: string(m, "controller"),
                epoch: number(m, "epoch"),
                you: string(m, "you"),
            })
        }
        "s" => {
            let m = object(
                value,
                &[
                    "state",
                    "detail",
                    "seen",
                    "seq",
                    "state_seq",
                    "accepted_input",
                ],
            );
            Message::State(AgentState {
                state: string(m, "state"),
                detail: string(m, "detail"),
                seen: string(m, "seen"),
                seq: number(m, "seq"),
                state_seq: number(m, "state_seq"),
                accepted_input: string(m, "accepted_input"),
            })
        }
        other => panic!("no message of kind {other}"),
    }
}

#[test]
fn messages() {
    for case in list(&sections()["messages"]) {
        let case = object(case, &["name", "kind", "message", "want"]);
        let name = text(&case["name"]);
        let message = message(text(&case["kind"]), &case["message"]);
        let mut written = Vec::new();
        let got = write_meta(&mut written, &message);
        check_written(name, got, &written, &case["want"]);
    }
}

/// Takes at most the next count of each write call.
struct Short {
    takes: std::vec::IntoIter<usize>,
    got: Vec<u8>,
}

impl std::io::Write for Short {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let count = self
            .takes
            .next()
            .expect("one write too many")
            .min(bytes.len());
        self.got.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn writes() {
    for case in list(&sections()["writes"]) {
        let case = object(case, &["name", "kind", "payload", "takes", "want"]);
        let name = text(&case["name"]);
        let want = object(&case["want"], &["rule", "written"]);
        let takes: Vec<usize> = list(&case["takes"])
            .iter()
            .map(|n| usize::try_from(n.as_u64().expect("a count")).expect("a count"))
            .collect();
        let mut output = Short {
            takes: takes.into_iter(),
            got: Vec::new(),
        };
        let kind = text(&case["kind"]).as_bytes()[0];
        let got = write_frame(&mut output, kind, &bytes(case.get("payload")));
        assert_eq!(
            got.err().and_then(|error| error.rule()),
            want.get("rule").map(text),
            "{name}"
        );
        assert_eq!(output.got, bytes(want.get("written")), "{name}");
        assert_eq!(output.takes.len(), 0, "{name}: calls unmade");
    }
}
