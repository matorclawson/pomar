//! Deterministic smoke stress, separate from coverage-guided fuzzing.
use pomar_termstate::{grid::Grid, Model};
fn main() {
    let mut state = 0x51af210343_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };

    let mut buf = [0u8; 32];
    for i in 0..10_000_000 {
        let mut g = Grid::new(4, 2, 3).unwrap();
        for chunk in buf.chunks_mut(8) {
            chunk.copy_from_slice(&next().to_le_bytes())
        }
        let bytes = &buf[..1 + next() as usize % 32];
        let mut m = Model::new();
        m.feed(bytes);
        assert!(m.held().0 <= 65537);
        if i % 2 == 0 {
            g.feed(b"\x1b[?1049h\x1b[31mabc");
        }
        g.feed(bytes);
        if i % 128 == 0 {
            g.resize(1, 1).unwrap();
            let _ = g.snapshot();
        }
    }
    println!("10000000 deterministic inputs consumed, no panics");
}
