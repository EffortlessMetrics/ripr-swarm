//! The `match=` patterns the message rules read (#17973, #20809).
//!
//! A pattern is a row of pieces, each one character class with a count:
//! characters, `.`, `\d` `\w` `\s` and their opposites, sets, escaped
//! punctuation, the counts `*` `+` `?` `{m,n}`, and the anchors `^` `$` `\A`
//! `\Z`. A plain group without a count is read as its content. Alternatives,
//! counted groups, look-around, back-references, `\b` and flags are not read.

use super::HOLE;

/// Pieces a pattern may have once its counts are written out.
const MOST_PIECES: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Class {
    Char(char),
    /// Any character but a line break.
    Any,
    Digit,
    Word,
    Space,
    Range(char, char),
    Not(Box<Class>),
    OneOf(Vec<Class>),
}

impl Class {
    /// Whether the class holds `ch`, or `None` where only Python's own
    /// character tables tell: `\d` holds decimal digits of every script but not
    /// `²` or `½`, and `\w` no combining marks.
    fn holds(&self, ch: char) -> Option<bool> {
        Some(match self {
            Self::Char(expected) => *expected == ch,
            Self::Any => ch != '\n',
            Self::Digit if !ch.is_ascii() && ch.is_numeric() => return None,
            Self::Digit => ch.is_ascii_digit(),
            Self::Word if ch >= '\u{300}' && ch.is_alphabetic() => return None,
            Self::Word => ch.is_alphanumeric() || ch == '_',
            Self::Space => ch.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&ch),
            Self::Range(first, last) => (*first..=*last).contains(&ch),
            Self::Not(class) => !class.holds(ch)?,
            Self::OneOf(classes) => {
                let answers = || classes.iter().map(|class| class.holds(ch));
                if answers().any(|answer| answer == Some(true)) {
                    true
                } else if answers().any(|answer| answer.is_none()) {
                    return None;
                } else {
                    false
                }
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    One(Class),
    /// No or one character.
    Optional(Class),
    /// Any number of characters.
    Many(Class),
    /// `^` or `\A`: the start of the message.
    Start,
    /// `$`: the end, or before a line break that ends the message.
    End,
    /// `\Z`: the end.
    LastEnd,
}

/// A pattern whose matches can be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pattern {
    pieces: Vec<Piece>,
}

/// What a search asks about a message with unknown values.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Search {
    /// A match whatever the values are.
    Whatever,
    /// A match for some values that covers a character of the text.
    SomeOnText,
}

impl Pattern {
    pub(super) fn read(text: &str) -> Option<Self> {
        let mut reader = Reader {
            chars: text.chars().collect(),
            at: 0,
            groups: 0,
        };
        let mut pieces = Vec::new();
        while reader.at < reader.chars.len() {
            reader.piece(&mut pieces)?;
            if pieces.len() > MOST_PIECES {
                return None;
            }
        }
        (reader.groups == 0).then_some(Self { pieces })
    }

    /// Whether `re.search` finds the pattern in `message` whatever text its
    /// values give.
    pub(super) fn matches(&self, message: &[char]) -> bool {
        self.search(message, Search::Whatever)
    }

    /// Whether some choice of values lets `re.search` match at a place that
    /// covers a literal character of `message` or holds an anchor there. A
    /// [`HOLE`] stands for any text, including none.
    pub(super) fn may_match_text(&self, message: &[char]) -> bool {
        self.search(message, Search::SomeOnText)
    }

    fn search(&self, message: &[char], search: Search) -> bool {
        let (length, width) = (message.len(), self.pieces.len());
        let loose = search == Search::SomeOnText;
        let at_start = |at: usize| message.iter().take(at).all(|ch| loose && *ch == HOLE);
        let at_end = |at: usize, line_break: bool| {
            let mut rest = message
                .iter()
                .skip(at)
                .filter(|ch| !(loose && **ch == HOLE));
            match rest.next() {
                None => true,
                Some('\n') => line_break && rest.next().is_none(),
                Some(_) => false,
            }
        };
        let mut seen = vec![false; (length + 1) * (width + 1) * 2];
        let mut pending: Vec<(usize, usize, bool)> =
            (0..=length).map(|at| (at, 0, !loose)).collect();
        while let Some((at, read, touched)) = pending.pop() {
            let Some(piece) = self.pieces.get(read) else {
                if touched {
                    return true;
                }
                continue;
            };
            let slot = (at * (width + 1) + read) * 2 + usize::from(touched);
            match seen.get_mut(slot) {
                Some(entry) if !*entry => *entry = true,
                _ => continue,
            }
            let (class, after) = match piece {
                // Whether the text goes on here is part of the text too, so
                // an anchor counts as covering it.
                Piece::Start if at_start(at) => {
                    pending.push((at, read + 1, true));
                    continue;
                }
                Piece::End if at_end(at, true) => {
                    pending.push((at, read + 1, true));
                    continue;
                }
                Piece::LastEnd if at_end(at, false) => {
                    pending.push((at, read + 1, true));
                    continue;
                }
                Piece::Start | Piece::End | Piece::LastEnd => continue,
                Piece::One(class) => (class, read + 1),
                Piece::Optional(class) => {
                    pending.push((at, read + 1, touched));
                    (class, read + 1)
                }
                Piece::Many(class) => {
                    pending.push((at, read + 1, touched));
                    (class, read)
                }
            };
            let Some(&actual) = message.get(at) else {
                continue;
            };
            if actual == HOLE {
                if loose {
                    pending.push((at, read + 1, touched));
                    pending.push((at + 1, read, touched));
                }
            } else if class.holds(actual).unwrap_or(loose) {
                pending.push((at + 1, after, true));
            }
        }
        false
    }
}

/// The least and the most characters a piece takes; `None` is no limit.
type Count = (usize, Option<usize>);

struct Reader {
    chars: Vec<char>,
    at: usize,
    /// Groups that are open.
    groups: usize,
}

impl Reader {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek(0)?;
        self.at += 1;
        Some(ch)
    }

