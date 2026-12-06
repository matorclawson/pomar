//! Check member names on the wire before deserializing objects into maps.
use serde_json::Value;
use std::collections::HashSet;

const RESERVED: [&str; 6] = ["operation", "input", "mode", "ports", "host", "guest"];

fn valid_name(name: &str) -> bool {
    // Unicode simple-fold equivalences to ASCII outside the ASCII alphabet.
    let folded = name
        .replace('\u{017f}', "s")
        .replace('\u{212a}', "k")
        .to_ascii_lowercase();
    name == folded || !RESERVED.contains(&folded.as_str())
}

pub fn request(bytes: &[u8]) -> Option<Value> {
    let line = std::str::from_utf8(bytes).ok()?;
    let value: Value = serde_json::from_str(line).ok()?;
    // The syntax is valid. Walk complete string tokens so braces or colons
    // inside strings cannot affect the stack. Keep one key set per object.
    let mut objects = Vec::<HashSet<String>>::new();
    let mut pos = 0;
    while pos < bytes.len() {
        match bytes[pos] {
            b'{' => objects.push(HashSet::new()),
            b'}' => {
                objects.pop()?;
            }
            b'"' => {
                let mut token =
                    serde_json::Deserializer::from_slice(&bytes[pos..]).into_iter::<String>();
                let name = token.next()?.ok()?;
                pos += token.byte_offset();
                let next = bytes[pos..].iter().find(|b| !b.is_ascii_whitespace());
                if next == Some(&b':') && (!valid_name(&name) || !objects.last_mut()?.insert(name))
                {
                    return None;
                }
                continue;
            }
            _ => {}
        }
        pos += 1;
    }
    Some(value)
}
