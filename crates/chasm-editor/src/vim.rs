//! Vim editing of a [`Buffer`], with the commands Claude Code's prompt has.
//!
//! The editor feeds it the keys typed outside Insert mode ([`Vim::key`])
//! and does the few things it can't do by itself ([`Did`]). Insert mode is
//! the editor's own typing; what was typed is read back from the text when
//! it ends, for `.` and counts.

mod text;

use std::ops::Range;

use crate::buffer::{Affinity, Buffer, EditKind, Selection, SelectionAfter};
use crate::chips;
use text::{Kind, Map, Region};

const INDENT: &str = "    ";
/// The most a count repeats a command, so a mistyped one can't hang.
const MAX_COUNT: usize = 9_999;
/// The longest text a count or `.` puts in at once, in bytes.
const MAX_REPEATED: usize = 1 << 20;

/// The mode an editor with Vim keys is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VimMode {
    #[default]
    Insert,
    Normal,
    Visual,
    VisualLine,
}

impl VimMode {
    /// What says the mode is on; `None` for Normal, which the block caret
    /// shows.
    pub fn label(self) -> Option<&'static str> {
        match self {
            VimMode::Insert => Some("INSERT"),
            VimMode::Normal => None,
            VimMode::Visual => Some("VISUAL"),
            VimMode::VisualLine => Some("VISUAL LINE"),
        }
    }
}

/// What is left for the editor to do after a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Did {
    Done,
    /// Move by visual rows, which need the layout.
    Rows(isize),
    /// `j` or `k` had no line to go to.
    Edge {
        back: bool,
    },
    Undo(usize),
}

/// The text a key works on.
pub(crate) struct Target<'a> {
    pub buffer: &'a mut Buffer,
    /// Every chip in the text, each of which counts as one character.
    pub chips: Vec<Range<usize>>,
    /// Those that stay chips when they are pasted elsewhere.
    pub held: &'a [Range<usize>],
    /// Where the held chips just put in are.
    pub pasted: Vec<Range<usize>>,
}

