//! No filesystem extraction. Exactly one ordinary executable, bounded padding.
use super::*;
use ring::digest::{Context, SHA256};
use std::process::{Command, Stdio};

fn elf(h: &[u8; 64], size: u64) -> Result {
    let u16at = |i| u16::from_le_bytes([h[i], h[i + 1]]);
    let start = u64::from_le_bytes(h[32..40].try_into().unwrap());
    let count = u16at(56);
    ensure(
        &h[..7] == b"\x7fELF\x02\x01\x01"
            && matches!(h[7], 0 | 3)
            && matches!(u16at(16), 2 | 3)
            && u16at(18) == 183
            && h[20..24] == [1, 0, 0, 0]
            && u16at(52) == 64
            && u16at(54) == 56
            && count > 0
            && start >= 64
            && start
                .checked_add(u64::from(count) * 56)
                .is_some_and(|end| end <= size),
        "expected Linux AArch64 ELF executable",
    )
}
fn header(name: &str, size: u64) -> [u8; 512] {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[100..108].copy_from_slice(b"0000755\0");
    h[108..116].copy_from_slice(b"0000000\0");
    h[116..124].copy_from_slice(b"0000000\0");
    h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    h[136..147].fill(b'0');
    h[148..156].fill(b' ');
    h[156] = b'0';
    h[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u64 = h.iter().map(|&b| b as u64).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    h
}
fn member(mut h: [u8; 512], name: &str) -> Result<u64> {
    let sum = images::octal(&h[148..156])?;
    h[148..156].fill(b' ');
    let n = images::text(&h[..100])?;
    let n = n.strip_prefix("./").unwrap_or(n);
    let exact = if name == "agy" {
        matches!(n, "antigravity" | "agy" | "bin/agy" | "bin/antigravity")
    } else {
        n == name
    };
    ensure(
        exact
            && h[156] == b'0'
            && h[157..257].iter().all(|x| *x == 0)
            && h[345..].iter().all(|x| *x == 0)
            && &h[257..262] == b"ustar"
            && images::octal(&h[100..108])? & 0o7111 == 0o111
            && sum == h.iter().map(|&b| u64::from(b)).sum::<u64>(),
        "unexpected archive entry",
    )?;
    images::octal(&h[124..136])
}
fn transfer(mut input: impl Read, mut output: impl Write, size: u64, name: &str) -> Result<String> {
    ensure((64..=MAX).contains(&size), "binary size outside limits")?;
    let mut first = [0; 64];
    input.read_exact(&mut first)?;
    elf(&first, size)?;
    output.write_all(&header(name, size))?;
    output.write_all(&first)?;
    let mut hash = Context::new(&SHA256);
    hash.update(&first);
    let mut left = size - 64;
    let mut buf = [0u8; 65536];
    while left > 0 {
        let n = buf.len().min(left as usize);
        input.read_exact(&mut buf[..n])?;
        hash.update(&buf[..n]);
        output.write_all(&buf[..n])?;
        left -= n as u64;
    }
    output.write_all(&[0; 1536][..1024 + (512 - size as usize % 512) % 512])?;
    Ok(hex(hash.finish().as_ref()))
}
fn scan(mut input: impl Read, output: impl Write, expected: &str, target: &str) -> Result<String> {
    let mut block = [0; 512];
    input.read_exact(&mut block)?;
    let size = member(block, expected)?;
    let hash = transfer(&mut input, output, size, target)?;
    let mut tail = vec![];
    input.take(65537).read_to_end(&mut tail)?;
    ensure(
        tail.len() >= 1024
            && tail.len() <= 65536
            && (tail.len() as u64 + size) % 512 == 0
            && tail.iter().all(|b| *b == 0),
        "truncated archive or extra members",
    )?;
    Ok(hash)
}
fn unpack(file: File, expected: &str, target: &str, out: impl Write) -> Result<String> {
    let mut child = Command::new("/usr/bin/gzip")
        .env_clear()
        .arg("-dc")
        .stdin(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let res = scan(child.stdout.take().unwrap(), out, expected, target);
    if res.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let digest = res?;
    ensure(status.success(), "invalid gzip")?;
    Ok(digest)
}
fn entry(agent: &str) -> &'static str {
    match agent {
        "claude" => "bin/claude",
        "codex" => "codex-path/codex",
        _ => "agy",
    }
}
pub(super) fn check(path: &Path, agent: &str) -> Result<String> {
    unpack(owner::input(path)?, entry(agent), entry(agent), io::sink())
}
pub(super) fn stage(agent: &str, raw: &Path, path: &Path) -> Result<String> {
    if agent == "agy" {
        let digest = check(raw, agent)?;
        fs::rename(raw, path)?;
        return Ok(digest);
    }
    let src = owner::input(raw)?;
    let size = src.metadata()?.len();
    let mut child = Command::new("/usr/bin/gzip")
        .env_clear()
        .args(["-n", "-1", "-c"])
        .stdin(Stdio::piped())
        .stdout(new_file(path)?)
        .stderr(Stdio::null())
        .spawn()?;
    let out = child.stdin.take().unwrap();
    let result = if agent == "claude" {
        transfer(src, out, size, entry(agent))
    } else {
        unpack(src, "codex-aarch64-unknown-linux-musl", entry(agent), out)
    };
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let digest = result?;
    ensure(
        status.success() && check(path, agent)? == digest,
        "archive roundtrip failed",
    )?;
    fs::remove_file(raw)?;
    Ok(digest)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Vec<u8> {
        let mut b = vec![0; 120];
        b[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        b[16] = 3;
        b[18] = 183;
        b[20] = 1;
        b[32] = 64;
        b[52] = 64;
        b[54] = 56;
        b[56] = 1;
        b
    }
    #[test]
    fn target_and_layout() -> Result {
        for target in ["bin/claude", "codex-path/codex", "antigravity"] {
            let mut tar = vec![];
            let sum = transfer(fixture().as_slice(), &mut tar, 120, target)?;
            assert_eq!(scan(tar.as_slice(), io::sink(), target, target)?, sum);
            assert!(scan(&tar[..1024], io::sink(), target, target).is_err());
            tar.extend_from_within(..);
            assert!(scan(tar.as_slice(), io::sink(), target, target).is_err());
        }
        Ok(())
    }
    #[test]
    fn reject_wrong_machine_and_links() {
        for (i, b) in [(0, 0xcf), (18, 62), (5, 2), (32, 255)] {
            let mut data = fixture();
            data[i] = b;
            assert!(transfer(data.as_slice(), io::sink(), 120, "agy").is_err());
        }
        for path in ["../agy", "/agy", "nested/agy", "bin/claude"] {
            assert!(member(header(path, 120), "agy").is_err())
        }
        let mut h = header("agy", 120);
        h[156] = b'2';
        assert!(member(h, "agy").is_err());
    }
}
