//! Length-prefixed input and one JSON result per trial. Used by Go's fuzzer.
use pomar_termstate::grid::Grid;
use std::io::{Read, Write};
fn main() {
    let mut input = std::io::stdin().lock();
    let mut out = std::io::stdout().lock();
    let resize = std::env::var_os("POMAR_RESIZE").is_some();
    let mut header = [0; 4];
    while input.read_exact(&mut header).is_ok() {
        let n = u32::from_le_bytes(header) as usize;
        assert!(n <= 4096);
        let mut buf = vec![0; n];
        if n > 0 {
            input.read_exact(&mut buf).unwrap();
        }
        let mut g = Grid::new(12, 4, 6).unwrap();
        let mut data = buf.as_slice();
        while let Some(pos) = data.windows(3).position(|w| resize && w[0] == 255) {
            for b in data[..pos].chunks(3) {
                g.feed(b)
            }
            g.resize(
                1 + usize::from(data[pos + 1] % 32),
                1 + usize::from(data[pos + 2] % 12),
            )
            .unwrap();
            data = &data[pos + 3..];
        }
        for b in data.chunks(3) {
            g.feed(b)
        }
        let replies = g.take_replies().0;
        let (ansi, exact, rep) = g.snapshot_status();
        let answer = (g.screen(), g.history(), ansi, replies, exact, rep, g.held());
        serde_json::to_writer(&mut out, &answer).unwrap();
        out.write_all(b"\n").unwrap();
        out.flush().unwrap();
    }
}
