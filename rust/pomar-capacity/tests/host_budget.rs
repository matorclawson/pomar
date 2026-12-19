use pomar_capacity::host::Host;
use serde_json::{json, Value};

#[test]
fn go_host_budget_cases() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../../../contracts/v1/cases/host-budget.json")).unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let pair = |field: &str| {
            let v = &case[field];
            (v[0].as_i64().unwrap(), v[1].as_i64().unwrap())
        };
        let (cpu, memory) = pair("hardware");
        let host = Host::from_hardware(cpu, memory);
        assert_eq!(
            json!([host.cpu_slots, host.memory_bytes]),
            case["available"],
            "{}",
            case["id"]
        );
        assert!(!host.budget);
        let (cpu, memory) = pair("request");
        match host.with_budget(cpu, memory) {
            Ok(limited) => {
                assert_eq!(case["code"], "ok");
                assert!(case["error"].is_null(), "{}", case["id"]);
                assert_eq!(
                    limited,
                    Host {
                        cpu_slots: cpu,
                        memory_bytes: memory,
                        budget: true
                    }
                );
            }
            Err(error) => {
                assert_eq!(Some(error.code()), case["code"].as_str(), "{}", case["id"]);
                assert_eq!(
                    error.to_string(),
                    case["error"].as_str().expect("unexpected refusal"),
                    "{}",
                    case["id"]
                );
            }
        }
    }
}
