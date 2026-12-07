use pomar_image::whiteout::whiteout_removes;
use serde_json::Value;

#[test]
fn portable_whiteout() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-whiteout.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        assert_eq!(
            whiteout_removes(
                c["marker"].as_str().unwrap().as_bytes(),
                c["path"].as_str().unwrap().as_bytes()
            ),
            c["removed"].as_bool().unwrap(),
            "{}",
            c["id"]
        );
    }
}
