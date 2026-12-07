use pomar_image::os_release::{parse_os_release, selects_os_release};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[test]
fn portable_os_release_selection() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-os-release-selection.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let mut report = None;
        for file in case["files"].as_array().unwrap() {
            let mut bytes = file["body"].as_str().unwrap().as_bytes().to_vec();
            if let Some(size) = file.get("size") {
                bytes.resize(usize::try_from(size.as_u64().unwrap()).unwrap(), b' ');
            }
            if selects_os_release(
                file["path"].as_str().unwrap(),
                file.get("symlink") != Some(&Value::Bool(true)),
                bytes.len() as u64,
                report.is_some(),
            ) {
                let fields: BTreeMap<_, _> = parse_os_release(&bytes)
                    .into_iter()
                    .map(|(k, v)| (k, std::str::from_utf8(v).unwrap().to_owned()))
                    .collect();
                report = Some(fields);
            }
        }
        assert_eq!(json!(report), case["report"], "{}", case["id"]);
    }
}
