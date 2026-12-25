//! Loop fall-through entry evidence for the Python preview adapter
//! (#17965; extends RIPR-SPEC-0260).
//!
//! `guard_activation.rs` proves that a changed line inside an `if` arm never
//! runs under any observed input, and `handler_entry.rs` proves the same
//! for an `except` handler or a `try ... else` clause. A search loop hides
//! an edit the same way: when the loop's only body is
//! `if <element> == <key>: return ...`, the `return` after the loop (or in
//! its `else` clause) runs only for an input the loop does not return for.
//! A happy-path test (`find([1, 2], 2) == 1`) passes with any edit to that
//! fall-through line.
//!
//! This reader proves non-entry and nothing else. It engages only when the
//! whole loop is the closed shape above: a `for` over an owner parameter
//! (bare or through `enumerate`), whose body is exactly that one `if` and
//! its `return`, with neither parameter rebound before the loop, and every
//! strong related call binds the sequence to a literal display that holds
//! its literal key. Anything else fails open and keeps the existing
//! verdict: a `while` loop, an extra body statement, a `break`, a sequence
//! that is not a parameter, a key the owner rebinds, a non-literal row, or
//! an element comparison this reader does not decide. Only a proof that
//! every observed input returns from inside the loop withholds credit.

use super::PythonOwner;
use super::arm_activation::strip_comment;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{literals_equal, strong_owner_call_rows_with_gaps, unrebound_constants};
use super::guard_activation::{
    GuardedArmGap, leading_whitespace, owner_body_start, parameter_rebound_before,
};
use super::related_tests::PythonRelatedCandidate;
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact;

/// Which fall-through line holds the change.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fallthrough {
    /// A `return` directly after the loop, at the loop's own indent.
    After,
    /// A `return` inside the loop's `else` clause.
    Else,
}

/// The readable search loop above the changed line.
struct SearchLoop {
    /// Zero-based index of the `for` header line.
    for_index: usize,
    /// The owner parameter the loop iterates.
    sequence: String,
    /// The owner parameter the element is compared against.
    key: String,
}

/// Evidence that the changed line is the fall-through `return` of a search
/// loop no strong related call falls through. Returns `None` when the line
/// is not such a return, when any observed input may fall through, or when
/// static evidence cannot read the loop.
pub(super) fn python_unentered_loop_fallthrough_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    let lines: Vec<&str> = owner_source.lines().collect();
    let (fallthrough, search) = enclosing_search_loop(owner, owner_source, &lines, changed_line)?;
    if parameter_rebound_before(
        owner_source,
        owner.start_line,
        search.for_index,
        &search.sequence,
    ) || parameter_rebound_before(
        owner_source,
        owner.start_line,
        search.for_index,
        &search.key,
    ) {
        return None;
    }
    // A preamble that may change the sequence in place (`xs.remove(9)`,
    // `xs[0] = 9`) leaves the call-time elements unread: the loop no longer
    // iterates the display the row bound.
    let body_start = owner_body_start(owner_source, owner);
    let method_on_sequence = format!("{}.", search.sequence);
    let item_on_sequence = format!("{}[", search.sequence);
    if lines
        .get(body_start..search.for_index)
        .unwrap_or(&[])
        .iter()
        .any(|raw| raw.contains(&method_on_sequence) || raw.contains(&item_on_sequence))
    {
        return None;
    }
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_with_gaps(owner, &constants, related_candidates, focus);
    if rows.is_empty() || gaps {
        // The premise is "EVERY strong call provably returns from inside
        // the loop", which readable rows alone cannot establish.
        return None;
    }
    for row in &rows {
        let elements = row.elements.get(&search.sequence)?;
        let key_value = &row.bindings.get(&search.key)?.value;
        let mut found = false;
        for element in elements {
            match literals_equal(key_value, element) {
                Some(true) => {
                    found = true;
                    break;
                }
                Some(false) => {}
                None => return None,
            }
        }
        if !found {
            // This input reaches the fall-through line: it keeps credit.
            return None;
        }
    }
    let subject = search.key.as_str();
    let mut observed_values: Vec<LocatedValueFact> = rows
        .iter()
        .flat_map(|row| {
            row.bindings
                .iter()
                .filter(|(parameter, binding)| {
                    !binding.from_default && parameter.as_str() == subject
                })
                .map(|(parameter, binding)| LocatedValueFact {
                    file: Some(row.file.clone()),
                    line: row.line,
                    text: row.text.clone(),
                    value: format!("{parameter} = {}", binding.value),
                    context: ValueContext::FunctionArgument,
                })
        })
        .collect();
    observed_values.sort_by(|left, right| {
        left.line
            .cmp(&right.line)
            .then(left.value.cmp(&right.value))
            .then(left.text.cmp(&right.text))
    });
    observed_values.dedup();
    let mut observed: Vec<String> = rows
        .iter()
        .filter_map(|row| {
            row.bindings
                .get(subject)
                .map(|binding| binding.value.clone())
        })
        .collect();
    observed.sort();
    observed.dedup();
    let reason = match fallthrough {
        Fallthrough::Else => format!(
            "every strong related test input returns from inside the loop (observed {subject} values: {}); the `else` clause of the `for` loop never runs under an observed input",
            observed.join(", ")
        ),
        Fallthrough::After => format!(
            "every strong related test input returns from inside the loop (observed {subject} values: {}); the line after the loop never runs under an observed input",
            observed.join(", ")
        ),
    };
    Some(GuardedArmGap {
        discriminator: format!("{} not in {}", search.key, search.sequence),
        observed_values,
        reason,
        chained_receiver: false,
        no_input_runs: false,
    })
}

