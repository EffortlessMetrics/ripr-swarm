//! An edit inside a line that touches comments alone (#22886): the counterpart
//! of the trailing `//` guard for `/* note */ return n * 2;`.
//!
//! Comment positions come from the parser, so a `/*` inside a string, a
//! regular expression, a template or JSX text is code. All other text,
//! whitespace included, must be equal character for character; only the
//! blanks that touch a comment may differ.

use super::{parse_on_worker, source_type_for};
use crate::analysis::diff::ChangedFile;
use std::collections::BTreeSet;
use std::path::Path;

/// The added lines of `changed` that differ from the line they replace only in
/// comments, and hold a block comment on either side. Empty when none does or
/// when either version does not parse.
pub(crate) fn comment_only_lines(
    changed: &ChangedFile,
    source: &str,
    old_source: Option<&str>,
) -> BTreeSet<usize> {
    let holds_block = |text: &str| text.contains("/*") || text.contains("*/");
    let counterparts = changed.aligned_counterparts();
    let candidates: Vec<(usize, usize)> = changed
        .added_lines
        .iter()
        .filter_map(|added| Some((added, *counterparts.get(&added.line)?)))
        .filter(|(added, removed)| {
            added.text != removed.text && (holds_block(&added.text) || holds_block(&removed.text))
        })
        .map(|(added, removed)| (added.line, removed.line))
        .collect();
    let (false, Some(old_source)) = (candidates.is_empty(), old_source) else {
        return BTreeSet::new();
    };
    let (Some(new_comments), Some(old_comments)) = (
        comment_spans(&changed.path, source),
        comment_spans(&changed.path, old_source),
    ) else {
        return BTreeSet::new();
    };
    candidates
        .into_iter()
        .filter(|(new_line, old_line)| {
            let new = pieces(source, *new_line, &new_comments);
            let old = pieces(old_source, *old_line, &old_comments);
            new.zip(old).is_some_and(|(new, old)| same_code(&new, &old))
        })
        .map(|(new_line, _)| new_line)
        .collect()
}

/// Byte spans of the comments the parser reports, in source order.
fn comment_spans(file: &Path, source: &str) -> Option<Vec<(usize, usize)>> {
    parse_on_worker(file, source, |file, source, allocator| {
        let ret = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        (ret.errors.is_empty() && !ret.panicked).then(|| {
            ret.program
                .comments
                .iter()
                .map(|comment| (comment.span.start as usize, comment.span.end as usize))
                .collect()
        })
    })
    .ok()
    .flatten()
}

/// One character of a line, or a comment on it (`None`).
type Piece = Option<char>;

/// 1-based `line` of `source` as characters, each comment or part of one as a
/// single `None`.
fn pieces(source: &str, line: usize, comments: &[(usize, usize)]) -> Option<Vec<Piece>> {
    let text = source.split_inclusive('\n').nth(line.checked_sub(1)?)?;
    let start: usize = source
        .split_inclusive('\n')
        .take(line - 1)
        .map(str::len)
        .sum();
    let mut pieces = Vec::new();
    for (offset, ch) in text.trim_end_matches(['\n', '\r']).char_indices() {
        let at = start + offset;
        let after = comments.partition_point(|(from, _)| *from <= at);
        let inside = after
            .checked_sub(1)
            .and_then(|index| comments.get(index))
            .is_some_and(|(_, to)| at < *to);
        if !inside {
            pieces.push(Some(ch));
        } else if pieces.last() != Some(&None) {
            pieces.push(None);
        }
    }
    Some(pieces)
}

/// Whether two lines hold the same code: equal characters, where a run of
/// blanks and comments with at least one comment matches any other such run,
/// plain blanks, or nothing when the characters around it stay apart anyway.
fn same_code(new: &[Piece], old: &[Piece]) -> bool {
    let blank = |piece: &Piece| piece.is_none_or(char::is_whitespace);
    let gap = |line: &[Piece], at: usize| -> (usize, bool) {
        let run = line.get(at..).unwrap_or_default();
        let length = run.iter().take_while(|piece| blank(piece)).count();
        (length, run.iter().take(length).any(Option::is_none))
    };
    let (mut i, mut j, mut before) = (0usize, 0usize, None::<char>);
    let mut any_code = false;
    loop {
        let ((new_gap, new_note), (old_gap, old_note)) = (gap(new, i), gap(old, j));
        if new_note || old_note {
            let next = new.get(i + new_gap).copied().flatten();
            let one_is_empty = new_gap == 0 || old_gap == 0;
            if one_is_empty && before.zip(next).is_some_and(|(a, b)| may_join(a, b)) {
                return false;
            }
        } else if new.get(i..i + new_gap) != old.get(j..j + old_gap) {
            return false;
        }
        i += new_gap;
        j += old_gap;
        match (new.get(i).copied().flatten(), old.get(j).copied().flatten()) {
            (None, None) => return any_code,
            (Some(a), Some(b)) if a == b => {
                (before, any_code) = (Some(a), true);
                i += 1;
                j += 1;
            }
            _ => return false,
        }
    }
}

/// Whether two neighbouring characters can read as one token when nothing
/// stands between them (`return` and `n`, `+` and `+`).
fn may_join(before: char, after: char) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$' | '#' | '.');
    let sign = |ch: char| ch.is_ascii_punctuation() && !"()[]{},;:'\"`_$#".contains(ch);
    (word(before) && word(after)) || (sign(before) && sign(after))
}

#[cfg(test)]
mod tests;
