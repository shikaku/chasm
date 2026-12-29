use super::*;

/// A buffer with Vim keys. `|` in a text is the caret; `<esc>` in keys is
/// Escape, and what is typed in Insert mode goes in as typed.
struct Rig {
    vim: Vim,
    buffer: Buffer,
    chips: Vec<Range<usize>>,
    did: Did,
}

fn rig(text: &str) -> Rig {
    let at = text.find('|').expect("a caret");
    let mut buffer = Buffer::new(&text.replacen('|', "", 1));
    buffer.set_selection(Selection::caret(at));
    let mut vim = Vim {
        mode: VimMode::Normal,
        ..Default::default()
    };
    vim.settle(&mut buffer, &[], false);
    Rig {
        vim,
        buffer,
        chips: Vec::new(),
        did: Did::Done,
    }
}

impl Rig {
    fn keys(&mut self, keys: &str) -> &mut Self {
        let mut rest = keys;
        while let Some(c) = rest.chars().next() {
            let mut target = Target {
                buffer: &mut self.buffer,
                chips: self.chips.clone(),
                held: &[],
                pasted: Vec::new(),
            };
            if let Some(after) = rest.strip_prefix("<esc>") {
                self.vim.escape(&mut target);
                rest = after;
            } else {
                rest = &rest[c.len_utf8()..];
                if self.vim.commands() {
                    self.did = self.vim.key(c, c, &mut target);
                    self.chips = target.chips;
                    if let Did::Undo(count) = self.did {
                        for _ in 0..count {
                            self.buffer.undo();
                        }
                    }
                } else {
                    self.buffer.insert(&c.to_string());
                }
            }
            self.vim.settle(&mut self.buffer, &self.chips, false);
        }
        self
    }

    fn shows(&self) -> String {
        let mut text = self.buffer.text().to_owned();
        text.insert(self.vim.caret(&self.buffer), '|');
        text
    }
}

#[track_caller]
fn check(cases: &[(&str, &str, &str)]) {
    for (text, keys, after) in cases {
        let shows = rig(text).keys(keys).shows();
        assert_eq!(shows, *after, "{keys:?} on {text:?}");
    }
}

#[test]
fn motions() {
    check(&[
        ("a|bc", "h", "|abc"),
        ("|abc", "h", "|abc"),
        ("|abc", "9l", "ab|c"),
        ("|one two", "w", "one |two"),
        ("|one, two", "w", "one|, two"),
        ("|one, two", "W", "one, |two"),
        // `w` and `b` stop on empty lines.
        ("|one\n\ntwo", "w", "one\n|\ntwo"),
        ("one\n\n|two", "b", "one\n|\ntwo"),
        ("one |two", "w", "one tw|o"),
        ("|one two", "e", "on|e two"),
        ("on|e two", "e", "one tw|o"),
        ("one tw|o", "2b", "|one two"),
        ("  a |b", "0", "|  a b"),
        ("  a |b", "^", "  |a b"),
        ("|ab\ncd", "$", "a|b\ncd"),
        ("a\nb\n  |c", "gg", "|a\nb\n  c"),
        ("|a\nb\n  c", "G", "a\nb\n  |c"),
        ("a\nb\n|c", "1G", "|a\nb\nc"),
        ("|a\nb\nc", "2G", "a\n|b\nc"),
        ("|a(b[c]d)", "%", "a(b[c]d|)"),
        ("a(b[c]d|)", "%", "a|(b[c]d)"),
        // A word per script.
        ("|abc日本語", "w", "abc|日本語"),
        ("|привет мир", "w", "привет |мир"),
        // A cluster is one character.
        ("|👨‍👩‍👧x", "l", "👨‍👩‍👧|x"),
    ]);
}

#[test]
fn vertical_motions_keep_their_column() {
    check(&[
        ("abc|d\nx\nabcd", "jj", "abcd\nx\nabc|d"),
        ("|ab\nx\nabcd", "$jj", "ab\nx\nabc|d"),
        ("ab|c\n\nabc", "j", "abc\n|\nabc"),
    ]);
    let mut r = rig("|a\nb");
    assert_eq!(r.keys("k").did, Did::Edge { back: true });
    assert_eq!(r.keys("j").did, Did::Done);
    assert_eq!(r.keys("j").did, Did::Edge { back: false });
    assert_eq!(r.keys("3gk").did, Did::Rows(-3));
}