impl Target<'_> {
    fn map(&self) -> Map<'_> {
        Map::new(self.buffer.text(), &self.chips)
    }

    /// The start of the character the caret is on.
    fn cursor(&self) -> usize {
        self.map().snap(self.buffer.selection().head)
    }

    fn edit(&mut self, range: Range<usize>, new: &str) {
        chips::follow(&mut self.chips, &range, new.len());
        self.buffer
            .edit(range, new, EditKind::Atomic, SelectionAfter::Collapse);
    }

    fn put_caret(&mut self, offset: usize) {
        self.buffer.set_selection(Selection::caret(offset));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Dedent,
    Replace(char),
    ToggleCase,
    Lower,
    Upper,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Find {
    pub forward: bool,
    /// Stop next to the character (`t`, `T`) rather than on it.
    pub till: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Motion {
    Left,
    Right,
    Up,
    Down,
    Word { big: bool },
    End { big: bool },
    Back { big: bool },
    LineStart,
    FirstNonBlank,
    LineEnd,
    First,
    Last,
    Find { find: Find, on: char, again: bool },
    Bracket,
}

/// How much a Visual selection held, for `.` to take as much.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Extent {
    lines: usize,
    /// Characters on the last line.
    chars: usize,
    linewise: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Span {
    Motion(Motion),
    Lines,
    Object { around: bool, what: char },
    Extent(Extent),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    Cursor,
    After,
    FirstNonBlank,
    LineEnd,
    Below,
    Above,
}

/// A command that changes the text, as `.` repeats it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Cmd {
    Op { op: Op, span: Span },
    Join,
    Put { before: bool },
    Insert(At),
}

#[derive(Clone, Debug)]
struct Repeat {
    cmd: Cmd,
    count: Option<usize>,
    /// What was typed in the Insert mode the command started.
    typed: String,
}

/// The Insert mode a command started.
struct Inserting {
    cmd: Cmd,
    count: Option<usize>,
    /// The text and caret it started from.
    text: String,
    at: usize,
}

#[derive(Clone, Debug)]
struct Register {
    /// Without the last line's break if `linewise`.
    text: String,
    linewise: bool,
    chips: Vec<Range<usize>>,
    held: Vec<Range<usize>>,
}

/// What the command being typed waits for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Wait {
    #[default]
    Key,
    G,
    Find(Find),
    Replace,
    Object {
        around: bool,
    },
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Pending {
    count: Option<usize>,
    /// An operator and the count typed before it.
    op: Option<(Op, Option<usize>)>,
    wait: Wait,
}

impl Pending {
    fn total(&self) -> Option<usize> {
        match (self.op.and_then(|(_, n)| n), self.count) {
            (Some(a), Some(b)) => Some(a.saturating_mul(b).min(MAX_COUNT)),
            (a, b) => a.or(b),
        }
    }
}

#[derive(Default)]
pub(crate) struct Vim {
    mode: VimMode,
    pending: Pending,
    register: Option<Register>,
    find: Option<(Find, char)>,
    /// The column `j` and `k` aim for; `usize::MAX` for a line's end.
    column: Option<usize>,
    /// The first character of a Visual selection and the one the caret is
    /// on, both of them in it.
    visual: (usize, usize),
    /// The selection last put in the buffer, to tell others' changes.
    shown: Selection,
    inserting: Option<Inserting>,
    last: Option<Repeat>,
}

impl Vim {
    pub fn mode(&self) -> VimMode {
        self.mode
    }

    /// Whether keys are commands rather than text.
    pub fn commands(&self) -> bool {
        self.mode != VimMode::Insert
    }

    pub fn is_visual(&self) -> bool {
        matches!(self.mode, VimMode::Visual | VimMode::VisualLine)
    }

    /// Whether the next key is a character to find or replace with, or
    /// names a text object.
    pub fn waits_for_char(&self) -> bool {
        self.pending.wait != Wait::Key
    }

    pub fn cancel_pending(&mut self) {
        self.pending = Pending::default();
    }

    /// The character the block caret is on, empty at an empty line's end.
    pub fn block(&self, buffer: &Buffer, chips: &[Range<usize>]) -> Option<Range<usize>> {
        let at = match self.mode {
            VimMode::Insert => return None,
            VimMode::Normal => buffer.selection().head,
            _ => self.visual.1,
        };
        let map = Map::new(buffer.text(), chips);
        let end = if at < map.line_end(at) {
            map.next(at)
        } else {
            at
        };
        Some(at..end)
    }

    /// The text is no longer the one the Insert mode's command began in,
    /// so leaving it repeats nothing and `.` keeps the command before.
    pub fn forget_insert(&mut self) {
        self.inserting = None;
    }

    /// Goes to Insert mode after the character the caret is on, as `a`, or
    /// after what is selected.
    pub fn start_typing(&mut self, target: &mut Target) {
        if !self.commands() {
            return;
        }
        let map = target.map();
        let at = if self.is_visual() {
            let region = self.visual_region(&map);
            if region.linewise {
                map.line_end(region.end)
            } else {
                region.end
            }
        } else {
            map.after(target.cursor())
        };
        target.put_caret(at);
        target.buffer.begin_group();
        self.pending = Pending::default();
        self.column = None;
        self.mode = VimMode::Insert;
    }

    /// Takes in a selection or text that something else changed: Normal
    /// mode keeps its caret on a character, and a selection is Visual.
    pub fn settle(&mut self, buffer: &mut Buffer, chips: &[Range<usize>], edited: bool) {
        let selection = buffer.selection();
        if !self.commands() || (!edited && selection == self.shown) {
            return;
        }
        self.pending = Pending::default();
        self.column = None;
        let map = Map::new(buffer.text(), chips);
        if selection.is_empty() || edited {
            self.mode = VimMode::Normal;
            let mut at = map.clamp(selection.range().start);
            // The end of a row that wraps is the next one's start; the
            // caret stays on its row, on the last character.
            if !edited && selection.affinity == Affinity::Upstream {
                at = map.prev(at);
            }
            if selection != Selection::caret(at) {
                // Moving by rows keeps its column.
                let goal = buffer.goal_x;
                buffer.set_selection(Selection::caret(at));
                buffer.goal_x = goal;
            }
        } else {
            self.mode = VimMode::Visual;
            let range = selection.range();
            let (start, end) = (map.snap(range.start), map.prev(range.end));
            self.visual = if selection.reversed() {
                (end, start)
            } else {
                (start, end)
            };
        }
        self.shown = buffer.selection();
    }

    /// Escape: ends Insert or Visual mode, or drops a half-typed command.
    /// Whether there was any of them.
    pub fn escape(&mut self, target: &mut Target) -> bool {
        match self.mode {
            VimMode::Insert => self.end_insert(target),
            VimMode::Normal => {
                let typed = std::mem::take(&mut self.pending);
                return typed != Pending::default();
            }
            _ => {
                let at = target.map().clamp(self.visual.1);
                self.normal(at, target);
            }
        }
        self.pending = Pending::default();
        true
    }

    /// Puts the caret of the mode where moving by rows put the buffer's.
    /// One at the end of a row that wraps, which is the next one's start,
    /// goes on the row's last character.
    pub fn moved_by_rows(&mut self, target: &mut Target) {
        let to = target.buffer.selection();
        let map = target.map();
        let at = match to.affinity {
            Affinity::Upstream => map.prev(to.head),
            Affinity::Downstream => map.clamp(to.head),
        };
        self.go(at, target);
    }

    /// The offset the mode's caret is at.
    pub fn caret(&self, buffer: &Buffer) -> usize {
        if self.is_visual() {
            self.visual.1
        } else {
            buffer.selection().head
        }
    }

    /// Runs `key`, a command's character. `typed` is the character the key
    /// types, which on another layout isn't the command's.
    pub fn key(&mut self, key: char, typed: char, target: &mut Target) -> Did {
        match std::mem::take(&mut self.pending.wait) {
            Wait::Key => {}
            Wait::G => {
                let rows = self.pending.total().unwrap_or(1) as isize;
                return match key {
                    'g' => self.motion(Motion::First, target),
                    // By rows only the caret moves.
                    'j' | 'k' if self.pending.op.is_none() => {
                        self.pending = Pending::default();
                        self.column = None;
                        Did::Rows(if key == 'j' { rows } else { -rows })
                    }
                    _ => self.cancelled(),
                };
            }
            Wait::Find(find) => {
                self.find = Some((find, typed));
                let on = typed;
                let again = false;
                return self.motion(Motion::Find { find, on, again }, target);
            }
            Wait::Replace => {
                if typed.is_control() {
                    return self.cancelled();
                }
                let op = Op::Replace(typed);
                return if self.is_visual() {
                    self.visual_op(op, target)
                } else {
                    self.op(op, Span::Motion(Motion::Right), target)
                };
            }
            Wait::Object { around } => {
                let what = key;
                if let Some((op, _)) = self.pending.op {
                    return self.op(op, Span::Object { around, what }, target);
                }
                let count = self.pending.total();
                self.pending = Pending::default();
                let map = target.map();
                let found = map.object(self.visual.1, around, what, count.unwrap_or(1));
                if let Some(region) = found.filter(|r| r.start < r.end) {
                    self.visual = (region.start, map.prev(region.end));
                    self.mode = VimMode::Visual;
                    self.show_visual(target);
                }
                return Did::Done;
            }
        }
        if let Some(digit) = key.to_digit(10).map(|d| d as usize)
            && (digit > 0 || self.pending.count.is_some())
        {
            let count = self.pending.count.unwrap_or(0) * 10 + digit;
            self.pending.count = Some(count.min(MAX_COUNT));
            return Did::Done;
        }
        let find = |forward, till| Wait::Find(Find { forward, till });
        let wait = match key {
            'g' => Some(Wait::G),
            'f' => Some(find(true, false)),
            'F' => Some(find(false, false)),
            't' => Some(find(true, true)),
            'T' => Some(find(false, true)),
            'i' | 'a' if self.is_visual() || self.pending.op.is_some() => {
                Some(Wait::Object { around: key == 'a' })
            }
            'r' if self.pending.op.is_none() => Some(Wait::Replace),
            _ => None,
        };
        if let Some(wait) = wait {
            self.pending.wait = wait;
            return Did::Done;
        }
        let motion = match key {
            'h' => Some(Motion::Left),
            'l' | ' ' => Some(Motion::Right),
            'j' => Some(Motion::Down),
            'k' => Some(Motion::Up),
            'w' | 'W' => Some(Motion::Word { big: key == 'W' }),
            'e' | 'E' => Some(Motion::End { big: key == 'E' }),
            'b' | 'B' => Some(Motion::Back { big: key == 'B' }),
            '0' => Some(Motion::LineStart),
            '^' => Some(Motion::FirstNonBlank),
            '$' => Some(Motion::LineEnd),
            'G' => Some(Motion::Last),
            '%' => Some(Motion::Bracket),
            ';' | ',' => match self.find {
                Some((mut find, on)) => {
                    find.forward ^= key == ',';
                    let again = true;
                    Some(Motion::Find { find, on, again })
                }
                None => return self.cancelled(),
            },
            _ => None,
        };
        if let Some(motion) = motion {
            return self.motion(motion, target);
        }
        if self.is_visual() {
            return self.visual_key(key, target);
        }
        let op = match key {
            'd' => Some(Op::Delete),
            'c' => Some(Op::Change),
            'y' => Some(Op::Yank),
            '>' => Some(Op::Indent),
            '<' => Some(Op::Dedent),
            _ => None,
        };
        match (self.pending.op, op) {
            (Some((pending, _)), Some(op)) if pending == op => {
                return self.op(op, Span::Lines, target);
            }
            (Some(_), _) => return self.cancelled(),
            (None, Some(op)) => {
                self.pending.op = Some((op, self.pending.count.take()));
                return Did::Done;
            }
            (None, None) => {}
        }
        let right = Span::Motion(Motion::Right);
        let to_end = Span::Motion(Motion::LineEnd);
        let insert = |at| Cmd::Insert(at);
        let cmd = match key {
            'x' => return self.op(Op::Delete, right, target),
            's' => return self.op(Op::Change, right, target),
            '~' => return self.op(Op::ToggleCase, right, target),
            'X' => return self.op(Op::Delete, Span::Motion(Motion::Left), target),
            'D' => return self.op(Op::Delete, to_end, target),
            'C' => return self.op(Op::Change, to_end, target),
            'S' => return self.op(Op::Change, Span::Lines, target),
            'Y' => return self.op(Op::Yank, Span::Lines, target),
            'J' => Cmd::Join,
            'p' => Cmd::Put { before: false },
            'P' => Cmd::Put { before: true },
            'i' => insert(At::Cursor),
            'a' => insert(At::After),
            'I' => insert(At::FirstNonBlank),
            'A' => insert(At::LineEnd),
            'o' => insert(At::Below),
            'O' => insert(At::Above),
            'v' | 'V' => {
                self.pending = Pending::default();
                self.mode = if key == 'v' {
                    VimMode::Visual
                } else {
                    VimMode::VisualLine
                };
                self.visual = (target.cursor(), target.cursor());
                self.show_visual(target);
                return Did::Done;
            }
            'u' => {
                let count = self.pending.total().unwrap_or(1);
                self.pending = Pending::default();
                return Did::Undo(count);
            }
            '.' => {
                let count = self.pending.total();
                self.pending = Pending::default();
                self.repeat(count, target);
                return Did::Done;
            }
            _ => return self.cancelled(),
        };
        let count = self.pending.total();
        self.pending = Pending::default();
        self.run(cmd, count, target);
        Did::Done
    }

    /// Enter in Visual mode: a line down, or the character `r` waits for,
    /// which puts one line break in the selection's place.
    pub fn enter(&mut self, target: &mut Target) -> Did {
        match self.pending.wait {
            Wait::Key => return self.key('j', 'j', target),
            Wait::Replace if self.is_visual() => {
                let map = target.map();
                let region = self.visual_region(&map);
                let range = if region.linewise {
                    map.line_start(region.start)..map.line_end(region.end)
                } else {
                    region.start..region.end
                };
                let at = range.start;
                // Undoing it comes back to a caret, not to the selection.
                self.normal(at, target);
                target.edit(range, "\n");
                let at = target.map().clamp(at + 1);
                self.normal(at, target);
                self.column = None;
            }
            _ => {}
        }
        self.cancelled()
    }

    fn cancelled(&mut self) -> Did {
        self.pending = Pending::default();
        Did::Done
    }

    /// Moves the mode's caret to `at`.
    fn go(&mut self, at: usize, target: &mut Target) {
        if self.is_visual() {
            self.visual.1 = at;
            self.show_visual(target);
        } else {
            self.normal(at, target);
        }
    }

    /// Normal mode with the caret at `at`.
    fn normal(&mut self, at: usize, target: &mut Target) {
        self.mode = VimMode::Normal;
        target.put_caret(at);
        self.shown = target.buffer.selection();
    }

    /// Selects what the Visual mode holds.
    fn show_visual(&mut self, target: &mut Target) {
        let region = self.visual_region(&target.map());
        let range = if region.linewise {
            let map = target.map();
            let end = map.line_end(region.end);
            map.line_start(region.start)..map.next(end)
        } else {
            region.start..region.end
        };
        let reversed = self.visual.1 < self.visual.0;
        target.buffer.select_range(range, reversed);
        self.shown = target.buffer.selection();
    }

    fn visual_region(&self, map: &Map) -> Region {
        let (a, b) = self.visual;
        let (start, end) = (a.min(b), a.max(b));
        if self.mode == VimMode::VisualLine {
            Region::lines(start, end)
        } else {
            // An empty line's break stays.
            Region::chars(start, map.next(end).min(map.line_end(end)))
        }
    }

    fn motion(&mut self, motion: Motion, target: &mut Target) -> Did {
        if let Some((op, _)) = self.pending.op {
            return self.op(op, Span::Motion(motion), target);
        }
        let count = self.pending.total();
        self.pending = Pending::default();
        let map = target.map();
        let from = map.snap(self.caret(target.buffer));
        let vertical = matches!(motion, Motion::Up | Motion::Down);
        let column = match (vertical, self.column) {
            (true, Some(column)) => column,
            (true, None) => map.column(from),
            (false, _) => 0,
        };
        let Some((to, _)) = map.motion(from, &motion, count, column, false) else {
            return if vertical && count.is_none() && !self.is_visual() {
                let back = motion == Motion::Up;
                Did::Edge { back }
            } else {
                Did::Done
            };
        };
        let to = map.clamp(to);
        self.column = match motion {
            _ if vertical => Some(column),
            Motion::LineEnd => Some(usize::MAX),
            _ => None,
        };
        self.go(to, target);
        Did::Done
    }

    /// Runs `op`, with the count typed, over `span`.
    fn op(&mut self, op: Op, span: Span, target: &mut Target) -> Did {
        let count = self.pending.total();
        self.pending = Pending::default();
        self.run(Cmd::Op { op, span }, count, target);
        Did::Done
    }

    /// Runs `cmd` from the caret and keeps it for `.`.
    fn run(&mut self, cmd: Cmd, count: Option<usize>, target: &mut Target) {
        self.column = None;
        if !self.execute(&cmd, count, target) || self.mode == VimMode::Insert {
            return;
        }
        let yanks = matches!(cmd, Cmd::Op { op: Op::Yank, .. });
        if !yanks {
            let typed = String::new();
            self.last = Some(Repeat { cmd, count, typed });
        }
    }

    fn repeat(&mut self, count: Option<usize>, target: &mut Target) {
        let Some(mut last) = self.last.clone() else {
            return;
        };
        last.count = count.or(last.count);
        self.column = None;
        if self.execute(&last.cmd, last.count, target) && self.mode == VimMode::Insert {
            let at = target.cursor();
            target.edit(at..at, &last.typed);
            self.end_insert(target);
        }
        self.last = Some(last);
    }

    /// Whether `cmd` had something to do.
    fn execute(&mut self, cmd: &Cmd, count: Option<usize>, target: &mut Target) -> bool {
        match cmd {
            Cmd::Op { op, span } => {
                let map = target.map();
                let Some(region) = resolve(&map, target.cursor(), *op, span, count) else {
                    return false;
                };
                if *op == Op::Change {
                    target.buffer.begin_group();
                }
                self.apply(*op, region, target);
                if *op == Op::Change {
                    self.begin_insert(cmd.clone(), count, target.buffer);
                } else if *op == Op::ToggleCase && *span == Span::Motion(Motion::Right) {
                    // On to the character after those changed.
                    let map = target.map();
                    let end = (0..count.unwrap_or(1)).fold(region.start, |at, _| {
                        if at < map.line_end(at) {
                            map.next(at)
                        } else {
                            at
                        }
                    });
                    let at = map.clamp(end);
                    self.normal(at, target);
                } else if matches!(op, Op::Replace(_)) && *span == Span::Motion(Motion::Right) {
                    let map = target.map();
                    let last = (1..count.unwrap_or(1)).fold(region.start, |at, _| map.next(at));
                    self.normal(last, target);
                }
                true
            }
            Cmd::Join => {
                let lines = count.unwrap_or(2).max(2);
                self.join(target.cursor(), lines, target)
            }
            Cmd::Put { before } => self.put(*before, count.unwrap_or(1), target),
            Cmd::Insert(at) => {
                let map = target.map();
                let from = target.cursor();
                let (start, end) = (map.line_start(from), map.line_end(from));
                let (caret, opens) = match at {
                    At::Cursor => (from, false),
                    At::After if from < end => (map.next(from), false),
                    At::After | At::LineEnd => (end, false),
                    At::FirstNonBlank => (map.after_blanks(start), false),
                    At::Below => (end, true),
                    At::Above => (start, true),
                };
                target.buffer.begin_group();
                if opens {
                    target.edit(caret..caret, "\n");
                }
                target.put_caret(caret + usize::from(opens && *at == At::Below));
                self.begin_insert(cmd.clone(), count, target.buffer);
                true
            }
        }
    }

    fn begin_insert(&mut self, cmd: Cmd, count: Option<usize>, buffer: &mut Buffer) {
        buffer.begin_group();
        self.pending = Pending::default();
        self.column = None;
        self.mode = VimMode::Insert;
        self.inserting = Some(Inserting {
            cmd,
            count,
            text: buffer.text().to_owned(),
            at: buffer.selection().head,
        });
    }

    fn end_insert(&mut self, target: &mut Target) {
        if let Some(Inserting {
            cmd,
            count,
            text,
            at,
        }) = self.inserting.take()
        {
            let (before, after) = text.split_at(at);
            let typed = (target.buffer.text().strip_prefix(before))
                .and_then(|rest| rest.strip_suffix(after))
                .unwrap_or_default()
                .to_owned();
            let more = count.unwrap_or(1).saturating_sub(1);
            if let Cmd::Insert(place) = &cmd
                && more > 0
                && !typed.is_empty()
            {
                let line = match place {
                    At::Below | At::Above => format!("\n{typed}"),
                    _ => typed.clone(),
                };
                let more = more.min(MAX_REPEATED / line.len());
                let at = at + typed.len();
                target.edit(at..at, &line.repeat(more));
            }
            self.last = Some(Repeat { cmd, count, typed });
        }
        target.buffer.end_composition();
        target.buffer.end_group();
        let map = target.map();
        let from = map.snap(target.buffer.selection().range().start);
        let at = if from > map.line_start(from) {
            map.prev(from)
        } else {
            from
        };
        self.normal(at, target);
    }

    fn visual_key(&mut self, key: char, target: &mut Target) -> Did {
        let op = match key {
            'd' | 'x' => Op::Delete,
            'c' | 's' => Op::Change,
            'y' => Op::Yank,
            '>' => Op::Indent,
            '<' => Op::Dedent,
            '~' => Op::ToggleCase,
            'u' => Op::Lower,
            'U' => Op::Upper,
            'J' => {
                let region = self.visual_region(&target.map());
                let lines = target.map().lines(region.start, self.visual_end()).max(2);
                self.pending = Pending::default();
                self.normal(region.start, target);
                self.run(Cmd::Join, Some(lines), target);
                return Did::Done;
            }
            'p' | 'P' => {
                self.pending = Pending::default();
                self.put_over(key == 'P', target);
                return Did::Done;
            }
            'o' => {
                self.pending = Pending::default();
                self.visual = (self.visual.1, self.visual.0);
                self.show_visual(target);
                return Did::Done;
            }
            'v' | 'V' => {
                self.pending = Pending::default();
                let mode = if key == 'v' {
                    VimMode::Visual
                } else {
                    VimMode::VisualLine
                };
                if self.mode == mode {
                    let at = target.map().clamp(self.visual.1);
                    self.normal(at, target);
                } else {
                    self.mode = mode;
                    self.show_visual(target);
                }
                return Did::Done;
            }
            _ => return self.cancelled(),
        };
        self.visual_op(op, target)
    }

    fn visual_end(&self) -> usize {
        self.visual.0.max(self.visual.1)
    }

    fn visual_op(&mut self, op: Op, target: &mut Target) -> Did {
        let map = target.map();
        let region = self.visual_region(&map);
        let end = self.visual_end();
        let lines = map.lines(region.start, end);
        let first = if lines == 1 {
            region.start
        } else {
            map.line_start(end)
        };
        let span = Span::Extent(Extent {
            lines,
            chars: map.count(first..map.next(end)),
            linewise: region.linewise,
        });
        let start = if region.linewise {
            map.line_start(region.start)
        } else {
            region.start
        };
        self.pending = Pending::default();
        // Undoing it comes back to a caret, not to the selection.
        self.normal(start, target);
        self.run(Cmd::Op { op, span }, None, target);
        Did::Done
    }

    fn yank(&mut self, range: Range<usize>, linewise: bool, target: &Target) {
        let within = |ranges: &[Range<usize>]| -> Vec<Range<usize>> {
            (ranges.iter())
                .filter(|r| range.start <= r.start && r.end <= range.end)
                .map(|r| r.start - range.start..r.end - range.start)
                .collect()
        };
        self.register = Some(Register {
            text: target.buffer.text()[range.clone()].to_owned(),
            linewise,
            chips: within(&target.chips),
            held: within(target.held),
        });
    }

    /// Does `op` to `region`, leaving the caret where Vim does.
    fn apply(&mut self, op: Op, region: Region, target: &mut Target) {
        let map = target.map();
        let text = target.buffer.text();
        let range = if region.linewise {
            map.line_start(region.start)..map.line_end(region.end)
        } else {
            region.start..region.end
        };
        let at = match op {
            Op::Yank => {
                let cursor = target.cursor();
                let at = if region.linewise {
                    cursor.min(region.start)
                } else {
                    range.start
                };
                self.yank(range, region.linewise, target);
                target.map().clamp(at)
            }
            Op::Delete | Op::Change if range.is_empty() && !region.linewise => range.start,
            Op::Delete if region.linewise => {
                self.yank(range.clone(), true, target);
                // With its line break, or for the last line the one before.
                let cut = if range.end < text.len() {
                    range.start..range.end + 1
                } else {
                    range.start.saturating_sub(1)..range.end
                };
                let at = cut.start;
                target.edit(cut, "");
                let map = target.map();
                // The line that took its place, or the new last one.
                let line = if at < map.len() && at == range.start {
                    at
                } else {
                    map.line_start(at)
                };
                map.first_nonblank(line)
            }
            Op::Delete | Op::Change => {
                self.yank(range.clone(), region.linewise, target);
                let at = range.start;
                target.edit(range, "");
                if op == Op::Change {
                    at
                } else {
                    target.map().clamp(at)
                }
            }
            Op::Indent | Op::Dedent => {
                let lines = map.line_start(range.start)..map.line_end(range.end);
                let shifted: Vec<_> = (text[lines.clone()].split('\n'))
                    .map(|line| shift(line, op == Op::Dedent))
                    .collect();
                let start = lines.start;
                // Line by line, so that the chips in them are followed.
                let mut at = start;
                let was: Vec<usize> = text[lines].split('\n').map(str::len).collect();
                let edits: Vec<_> = (was.iter().zip(&shifted))
                    .map(|(len, line)| {
                        let from = at;
                        at += len + 1;
                        (from, *len, line.clone())
                    })
                    .collect();
                target.buffer.begin_group();
                for (from, len, line) in edits.into_iter().rev() {
                    if line.len() > len {
                        target.edit(from..from, INDENT);
                    } else {
                        target.edit(from..from + (len - line.len()), "");
                    }
                }
                target.buffer.end_group();
                target.map().first_nonblank(start)
            }
            Op::Replace(_) | Op::ToggleCase | Op::Lower | Op::Upper => {
                let changed: Vec<_> = (map.chars(range.clone()))
                    .filter_map(|(at, ch)| {
                        let new = recased(op, ch);
                        (new != ch).then(|| (at..at + ch.len(), new))
                    })
                    .collect();
                target.buffer.begin_group();
                for (at, new) in changed.into_iter().rev() {
                    target.edit(at, &new);
                }
                target.buffer.end_group();
                target.map().clamp(range.start)
            }
        };
        self.normal(at, target);
    }

    /// Joins `lines` lines from the caret's on.
    fn join(&mut self, from: usize, lines: usize, target: &mut Target) -> bool {
        let mut at = None;
        target.buffer.begin_group();
        for _ in 1..lines {
            let map = target.map();
            let end = map.line_end(from);
            if end == map.len() {
                break;
            }
            let next = map.after_blanks(end + 1);
            let text = target.buffer.text();
            let line = &text[map.line_start(from)..end];
            let apart = !line.is_empty()
                && !line.ends_with([' ', '\t'])
                && !text[next..].starts_with(['\n', ')'])
                && next < text.len();
            target.edit(end..next, if apart { " " } else { "" });
            at = Some(end);
        }
        target.buffer.end_group();
        let Some(at) = at else {
            return false;
        };
        let at = target.map().clamp(at);
        self.normal(at, target);
        true
    }

    /// Puts the register's text in beside the caret.
    fn put(&mut self, before: bool, count: usize, target: &mut Target) -> bool {
        let Some(register) = self.register.clone() else {
            return false;
        };
        let map = target.map();
        let from = target.cursor();
        let (start, end) = (map.line_start(from), map.line_end(from));
        let at = match (register.linewise, before) {
            (true, true) => start,
            (true, false) => end,
            (false, true) => from,
            (false, false) if from < end => map.next(from),
            (false, false) => from,
        };
        let lead = usize::from(register.linewise && !before);
        let count = count.min((MAX_REPEATED / (register.text.len() + 1)).max(1));
        self.insert_register(&register, at..at, count, lead == 1, before, target);
        true
    }

    /// Replaces `range` with `count` of `register`: lines each on their
    /// own, with a break before (`lead`) and after (`trail`) them.
    fn insert_register(
        &mut self,
        register: &Register,
        range: Range<usize>,
        count: usize,
        lead: bool,
        trail: bool,
        target: &mut Target,
    ) {
        let (lead, between, trail) = match register.linewise {
            true => (lead, "\n", trail),
            false => (false, "", false),
        };
        let mut new = String::new();
        if lead {
            new.push('\n');
        }
        let first = range.start + new.len();
        let (mut chips, mut held) = (Vec::new(), Vec::new());
        for n in 0..count {
            if n > 0 {
                new.push_str(between);
            }
            let base = range.start + new.len();
            let moved = |r: &Range<usize>| r.start + base..r.end + base;
            chips.extend(register.chips.iter().map(moved));
            held.extend(register.held.iter().map(moved));
            new.push_str(&register.text);
        }
        let end = range.start + new.len();
        if trail {
            new.push('\n');
        }
        target.edit(range, &new);
        target.chips.extend(chips);
        target.chips.sort_by_key(|r| r.start);
        target.pasted.extend(held);
        let map = target.map();
        let at = if register.linewise {
            map.first_nonblank(first)
        } else if register.text.contains('\n') || end == first {
            map.clamp(first)
        } else {
            map.prev(end)
        };
        self.normal(at, target);
    }

    /// Replaces the Visual selection with the register, which then holds
    /// what was selected unless `keep`.
    fn put_over(&mut self, keep: bool, target: &mut Target) {
        let map = target.map();
        let region = self.visual_region(&map);
        let Some(register) = self.register.clone() else {
            self.normal(map.clamp(region.start), target);
            return;
        };
        let range = if region.linewise {
            map.line_start(region.start)..map.line_end(region.end)
        } else {
            region.start..region.end
        };
        self.yank(range.clone(), region.linewise, target);
        self.normal(range.start, target);
        // Lines put over characters stand on lines of their own.
        let apart = !region.linewise;
        self.insert_register(&register, range.clone(), 1, apart, apart, target);
        if region.linewise {
            let at = target.map().first_nonblank(range.start);
            self.normal(at, target);
        }
        if keep {
            self.register = Some(register);
        }
        self.column = None;
    }
}

/// What `op` over `span` from `from` takes; `None` if there is nothing
/// for it to do.
fn resolve(map: &Map, from: usize, op: Op, span: &Span, count: Option<usize>) -> Option<Region> {
    let times = count.unwrap_or(1);
    let region = match span {
        Span::Lines => Region::lines(from, map.line_down(from, times - 1)?),
        Span::Object { around, what } => map.object(from, *around, *what, times)?,
        Span::Extent(extent) => {
            let last = match extent.lines {
                1 => from,
                n => map.line_down(from, n - 1).unwrap_or(from),
            };
            if extent.linewise {
                Region::lines(from, last)
            } else {
                let first = if extent.lines == 1 {
                    from
                } else {
                    map.line_start(last)
                };
                Region::chars(from, map.along(first, extent.chars).max(from))
            }
        }
        Span::Motion(Motion::Word { big }) if op == Op::Change && !map.is_blank(from) => {
            Region::chars(from, map.change_word(from, *big, times))
        }
        Span::Motion(motion) => {
            let (to, kind) = map.motion(from, motion, count, 0, true)?;
            if matches!(op, Op::Replace(_)) && map.count(from..to) < times {
                return None;
            }
            match kind {
                Kind::Lines => Region::lines(from.min(to), from.max(to)),
                Kind::Inclusive => Region::chars(from.min(to), map.next(from.max(to))),
                Kind::Exclusive => map.exclusive(from.min(to), from.max(to)),
            }
        }
    };
    let empty = region.start == region.end && !region.linewise;
    (!empty || op == Op::Change).then_some(region)
}

fn shift(line: &str, dedent: bool) -> String {
    if !dedent {
        return if line.is_empty() {
            String::new()
        } else {
            format!("{INDENT}{line}")
        };
    }
    if let Some(rest) = line.strip_prefix('\t') {
        return rest.to_owned();
    }
    let spaces = line.bytes().take(INDENT.len()).take_while(|b| *b == b' ');
    line[spaces.count()..].to_owned()
}

fn recased(op: Op, ch: &str) -> String {
    match op {
        Op::Replace(new) => new.to_string(),
        Op::Lower => ch.to_lowercase(),
        Op::Upper => ch.to_uppercase(),
        _ if ch.chars().any(char::is_uppercase) => ch.to_lowercase(),
        _ => ch.to_uppercase(),
    }
}

#[cfg(test)]
mod tests;
