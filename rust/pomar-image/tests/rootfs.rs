use pomar_image::rootfs::valid_layer_list;
use serde_json::Value;

#[test]
fn portable_rootfs() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../../../contracts/v1/cases/oci-rootfs.json")).unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let count = |field: &str| usize::try_from(c[field].as_u64().unwrap()).unwrap();
        assert_eq!(
            valid_layer_list(
                c["type"].as_str().unwrap(),
                count("diff_ids"),
                count("layers")
            ),
            c["valid"].as_bool().unwrap(),
            "{}",
            c["id"]
        );
    }
}