#[test]
fn finds_stay_on_the_line_and_repeat() {
    check(&[
        ("|a.b.c.d", "f.", "a|.b.c.d"),
        ("|a.b.c.d", "f.;", "a.b|.c.d"),
        ("|a.b.c.d", "2f.,", "a|.b.c.d"),
        ("|a.b.c.d", "t.;", "a.|b.c.d"),
        ("a.b.c|.d", "T.", "a.b.|c.d"),
        ("a.b.|c.d", "T.;", "a.|b.c.d"),
        ("|ab\nx", "fx", "|ab\nx"),
        ("|ab\nx", "dfx", "|ab\nx"),
        ("a.b|c", "dF.", "a|c"),
        ("|ab.c", "dt.", "|.c"),
        ("|ab.c", "df.", "|c"),
    ]);
}

#[test]
fn deletes() {
    check(&[
        ("a|bc", "x", "a|c"),
        ("ab|c", "x", "a|b"),
        ("|abc\nd", "9x", "|\nd"),
        ("a|bc", "X", "|bc"),
        ("a|bc\nd", "D", "|a\nd"),
        ("|one two three", "dw", "|two three"),
        ("|one two three", "2dw", "|three"),
        ("|one two three", "d2w", "|three"),
        // `dw` leaves the line's break.
        ("one |two\nthree", "dw", "one| \nthree"),
        ("a\n|\nb", "dw", "a\n|\nb"),
        ("|one two", "de", "| two"),
        ("one |two", "db", "|two"),
        ("a one\n|two", "db", "a| \ntwo"),
        ("on|e two", "d0", "|e two"),
        ("|a(b)c", "d%", "|c"),
        ("a\n  |b\n  c\nd", "dd", "a\n  |c\nd"),
        ("a\n|b", "dd", "|a"),
        ("|a", "dd", "|"),
        ("|a\nb\nc", "2dd", "|c"),
        ("|a\nb\nc", "dj", "|c"),
        ("a\nb\n|c", "dk", "|a"),
        ("a\n|b\nc", "dG", "|a"),
        ("a\n|b\nc", "dgg", "|c"),
        // Nothing below the last line to take.
        ("a\n|b", "2dd", "a\n|b"),
        ("a\n|b", "dj", "a\n|b"),
        // A cancelled command changes nothing.
        ("|abc", "dzx", "|bc"),
        ("|abc", "d<esc>x", "|bc"),
    ]);
}

#[test]
fn changes_and_inserts() {
    check(&[
        ("|one two", "cwx<esc>", "|x two"),
        ("one| two", "cwx<esc>", "one|xtwo"),
        ("on|e two", "cwx<esc>", "on|x two"),
        ("|one two three", "2cwx<esc>", "|x three"),
        ("|", "cwa<esc>", "|a"),
        ("|", "ciwa<esc>", "|a"),
        ("a|bc", "Cx<esc>", "a|x"),
        ("a|bc", "sx<esc>", "a|xc"),
        ("a\nb|c\nd", "ccx<esc>", "a\n|x\nd"),
        ("a\nb|c\nd", "Sx<esc>", "a\n|x\nd"),
        ("a|b", "ix<esc>", "a|xb"),
        ("a|b", "ax<esc>", "ab|x"),
        ("  a|b", "Ix<esc>", "  |xab"),
        ("|ab\nc", "Ax<esc>", "ab|x\nc"),
        ("|a\nb", "ox<esc>", "a\n|x\nb"),
        ("a\n|b", "Ox<esc>", "a\n|x\nb"),
        ("|a", "3ix<esc>", "xx|xa"),
        ("|a", "2ox<esc>", "a\nx\n|x"),
        ("a|bc", "rx", "a|xc"),
        ("|abc", "2rx", "x|xc"),
        ("a|b", "3rx", "a|b"),
        ("|aBc", "~", "A|Bc"),
        ("|aBc", "9~", "Ab|C"),
        ("|a\nb", ">>", "    |a\nb"),
        ("|a\n\nb", "3>>", "    |a\n\n    b"),
        ("      |a", "<<", "  |a"),
        ("|a\n  b", "J", "a| b"),
        ("|a\n)", "J", "a|)"),
        ("|a\nb\nc\nd", "3J", "a b| c\nd"),
        ("a\n|b", "J", "a\n|b"),
    ]);
}

