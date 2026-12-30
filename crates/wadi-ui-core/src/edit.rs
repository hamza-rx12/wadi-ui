//! A text that somebody changes, with the cursor, the selection and what can be undone. It does
//! not know how the text looks.
//!
//! All places are bytes. They are always between two of what a reader sees as characters, which can
//! consist of several code points: a letter with its accents, a flag, or a family of emoji.

use std::ops::Range;

use icu_segmenter::{GraphemeClusterSegmenter, GraphemeClusterSegmenterBorrowed};
use parley::Affinity;

/// The number of bytes that a field can have because somebody typed or pasted them. Every letter
/// shapes and paints the whole line again. With so many that takes about as long as two frames on a
/// slow processor. An application can set a longer text.
pub const MAX_ENTERED: usize = 16 * 1024;

/// How many steps can be undone.
const MAX_STEPS: usize = 100;

const CHARACTERS: GraphemeClusterSegmenterBorrowed<'static> = GraphemeClusterSegmenter::new();

/// The places between characters, with both ends.
fn stops(text: &str) -> impl Iterator<Item = usize> {
    CHARACTERS.segment_str(text)
}

/// Every character by itself.
pub(crate) fn pieces(text: &str) -> impl Iterator<Item = &str> {
    let ends = stops(text).skip(1);
    ends.scan(0, |start, end| {
        Some(&text[std::mem::replace(start, end)..end])
    })
}

/// The number of characters.
pub(crate) fn count(text: &str) -> usize {
    stops(text).skip(1).count()
}

/// The end of the first characters.
pub(crate) fn end_of(text: &str, characters: usize) -> usize {
    stops(text).nth(characters).unwrap_or(text.len())
}

/// The nearest place between two characters that is not before this one.
pub(crate) fn settle(text: &str, at: usize) -> usize {
    stops(text).find(|stop| *stop >= at).unwrap_or(text.len())
}

fn after(text: &str, at: usize) -> usize {
    stops(text).find(|stop| *stop > at).unwrap_or(text.len())
}

fn before(text: &str, at: usize) -> usize {
    stops(text)
        .take_while(|stop| *stop < at)
        .last()
        .unwrap_or(0)
}

/// Whether a line ends at this letter.
fn ends_line(letter: char) -> bool {
    matches!(
        letter,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// What a field takes of a text that comes from outside: without control characters, and only letters
/// that it accepts. Lines stay lines if the field can have many of them.
pub(crate) fn usable(text: &str, many_lines: bool, accepts: Option<fn(char) -> bool>) -> String {
    let text = match many_lines {
        true => text,
        // Whoever copies a whole line often gets its end too.
        false => text.trim_end_matches(ends_line),
    };
    let mut line = String::new();
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        if letter == '\r' && letters.peek() == Some(&'\n') {
            continue;
        }
        let letter = match letter {
            letter if ends_line(letter) && many_lines => '\n',
            letter if ends_line(letter) => ' ',
            '\t' if !many_lines => ' ',
            letter => letter,
        };
        // The last one is the mark at the start of some files.
        let is_usable = !letter.is_control() || matches!(letter, '\n' | '\t');
        let is_usable = is_usable && letter != '\u{feff}';
        if is_usable && accepts.is_none_or(|accepts| accepts(letter)) {
            line.push(letter);
        }
    }
    line
}

/// The text as it is shaped: on one line, unless there can be many, and with everything at the same byte
/// as before.
pub(crate) fn aligned(text: &str, many_lines: bool) -> String {
    let shown = |letter: char| match letter.len_utf8() {
        _ if letter == '\n' && many_lines => letter,
        _ if !letter.is_control() && !ends_line(letter) => letter,
        1 => ' ',
        // A space as well.
        2 => '\u{a0}',
        // The sign for the end of a line.
        _ => '\u{2424}',
    };
    text.chars().map(shown).collect()
}

/// One change, which can be undone.
struct Step {
    at: usize,
    removed: String,
    inserted: String,
    /// The selection before.
    anchor: usize,
    cursor: usize,
}

#[derive(Default)]
struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Whether the next letter can become a part of the last step.
    is_open: bool,
}

impl History {
    fn add(&mut self, step: Step) {
        self.redo.clear();
        let last = self.undo.last_mut().filter(|_| self.is_open);
        self.is_open = true;
        if last.is_some_and(|last| last.join(&step)) {
            return;
        }
        if self.undo.len() == MAX_STEPS {
            self.undo.remove(0);
        }
        self.undo.push(step);
    }
}

