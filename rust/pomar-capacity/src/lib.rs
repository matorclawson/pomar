//! Portable capacity calculations and host policy parsing.

pub mod disk;
pub mod host;

#[derive(Debug, PartialEq, Eq)]
pub struct DiskLimit {
    pub percent: u8,
    pub source: String,
}

pub fn parse_disk_limit(path: &str, bytes: &[u8]) -> DiskLimit {
    let percent = std::str::from_utf8(bytes)
        .ok()
        .filter(|_| bytes.len() <= 32)
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse::<u8>().ok())
        .filter(|n| (1..=99).contains(n));
    match percent {
        Some(percent) => DiskLimit {
            percent,
            source: path.to_owned(),
        },
        None => DiskLimit {
            percent: 85,
            source: format!("built-in default ({path} invalid)"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frozen_disk_limits() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../contracts/v1/cases/disk-fill-limit.json"
        ))
        .unwrap();
        for case in cases {
            let hex = case["input_hex"].as_str().unwrap();
            let bytes: Vec<_> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            let limit = parse_disk_limit("policy", &bytes);
            assert_eq!(
                u64::from(limit.percent),
                case["percent"].as_u64().unwrap(),
                "{hex}"
            );
            let source = if case["accepted"].as_bool().unwrap() {
                "policy"
            } else {
                "built-in default (policy invalid)"
            };
            assert_eq!(limit.source, source, "{hex}");
        }
    }
}
