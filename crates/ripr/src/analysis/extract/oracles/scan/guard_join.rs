//! Joining the rows of one `if` guard, from its header to the brace that
//! closes its body.
//!
//! Each added row is masked and matched once. The joined text used to be
//! masked and matched again from its start for every row, which took minutes
//! on a file cut off inside a long `if` block.

use super::super::super::{mask_closed_fragment, mask_comments_and_strings};

/// Offset of the `{` that opens the guard's body.
///
/// Complete condition groups are skipped. A brace-delimited macro (or negated
/// block) belongs to the condition; its later ungrouped brace opens the guard
/// body. Err means a group needs more source, never that a partial group
/// establishes a body boundary.
pub(super) fn terminal_guard_body_open(statement: &str) -> Result<Option<usize>, ()> {
    let mut guard = GuardJoin::default();
    guard.read(statement);
    match guard.at {
        At::Condition => Ok(None),
        At::Body(open) | At::Closed(open) => Ok(Some(open)),
        At::Group => Err(()),
        At::Mismatch(body) => body.map(Some).ok_or(()),
    }
}

/// Join this guard's groups, including a body opener on a later row, without
/// changing the generic assertion joiner. Complete conditions may continue
/// only through trivia to a body brace. The joined text is read masked, so raw
/// strings and multiline comments cannot manufacture the next token.
pub(super) fn collect_terminal_guard<'a, I>(
    statement: &mut String,
    lines: &mut std::iter::Peekable<I>,
) where
    I: Iterator<Item = (usize, &'a str)>,
{
    join_guard(statement, lines, false);
}

/// [`collect_terminal_guard`] for a caller that only asks whether the body's
/// first statement is `return Err(..)`: it stops at the first token that
/// answers no, so an `if` around a long block is not joined to its end.
pub(super) fn collect_terminal_guard_header<'a, I>(
    statement: &mut String,
    lines: &mut std::iter::Peekable<I>,
) where
    I: Iterator<Item = (usize, &'a str)>,
{
    join_guard(statement, lines, true);
}

fn join_guard<'a, I>(
    statement: &mut String,
    lines: &mut std::iter::Peekable<I>,
    only_returning: bool,
) where
    I: Iterator<Item = (usize, &'a str)>,
{
    let mut guard = GuardJoin::default();
    guard.read(statement);
    loop {
        if matches!(guard.at, At::Closed(_)) || (only_returning && guard.body_cannot_return()) {
            return;
        }
        let needs_body = matches!(guard.at, At::Condition);
        let Some((_, row)) = lines.peek() else {
            return;
        };
        let before = statement.len();
        statement.push('\n');
        statement.push_str(row.trim());
        guard.read(statement);
        if needs_body {
            let tail = guard.masked[before..].trim_start();
            if !tail.is_empty() && !tail.starts_with('{') {
                statement.truncate(before);
                return;
            }
        }
        let _ = lines.next();
    }
}

/// Where the reading of a guard has got to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum At {
    /// Between condition groups: no body brace yet.
    #[default]
    Condition,
    /// Inside a group of the condition.
    Group,
    /// Inside the body whose brace is at this offset.
    Body(usize),
    /// Past the brace that closes the body opened at this offset.
    Closed(usize),
    /// A closing delimiter did not match, in the body opened at the offset or
    /// in a condition group. More source cannot repair it.
    Mismatch(Option<usize>),
}

#[derive(Default)]
struct GuardJoin {
    /// The joined text with comments and literals blanked, byte for byte.
    masked: String,
    /// Start of the first row a string or block comment is still open from.
    open_from: Option<usize>,
    /// How much of `masked` the delimiter reading has passed.
    cursor: usize,
    /// Open delimiters of the current group or body.
    open: Vec<u8>,
    at: At,
    /// Offset of the first code after the body brace.
    body_code: Option<usize>,
    #[cfg(test)]
    masked_bytes: usize,
}

impl GuardJoin {
    /// Take in what `text` adds to the text read so far.
    fn read(&mut self, text: &str) {
        self.mask(text);
        self.match_delimiters();
    }

    fn mask(&mut self, text: &str) {
        let from = self.masked.len();
        if self.open_from.is_some() {
            let added = &text[from..];
            // Only a quote or `*/` can end what is open.
            if !added.contains('"') && !added.contains("*/") {
                self.masked.extend(
                    added
                        .bytes()
                        .map(|byte| if byte == b'\n' { '\n' } else { ' ' }),
                );
                return;
            }
        }
        // A row starts in code when nothing is open, so it masks alone as it
        // does in the whole text; otherwise the rows since the opening do.
        let start = self.open_from.unwrap_or(from);
        let unread = &text[start..];
        #[cfg(test)]
        {
            self.masked_bytes += unread.len();
        }
        self.masked.truncate(start);
        match mask_closed_fragment(unread) {
            Some(masked) => {
                self.masked.push_str(&masked);
                self.open_from = None;
            }
            None => {
                self.masked.push_str(&mask_comments_and_strings(unread));
                self.open_from = Some(start);
            }
        }
    }

    fn match_delimiters(&mut self) {
        let bytes = self.masked.as_bytes();
        while let Some(&byte) = bytes.get(self.cursor) {
            let index = self.cursor;
            match byte {
                b'(' | b'[' | b'{' => {
                    if self.at == At::Condition {
                        let body = byte == b'{' && !self.masked[..index].trim_end().ends_with('!');
                        self.at = if body { At::Body(index) } else { At::Group };
                    }
                    if matches!(self.at, At::Group | At::Body(_)) {
                        self.open.push(byte);
                    }
                }
                b')' | b']' | b'}' => {
                    let opener = match byte {
                        b')' => b'(',
                        b']' => b'[',
                        _ => b'{',
                    };
                    let body = match self.at {
                        At::Group => None,
                        At::Body(open) => Some(open),
                        At::Condition | At::Closed(_) | At::Mismatch(_) => {
                            self.cursor += 1;
                            continue;
                        }
                    };
                    if self.open.pop() != Some(opener) {
                        self.at = At::Mismatch(body);
                    } else if self.open.is_empty() {
                        self.at = body.map_or(At::Condition, At::Closed);
                    }
                }
                _ => {}
            }
            if self.body_code.is_none()
                && matches!(self.at, At::Body(open) if open < index)
                && !byte.is_ascii_whitespace()
            {
                self.body_code = Some(index);
            }
            self.cursor += 1;
        }
    }

    /// Whether the body's first token is on a row already read and is not
    /// `return`.
    fn body_cannot_return(&self) -> bool {
        self.body_code.is_some_and(|code| {
            let first = self.masked[code..].trim_start();
            !first.is_empty() && !first.starts_with("return")
        })
    }
}

#[cfg(test)]
mod tests;
