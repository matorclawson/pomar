//! Classify decoded layer entries and apply validated whiteouts to listed paths.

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

/// Both paths are slash-separated and already cleaned by the layer walker.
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
