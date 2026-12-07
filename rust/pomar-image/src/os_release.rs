//! Extract the os-release fields retained in OCI layout reports.
use std::collections::BTreeMap;

// Go trims Unicode whitespace at the edges of a byte string. An invalid UTF-8
// byte is non-whitespace and is preserved, including in a retained value.
fn trim_space(line: &[u8]) -> &[u8] {
    let Some(first) = line.utf8_chunks().next() else {
        return line;
    };
    let start = first.valid().len() - first.valid().trim_start().len();
    let remaining = &line[start..];
    let Some(last) = remaining.utf8_chunks().last() else {
        return remaining;
    };
    let trailing = if last.invalid().is_empty() {
        last.valid().len() - last.valid().trim_end().len()
    } else {
        0
    };
    &remaining[..remaining.len() - trailing]
}

pub fn parse_os_release(bytes: &[u8]) -> BTreeMap<&'static str, &[u8]> {
    let mut result = BTreeMap::new();
    for line in bytes.split(|&b| b == b'\n') {
        let line = trim_space(line);
        let Some(separator) = line.iter().position(|&b| b == b'=') else {
            continue;
        };
        let field = match &line[..separator] {
            b"ID" => "ID",
            b"VERSION_ID" => "VERSION_ID",
            b"PRETTY_NAME" => "PRETTY_NAME",
            b"VERSION_CODENAME" => "VERSION_CODENAME",
            _ => continue,
        };
        let value = &line[separator + 1..];
        let unquoted = |&b: &u8| b != b'"' && b != b'\'';
        let value = match value.iter().position(unquoted) {
            Some(first) => &value[first..=value.iter().rposition(unquoted).unwrap()],
            None => &value[..0],
        };
        result.insert(field, value);
    }
    result
}

/// Whether this tar entry supplies the next os-release report. The caller
/// passes the normalized archive path and tracks selection even when parsing
/// an earlier file produced an empty map.
pub fn selects_os_release(path: &str, regular: bool, size: u64, already_selected: bool) -> bool {
    regular
        && size <= 64 * 1024
        && (path == "etc/os-release" || (path == "usr/lib/os-release" && !already_selected))
}
