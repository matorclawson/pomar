//! Go %q argument formatting for offline command diagnostics.
use std::ffi::OsStr;
use std::fmt::Write;
use std::os::unix::ffi::OsStrExt;

use crate::go_printable::EDGES;

pub fn argument(value: &OsStr) -> String {
    let mut out = String::from("\"");
    for chunk in value.as_bytes().utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '"' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                '\x07' => out.push_str(r"\a"),
                '\x08' => out.push_str(r"\b"),
                '\x0c' => out.push_str(r"\f"),
                '\n' => out.push_str(r"\n"),
                '\r' => out.push_str(r"\r"),
                '\t' => out.push_str(r"\t"),
                '\x0b' => out.push_str(r"\v"),
                '\x00'..='\x1f' | '\x7f' => write!(out, r"\x{:02x}", c as u32).unwrap(),
                c if EDGES.partition_point(|&edge| edge <= c as u32) % 2 == 1 => out.push(c),
                c if c as u32 <= 0xffff => write!(out, r"\u{:04x}", c as u32).unwrap(),
                c => write!(out, r"\U{:08x}", c as u32).unwrap(),
            }
        }
        for byte in chunk.invalid() {
            write!(out, r"\x{byte:02x}").unwrap();
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_each_invalid_byte_without_losing_valid_unicode() {
        assert_eq!(
            argument(OsStr::from_bytes(b"a\xf0\x90\xc2\xa1")),
            r#""a\xf0\x90¡""#
        );
    }
}
