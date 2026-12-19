//! What a terminal model holds unapplied, corresponding to the parser state
//! of `internal/termstate` (`contracts/v1/terminal/held.json`).
//!
//! The attach client follows the program's output only to know when it stands
//! between characters and sequences, where it may write sequences of its own
//! (a window title). That needs the parser's state and the length of what it
//! holds. The optional grid module consumes the same parser states for
//! rendering and query responses. Neither API owns a PTY or transport.

/// A string held beyond this many bytes is passed on and never held.
const MAX_STRING: usize = 64 << 10;
/// A control sequence held beyond this many bytes ends.
const MAX_CSI: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    Ground,
    Escape,
    EscInter,
    CsiEntry,
    OscString,
    OscEsc,
    CtlString,
    CtlStringEsc,
    PassString,
    PassStringEsc,
}

/// The parser of a program's output.
#[derive(Clone, Debug)]
pub struct Model {
    state: State,
    /// How many bytes of the sequence in progress are held.
    seq_len: usize,
    /// Whether a control byte follows the sequence's first byte.
    seq_control: bool,
    /// The character in progress.
    fragment: Vec<u8>,
}

impl Default for Model {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether `bytes`, a lead byte and continuation bytes, is a whole character
/// or can no longer become one (`utf8.FullRune`: an invalid encoding counts
/// as whole, since it reads as one error character).
fn full_rune(bytes: &[u8]) -> bool {
    let Some(&lead) = bytes.first() else {
        return false;
    };
    let (size, low, high) = match lead {
        0xc2..=0xdf => (2, 0x80, 0xbf),
        0xe0 => (3, 0xa0, 0xbf),
        0xe1..=0xec | 0xee | 0xef => (3, 0x80, 0xbf),
        0xed => (3, 0x80, 0x9f),
        0xf0 => (4, 0x90, 0xbf),
        0xf1..=0xf3 => (4, 0x80, 0xbf),
        0xf4 => (4, 0x80, 0x8f),
        _ => return true,
    };
    if bytes.len() >= size {
        return true;
    }
    if bytes.len() > 1 && !(low..=high).contains(&bytes[1]) {
        return true;
    }
    bytes.len() > 2 && !(0x80..=0xbf).contains(&bytes[2])
}

impl Model {
    pub fn new() -> Self {
        Self {
            state: State::Ground,
            seq_len: 0,
            seq_control: false,
            fragment: Vec::new(),
        }
    }

    /// Models the program's next output bytes, which may end inside a
    /// character or a sequence.
    pub fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.step(byte);
        }
    }

    /// How many of the bytes fed so far are held unapplied, a sequence or
    /// character still incomplete, and whether a snapshot followed by those
    /// bytes would render the same screen: false inside a string that is
    /// passed on, or when a control byte inside a held sequence has acted.
    pub fn held(&self) -> (usize, bool) {
        match self.state {
            State::Ground => (self.fragment.len(), true),
            State::PassString | State::PassStringEsc => (0, false),
            State::Escape | State::EscInter | State::CsiEntry if self.seq_control => {
                (self.seq_len, false)
            }
            _ => (self.seq_len, true),
        }
    }

    /// Whether a client may write sequences of its own now.
    pub fn between_sequences(&self) -> bool {
        self.held() == (0, true)
    }

    fn start(&mut self) {
        self.seq_len = 1;
        self.seq_control = false;
    }

    fn push(&mut self, byte: u8) {
        self.seq_len += 1;
        self.seq_control |= byte < 0x20;
    }

    fn step(&mut self, byte: u8) {
        // A byte that ends a string without being part of it is read again
        // from a fresh escape state.
        let mut again = true;
        while std::mem::take(&mut again) {
            match self.state {
                State::Ground => self.ground(byte),
                State::Escape => {
                    self.push(byte);
                    self.state = match byte {
                        b'[' => State::CsiEntry,
                        b']' => State::OscString,
                        b'P' | b'X' | b'^' | b'_' => State::CtlString,
                        0x20..=0x2f => State::EscInter,
                        0x18 | 0x1a => State::Ground,
                        // a control inside a sequence acts at once
                        0..=0x1f => State::Escape,
                        _ => State::Ground,
                    };
                }
                State::EscInter => {
                    self.push(byte);
                    if !(0x20..=0x2f).contains(&byte) {
                        self.state = State::Ground;
                    }
                }
                State::CsiEntry => {
                    self.push(byte);
                    if (0x40..=0x7e).contains(&byte)
                        || byte == 0x18
                        || byte == 0x1a
                        || self.seq_len > MAX_CSI
                    {
                        self.state = State::Ground;
                    }
                }
                State::OscString | State::CtlString => {
                    self.push(byte);
                    if byte == 0x07 && self.state == State::OscString
                        || byte == 0x18
                        || byte == 0x1a
                    {
                        self.state = State::Ground;
                    } else if byte == 0x1b {
                        self.state = if self.state == State::OscString {
                            State::OscEsc
                        } else {
                            State::CtlStringEsc
                        };
                    } else if self.seq_len > MAX_STRING {
                        self.state = State::PassString;
                    }
                }
                State::OscEsc | State::CtlStringEsc => {
                    if byte == b'\\' {
                        self.push(byte);
                        self.state = State::Ground;
                    } else {
                        self.start();
                        self.state = State::Escape;
                        again = true;
                    }
                }
                State::PassString => match byte {
                    0x07 | 0x18 | 0x1a => self.state = State::Ground,
                    0x1b => self.state = State::PassStringEsc,
                    _ => {}
                },
                State::PassStringEsc => {
                    if byte == b'\\' {
                        self.state = State::Ground;
                    } else {
                        self.start();
                        self.state = State::Escape;
                        again = true;
                    }
                }
            }
        }
    }

    fn ground(&mut self, byte: u8) {
        if !self.fragment.is_empty() {
            if (0x80..0xc0).contains(&byte) {
                self.fragment.push(byte);
                if full_rune(&self.fragment) {
                    self.fragment.clear();
                }
                return;
            }
            // an incomplete character, then something else
            self.fragment.clear();
        }
        match byte {
            0x1b => {
                self.state = State::Escape;
                self.start();
            }
            0xc0..=0xf7 => {
                self.fragment.clear();
                self.fragment.push(byte);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_model_holds_nothing() {
        assert_eq!(Model::new().held(), (0, true));
        assert!(Model::new().between_sequences());
    }

    #[test]
    fn a_character_is_whole_or_cannot_become_one() {
        assert!(!full_rune(&[]));
        assert!(!full_rune(&[0xe2, 0x82]));
        assert!(full_rune(&[0xe2, 0x82, 0xac]));
        assert!(full_rune(&[0xc0, 0x80]));
        assert!(full_rune(&[0xf0, 0x80]));
        assert!(full_rune(&[0xe0, 0x80]));
        assert!(full_rune(&[0xed, 0xa0]));
        assert!(!full_rune(&[0xf4, 0x8f]));
        assert!(full_rune(&[0xf4, 0x90]));
    }
}

// Experimental replay model, independent of the attach client's parser API.
pub mod grid;
mod width;
