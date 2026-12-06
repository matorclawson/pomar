use pomar_image::platform::{config_platform, Platform};
use serde_json::Value;

#[test]
fn portable_config_platform() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-config-platform.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let p = &c["platform"];
        let (name, refusal) = config_platform(&Platform {
            os: p["os"].as_str().unwrap(),
            architecture: p["architecture"].as_str().unwrap(),
            variant: p["variant"].as_str().unwrap(),
        });
        assert_eq!(name, c["name"].as_str().unwrap(), "{}", c["id"]);
        assert_eq!(
            serde_json::json!(refusal),
            *c.get("refusal").unwrap(),
            "{}",
            c["id"]
        );
    }
}
