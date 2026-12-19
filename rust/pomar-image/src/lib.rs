//! Parse the sha256sum file list consumed by OCI layout checks.
use std::collections::BTreeMap;
use std::io::{self, Read};

const MAX_BYTES: u64 = 4 << 20;
const MAX_FILES: usize = 100_000;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Return slash-separated relative byte paths, preserving non-UTF-8 filenames.
pub fn parse_files_manifest(
    reader: impl Read,
    root: &[u8],
) -> io::Result<BTreeMap<Vec<u8>, String>> {
    if !root.is_empty() && !root.starts_with(b"/") {
        return Err(invalid("files root is not absolute"));
    }
    let mut data = Vec::new();
    reader.take(MAX_BYTES).read_to_end(&mut data)?;
    let mut files = BTreeMap::new();
    for (i, line) in data.split(|&b| b == b'\n').enumerate() {
        let end = line.iter().rposition(|&b| b != b'\r').map_or(0, |n| n + 1);
        let line = &line[..end];
        if std::str::from_utf8(line).is_ok_and(|s| s.trim().is_empty()) {
            continue;
        }
        if line.len() < 67
            || !line[..64]
                .iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            || line[64] != b' '
            || !matches!(line[65], b' ' | b'*')
        {
            return Err(invalid(format!(
                "invalid manifest record on line {}",
                i + 1
            )));
        }
        let name = &line[66..];
        let mut path = Vec::new();
        if name[0] != b'/' {
            if root.is_empty() {
                return Err(invalid("relative path requires a root"));
            }
            path.extend_from_slice(root);
            path.push(b'/');
        }
        path.extend_from_slice(name);
        let mut clean = Vec::new();
        for part in path.split(|&b| b == b'/') {
            match part {
                b"" | b"." => continue,
                b".." => return Err(invalid("parent segment in path")),
                _ => {
                    if !clean.is_empty() {
                        clean.push(b'/');
                    }
                    clean.extend_from_slice(part);
                }
            }
        }
        if clean.is_empty() {
            return Err(invalid("record names no file"));
        }
        let hash = std::str::from_utf8(&line[..64]).expect("validated ASCII digest");
        if files
            .insert(clean, hash.to_owned())
            .is_some_and(|old| old != hash)
        {
            return Err(invalid("conflicting digests for one file"));
        }
        if files.len() > MAX_FILES {
            return Err(invalid("too many manifest files"));
        }
    }
    if files.is_empty() {
        return Err(invalid("manifest names no file"));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frozen_file_manifests() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../contracts/v1/cases/image-files-manifest.json"
        ))
        .unwrap();
        for c in cases {
            let result = parse_files_manifest(
                c["manifest"].as_str().unwrap().as_bytes(),
                c["root"].as_str().unwrap().as_bytes(),
            );
            if let Some(expected) = c["files"].as_object() {
                let files = result.unwrap();
                assert_eq!(files.len(), expected.len());
                for (path, hash) in expected {
                    assert_eq!(files[path.as_bytes()], hash.as_str().unwrap());
                }
            } else {
                assert!(result.is_err());
            }
        }
    }
}

pub mod env;
pub mod file_kind;
pub mod layer;
pub mod os_release;
pub mod pin;
pub mod platform;
pub mod reference;

pub mod root;
pub mod rootfs;
pub mod whiteout;
