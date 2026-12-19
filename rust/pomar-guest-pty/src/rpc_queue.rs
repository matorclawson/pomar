use std::{
    collections::VecDeque,
    io::{self, Write},
};

pub(crate) fn pump(s: &mut impl Write, b: &mut VecDeque<u8>) -> io::Result<()> {
    if b.is_empty() {
        return Ok(());
    }
    match s.write(b.as_slices().0) {
        Ok(0) => Err(io::ErrorKind::BrokenPipe.into()),
        Ok(n) => {
            b.drain(..n);
            Ok(())
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(())
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ShortWriter {
        bytes: Vec<u8>,
        blocked: bool,
    }
    impl Write for ShortWriter {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if self.blocked {
                self.blocked = false;
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.blocked = true;
            let n = b.len().min(2);
            self.bytes.extend_from_slice(&b[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn wrapped_queue_survives_short_writes_and_backpressure() {
        let mut q = VecDeque::with_capacity(8);
        q.extend(0..8);
        q.drain(..6);
        q.extend(8..14);
        assert!(!q.as_slices().1.is_empty(), "fixture must wrap");
        let mut w = ShortWriter {
            bytes: Vec::new(),
            blocked: true,
        };
        while !q.is_empty() {
            pump(&mut w, &mut q).unwrap();
        }
        assert_eq!(w.bytes, (6..14).collect::<Vec<_>>());
    }

    #[test]
    fn zero_write_is_broken_pipe_without_consuming_queue() {
        let mut q = VecDeque::from(vec![1, 2]);
        let mut w: &mut [u8] = &mut [];
        assert_eq!(
            pump(&mut w, &mut q).unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(q, VecDeque::from(vec![1, 2]));
    }
}
