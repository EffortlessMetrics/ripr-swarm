//! A changed local that only feeds some keys of the owner's returned dict
//! display (#18851).
//!
//! ```python
//! def build(values):
//!     items = [value * 2 for value in values]      # the edit
//!     errors = [value for value in values if value < 0]
//!     return {"items": items, "errors": errors}
//! ```
//!
//! An assertion on `build(...)["errors"]` names the owner call exactly, but
//! the edit can only change the `"items"` value. The dict-element gate in
//! `sink_alignment` (#1290) already answers "does this assertion observe the
//! changed key" for an edit written inside the display. This module rewrites
//! the local's edit as that same question: the returned display with the
//! local replaced by its old and by its new expression. The gate then judges
//! the keys the local feeds, and nothing new decides credit.
//!
//! The rewrite is offered only when the local provably reaches the result
//! through those keys alone; otherwise it is `None` and nothing changes.

use super::PythonOwner;
use super::discriminators::top_level_python_segments;
use super::sink_alignment::blank_quoted_strings;

/// Calls that hand a function its local names by reflection: with one in the
/// owner body the local may be read without being named.
const REFLECTIVE_READS: [&str; 5] = ["locals", "vars", "eval", "exec", "globals"];

/// The owner's returned dict display with the changed local replaced by its
/// new and by its old expression, as `(new, old)` one-line `return {...}`
/// texts for the dict-element gate. `None` unless all of these hold:
///
/// - the changed line and its old text both read `name = <expr>` for the same
///   plain name, and neither expression calls, binds, awaits or yields (so
///   the edit has no effect besides the value bound to `name`);
/// - the owner body names `name` nowhere else except in its one `return`;
/// - that `return` is a one-line dict display whose keys are all string
///   literals, with no `**` spread and no comprehension;
/// - the body has no reflective read of its locals.
pub(super) fn substituted_return_pair(
    source: &str,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<(String, String)> {
    pair_in_body(
        source,
        (owner.start_line, owner.end_line),
        line,
        line_text,
        old_line_text,
    )
}

/// [`substituted_return_pair`] for an owner whose `def` line and last body
/// line are `span`.
pub(super) fn pair_in_body(
    source: &str,
    span: (usize, usize),
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<(String, String)> {
    let (start_line, end_line) = span;
    let (name, new_expr) = plain_assignment(line_text)?;
    let (old_name, old_expr) = plain_assignment(old_line_text?)?;
    if name != old_name || !effect_free(new_expr) || !effect_free(old_expr) {
        return None;
    }
    if line <= start_line || line > end_line {
        return None;
    }
    let mut return_line = None;
    for (index, text) in source.lines().enumerate() {
        let number = index + 1;
        if number <= start_line || number > end_line {
            continue;
        }
        let blanked = blank_quoted_strings(text);
        let code = blanked.split('#').next().unwrap_or("");
        if REFLECTIVE_READS
            .iter()
            .any(|callee| names(code).any(|word| word == *callee))
        {
            return None;
        }
        let is_return = names(code).next() == Some("return");
        if is_return {
            if return_line.replace((number, text)).is_some() {
                return None;
            }
            continue;
        }
        // Counted on the raw text, strings included: an f-string field reads
        // the local too, and a mention inside a plain string only refuses.
        let raw = text.get(..code.len()).unwrap_or(text);
        let uses = names(raw).filter(|word| *word == name).count();
        // The changed line names the local once, as its target; no other
        // line of the body may name it at all.
        if uses != usize::from(number == line) {
            return None;
        }
    }
    let (return_number, return_text) = return_line?;
    if return_number <= line {
        return None;
    }
    let fields = literal_keyed_fields(return_text)?;
    let mentions = |text: &str| names(text).filter(|word| *word == name).count();
    // A value that names the local inside a string may be an f-string field,
    // which the rewrite below would not reach.
    if fields
        .iter()
        .any(|(_, value)| mentions(value) != mentions(&blank_quoted_strings(value)))
        || !fields.iter().any(|(_, value)| mentions(value) > 0)
    {
        return None;
    }
    let rewritten = |expr: &str| {
        let body = fields
            .iter()
            .map(|(key, value)| format!("\"{key}\": {}", replace_name(value, name, expr)))
            .collect::<Vec<_>>()
            .join(", ");
        format!("return {{{body}}}")
    };
    Some((rewritten(new_expr), rewritten(old_expr)))
}

/// `name = <expr>` with a plain name target: no attribute, subscript, tuple,
/// annotation, augmented operator or chained target.
fn plain_assignment(line: &str) -> Option<(&str, &str)> {
    let blanked = blank_quoted_strings(line);
    let code_end = blanked.find('#').unwrap_or(blanked.len());
    let line = line.get(..code_end)?.trim();
    let (target, expr) = line.split_once('=')?;
    let (target, expr) = (target.trim(), expr.trim());
    let plain = !target.is_empty()
        && target
            .chars()
            .all(|ch| ch == '_' || crate::analysis::is_name_letter(ch))
        && !target.starts_with(|ch: char| ch.is_ascii_digit());
    // `==`, and a second `=` (chained target or keyword), are not this shape.
    (plain
        && !expr.is_empty()
        && !expr.starts_with('=')
        && !blank_quoted_strings(expr).contains('='))
    .then_some((target, expr))
}

fn effect_free(expr: &str) -> bool {
    let expr = blank_quoted_strings(expr);
    !expr.contains(['(', ':'])
        && !expr
            .split(|ch: char| !(ch == '_' || crate::analysis::is_name_letter(ch)))
            .any(|word| matches!(word, "await" | "yield" | "lambda"))
}

/// The identifier-shaped words of already string-blanked code.
fn names(code: &str) -> impl Iterator<Item = &str> {
    code.split(|ch: char| !(ch == '_' || crate::analysis::is_name_letter(ch)))
        .filter(|word| !word.is_empty())
}

/// The `(key, value)` fields of a one-line `return {"k": v, ...}` whose keys
/// are all plain string literals. `None` for any other return.
fn literal_keyed_fields(return_text: &str) -> Option<Vec<(&str, &str)>> {
    let expr = return_text.trim().strip_prefix("return")?.trim();
    let body = expr.strip_prefix('{')?.strip_suffix('}')?;
    let mut fields = Vec::new();
    for segment in top_level_python_segments(body) {
        if segment.is_empty() {
            // A trailing comma.
            continue;
        }
        let quote = segment
            .chars()
            .next()
            .filter(|ch| matches!(ch, '"' | '\''))?;
        let rest = segment.get(1..)?;
        let close = rest.find(quote)?;
        let key = rest.get(..close)?;
        let value = rest
            .get(close + 1..)?
            .trim_start()
            .strip_prefix(':')?
            .trim();
        // A comprehension display (`{"k": v for ...}`) is not a field list.
        let blanked = blank_quoted_strings(value);
        if key.contains('\\') || value.is_empty() || names(&blanked).any(|word| word == "for") {
            return None;
        }
        fields.push((key, value));
    }
    (!fields.is_empty()).then_some(fields)
}

/// `value` with each whole-word `name` outside a string replaced by `(expr)`.
fn replace_name(value: &str, name: &str, expr: &str) -> String {
    let blanked = blank_quoted_strings(value);
    let mut out = String::with_capacity(value.len() + expr.len());
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = blanked.get(search..).and_then(|rest| rest.find(name)) {
        let start = search + found;
        let end = start + name.len();
        let word_char = |ch: char| ch == '_' || crate::analysis::is_name_letter(ch);
        let bounded = !blanked[..start].chars().next_back().is_some_and(word_char)
            && !blanked[end..].chars().next().is_some_and(word_char);
        if bounded {
            out.push_str(&value[copied..start]);
            out.push('(');
            out.push_str(expr);
            out.push(')');
            copied = end;
        }
        search = end;
    }
    out.push_str(&value[copied..]);
    out
}
