//! #21007: an edit that changes only the text of an `.expect("..")` panic.
//!
//! The text is visible in the panic alone. An assertion on the returned value
//! passes with any text, so it does not discriminate the edit, however exact
//! it is. Only a test that reads the panic's text does: a
//! `#[should_panic(expected = "..")]` attribute or a check of a caught payload.
//!
//! The reading only withholds credit. It is off when the workspace defines a
//! method of the same name, because such an `expect` may use its argument.

use super::super::rust_index::{FunctionSummary, RustIndex, TestSummary};
use super::gap_admission::unescape;
use crate::analysis::diff::ChangedFile;
use crate::analysis::extract::{
    mask_comments_and_strings, mask_with_char_literals, mask_with_string_delimiter_quotes,
    string_literal_spans,
};
use crate::analysis::syntax::unraw_identifier;
use crate::domain::Probe;
use ra_ap_syntax::{AstNode, SyntaxKind, TextSize};

/// Token carried in the discriminate summary when [`PanicTextChange`] holds.
pub(in crate::analysis) const PANIC_TEXT_UNREAD: &str = "panic_text_unread";

/// What the reader can do about a changed panic text no test reads.
pub(in crate::analysis) const PANIC_TEXT_NEXT_STEP: &str = "Only the text of a panic changed, and no related test reads it. If the text matters, add a `#[should_panic(expected = \"..\")]` test with an input that panics; otherwise no test is needed.";

/// What `unwrap` and `unwrap_err` print in place of a caller's text.
const STANDARD_TEXTS: [&str; 3] = [
    "called `Option::unwrap()` on a `None` value",
    "called `Result::unwrap()` on an `Err` value",
    "called `Result::unwrap_err()` on an `Ok` value",
];

/// The panic texts one changed line replaces, old beside new. `None` stands
/// for the standard library's own text (`unwrap`).
#[derive(Debug, PartialEq, Eq)]
pub(in crate::analysis) struct PanicTextChange {
    pairs: Vec<(Option<String>, Option<String>)>,
}

impl PanicTextChange {
    pub(in crate::analysis) fn summary() -> String {
        format!(
            "Discriminator unconfirmed: the edit changes only the text of a panic ({PANIC_TEXT_UNREAD}), and no related test reads that text; an assertion on the returned value passes with any text"
        )
    }

    /// Whether `test` may tell the old text from the new one.
    pub(in crate::analysis) fn is_read_by(&self, test: &TestSummary) -> bool {
        // A caught panic may be compared with a value read from elsewhere.
        mask_comments_and_strings(&test.body).contains("catch_unwind")
            || test.attrs.iter().any(|attr| self.is_expected_by(attr))
            || literal_texts(&test.body)
                .iter()
                .any(|literal| self.separated_by(literal_separates, literal))
    }

    /// Whether `attr` may hold for one text alone. A `should_panic` holds when
    /// the panic contains its text, and any other attribute may hand its
    /// literals to the test. An escape that is not decoded may spell anything.
    fn is_expected_by(&self, attr: &str) -> bool {
        let separates = if attr.contains("should_panic") {
            expected_separates
        } else {
            literal_separates
        };
        literal_texts(attr)
            .iter()
            .any(|literal| literal.contains('\\') || self.separated_by(separates, literal))
    }

    fn separated_by(&self, separates: fn(&str, &str, &str) -> bool, literal: &str) -> bool {
        self.pairs.iter().any(|(old, new)| {
            let printed = |text: &Option<String>| match text {
                Some(text) => vec![text.clone()],
                None => STANDARD_TEXTS.map(str::to_string).to_vec(),
            };
            let news = printed(new);
            printed(old)
                .iter()
                .any(|old| news.iter().any(|new| separates(literal, old, new)))
        })
    }
}

/// The panic-text change of `probe`'s line, or `None` when the line changes
/// anything else or its old text is not shown.
pub(in crate::analysis) fn panic_text_change(
    probe: &Probe,
    owner: &FunctionSummary,
    changed: &ChangedFile,
    index: &RustIndex,
) -> Option<PanicTextChange> {
    let line = probe.location.line;
    let new = changed
        .added_lines
        .iter()
        .find(|added| added.new_side_line == line)?;
    let old = changed.replaced_line_counterpart(line)?;
    let pairs = changed_texts(&old.text, &new.text)?;
    let source = &index.files().get(&owner.file)?.source;
    if names_a_workspace_method(&pairs, index) || line_starts_inside_a_token(source, line) {
        return None;
    }
    Some(PanicTextChange { pairs })
}

/// The differing panic texts of two lines that are otherwise the same code.
fn changed_texts(old: &str, new: &str) -> Option<Vec<(Option<String>, Option<String>)>> {
    let (old_code, old_texts) = code_and_panic_texts(old)?;
    let (new_code, new_texts) = code_and_panic_texts(new)?;
    if old_code != new_code {
        return None;
    }
    let pairs: Vec<_> = old_texts
        .into_iter()
        .zip(new_texts)
        .filter(|(old, new)| old != new)
        .collect();
    (!pairs.is_empty()).then_some(pairs)
}

