//! Effect of a decoded, non-whiteout tar entry on one listed file.

#[derive(Debug, PartialEq, Eq)]
pub enum FileEffect {
    Preserve,
    Remove,
    HashContents,
    NonRegular(Vec<u8>),
}

fn tar_kind(flag: u8) -> String {
    match flag {
        b'0' => "regular file".into(),
        b'1' => "hard link".into(),
        b'2' => "symbolic link".into(),
        b'5' => "directory".into(),
        _ => {
            // Go fmt %q on a byte quotes the corresponding Unicode code point.
            let quoted = match flag {
                7 => "\\a".into(),
                8 => "\\b".into(),
                9 => "\\t".into(),
                10 => "\\n".into(),
                11 => "\\v".into(),
                12 => "\\f".into(),
                13 => "\\r".into(),
                b'\'' => "\\'".into(),
                b'\\' => "\\\\".into(),
                0..=31 | 127 => format!("\\x{flag:02x}"),
                128..=160 | 173 => format!("\\u{flag:04x}"),
                _ => char::from(flag).to_string(),
            };
            format!("tar entry of type '{quoted}'")
        }
    }
}

/// Normalize the type byte of a logical tar entry before cleaning its name.
/// A legacy NUL type uses the trailing slash to distinguish a directory.
pub fn decoded_file_flag(flag: u8, name: &[u8]) -> u8 {
    match flag {
        0 if name.ends_with(b"/") => b'5',
        0 => b'0',
        other => other,
    }
}

/// Pass the decoded type byte. Both paths are already cleaned. Preserve the original path bytes in diagnostics.
pub fn listed_file_effect(flag: u8, entry: &[u8], listed: &[u8]) -> FileEffect {
    if listed == entry {
        return if flag == b'0' {
            FileEffect::HashContents
        } else {
            FileEffect::NonRegular(tar_kind(flag).into_bytes())
        };
    }
    if flag != b'5'
        && listed
            .strip_prefix(entry)
            .is_some_and(|s| s.starts_with(b"/"))
    {
        let mut reason = format!("under a {} at ", tar_kind(flag)).into_bytes();
        reason.extend_from_slice(entry);
        return FileEffect::NonRegular(reason);
    }
    FileEffect::Preserve
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_tar_kind_labels() {
        let labels: Vec<String> = serde_json::from_str(include_str!(
            "../../../contracts/v1/cases/oci-tar-kind-labels.json"
        ))
        .unwrap();
        assert_eq!(labels.len(), 256);
        for flag in u8::MIN..=u8::MAX {
            assert_eq!(tar_kind(flag), labels[usize::from(flag)], "flag {flag}");
        }
    }
}
