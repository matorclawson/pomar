use pomar_image::os_release::parse_os_release;
use serde_json::Value;

fn decode(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn portable_os_release() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contracts/v1/cases/oci-os-release.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let input = match case["text"].as_str() {
            Some(text) => text.as_bytes().to_vec(),
            None => decode(case["input_hex"].as_str().unwrap()),
        };
        let fields = parse_os_release(&input);
        let expected = case["expected_hex"].as_object().unwrap();
        assert_eq!(fields.len(), expected.len(), "{}", case["id"]);
        for (key, hex) in expected {
            assert_eq!(
                fields[key.as_str()],
                decode(hex.as_str().unwrap()).as_slice(),
                "{}",
                case["id"]
            );
        }
    }
}
