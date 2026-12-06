use pomar_image::reference::report_reference;
use serde_json::Value;

#[test]
fn portable_report_reference() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-report-reference.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let annotations = serde_json::from_value(c["annotations"].clone()).unwrap();
        assert_eq!(
            report_reference(&annotations),
            c["expected"].as_str().unwrap(),
            "{}",
            c["id"]
        );
    }
}
