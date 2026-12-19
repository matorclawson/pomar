// Move complete newline-delimited messages, scanning only bytes added since
// the previous call. The caller resets `scanned` whenever it clears `partial`.
pub(crate) fn move_complete(
    partial: &mut Vec<u8>,
    input: &mut impl Extend<u8>,
    scanned: &mut usize,
) {
    if let Some(end) = partial[*scanned..].iter().rposition(|b| *b == b'\n') {
        let end = *scanned + end;
        input.extend(partial.drain(..=end));
    }
    *scanned = partial.len();
}

#[cfg(test)]
mod tests {
    use super::move_complete;

    #[test]
    fn fragmented_multiple_lines_and_trailing_fragment() {
        let mut partial = Vec::new();
        let mut output = Vec::new();
        let mut scanned = 0;
        for part in [b"a".as_slice(), b"b", b"\ncd\nef", b"g", b"\n"] {
            partial.extend_from_slice(part);
            move_complete(&mut partial, &mut output, &mut scanned);
        }
        assert_eq!(output, b"ab\ncd\nefg\n");
        assert!(partial.is_empty());
        assert_eq!(scanned, 0);
    }

    #[test]
    fn disconnect_reset_drops_partial_input() {
        let mut partial = b"unfinished".to_vec();
        let mut output = Vec::new();
        let mut scanned = 0;
        move_complete(&mut partial, &mut output, &mut scanned);
        assert_eq!(scanned, partial.len());
        partial.clear();
        scanned = 0;
        partial.extend_from_slice(b"new\n");
        move_complete(&mut partial, &mut output, &mut scanned);
        assert_eq!(output, b"new\n");
        assert_eq!(scanned, 0);
    }
}