#[test]
fn text_objects() {
    check(&[
        ("one t|wo three", "diw", "one | three"),
        ("one t|wo three", "daw", "one |three"),
        ("one t|wo", "daw", "on|e"),
        ("one t|wo\nx", "diw", "one| \nx"),
        ("a b,|c d", "diW", "a | d"),
        ("say \"h|i\" x", "di\"", "say \"|\" x"),
        ("|say \"hi\" x", "da\"", "say |x"),
        (r#"|"a\"b" c"#, "di\"", r#""|" c"#),
        ("f(a, (b|), c)", "di(", "f(a, (|), c)"),
        ("f(a, (b), |c)", "ci(x<esc>", "f(|x)"),
        ("a[|b]", "da[", "|a"),
        ("{\n  a\n  |b\n}", "di{", "{\n|}"),
        ("{\n  |a\n}", "ci{x<esc>", "{\n|x\n}"),
        ("|a b", "di(", "|a b"),
    ]);
}

#[test]
fn yanks_and_puts() {
    check(&[
        ("|one two", "ywP", "one| one two"),
        ("|ab", "ylp", "a|ab"),
        ("|a\nb", "yyp", "a\n|a\nb"),
        ("a|b\nc", "yyP", "|ab\nab\nc"),
        ("a|b\nc", "yy", "a|b\nc"),
        ("a\nb|c", "yk", "|a\nbc"),
        ("|a", "yy2p", "a\n|a\na"),
        ("|ab", "x3p", "baa|a"),
        ("|ab", "dwp", "a|b"),
        // The line put in has its indentation.
        ("  |a", "yyp", "  a\n  |a"),
    ]);
}

#[test]
fn visual_mode() {
    check(&[
        ("|abc", "vld", "|c"),
        ("ab|c", "vhd", "|a"),
        ("|one two", "vey$p", "one twoon|e"),
        ("|a\nb\nc", "Vjd", "|c"),
        ("|a\nb\nc", "Vcx<esc>", "|x\nb\nc"),
        ("a|bc", "vrx", "a|xc"),
        ("|abc", "v$U", "|ABC"),
        ("|ABC", "vlu", "|abC"),
        ("|a\nb", "Vj>", "    |a\n    b"),
        ("|a\nb\nc", "VjjJ", "a b| c"),
        ("a|bcd", "vloh", "|abcd"),
        ("a (b|c) d", "vi(d", "a (|) d"),
        ("|one two", "yewviwp", "one on|e"),
        ("|a\nb", "yyjVp", "a\n|a"),
        ("|ab\ncd", "yyjvp", "ab\n\n|ab\nd"),
        ("|abc", "vv", "|abc"),
        ("|abc\nd", "vVd", "|d"),
        ("|abc", "vl<esc>", "a|bc"),
        // Ending on an empty line leaves its break.
        ("a|b\n\nc", "vjd", "|a\nc"),
    ]);
}

#[test]
fn dot_repeats_the_last_change() {
    check(&[
        ("|abcd", "x.", "|cd"),
        ("|abcdef", "2x.", "|ef"),
        ("|abcdef", "x3.", "|ef"),
        ("|one two three", "dw.", "|three"),
        ("|one two", "cwx<esc>w.", "x |x"),
        ("|a\nb", "Ax<esc>j.", "ax\nb|x"),
        ("|a", "ox<esc>.", "a\nx\n|x"),
        ("|abcdef", "vld.", "|ef"),
        ("|a\nb\nc", ">>j.", "    a\n    |b\nc"),
        // Yanking isn't a change.
        ("|abc", "xyl.", "|c"),
        ("|a b", "cw<esc>w.", "| "),
    ]);
}

#[test]
fn undo_goes_by_commands() {
    check(&[
        ("|abc", "xxu", "|bc"),
        ("|one two", "cwabc<esc>u", "|one two"),
        ("|a", "oxy<esc>u", "|a"),
        ("|a\nb\nc", "3>>u", "|a\nb\nc"),
        ("|abc", "vldu", "|abc"),
        ("|abcd", "xxx2u", "|bcd"),
    ]);
}

#[test]
fn a_chip_is_one_character() {
    let chip = |text: &str, keys: &str| {
        let mut r = rig(text);
        r.chips = std::iter::once(2..6).collect();
        r.keys(keys).shows()
    };
    assert_eq!(chip("|a @a b c", "llx"), "a | c");
    assert_eq!(chip("|a @a b c", "wrx"), "a |@a b c");
    assert_eq!(chip("|a @a b c", "wyiwP"), "a |@a b@a b c");
    assert_eq!(chip("|a @a b c", "$bb"), "|a @a b c");
    assert_eq!(chip("|a @a b c", "wv~"), "a |@a b c");
}

#[test]
fn a_change_from_outside_keeps_the_mode_s_caret() {
    let mut r = rig("|abc");
    // A selection made with the mouse is Visual.
    r.buffer.select_range(0..2, false);
    r.vim.settle(&mut r.buffer, &[], false);
    assert_eq!(r.vim.mode(), VimMode::Visual);
    assert_eq!(r.keys("d").shows(), "|c");
    // A caret put past the last character goes onto it.
    r.buffer.set_text("xyz");
    r.buffer.set_selection(Selection::caret(3));
    r.vim.settle(&mut r.buffer, &[], true);
    assert_eq!(r.shows(), "xy|z");
    assert_eq!(r.vim.mode(), VimMode::Normal);
}
