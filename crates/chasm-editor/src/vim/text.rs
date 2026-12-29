//! Motions and text objects over a text whose characters are its grapheme
//! clusters, with each chip one character of its own.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use super::{Find, Motion};

/// How an operator takes the text a motion crosses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Exclusive,
    /// The character moved to as well.
    Inclusive,
    Lines,
}

/// What an operator works on: characters from `start` up to `end`, or the
/// lines they are both on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub start: usize,
    pub end: usize,
    pub linewise: bool,
}

impl Region {
    pub fn chars(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            linewise: false,
        }
    }

    pub fn lines(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            linewise: true,
        }
    }
}

/// What a character is to the word motions: a word ends where it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Newline,
    Blank,
    Punctuation,
    Word,
    /// Scripts written without spaces, each a word apart from the others.
    Han,
    Hiragana,
    Katakana,
    Hangul,
    Chip,
}

impl Class {
    fn of(ch: &str) -> Self {
        let Some(c) = ch.chars().next() else {
            return Class::Blank;
        };
        match c {
            '\n' => Class::Newline,
            '\u{3040}'..='\u{309F}' => Class::Hiragana,
            '\u{30A0}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}' => {
                Class::Katakana
            }
            '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7AF}' => {
                Class::Hangul
            }
            '\u{3005}'..='\u{3007}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{3FFFF}' => Class::Han,
            _ if c.is_whitespace() => Class::Blank,
            _ if c.is_alphanumeric() || c == '_' => Class::Word,
            _ => Class::Punctuation,
        }
    }

    fn is_space(self) -> bool {
        matches!(self, Class::Newline | Class::Blank)
    }

    /// Whether `self` goes on the word `other` is of; with `big`, all that
    /// isn't space is one word.
    fn joins(self, other: Class, big: bool) -> bool {
        self == other || (big && !self.is_space() && !other.is_space())
    }
}

#[derive(Debug)]
struct Unit {
    start: usize,
    class: Class,
}

pub struct Map<'a> {
    text: &'a str,
    units: Vec<Unit>,
}

impl<'a> Map<'a> {
    /// `chips` are in order and don't overlap.
    pub fn new(text: &'a str, chips: &[Range<usize>]) -> Self {
        let mut units = Vec::with_capacity(text.len());
        let mut plain = |range: Range<usize>| {
            let base = range.start;
            for (ix, ch) in text[range].grapheme_indices(true) {
                units.push(Unit {
                    start: base + ix,
                    class: Class::of(ch),
                });
            }
        };
        let mut at = 0;
        let mut ends = Vec::new();
        for chip in chips.iter().filter(|c| c.end <= text.len()) {
            if chip.start < at || chip.is_empty() {
                continue;
            }
            plain(at..chip.start);
            ends.push(chip.start);
            at = chip.end;
        }
        plain(at..text.len());
        units.extend(ends.into_iter().map(|start| Unit {
            start,
            class: Class::Chip,
        }));
        units.sort_by_key(|u| u.start);
        Self { text, units }
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// The character `offset` is in, or how many there are at the end.
    fn ix(&self, offset: usize) -> usize {
        if offset >= self.len() {
            return self.units.len();
        }
        self.units.partition_point(|u| u.start <= offset) - 1
    }

    fn at(&self, ix: usize) -> usize {
        self.units.get(ix).map_or(self.len(), |u| u.start)
    }

    fn class(&self, ix: usize) -> Option<Class> {
        self.units.get(ix).map(|u| u.class)
    }

    /// The character's text; nothing for a chip, which is no character
    /// commands look for.
    fn ch(&self, ix: usize) -> &'a str {
        match self.class(ix) {
            None | Some(Class::Chip) => "",
            Some(_) => &self.text[self.at(ix)..self.at(ix + 1)],
        }
    }

    /// The start of the character `offset` is in.
    pub fn snap(&self, offset: usize) -> usize {
        self.at(self.ix(offset))
    }

