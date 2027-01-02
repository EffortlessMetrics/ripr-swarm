//! Trailing-comment / trailing-whitespace no-op detection for the TypeScript
//! preview adapter (#10706).
//!
//! A changed line whose old and new text differ only in a trailing `//`
//! comment or in leading/trailing whitespace runs identically, so it has no
//! behavior for a test to discriminate: no probe, and no gap id or
//! discriminator that could embed the comment text. This is the TypeScript
//! counterpart of the Python adapter's `is_comment_or_whitespace_only_change`.
//!
//! The check fails closed. The executable text of both lines must be equal
//! (including the semicolon), both lines must split into code and comment
//! reliably, indentation must be unchanged, and the line must not sit inside
//! a construct that crosses a line break (template literal, block comment,
//! line-continued string, JSX text), where whitespace and `//` are content.
//! A file that does not parse gets no guard.

use super::*;
use oxc_ast::ast::{JSXText, StringLiteral, TemplateLiteral};
use oxc_ast_visit::{Visit, walk};

mod block_comments;
pub(crate) use block_comments::comment_only_lines;

/// Whether `new` differs from `old` only in a trailing `//` comment or in
/// trailing whitespace. `multiline` holds the 1-based inclusive line ranges
/// of constructs spanning several lines (see [`multiline_construct_lines`]);
/// a `new_line_number` inside one is content, never a no-op.
pub(crate) fn is_trailing_comment_or_whitespace_only_change(
    old: &str,
    new: &str,
    (new_line_number, multiline): (usize, &[(usize, usize)]),
    (old_line_number, old_multiline): (usize, &[(usize, usize)]),
) -> bool {
    let inside = |ranges: &[(usize, usize)], line: usize| {
        ranges
            .iter()
            .any(|(start, end)| (*start..=*end).contains(&line))
    };
    // Both sides must sit outside such a construct: a paired old line that was
    // template content while the new line is code (or the reverse) is a real
    // change even when the trimmed text is equal.
    if old == new || inside(multiline, new_line_number) || inside(old_multiline, old_line_number) {
        return false;
    }
    let indent = |text: &str| text.len() - text.trim_start().len();
    if old.get(..indent(old)) != new.get(..indent(new)) {
        return false;
    }
    super::infection_shape::same_executable_text(old, new)
}

/// The added lines of `changed` that differ from the line they replace only
/// in a trailing comment or trailing whitespace. Empty when none does, or when
/// either side of the file does not parse.
pub(crate) fn trailing_comment_only_lines(
    changed: &crate::analysis::diff::ChangedFile,
    source: &str,
) -> std::collections::BTreeSet<usize> {
    let counterparts = changed.aligned_counterparts();
    let candidates: Vec<_> = changed
        .added_lines
        .iter()
        .filter_map(|added| Some((added, *counterparts.get(&added.line)?)))
        .filter(|(added, removed)| {
            added.text != removed.text
                && infection_shape::same_executable_text(&removed.text, &added.text)
        })
        .collect();
    if candidates.is_empty() {
        return std::collections::BTreeSet::new();
    }
    let ranges = multiline_construct_lines(&changed.path, source).zip(
        reconstruct_old_source(source, &changed.added_lines, &changed.removed_lines)
            .and_then(|old| multiline_construct_lines(&changed.path, &old)),
    );
    let Some((new_ranges, old_ranges)) = ranges else {
        return std::collections::BTreeSet::new();
    };
    candidates
        .into_iter()
        .filter(|(added, removed)| {
            is_trailing_comment_or_whitespace_only_change(
                &removed.text,
                &added.text,
                (added.line, &new_ranges),
                (removed.line, &old_ranges),
            )
        })
        .map(|(added, _)| added.line)
        .collect()
}

/// The pre-change source, rebuilt from the post-change `new_source` and the
/// diff: removed lines sit at their old-side line numbers and the unchanged
/// lines fill the other slots in order. `None` (fail closed) when the diff and
/// the source do not line up, so no guard applies.
pub(crate) fn reconstruct_old_source(
    new_source: &str,
    added: &[crate::analysis::diff::ChangedLine],
    removed: &[crate::analysis::diff::ChangedLine],
) -> Option<String> {
    let added_lines: std::collections::BTreeSet<usize> = added.iter().map(|l| l.line).collect();
    let removed_at: std::collections::BTreeMap<usize, &str> =
        removed.iter().map(|l| (l.line, l.text.as_str())).collect();
    if removed_at.len() != removed.len() || removed_at.contains_key(&0) {
        return None;
    }
    // Stale or quarantined source: an added line must be the text on disk.
    let on_disk: Vec<&str> = new_source.lines().collect();
    if added.iter().any(|line| {
        line.line
            .checked_sub(1)
            .and_then(|index| on_disk.get(index))
            .is_none_or(|text| text.trim_end_matches('\r') != line.text.trim_end_matches('\r'))
    }) {
        return None;
    }
    let mut unchanged = new_source
        .lines()
        .enumerate()
        .filter(|(index, _)| !added_lines.contains(&(index + 1)))
        .map(|(_, text)| text);
    let total = new_source.lines().count().checked_sub(added_lines.len())? + removed_at.len();
    let mut out = String::new();
    for old_line in 1..=total {
        let text = match removed_at.get(&old_line) {
            Some(text) => *text,
            None => unchanged.next()?,
        };
        out.push_str(text);
        out.push('\n');
    }
    unchanged.next().is_none().then_some(out)
}

