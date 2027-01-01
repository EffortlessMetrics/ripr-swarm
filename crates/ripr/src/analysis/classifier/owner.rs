use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use crate::domain::Probe;
use std::path::Path;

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

/// Resolve the indexed function whose body contains the probe line when the
/// probe carries no owner symbol. Used only where the agreeing-operand
/// rule withholds credit (`evidence.rs`); main classification keeps `probe.owner == None` as an
/// unresolved owner so proximity-only and macro-template probes do not read
/// `no_static_path` merely from a same-file function span (#19602 / #3296).
pub(in crate::analysis) fn resolve_owner_function_by_enclosing_line<'index>(
    probe: &Probe,
    index: &'index RustIndex,
) -> Option<&'index FunctionSummary> {
    if probe.owner.is_some() {
        return resolve_owner_function(probe, index);
    }
    index
        .functions()
        .iter()
        .filter(|function| {
            same_source_file(&probe.location.file, &function.file)
                && (function.start_line..=function.end_line).contains(&probe.location.line)
        })
        .max_by_key(|function| function.start_line)
}

/// Whether `probe_file` and `owner_file` name the same source file when paths
/// are rebased or spelled differently (`./src/lib.rs` vs `src/lib.rs`, or an
/// absolute checkout path whose suffix matches). Parent/file suffix pairs alone
/// do not match (different `crates/*/src/lib.rs` files stay distinct).
pub(in crate::analysis) fn same_source_file(probe_file: &Path, owner_file: &Path) -> bool {
    let probe = source_file_path_components(probe_file);
    let owner = source_file_path_components(owner_file);
    if probe.as_os_str().is_empty() || owner.as_os_str().is_empty() {
        return false;
    }
    probe == owner || probe.ends_with(&owner) || owner.ends_with(&probe)
}

fn source_file_path_components(path: &Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir | Component::RootDir => {}
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir => normalized.push(".."),
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
        }
    }
    normalized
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

/// Whether an ownerless removed-only probe sat on a line of a function
/// item with a body in the old file (#20220). Such a line has no owner in the current tree, but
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

/// One-based inclusive line spans of every `fn` item with a body in `source`,
/// from the item's first attribute or keyword to its closing brace.
///
/// The parser attaches the comments before a function to its node, and a
/// trailing comment of the line above is one of them, so the span starts at
/// the first token that is not a comment: a constant's row that ends in
/// `// note` is not a line of the function below it.
///
/// One old file is asked about once per ownerless removed probe, from the
/// worker that classifies it, so the last answer is kept per thread. The
/// spans are a function of the text alone.
fn bodied_function_line_spans(source: &str) -> std::rc::Rc<[std::ops::RangeInclusive<usize>]> {
    type Spans = std::rc::Rc<[std::ops::RangeInclusive<usize>]>;
    thread_local! {
        static LAST: std::cell::RefCell<Option<(String, Spans)>> =
            const { std::cell::RefCell::new(None) };
    }
    let cached = LAST.with(|last| {
        last.borrow()
            .as_ref()
            .filter(|(text, _)| text == source)
            .map(|(_, spans)| spans.clone())
    });
    if let Some(spans) = cached {
        return spans;
    }
    let spans: Spans = parse_bodied_function_line_spans(source).into();
    LAST.with(|last| *last.borrow_mut() = Some((source.to_string(), spans.clone())));
    spans
}

fn parse_bodied_function_line_spans(source: &str) -> Vec<std::ops::RangeInclusive<usize>> {
    use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxKind, ast};
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(
            source
                .bytes()
                .enumerate()
                .filter(|(_, byte)| *byte == b'\n')
                .map(|(at, _)| at + 1),
        )
        .collect();
    let line_of = |offset: usize| line_starts.partition_point(|start| *start <= offset);
    SourceFile::parse(source, Edition::CURRENT)
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.body().is_some())
        .filter_map(|function| {
            let start = function
                .syntax()
                .children_with_tokens()
                .find(|element| {
                    !matches!(element.kind(), SyntaxKind::COMMENT | SyntaxKind::WHITESPACE)
                })?
                .text_range()
                .start();
            let start = usize::from(start);
            let end = usize::from(function.syntax().text_range().end()).max(start + 1) - 1;
            Some(line_of(start)..=line_of(end))
        })
        .collect()
}
