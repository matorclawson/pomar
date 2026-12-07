use pomar_image::root::{root_kind, RootKind};
use serde_json::Value;

#[test]
fn portable_root_media() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-root-media.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let expected = match c["kind"].as_str().unwrap() {
            "manifest" => Some(RootKind::Manifest),
            "index" => Some(RootKind::Index),
            "unsupported" => None,
            other => panic!("unknown fixture kind {other}"),
        };
        assert_eq!(
            root_kind(c["media_type"].as_str().unwrap()),
            expected,
            "{}",
            c["id"]
        );
    }
}
