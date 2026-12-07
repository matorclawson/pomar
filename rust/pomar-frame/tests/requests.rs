//! Runs contracts/v1/session/requests.json.

use pomar_frame::{CreateRequest, SendRequest, StopRequest};
use serde_json::{Map, Value};

const CONTRACT: &str = include_str!("../../../contracts/v1/session/requests.json");

fn only<'a>(value: &'a Value, allowed: &[&str]) -> &'a Map<String, Value> {
    let map = value.as_object().expect("an object");
    for key in map.keys() {
        assert!(allowed.contains(&key.as_str()), "unknown member {key}");
    }
    map
}

fn text(map: &Map<String, Value>, key: &str) -> String {
    map.get(key)
        .map(|v| v.as_str().expect("a string").to_owned())
        .unwrap_or_default()
}

fn flag(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).is_some_and(|v| v.as_bool().expect("a bool"))
}

fn number(map: &Map<String, Value>, key: &str) -> u64 {
    map.get(key).map_or(0, |v| v.as_u64().expect("a number"))
}

fn small(map: &Map<String, Value>, key: &str) -> u16 {
    u16::try_from(number(map, key)).expect("a number that fits sixteen bits")
}

fn signed(map: &Map<String, Value>, key: &str) -> i64 {
    map.get(key).map_or(0, |v| v.as_i64().expect("a number"))
}

fn list(map: &Map<String, Value>, key: &str) -> Option<Vec<String>> {
    map.get(key).map(|v| {
        v.as_array()
            .expect("an array")
            .iter()
            .map(|s| s.as_str().expect("a string").to_owned())
            .collect()
    })
}

#[test]
fn requests_are_written_as_the_contract_says() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let top = only(&contract, &["about", "cases"]);
    let cases = top["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let case = only(case, &["name", "kind", "request", "want"]);
        let name = case["name"].as_str().expect("a name");
        let kind = case["kind"].as_str().expect("a kind");
        let want = case["want"].as_str().expect("a want");
        let members: &[&str] = match kind {
            "stop" => &["operation"],
            "create" => &[
                "operation",
                "name",
                "kind",
                "path",
                "args",
                "env",
                "dir",
                "cols",
                "rows",
                "state_channel",
                "expected_sha256",
                "preserves_install_path",
            ],
            "send" => &[
                "operation",
                "text",
                "take",
                "session",
                "epoch",
                "when_ready",
                "ready_wait_ms",
                "accept_wait_ms",
                "paste",
                "raw",
                "ack_unknown",
            ],
            other => panic!("unknown kind {other}"),
        };
        let r = only(&case["request"], members);
        let got = match kind {
            "stop" => StopRequest {
                operation: text(r, "operation"),
            }
            .to_json(),
            "create" => CreateRequest {
                operation: text(r, "operation"),
                name: text(r, "name"),
                kind: text(r, "kind"),
                path: text(r, "path"),
                args: list(r, "args"),
                env: list(r, "env"),
                dir: text(r, "dir"),
                cols: small(r, "cols"),
                rows: small(r, "rows"),
                state_channel: flag(r, "state_channel"),
                expected_sha256: text(r, "expected_sha256"),
                preserves_install_path: flag(r, "preserves_install_path"),
            }
            .to_json(),
            "send" => SendRequest {
                operation: text(r, "operation"),
                text: text(r, "text"),
                take: flag(r, "take"),
                session: text(r, "session"),
                epoch: r.get("epoch").map(|v| v.as_u64().expect("an epoch")),
                when_ready: flag(r, "when_ready"),
                ready_wait_ms: signed(r, "ready_wait_ms"),
                accept_wait_ms: signed(r, "accept_wait_ms"),
                paste: flag(r, "paste"),
                raw: flag(r, "raw"),
                ack_unknown: flag(r, "ack_unknown"),
            }
            .to_json(),
            other => panic!("unknown kind {other}"),
        };
        assert_eq!(got, want, "{name}");
    }
}
