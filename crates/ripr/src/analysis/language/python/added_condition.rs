//! An added `if` header that no observed input makes true (#21599; extends
//! RIPR-SPEC-0260).
//!
//! `guard_activation.rs` withholds credit from a changed line inside an arm no
//! observed input enters. The header of a newly added arm hides the same way:
//!
//! ```python
//! def total(values, *, limit=None):
//!     if limit is not None:          # added
//!         raise ValueError("limit")  # added
//!     return sum(values)
//! ```
//!
//! With every related call leaving `limit` at `None`, the function runs the
//! code it ran before the change, so a strong assertion passes on any
//! condition that is false for those calls. Only an input that makes the
//! condition true tells the added condition from one that never holds.
//!
//! The reading engages only when all of this is shown:
//!
//! - the header is a one-line `if X:` with no counterpart in the old file and
//!   no `elif` or `else` arm, and every line of its body was added by the same
//!   diff with a text no removed line carries. A body of moved old code stops
//!   running for the observed inputs, which a test can notice;
//! - every strong related call binds readable inputs and `X` is provably false
//!   for each of them;
//! - the owner does not call itself, so no other input arrives from inside.
//!
//! Anything else keeps the existing verdict.

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{strong_owner_call_rows_expanding_loops, unrebound_constants};
use super::guard_activation::GuardedArmGap;
use super::related_tests::PythonRelatedCandidate;
use crate::{domain::ValueContext, value_origins::LocatedValueFact as ValueFact};

/// The condition of a one-line `if X:` header.
fn header_condition(trimmed: &str) -> Option<&str> {
    let condition = trimmed.strip_prefix("if ")?.trim_end().strip_suffix(':')?;
    let condition = condition.trim();
    (!condition.is_empty() && !condition.contains('#')).then_some(condition)
}

/// Whether the 1-based `header_line` of `source` is a one-line `if X:` header
/// with no `elif`/`else` arm whose whole body the diff added.
/// `is_added(line)` answers for a 1-based new-side line, and
/// `removed_has(text)` whether a removed line carries that trimmed text.
pub(super) fn added_if_arm_is_all_new(
    source: &str,
    header_line: usize,
    is_added: impl Fn(usize) -> bool,
    removed_has: impl Fn(&str) -> bool,
) -> bool {
    let lines = super::line_index::line_index(source);
    let Some(header_index) = header_line.checked_sub(1) else {
        return false;
    };
    let (Some(header), Some(header_indent)) =
        (lines.line(header_index), lines.indent(header_index))
    else {
        return false;
    };
    if header_condition(header.trim()).is_none() {
        return false;
    }
    let mut body_lines = 0usize;
    for index in header_index + 1..lines.len() {
        let (Some(line), Some(indent), Some((masked, _))) =
            (lines.line(index), lines.indent(index), lines.triple(index))
        else {
            return false;
        };
        let trimmed = line.trim();
        if masked {
            // A multi-line string in or after the body: its lines carry no
            // readable indent.
            return false;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if indent <= header_indent {
            // The first line after the body. A further arm changes what the
            // observed inputs run.
            return body_lines > 0
                && !(indent == header_indent
                    && (trimmed.starts_with("elif ")
                        || trimmed.starts_with("elif(")
                        || trimmed.starts_with("else")));
        }
        if !is_added(index + 1) || removed_has(trimmed) {
            return false;
        }
        body_lines += 1;
    }
    body_lines > 0
}

/// Evidence that the added `if` header at the 1-based `header_line` holds for
/// no strong related call. The caller establishes that the arm is all new
/// ([`added_if_arm_is_all_new`]).
pub(super) fn python_added_condition_gap(
    owner: &PythonOwner,
    owner_source: &str,
    header_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    if owner.term_facts.calls_own_name() {
        return None;
    }
    let lines = super::line_index::line_index(owner_source);
    let header_index = header_line.checked_sub(1)?;
    let condition = header_condition(lines.line(header_index)?.trim())?.to_string();
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_expanding_loops(owner, &constants, related_candidates, focus);
    if rows.is_empty() || gaps {
        return None;
    }
    let never_holds = rows.iter().all(|row| {
        super::guard_atoms::guard_condition_holds(
            owner,
            &condition,
            header_index,
            row,
            &constants,
            owner_source,
        ) == Some(false)
    });
    if !never_holds {
        return None;
    }
    let mut observed_values: Vec<ValueFact> = rows
        .iter()
        .flat_map(|row| {
            row.bindings
                .iter()
                .filter(|(_, binding)| !binding.from_default)
                .map(|(parameter, binding)| ValueFact {
                    file: Some(row.file.clone()),
                    line: row.line,
                    text: row.text.clone(),
                    value: format!("{parameter} = {}", binding.value),
                    context: ValueContext::FunctionArgument,
                })
        })
        .collect();
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    Some(GuardedArmGap {
        reason: format!(
            "no strong related test input satisfies the added condition `{condition}`, so each observed input runs the code it ran before the change"
        ),
        discriminator: condition,
        observed_values,
        chained_receiver: false,
        no_input_runs: false,
    })
}
