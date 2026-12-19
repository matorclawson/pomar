//! Bounded terminal model. The live client parser retains its independent held-byte API.
use super::{width::RANGES, Model};
use std::collections::{BTreeSet, VecDeque};
mod cell;
mod commands;
mod input;
use cell::*;
fn width(ch: char) -> usize {
    let n = ch as u32;
    if n < 768 {
        1
    } else {
        RANGES
            .get(RANGES.partition_point(|r| r.1 < n))
            .filter(|r| r.0 <= n)
            .map_or(1, |r| r.2)
    }
}
fn remember(history: &mut VecDeque<String>, limit: usize, row: &Row) {
    if limit == 0 {
        return;
    }
    let mut line = if history.len() == limit {
        history.pop_front().unwrap_or_default()
    } else {
        String::new()
    };
    line.clear();
    write_row(row, &mut line);
    history.push_back(line);
}
type Row = Vec<Cell>;
fn text(row: &Row) -> String {
    let mut s = String::new();
    write_row(row, &mut s);
    s
}
fn write_row(row: &Row, s: &mut String) {
    let mut end = 0;
    for c in row.iter().filter(|c| c.w != 0) {
        s.push_str(c.glyph());
        if !c.is_empty() {
            end = s.len()
        }
    }
    s.truncate(end);
}
#[derive(Default, Clone)]
struct Cursor {
    x: usize,
    y: usize,
    pending: bool,
    origin: bool,
    a: Attr,
}
pub struct Grid {
    parser: Model,
    seq: Vec<u8>,
    screens: [Vec<Row>; 2],
    active: usize,
    primary_y: usize,
    rep_limit: usize,
    cols: usize,
    rows: usize,
    top: usize,
    bottom: usize,
    history: VecDeque<String>,
    limit: usize,
    cur: Cursor,
    saved: Option<Cursor>,
    modes: BTreeSet<usize>,
    last: Cell,
    title: String,
    style: usize,
    charset: [u8; 2],
    shift: usize,
    insert: bool,
    keypad: bool,
    tabs: Vec<bool>,
    replies: String,
    overflow: bool,
}
fn valid(cols: usize, rows: usize) -> bool {
    (1..=1024).contains(&cols) && (1..=512).contains(&rows) && cols * rows <= 65536
}
impl Grid {
    pub fn new(cols: usize, rows: usize, limit: usize) -> Result<Self, &'static str> {
        if !valid(cols, rows) || limit > 4096 {
            return Err("grid limits");
        }
        let g = vec![vec![Cell::blank(&Attr::default()); cols]; rows];
        Ok(Self {
            parser: Model::new(),
            seq: vec![],
            screens: [g, Vec::new()],
            active: 0,
            primary_y: 0,
            rep_limit: 65535,
            cols,
            rows,
            top: 0,
            bottom: rows - 1,
            history: VecDeque::new(),
            limit,
            cur: Cursor::default(),
            saved: None,
            modes: [7, 25].into(),
            last: Cell::default(),
            title: String::new(),
            style: 0,
            charset: [b'B'; 2],
            shift: 0,
            insert: false,
            keypad: false,
            tabs: (0..cols).map(|i| i > 0 && i % 8 == 0).collect(),
            replies: String::new(),
            overflow: false,
        })
    }
    /// Limit glyph expansion for each REP command on a live PTY.
    pub fn set_repeat_limit(&mut self, n: usize) {
        self.rep_limit = n.clamp(1, 65535)
    }
    /// A snapshot for a local terminal after the synchronization deadline.
    /// Sanitize malformed charset selectors even when synchronization stalls.
    pub fn recovery_snapshot(&self) -> String {
        let mut s = self.snapshot();
        if let Some(i) = s.rfind("\x1b(") {
            s.truncate(i);
            for (tag, b) in ['(', ')'].into_iter().zip(self.charset) {
                s.push('\x1b');
                s.push(tag);
                s.push(if (48..=126).contains(&b) {
                    b as char
                } else {
                    'B'
                });
            }
            if self.shift == 1 {
                s.push('\x0e')
            }
        }
        s
    }
    pub fn position(&self) -> (usize, usize) {
        (self.cur.y, self.cur.x)
    }
    pub fn screen(&self) -> Vec<String> {
        self.screens[self.active].iter().map(text).collect()
    }
    pub fn history(&self) -> &VecDeque<String> {
        &self.history
    }
    pub fn resize(&mut self, cols: usize, rows: usize) -> Result<(), &'static str> {
        if !valid(cols, rows) {
            return Err("grid limits");
        }
        if (cols, rows) == (self.cols, self.rows) {
            return Ok(());
        }
        // The alternate cursor is unrelated to the hidden primary viewport.
        let y = if self.active == 0 {
            self.cur.y
        } else {
            self.primary_y
        };
        let count = self.rows.saturating_sub(rows).min(y);
        for row in self.screens[0].drain(..count) {
            remember(&mut self.history, self.limit, &row);
        }
        if self.active == 0 {
            self.cur.y -= count
        } else {
            self.primary_y -= count;
            if let Some(c) = &mut self.saved {
                c.y = c.y.saturating_sub(count)
            }
        }
        let blank = Cell::blank(&Attr::default());
        for g in &mut self.screens {
            if g.is_empty() {
                continue;
            }
            g.resize_with(rows, Vec::new);
            for row in g {
                row.resize(cols, blank.clone());
                if row[cols - 1].w == 2 {
                    row[cols - 1] = Cell::blank(&row[cols - 1].a)
                }
            }
        }
        self.tabs.truncate(cols);
        self.tabs
            .extend((self.tabs.len()..cols).map(|i| i % 8 == 0));
        self.cols = cols;
        self.rows = rows;
        self.top = 0;
        self.bottom = rows - 1;
        self.cur.pending = false;
        for c in std::iter::once(&mut self.cur).chain(self.saved.iter_mut()) {
            c.x = c.x.min(cols - 1);
            c.y = c.y.min(rows - 1)
        }
        Ok(())
    }
    fn lf(&mut self) {
        self.cur.pending = false;
        if self.cur.y != self.bottom {
            self.cur.y = (self.cur.y + 1).min(self.rows - 1);
            return;
        }
        self.scroll_one(true)
    }
    fn reverse_index(&mut self) {
        self.cur.pending = false;
        if self.cur.y == self.top {
            self.scroll_one(false)
        } else {
            self.cur.y = self.cur.y.saturating_sub(1)
        }
    }
    fn print(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        let w = width(ch);
        if w == 0 {
            let row = &mut self.screens[self.active][self.cur.y];
            let Some(mut x) = self.cur.x.checked_sub(usize::from(!self.cur.pending)) else {
                return;
            };
            if x > 0 && row[x].w == 0 {
                x -= 1
            }
            let s = &mut row[x];
            s.combine(ch);
            self.last.clone_from(s);
            return;
        }
        self.put(Cell::one(ch), w)
    }
    fn put(&mut self, glyph: Cell, w: usize) {
        if w > self.cols {
            return;
        }
        let wrap = self.modes.contains(&7);
        if self.cur.pending && wrap {
            self.cur.x = 0;
            self.lf()
        }
        if self.cur.x + w > self.cols {
            if !wrap {
                return;
            }
            self.screens[self.active][self.cur.y][self.cur.x] = Cell::blank(&self.cur.a);
            self.cur.x = 0;
            self.lf()
        }
        let x = self.cur.x;
        let row = &mut self.screens[self.active][self.cur.y];
        if self.insert {
            row[x..].rotate_right(w);
            row[x..x + w].fill(Cell::blank(&self.cur.a))
        }
        clear_wide(row, x);
        if w == 2 {
            clear_wide(row, x + 1)
        }
        self.last = glyph.clone();
        row[x] = Cell {
            w: w as u8,
            a: self.cur.a,
            ..glyph
        };
        if w == 2 {
            row[x + 1] = Cell {
                a: self.cur.a,
                ..Default::default()
            }
        }
        if self.insert {
            mend(row)
        }
        self.cur.pending = wrap && x + w == self.cols;
        self.cur.x = (x + w).min(self.cols - 1)
    }
    fn mode(&mut self, n: usize, on: bool) {
        match n {
            6 => {
                self.cur.origin = on;
                self.cur.x = 0;
                self.cur.y = if on { self.top } else { 0 };
                self.cur.pending = false
            }
            1048 => {
                if on {
                    self.saved = Some(self.cur.clone())
                } else if let Some(c) = &self.saved {
                    self.cur = c.clone()
                }
            }
            47 | 1047 | 1049 => {
                if on != (self.active == 1) {
                    if on {
                        self.primary_y = self.cur.y;
                    }
                    self.active = usize::from(on);
                    if on {
                        if n == 1049 {
                            self.saved = Some(self.cur.clone())
                        }
                        if self.screens[1].is_empty() {
                            self.screens[1] =
                                vec![vec![Cell::blank(&Attr::default()); self.cols]; self.rows]
                        } else {
                            for row in &mut self.screens[1] {
                                row.fill(Cell::blank(&Attr::default()))
                            }
                        }
                    } else if n == 1049 {
                        if let Some(c) = &self.saved {
                            self.cur = c.clone()
                        }
                    }
                }
            }
            1 | 5 | 7 | 25 | 9 | 1000 | 1002..=1006 | 1015 | 2004 | 2026 => {
                if on {
                    for group in [&[9, 1000, 1002, 1003][..], &[1005, 1006, 1015][..]] {
                        if group.contains(&n) {
                            for i in group {
                                self.modes.remove(i);
                            }
                        }
                    }
                    self.modes.insert(n);
                } else {
                    self.modes.remove(&n);
                }
            }
            _ => {}
        }
    }
    /// Prefer this for a preview at a complete frame boundary. A caller must
    /// bound its wait and report a stalled frame if the closing marker is lost.
    pub fn completed_snapshot(&self) -> Option<String> {
        (self.parser.between_sequences()
            && !self.modes.contains(&2026)
            && self.charset.iter().all(|b| (48..=126).contains(b)))
        .then(|| self.snapshot())
    }

    /// Held bytes and whether replaying those bytes is exact at this point.
    pub fn held(&self) -> (usize, bool) {
        self.parser.held()
    }

    /// Raw Go-compatible diagnostic snapshot. Can include a partial frame
    /// or malformed character set data. Never write this directly to a PTY.
    pub fn snapshot(&self) -> String {
        self.snapshot_status().0
    }

    /// ANSI, cursor reconstruction fidelity, and whether the next REP can
    /// repeat the original last glyph. Matches Go Exact and RepExact.
    pub fn snapshot_status(&self) -> (String, bool, bool) {
        let mut s = String::from(
            "\x1b[?1049l\x1b[!p\x1b[0m\x1b(B\x1b)B\x0f\x1b[r\x1b[?6l\x1b[?7h\x1b[H\x1b[2J",
        );
        draw(&mut s, &self.screens[0]);
        if let Some(c) = &self.saved {
            s.push_str(if c.origin { "\x1b[?6h" } else { "\x1b[?6l" });
            position(&mut s, c, &self.screens[0], 0);
            s.push_str(&c.a.sgr());
            s.push_str("\x1b7\x1b[?6l")
        }
        let g = &self.screens[self.active];
        if self.active == 1 {
            s.push_str("\x1b[?47h\x1b[0m\x1b[H\x1b[2J");
            draw(&mut s, g)
        }
        if self.top != 0 || self.bottom != self.rows - 1 {
            s.push_str(&format!("\x1b[{};{}r", self.top + 1, self.bottom + 1));
        }
        if self
            .tabs
            .iter()
            .enumerate()
            .any(|(i, &v)| v != (i > 0 && i % 8 == 0))
        {
            s.push_str("\x1b[3g");
            for (x, &on) in self.tabs.iter().enumerate() {
                if on {
                    cup(&mut s, 0, x);
                    s.push_str("\x1bH")
                }
            }
        }
        for n in [1, 5, 25, 1004, 2004, 9, 1000, 1002, 1003, 1005, 1006, 1015] {
            s.push_str(&format!(
                "\x1b[?{n}{}",
                if self.modes.contains(&n) { 'h' } else { 'l' }
            ))
        }
        s.push_str(if self.keypad { "\x1b=" } else { "\x1b>" });
        s.push_str(&format!("\x1b[{} q", self.style));
        if !self.title.is_empty() {
            s.push_str("\x1b]2;");
            s.push_str(&self.title);
            s.push('\x07')
        }
        let c = &self.cur;
        let origin = if c.origin { "\x1b[?6h" } else { "\x1b[?6l" };
        s.push_str(origin);
        let exact = !c.origin || (self.top..=self.bottom).contains(&c.y);
        let mut rep_exact = true;
        if c.pending {
            let r = &g[c.y];
            let x = if r[self.cols - 1].w == 0 && self.cols > 1 {
                self.cols - 2
            } else {
                self.cols - 1
            };
            rep_exact = r[x].glyph() == self.last.as_str();
        } else if self.last.is_empty() {
            rep_exact = !self.screens[..=self.active]
                .iter()
                .flatten()
                .flatten()
                .any(|c| !c.is_empty() || c.a != Attr::default());
        } else {
            // REP must see the original last glyph when that glyph is still visible.
            let at = c.y * self.cols + c.x;
            let after = (c.y + 1) * self.cols;
            if let Some(i) = (0..at)
                .rev()
                .chain((after..self.rows * self.cols).rev())
                .find(|i| g[i / self.cols][i % self.cols].as_str() == self.last.as_str())
            {
                let (y, x) = (i / self.cols, i % self.cols);
                s.push_str("\x1b[?6l");
                cup(&mut s, y, x);
                s.push_str(&g[y][x].a.sgr());
                s.push_str(self.last.as_str());
                s.push_str(origin)
            } else {
                rep_exact = false
            }
        }
        position(&mut s, c, g, if c.origin { self.top } else { 0 });
        s.push_str(if self.modes.contains(&7) {
            "\x1b[?7h"
        } else {
            "\x1b[?7l"
        });
        s.push_str(if self.insert { "\x1b[4h" } else { "\x1b[4l" });
        s.push_str(&c.a.sgr());
        s.push_str(&format!(
            "\x1b({}\x1b){}",
            self.charset[0] as char, self.charset[1] as char
        ));
        if self.shift == 1 {
            s.push('\x0e')
        }
        (s, exact, rep_exact)
    }
}
fn cup(s: &mut String, y: usize, x: usize) {
    s.push_str(&format!("\x1b[{};{}H", y + 1, x + 1))
}
fn position(s: &mut String, c: &Cursor, g: &[Row], offset: usize) {
    let cursor = |s: &mut String, x: usize| {
        s.push_str(&format!(
            "\x1b[{};{}H",
            c.y as isize + 1 - offset as isize,
            x + 1
        ))
    };
    if !c.pending {
        cursor(s, c.x);
        return;
    }
    let row = &g[c.y];
    let mut x = row.len() - 1;
    if x > 0 && row[x].w == 0 {
        x -= 1
    }
    cursor(s, x);
    s.push_str(&row[x].a.sgr());
    s.push_str(row[x].glyph())
}
fn draw(s: &mut String, g: &[Row]) {
    for (y, row) in g.iter().enumerate() {
        let default = Attr::default();
        let Some(end) = row
            .iter()
            .rposition(|c| !c.is_empty() || c.w != 1 || c.a != default)
        else {
            continue;
        };
        cup(s, y, 0);
        s.push_str("\x1b[0m");
        let mut a = &default;
        for c in row[..=end].iter().filter(|c| c.w != 0) {
            if *a != c.a {
                a = &c.a;
                s.push_str(&a.sgr())
            }
            s.push_str(c.glyph())
        }
        s.push_str("\x1b[0m")
    }
}
