use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::domain::Probe;

pub(in crate::analysis) fn resolve_owner_function<'index>(
    probe: &Probe,
    index: &'index RustIndex,
) -> Option<&'index FunctionSummary> {
    let owner = probe.owner.as_ref()?;
    index
        .functions()
        .iter()
        .find(|function| same_symbol_id(&function.id.0, &owner.0))
}

/// Symbol IDs begin with a source path. Include rebasing can produce the
/// probe identity through a normalized path while the indexed function was
/// parsed with the host separator; compare the identity canonically without
/// changing source-location paths or any path-scoping rules.
///
/// Compare borrowed bytes instead of allocating two normalized strings for
/// every candidate in the owner scan. Replacing ASCII separators is length
/// preserving, including in UTF-8 IDs. The length check prevents a zipped
/// prefix from comparing equal to a longer identity. No cache is required.
fn same_symbol_id(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left.bytes().zip(right.bytes()).all(|(left, right)| {
            left == right || matches!((left, right), (b'\\', b'/') | (b'/', b'\\'))
        })
}

#[cfg(test)]
mod tests;

/// Whether an ownerless removed-only probe sat inside a function body of
/// the old file (#20220). Such a line has no owner in the current tree, but
/// it was function-bodied, so it is not a module-level item that an
/// assertion observes by naming one of its tokens.
///
/// Read from the reconstructed old file: the removed line that carries the
/// probe's text at the probe's new-side line lies on a line a `fn` item with
/// a body spans. When the old file cannot be rebuilt, the line's run of
/// consecutive removed lines is read alone. A probe whose text matches
/// several removed lines is function-bodied when any of them is. A bodiless
/// declaration (a trait's required method) is a module-level row.
pub(in crate::analysis) fn removed_function_body_line(
    probe: &Probe,
    changed_file: Option<&crate::analysis::diff::ChangedFile>,
    old_source: Option<&str>,
) -> bool {
    if probe.owner.is_some() || probe.before.is_none() || probe.after.is_some() {
        return false;
    }
    let Some(changed) = changed_file else {
        return false;
    };
    let removed = &changed.removed_lines;
    let matching = |line: &crate::analysis::diff::ChangedLine| {
        line.new_side_line == probe.location.line && line.text.trim() == probe.expression
    };
    if let Some(source) = old_source {
        let spans = bodied_function_line_spans(source);
        return removed
            .iter()
            .filter(|line| matching(line))
            .any(|line| spans.iter().any(|span| span.contains(&line.line)));
    }
    removed.iter().enumerate().any(|(at, line)| {
        if !matching(line) {
            return false;
        }
        // The run of consecutive old-side lines around this one.
        let mut first = at;
        while first > 0 && removed[first - 1].line + 1 == removed[first].line {
            first -= 1;
        }
        let mut last = at;
        while last + 1 < removed.len() && removed[last].line + 1 == removed[last + 1].line {
            last += 1;
        }
        // A wrapper makes statement-level runs (a nested `fn` beside `let`
        // statements) parse as a body; its own `fn` item is not counted.
        let mut text = String::from("fn ripr_removed_run() {\n");
        for run_line in &removed[first..=last] {
            text.push_str(&run_line.text);
            text.push('\n');
        }
        text.push_str("}\n");
        // One-based line of the wrapped text: the wrapper is line 1.
        let wrapped_line = at - first + 2;
        bodied_function_line_spans(&text)
            .iter()
            .any(|span| *span.start() != 1 && span.contains(&wrapped_line))
    })
}

/// One-based inclusive line spans of every `fn` item with a body in `source`.
fn bodied_function_line_spans(source: &str) -> Vec<std::ops::RangeInclusive<usize>> {
    use ra_ap_syntax::{AstNode, Edition, SourceFile, ast};
    let line_of = |offset: usize| {
        source
            .as_bytes()
            .iter()
            .take(offset)
            .filter(|byte| **byte == b'\n')
            .count()
            + 1
    };
    SourceFile::parse(source, Edition::CURRENT)
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.body().is_some())
        .map(|function| {
            let range = function.syntax().text_range();
            let start = usize::from(range.start());
            let end = usize::from(range.end()).max(start + 1) - 1;
            line_of(start)..=line_of(end)
        })
        .collect()
}
