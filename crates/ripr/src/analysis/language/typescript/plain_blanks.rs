//! Blanks outside ASCII between tokens, read as the space they stand for
//! (#22792).
//!
//! JavaScript takes a no-break space (U+00A0), an ideographic space (U+3000)
//! and their like wherever it takes a space. The text readers know the ASCII
//! space only, so a file gets one ASCII space for each such character when it
//! is read. What a string, a template, a regular expression, a comment or JSX
//! text holds is a value or a note and stays as it is.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use oxc_ast::ast::{JSXText, StringLiteral};
use oxc_ast_visit::Visit;
use oxc_span::Span;

use super::classifier::ts_mask_literals_and_comments;
use super::parse::parse_on_worker;
use super::related_tests::run_cached_mask;
use super::{Parser, SourceType};
use crate::analysis::diff::{ChangedFile, ChangedLine};

/// Whether `c` is a blank of the language outside ASCII. The line ends U+2028
/// and U+2029 are none: they end a line comment. U+FEFF is a mark that editors
/// put into files, and each reader already takes it in its own way.
fn is_wide_blank(c: char) -> bool {
    matches!(
        c,
        '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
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
    let jsx = jsx_texts(text);
    // The mask blanks a literal and a comment with ASCII spaces.
    text.char_indices()
        .zip(masked.chars())
        .map(|((at, c), code)| {
            if is_wide_blank(c) && code == c && !jsx.iter().any(|text| text.contains(&at)) {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// Where JSX text and strings with a wide blank stand in `text`. The mask keeps
/// each blank of JSX, also in `title="1 000"`.
fn jsx_texts(text: &str) -> Vec<Range<usize>> {
    #[derive(Default)]
    struct Texts(Vec<Range<usize>>);
    impl Texts {
        fn note(&mut self, value: &str, span: Span) {
            if holds_wide_blank(value) {
                self.0.push(span.start as usize..span.end as usize);
            }
        }
    }
    impl<'a> Visit<'a> for Texts {
        fn visit_jsx_text(&mut self, text: &JSXText<'a>) {
            self.note(text.value.as_str(), text.span);
        }

        fn visit_string_literal(&mut self, text: &StringLiteral<'a>) {
            self.note(text.value.as_str(), text.span);
        }
    }
    if !["</", "/>"].iter().any(|tag| text.contains(tag)) {
        return Vec::new();
    }
    let file = Path::new("blanks.tsx");
    let from_end = parse_on_worker(file, text, |_, source, allocator| {
        let mut texts = Texts::default();
        texts.visit_program(
            &Parser::new(allocator, source, SourceType::tsx())
                .parse()
                .program,
        );
        // The worker may spell an import above in another way.
        let from_end = |at: usize| source.len().saturating_sub(at);
        let texts = texts.0.into_iter();
        texts
            .map(|text| from_end(text.start)..from_end(text.end))
            .collect::<Vec<_>>()
    });
    let place = |from_end: usize| text.len().saturating_sub(from_end);
    from_end
        .unwrap_or_default()
        .into_iter()
        .map(|span| place(span.start)..place(span.end))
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
