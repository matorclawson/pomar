//! Bounded YAML block subset. JSON containers use the same duplicate-key guard.
use super::*;
use serde_json::Map;

fn insert(m: &mut Map<String, Value>, k: String, v: Value) -> Result {
    ensure(
        !k.is_empty() && m.insert(k, v).is_none(),
        "duplicate or empty key",
    )
}

fn atom(s: &str, json: bool) -> Result<Value> {
    if s.starts_with('"') || matches!(s, "true" | "false") || s.bytes().all(|b| b.is_ascii_digit())
    {
        let v: Value = serde_json::from_str(s).map_err(|_| bad())?;
        ensure(
            v.is_boolean()
                || v.is_u64()
                || v.as_str()
                    .is_some_and(|v| !v.contains(['\0', '\t', '\r', '\n'])),
            "invalid scalar",
        )?;
        return Ok(v);
    }
    ensure(!json, "invalid JSON scalar")?;
    if s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2 {
        let t = &s[1..s.len() - 1];
        ensure(!t.contains('\''), "invalid single quote")?;
        return Ok(json!(t));
    }
    ensure(
        !s.is_empty()
            && !s.starts_with(['&', '*', '!', '|', '>', '%', '@', '-', '?'])
            && !s.contains(['[', ']', '{', '}', ',', '"', '\''])
            && !s.contains(": ")
            && !matches!(s, "null" | "~" | "---" | "..."),
        "invalid plain scalar",
    )?;
    Ok(json!(s))
}

struct Json<'a>(&'a str);
impl Json<'_> {
    fn eat(&mut self, c: char) -> bool {
        self.0 = self.0.trim_start();
        if let Some(s) = self.0.strip_prefix(c) {
            self.0 = s;
            true
        } else {
            false
        }
    }
    fn value(&mut self, depth: usize) -> Result<Value> {
        ensure(depth < 16, "manifest too deep")?;
        if self.eat('{') {
            let mut m = Map::new();
            if !self.eat('}') {
                loop {
                    ensure(self.0.trim_start().starts_with('"'), "JSON key required")?;
                    let k = self.value(depth + 1)?.as_str().ok_or_else(bad)?.to_owned();
                    ensure(self.eat(':'), "missing colon")?;
                    insert(&mut m, k, self.value(depth + 1)?)?;
                    if self.eat('}') {
                        break;
                    }
                    ensure(self.eat(','), "missing comma")?;
                }
            }
            return Ok(Value::Object(m));
        }
        if self.eat('[') {
            let mut a = vec![];
            if !self.eat(']') {
                loop {
                    a.push(self.value(depth + 1)?);
                    if self.eat(']') {
                        break;
                    }
                    ensure(self.eat(','), "missing comma")?;
                }
            }
            return Ok(Value::Array(a));
        }
        let mut stream = serde_json::Deserializer::from_str(self.0).into_iter::<Value>();
        stream.next().ok_or_else(bad)?.map_err(|_| bad())?;
        let (token, rest) = self.0.split_at(stream.byte_offset());
        self.0 = rest;
        atom(token, true)
    }
}
fn scalar(s: &str) -> Result<Value> {
    if s.starts_with(['{', '[']) {
        let mut j = Json(s);
        let v = j.value(0)?;
        ensure(j.0.trim().is_empty(), "trailing JSON")?;
        Ok(v)
    } else {
        atom(s, false)
    }
}

fn clean(line: &str) -> Result<&str> {
    let mut q = None;
    let mut escape = false;
    for (i, c) in line.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if q == Some('"') && c == '\\' {
            escape = true;
            continue;
        }
        if q == Some(c) {
            q = None
        } else if q.is_none() {
            if c == '#' && (i == 0 || line[..i].ends_with(' ')) {
                return Ok(line[..i].trim_end());
            }
            if matches!(c, '"' | '\'') {
                q = Some(c)
            }
            if matches!(c, '!' | '*' | '&') {
                return Err(bad());
            }
        }
    }
    ensure(q.is_none(), "unterminated quote")?;
    Ok(line.trim_end())
}
type Lines<'a> = std::collections::VecDeque<(usize, &'a str)>;
fn block(lines: &mut Lines, indent: usize) -> Result<Value> {
    ensure(
        indent <= 24 && lines.front().is_some_and(|l| l.0 == indent),
        "invalid indentation",
    )?;
    let list = lines[0].1 == "-";
    let mut a = vec![];
    let mut m = Map::new();
    while let Some(&(n, s)) = lines.front() {
        if n < indent {
            break;
        }
        ensure(
            n == indent && list == (s == "-"),
            "mixed collection or bad indentation",
        )?;
        lines.pop_front();
        if list {
            a.push(block(lines, n + 2)?);
            continue;
        }
        if s.starts_with(['{', '['])
            || !s.contains(": ") && !s.ends_with(':')
            || s.starts_with(['{', '[', '"', '\'']) && !s.contains("\": ") && !s.contains("': ")
        {
            ensure(m.is_empty(), "unexpected scalar")?;
            return scalar(s);
        }
        let (key, raw) = s.split_once(':').ok_or_else(bad)?;
        ensure(key.trim() == key, "invalid key spacing")?;
        ensure(raw.is_empty() || raw.starts_with(' '), "missing space")?;
        let k = atom(key, false)?.as_str().ok_or_else(bad)?.to_owned();
        ensure(valid(&k), "invalid key")?;
        let value = if raw.is_empty() {
            block(lines, n + 2)?
        } else {
            scalar(raw.trim())?
        };
        insert(&mut m, k, value)?;
    }
    Ok(if list {
        Value::Array(a)
    } else {
        Value::Object(m)
    })
}
pub(super) fn parse(s: &str) -> Result<Value> {
    ensure(
        s.len() <= 65536 && !s.contains('\t'),
        "oversized manifest or tab",
    )?;
    if s.trim_start().starts_with(['{', '[']) {
        return scalar(s.trim());
    }
    let mut lines = Lines::new();
    for line in s.lines() {
        let t = clean(line)?;
        if t.is_empty() {
            continue;
        }
        let mut n = t.len() - t.trim_start_matches(' ').len();
        ensure(n % 2 == 0 && n <= 24, "expected two-space indentation")?;
        let mut text = &t[n..];
        if text == "-" || text.starts_with("- ") {
            lines.push_back((n, "-"));
            n += 2;
            ensure(!text.starts_with("-  "), "expected one space after dash")?;
            text = text[1..].trim_start();
        }
        if !text.is_empty() {
            lines.push_back((n, text))
        }
    }
    let v = block(&mut lines, 0)?;
    ensure(lines.is_empty(), "trailing document")?;
    Ok(v)
}

#[test]
fn subset() {
    let yaml="items:\n  - name: 'abc' # comment\n    flags: [true,2]\n    hosts:\n      - a.test\n      - \"b#c\"";
    assert_eq!(
        parse(yaml).unwrap(),
        parse(r#"{"items":[{"name":"abc","flags":[true,2],"hosts":["a.test","b#c"]}]}"#).unwrap()
    );
    for s in [
        "k: 1\nk: 2",
        "k: &a",
        "k: *a",
        "k: !!str x",
        "k:\t1",
        "k:\n   x: y",
        r#"{"a":{"x":1,"\u0078":2}}"#,
        "k: [1,]",
        "k: {\"x\":1,\"x\":2}",
    ] {
        assert!(parse(s).is_err(), "{s}")
    }
}
