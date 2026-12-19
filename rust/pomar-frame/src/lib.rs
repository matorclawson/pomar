//! The terminal stream's frames, corresponding to internal/seatterm/frame.go.
//!
//! A frame is one type byte, a two-byte big-endian payload length and the
//! payload. The behaviour is stated by `contracts/v1/terminal/frames.json`.
//! Nothing here buffers: a read takes no byte past the frame it returns, or
//! past the point where it refuses one.

mod decode;
mod json;
mod meta;
mod requests;
mod seat;
pub use seat::Seat;

use std::fmt;
use std::io::{self, Read, Write};

pub use decode::{
    read_api_error, read_capabilities, read_control, read_created, read_health, read_input_status,
    read_listing, read_op_result, read_outcome, read_presence, read_screen, read_scrollback,
    read_session_view, read_state, ApiError, Capabilities, Created, Decoded, Health, HeldOp,
    InputStatus, Listing, OpResult, Outcome, Screen, Scrollback, SessionView, Unrecovered,
    ZERO_TIME,
};
pub use meta::{write_meta, AgentState, ControlMsg, Message, PresenceMsg};
pub use requests::{CreateRequest, SendRequest, StopRequest};

pub const DATA: u8 = b'd';
pub const RESIZE: u8 = b'r';
pub const CLOSE: u8 = b'x';
pub const NOTICE: u8 = b'n';
pub const CONTROL: u8 = b'c';
pub const PRESENCE: u8 = b'p';
pub const STATE: u8 = b's';

/// Bound of one data frame's payload, and of any frame written.
pub const MAX_DATA: usize = 32 << 10;
/// Bound of a notice's text.
pub const MAX_NOTICE: usize = 512;
/// Bound of a meta frame's payload.
pub const MAX_META: usize = 4096;
pub const MAX_COLS: u16 = 1000;
pub const MAX_ROWS: u16 = 500;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Version {
    /// `pomar-terminal/v1`: data, resize and close.
    V1,
    /// `pomar-terminal/v2`: version 1, plus notice and the meta frames.
    V2,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Frame {
    pub kind: u8,
    pub payload: Vec<u8>,
}

/// Why a frame was not read or written.
#[derive(Debug)]
pub enum FrameError {
    /// The stream ended with nothing left, or after a whole header with none
    /// of its payload.
    End,
    /// The stream ended inside a header or a payload.
    Truncated,
    TooLarge,
    UnknownType,
    CloseNotEmpty,
    BadResize,
    OutOfBounds,
    BadMeta,
    /// A write call took less than it was given.
    ShortWrite,
    Io(io::Error),
}

impl FrameError {
    /// The contract's name for a refusal. A stream's own failure has none.
    pub fn rule(&self) -> Option<&'static str> {
        Some(match self {
            Self::End => "end",
            Self::Truncated => "truncated",
            Self::TooLarge => "too_large",
            Self::UnknownType => "unknown_type",
            Self::CloseNotEmpty => "close_not_empty",
            Self::BadResize => "bad_resize",
            Self::OutOfBounds => "out_of_bounds",
            Self::BadMeta => "bad_meta",
            Self::ShortWrite => "short_write",
            Self::Io(_) => return None,
        })
    }
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            other => f.write_str(other.rule().unwrap_or("frame refused")),
        }
    }
}

impl std::error::Error for FrameError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

/// Fills `buffer`. An empty buffer is filled without reading: a read of
/// nothing can block a synchronous stream.
fn fill(input: &mut (impl Read + ?Sized), buffer: &mut [u8]) -> Result<(), FrameError> {
    let mut filled = 0;
    while filled < buffer.len() {
        match input.read(&mut buffer[filled..]) {
            Ok(0) if filled == 0 => return Err(FrameError::End),
            Ok(0) => return Err(FrameError::Truncated),
            Ok(count) => filled += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(FrameError::Io(error)),
        }
    }
    Ok(())
}

