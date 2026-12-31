//! #23414: the names a macro is given to declare.
//!
//! A `macro_rules!` macro with `struct $name` or `fn $name` in it can declare
//! any name, but only one that somebody hands it. That name stands as a word
//! inside a macro call, so a name that stands in none is not one of them.

use super::{DECLARING_WORDS, STANDARD_MACROS};
use crate::analysis::facts::RustIndex;
use crate::analysis::language::mask_rust_comments_and_strings;
use std::collections::BTreeSet;

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

/// Whether `source` declares an item under a macro's parameter: a word such as
/// `fn` or `struct`, then `$`.
pub(super) fn declares_a_given_name(source: &str) -> bool {
    source.match_indices('$').any(|(at, _)| {
        let before = source[..at].trim_end();
        before.len() < at
            && DECLARING_WORDS.iter().any(|word| {
                before
                    .strip_suffix(word)
                    .is_some_and(|rest| !rest.bytes().next_back().is_some_and(is_word_byte))
            })
    })
}

/// Adds the words that stand in a macro call of `masked`, the text without its
/// comments and literals. A standard macro declares nothing, but a call inside
/// its arguments may. A word after `.` is a field or a method in use, never the
/// name of a new item.
pub(super) fn collect_macro_call_words(masked: &str, words: &mut BTreeSet<String>) {
    let bytes = masked.as_bytes();
    let mut at = 0;
    while let Some(found) = masked.get(at..).and_then(|rest| rest.find('!')) {
        let bang = at + found;
        at = bang + 1;
        let Some(open) = argument_start(masked, bang) else {
            continue;
        };
        let end = matching_end(bytes, open);
        let mut word_start = None;
        for offset in open..=end {
            let in_word = offset < end && is_word_byte(bytes[offset]);
            match (word_start, in_word) {
                (None, true) => word_start = Some(offset),
                (Some(start), false) => {
                    word_start = None;
                    let before = masked[..start].trim_end();
                    if !before.ends_with('.') || before.ends_with("..") {
                        words.insert(masked[start..offset].to_string());
                    }
                }
                _ => {}
            }
        }
        at = end;
    }
}

/// Where the arguments of the macro call with its `!` at `bang` open. `None`
/// for `!=`, a negation and a standard macro.
fn argument_start(masked: &str, bang: usize) -> Option<usize> {
    let before = masked[..bang].trim_end();
    let name_start = before
        .bytes()
        .rposition(|byte| !is_word_byte(byte))
        .map_or(0, |last| last + 1);
    let name = &before[name_start..];
    // `if !(done)` negates.
    let negates = matches!(name, "if" | "while" | "match" | "return" | "in" | "break");
    if name.is_empty() || negates || STANDARD_MACROS.contains(&name) {
        return None;
    }
    // `macro_rules! name {` has a word between.
    let after = masked[bang + 1..].trim_start();
    let after = after
        .trim_start_matches(|ch: char| ch.is_alphanumeric() || ch == '_' || ch == '#')
        .trim_start();
    after
        .starts_with(['(', '[', '{'])
        .then(|| masked.len() - after.len())
}

/// The end of the bracket that opens at `open`, or of the text.
fn matching_end(bytes: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (offset, byte) in bytes.iter().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return offset;
                }
            }
            _ => {}
        }
    }
    bytes.len()
}

/// Whether an indexed file hands `name` to a macro.
pub(in crate::analysis) fn is_given_to_a_macro(name: &str, index: &RustIndex) -> bool {
    index.files().values().any(|facts| {
        facts.source.contains(name) && facts.source.contains('!') && {
            let mut words = BTreeSet::new();
            collect_macro_call_words(&mask_rust_comments_and_strings(&facts.source), &mut words);
            words.contains(name)
        }
    })
}

/// [`collect_macro_call_words`] over every indexed file.
pub(super) fn indexed_macro_call_words(index: &RustIndex) -> BTreeSet<String> {
    let mut words = BTreeSet::new();
    for facts in index.files().values() {
        if facts.source.contains('!') {
            collect_macro_call_words(&mask_rust_comments_and_strings(&facts.source), &mut words);
        }
    }
    words
}

#[cfg(test)]
mod tests;
