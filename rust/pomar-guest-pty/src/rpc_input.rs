use std::collections::VecDeque;

// Move complete newline-delimited messages, scanning only bytes added since
// the previous call. The caller resets `scanned` whenever it clears `partial`.
pub(crate) fn move_complete(
    partial: &mut VecDeque<u8>,
    input: &mut impl Extend<u8>,
    scanned: &mut usize,
) {
    if let Some(end) = partial.iter().skip(*scanned).rposition(|b| *b == b'\n') {
        let end = *scanned + end;
        input.extend(partial.drain(..=end));
    }
    *scanned = partial.len();
}

#[cfg(test)]
mod tests {
    use super::move_complete;
    use std::collections::VecDeque;

    #[test]
    fn fragmented_multiple_lines_and_trailing_fragment() {
        let mut partial = VecDeque::new();
        let mut output = Vec::new();
        let mut scanned = 0;
        for part in [b"a".as_slice(), b"b", b"\ncd\nef", b"g", b"\n"] {
            partial.extend(part.iter().copied());
            move_complete(&mut partial, &mut output, &mut scanned);
        }
        assert_eq!(output, b"ab\ncd\nefg\n");
        assert!(partial.is_empty());
        assert_eq!(scanned, 0);
    }

    #[test]
    fn wrapped_partial_keeps_lines_in_order() {
        let mut partial = VecDeque::with_capacity(8);
        partial.extend(b"123456".iter().copied());
        partial.drain(..5);
        partial.extend(b"7\n8".iter().copied());
        assert!(!partial.as_slices().1.is_empty());
        let mut output = Vec::new();
        let mut scanned = 0;
        move_complete(&mut partial, &mut output, &mut scanned);
        assert_eq!(output, b"67\n");
        assert_eq!(partial.into_iter().collect::<Vec<_>>(), b"8");
        assert_eq!(scanned, 1);
    }

    #[test]
    fn disconnect_reset_drops_partial_input() {
        let mut partial = VecDeque::from(b"unfinished".to_vec());
        let mut output = Vec::new();
        let mut scanned = 0;
        move_complete(&mut partial, &mut output, &mut scanned);
        assert_eq!(scanned, partial.len());
        partial.clear();
        scanned = 0;
        partial.extend(b"new\n".iter().copied());
        move_complete(&mut partial, &mut output, &mut scanned);
        assert_eq!(output, b"new\n");
        assert_eq!(scanned, 0);
    }
}
