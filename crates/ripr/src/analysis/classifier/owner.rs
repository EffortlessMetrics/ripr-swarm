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

/// Whether an ownerless removed-only probe sat inside a function that the
/// diff removed (#20220). Such a line has no owner in the current tree, but
/// it was function-bodied, so it is not a module-level item that an
/// assertion observes by naming one of its tokens.
///
/// Read from the diff alone: the removed line that carries the probe's text
/// at the probe's new-side line lies, in its run of consecutive removed
/// lines, inside the span of a `fn` item of that run. A probe whose text
/// matches several removed lines is function-bodied when any of them is.
pub(in crate::analysis) fn removed_function_body_line(
    probe: &Probe,
    changed_file: Option<&crate::analysis::diff::ChangedFile>,
) -> bool {
    use ra_ap_syntax::{AstNode, Edition, SourceFile, TextSize, ast};
    if probe.owner.is_some() || probe.before.is_none() || probe.after.is_some() {
        return false;
    }
    let Some(changed) = changed_file else {
        return false;
    };
    let removed = &changed.removed_lines;
    removed.iter().enumerate().any(|(at, line)| {
        if line.new_side_line != probe.location.line || line.text.trim() != probe.expression {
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
        const WRAPPER: &str = "fn ripr_removed_run() {\n";
        let mut text = String::from(WRAPPER);
        let mut offset = None;
        for (position, run_line) in removed[first..=last].iter().enumerate() {
            if first + position == at {
                offset =
                    Some(text.len() + (run_line.text.len() - run_line.text.trim_start().len()));
            }
            text.push_str(&run_line.text);
            text.push('\n');
        }
        text.push_str("}\n");
        let Some(offset) = offset.and_then(|offset| u32::try_from(offset).ok()) else {
            return false;
        };
        let offset = TextSize::from(offset);
        SourceFile::parse(&text, Edition::CURRENT)
            .tree()
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .any(|function| {
                let range = function.syntax().text_range();
                u32::from(range.start()) != 0 && range.contains(offset)
            })
    })
}
