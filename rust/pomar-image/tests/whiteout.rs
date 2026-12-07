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
    use pomar_image::whiteout::{classify_whiteout, WhiteoutKind};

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
        assert_eq!(
            classify_whiteout(
                case["path"].as_str().unwrap().as_bytes(),
                flag[0],
                case["body"].as_str().unwrap().len() as u64
            ),
            expected,
            "{}",
            case["id"]
        );
    }
}
