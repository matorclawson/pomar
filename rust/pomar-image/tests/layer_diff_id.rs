use pomar_image::rootfs::diff_id_refusal;
use serde_json::{json, Value};

#[test]
fn portable_layer_diff_id() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-layer-diff-id.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let layers = case["layers"].as_array().unwrap();
        let refusals: Vec<_> = layers
            .iter()
            .enumerate()
            .filter_map(|(index, layer)| {
                diff_id_refusal(
                    index,
                    layer["observed"].as_str().unwrap(),
                    layer["declared"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(json!(refusals), case["refusals"], "{}", case["id"]);
    }
}