/// Reads one frame, refusing a type the version doesn't have, an oversized or
/// malformed payload and a window size outside the bounds.
pub fn read_frame(input: &mut (impl Read + ?Sized), version: Version) -> Result<Frame, FrameError> {
    let mut head = [0; 3];
    fill(input, &mut head)?;
    let kind = head[0];
    let length = usize::from(u16::from_be_bytes([head[1], head[2]]));
    let bound = match (version, kind) {
        (Version::V2, NOTICE) => MAX_NOTICE,
        (Version::V2, CONTROL | PRESENCE | STATE) => MAX_META,
        _ => MAX_DATA,
    };
    if length > bound {
        return Err(FrameError::TooLarge);
    }
    let mut payload = vec![0; length];
    fill(input, &mut payload)?;
    match (version, kind) {
        (_, DATA) | (Version::V2, NOTICE) => {}
        (_, CLOSE) => {
            if !payload.is_empty() {
                return Err(FrameError::CloseNotEmpty);
            }
        }
        (_, RESIZE) => {
            let &[a, b, c, d] = payload.as_slice() else {
                return Err(FrameError::BadResize);
            };
            let (cols, rows) = (u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d]));
            if !(1..=MAX_COLS).contains(&cols) || !(1..=MAX_ROWS).contains(&rows) {
                return Err(FrameError::OutOfBounds);
            }
        }
        (Version::V2, CONTROL | PRESENCE | STATE) => {
            if payload.first() != Some(&b'{') || !json::valid(&payload) {
                return Err(FrameError::BadMeta);
            }
        }
        _ => return Err(FrameError::UnknownType),
    }
    Ok(Frame { kind, payload })
}

/// Writes one frame: one write call for the header, then one for the payload
/// if there is one. Only the size is checked.
///
/// A call that takes less than it was given refuses the frame, and nothing is
/// retried, an interrupted call included. A stream that may take part of a
/// write, such as a socket, must be wrapped by the caller so that each call
/// completes or fails.
pub fn write_frame(
    output: &mut (impl Write + ?Sized),
    kind: u8,
    payload: &[u8],
) -> Result<(), FrameError> {
    if payload.len() > MAX_DATA {
        return Err(FrameError::TooLarge);
    }
    let length = u16::try_from(payload.len()).map_err(|_| FrameError::TooLarge)?;
    let [high, low] = length.to_be_bytes();
    put(output, &[kind, high, low])?;
    if !payload.is_empty() {
        put(output, payload)?;
    }
    Ok(())
}

fn put(output: &mut (impl Write + ?Sized), bytes: &[u8]) -> Result<(), FrameError> {
    match output.write(bytes) {
        Ok(count) if count == bytes.len() => Ok(()),
        Ok(_) => Err(FrameError::ShortWrite),
        Err(error) => Err(FrameError::Io(error)),
    }
}

/// A resize frame's payload.
pub fn resize_payload(cols: u16, rows: u16) -> [u8; 4] {
    let [a, b] = cols.to_be_bytes();
    let [c, d] = rows.to_be_bytes();
    [a, b, c, d]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hands out one byte a call, interrupted before each, and fails the test
    /// if read after its bytes are gone.
    struct Trickle {
        bytes: Vec<u8>,
        at: usize,
        interrupt: bool,
    }

    impl Read for Trickle {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            assert!(!buffer.is_empty(), "read of nothing");
            assert!(self.at < self.bytes.len(), "read past the frame");
            self.interrupt = !self.interrupt;
            if self.interrupt {
                return Err(io::ErrorKind::Interrupted.into());
            }
            buffer[0] = self.bytes[self.at];
            self.at += 1;
            Ok(1)
        }
    }

    #[test]
    fn a_read_takes_exactly_one_frame() {
        for bytes in [&b"d\x00\x02hi"[..], &b"x\x00\x00"[..], &b"n\x00\x00"[..]] {
            let mut input = Trickle {
                bytes: bytes.to_vec(),
                at: 0,
                interrupt: false,
            };
            let frame = read_frame(&mut input, Version::V2).expect("a frame");
            assert_eq!(frame.kind, bytes[0]);
            assert_eq!(frame.payload, &bytes[3..]);
        }
    }

    struct Calls(Vec<Vec<u8>>);

    impl Write for Calls {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.push(bytes.to_vec());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn an_empty_payload_is_not_written() {
        let mut calls = Calls(Vec::new());
        write_frame(&mut calls, CLOSE, &[]).expect("written");
        write_frame(&mut calls, DATA, b"hi").expect("written");
        assert_eq!(calls.0, [&b"x\x00\x00"[..], &b"d\x00\x02"[..], &b"hi"[..]]);
    }

    #[test]
    fn a_stream_failure_is_not_a_rule() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::ConnectionReset.into())
            }
        }
        let error = read_frame(&mut Broken, Version::V1).expect_err("refused");
        assert_eq!(error.rule(), None);
    }

    #[test]
    fn resize_payload_is_columns_then_rows() {
        assert_eq!(resize_payload(80, 24), [0, 80, 0, 24]);
    }
}
