use super::*;

impl Grid {
    pub(super) fn soft_reset(&mut self) {
        self.modes = [7, 25].into();
        self.insert = false;
        self.keypad = false;
        self.cur.a = Attr::default();
        self.cur.origin = false;
        self.top = 0;
        self.bottom = self.rows - 1;
        self.saved = None;
    }
    fn move_to(&mut self, x: usize, y: usize) {
        self.cur.x = x.min(self.cols - 1);
        self.cur.y = if self.cur.origin {
            (y + self.top).min(self.bottom)
        } else {
            y.min(self.rows - 1)
        };
        self.cur.pending = false;
    }
    fn erase_line(&mut self, n: usize) {
        let row = &mut self.screens[self.active][self.cur.y];
        let (lo, hi) = match n {
            1 => (0, self.cur.x + 1),
            2 => (0, self.cols),
            _ => (self.cur.x, self.cols),
        };
        clear_wide(row, lo);
        clear_wide(row, hi - 1);
        row[lo..hi].fill(Cell::blank(&self.cur.a));
    }
    fn scroll(&mut self, start: usize, n: usize, up: bool, history: bool) {
        let count = n.min(self.bottom + 1 - start);
        if up && history && start == 0 && self.active == 0 {
            for row in &self.screens[0][..count] {
                remember(&mut self.history, self.limit, row)
            }
        }
        let region = &mut self.screens[self.active][start..=self.bottom];
        let blank = Cell::blank(&self.cur.a);
        let i = if up {
            region.rotate_left(count);
            region.len() - count
        } else {
            region.rotate_right(count);
            0
        };
        for row in &mut region[i..i + count] {
            row.fill(blank.clone())
        }
    }
    pub(super) fn scroll_one(&mut self, up: bool) {
        self.scroll(self.top, 1, up, true)
    }

