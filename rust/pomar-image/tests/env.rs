use pomar_image::env::config_env;
use serde_json::{json, Value};

#[test]
fn portable_config_env() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-config-env.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let entries: Vec<String> = serde_json::from_value(c["entries"].clone()).unwrap();
        let report = config_env(&entries);
        assert_eq!(json!(report.env), c["env"], "{}", c["id"]);
        assert_eq!(json!(report.refusals), c["refusals"], "{}", c["id"]);
    }
}
