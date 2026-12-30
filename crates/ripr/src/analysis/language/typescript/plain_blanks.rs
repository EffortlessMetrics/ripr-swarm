//! Blanks outside ASCII between tokens, read as the space they stand for
//! (#22792).
//!
//! JavaScript takes a no-break space (U+00A0), an ideographic space (U+3000)
//! and their like wherever it takes a space. The text readers know the ASCII
//! space only, so a file gets one ASCII space for each such character when it
//! is read. What a string, a template, a regular expression, a comment or JSX
//! text holds is a value or a note and stays as it is.

use std::collections::HashMap;
use std::path::PathBuf;

use super::classifier::ts_mask_literals_and_comments;
use super::related_tests::run_cached_mask;
use crate::analysis::diff::{ChangedFile, ChangedLine};

/// Whether `c` is a blank of the language outside ASCII. The line ends U+2028
/// and U+2029 are none: they end a line comment.
fn is_wide_blank(c: char) -> bool {
    matches!(
        c,
        '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

fn holds_wide_blank(text: &str) -> bool {
    !text.is_ascii() && text.contains(is_wide_blank)
}

/// `text` with an ASCII space for each wide blank between its tokens. Lines
/// and the columns within them, counted in characters, stay the same.
pub(crate) fn with_plain_blanks(text: String) -> String {
    if !holds_wide_blank(&text) {
        return text;
    }
    // Not the same key as the mask of `text`, which the call below caches.
    run_cached_mask(&format!("{text}\0plain blanks"), |_| plain(&text))
}

fn plain(text: &str) -> String {
    let masked = ts_mask_literals_and_comments(text);
    if masked.chars().count() != text.chars().count() {
        return text.to_string();
    }
    // The mask blanks what is no code with an ASCII space.
    text.chars()
        .zip(masked.chars())
        .map(|(c, code)| {
            if is_wide_blank(c) && code == c {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// The changed files with their lines spelled as [`with_plain_blanks`] spells
/// them in `sources`, or `None` when no changed line holds a wide blank.
pub(super) fn changed_files_with_plain_blanks(
    changed_files: &[ChangedFile],
    sources: &HashMap<PathBuf, String>,
) -> Option<Vec<ChangedFile>> {
    let mut lines = changed_files
        .iter()
        .flat_map(|file| file.added_lines.iter().chain(&file.removed_lines));
    if !lines.any(|line| holds_wide_blank(&line.text)) {
        return None;
    }
    let plain_file = |file: &ChangedFile| {
        let Some(source) = sources.get(&file.path) else {
            return file.clone();
        };
        let mut file = file.clone();
        for line in &mut file.added_lines {
            line_of_its_file(line, source);
        }
        // The old file is not at hand. A line of it that stands alone does not
        // tell JSX text from code, so it keeps its blanks where the file has
        // some that are no code.
        if !holds_wide_blank(source) {
            for line in &mut file.removed_lines {
                line.text = with_plain_blanks(std::mem::take(&mut line.text));
            }
        }
        file
    };
    Some(changed_files.iter().map(plain_file).collect())
}

/// Gives an added line the spelling its file was read with.
fn line_of_its_file(line: &mut ChangedLine, source: &str) {
    if !holds_wide_blank(&line.text) {
        return;
    }
    let read = line
        .line
        .checked_sub(1)
        .and_then(|at| source.lines().nth(at));
    if let Some(read) = read
        && read.chars().count() == line.text.chars().count()
        && read
            .chars()
            .zip(line.text.chars())
            .all(|(read, given)| read == given || (read == ' ' && is_wide_blank(given)))
    {
        line.text = read.to_string();
    }
}

#[cfg(test)]
#[path = "plain_blanks_tests.rs"]
mod tests;