impl Step {
    /// Takes in the next step if both are one for the person who types: letters of the same word, or
    /// characters that are deleted one after the other.
    fn join(&mut self, next: &Self) -> bool {
        let is_one = |text: &str| after(text, 0) == text.len();
        if next.removed.is_empty() {
            let ends_word = self.inserted.ends_with(char::is_whitespace)
                && !next.inserted.starts_with(char::is_whitespace);
            let follows = next.at == self.at + self.inserted.len();
            let joins =
                follows && !self.inserted.is_empty() && !ends_word && is_one(&next.inserted);
            if joins {
                self.inserted.push_str(&next.inserted);
            }
            return joins;
        }
        if !self.inserted.is_empty() || !next.inserted.is_empty() || !is_one(&next.removed) {
            return false;
        }
        if next.at + next.removed.len() == self.at {
            self.removed.insert_str(0, &next.removed);
            self.at = next.at;
            return true;
        }
        let joins = next.at == self.at;
        if joins {
            self.removed.push_str(&next.removed);
        }
        joins
    }
}

/// The text of a field.
#[derive(Default)]
pub(crate) struct Editor {
    text: String,
    /// The end of the selection that stays, and the one that moves. Without a selection they are
    /// equal.
    anchor: usize,
    cursor: usize,
    /// Between letters of two directions, the cursor can be beside either of them.
    affinity: Affinity,
    history: History,
}

impl Editor {
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn anchor(&self) -> usize {
        self.anchor
    }

    pub(crate) fn cursor(&self) -> usize {
        self.cursor
    }

    pub(crate) fn affinity(&self) -> Affinity {
        self.affinity
    }

    pub(crate) fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    pub(crate) fn select(&mut self, anchor: usize, cursor: usize, affinity: Affinity) {
        self.anchor = settle(&self.text, anchor);
        self.cursor = settle(&self.text, cursor);
        self.affinity = affinity;
        self.history.is_open = false;
    }

    /// The character after the cursor, or the one before it.
    pub(crate) fn next(&self, back: bool) -> Range<usize> {
        match back {
            true => before(&self.text, self.cursor)..self.cursor,
            false => self.cursor..after(&self.text, self.cursor),
        }
    }

    /// The application replaced the text. The cursor stays beside the letters that it was before, if
    /// these did not change.
    pub(crate) fn set(&mut self, text: String) {
        let cursor = self.cursor_in(&text);
        self.text = text;
        self.forget_steps();
        self.select(cursor, cursor, Affinity::Upstream);
    }

    /// Where the cursor goes if the application sets this text.
    pub(crate) fn cursor_in(&self, text: &str) -> usize {
        let rest = &self.text[self.cursor..];
        let cursor = match text.ends_with(rest) {
            true => text.len() - rest.len(),
            false => self.cursor,
        };
        settle(text, cursor)
    }

    pub(crate) fn forget_steps(&mut self) {
        self.history = History::default();
    }

    /// Puts something else in the place of a part. The cursor goes behind it.
    pub(crate) fn replace(&mut self, part: Range<usize>, new: &str, can_undo: bool) {
        let step = Step {
            at: part.start,
            removed: self.text[part.clone()].to_owned(),
            inserted: new.to_owned(),
            anchor: self.anchor,
            cursor: self.cursor,
        };
        let end = part.start + new.len();
        self.text.replace_range(part, new);
        // Only what somebody selects ends a step.
        let is_open = self.history.is_open;
        self.select(end, end, Affinity::Upstream);
        self.history.is_open = is_open;
        // Taking back something that changed nothing would look broken.
        if can_undo && step.removed != step.inserted {
            self.history.add(step);
        }
    }

    /// Takes back the last step, or does it again. Returns whether there was one.
    pub(crate) fn undo(&mut self, again: bool) -> bool {
        let History { undo, redo, .. } = &mut self.history;
        let (from, to) = match again {
            true => (redo, undo),
            false => (undo, redo),
        };
        let Some(step) = from.pop() else {
            return false;
        };
        let (old, new) = match again {
            true => (&step.removed, &step.inserted),
            false => (&step.inserted, &step.removed),
        };
        self.text.replace_range(step.at..step.at + old.len(), new);
        let end = step.at + new.len();
        let (anchor, cursor) = match again {
            true => (end, end),
            false => (step.anchor, step.cursor),
        };
        to.push(step);
        self.select(anchor, cursor, Affinity::Upstream);
        true
    }

    /// The start of a text that has room in the place of a part. An accent that joins the letter
    /// before it needs none.
    pub(crate) fn fitting<'a>(&self, part: Range<usize>, new: &'a str, max: usize) -> &'a str {
        let rest = self.text.len() - part.len();
        let room = MAX_ENTERED.saturating_sub(rest);
        let mut new = &new[..stops(new)
            .take_while(|stop| *stop <= room)
            .last()
            .unwrap_or(0)];
        while max < usize::MAX && !new.is_empty() {
            let whole = [&self.text[..part.start], new, &self.text[part.end..]].concat();
            let over = count(&whole).saturating_sub(max);
            if over == 0 {
                break;
            }
            new = &new[..end_of(new, count(new).saturating_sub(over))];
        }
        new
    }
}
