//! Runs contracts/v1/session/listing.json.

use pomar_frame::{read_listing, Listing, SessionView};
use serde_json::{json, Value};

const CONTRACT: &str = include_str!("../../../contracts/v1/session/listing.json");

/// A view as view.json projects it.
fn project_view(view: &SessionView) -> Value {
    json!({
        "id": view.id,
        "name": view.name,
        "kind": view.kind,
        "running": view.running,
        "exit_code": view.exit_code,
        "last_output": view.last_output,
        "cols": view.cols,
        "rows": view.rows,
        "controller": view.controller,
        "epoch": view.epoch,
        "viewers": view.viewers,
        "program": view.program,
        "dir": view.dir,
        "agent": {
            "state": view.agent.state,
            "detail": view.agent.detail,
            "seen": view.agent.seen,
            "seq": view.agent.seq,
            "state_seq": view.agent.state_seq,
            "accepted_input": view.agent.accepted_input,
        },
        "host": view.host,
        "uid": view.uid,
        "user": view.user,
        "generation": view.generation,
        "outcome": view.outcome,
        "state_channel": view.state_channel,
        "held_operations": view.held_operations.as_ref().map(|held| {
            held.iter()
                .map(|op| json!({"id": op.id, "age_seconds": op.age_seconds}))
                .collect::<Vec<_>>()
        }),
    })
}

/// The listing as the contract projects it: the time as its text, and a list
/// not read as null.
fn project(listing: &Listing) -> Value {
    json!({
        "serve": listing.serve,
        "started": listing.started,
        "root": listing.root,
        "host": listing.host,
        "uid": listing.uid,
        "user": listing.user,
        "sessions": listing
            .sessions
            .as_ref()
            .map(|sessions| sessions.iter().map(project_view).collect::<Vec<_>>()),
        "unrecovered": listing.unrecovered.as_ref().map(|list| {
            list.iter()
                .map(|u| json!({"id": u.id, "name": u.name, "serve": u.serve, "outcome": u.outcome}))
                .collect::<Vec<_>>()
        }),
        "survives": listing.survives,
    })
}

#[test]
fn listing() {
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
        let read = read_listing(input.as_bytes());
        let rule = want.get("rule").map(|rule| rule.as_str().expect("a rule"));
        assert!(
            rule.is_none() || rule == Some("bad_field"),
            "{name}: {rule:?}"
        );
        assert_eq!(read.bad_field, rule.is_some(), "{name}: rule");
        assert_eq!(project(&read.message), want["fields"], "{name}: fields");
    }
}
