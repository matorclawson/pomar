use pomar_termstate::grid::Grid;
use serde_json::{json, Value};

#[test]
fn replay_terminal_checkpoints() {
    let source = std::env::var_os("POMAR_REPLAY")
        .map(|p| std::fs::read_to_string(p).unwrap())
        .unwrap_or_else(|| include_str!("fixtures/golden.json").to_owned());
    compare(&source);
}

#[test]
fn reviewer_traps() {
    compare(include_str!("fixtures/traps-golden.json"));
}

fn compare(source: &str) {
    let cases: Vec<Value> = serde_json::from_str(source).unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let name = &case["Name"];
        let number = |v: &Value| v.as_u64().unwrap() as usize;
        let mut grid = Grid::new(
            number(&case["Cols"]),
            number(&case["Rows"]),
            number(&case["History"]),
        )
        .unwrap();
        let events = case["Events"].as_array().unwrap();
        assert!(!events.is_empty());
        assert_eq!(events.len(), case["Checks"].as_array().unwrap().len());
        for (i, e) in events.iter().enumerate() {
            if number(&e["Cols"]) != 0 {
                grid.resize(number(&e["Cols"]), number(&e["Rows"])).unwrap()
            }
            let hex = e["Hex"].as_str().unwrap();
            assert_eq!(hex.len() % 2, 0);
            let bytes: Vec<_> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            for _ in 0..number(&e["Repeat"]).max(1) {
                for b in &bytes {
                    grid.feed(std::slice::from_ref(b));
                }
            }
            let expected = &case["Checks"][i];
            assert_eq!(json!(grid.screen()), expected[0], "{name} event {i} screen");
            assert_eq!(
                json!(grid.history()),
                expected[1],
                "{name} event {i} history"
            );
            assert_eq!(grid.snapshot(), expected[2], "{name} event {i} snapshot");
        }
    }
}
#[test]
fn unknown_modes_do_not_stop_replay_and_dimensions_are_bounded() {
    assert!(Grid::new(usize::MAX, 2, 0).is_err());
    let mut g = Grid::new(2, 1, 1).unwrap();
    assert!(g.resize(0, 0).is_err());
    g.feed(b"\x1b[?9999hX");
    assert_eq!(g.screen()[0], "X");
}

#[test]
fn completed_frame_has_restored_modes_and_no_open_sync() {
    let mut g = Grid::new(80, 24, 32).unwrap();
    g.feed(b"\x1b[?1049h\x1b[?202");
    assert!(g.completed_snapshot().is_none());
    g.feed(b"6h\x1b[?25l\x1b[?2004h\x1b[?1000h\x1b[?1006hframe\x1b[?u");
    assert!(g.completed_snapshot().is_none());
    g.feed(b"\x1b[?2026l");
    let snapshot = g.completed_snapshot().unwrap();
    for seq in ["?47h", "?25l", "?2004h", "?1000h", "?1006h"] {
        assert!(snapshot.contains(&format!("\x1b[{seq}")));
    }
    assert!(!snapshot.contains("?2026h"));
}

#[test]
fn fixed_rows_and_primary_history_survive_alternate_scroll() {
    let mut g = Grid::new(80, 24, 32).unwrap();
    g.feed(b"primary\x1b[?1049h\x1b[2;1HHEADER\x1b[24;1HSTATUS\x1b[3;20r\x1b[20;1H");
    g.feed(&[b'\n'; 64]);
    g.feed(b"\x1b[3;1H\x1bM");
    assert_eq!(g.screen()[1], "HEADER");
    assert_eq!(g.screen()[23], "STATUS");
    g.feed(b"\x1b[r\x1b[24;1H\n\x1b[?1049l!");
    assert_eq!(g.screen()[0], "primary!");
    assert!(g.history().is_empty());
}

#[test]
fn review_commands() {
    compare(include_str!("fixtures/review-golden.json"));
}

