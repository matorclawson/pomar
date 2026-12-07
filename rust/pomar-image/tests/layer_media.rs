use pomar_image::layer::{layer_encoding, LayerEncoding};
use serde_json::Value;

#[test]
fn portable_layer_media() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-layer-media.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let expected = match c["encoding"].as_str().unwrap() {
            "tar" => Some(LayerEncoding::Tar),
            "gzip" => Some(LayerEncoding::Gzip),
            "unsupported" => None,
            other => panic!("unknown fixture encoding {other}"),
        };
        assert_eq!(
            layer_encoding(c["media"].as_str().unwrap()),
            expected,
            "{}",
            c["id"]
        );
    }
}
