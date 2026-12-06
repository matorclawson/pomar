//! Whether bytes are one JSON value, as the reference reader judges it: the
//! grammar only. Bytes that aren't UTF-8 pass inside a string, as do lone
//! surrogate escapes, repeated names and numbers no float holds. Nesting is
//! not bounded here: a meta payload is far too short to reach the reference's
//! bound. Iterative, so depth costs no stack.

/// What the next token may be.
enum Next {
    Value,
    /// A value, or the end of the array just opened.
    FirstItem,
    /// A name, or the end of the object just opened.
    FirstName,
    Name,
    /// A comma or the end of the open container, if any.
    After,
}

pub(crate) fn valid(bytes: &[u8]) -> bool {
    value_end(bytes, 0) == Some(bytes.len())
}

/// The index past the one value that starts at `start`, and any space after
/// it. Iterative, so nesting costs no stack, and nothing is built.
pub(crate) fn value_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut at = start;
    // The closing byte of each open container.
    let mut open = Vec::new();
    let mut next = Next::Value;
    loop {
        while matches!(bytes.get(at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            at += 1;
        }
        if matches!(next, Next::After) && open.is_empty() {
            return Some(at);
        }
        let byte = *bytes.get(at)?;
        match next {
            Next::FirstItem if byte == b']' => {
                open.pop();
                at += 1;
                next = Next::After;
            }
            Next::FirstName if byte == b'}' => {
                open.pop();
                at += 1;
                next = Next::After;
            }
            Next::Value | Next::FirstItem => match byte {
                b'{' => {
                    open.push(b'}');
                    at += 1;
                    next = Next::FirstName;
                }
                b'[' => {
                    open.push(b']');
                    at += 1;
                    next = Next::FirstItem;
                }
                _ => {
                    let end = match byte {
                        b'"' => string(bytes, at),
                        b'-' | b'0'..=b'9' => number(bytes, at),
                        b't' => literal(bytes, at, b"true"),
                        b'f' => literal(bytes, at, b"false"),
                        b'n' => literal(bytes, at, b"null"),
                        _ => None,
                    };
                    let end = end?;
                    at = end;
                    next = Next::After;
                }
            },
            Next::Name | Next::FirstName => {
                if byte != b'"' {
                    return None;
                }
                let Some(mut end) = string(bytes, at) else {
                    return None;
                };
                while matches!(bytes.get(end), Some(b' ' | b'\t' | b'\r' | b'\n')) {
                    end += 1;
                }
                if bytes.get(end) != Some(&b':') {
                    return None;
                }
                at = end + 1;
                next = Next::Value;
            }
            Next::After => {
                let Some(&closing) = open.last() else {
                    return None;
                };
                if byte == closing {
                    open.pop();
                } else if byte == b',' {
                    next = if closing == b'}' {
                        Next::Name
                    } else {
                        Next::Value
                    };
                } else {
                    return None;
                }
                at += 1;
            }
        }
    }
}

/// The index past the string that starts at `at`.
pub(crate) fn string(bytes: &[u8], at: usize) -> Option<usize> {
    let mut at = at + 1;
    loop {
        match *bytes.get(at)? {
            b'"' => return Some(at + 1),
            0..=0x1f => return None,
            b'\\' => match *bytes.get(at + 1)? {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => at += 2,
                b'u' => {
                    if !bytes.get(at + 2..at + 6)?.iter().all(u8::is_ascii_hexdigit) {
                        return None;
                    }
                    at += 6;
                }
                _ => return None,
            },
            _ => at += 1,
        }
    }
}

fn digits(bytes: &[u8], at: usize) -> Option<usize> {
    let count = bytes
        .get(at..)?
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    (count > 0).then_some(at + count)
}

/// The index past the number that starts at `at`.
pub(crate) fn number(bytes: &[u8], at: usize) -> Option<usize> {
    let mut at = at + usize::from(bytes.get(at) == Some(&b'-'));
    at = if bytes.get(at) == Some(&b'0') {
        at + 1
    } else {
        digits(bytes, at)?
    };
    if bytes.get(at) == Some(&b'.') {
        at = digits(bytes, at + 1)?;
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        at += usize::from(matches!(bytes.get(at), Some(b'+' | b'-')));
        at = digits(bytes, at)?;
    }
    Some(at)
}

pub(crate) fn literal(bytes: &[u8], at: usize, word: &[u8]) -> Option<usize> {
    bytes
        .get(at..)?
        .starts_with(word)
        .then_some(at + word.len())
}

#[cfg(test)]
mod tests {
    use super::valid;

    #[test]
    fn grammar() {
        for good in [
            "{}",
            " { \"a\" : [ 1 , -0 , 0.5e+3 , true , false , null , {} , [] ] } ",
            "{\"\\\"\\\\\\/\\b\\f\\n\\r\\t\\uAbCd\":1}",
            "0",
            "\"\"",
        ] {
            assert!(valid(good.as_bytes()), "{good}");
        }
        for bad in [
            "",
            " ",
            "{",
            "}",
            "{]",
            "[}",
            "{\"a\"}",
            "{\"a\":}",
            "{\"a\":1,}",
            "[1,]",
            "[,1]",
            "{,}",
            "{a:1}",
            "{\"a\" 1}",
            "{\"a\":01}",
            "{\"a\":1.}",
            "{\"a\":.5}",
            "{\"a\":+1}",
            "{\"a\":-}",
            "{\"a\":1e}",
            "{\"a\":tru}",
            "{\"a\":truex}",
            "{\"a\":\"\\x\"}",
            "{\"a\":\"\\u12\"}",
            "{\"a\":\"\t\"}",
            "{\"a\":\"}",
            "{}x",
            "{}{}",
            "{}\u{c}",
        ] {
            assert!(!valid(bad.as_bytes()), "{bad}");
        }
    }
}