/// `line` with each `.expect("..")` spelled `.unwrap()` (and `.expect_err`
/// as `.unwrap_err`), without comments or spacing, and the text of each such
/// call in order. A text that is not one plain literal stays in the code, and
/// so does a character or byte literal, as written. `None` when a string
/// literal starts on the line and does not end there.
fn code_and_panic_texts(line: &str) -> Option<(String, Vec<Option<String>>)> {
    let (masked, characters) = mask_with_char_literals(line);
    let strings = string_literal_spans(line);
    if mask_with_string_delimiter_quotes(line).1 != 2 * strings.len() {
        return None;
    }
    let mut literals: Vec<_> = strings
        .into_iter()
        .map(|(open, close, raw)| (open, close, Some(raw)))
        .chain(
            characters
                .into_iter()
                .map(|(open, close)| (open, close, None)),
        )
        .collect();
    literals.sort_unstable();
    let mut reader = PanicTextReader::default();
    let mut at = 0;
    for (open, close, raw) in literals {
        reader.code(masked.get(at..open)?);
        at = close + 1;
        let Some(raw) = raw else {
            reader.code.push_str(line.get(open..at)?);
            continue;
        };
        let contents = line.get(open + 1..close)?;
        if raw || !reader.open_panic_text(contents, masked.get(at..)?) {
            reader.code.push('"');
            reader.code.push_str(contents);
            reader.code.push('"');
        }
    }
    reader.code(masked.get(at..)?);
    Some((reader.code, reader.texts))
}

#[derive(Default)]
struct PanicTextReader {
    code: String,
    texts: Vec<Option<String>>,
    pending: Option<String>,
}

impl PanicTextReader {
    fn code(&mut self, code: &str) {
        for ch in code.chars().filter(|ch| !ch.is_whitespace()) {
            // The trailing comma of a wrapped `.expect("..",)`.
            if ch == ',' && self.pending.is_some() {
                continue;
            }
            self.code.push(ch);
            if self.code.ends_with(".unwrap()") || self.code.ends_with(".unwrap_err()") {
                self.texts.push(self.pending.take());
            }
        }
    }

    /// Takes `contents` as the whole argument of the `expect` call just
    /// opened; `false` when it is any other literal.
    fn open_panic_text(&mut self, contents: &str, after: &str) -> bool {
        let after = after.trim_start();
        let after = after.strip_prefix(',').map_or(after, str::trim_start);
        if !after.starts_with(')') {
            return false;
        }
        for (written, plain) in [(".expect(", ".unwrap("), (".expect_err(", ".unwrap_err(")] {
            if let Some(receiver) = self.code.strip_suffix(written)
                && let Some(text) = unescape(contents)
            {
                self.code = format!("{receiver}{plain}");
                self.pending = Some(text);
                return true;
            }
        }
        false
    }
}

fn names_a_workspace_method(pairs: &[(Option<String>, Option<String>)], index: &RustIndex) -> bool {
    let unwraps = pairs
        .iter()
        .any(|(old, new)| old.is_none() || new.is_none());
    index.functions().iter().any(|function| {
        let name = unraw_identifier(&function.name);
        matches!(name, "expect" | "expect_err")
            || unwraps && matches!(name, "unwrap" | "unwrap_err")
    })
}

/// Whether `line` (1-based) begins inside a token, such as a string literal
/// that spans lines, so that its text is not code. Also `true` when `source`
/// does not parse.
fn line_starts_inside_a_token(source: &str, line: usize) -> bool {
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    let start: usize = source
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum();
    let Ok(start) = TextSize::try_from(start) else {
        return true;
    };
    parse.tree().syntax().token_at_offset(start).any(|token| {
        token.kind() != SyntaxKind::WHITESPACE
            && token.text_range().start() < start
            && token.text_range().end() > start
    })
}

fn literal_texts(code: &str) -> Vec<String> {
    string_literal_spans(code)
        .into_iter()
        .filter_map(|(open, close, raw)| {
            let contents = code.get(open + 1..close)?;
            Some(if raw {
                contents.to_string()
            } else {
                unescape(contents).unwrap_or_else(|| contents.to_string())
            })
        })
        .filter(|text| !text.is_empty())
        .collect()
}

/// Whether finding `literal` in a panic, or the panic's text in `literal`,
/// goes differently for the old and the new text.
fn literal_separates(literal: &str, old: &str, new: &str) -> bool {
    literal.contains(old) != literal.contains(new) || expected_separates(literal, old, new)
}

/// Whether a panic that begins with `old` contains `expected` and one that
/// begins with `new` may not, or the other way round.
fn expected_separates(expected: &str, old: &str, new: &str) -> bool {
    match (old.contains(expected), new.contains(expected)) {
        (true, true) => false,
        (false, false) => runs_past(expected, old) != runs_past(expected, new),
        _ => true,
    }
}

/// The places where `expected` can run past the end of `text`: `Result`'s
/// methods print `: ` and the error after it.
fn runs_past(expected: &str, text: &str) -> Vec<usize> {
    expected
        .char_indices()
        .map(|(at, _)| at)
        .filter(|at| {
            let (inside, past) = expected.split_at(*at);
            *at > 0 && text.ends_with(inside) && (past.starts_with(": ") || past == ":")
        })
        .collect()
}

#[cfg(test)]
mod tests;
