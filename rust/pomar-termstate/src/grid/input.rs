use super::*;
use crate::State::*;

impl Grid {
    /// Consume arbitrary PTY output. Partial characters and sequences survive
    /// chunk boundaries. Unknown commands have no visual effect.
    pub fn feed(&mut self, data: &[u8]) {
        self.consume(data, |_| {});
    }
    /// Only complete display commands leave this parser. Query responses
    /// belong to the guest, including when no viewer is connected.
    pub fn feed_display(&mut self, data: &[u8], out: &mut Vec<u8>) {
        self.consume(data, |bytes| out.extend_from_slice(bytes))
    }
    fn consume(&mut self, data: &[u8], mut emit: impl FnMut(&[u8])) {
        for &b in data {
            let mut before = self.parser.state;
            if before == Ground {
                if !self.parser.fragment.is_empty() {
                    if (0x80..0xc0).contains(&b) {
                        let mut bytes = [0; 4];
                        let n = self.parser.fragment.len();
                        bytes[..n].copy_from_slice(&self.parser.fragment);
                        bytes[n] = b;
                        self.parser.step(b);
                        if self.parser.fragment.is_empty() {
                            let ch = std::str::from_utf8(&bytes[..=n])
                                .ok()
                                .and_then(|s| s.chars().next())
                                .unwrap_or('�');
                            if !ch.is_control() {
                                emit(ch.encode_utf8(&mut [0; 4]).as_bytes())
                            }
                            self.print(ch);
                        }
                        continue;
                    }
                    emit("�".as_bytes());
                    self.print('�');
                }
                self.parser.step(b);
                match b {
                    0x1b => {
                        reset(&mut self.seq);
                        self.seq.push(b);
                    }
                    0..=31 | 127 => {
                        if (7..=15).contains(&b) {
                            emit(&[b])
                        }
                        self.control(b)
                    }
                    32..=126 => {
                        emit(&[b]);
                        let ch = if self.charset[self.shift] == b'0' && b >= 95 {
                            " ◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·"
                                .chars()
                                .nth((b - 95) as usize)
                                .unwrap_or(b as char)
                        } else {
                            b as char
                        };
                        self.put(Cell::one(ch), 1)
                    }
                    0xc0..=0xf7 => {}
                    _ => {
                        emit("�".as_bytes());
                        self.print('�')
                    }
                }
                continue;
            }
            // A bare ESC aborts the old string. Model reprocesses this
            // byte in Escape too, so discard all previous string bytes.
            if matches!(before, OscEsc | CtlStringEsc | PassStringEsc) && b != b'\\' {
                reset(&mut self.seq);
                self.seq.push(27);
                before = Escape;
            }
            self.parser.step(b);
            let after = self.parser.state;
            if matches!(after, PassString | PassStringEsc)
                || matches!(before, PassString | PassStringEsc)
            {
                reset(&mut self.seq);
                continue;
            }
            if self.seq.len() < crate::MAX_STRING + 2 {
                self.seq.push(b)
            }
            if (before == CsiEntry || before == Escape) && b < 32 && after != Ground {
                if (7..=15).contains(&b) {
                    emit(&[b])
                }
                self.control(b)
            }
            if after != Ground {
                continue;
            }
            let mut seq = std::mem::take(&mut self.seq);
            if display_command(&seq) {
                emit(&seq)
            }
            match before {
                Escape if !matches!(b, 24 | 26) => self.escape(b),
                EscInter if seq.len() == 3 => match seq[1] {
                    b'(' | b')' => {
                        self.charset[(seq[1] - b'(') as usize] = if b == 0 { b'B' } else { b }
                    }
                    b'#' if b == b'8' => {
                        for row in &mut self.screens[self.active] {
                            row.fill(Cell {
                                w: 1,
                                ..Cell::one('E')
                            })
                        }
                    }
                    _ => {}
                },
                CsiEntry if (64..=126).contains(&b) && seq.len() >= 3 => {
                    let body = &seq[2..seq.len() - 1];
                    if b == b'b' && body.iter().all(u8::is_ascii_digit) && !self.last.is_empty() {
                        let count = std::str::from_utf8(body)
                            .ok()
                            .and_then(|s| s.parse::<i64>().ok())
                            .unwrap_or(1)
                            .clamp(1, self.rep_limit as i64);
                        emit(format!("\x1b[{count}b").as_bytes());
                    }
                    self.csi(body, b)
                }
                OscString | OscEsc | CtlStringEsc if matches!(b, 7 | b'\\') && seq.len() >= 3 => {
                    let end = seq.len() - if b == 7 { 1 } else { 2 };
                    if end >= 2 {
                        let body = &seq[2..end];
                        self.string(seq[1], body);
                        if seq[1] == b']'
                            && matches!(body.split(|&v| v == b';').next(), Some(b"0" | b"2"))
                        {
                            emit(b"\x1b]2;");
                            emit(self.title.as_bytes());
                            emit(b"\x07");
                        }
                    }
                }
                _ => {}
            }
            reset(&mut seq);
            self.seq = seq;
        }
    }

