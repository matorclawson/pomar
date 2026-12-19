//! Runs contracts/v1/terminal/meta-decode.json.

use pomar_frame::{
    read_control, read_frame, read_presence, read_state, write_meta, Message, Version,
};
use serde_json::Value;

const CONTRACT: &str = include_str!("../../../contracts/v1/terminal/meta-decode.json");

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2) && text.bytes().all(|b| b.is_ascii_hexdigit()));
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

#[test]
fn meta_decode() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let cases = contract["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().expect("a name");
        let kind = case["kind"].as_str().expect("a kind").as_bytes()[0];
        let input = case["input"].as_str().expect("an input").as_bytes();
        let want = case["want"].as_object().expect("want");
        for key in want.keys() {
            assert!(["rule", "bytes"].contains(&key.as_str()), "{name}: {key}");
        }

        // the frame check comes first, so a bad field is never invalid JSON
        let mut framed = vec![kind, (input.len() >> 8) as u8, input.len() as u8];
        framed.extend_from_slice(input);
        let frame = read_frame(&mut framed.as_slice(), Version::V2)
            .unwrap_or_else(|error| panic!("{name}: the input is not a frame: {error}"));

        let (message, bad) = match kind {
            b'c' => {
                let d = read_control(&frame.payload);
                (Message::Control(d.message), d.bad_field)
            }
            b'p' => {
                let d = read_presence(&frame.payload);
                (Message::Presence(d.message), d.bad_field)
            }
            b's' => {
                let d = read_state(&frame.payload);
                (Message::State(d.message), d.bad_field)
            }
            other => panic!("{name}: no message of kind {other}"),
        };
        let rule = want.get("rule").map(|rule| rule.as_str().expect("a rule"));
        assert_eq!(bad, rule == Some("bad_field"), "{name}: rule");
        assert!(
            rule.is_none() || rule == Some("bad_field"),
            "{name}: {rule:?}"
        );

        let mut written = Vec::new();
        write_meta(&mut written, &message).expect("a message that fits");
        let expected: Vec<u8> = want["bytes"]
            .as_array()
            .expect("bytes")
            .iter()
            .flat_map(|part| hex(part.as_str().expect("hex")))
            .collect();
        assert_eq!(written, expected, "{name}: read as");
    }
}