/// 1-based inclusive line ranges of every template literal, block comment,
/// string literal and JSX text that crosses a line break, read from the
/// syntax tree. `None` when the file does not parse (the caller then applies
/// no guard) or the worker refuses it.
pub(crate) fn multiline_construct_lines(file: &Path, source: &str) -> Option<Vec<(usize, usize)>> {
    construct_lines(file, source, true)
}

/// [`multiline_construct_lines`] without JSX text, whose leading whitespace
/// JSX drops: the ranges where indentation is content.
pub(super) fn indentation_is_content_lines(
    file: &Path,
    source: &str,
) -> Option<Vec<(usize, usize)>> {
    construct_lines(file, source, false)
}

fn construct_lines(file: &Path, source: &str, jsx_text: bool) -> Option<Vec<(usize, usize)>> {
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() || ret.panicked {
            return None;
        }
        let mut spans: Vec<(u32, u32)> = ret
            .program
            .comments
            .iter()
            .filter(|comment| comment.is_block())
            .map(|comment| (comment.span.start, comment.span.end))
            .collect();
        let mut collector = Collector {
            spans: Vec::new(),
            jsx_text,
        };
        collector.visit_program(&ret.program);
        spans.extend(collector.spans);
        Some(lines_of_spans(source, &spans))
    })
    .ok()
    .flatten()
}

/// The byte ranges of the block comments the parser reports. `None` when the
/// file does not parse or the worker refuses it.
pub(super) fn block_comments(file: &Path, source: &str) -> Option<Vec<std::ops::Range<usize>>> {
    parse_on_worker(file, source, move |file, source, allocator| {
        let ret = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        (ret.errors.is_empty() && !ret.panicked).then(|| {
            ret.program
                .comments
                .iter()
                .filter(|comment| comment.is_block())
                .map(|comment| comment.span.start as usize..comment.span.end as usize)
                .collect()
        })
    })
    .ok()
    .flatten()
}

/// `source` with every comment the parser reports cut to one space. `None`
/// when the file does not parse or the worker refuses it.
pub(crate) fn without_comments(file: &Path, source: &str) -> Option<String> {
    parse_on_worker(file, source, |file, source, allocator| {
        let ret = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if !ret.errors.is_empty() || ret.panicked {
            return None;
        }
        let mut code = String::with_capacity(source.len());
        let mut at = 0usize;
        for comment in &ret.program.comments {
            code.push_str(source.get(at..comment.span.start as usize)?);
            code.push(' ');
            at = comment.span.end as usize;
        }
        code.push_str(source.get(at..)?);
        Some(code)
    })
    .ok()
    .flatten()
}

struct Collector {
    spans: Vec<(u32, u32)>,
    jsx_text: bool,
}

impl<'a> Visit<'a> for Collector {
    fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
        self.spans.push((it.span.start, it.span.end));
        walk::walk_template_literal(self, it);
    }
    fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
        self.spans.push((it.span.start, it.span.end));
    }
    fn visit_jsx_text(&mut self, it: &JSXText<'a>) {
        if self.jsx_text {
            self.spans.push((it.span.start, it.span.end));
        }
    }
}

fn lines_of_spans(source: &str, spans: &[(u32, u32)]) -> Vec<(usize, usize)> {
    let mut sorted: Vec<(usize, usize)> = spans
        .iter()
        .map(|(start, end)| (*start as usize, *end as usize))
        .collect();
    sorted.sort_unstable();
    let (mut line, mut scanned) = (1usize, 0usize);
    let mut line_at = |offset: usize| {
        line += source
            .get(scanned..offset)
            .map_or(0, |gap| gap.matches('\n').count());
        scanned = scanned.max(offset);
        line
    };
    let mut ranges = Vec::new();
    for (start, end) in sorted {
        let first = line_at(start);
        let last = line_at(end);
        if first < last {
            ranges.push((first, last));
        }
    }
    ranges
}
