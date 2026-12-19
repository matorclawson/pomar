use pomar_image::pin::ManifestPin;
use serde_json::Value;

#[test]
fn portable_manifest_pin() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-manifest-pin.json"
    ))
    .unwrap();
    let selected = fixture["selected"].as_str().unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let want = c["pin"].as_str().unwrap();
        let pin = ManifestPin::parse(want);
        match c["outcome"].as_str().unwrap() {
            "invalid" => assert!(pin.is_none(), "{}", c["id"]),
            "matched" => assert_eq!(pin.unwrap().refusal(selected), None, "{}", c["id"]),
            "refused" => assert_eq!(
                pin.unwrap().refusal(selected),
                Some(format!(
                    "the linux/arm64 manifest is {selected}, not the pinned {want}"
                )),
                "{}",
                c["id"]
            ),
            other => panic!("unknown pin fixture outcome {other}"),
        }
    }
}
