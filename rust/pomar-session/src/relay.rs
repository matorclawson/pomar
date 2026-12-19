//! Direct v2 guest sessions. The existing HTTP client is for the legacy service.
use pomar_frame::*;
pub use pomar_termstate::grid::Grid;
use std::{
    io::{self, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

pub struct Session {
    identity: Seat,
}
impl Session {
    pub fn new(env: &str, id: &str, inc: &str) -> io::Result<Self> {
        Ok(Self {
            identity: Seat::new(env, id, inc)?,
        })
    }
    pub fn attach(self, dir: &Path) -> io::Result<(UnixStream, Seat)> {
        let w = pomar_local::dial(&dir.join("agent.sock"), pomar_local::effective_uid())
            .map_err(io::Error::other)?;
        Ok((w, self.identity))
    }
    pub fn join(self, dir: &Path) -> io::Result<Joined> {
        let (mut wire, id) = self.attach(dir)?;
        wire.set_write_timeout(Some(Duration::from_secs(4)))?;
        wire.write_all(id.preface())?;
        let mut grid = Grid::new(80, 24, 512).map_err(io::Error::other)?;
        let deadline = Instant::now() + Duration::from_secs(6);
        for _ in 0..512 {
            wire.set_read_timeout(Some(
                deadline
                    .checked_duration_since(Instant::now())
                    .ok_or_else(|| io::Error::other("join timeout"))?,
            ))?;
            let f = read_frame(&mut wire, Version::V2).map_err(io::Error::other)?;
            match f.kind {
                DATA => grid.feed(&f.payload),
                PRESENCE => {
                    let p = read_presence(&f.payload);
                    let m = p.message;
                    if p.bad_field
                        || m.session != id.session()
                        || m.epoch == 0
                        || m.you.is_empty()
                        || !m.viewers.as_ref().is_some_and(|v| v.contains(&m.you))
                    {
                        break;
                    }
                    wire.set_read_timeout(None)?;
                    return Ok(Joined {
                        wire,
                        grid,
                        epoch: m.epoch,
                        busy: !m.controller.is_empty(),
                    });
                }
                STATE => (),
                _ => break,
            }
        }
        Err(io::Error::other("invalid guest presence"))
    }
}
pub struct Joined {
    wire: UnixStream,
    grid: Grid,
    pub epoch: u64,
    pub busy: bool,
}
impl Joined {
    fn transition(&mut self, op: &str, event: &str) -> io::Result<()> {
        let next = self
            .epoch
            .checked_add(1)
            .ok_or_else(|| io::Error::other("epoch exhausted"))?;
        write_meta(
            &mut self.wire,
            &Message::Control(ControlMsg {
                op: op.into(),
                epoch: self.epoch,
                ..Default::default()
            }),
        )
        .map_err(io::Error::other)?;
        let end = Instant::now() + Duration::from_secs(5);
        for _ in 0..512 {
            self.wire.set_read_timeout(Some(
                end.checked_duration_since(Instant::now())
                    .ok_or_else(|| io::Error::other("control timeout"))?,
            ))?;
            let f = read_frame(&mut self.wire, Version::V2).map_err(io::Error::other)?;
            match f.kind {
                CONTROL => {
                    let ack = read_control(&f.payload);
                    let m = ack.message;
                    if !ack.bad_field && m.op.is_empty() && m.event == event && m.epoch == next {
                        self.epoch = next;
                        return Ok(());
                    }
                    break;
                }
                DATA | PRESENCE | STATE => (),
                _ => break,
            }
        }
        Err(io::Error::other("control denied"))
    }
    // Snapshot and sequence are published in the same guest event-loop turn.
    pub fn snapshot(&mut self) -> io::Result<(u64, u64, u64, u64)> {
        self.wire.set_read_timeout(Some(Duration::from_secs(4)))?;
        let frame = read_frame(&mut self.wire, Version::V2).map_err(io::Error::other)?;
        let a = read_state(&frame.payload);
        let m = a.message;
        let detail = m
            .detail
            .split_whitespace()
            .map(str::parse::<u64>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(io::Error::other)?;
        if frame.kind != STATE
            || a.bad_field
            || m.state != "running"
            || m.state_seq != self.epoch
            || detail.len() != 3
        {
            return Err(io::Error::other("invalid snapshot fence"));
        }
        Ok((m.seq, detail[0], detail[1], detail[2]))
    }
    pub fn lines(&self) -> Vec<String> {
        self.grid.screen()
    }
    pub fn input(self, bytes: &[u8], paste: bool) -> io::Result<()> {
        self.guarded(bytes, paste, None, None)
    }
    pub fn guarded(
        mut self,
        bytes: &[u8],
        paste: bool,
        epoch: Option<u64>,
        seq: Option<u64>,
    ) -> io::Result<()> {
        if epoch.is_some_and(|e| e != self.epoch) {
            return Err(io::Error::other("controller epoch changed"));
        }
        if let Some(s) = seq {
            if self.snapshot()?.0 != s {
                return Err(io::Error::other("screen changed"));
            }
        }
        if self.busy {
            return Err(io::Error::other("controller attached"));
        }
        let data = encode(bytes, paste)?;
        self.transition(
            &seq.map_or_else(|| "take".into(), |s| format!("guard-{s}")),
            "granted",
        )?;
        write_frame(&mut self.wire, DATA, &data).map_err(io::Error::other)?;
        self.transition("release", "released")
    }
    // The observer never sends input or requests control.
    pub fn observe(mut self, history: &std::sync::Mutex<Option<Grid>>) -> io::Result<()> {
        *history.lock().unwrap() = Some(self.grid);
        loop {
            let f = read_frame(&mut self.wire, Version::V2).map_err(io::Error::other)?;
            match f.kind {
                DATA => {
                    let mut state = history.lock().unwrap();
                    if let Some(g) = state.as_mut() {
                        g.feed(&f.payload);
                        g.take_replies();
                    }
                }
                CLOSE => return Ok(()),
                _ => (),
            }
        }
    }
}
fn encode(b: &[u8], paste: bool) -> io::Result<Vec<u8>> {
    if b.is_empty() || b.len() > 4096 || paste && (b.contains(&27) || b.contains(&0x9b)) {
        return Err(io::Error::other("empty, oversized or unsafe input"));
    }
    Ok(if paste {
        [b"\x1b[200~".as_slice(), b, b"\x1b[201~"].concat()
    } else {
        b.to_vec()
    })
}
#[test]
fn paste_framing() {
    assert_eq!(encode(b"a\nb", true).unwrap(), b"\x1b[200~a\nb\x1b[201~");
    assert!(encode(b"\x1b[201~", true).is_err());
    assert!(encode(&[0; 4097], false).is_err());
    assert_eq!(encode(b"a\r", false).unwrap(), b"a\r");
}