    pub fn next(&self, offset: usize) -> usize {
        self.at(self.ix(offset) + 1)
    }

    /// Past the character at `offset`, but not past its line's end.
    pub fn after(&self, offset: usize) -> usize {
        if offset < self.line_end(offset) {
            self.next(offset)
        } else {
            offset
        }
    }

    pub fn prev(&self, offset: usize) -> usize {
        self.at(self.ix(offset).saturating_sub(1))
    }

    pub fn count(&self, range: Range<usize>) -> usize {
        self.ix(range.end).saturating_sub(self.ix(range.start))
    }

    /// The characters in `range` but line breaks and chips.
    pub fn chars(&self, range: Range<usize>) -> impl Iterator<Item = (usize, &'a str)> + '_ {
        (self.ix(range.start)..self.ix(range.end))
            .map(|ix| (self.at(ix), self.ch(ix)))
            .filter(|(_, ch)| !ch.is_empty() && *ch != "\n")
    }

    pub fn is_blank(&self, offset: usize) -> bool {
        self.class(self.ix(offset)).is_none_or(Class::is_space)
    }

    pub fn line_start(&self, offset: usize) -> usize {
        self.text[..offset].rfind('\n').map_or(0, |ix| ix + 1)
    }

    /// Where the line's break is, or the text's end.
    pub fn line_end(&self, offset: usize) -> usize {
        self.text[offset..]
            .find('\n')
            .map_or(self.len(), |ix| offset + ix)
    }

    /// `offset` on a character: past a line's last one it goes to it.
    pub fn clamp(&self, offset: usize) -> usize {
        let at = self.snap(offset);
        if at == self.line_end(at) && at > self.line_start(at) {
            self.prev(at)
        } else {
            at
        }
    }

    pub fn column(&self, offset: usize) -> usize {
        self.count(self.line_start(offset)..offset)
    }

    /// `n` characters on from `offset`, no further than its line's end.
    pub fn along(&self, offset: usize, n: usize) -> usize {
        self.at(self.ix(offset).saturating_add(n))
            .min(self.line_end(offset))
    }

    /// Past the spaces from `offset` on, on its line.
    pub fn after_blanks(&self, offset: usize) -> usize {
        let mut ix = self.ix(offset);
        while self.class(ix) == Some(Class::Blank) {
            ix += 1;
        }
        self.at(ix)
    }

    pub fn first_nonblank(&self, offset: usize) -> usize {
        self.clamp(self.after_blanks(self.line_start(offset)))
    }

    /// How many lines `start` to `end` are on.
    pub fn lines(&self, start: usize, end: usize) -> usize {
        self.text[start..end].matches('\n').count() + 1
    }

    /// The start of the line `n` below, or of the last; `None` if there is
    /// none below at all.
    pub fn line_down(&self, offset: usize, n: usize) -> Option<usize> {
        let mut start = self.line_start(offset);
        if n > 0 && self.line_end(offset) == self.len() {
            return None;
        }
        for _ in 0..n {
            match self.line_end(start) {
                end if end == self.len() => break,
                end => start = end + 1,
            }
        }
        Some(start)
    }

    fn line_up(&self, offset: usize, n: usize) -> Option<usize> {
        let mut start = self.line_start(offset);
        if n > 0 && start == 0 {
            return None;
        }
        for _ in 0..n {
            if start == 0 {
                break;
            }
            start = self.line_start(start - 1);
        }
        Some(start)
    }

    /// Where `motion` goes from `from`, and how an operator takes the way
    /// there. `None` if it can't go. `column` is what vertical motions aim
    /// for. `op` is set for an operator's motion, which may reach a line's
    /// end.
    pub fn motion(
        &self,
        from: usize,
        motion: &Motion,
        count: Option<usize>,
        column: usize,
        op: bool,
    ) -> Option<(usize, Kind)> {
        let n = count.unwrap_or(1);
        let ix = self.ix(from);
        let to = match *motion {
            Motion::Left => {
                let to = self.at(ix.saturating_sub(n)).max(self.line_start(from));
                (to, Kind::Exclusive)
            }
            Motion::Right => (self.along(from, n), Kind::Exclusive),
            Motion::Down => (self.along(self.line_down(from, n)?, column), Kind::Lines),
            Motion::Up => (self.along(self.line_up(from, n)?, column), Kind::Lines),
            Motion::LineStart => (self.line_start(from), Kind::Exclusive),
            Motion::FirstNonBlank => (self.first_nonblank(from), Kind::Exclusive),
            Motion::LineEnd => {
                let line = match n {
                    1 => from,
                    n => self.line_down(from, n - 1)?,
                };
                (self.line_end(line), Kind::Exclusive)
            }
            Motion::First | Motion::Last => {
                let line = match (count, motion) {
                    (Some(n), _) => self.line_down(0, n - 1).unwrap_or(0),
                    (None, Motion::First) => 0,
                    (None, _) => self.line_start(self.len()),
                };
                (self.first_nonblank(line), Kind::Lines)
            }
            Motion::Word { big } => {
                let mut to = ix;
                let mut last = ix;
                for _ in 0..n {
                    last = to;
                    to = self.word(to, big);
                }
                let (last, to) = (self.at(last), self.at(to));
                // An operator stops at the end of the last word's line.
                let end = self.line_end(last);
                (if op { to.min(end) } else { to }, Kind::Exclusive)
            }
            Motion::End { big } => {
                let to = (0..n).fold(ix, |at, _| self.word_end(at, big));
                (self.at(to), Kind::Inclusive)
            }
            Motion::Back { big } => {
                let to = (0..n).fold(ix, |at, _| self.word_back(at, big));
                (self.at(to), Kind::Exclusive)
            }
            Motion::Find { find, on, again } => {
                let to = self.find(ix, find, on, n, again)?;
                let kind = if find.forward {
                    Kind::Inclusive
                } else {
                    Kind::Exclusive
                };
                (self.at(to), kind)
            }
            Motion::Bracket => {
                let line = self.ix(self.line_end(from));
                let at = (ix..line).find(|ix| pair(self.ch(*ix)).is_some())?;
                (self.at(self.matching(at)?), Kind::Inclusive)
            }
        };
        Some(to)
    }

    /// The start of the next word or empty line.
    fn word(&self, from: usize, big: bool) -> usize {
        let Some(first) = self.class(from) else {
            return from;
        };
        let mut ix = from;
        if !first.is_space() {
            while self.class(ix).is_some_and(|c| c.joins(first, big)) {
                ix += 1;
            }
        }
        while let Some(class) = self.class(ix).filter(|c| c.is_space()) {
            ix += 1;
            if class == Class::Newline && self.class(ix) == Some(Class::Newline) {
                break;
            }
        }
        ix
    }

    fn word_end(&self, from: usize, big: bool) -> usize {
        let mut ix = from + 1;
        while self.class(ix).is_some_and(Class::is_space) {
            ix += 1;
        }
        let Some(first) = self.class(ix) else {
            return self.units.len().saturating_sub(1).max(from);
        };
        while self.class(ix + 1).is_some_and(|c| c.joins(first, big)) {
            ix += 1;
        }
        ix
    }

    /// The start of the word before, or an empty line.
    fn word_back(&self, from: usize, big: bool) -> usize {
        let mut ix = from;
        let first = loop {
            if ix == 0 {
                return 0;
            }
            ix -= 1;
            match self.class(ix) {
                Some(Class::Newline) if ix == 0 || self.class(ix - 1) == Some(Class::Newline) => {
                    return ix;
                }
                Some(class) if !class.is_space() => break class,
                _ => {}
            }
        };
        while ix > 0 && self.class(ix - 1).is_some_and(|c| c.joins(first, big)) {
            ix -= 1;
        }
        ix
    }

    /// Where `cw` on a word stops: at its end, without the space after it.
    pub fn change_word(&self, from: usize, big: bool, n: usize) -> usize {
        let mut ix = self.ix(from);
        let Some(first) = self.class(ix) else {
            return from;
        };
        while self.class(ix + 1).is_some_and(|c| c.joins(first, big)) {
            ix += 1;
        }
        self.at((1..n).fold(ix, |at, _| self.word_end(at, big)) + 1)
    }

    /// The `n`th `on` on the line from character `from`.
    fn find(&self, from: usize, find: Find, on: char, n: usize, again: bool) -> Option<usize> {
        let mut buf = [0; 4];
        let on: &str = on.encode_utf8(&mut buf);
        let offset = self.at(from);
        // Repeating `t` goes past the character it stopped at.
        let skip = usize::from(find.till && again);
        let at = if find.forward {
            let end = self.ix(self.line_end(offset));
            (from + 1 + skip..end)
                .filter(|ix| self.ch(*ix) == on)
                .nth(n - 1)?
        } else {
            let start = self.ix(self.line_start(offset));
            (start..from.saturating_sub(skip))
                .rev()
                .filter(|ix| self.ch(*ix) == on)
                .nth(n - 1)?
        };
        Some(match (find.till, find.forward) {
            (false, _) => at,
            (true, true) => at - 1,
            (true, false) => at + 1,
        })
    }

    /// What an operator takes from `start` up to `end`. A motion that ends
    /// at a line's start leaves the break before it, and takes whole lines
    /// if it began at one's first character.
    pub fn exclusive(&self, start: usize, end: usize) -> Region {
        if end <= start || end != self.line_start(end) {
            return Region::chars(start, end);
        }
        let end = end - 1;
        if start < end && start <= self.after_blanks(self.line_start(start)) {
            Region::lines(start, end)
        } else {
            Region::chars(start, end)
        }
    }

    /// The bracket matching the one at `at`.
    fn matching(&self, at: usize) -> Option<usize> {
        let (open, close, opens) = pair(self.ch(at))?;
        if opens {
            self.close_of(at + 1, open, close)
        } else {
            self.open_of(at, open, close)
        }
    }

    /// The `close` that ends what `from` is in.
    fn close_of(&self, from: usize, open: &str, close: &str) -> Option<usize> {
        let mut depth = 0;
        for ix in from..self.units.len() {
            let ch = self.ch(ix);
            if ch == close {
                if depth == 0 {
                    return Some(ix);
                }
                depth -= 1;
            } else if ch == open {
                depth += 1;
            }
        }
        None
    }

    /// The `open` that starts what is before `end`.
    fn open_of(&self, end: usize, open: &str, close: &str) -> Option<usize> {
        let mut depth = 0;
        for ix in (0..end).rev() {
            let ch = self.ch(ix);
            if ch == open {
                if depth == 0 {
                    return Some(ix);
                }
                depth -= 1;
            } else if ch == close {
                depth += 1;
            }
        }
        None
    }

    /// The text object `what` at `from`, `n` of them.
    pub fn object(&self, from: usize, around: bool, what: char, n: usize) -> Option<Region> {
        let ix = self.ix(from);
        let region = match what {
            'w' | 'W' => self.word_object(ix, around, what == 'W', n),
            '"' | '\'' | '`' => self.quoted(ix, around, what)?,
            '(' | ')' | 'b' => return self.bracketed(ix, around, "(", ")", n),
            '[' | ']' => return self.bracketed(ix, around, "[", "]", n),
            '{' | '}' | 'B' => return self.bracketed(ix, around, "{", "}", n),
            _ => return None,
        };
        Some(Region::chars(self.at(region.start), self.at(region.end)))
    }

    /// The characters of the line character `ix` is on.
    fn line(&self, ix: usize) -> Range<usize> {
        let at = self.at(ix);
        self.ix(self.line_start(at))..self.ix(self.line_end(at))
    }

    fn word_object(&self, ix: usize, around: bool, big: bool, n: usize) -> Range<usize> {
        let line = self.line(ix);
        if line.is_empty() {
            return line;
        }
        let joins = |a: usize, b: usize| match (self.class(a), self.class(b)) {
            (Some(a), Some(b)) => a.joins(b, big),
            _ => false,
        };
        let run_end = |from: usize| {
            let mut end = from;
            while end < line.end && joins(end, from) {
                end += 1;
            }
            end
        };
        let blank = |ix: usize| ix < line.end && self.class(ix) == Some(Class::Blank);
        let ix = ix.min(line.end - 1);
        let mut start = ix;
        while start > line.start && joins(start - 1, ix) {
            start -= 1;
        }
        let mut end = ix;
        let mut spaced = false;
        for _ in 0..n {
            if end >= line.end {
                break;
            }
            let leads = blank(end);
            end = run_end(end);
            if around {
                spaced = leads || blank(end);
                if end < line.end && spaced {
                    end = run_end(end);
                }
            }
        }
        // Without space after it, a word goes with the space before it.
        if around && !spaced {
            while start > line.start && blank(start - 1) {
                start -= 1;
            }
        }
        start..end
    }

    fn quoted(&self, ix: usize, around: bool, quote: char) -> Option<Range<usize>> {
        let mut buf = [0; 4];
        let quote: &str = quote.encode_utf8(&mut buf);
        let line = self.line(ix);
        let mut marks = Vec::new();
        let mut at = line.start;
        while at < line.end {
            match self.ch(at) {
                "\\" => at += 1,
                ch if ch == quote => marks.push(at),
                _ => {}
            }
            at += 1;
        }
        let (open, close) = (marks.as_chunks::<2>().0.iter())
            .map(|[open, close]| (*open, *close))
            .find(|(_, close)| ix <= *close)?;
        if !around {
            return Some(open + 1..close);
        }
        let blank = |ix: usize| self.class(ix) == Some(Class::Blank);
        let (mut start, mut end) = (open, close + 1);
        if blank(end) {
            while blank(end) {
                end += 1;
            }
        } else {
            while start > line.start && blank(start - 1) {
                start -= 1;
            }
        }
        Some(start..end)
    }

    fn bracketed(
        &self,
        ix: usize,
        around: bool,
        open: &str,
        close: &str,
        n: usize,
    ) -> Option<Region> {
        let mut start = if self.ch(ix) == open {
            ix
        } else {
            self.open_of(ix, open, close)?
        };
        for _ in 1..n {
            start = self.open_of(start, open, close)?;
        }
        let end = self.close_of(start + 1, open, close)?;
        if around {
            return Some(Region::chars(self.at(start), self.at(end + 1)));
        }
        let (mut from, mut to) = (self.at(start + 1), self.at(end));
        // Brackets on lines of their own hold the lines between them.
        let opens_line = self.text[from..].starts_with('\n');
        let line = self.line_start(to);
        let closes_line = line > from && self.text[line..to].trim().is_empty();
        if opens_line && line > from + 1 && closes_line {
            return Some(Region::lines(from + 1, line - 1));
        }
        if opens_line && from < to {
            from += 1;
        }
        if closes_line {
            to = (line - 1).max(from);
        }
        Some(Region::chars(from, to))
    }
}

/// The pair a bracket is of, and whether it opens it.
fn pair(ch: &str) -> Option<(&'static str, &'static str, bool)> {
    Some(match ch {
        "(" => ("(", ")", true),
        ")" => ("(", ")", false),
        "[" => ("[", "]", true),
        "]" => ("[", "]", false),
        "{" => ("{", "}", true),
        "}" => ("{", "}", false),
        _ => return None,
    })
}
