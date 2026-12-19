use std::fmt::Write;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Color {
    #[default]
    Default,
    Palette(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Attr {
    flags: u16,
    fg: Color,
    bg: Color,
}

fn number(field: &[u8]) -> i64 {
    std::str::from_utf8(field)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn color(parts: &[&[u8]], colon: bool) -> (Option<Color>, usize) {
    let byte = |s: &[u8]| std::str::from_utf8(s).ok()?.parse::<u8>().ok();
    match parts {
        [b"5", v, ..] => (byte(v).map(Color::Palette), 2),
        [b"2", _, _, _, ..] => {
            let i = if colon && parts.len() >= 5 { 2 } else { 1 };
            let rgb = || {
                Some(Color::Rgb(
                    byte(parts[i])?,
                    byte(parts[i + 1])?,
                    byte(parts[i + 2])?,
                ))
            };
            (rgb(), 4)
        }
        _ => (None, 0),
    }
}

impl Attr {
    pub(super) fn set(&mut self, body: &[u8]) {
        let mut fields = body.split(|&x| x == b';');
        while let Some(field) = fields.next() {
            let mut sub = field.split(|&x| x == b':');
            let n = number(sub.next().unwrap_or_default());
            let colon = field.contains(&b':');
            match n {
                0 => *self = Self::default(),
                4 if colon && sub.next() == Some(b"0") => self.flags &= !(1 << 4),
                1..=5 | 7..=9 => self.flags |= 1 << n,
                6 => self.flags |= 1 << 5,
                21 => self.flags |= 1 << 4,
                22 => self.flags &= !6,
                23..=25 | 27..=29 => self.flags &= !(1 << (n - 20)),
                30..=37 => self.fg = Color::Palette((n - 30) as u8),
                40..=47 => self.bg = Color::Palette((n - 40) as u8),
                90..=97 => self.fg = Color::Palette((n - 82) as u8),
                100..=107 => self.bg = Color::Palette((n - 92) as u8),
                39 => self.fg = Color::Default,
                49 => self.bg = Color::Default,
                38 | 48 | 58 => {
                    let mut parts = [&[][..]; 5];
                    let mut look = fields.clone();
                    let mut count = 0;
                    for slot in &mut parts {
                        let Some(p) = (if colon { sub.next() } else { look.next() }) else {
                            break;
                        };
                        *slot = p;
                        count += 1;
                    }
                    let (c, used) = color(&parts[..count], colon);
                    if !colon {
                        for _ in 0..used {
                            fields.next();
                        }
                    }
                    if used == 0 || (colon && c.is_none()) {
                        continue;
                    }
                    if n == 38 {
                        self.fg = c.unwrap_or_default()
                    }
                    if n == 48 {
                        self.bg = c.unwrap_or_default()
                    }
                }
                _ => {}
            }
        }
    }
    pub(super) fn sgr(self) -> String {
        let mut s = String::from("\x1b[0");
        for n in [1, 2, 3, 4, 5, 7, 8, 9] {
            if self.flags & (1 << n) != 0 {
                let _ = write!(s, ";{n}");
            }
        }
        for (base, c) in [(38, self.fg), (48, self.bg)] {
            match c {
                Color::Default => {}
                Color::Palette(v) => {
                    let _ = write!(s, ";{base};5;{v}");
                }
                Color::Rgb(r, g, b) => {
                    let _ = write!(s, ";{base};2;{r};{g};{b}");
                }
            }
        }
        s.push('m');
        s
    }
}

// A single UTF-8 scalar lives inline. A combining sequence spills only
// when a second scalar arrives. NUL is a control, never a printed glyph.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Cell {
    pub(super) w: u8,
    pub(super) a: Attr,
    pub(super) bytes: [u8; 4],
    // Keep the uncommon combining buffer behind one pointer. Inlining the
    // String header would charge every blank or ASCII cell another 16 bytes.
    #[allow(clippy::box_collection)]
    pub(super) marks: Option<Box<String>>,
}
impl Cell {
    pub(super) fn one(ch: char) -> Self {
        let mut g = Self::default();
        ch.encode_utf8(&mut g.bytes);
        g
    }
    pub(super) fn is_empty(&self) -> bool {
        self.bytes[0] == 0
    }
    pub(super) fn as_str(&self) -> &str {
        if let Some(s) = &self.marks {
            return s;
        }
        let len = self.bytes.iter().position(|&v| v == 0).unwrap_or(4);
        std::str::from_utf8(&self.bytes[..len]).unwrap_or_default()
    }
    pub(super) fn combine(&mut self, ch: char) {
        if self.is_empty() {
            self.bytes[0] = b' '
        }
        if self.marks.is_none() {
            self.marks = Some(Box::new(self.as_str().to_owned()))
        }
        if let Some(s) = &mut self.marks {
            if s.chars().count() < 17 {
                s.push(ch)
            }
        }
    }
}
impl Cell {
    pub(super) fn blank(a: &Attr) -> Self {
        Self {
            w: 1,
            a: Attr {
                bg: a.bg,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    pub(super) fn glyph(&self) -> &str {
        if self.is_empty() {
            " "
        } else {
            self.as_str()
        }
    }
}
pub(super) fn clear_wide(row: &mut [Cell], x: usize) {
    match row[x].w {
        2 if x + 1 < row.len() => row[x + 1] = Cell::blank(&row[x + 1].a),
        0 if x > 0 && row[x - 1].w == 2 => row[x - 1] = Cell::blank(&row[x - 1].a),
        _ => {}
    }
}
pub(super) fn mend(row: &mut [Cell]) {
    for x in 0..row.len() {
        if (row[x].w == 2 && (x + 1 == row.len() || row[x + 1].w != 0))
            || (row[x].w == 0 && (x == 0 || row[x - 1].w != 2))
        {
            row[x] = Cell::blank(&row[x].a)
        }
    }
}

#[test]
fn layout() {
    fn copy<T: Copy>() {}
    copy::<Attr>();
    println!(
        "Color={} Attr={} Cell={}",
        size_of::<Color>(),
        size_of::<Attr>(),
        size_of::<Cell>()
    );
    assert!(size_of::<Attr>() <= 10);
    assert!(size_of::<Cell>() <= 32);
}
