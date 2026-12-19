//! Runs contracts/v1/session/result.json.

use pomar_frame::{read_op_result, OpResult};
use serde_json::{json, Value};

const CONTRACT: &str = include_str!("../../../contracts/v1/session/result.json");

/// The result as the contract projects it: flat.
fn project(result: &OpResult) -> Value {
    json!({
        "session": result.session,
        "outcome": result.outcome,
        "detail": result.detail,
        "mode": result.mode,
        "input_id": result.input_id,
        "epoch": result.epoch,
        "queued": result.queued,
        "written": result.written,
        "accepted": result.accepted,
        "leader": result.leader,
        "group": result.group,
        "group_killed": result.group_killed,
    })
}

#[test]
fn op_result() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let cases = contract["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().expect("a name");
        let input = case["input"].as_str().expect("an input");
        let want = case["want"].as_object().expect("want");
        for key in want.keys() {
            assert!(["rule", "fields"].contains(&key.as_str()), "{name}: {key}");
        }
        let read = read_op_result(input.as_bytes());
        let rule = want.get("rule").map(|rule| rule.as_str().expect("a rule"));
        assert!(
            rule.is_none() || rule == Some("bad_field"),
            "{name}: {rule:?}"
        );
        assert_eq!(read.bad_field, rule.is_some(), "{name}: rule");
        assert_eq!(project(&read.message), want["fields"], "{name}: fields");
    }
}
