//! Streaming SHA-256 for the artifact checksum. Input is bounded by the exporter.
use std::io::{self, Read, Write};
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];
fn block(state: &mut [u32; 8], data: &[u8]) {
    let mut w = [0u32; 64];
    for (dst, b) in w.iter_mut().zip(data.chunks_exact(4)) {
        *dst = u32::from_be_bytes(b.try_into().unwrap())
    }
    for i in 16..64 {
        let x = w[i - 15];
        let y = w[i - 2];
        let s0 = x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3);
        let s1 = y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for i in 0..64 {
        let t = h
            .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
            .wrapping_add((e & f) ^ (!e & g))
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let u = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
            .wrapping_add((a & b) ^ (b & c) ^ (a & c));
        [a, b, c, d, e, f, g, h] = [t.wrapping_add(u), a, b, c, d.wrapping_add(t), e, f, g];
    }
    for (v, x) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *v = v.wrapping_add(x)
    }
}
pub fn scan(mut src: impl Read, size: u64, mut out: impl Write) -> io::Result<String> {
    let mut state = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut left = size as usize;
    let mut buf = [0; 16384];
    while left >= 64 {
        let n = buf.len().min(left / 64 * 64);
        src.read_exact(&mut buf[..n])?;
        for chunk in buf[..n].chunks_exact(64) {
            block(&mut state, chunk)
        }
        out.write_all(&buf[..n])?;
        left -= n;
    }
    let mut tail = [0; 128];
    src.read_exact(&mut tail[..left])?;
    if src.read(&mut [0])? != 0 {
        return Err(io::Error::other("overrun"));
    }
    out.write_all(&tail[..left])?;
    tail[left] = 128;
    let n = if left < 56 { 64 } else { 128 };
    tail[n - 8..n].copy_from_slice(&(size * 8).to_be_bytes());
    for chunk in tail[..n].chunks_exact(64) {
        block(&mut state, chunk)
    }
    Ok(state.map(|x| format!("{x:08x}")).concat())
}