    fn piece(&mut self, pieces: &mut Vec<Piece>) -> Option<()> {
        let class = match self.next()? {
            '^' => return self.uncounted(pieces, Some(Piece::Start)),
            '$' => return self.uncounted(pieces, Some(Piece::End)),
            '(' => {
                if self.peek(0) == Some('?') {
                    if self.peek(1) != Some(':') {
                        return None;
                    }
                    self.at += 2;
                }
                self.groups += 1;
                return self.uncounted(pieces, None);
            }
            ')' => {
                self.groups = self.groups.checked_sub(1)?;
                return self.uncounted(pieces, None);
            }
            '|' | '*' | '+' | '?' => return None,
            '.' => Class::Any,
            '[' => self.set()?,
            '\\' => match self.peek(0)? {
                anchor @ ('A' | 'Z') => {
                    self.at += 1;
                    let piece = if anchor == 'A' {
                        Piece::Start
                    } else {
                        Piece::LastEnd
                    };
                    return self.uncounted(pieces, Some(piece));
                }
                _ => self.escaped()?,
            },
            HOLE => return None,
            ch => Class::Char(ch),
        };
        let (least, most) = match self.count()? {
            Some(count) => count,
            None => (1, Some(1)),
        };
        if least > MOST_PIECES || most.is_some_and(|most| most > MOST_PIECES || most < least) {
            return None;
        }
        pieces.extend((0..least).map(|_| Piece::One(class.clone())));
        match most {
            None => pieces.push(Piece::Many(class)),
            Some(most) => pieces.extend((least..most).map(|_| Piece::Optional(class.clone()))),
        }
        Some(())
    }

    /// An anchor or the edge of a group, which no count may follow.
    fn uncounted(&mut self, pieces: &mut Vec<Piece>, piece: Option<Piece>) -> Option<()> {
        // A count after `(` is an error in Python as well.
        if self.count()?.is_some() {
            return None;
        }
        pieces.extend(piece);
        Some(())
    }

    /// The count that stands here: `None` for one that is not read, and
    /// `Some(None)` where there is no count.
    fn count(&mut self) -> Option<Option<Count>> {
        let count = match self.peek(0) {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => match self.braces()? {
                Some((count, length)) => {
                    self.at += length - 1;
                    count
                }
                None => return Some(None),
            },
            _ => return Some(None),
        };
        self.at += 1;
        match self.peek(0) {
            // A lazy count finds a match at the same places.
            Some('?') => self.at += 1,
            Some('*' | '+') => return None,
            _ => {}
        }
        if matches!(self.peek(0), Some('*' | '+' | '?'))
            || (self.peek(0) == Some('{') && self.braces()?.is_some())
        {
            return None;
        }
        Some(Some(count))
    }

    /// `{m}`, `{m,}`, `{,n}` or `{m,n}` with its length. `Some(None)` where
    /// the brace is a plain character.
    fn braces(&self) -> Option<Option<(Count, usize)>> {
        let body: String = self
            .chars
            .iter()
            .skip(self.at + 1)
            .take_while(|ch| **ch != '}')
            .collect();
        let length = body.chars().count() + 2;
        let digits = |text: &str| text.chars().all(|ch| ch.is_ascii_digit());
        let (least, most) = match body.split_once(',') {
            Some((least, most)) => (least, Some(most)),
            None => (body.as_str(), None),
        };
        let closed = self.peek(length - 1) == Some('}');
        if !closed || body.is_empty() || !digits(least) || !most.is_none_or(digits) {
            return Some(None);
        }
        let number = |text: &str| text.parse::<usize>().ok();
        let low = if least.is_empty() { 0 } else { number(least)? };
        let high = match most {
            None => Some(low),
            Some("") => None,
            Some(most) => Some(number(most)?),
        };
        Some(Some(((low, high), length)))
    }

    /// The class after a backslash.
    fn escaped(&mut self) -> Option<Class> {
        Some(match self.next()? {
            'd' => Class::Digit,
            'w' => Class::Word,
            's' => Class::Space,
            'D' => Class::Not(Box::new(Class::Digit)),
            'W' => Class::Not(Box::new(Class::Word)),
            'S' => Class::Not(Box::new(Class::Space)),
            'n' => Class::Char('\n'),
            't' => Class::Char('\t'),
            'r' => Class::Char('\r'),
            ch if ch.is_ascii_alphanumeric() || ch == HOLE => return None,
            ch => Class::Char(ch),
        })
    }

    /// The set after `[`.
    fn set(&mut self) -> Option<Class> {
        let negated = self.peek(0) == Some('^');
        if negated {
            self.at += 1;
        }
        let mut classes = Vec::new();
        loop {
            let class = match self.next()? {
                ']' if !classes.is_empty() => break,
                '\\' => self.escaped()?,
                HOLE => return None,
                ch => Class::Char(ch),
            };
            if self.peek(0) != Some('-') || self.peek(1)? == ']' {
                classes.push(class);
                continue;
            }
            self.at += 1;
            let last = match self.next()? {
                '\\' => self.escaped()?,
                ch => Class::Char(ch),
            };
            match (class, last) {
                (Class::Char(first), Class::Char(last)) if first <= last => {
                    classes.push(Class::Range(first, last));
                }
                _ => return None,
            }
        }
        let set = Class::OneOf(classes);
        Some(if negated {
            Class::Not(Box::new(set))
        } else {
            set
        })
    }
}

#[cfg(test)]
mod tests;