    pub(super) fn csi(&mut self, mut body: &[u8], op: u8) {
        let mut prefix = 0;
        if let Some(&p @ 60..=63) = body.first() {
            prefix = p;
            body = &body[1..]
        }
        let end = body
            .iter()
            .rposition(|&v| !(32..=47).contains(&v))
            .map_or(0, |i| i + 1);
        let inter = &body[end..];
        body = &body[..end];
        let mut args = [0u16; crate::MAX_CSI + 1];
        let mut len = 0;
        if !body.is_empty() {
            for f in body.split(|&x| x == b';').take(args.len()) {
                let head = f.split(|&b| b == b':').next().unwrap_or_default();
                args[len] = std::str::from_utf8(head)
                    .ok()
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(0)
                    .clamp(0, 65535) as u16;
                len += 1
            }
        }
        let first = args[0] as usize;
        let n = first.max(1);
        let second = args[1] as usize;
        let (x, y) = (self.cur.x, self.cur.y);
        let top = if y >= self.top { self.top } else { 0 };
        let bottom = if y <= self.bottom {
            self.bottom
        } else {
            self.rows - 1
        };
        let row = y as isize + 1
            - if self.cur.origin {
                self.top as isize
            } else {
                0
            };
        match (inter, op) {
            (b"$", b'p') => {
                let private = prefix == b'?';
                let state = match (private, first) {
                    (false, 4) => Some(self.insert),
                    (true, 6) => Some(self.cur.origin),
                    (true, 47 | 1047 | 1049) => Some(self.active == 1),
                    (true, 1 | 5 | 7 | 9 | 25 | 1000 | 1002..=1006 | 1015 | 2004) => {
                        Some(self.modes.contains(&first))
                    }
                    _ => None,
                };
                let code = match state {
                    Some(true) => 1,
                    Some(false) => 2,
                    None => 0,
                };
                self.reply(&format!(
                    "\x1b[{}{first};{code}$y",
                    if private { "?" } else { "" }
                ));
                return;
            }
            (b"!", b'p') => {
                self.soft_reset();
                return;
            }
            (b" ", b'q') => {
                self.style = first;
                return;
            }
            (b"", _) => {}
            _ => return,
        }
        if prefix != 0 {
            match (prefix, op) {
                (b'?', b'h' | b'l') => {
                    for &mode in &args[..len] {
                        self.mode(mode as usize, op == b'h')
                    }
                }
                (b'?', b'n') if first == 6 => self.reply(&format!("\x1b[?{row};{}R", x + 1)),
                (b'>', b'c') => self.reply("\x1b[>1;10;0c"),
                (b'>', b'q') => self.reply("\x1bP>|pomar-termstate\x1b\\"),
                _ => {}
            }
            return;
        }
        let blank = Cell::blank(&self.cur.a);
        match op {
            b'@' | b'P' | b'X' => {
                let r = &mut self.screens[self.active][y];
                let count = n.min(self.cols - x);
                let i = match op {
                    b'@' => {
                        r[x..].rotate_right(count);
                        x
                    }
                    b'P' => {
                        r[x..].rotate_left(count);
                        self.cols - count
                    }
                    _ => x,
                };
                r[i..i + count].fill(blank);
                mend(r)
            }
            b'A' | b'F' => {
                self.cur.y = y.saturating_sub(n).max(top);
                if op == b'F' {
                    self.cur.x = 0
                }
            }
            b'B' | b'e' | b'E' => {
                self.cur.y = (y + n).min(bottom);
                if op == b'E' {
                    self.cur.x = 0
                }
            }
            b'C' | b'a' => self.cur.x = (x + n).min(self.cols - 1),
            b'D' => self.cur.x = x.saturating_sub(n),
            b'G' | b'`' => self.cur.x = n.min(self.cols) - 1,
            b'H' | b'f' => self.move_to(second.saturating_sub(1), n - 1),
            b'd' => self.move_to(x, n - 1),
            b'I' | b'Z' => {
                for _ in 0..n.min(self.cols) {
                    self.tab(op == b'I')
                }
            }
            b'K' => {
                self.erase_line(first);
                mend(&mut self.screens[self.active][y])
            }
            b'J' => {
                if first <= 1 {
                    self.erase_line(first)
                }
                let range = match first {
                    0 => y + 1..self.rows,
                    1 => 0..y,
                    2 => 0..self.rows,
                    3 if self.active == 0 => {
                        self.history.clear();
                        0..0
                    }
                    _ => 0..0,
                };
                for r in &mut self.screens[self.active][range] {
                    r.fill(blank.clone())
                }
            }
            b'L' | b'M' if (self.top..=self.bottom).contains(&y) => {
                self.scroll(y, n, op == b'M', false);
                self.cur.x = 0;
            }
            b'S' => self.scroll(self.top, n, true, true),
            b'T' if len <= 1 => self.scroll(self.top, n, false, false),
            b'b' if !self.last.is_empty() => {
                let glyph = self.last.clone();
                let w = width(glyph.as_str().chars().next().unwrap_or(' ')).max(1);
                for _ in 0..n.min(self.rep_limit) {
                    self.put(glyph.clone(), w)
                }
            }
            b'g' if first == 0 => self.tabs[x] = false,
            b'g' if first == 3 => self.tabs.fill(false),
            b'h' | b'l' if args[..len].contains(&4) => self.insert = op == b'h',
            b'm' => self.cur.a.set(body),
            b'r' => {
                let bot = if second == 0 { self.rows } else { second };
                if n < bot && bot <= self.rows {
                    self.top = n - 1;
                    self.bottom = bot - 1;
                    self.move_to(0, 0)
                }
            }
            b's' if len == 0 => self.saved = Some(self.cur.clone()),
            b'u' => {
                if let Some(c) = &self.saved {
                    self.cur = c.clone()
                }
            }
            b'c' if first == 0 => self.reply("\x1b[?62;22c"),
            b'n' if first == 5 => self.reply("\x1b[0n"),
            b'n' if first == 6 => self.reply(&format!("\x1b[{row};{}R", x + 1)),
            b't' if first == 18 => self.reply(&format!("\x1b[8;{};{}t", self.rows, self.cols)),
            _ => {}
        }
        if b"@ABCDEFGHfIZJKLMPSTX`ader".contains(&op) {
            self.cur.pending = false
        }
    }
}
