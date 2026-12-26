//! #20251: the text half of the private-rename guard the Python and
//! TypeScript adapters share. An adapter proves from its own syntax tree that
//! `_old` was renamed to `_new` throughout one file; this module names the
//! changed lines whose only difference is an established rename.

use crate::analysis::diff::ChangedLine;
use std::collections::{BTreeMap, BTreeSet};

/// `from` to `to` for every identifier that differs between two lines, when
/// identifiers are the only difference. `None` when any other byte differs,
/// when nothing does, or when one name maps to two.
pub(super) fn identifier_renames(old: &str, new: &str) -> Option<BTreeMap<String, String>> {
    let (old, new) = (pieces(old), pieces(new));
    if old.len() != new.len() {
        return None;
    }
    let mut renames = BTreeMap::<String, String>::new();
    let mut kept = BTreeSet::new();
    for (from, to) in old.into_iter().zip(new) {
        if from == to {
            kept.insert(from);
            continue;
        }
        if !is_identifier(from) || !is_identifier(to) {
            return None;
        }
        if renames
            .entry(from.to_owned())
            .or_insert_with(|| to.to_owned())
            != to
        {
            return None;
        }
    }
    // A name renamed in one place and kept in another is no rename.
    (!renames.is_empty() && !renames.keys().any(|from| kept.contains(from.as_str())))
        .then_some(renames)
}

/// Declarations one file's diff may prove. Each proof reads both sides of the
/// file, so a diff that renames more names than this keeps all its lines.
const MAX_RENAMED_DECLARATIONS: usize = 32;

/// Added lines whose only difference from their paired old line is one or
/// more renames that `establishes(old name, new name, old line, new line)` accepts
/// at some paired line whose text `declares` the new name. A name with two
/// established declarations is ambiguous and proves nothing.
pub(super) fn rename_only_lines(
    added: &[ChangedLine],
    counterparts: &BTreeMap<usize, &ChangedLine>,
    declares: impl Fn(&str, &str) -> bool,
    mut establishes: impl FnMut(&str, &str, usize, usize) -> bool,
) -> BTreeSet<usize> {
    let pairs = added
        .iter()
        .filter_map(|line| {
            let old = counterparts.get(&line.line)?;
            let renames = identifier_renames(&old.text, &line.text)?;
            Some((line, old.line, renames))
        })
        .collect::<Vec<_>>();
    let declarations = pairs
        .iter()
        .filter_map(|(new, old_line, renames)| {
            let mut entries = renames.iter();
            let (Some((from, to)), None) = (entries.next(), entries.next()) else {
                return None;
            };
            declares(&new.text, to).then_some((from, to, old_line, new.line))
        })
        .take(MAX_RENAMED_DECLARATIONS + 1)
        .collect::<Vec<_>>();
    if declarations.len() > MAX_RENAMED_DECLARATIONS {
        return BTreeSet::new();
    }
    let mut established = BTreeMap::<&str, Option<&str>>::new();
    for (from, to, old_line, new_line) in declarations {
        if establishes(from, to, *old_line, new_line) {
            established
                .entry(from)
                .and_modify(|to| *to = None)
                .or_insert(Some(to));
        }
    }
    pairs
        .iter()
        .filter(|(_, _, renames)| {
            renames
                .iter()
                .all(|(from, to)| established.get(from.as_str()) == Some(&Some(to.as_str())))
        })
        .map(|(new, _, _)| new.line)
        .collect()
}

/// The identifier before the first `name` in `line`, and the text after it.
pub(super) fn around_name<'a>(line: &'a str, name: &str) -> Option<(Option<&'a str>, &'a str)> {
    let mut before = None;
    let mut read = 0;
    for piece in pieces(line) {
        read += piece.len();
        if piece == name {
            return Some((before, &line[read..]));
        }
        if is_identifier(piece) {
            before = Some(piece);
        }
    }
    None
}

/// Whether `text` spells `word` as a whole identifier anywhere, comments and
/// strings included.
pub(super) fn spells(text: &str, word: &str) -> bool {
    times_spelled(text, word) > 0
}

/// How often `text` spells `word` as a whole identifier.
pub(super) fn times_spelled(text: &str, word: &str) -> usize {
    text.match_indices(word)
        .filter(|(at, _)| {
            !text[..*at].chars().next_back().is_some_and(is_word_char)
                && !text[at + word.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word_char)
        })
        .count()
}

/// `line` as identifier-shaped words and the text between them.
fn pieces(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_word = None;
    for (at, ch) in line.char_indices() {
        let word = is_word_char(ch);
        if in_word.is_some_and(|before| before != word) {
            out.push(&line[start..at]);
            start = at;
        }
        in_word = Some(word);
    }
    out.push(&line[start..]);
    out
}

fn is_word_char(ch: char) -> bool {
    ch == '_' || ch == '$' || ch.is_alphanumeric()
}

fn is_identifier(word: &str) -> bool {
    word.chars().all(is_word_char) && word.chars().next().is_some_and(|ch| !ch.is_numeric())
}

#[cfg(test)]
pub(super) mod tests;
