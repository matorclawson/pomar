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

#[test]
fn portable_whiteout_classification() {
    use pomar_image::whiteout::{classify_whiteout, entry_removes_listed_path, WhiteoutKind};

    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-whiteout-classification.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let flag = case["flag"].as_str().unwrap().as_bytes();
        assert_eq!(flag.len(), 1);
        let expected = match case["kind"].as_str().unwrap() {
            "ordinary" => WhiteoutKind::OrdinaryEntry,
            "valid" => WhiteoutKind::ValidMarker,
            "invalid" => WhiteoutKind::InvalidMarker,
            other => panic!("unknown fixture kind {other}"),
        };
        let entry = case["path"].as_str().unwrap().as_bytes();
        let size = case["body"].as_str().unwrap().len() as u64;
        let listed = case["listed"].as_str().unwrap().as_bytes();
        assert_eq!(
            classify_whiteout(entry, flag[0], size),
            expected,
            "{}",
            case["id"]
        );
        assert_eq!(
            entry_removes_listed_path(entry, flag[0], size, listed),
            case["removed"].as_bool().unwrap(),
            "{}",
            case["id"]
        );
    }
}