/// The search loop whose fall-through holds the changed line: which
/// fall-through it is and the loop's sequence and key parameters. `None`
/// when the line is not a fall-through `return` of a readable loop, or
/// when a block this reader does not follow sits around it.
fn enclosing_search_loop(
    owner: &PythonOwner,
    owner_source: &str,
    lines: &[&str],
    changed_line: usize,
) -> Option<(Fallthrough, SearchLoop)> {
    let changed_index = changed_line.checked_sub(1)?;
    let changed = lines.get(changed_index)?;
    if owner.start_line == 0 || changed.trim().is_empty() {
        return None;
    }
    let changed_text = strip_comment(changed.trim()).trim_end();
    if changed_text != "return" && !changed_text.starts_with("return ") {
        return None;
    }
    let body_start = owner_body_start(owner_source, owner);
    let changed_indent = leading_whitespace(changed);
    // The nearest enclosing header, if any, must be the loop's `else:`.
    let mut indent = changed_indent;
    let mut else_index = None;
    for index in (body_start..changed_index).rev() {
        let raw = lines[index];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let line_indent = leading_whitespace(raw);
        if line_indent >= indent {
            continue;
        }
        indent = line_indent;
        if strip_comment(trimmed).trim_end() == "else:" && else_index.is_none() {
            else_index = Some(index);
            continue;
        }
        // Nested in any other block: not a fall-through this reader reads.
        return None;
    }
    let (fallthrough, for_index) = match else_index {
        Some(else_index) => {
            // The `for` header is the sibling directly above its `else:`.
            let else_indent = leading_whitespace(lines[else_index]);
            let mut sibling = None;
            for index in (body_start..else_index).rev() {
                let raw = lines[index];
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let line_indent = leading_whitespace(raw);
                if line_indent > else_indent {
                    continue;
                }
                if line_indent < else_indent {
                    return None;
                }
                sibling = Some(index);
                break;
            }
            (Fallthrough::Else, sibling?)
        }
        None => {
            // The line after the loop sits at the loop header's own indent.
            let mut sibling = None;
            for index in (body_start..changed_index).rev() {
                let raw = lines[index];
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let line_indent = leading_whitespace(raw);
                if line_indent > changed_indent {
                    continue;
                }
                if line_indent < changed_indent {
                    return None;
                }
                sibling = Some(index);
                break;
            }
            (Fallthrough::After, sibling?)
        }
    };
    let search = read_search_loop(owner, lines, for_index)?;
    Some((fallthrough, search))
}

/// The loop opened at `for_index`, when it is the closed search shape: a
/// `for` over an owner parameter whose whole body is one
/// `if <element> == <key>:` holding one `return`.
fn read_search_loop(owner: &PythonOwner, lines: &[&str], for_index: usize) -> Option<SearchLoop> {
    let header = strip_comment(lines.get(for_index)?.trim()).trim_end();
    let header = header.strip_prefix("for ")?.strip_suffix(':')?.trim();
    let (targets, iterable) = header.split_once(" in ")?;
    let iterable = iterable.trim();
    let enumerated = iterable.starts_with("enumerate(");
    let sequence = if let Some(args) = iterable
        .strip_prefix("enumerate(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        if args.contains(',') {
            return None;
        }
        args.trim()
    } else {
        iterable
    };
    if !is_identifier(sequence) || !owner.parameters.iter().any(|p| p.name == sequence) {
        return None;
    }
    let targets: Vec<&str> = targets.split(',').map(str::trim).collect();
    let element = match (enumerated, targets.as_slice()) {
        (false, [element]) => *element,
        (true, [_, element]) => *element,
        _ => return None,
    };
    if !is_identifier(element)
        || element == sequence
        || owner.parameters.iter().any(|p| p.name == element)
    {
        return None;
    }
    // The body is exactly the `if` header and its `return`, at one indent
    // in from the `for`, with nothing after them inside the loop.
    let for_indent = leading_whitespace(lines[for_index]);
    let mut body: Vec<&str> = Vec::new();
    for raw in lines.get(for_index + 1..)? {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if leading_whitespace(raw) <= for_indent {
            break;
        }
        body.push(strip_comment(trimmed).trim_end());
        if body.len() > 2 {
            return None;
        }
    }
    let [condition, fall] = body.as_slice() else {
        return None;
    };
    let condition = condition.strip_prefix("if ")?.strip_suffix(':')?.trim();
    if *fall != "return" && !fall.starts_with("return ") {
        return None;
    }
    let (left, right) = condition.split_once(" == ")?;
    let key = if left.trim() == element {
        right.trim()
    } else if right.trim() == element {
        left.trim()
    } else {
        return None;
    };
    if !is_identifier(key) || key == sequence || !owner.parameters.iter().any(|p| p.name == key) {
        return None;
    }
    Some(SearchLoop {
        for_index,
        sequence: sequence.to_string(),
        key: key.to_string(),
    })
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
        && chars.all(|ch| ch.is_alphanumeric() || ch == '_')
}