    fn string(&mut self, kind: u8, body: &[u8]) {
        if kind == b'P' && body.starts_with(b"$q") {
            self.reply("\x1bP0$r\x1b\\");
            return;
        }
        if kind != b']' {
            return;
        }
        let mut fields = body.splitn(2, |&b| b == b';');
        let code = fields.next().unwrap_or_default();
        let data = fields.next().unwrap_or_default();
        match code {
            b"0" | b"2" => {
                self.title.clear();
                for ch in String::from_utf8_lossy(data)
                    .chars()
                    .filter(|c| !c.is_control() && *c != '�')
                {
                    if self.title.len() + ch.len_utf8() > 512 {
                        break;
                    }
                    self.title.push(ch)
                }
            }
            b"10" | b"11" | b"12" if data == b"?" => {
                let rgb = if code == b"11" {
                    "0000/0000/0000"
                } else {
                    "ffff/ffff/ffff"
                };
                self.reply(&format!(
                    "\x1b]{};rgb:{rgb}\x1b\\",
                    String::from_utf8_lossy(code)
                ))
            }
            _ => {}
        }
    }

    pub(super) fn tab(&mut self, forward: bool) {
        let x = self.cur.x;
        self.cur.x = if forward {
            (x + 1..self.cols)
                .find(|&i| self.tabs[i])
                .unwrap_or(self.cols - 1)
        } else {
            (1..x).rev().find(|&i| self.tabs[i]).unwrap_or(0)
        }
    }
    fn control(&mut self, b: u8) {
        match b {
            8 => self.cur.x = self.cur.x.saturating_sub(1),
            9 => self.tab(true),
            10..=12 => self.lf(),
            13 => self.cur.x = 0,
            14 | 15 => {
                self.shift = (15 - b) as usize;
                return;
            }
            _ => return,
        }
        self.cur.pending = false
    }
    fn escape(&mut self, b: u8) {
        match b {
            b'7' => self.saved = Some(self.cur.clone()),
            b'8' => self.cur = self.saved.clone().unwrap_or_default(),
            b'D' => self.lf(),
            b'E' => {
                self.cur.x = 0;
                self.lf()
            }
            b'M' => self.reverse_index(),
            b'H' => self.tabs[self.cur.x] = true,
            b'=' | b'>' => self.keypad = b == b'=',
            b'c' => {
                self.soft_reset();
                self.active = 0;
                self.cur = Cursor::default();
                self.style = 0;
                self.title.clear();
                self.last = Cell::default();
                self.charset = [b'B'; 2];
                self.shift = 0;
                for (i, v) in self.tabs.iter_mut().enumerate() {
                    *v = i > 0 && i % 8 == 0
                }
                for row in self.screens.iter_mut().flatten() {
                    row.fill(Cell::blank(&Attr::default()))
                }
            }
            _ => {}
        }
        if !matches!(b, b'=' | b'>' | b'H' | b'7') {
            self.cur.pending = false
        }
    }
    pub(super) fn reply(&mut self, s: &str) {
        if self.replies.len() + s.len() <= crate::MAX_STRING {
            self.replies.push_str(s)
        } else {
            self.overflow = true
        }
    }
    /// Returns complete query replies and whether any were dropped before drain.
    pub fn take_replies(&mut self) -> (String, bool) {
        (
            std::mem::take(&mut self.replies),
            std::mem::take(&mut self.overflow),
        )
    }
}

fn reset(seq: &mut Vec<u8>) {
    seq.clear();
    if seq.capacity() > 1024 {
        *seq = Vec::new()
    }
}

fn display_command(seq: &[u8]) -> bool {
    match seq {
        [27, b'7' | b'8' | b'M' | b'D' | b'E' | b'H' | b'c' | b'=' | b'>'] => true,
        [27, b'(' | b')', 48..=126] | [27, b'#', b'8'] => true,
        [27, b'[', body @ .., op] => {
            if !body.iter().all(|v| (32..=63).contains(v)) {
                return false;
            }
            match *op {
                b'q' => {
                    body.ends_with(b" ") && body[..body.len() - 1].iter().all(u8::is_ascii_digit)
                }
                b'p' => body == b"!",
                b'h' | b'l' => body
                    .strip_prefix(b"?")
                    .unwrap_or(body)
                    .split(|&b| b == b';')
                    .all(|n| {
                        matches!(
                            n,
                            b"1" | b"4"
                                | b"5"
                                | b"6"
                                | b"7"
                                | b"9"
                                | b"25"
                                | b"47"
                                | b"1000"
                                | b"1002"
                                | b"1003"
                                | b"1004"
                                | b"1005"
                                | b"1006"
                                | b"1015"
                                | b"1047"
                                | b"1048"
                                | b"1049"
                                | b"2004"
                                | b"2026"
                        )
                    }),
                _ => {
                    b"@ABCDEFGHfIJKLMPSTXZadegmrsu".contains(op)
                        && body
                            .iter()
                            .all(|&v| v.is_ascii_digit() || matches!(v, b';' | b':'))
                }
            }
        }
        _ => false,
    }
}

#[test]
fn scratch_and_title_are_bounded() {
    let mut g = Grid::new(12, 4, 0).unwrap();
    for n in [65000, 70000] {
        g.feed(b"\x1b]2;");
        g.feed("界".repeat(n / 3).as_bytes());
        g.feed(b"\x07");
        assert_eq!(g.title.len(), 510);
        assert!(g.seq.capacity() <= 1024)
    }
}
