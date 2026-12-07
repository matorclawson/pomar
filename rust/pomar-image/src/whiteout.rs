//! Classify decoded layer entries and apply validated whiteouts to listed paths.

use crate::file_kind::{listed_file_effect, FileEffect};

#[derive(Debug, PartialEq, Eq)]
pub enum WhiteoutKind {
    OrdinaryEntry,
    ValidMarker,
    InvalidMarker,
}

/// Classify a cleaned path using the decoded tar type and payload size.
pub fn classify_whiteout(path: &[u8], flag: u8, size: u64) -> WhiteoutKind {
    let base = path.rsplit(|&b| b == b'/').next().unwrap_or_default();
    if !base.starts_with(b".wh.") {
        WhiteoutKind::OrdinaryEntry
    } else if flag == b'0' && size == 0 {
        WhiteoutKind::ValidMarker
    } else {
        WhiteoutKind::InvalidMarker
    }
}

/// Classify one decoded layer entry before visiting the listed paths.
/// Record its refusal once per entry, even if there are no listed paths.
pub struct ListedEntry<'a> {
    path: &'a [u8],
    flag: u8,
    kind: WhiteoutKind,
}

impl<'a> ListedEntry<'a> {
    pub fn new(path: &'a [u8], decoded_flag: u8, size: u64) -> Self {
        Self {
            path,
            flag: decoded_flag,
            kind: classify_whiteout(path, decoded_flag, size),
        }
    }

    pub fn refusal(&self) -> Option<Vec<u8>> {
        if self.kind != WhiteoutKind::InvalidMarker {
            return None;
        }
        let mut message = self.path.to_vec();
        message.extend_from_slice(b" is named as a whiteout but is not an empty regular file");
        Some(message)
    }

    pub fn effect_on(&self, listed: &[u8]) -> FileEffect {
        if self.kind != WhiteoutKind::ValidMarker {
            return listed_file_effect(self.flag, self.path, listed);
        }
        if whiteout_removes(self.path, listed) {
            FileEffect::Remove
        } else {
            FileEffect::Preserve
        }
    }
}

/// Whether this decoded entry removes a listed path as a whiteout.
/// Both paths must be cleaned. Invalid markers still require a refusal from the caller.
pub fn entry_removes_listed_path(entry: &[u8], flag: u8, size: u64, listed: &[u8]) -> bool {
    classify_whiteout(entry, flag, size) == WhiteoutKind::ValidMarker
        && whiteout_removes(entry, listed)
}

/// Match a previously validated marker. Both paths are already cleaned.
pub fn whiteout_removes(marker: &[u8], listed: &[u8]) -> bool {
    let (dir, base) = marker
        .iter()
        .rposition(|&b| b == b'/')
        .map_or((&[][..], marker), |i| (&marker[..i], &marker[i + 1..]));
    if base == b".wh..wh..opq" {
        return dir.is_empty() || beneath(listed, dir);
    }
    let Some(name) = base.strip_prefix(b".wh.") else {
        return false;
    };
    // Match path.Join(dir, name), including dot components in the suffix.
    let target = match name {
        b"" | b"." if dir.is_empty() => b".".as_slice(),
        b"" | b"." => dir,
        b".." if dir.is_empty() => b"..".as_slice(),
        b".." => dir
            .iter()
            .rposition(|&b| b == b'/')
            .map_or(b".".as_slice(), |i| &dir[..i]),
        _ => {
            let relative = if dir.is_empty() {
                listed
            } else if let Some(rest) = listed.strip_prefix(dir).and_then(|s| s.strip_prefix(b"/")) {
                rest
            } else {
                return false;
            };
            return relative == name || beneath(relative, name);
        }
    };
    listed == target || beneath(listed, target)
}

fn beneath(path: &[u8], parent: &[u8]) -> bool {
    path.strip_prefix(parent)
        .is_some_and(|s| s.starts_with(b"/"))
}
