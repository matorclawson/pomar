//! Runs contracts/v1/session/replies.json.

use pomar_frame::{read_health, read_input_status, read_screen, read_scrollback};
use serde_json::{json, Value};

const CONTRACT: &str = include_str!("../../../contracts/v1/session/replies.json");

#[test]
fn replies() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let cases = contract["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().expect("a name");
        let kind = case["kind"].as_str().expect("a kind");
        let input = case["input"].as_str().expect("an input");
        let want = case["want"].as_object().expect("want");
        for key in want.keys() {
            assert!(["rule", "fields"].contains(&key.as_str()), "{name}: {key}");
        }
        let rule = want.get("rule").map(|rule| rule.as_str().expect("a rule"));
        assert!(
            rule.is_none() || rule == Some("bad_field"),
            "{name}: {rule:?}"
        );
        let (bad, fields) = match kind {
            "input" => {
                let read = read_input_status(input.as_bytes());
                (
                    read.bad_field,
                    json!({
                        "input_id": read.message.input_id,
                        "accepted": read.message.accepted,
                    }),
                )
            }
            "health" => {
                let read = read_health(input.as_bytes());
                let m = read.message;
                (
                    read.bad_field,
                    json!({
                        "possible_panic": m.possible_panic,
                        "possible_readonly_refusal": m.possible_readonly_refusal,
                        "possible_approval_prompt": m.possible_approval_prompt,
                        "last_output": m.last_output,
                        "pattern_version": m.pattern_version,
                    }),
                )
            }
            "screen" => {
                let read = read_screen(input.as_bytes());
                let m = read.message;
                (
                    read.bad_field,
                    json!({
                        "cols": m.cols,
                        "rows": m.rows,
                        "cursor": m.cursor,
                        "title": m.title,
                        "alternate_screen": m.alternate_screen,
                        "lines": m.lines,
                        "offset": m.offset,
                        "running": m.running,
                    }),
                )
            }
            "scrollback" => {
                let read = read_scrollback(input.as_bytes());
                let m = read.message;
                (
                    read.bad_field,
                    json!({"lines": m.lines, "truncated": m.truncated}),
                )
            }
            other => panic!("{name}: unknown kind {other}"),
        };
        assert_eq!(bad, rule.is_some(), "{name}: rule");
        assert_eq!(fields, want["fields"], "{name}: fields");
    }
}
