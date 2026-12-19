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

impl ListedEntry<'_> {
    /// Visit non-preserving effects in byte order, without consuming the manifest.
    /// Check refusal() independently, including for an empty manifest.
    pub fn visit_effects<T>(
        &self,
        files: &std::collections::BTreeMap<Vec<u8>, T>,
        mut emit: impl FnMut(&[u8], FileEffect),
    ) {
        let mut target = self.path.to_vec();
        let mut exact = true;
        if self.kind == WhiteoutKind::ValidMarker {
            let (dir, base) = self
                .path
                .iter()
                .rposition(|&c| c == b'/')
                .map_or((&[][..], self.path), |i| {
                    (&self.path[..i], &self.path[i + 1..])
                });
            if base == b".wh..wh..opq" {
                if dir.is_empty() {
                    for path in files.keys() {
                        emit(path, FileEffect::Remove)
                    }
                    return;
                }
                target = dir.to_vec();
                exact = false;
            } else {
                let suffix = &base[4..];
                target = match suffix {
                    b"" | b"." if dir.is_empty() => b".".to_vec(),
                    b"" | b"." => dir.to_vec(),
                    b".." if dir.is_empty() => b"..".to_vec(),
                    b".." => dir
                        .iter()
                        .rposition(|&c| c == b'/')
                        .map_or_else(|| b".".to_vec(), |i| dir[..i].to_vec()),
                    _ => {
                        let mut v = dir.to_vec();
                        if !v.is_empty() {
                            v.push(b'/')
                        }
                        v.extend_from_slice(suffix);
                        v
                    }
                };
            }
        }
        if exact {
            if let Some((p, _)) = files.get_key_value(&target) {
                emit(p, self.effect_on(p))
            }
        }
        if self.flag == b'5' && self.kind != WhiteoutKind::ValidMarker {
            return;
        }
        // '/' has immediate byte successor '0'. This interval contains
        // every suffix after '/', including arbitrary non-UTF8 bytes.
        let mut end = target.clone();
        end.push(b'0');
        target.push(b'/');
        for (p, _) in files.range(target..end) {
            emit(p, self.effect_on(p));
        }
    }
}
#[test]
fn index_matches_scalar_for_all_byte_flags_and_markers() {
    let paths = &[
        b"a".as_slice(),
        b"a!",
        b"a/b",
        b"a/b/c",
        b"a/c",
        b"a/.wh.b",
        b"a/.wh.b/x",
        b"aa",
        b"b",
        b"b/x",
        b"\xff/z",
    ];
    let files = paths
        .iter()
        .map(|p| (p.to_vec(), ()))
        .collect::<std::collections::BTreeMap<_, _>>();
    for &name in paths.iter().chain(
        [
            b".wh..wh..opq".as_slice(),
            b"a/.wh..wh..opq",
            b"a/.wh.",
            b"a/b/.wh...",
            b".wh.a",
            b".wh.\xff",
        ]
        .iter(),
    ) {
        for flag in 0..=255 {
            for size in [0, 1] {
                let e = ListedEntry::new(name, flag, size);
                let expected: Vec<_> = files
                    .keys()
                    .map(|p| (p.clone(), e.effect_on(p)))
                    .filter(|(_, x)| *x != FileEffect::Preserve)
                    .collect();
                let mut actual = vec![];
                e.visit_effects(&files, |p, x| actual.push((p.to_vec(), x)));
                assert_eq!(actual, expected);
            }
        }
    }
}

#[test]
fn slash_interval_skips_punctuation_siblings_without_losing_descendants() {
    let paths = [
        b"opt/item".as_slice(),
        b"opt/item-1",
        b"opt/item.1",
        b"opt/item/child",
        b"opt/item/child/x",
        b"opt/item/\xff",
        b"opt/item0",
        b"opt/item0/file",
    ];
    let files = paths.iter().map(|p| (p.to_vec(), ())).collect();
    for (path, flag, exact) in [
        (b"opt/.wh.item".as_slice(), b'0', true),
        (b"opt/item", b'2', true),
        (b"opt/item/.wh..wh..opq", b'0', false),
    ] {
        let entry = ListedEntry::new(path, flag, 0);
        let mut hits = vec![];
        entry.visit_effects(&files, |p, effect| {
            assert_eq!(effect, entry.effect_on(p));
            hits.push(p.to_vec());
        });
        let mut expected = vec![];
        if exact {
            expected.push(paths[0]);
        }
        expected.extend_from_slice(&paths[3..6]);
        assert_eq!(hits, expected);
    }
}
