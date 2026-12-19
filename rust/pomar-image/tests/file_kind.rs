use pomar_image::file_kind::{listed_file_effect, FileEffect};
use serde_json::Value;

#[test]
fn portable_file_kind() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-file-kind.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    let item = b"opt/item";
    for case in cases {
        let flag = case["flag"].as_str().unwrap().as_bytes();
        assert_eq!(flag.len(), 1);
        for (path, expected, on_ok) in [
            (
                item.as_slice(),
                case["direct"].as_str().unwrap(),
                FileEffect::HashContents,
            ),
            (
                b"opt/item/child",
                case["child"].as_str().unwrap(),
                FileEffect::Preserve,
            ),
            (b"opt/items", "ok", FileEffect::Preserve),
        ] {
            let effect = if expected == "ok" {
                on_ok
            } else {
                FileEffect::NonRegular(
                    expected
                        .strip_prefix("not a regular file: ")
                        .unwrap()
                        .as_bytes()
                        .to_vec(),
                )
            };
            assert_eq!(listed_file_effect(flag[0], item, path), effect, "{case}");
        }
    }
}

#[test]
fn portable_tar_legacy_flag() {
    use pomar_image::file_kind::decoded_file_flag;
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-tar-legacy-flag.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let flag = u8::try_from(case["flag"].as_u64().unwrap()).unwrap();
        let name = case["name"].as_str().unwrap().as_bytes();
        assert_eq!(
            u64::from(decoded_file_flag(flag, name)),
            case["decoded"].as_u64().unwrap(),
            "{case}"
        );
    }
}
