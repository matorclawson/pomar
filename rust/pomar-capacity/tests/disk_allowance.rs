use pomar_capacity::disk::DiskAllowance;
use serde_json::{json, Value};

#[test]
fn go_disk_allowance_cases() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/disk-allowance.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let allowance = DiskAllowance::from_observation(
            c["used"].as_i64().unwrap(),
            c["available"].as_i64().unwrap(),
            c["shared"].as_bool().unwrap(),
            c["percent"].as_i64().unwrap(),
            c["source"].as_str().unwrap(),
        );
        let code = allowance.as_ref().err().map_or("ok", |e| e.code());
        assert_eq!(Some(code), c["code"].as_str(), "{}", c["id"]);
        let result = allowance.ok().map(|d| {
            json!({
                "allowance":d.allowance_bytes, "floor":d.floor_bytes,
                "percent":d.fill_limit.percent, "source":d.fill_limit.source
            })
        });
        assert_eq!(json!(result), c["expected"], "{}", c["id"]);
    }
}
