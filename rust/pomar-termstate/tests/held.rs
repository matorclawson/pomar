//! Runs contracts/v1/terminal/held.json.

use pomar_termstate::Model;
use serde_json::Value;

const CONTRACT: &str = include_str!("../../../contracts/v1/terminal/held.json");

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2) && text.bytes().all(|b| b.is_ascii_hexdigit()));
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

/// Bytes as contracts/v1 writes them: parts joined in order, each a hex
/// string or one byte repeated.
fn bytes(parts: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts.as_array().expect("parts") {
        if let Some(text) = part.as_str() {
            out.extend(hex(text));
            continue;
        }
        let byte = hex(part["repeat"].as_str().expect("a byte"));
        let count = part["count"].as_u64().expect("a count");
        assert!(byte.len() == 1 && count >= 1);
        out.extend(std::iter::repeat_n(
            byte[0],
            usize::try_from(count).expect("a count"),
        ));
    }
    out
}

#[test]
fn held() {
    let contract: Value = serde_json::from_str(CONTRACT).expect("the contract is JSON");
    let cases = contract["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().expect("a name");
        let chunks = case["chunks"].as_array().expect("chunks");
        let want = case["want"].as_array().expect("want");
        assert!(!chunks.is_empty() && chunks.len() == want.len(), "{name}");
        let mut model = Model::new();
        for (index, (chunk, answer)) in chunks.iter().zip(want).enumerate() {
            model.feed(&bytes(chunk));
            let wanted = (
                usize::try_from(answer[0].as_u64().expect("a count")).expect("a count"),
                answer[1].as_bool().expect("a flag"),
            );
            assert_eq!(model.held(), wanted, "{name}: after chunk {index}");
        }
    }
}