#[test]
fn oversized_strings_and_cancelled_sequences_resume() {
    let mut g = Grid::new(16, 3, 6).unwrap();
    g.feed(b"\x1b]0;stable\x07");
    for kind in *b"]PX^_" {
        g.feed(&[27, kind, b'0', b';']);
        g.feed(&[b'a'; 65536]);
        assert!(g.completed_snapshot().is_none());
        g.feed(b"\x1b\\x");
    }
    g.feed(b"\x1b[999\x18y\x1b]2;drop\x1aZ");
    assert_eq!(g.screen()[0], "xxxxxyZ");
    assert!(g.snapshot().contains("\x1b]2;stable\x07"));
    g.feed(b"\x1b]0;");
    g.feed(&[b'x'; 70000]);
    g.feed(b"\x1b[31mQ");
    assert_eq!(g.screen()[0], "xxxxxyZQ");
    assert!(g.completed_snapshot().is_some());
}

#[test]
fn embedded_control_acts_before_final_byte() {
    let mut g = Grid::new(12, 4, 6).unwrap();
    g.feed(b"A\x1b[\n");
    assert!(g.completed_snapshot().is_none());
    assert!(g.snapshot().contains("\x1b[2;2H"));
    g.feed(b"mB");
    assert_eq!(g.screen()[1], " B");
    g.feed(b"\x1b]2;test\x01\x7f\xc2\x80\xff\x07");
    assert!(g.snapshot().contains("\x1b]2;test\x07"));
}

#[test]
fn replies_are_bounded_and_drained() {
    let mut g = Grid::new(12, 4, 6).unwrap();
    g.feed(b"AB\x1b[6n\x1b[?25$p\x1bP$qfoo\x1b\\");
    assert_eq!(
        g.take_replies(),
        ("\x1b[1;3R\x1b[?25;1$y\x1bP0$r\x1b\\".into(), false)
    );
    for _ in 0..20000 {
        g.feed(b"\x1b[5n")
    }
    let (answers, dropped) = g.take_replies();
    assert!(dropped && answers.len() <= 65536 && answers.ends_with("\x1b[0n"));
    assert_eq!(g.take_replies(), (String::new(), false));
}

#[test]
fn malformed_charset_is_diagnostic_only() {
    let mut g = Grid::new(3, 2, 0).unwrap();
    g.feed(b"\x1b(\xb100");
    assert!(g.snapshot().ends_with("\x1b(±\x1b)B"));
    assert!(g.completed_snapshot().is_none());
    g.feed(b"\x1b(B");
    assert!(g.completed_snapshot().is_some());
}

#[test]
fn primary_resize_uses_hidden_cursor_not_alt_cursor() {
    let mut g = Grid::new(80, 24, 32).unwrap();
    g.feed(b"hello\x1b[?1049h\x1b[2;1H");
    g.resize(80, 10).unwrap();
    g.feed(b"\x1b[?1049l!");
    assert_eq!(g.screen()[0], "hello!");
    assert!(g.history().is_empty());
    g.feed(b"\r\nsecond\r\nthird\x1b[?1049h\x1b[H");
    g.resize(80, 1).unwrap();
    g.feed(b"\x1b[?1049l!");
    assert_eq!(g.screen()[0], "third!");
    assert_eq!(g.history().len(), 2);
}

#[test]
fn display_absorbs_queries_in_all_chunkings_and_limits_rep() {
    let bytes=b"A\x1b[6n\x1b[?25$p\x1b]11;?\x07\x1bP$qfoo\x1b\\\x1b[c\x1b[>c\x1b[>q\x1b[18t\x1b[?6n\x1b[5n\x1b[?u\x1b]52;c;discard\x07B\x1b[65535b";
    for chunk in 1..=bytes.len() {
        let mut g = Grid::new(20, 4, 0).unwrap();
        g.set_repeat_limit(3);
        let mut display = vec![];
        for part in bytes.chunks(chunk) {
            g.feed_display(part, &mut display)
        }
        assert_eq!(display, b"AB\x1b[3b");
        assert_eq!(g.screen()[0], "ABBBB");
        let (answers, dropped) = g.take_replies();
        assert!(!dropped);
        assert_eq!(answers.matches("\x1b[1;2R").count(), 1);
        assert!(answers.contains("rgb:0000/0000/0000"));
    }
}
