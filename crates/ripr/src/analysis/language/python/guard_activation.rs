//! Guarded-arm activation evidence for the Python preview adapter (#7392).
//!
//! A changed line inside a guarding `if` arm executes only when the guard
//! accepts the call's inputs. When every strong related call provably leaves
//! the guard untaken, the changed line never runs under any observed input,
//! so a strong exact-value oracle still passes unchanged: reach plus a
//! strong oracle does not discriminate the change. This mirrors the
//! predicate boundary rule (`boundary.rs`) on the reachability side instead
//! of the equality side: the sibling predicate probe names the boundary it
//! misses, while this gate stops a return-value probe inside the same arm
//! from reading `exposed` off an oracle that never sees the new line run.
//!
//! The rule engages only when static evidence can read everything it needs:
//! the enclosing `if` conditions, their comparison operands, and the literal
//! arguments strong related tests bind. Anything unreadable (`elif`/`else`
//! chains, `or`/`not` boolean syntax, a parameter the owner rebinds before
//! the guard, computed operands, non-literal rows, a strong call no row
//! binds) fails open and keeps the existing verdict, like the boundary
//! rule's `Unresolved` limitation. Equality follows Python semantics
//! (`True == 1`, `None != 0`), since a wrong exclusion is a wrong actionable
//! signal. The `None` answer lives here, not in the shared [`literals_equal`],
//! whose mixed-kind inequality stays unknown for the boundary rule's credit.

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{
    CallRow, canonical_decimal, literals_equal, resolve_operand, simple_comparison_operands,
    strong_owner_call_rows_with_gaps, unrebound_constants,
};
use super::discriminators::python_string_literal_value;
use super::module_constants::PythonModuleConstant;
use super::related_tests::PythonRelatedCandidate;
use crate::{domain::ValueContext, value_origins::LocatedValueFact as ValueFact};

/// Why a guarded changed line never executes under any observed input.
pub(super) struct GuardedArmGap {
    /// The guarding comparison a call input would need to satisfy
    /// (`total > 1000`), named as the repair hint.
    pub(super) discriminator: String,
    /// Literal owner-call arguments from the strong related tests, surfaced
    /// as observed values like the boundary rule does.
    pub(super) observed_values: Vec<ValueFact>,
    /// Why every observed input leaves the guard untaken.
    pub(super) reason: String,
    /// The gap is not an untaken arm: every strong assertion reads the owner
    /// only through a further method call (`arm_activation.rs`, #9429).
    pub(super) chained_receiver: bool,
}

/// Evidence that a changed line sits inside guarding arm(s) no strong
/// related call enters. Returns `None` when the line is unguarded, when any
/// observed input may enter the arm, or when static evidence cannot read the
/// enclosing structure — every one keeps the caller's existing verdict.
pub(super) fn python_guarded_arm_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    guarded_arm_gap(
        owner,
        owner_source,
        changed_line,
        related_candidates,
        focus,
        None,
    )
}

/// [`python_guarded_arm_gap`] for a removed line read in the old file
/// (#11889). Module constants and locals resolve on the new side, which an
/// old-side guard cannot trust, so only what names nothing but the owner's
/// `parameters` is evaluated:
///
/// - an enclosing guard is read through its parameter-only `and` conjuncts.
///   One provably false conjunct makes the conjunction false whatever the
///   dropped ones say (`seq_index is None and start < 0` under `start = 0`).
///   A guard holding `or` or a conditional expression is read whole or not at
///   all, since dropping an operand there can turn a true guard false;
/// - an early exit or an `if`/`elif` chain condition excludes a row by
///   HOLDING, which a partial conjunction cannot show, so it is read only when
///   the whole condition names parameters alone.
pub(super) fn python_old_side_guarded_arm_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    parameters: &[String],
) -> Option<GuardedArmGap> {
    guarded_arm_gap(
        owner,
        owner_source,
        changed_line,
        related_candidates,
        focus,
        Some(parameters),
    )
}

/// The part of an enclosing guard an old-side read may evaluate: the whole
/// condition when it names only `parameters`, else its parameter-only `and`
/// conjuncts, else nothing.
pub(super) fn parameter_only_guard(condition: &str, parameters: &[String]) -> Option<String> {
    use super::deleted_lines::guard_names_only_parameters;
    let conjuncts = super::guard_atoms::split_top_level(condition, " and ");
    // A dropped call or walrus can rebind a parameter used by a kept
    // conjunct. Evaluating only the kept text would then use the call-time
    // value for a different runtime value (#14273).
    if conjuncts
        .iter()
        .any(|conjunct| conjunct_can_rebind(conjunct))
    {
        return None;
    }
    if guard_names_only_parameters(condition, parameters) {
        return Some(condition.to_string());
    }
    if ["or", "if", "else", "lambda", "for"]
        .iter()
        .any(|keyword| keyword_outside_quotes(condition, keyword))
    {
        return None;
    }
    let kept: Vec<&str> = conjuncts
        .into_iter()
        .map(str::trim)
        .filter(|conjunct| guard_names_only_parameters(conjunct, parameters))
        .collect();
    (!kept.is_empty()).then(|| kept.join(" and "))
}

fn guarded_arm_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    old_side_parameters: Option<&[String]>,
) -> Option<GuardedArmGap> {
    let GuardWalk {
        conditions,
        else_chains,
    } = walk_guards(owner, owner_source, changed_line).unwrap_or_default();
    let early_exits = early_exit_conditions(owner, owner_source, changed_line);
    if conditions.is_empty() && early_exits.is_empty() && else_chains.is_empty() {
        return None;
    }
    // What each kind of condition may be evaluated as. The reported
    // conditions stay whole; an unreadable one simply never excludes a row.
    let readable_guards: Vec<(usize, String)> = conditions
        .iter()
        .filter_map(|(line, condition)| match old_side_parameters {
            None => Some((*line, condition.clone())),
            Some(parameters) => {
                parameter_only_guard(condition, parameters).map(|kept| (*line, kept))
            }
        })
        .collect();
    let readable_whole = |list: &[(usize, String)]| -> Vec<(usize, String)> {
        list.iter()
            .filter(|(_, condition)| {
                old_side_parameters.is_none_or(|parameters| {
                    super::deleted_lines::guard_names_only_parameters(condition, parameters)
                })
            })
            .cloned()
            .collect()
    };
    let readable_exits = readable_whole(&early_exits);
    let readable_chains = readable_whole(&else_chains);
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_with_gaps(owner, &constants, related_candidates, focus);
    if rows.is_empty() {
        // No strong related test binds a readable literal input, so static
        // evidence cannot see reachability either way; the existing oracle
        // verdict stands (the boundary rule engages under the same rule).
        return None;
    }
    if gaps {
        // Some strong related test calls the owner in a way no row binds (a
        // `*args` unpack, an unreadable argument list). The gate's premise is
        // "EVERY strong call provably fails the guard", which the readable
        // rows alone cannot establish, so the exclusion is refused and the
        // existing verdict stands.
        return None;
    }

    // A row reaches the changed line only when EVERY guard holds; it is
    // provably excluded when ANY guard is provably false. A row with an
    // unevaluable guard is never excluded, so one unreadable input keeps
    // the verdict.
    let every_row_excluded = rows.iter().all(|row| {
        readable_guards.iter().any(|(condition_line, condition)| {
            super::guard_atoms::guard_condition_holds(
                owner,
                condition,
                *condition_line,
                row,
                &constants,
                owner_source,
            ) == Some(false)
        }) || readable_exits.iter().any(|(condition_line, condition)| {
            // A row that satisfies an earlier `if X: return ...` leaves the
            // owner before the changed line, so the line never runs for it.
            super::guard_atoms::guard_condition_holds(
                owner,
                condition,
                *condition_line,
                row,
                &constants,
                owner_source,
            ) == Some(true)
        }) || readable_chains.iter().any(|(condition_line, condition)| {
            // A row that satisfies any condition of the `if`/`elif` chain
            // owning an `else` arm takes an earlier arm, so the `else` arm
            // holding the changed line never runs for it (#9184).
            super::guard_atoms::guard_condition_holds(
                owner,
                condition,
                *condition_line,
                row,
                &constants,
                owner_source,
            ) == Some(true)
        })
    });
    if !every_row_excluded {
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

    let mut parts = Vec::new();
    if !early_exits.is_empty() {
        let names = early_exits
            .iter()
            .map(|(_, condition)| format!("`{condition}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut observed: Vec<String> = early_exits
            .iter()
            .flat_map(|(_, condition)| {
                condition_observed_values(condition, &rows)
                    .into_iter()
                    .map(|value| format!("{} = {value}", condition_lhs(condition)))
            })
            .collect();
        observed.sort();
        observed.dedup();
        parts.push(format!(
            "each strong related test input satisfies at least one preceding early-exit condition ({names}) and exits the owner before the changed line{}",
            if observed.is_empty() {
                String::new()
            } else {
                format!("; observed {}", observed.join(", "))
            }
        ));
    }
    if !else_chains.is_empty() {
        let names = else_chains
            .iter()
            .map(|(_, condition)| format!("`{condition}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut observed: Vec<String> = else_chains
            .iter()
            .flat_map(|(_, condition)| {
                condition_observed_values(condition, &rows)
                    .into_iter()
                    .map(|value| format!("{} = {value}", condition_lhs(condition)))
            })
            .collect();
        observed.sort();
        observed.dedup();
        parts.push(format!(
            "the changed line sits in the `else` arm of an `if`/`elif` chain ({names}) that is entered only when none of them hold, and each strong related test input is kept off it by this chain or an enclosing guard{}",
            if observed.is_empty() {
                String::new()
            } else {
                format!("; observed {}", observed.join(", "))
            }
        ));
    }
    for (_, condition) in &conditions {
        let observed = condition_observed_values(condition, &rows);
        parts.push(format!(
            "no strong related test input satisfies `{condition}`{}",
            if observed.is_empty() {
                String::new()
            } else {
                format!(
                    "; observed {} values: {}",
                    condition_lhs(condition),
                    observed.join(", ")
                )
            }
        ));
    }
    let reason = format!(
        "{}; the changed line never executes under an observed input",
        parts.join(" and ")
    );
    Some(GuardedArmGap {
        discriminator: early_exits
            .iter()
            .map(|(_, condition)| format!("not ({condition})"))
            .chain(
                else_chains
                    .iter()
                    .map(|(_, condition)| format!("not ({condition})")),
            )
            .chain(conditions.iter().map(|(_, condition)| condition.clone()))
            .collect::<Vec<_>>()
            .join(" and "),
        observed_values,
        reason,
        chained_receiver: false,
    })
}

/// Whether every strong related call provably enters every `if` guard around a
/// changed line (#9833), so an effect written there runs under each observed
/// input. This is the credit-side twin of `python_guarded_arm_gap`: that gate
/// excludes with a fail-open reading, which would credit wrongly if reused
/// here, so this reader is strict instead. Only plain `if X:` ancestors are
/// accepted (an `elif` is reached only when an earlier arm was not taken, and
/// `else`, `for`, `try` and the like add reachability this reader does not
/// model), and no line before the change may leave the owner or loop
/// forever. Anything else answers `false`, which keeps the abstention.
pub(super) fn python_guard_entered_by_every_call(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> bool {
    let Some(conditions) = entered_if_conditions(owner, owner_source, changed_line) else {
        return false;
    };
    if !guarded_channel_retained(owner, owner_source, changed_line, related_candidates, focus) {
        return false;
    }
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_with_gaps(owner, &constants, related_candidates, focus);
    if rows.is_empty() || gaps {
        return false;
    }
    rows.iter().all(|row| {
        conditions.iter().all(|(condition_line, condition)| {
            super::guard_credit::condition_literals_supported(condition, row, &constants)
                && condition_holds(
                    condition,
                    *condition_line,
                    row,
                    &constants,
                    owner_source,
                    owner.start_line,
                ) == Some(true)
        })
    })
}

/// Guard entry is useful only while an explicit later write has not replaced
/// the channel observed by the selected assertion. Direct statements keep their
/// existing contract; this veto applies only to newly granted guarded credit.
fn guarded_channel_retained(
    owner: &PythonOwner,
    source: &str,
    changed_line: usize,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> bool {
    use super::assertion_selection::select_relevant_assertion;
    use super::effect_alignment::{owner_calls, self_attribute_mutation, self_attribute_write};
    use super::guard_credit::field_retained_after;

    let Some(line) = source.lines().nth(changed_line.saturating_sub(1)) else {
        return false;
    };
    let Some(attr) =
        self_attribute_write(line.trim()).or_else(|| self_attribute_mutation(line.trim()))
    else {
        return false;
    };
    let offset =
        |text: &str, lines: usize| text.split_inclusive('\n').take(lines).map(str::len).sum();
    if !field_retained_after(
        source,
        offset(source, changed_line),
        offset(source, owner.end_line),
        attr,
    ) {
        return false;
    }
    candidates.iter().all(|candidate| {
        let test = candidate.test;
        let Some(assertion) = select_relevant_assertion(&test.assertions, Some(focus)).assertion()
        else {
            return true;
        };
        if assertion.oracle_strength != crate::domain::OracleStrength::Strong {
            return true;
        }
        let Some(start) = owner_calls(test, owner)
            .first()
            .map(|(offset, _)| *offset)
            .or_else(|| {
                super::related_tests::with_entry(test, owner).map(|entry| {
                    if owner.name == "__exit__" {
                        entry.after_block_offset
                    } else {
                        entry.statement_offset
                    }
                })
            })
        else {
            return false;
        };
        let line_start = offset(&test.body_text, assertion.line.saturating_sub(test.line));
        let Some(relative) = test
            .body_text
            .get(line_start..)
            .and_then(|tail| tail.find(&assertion.text))
        else {
            return false;
        };
        field_retained_after(&test.body_text, start, line_start + relative, attr)
    })
}

/// The plain `if` conditions enclosing `changed_line`, outermost first, when
/// nothing between the owner header and the line can stop it running once
/// they hold. `None` for any other enclosing or preceding shape.
fn entered_if_conditions(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
) -> Option<Vec<(usize, String)>> {
    let lines: Vec<&str> = owner_source.lines().collect();
    let changed_index = changed_line.checked_sub(1)?;
    if owner.start_line == 0 || owner.start_line > changed_index || changed_index >= lines.len() {
        return None;
    }
    let changed = lines.get(changed_index)?;
    // An unindented line has no enclosing `if`: every condition below must be
    // indented less than it. Answer before lexing the whole prefix, which per
    // changed top-level statement cost O(changed lines x file) (#16426).
    if changed.trim().is_empty() || leading_whitespace(changed) == 0 {
        return None;
    }
    let ends = super::guard_credit::safe_prefix_line_ends(owner, owner_source, changed_index)?;
    // Python expands tabs and resets indentation on form-feed. Only code
    // indentation matters; comments and string interiors cannot add ancestors.
    let body_start = owner_body_start(owner_source, owner);
    if (body_start..=changed_index).any(|index| {
        (index == changed_index || ends[index].is_some())
            && lines[index]
                .chars()
                .take_while(|ch| ch.is_whitespace())
                .any(|ch| ch != ' ')
    }) {
        return None;
    }
    let starts: Vec<usize> = std::iter::once(0)
        .chain(
            owner_source
                .match_indices('\n')
                .map(|(offset, _)| offset + 1),
        )
        .collect();
    let mut threshold = leading_whitespace(changed);
    let mut conditions = Vec::new();
    for index in (body_start..changed_index).rev() {
        let Some(end) = ends[index] else { continue };
        let raw = owner_source.get(starts[index]..end)?;
        let trimmed = raw.trim();
        if leading_whitespace(raw) >= threshold {
            continue;
        }
        let condition = trimmed.strip_prefix("if ")?;
        let condition = condition.trim_end().strip_suffix(':')?.trim();
        conditions.push((index, condition.to_string()));
        threshold = leading_whitespace(raw);
    }
    conditions.reverse();
    (!conditions.is_empty()).then_some(conditions)
}

/// The text of the left operand of a condition's first comparison, used to
/// name the observed values the strong related calls bind to it.
fn condition_lhs(condition: &str) -> String {
    comparison_operator(condition)
        .map(|(start, _)| condition[..start].trim_end().to_string())
        .unwrap_or_else(|| condition.to_string())
}

/// The literal values the rows bind to the condition's left operand.
fn condition_observed_values(condition: &str, rows: &[CallRow]) -> Vec<String> {
    let lhs = condition_lhs(condition);
    let mut values: Vec<String> = rows
        .iter()
        .filter_map(|row| row.bindings.get(&lhs).map(|binding| binding.value.clone()))
        .collect();
    values.sort();
    values.dedup();
    values
}

/// What the enclosing structure of a changed line says about the inputs that
/// reach it.
#[derive(Default)]
struct GuardWalk {
    /// Enclosing `if`/`elif`/`while` conditions, outermost first: the line
    /// runs only when ALL of them hold, so a row is excluded when any one
    /// is provably false.
    conditions: Vec<(usize, String)>,
    /// Conditions of the `if`/`elif` chains whose `else` arm encloses the
    /// line: the arm is taken only when every chain condition fails, so a row
    /// is excluded when any one is provably true (#9184).
    else_chains: Vec<(usize, String)>,
}

/// The `if`/`while` conditions enclosing `changed_line` inside its owner,
/// outermost first, each with the 0-based index of its header line (the
/// rebound-parameter check needs the line to bound the assignment scan).
/// Returns `None` when the enclosing structure cannot be read as plain
/// conditions: an `else` arm is not one (see [`walk_guards`] for the
/// chain-aware reading), an unrecognized dedented line means the source does
/// not parse the way this reader expects, and the owner bounds keep the walk
/// inside one body.
#[cfg(test)]
pub(super) fn guarding_conditions(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
) -> Option<Vec<(usize, String)>> {
    let walk = walk_guards(owner, owner_source, changed_line)?;
    if !walk.else_chains.is_empty() {
        return None;
    }
    (!walk.conditions.is_empty()).then_some(walk.conditions)
}

/// Reads the structure enclosing `changed_line`: plain guarding conditions
/// and the `if`/`elif` chains whose `else` arm holds the line. `None` when
/// the structure cannot be read honestly (an `else` that does not close an
/// `if`/`elif` chain such as `for`/`while`/`try` `else`, or an unrecognized
/// dedented line).
fn walk_guards(owner: &PythonOwner, owner_source: &str, changed_line: usize) -> Option<GuardWalk> {
    let lines: Vec<&str> = owner_source.lines().collect();
    let changed_index = changed_line.checked_sub(1)?;
    if owner.start_line == 0 || changed_index >= lines.len() {
        return None;
    }
    let changed = lines.get(changed_index)?;
    if changed.trim().is_empty() {
        return None;
    }
    let mut threshold = leading_whitespace(changed);
    let mut conditions = Vec::new();
    let mut else_chains = Vec::new();
    // Docstring text that reads like `else:` / `if X:` is not a branch.
    let scan = scan_triple_quotes(&lines);
    let body_start = owner_body_start(owner_source, owner);
    for index in (body_start..changed_index).rev() {
        let (masked, starts_in_code) = scan[index];
        let raw = lines[index];
        let trimmed = raw.trim();
        // A header that opens a multi-line string cannot be read or skipped:
        // stepping over it would attach an earlier sibling's guard.
        if masked_header_opens_string(trimmed, masked, starts_in_code)
            && leading_whitespace(raw) < threshold
        {
            return None;
        }
        if masked {
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = leading_whitespace(raw);
        if indent >= threshold {
            // A body line (or this guard's own continuation): the nesting
            // question lives further up.
            continue;
        }
        if let Some(condition) = trimmed
            .strip_prefix("if ")
            .or_else(|| trimmed.strip_prefix("elif "))
        {
            // An `elif X:` arm is taken by exactly the rows `X` accepts (a
            // row an earlier arm caught is a fail-open over-approximation,
            // never a false exclusion), so it reads like an `if`.
            let condition = condition.trim_end().strip_suffix(':')?.trim();
            conditions.push((index, condition.to_string()));
            threshold = indent;
            continue;
        }
        if trimmed.starts_with("else") {
            // An `else` arm is taken whenever every chain condition fails, so
            // a row is excluded when any one provably holds. Only a plain
            // `else:` closing an `if`/`elif` chain is read.
            if trimmed != "else:" {
                return None;
            }
            else_chains.extend(else_chain_conditions(&lines, index, body_start)?);
            threshold = indent;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("while ") {
            let condition = rest.trim_end().strip_suffix(':')?.trim();
            conditions.push((index, condition.to_string()));
            threshold = indent;
            continue;
        }
        if let Some(iterable) = for_iterable(trimmed) {
            // A `for` body runs only when the iterable yields an element; the
            // atom reader evaluates `len(NAME) > 0` over a literal display.
            conditions.push((index, format!("len({iterable}) > 0")));
            threshold = indent;
            continue;
        }
        if is_block_opener(trimmed) {
            // `for` / `with` / `try` / `except` / `finally` / `def` / `class`
            // open blocks this reader adds no condition for; the walk
            // continues at their indent. The owner header bounds the walk.
            threshold = indent;
            continue;
        }
        // A dedented line that opens nothing readable: the source does not
        // nest the way this reader expects (a continuation, a broken
        // dedent), so no honest exclusion is possible.
        return None;
    }
    conditions.reverse();
    else_chains.reverse();
    (!conditions.is_empty() || !else_chains.is_empty()).then_some(GuardWalk {
        conditions,
        else_chains,
    })
}

/// The conditions of the `if`/`elif` chain that the `else:` at `else_index`
/// closes, each with its header line index. Walks the chain's same-indent
/// sibling headers upward to the `if`; `None` when a sibling is anything
/// else (`for`/`while`/`try` `else`, or a source shape this reader does not
/// expect), which fails open.
fn else_chain_conditions(
    lines: &[&str],
    else_index: usize,
    body_start: usize,
) -> Option<Vec<(usize, String)>> {
    let scan = scan_triple_quotes(lines);
    let in_string: Vec<bool> = scan.iter().map(|(inside, _)| *inside).collect();
    let else_indent = leading_whitespace(lines.get(else_index)?);
    let mut chain = Vec::new();
    for index in (body_start..else_index).rev() {
        let raw = lines[index];
        let trimmed = raw.trim();
        // A sibling header that opens a multi-line string (a `for`/`while`
        // whose `else` this is) is unreadable and must not be stepped over.
        if masked_header_opens_string(trimmed, scan[index].0, scan[index].1)
            && leading_whitespace(raw) <= else_indent
        {
            return None;
        }
        if in_string[index] {
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = leading_whitespace(raw);
        if indent > else_indent {
            continue;
        }
        if indent < else_indent {
            return None;
        }
        let (condition, is_head) =
            match (trimmed.strip_prefix("elif "), trimmed.strip_prefix("if ")) {
                (Some(rest), _) => (rest, false),
                (_, Some(rest)) => (rest, true),
                _ => return None,
            };
        let condition = condition.trim_end().strip_suffix(':')?.trim();
        // A real arm header opens an indented block. A same-indent line that
        // merely looks like a header (a bracket continuation, a header whose
        // body is missing) cannot join the chain, so it is never bridged.
        if !header_opens_deeper_block(lines, &in_string, index, else_indent, else_index) {
            return None;
        }
        chain.push((index, condition.to_string()));
        if is_head {
            return Some(chain);
        }
    }
    None
}

/// Whether the first code line after the header at `header_index` (skipping
/// blank lines, comments and string text) is indented deeper than the chain.
fn header_opens_deeper_block(
    lines: &[&str],
    in_string: &[bool],
    header_index: usize,
    chain_indent: usize,
    limit: usize,
) -> bool {
    (header_index + 1..=limit)
        .filter(|index| !in_string[*index])
        .map(|index| (index, lines[index].trim()))
        .find(|(_, trimmed)| !trimmed.is_empty() && !trimmed.starts_with('#'))
        .is_some_and(|(index, _)| leading_whitespace(lines[index]) > chain_indent)
}

/// Per line, whether it starts inside (or is wholly part of) a triple-quoted
/// string, so docstring text that looks like `if X:` / `return` is not read as
/// code. A line that closes a string and then holds code counts as inside;
/// the callers only skip such lines, which fails open.
fn lines_inside_triple_quotes(lines: &[&str]) -> Vec<bool> {
    scan_triple_quotes(lines)
        .into_iter()
        .map(|(inside, _)| inside)
        .collect()
}

/// A masked line that begins in code (not inside a string a prior line opened)
/// and starts with a block keyword: a header whose own line opens a
/// multi-line string. Its condition is unreadable and masking skips it, so a
/// walk must fail open rather than step over it (#9919).
fn masked_header_opens_string(trimmed: &str, masked: bool, starts_in_code: bool) -> bool {
    // Read the keyword boundary, not a required ASCII space: Python accepts
    // `for\ts in ...`, `for(s)in ...` and `while(...)` on these headers.
    let keyword = trimmed
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
        .next();
    masked
        && starts_in_code
        && (is_block_opener(trimmed)
            || trimmed.starts_with("else")
            || matches!(
                keyword,
                Some(
                    "if" | "elif"
                        | "while"
                        | "for"
                        | "with"
                        | "def"
                        | "class"
                        | "async"
                        | "match"
                        | "case"
                )
            ))
}

/// Per line: whether it is masked, and whether it begins in code.
fn scan_triple_quotes(lines: &[&str]) -> Vec<(bool, bool)> {
    let mut open: Option<&str> = None;
    let mut mask = Vec::with_capacity(lines.len());
    for line in lines {
        let starts_in_code = open.is_none();
        let mut inside = open.is_some();
        let mut rest: &str = line;
        loop {
            match open {
                Some(delimiter) => match rest.find(delimiter) {
                    Some(position) => {
                        rest = &rest[position + delimiter.len()..];
                        open = None;
                    }
                    None => break,
                },
                None => {
                    // Earliest triple quote outside a comment; single-line
                    // quotes are not tracked, so a quote character inside
                    // another string can only make the mask larger.
                    let comment = rest.find('#').unwrap_or(rest.len());
                    let double = rest.find("\"\"\"");
                    let single = rest.find("'''");
                    let start = match (double, single) {
                        (Some(d), Some(s)) if d <= s => Some((d, "\"\"\"")),
                        (Some(d), None) => Some((d, "\"\"\"")),
                        (_, Some(s)) => Some((s, "'''")),
                        (None, None) => None,
                    };
                    match start {
                        Some((position, delimiter)) if position < comment => {
                            inside = true;
                            rest = &rest[position + delimiter.len()..];
                            open = Some(delimiter);
                        }
                        _ => break,
                    }
                }
            }
        }
        mask.push((inside, starts_in_code));
    }
    mask
}

/// Conditions of simple `if X:` statements in the changed line's own block
/// that precede it and always leave the owner (`return`/`raise` as the last
/// body statement, no `elif`/`else` chain). The changed line runs only for
/// inputs that fail every such condition. Anything the reader cannot place
/// honestly yields no entry, which keeps the existing verdict.
fn early_exit_conditions(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
) -> Vec<(usize, String)> {
    let lines: Vec<&str> = owner_source.lines().collect();
    let Some(changed_index) = changed_line.checked_sub(1) else {
        return Vec::new();
    };
    let Some(changed) = lines.get(changed_index) else {
        return Vec::new();
    };
    if owner.start_line == 0 || changed.trim().is_empty() {
        return Vec::new();
    }
    let block_indent = leading_whitespace(changed);
    let in_string = lines_inside_triple_quotes(&lines);
    if in_string.get(changed_index).copied().unwrap_or(true) {
        return Vec::new();
    }
    let mut found = Vec::new();
    for index in (owner_body_start(owner_source, owner)..changed_index).rev() {
        if in_string[index] {
            // Docstring or multi-line string text is not code.
            continue;
        }
        let raw = lines[index];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = leading_whitespace(raw);
        if indent < block_indent {
            // Left the changed line's block; enclosing levels are not read.
            break;
        }
        if indent > block_indent {
            continue;
        }
        let Some(condition) = trimmed
            .strip_prefix("if ")
            .and_then(|rest| rest.trim_end().strip_suffix(':'))
        else {
            continue;
        };
        let mut body: Vec<&str> = Vec::new();
        let mut chain_continues = false;
        for (offset, line) in lines[index + 1..].iter().enumerate() {
            if in_string.get(index + 1 + offset).copied().unwrap_or(false) {
                // String text is not a statement: a closing line that reads
                // `return ..."""` neither ends the body nor exits it.
                continue;
            }
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            if leading_whitespace(line) > block_indent {
                body.push(line);
                continue;
            }
            chain_continues = t.starts_with("elif ") || t.starts_with("else");
            break;
        }
        // The last body statement must sit at the body's own top level; a
        // nested `return` under an inner `if` does not always exit.
        let terminates = match (body.first(), body.last()) {
            (Some(first), Some(last)) => {
                let t = last.trim();
                leading_whitespace(first) == leading_whitespace(last)
                    && (t == "return"
                        || t.starts_with("return ")
                        || t == "raise"
                        || t.starts_with("raise "))
            }
            _ => false,
        };
        if terminates && !chain_continues {
            found.push((index, condition.trim().to_string()));
        }
    }
    found.reverse();
    found
}

pub(super) fn leading_whitespace(text: &str) -> usize {
    text.chars().take_while(|ch| ch.is_whitespace()).count()
}

/// The bare-name iterable of a `for TARGET in NAME:` header.
fn for_iterable(trimmed: &str) -> Option<&str> {
    let header = trimmed.strip_prefix("for ")?.trim_end().strip_suffix(':')?;
    let (_, iterable) = header.rsplit_once(" in ")?;
    let iterable = iterable.trim();
    (!iterable.is_empty()
        && iterable
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && !iterable.starts_with(|ch: char| ch.is_ascii_digit()))
    .then_some(iterable)
}

fn is_block_opener(trimmed: &str) -> bool {
    [
        "for ",
        "with ",
        "try:",
        "except",
        "finally:",
        "def ",
        "async def ",
        "class ",
        "@",
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix))
}

/// Whether one guarding condition holds for one call row: every `and`
/// conjunct must be a comparison static evidence can evaluate to true.
/// `Some(false)` means the row provably fails the guard; `None` means the
/// guard (or one conjunct) is unreadable for this row, which never excludes
/// the row.
pub(super) fn condition_holds(
    condition: &str,
    condition_line: usize,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
    owner_start: usize,
) -> Option<bool> {
    // `or` and `not` change when the condition is true without changing the
    // single comparison this reader extracts: `total > 1000 or force` is
    // true through `force` alone, and `not total > 1000` reverses the
    // comparison. The check must run on the WHOLE condition before any
    // conjunct is evaluated: `total > 1000 and ready or force` parses as
    // `(total > 1000 and ready) or force`, and a row entering through
    // `force` must not be excluded by an early false conjunct (#7874).
    if has_boolean_operator(condition) {
        return None;
    }
    let mut unreadable = false;
    for conjunct in condition.split(" and ") {
        let conjunct = conjunct.trim();
        match eval_comparison(
            conjunct,
            condition_line,
            row,
            constants,
            owner_source,
            owner_start,
        ) {
            Some(true) => {}
            Some(false) => return Some(false),
            // A conjunction with one false conjunct is false whatever the
            // unreadable one says (#11889), so keep reading.
            None => unreadable = true,
        }
    }
    (!unreadable).then_some(true)
}

/// Whether a conjunct has call or walrus syntax that can change a parameter
/// another conjunct reads. A call is a `(` outside string literals that
/// follows `)`, `]` or a name; a grouping parenthesis follows an operator or
/// a keyword (`(x is None)`, `kind in ('a', 'b')`, `not (x)`) and is not one
/// (#14273).
pub(super) fn conjunct_has_call_or_walrus(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut quote = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(_) if byte == b'\\' => index += 1,
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'\'' || byte == b'"' => quote = Some(byte),
            None if byte == b':' && bytes.get(index + 1) == Some(&b'=') => return true,
            None if byte == b'(' && callee_precedes(&text[..index]) => return true,
            None => {}
        }
        index += 1;
    }
    false
}

/// Whether the text before a `(` ends in something that can be called.
fn callee_precedes(before: &str) -> bool {
    let before = before.trim_end();
    if before.ends_with(')') || before.ends_with(']') {
        return true;
    }
    let name_start = before
        .bytes()
        .rposition(|byte| !is_identifier_byte(byte))
        .map_or(0, |position| position + 1);
    let name = &before[name_start..];
    !name.is_empty() && !["in", "is", "not", "and", "or", "if", "else"].contains(&name)
}

/// Whether a conjunct can rebind or mutate a parameter another conjunct
/// reads. The `isinstance(` and `len(` atoms the guard reader evaluates
/// itself are not such a call; anything called inside or after them is.
pub(super) fn conjunct_can_rebind(conjunct: &str) -> bool {
    let conjunct = conjunct.trim();
    let rest = conjunct
        .strip_prefix("isinstance(")
        .or_else(|| conjunct.strip_prefix("len("))
        .unwrap_or(conjunct);
    conjunct_has_call_or_walrus(rest)
}

/// True when `text` applies `or`, `not` or a conditional expression
/// (`a if b else c`) outside string literals; none of them is the single
/// comparison this reader extracts.
fn has_boolean_operator(text: &str) -> bool {
    ["or", "not", "if", "else"]
        .iter()
        .any(|keyword| keyword_outside_quotes(text, keyword))
}

/// True when `keyword` appears in `text` outside quotes, bounded by
/// non-identifier characters (so `notary` does not match `not`).
pub(super) fn keyword_outside_quotes(text: &str, keyword: &str) -> bool {
    let bytes = text.as_bytes();
    let keyword = keyword.as_bytes();
    let mut quote: Option<u8> = None;
    let mut index = 0;
    while index + keyword.len() <= bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            index += 1;
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
            index += 1;
            continue;
        }
        if bytes[index..].starts_with(keyword)
            && (index == 0 || !is_identifier_byte(bytes[index - 1]))
            && (index + keyword.len() == bytes.len()
                || !is_identifier_byte(bytes[index + keyword.len()]))
        {
            return true;
        }
        index += 1;
    }
    false
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// True when `line` contains an assignment `=` — one not part of `==`,
/// `!=`, `<=`, or `>=`. Conservative text check used only to refuse
/// destructuring-target exclusions; it never awards credit.
fn line_is_assignment(line: &str) -> bool {
    let bytes = line.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'=' {
            continue;
        }
        if bytes.get(index + 1) == Some(&b'=') {
            continue;
        }
        if index > 0 && matches!(bytes[index - 1], b'=' | b'!' | b'<' | b'>') {
            continue;
        }
        return true;
    }
    false
}

/// True when `line` names `name` as an assignment target anywhere on the
/// line: plain, annotated, augmented, destructuring, chained, or walrus
/// binding. Conservative (refuses on ambiguous shapes like a subscript
/// slice, which only over-refuses in the safe fail-open direction); it
/// never awards credit. Requires identifier-bounded occurrences so `totals`
/// or `subtotal` never match, and skips attribute access (`self.total`)
/// which names a different binding.
pub(super) fn line_rebinds_parameter(line: &str, name: &str) -> bool {
    let bytes = line.as_bytes();
    let mut search = 0;
    while let Some(offset) = line[search..].find(name) {
        let start = search + offset;
        let end = start + name.len();
        search = end;
        // Identifier bounds: reject `totals` and `subtotal`.
        if start > 0 && is_identifier_byte(bytes[start - 1]) {
            continue;
        }
        if bytes.get(end).is_some_and(|byte| is_identifier_byte(*byte)) {
            continue;
        }
        // An attribute (`self.total`) is a different binding.
        if start > 0 && bytes[start - 1] == b'.' {
            continue;
        }
        let rest = line[end..].trim_start();
        // `name = ..`; `name == ..` is a comparison, not a binding. This
        // also covers chained (`other = total = 2000`) and reversed
        // destructuring (`other, total = 2000, 0`) targets, where the name
        // is followed directly by the assignment operator.
        if let Some(after) = rest.strip_prefix('=')
            && !after.starts_with('=')
        {
            return true;
        }
        // Augmented assignments, single- and multi-character
        // (`+=`, `**=`, `//=`, `>>=`, `|=`, ..).
        if [
            "+=", "-=", "*=", "/=", "%=", "**=", "//=", ">>=", "<<=", "|=", "&=", "^=",
        ]
        .iter()
        .any(|op| rest.starts_with(op))
        {
            return true;
        }
        // Annotated assignment `name: T = ..` and walrus `name := ..`; an
        // `as name:` target (`with .. as name`, `except .. as name`) ends
        // the same way. A subscript slice (`x[name:]`) over-refuses, which
        // is the safe fail-open direction.
        if rest.starts_with(':') {
            return true;
        }
        // Destructuring targets later in the target list: `(total, other) =
        // ..`, `[total, other] = ..`, `total, other = ..`. Refuse when the
        // line is an assignment.
        if rest.starts_with(',') && line_is_assignment(line) {
            return true;
        }
        // The last target of a bracketed list is followed by its closer
        // before the operator or the next target: `(other, total) = ..`,
        // `[other, total] = ..`, `(a, (b, total)), c = ..`. A subscript
        // store (`seen[total] = ..`) and a call argument on an assignment
        // line (`x = f(g(total), 1)`) over-refuse, which is the safe
        // fail-open direction.
        let closed =
            rest.trim_start_matches(|ch: char| matches!(ch, ')' | ']') || ch.is_whitespace());
        if closed.len() != rest.len()
            && (closed
                .strip_prefix('=')
                .is_some_and(|after| !after.starts_with('='))
                || (closed.starts_with(',') && line_is_assignment(line)))
        {
            return true;
        }
    }
    false
}

/// Leading-whitespace width of `raw`, so a guard nested inside a loop can be
/// told apart from the loop header that encloses it.
fn indent_width(raw: &str) -> usize {
    raw.len() - raw.trim_start().len()
}

/// True when the owner body assigns the parameter a new value so a call
/// binding no longer predicts the value the guard reads. Scans the lines
/// from the owner header to the guard, plus the WHOLE owner when a `for` or
/// `while` header encloses the guard: a rebinding later in the loop body
/// changes what the guard reads on the next iteration, and linear scanning
/// cannot prove execution order there (#7874 follow-up). Deliberately
/// conservative; anything subtler keeps the existing limitation.
pub(super) fn parameter_rebound_before(
    owner_source: &str,
    owner_start: usize,
    guard_line: usize,
    name: &str,
) -> bool {
    let lines: Vec<&str> = owner_source.lines().collect();
    let Some(guard_raw) = lines.get(guard_line) else {
        return false;
    };
    let guard_indent = indent_width(guard_raw);
    // A multi-line signature's continuation lines (`    total: int | None =
    // None,`) read like annotated assignments, so the scan starts after the
    // owner's own header when the guard sits below it (#15292). A one-line or
    // unrecognized header keeps the scan from the line after `owner_start`.
    let owner_start = def_header_end(owner_source, owner_start, guard_line.saturating_add(1))
        .unwrap_or(owner_start);
    let loop_enclosed = lines
        .get(owner_start..guard_line)
        .unwrap_or(&[])
        .iter()
        .any(|raw| {
            let trimmed = raw.trim_start();
            (trimmed.starts_with("for ") || trimmed.starts_with("while "))
                && indent_width(raw) < guard_indent
        });
    let scan_end = if loop_enclosed {
        // Execution order is not linear inside a loop: any rebinding
        // anywhere in the owner may run before a later iteration's guard.
        lines.len()
    } else {
        guard_line
    };
    for raw in lines.get(owner_start..scan_end).unwrap_or(&[]) {
        let trimmed = raw.trim();
        if line_rebinds_parameter(trimmed, name) {
            return true;
        }
        if for_target_rebinds(trimmed, name) {
            return true;
        }
    }
    false
}

/// True when a `for` header's targets bind `name`: `for name in ..`,
/// `for a, name in ..`, and parenthesized, bracketed or star targets. Python
/// binds every target before the body runs, so decoration around the name
/// must not hide it (`for (other, total) in ..`).
fn for_target_rebinds(trimmed: &str, name: &str) -> bool {
    trimmed
        .strip_prefix("for ")
        .and_then(|rest| rest.split(" in ").next())
        .is_some_and(|targets| {
            targets.split(',').any(|target| {
                let normalized = target
                    .trim()
                    .trim_start_matches(['(', '[', '*'])
                    .trim_end_matches([')', ']']);
                normalized == name
            })
        })
}

/// True when the owner body (after the `def` header, nested scopes
/// included) binds `name` anywhere. A comparison operand rebound inside the
/// owner (a loop counter such as `start -= 1`) no longer holds the value the
/// call bound, so a call-argument boundary read is unknown. Over-refuses by
/// design; it never awards credit.
pub(super) fn name_rebound_in_owner(owner_source: &str, owner: &PythonOwner, name: &str) -> bool {
    !owner_binding_lines(owner_source, owner, name).is_empty()
}

/// The 1-based last line of the owner's own multi-line `def` header (#15292).
fn owner_header_end(owner_source: &str, owner: &PythonOwner) -> Option<usize> {
    def_header_end(owner_source, owner.start_line, owner.end_line)
}

/// The zero-based index of the first line below the owner's `def` header: the
/// line after `owner.start_line`, or after the whole header when it spans
/// several lines. The upward walks from a changed line stop here, so a
/// header's closing `) -> T:` is not read as an unreadable dedent (#15292).
pub(super) fn owner_body_start(owner_source: &str, owner: &PythonOwner) -> usize {
    owner_header_end(owner_source, owner).unwrap_or(owner.start_line)
}

/// The 1-based last line of the multi-line `def` header of the owner that
/// starts on 1-based `start_line`, when that header ends before 1-based
/// `end_line` (#15292). The shared span search looks ahead for the first
/// `def`, so a header it does not recognize (`def\tquote(`) could hand back a
/// later nested or sibling definition's span. A span counts only when no line
/// before its `def` (from the owner's first line: decorators) starts a
/// definition of its own.
fn def_header_end(owner_source: &str, start_line: usize, end_line: usize) -> Option<usize> {
    let (def_line, header_end) =
        super::no_behavior::multi_line_def_header_span(owner_source, start_line)?;
    let starts_definition = |text: &str| {
        let trimmed = text.trim_start();
        let trimmed = trimmed
            .strip_prefix("async")
            .unwrap_or(trimmed)
            .trim_start();
        trimmed
            .strip_prefix("def")
            .is_some_and(|rest| !rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_'))
    };
    let earlier_definition = owner_source
        .lines()
        .skip(start_line.checked_sub(1)?)
        .take(def_line.checked_sub(start_line)?)
        .any(starts_definition);
    (!earlier_definition && header_end > start_line && header_end < end_line).then_some(header_end)
}

/// Every owner-body line (zero-based index into `owner_source`, trimmed text)
/// that binds `name`, by the same over-refusing reading as
/// [`name_rebound_in_owner`].
pub(super) fn owner_binding_lines<'a>(
    owner_source: &'a str,
    owner: &PythonOwner,
    name: &str,
) -> Vec<(usize, &'a str)> {
    // A multi-line signature's continuation lines (`    max_age: int | None =
    // None,`) read like annotated assignments, so the scan starts after the
    // whole header (#15292). The shared header owner gives no span for a
    // one-line or unrecognized header, which keeps the over-refusing reading
    // from the line after `owner.start_line`.
    let body_start = owner_header_end(owner_source, owner).unwrap_or(owner.start_line);
    owner_source
        .lines()
        .enumerate()
        .skip(body_start)
        .take(owner.end_line.saturating_sub(body_start))
        .map(|(index, line)| (index, line.trim()))
        .filter(|(_, line)| {
            // A condition header ends in `:`, which the annotated-assignment
            // reading of `name:` would take for a rebinding; only a walrus
            // can bind inside one.
            let condition = ["if ", "elif ", "while "]
                .iter()
                .any(|keyword| line.starts_with(keyword));
            if condition && !line.contains(":=") {
                return false;
            }
            line_rebinds_parameter(line, name) || for_target_rebinds(line, name)
        })
        .collect()
}

/// One `left <op> right` comparison under a row's literal bindings, or None
/// when the comparison or an operand is not statically readable.
fn eval_comparison(
    text: &str,
    condition_line: usize,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
    owner_start: usize,
) -> Option<bool> {
    let (start, len) = comparison_operator(text)?;
    let (left, right) = simple_comparison_operands(text, start, len)?;
    for operand in [&left, &right] {
        // A bare name the owner rebinds before the guard reads a different
        // value from the one the call bound (`total = 2000` above
        // `if total > 1000`), so the call binding cannot exclude the row.
        if !operand.contains('.')
            && operand
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
            && parameter_rebound_before(owner_source, owner_start, condition_line, operand)
        {
            return None;
        }
    }
    let left = resolve_operand(&left, row, constants)?;
    let right = resolve_operand(&right, row, constants)?;
    compare_literal_values(&left, &text[start..start + len], &right)
}

/// The span of the single comparison operator in `text` (outside quotes),
/// or None for zero or several operators — several cannot be evaluated
/// honestly, and zero means there is no comparison to read.
fn comparison_operator(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut quote: Option<u8> = None;
    let mut found: Option<(usize, usize)> = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
            index += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'=' => {
                if bytes.get(index + 1) == Some(&b'=') {
                    if found.is_some() {
                        return None;
                    }
                    found = Some((index, 2));
                    index += 2;
                    continue;
                }
                // A bare `=` is an assignment, not a comparison.
                return None;
            }
            b'!' => {
                if bytes.get(index + 1) == Some(&b'=') {
                    if found.is_some() {
                        return None;
                    }
                    found = Some((index, 2));
                    index += 2;
                    continue;
                }
                index += 1;
            }
            b'<' | b'>' => {
                if bytes.get(index + 1) == Some(&byte)
                    || index.checked_sub(1).is_some_and(|prev| bytes[prev] == b'-')
                {
                    // `<<` / `>>` shifts and the `->` arrow.
                    index += 2;
                    continue;
                }
                if found.is_some() {
                    return None;
                }
                let len = usize::from(bytes.get(index + 1) == Some(&b'=')) + 1;
                found = Some((index, len));
                index += len;
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    found
}

/// True when a literal's own text is an integer literal (optional `-` then
/// ASCII digits, no fraction), so Python orders it exactly and i128
/// comparison is faithful. Reads the original text, not the canonical
/// decimal: `100.0` canonicalizes to `100` but is a float literal that
/// Python rounds at parse time.
fn is_integer_literal(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
}

/// Compare two resolved literal values with `op`. Equality uses Python
/// scalar semantics via [`guard_literals_equal`] (`True == 1`, `None != 0`);
/// ordering parses the canonical decimals and never orders across kinds (a
/// string against a number is unreadable, which fails open).
pub(super) fn compare_literal_values(left: &str, op: &str, right: &str) -> Option<bool> {
    let (left_text, right_text) = (left, right);
    // Equality excludes a call, so both sides must be read exactly: a hex /
    // octal / binary / exponent number or an escaped string is compared on its
    // source text, not its decoded value (`0x10` vs `16`, `"\x41"` vs `"A"`),
    // so it fails open (#9919).
    if matches!(op, "==" | "!=")
        && !(guard_literal_is_readable(left) && guard_literal_is_readable(right))
    {
        return None;
    }
    match op {
        "==" => guard_literals_equal(left, right),
        "!=" => guard_literals_equal(left, right).map(|equal| !equal),
        "<" | "<=" | ">" | ">=" => {
            let left = canonical_decimal(left)?;
            let right = canonical_decimal(right)?;
            // Integer literals order exactly in Python beyond f64 precision
            // (`9007199254740993 > 9007199254740992` holds; both round to the
            // same f64), so compare integer-form operands as i128 and refuse
            // (fail open) on overflow rather than excluding through a wrong
            // rounded comparison (#7874). The integer check reads the
            // ORIGINAL literal text: `9007199254740993.0` is a float literal
            // that Python also rounds to ...992.0, so it keeps the f64 path
            // and compares equal there. Non-integer operands keep the f64
            // path: Python rounds float literals to f64 too, so the parsed
            // comparison matches the runtime.
            if is_integer_literal(left_text) && is_integer_literal(right_text) {
                let left: i128 = left.parse().ok()?;
                let right: i128 = right.parse().ok()?;
                return Some(match op {
                    "<" => left < right,
                    "<=" => left <= right,
                    ">" => left > right,
                    _ => left >= right,
                });
            }
            let left: f64 = left.parse().ok()?;
            let right: f64 = right.parse().ok()?;
            Some(match op {
                "<" => left < right,
                "<=" => left <= right,
                ">" => left > right,
                _ => left >= right,
            })
        }
        _ => None,
    }
}

/// Equality for the exclusion gate. The shared [`literals_equal`] leaves a
/// decimal against `None` unknown so the boundary rule never awards credit
/// from it; `None` is a singleton that never equals a number, and excluding on
/// that definite answer is correct Python, so only this gate states it.
fn guard_literals_equal(left: &str, right: &str) -> Option<bool> {
    let none_against_number = (left == "None" && canonical_decimal(right).is_some())
        || (right == "None" && canonical_decimal(left).is_some());
    if none_against_number {
        return Some(false);
    }
    literals_equal(left, right)
}

/// Whether a literal's source text equals its decoded value: a plain decimal,
/// `True`/`False`/`None`, or a string with no escape sequence.
fn guard_literal_is_readable(text: &str) -> bool {
    canonical_decimal(text).is_some()
        || matches!(text, "True" | "False" | "None")
        || python_string_literal_value(text).is_some_and(|body| !body.contains('\\'))
}

#[cfg(test)]
mod tests {
    use super::super::owners_tests::extract_owners;
    use super::*;

    fn quote_owner(source: &str) -> Result<PythonOwner, String> {
        extract_owners(std::path::Path::new("src/subject.py"), source)
            .into_iter()
            .find(|owner| owner.name == "quote")
            .ok_or_else(|| "quote owner must parse".to_string())
    }

    fn test_row(bindings: &[(&str, &str)]) -> CallRow {
        use super::super::boundary::Binding;
        CallRow {
            file: std::path::PathBuf::from("tests/test_subject.py"),
            line: 1,
            text: "quote(..)".to_string(),
            elements: std::collections::BTreeMap::new(),
            dict_keys: std::collections::BTreeMap::new(),
            bindings: bindings
                .iter()
                .map(|(parameter, value)| {
                    (
                        (*parameter).to_string(),
                        Binding {
                            value: (*value).to_string(),
                            from_default: false,
                        },
                    )
                })
                .collect(),
        }
    }

    /// #15292: parameters of a multi-line `def` header (`max_age: int | None =
    /// None,`) are not body rebindings, while a real rebinding in the body is.
    #[test]
    fn multiline_signature_parameters_are_not_rebinding() -> Result<(), String> {
        let header = "def quote(\n    self,\n    total: int | None = None,\n    rate: float = 1.0,\n) -> int:\n";
        let clean = format!("{header}    age = self.now() - 1\n    return age > total\n");
        let owner = quote_owner(&clean)?;
        assert!(!name_rebound_in_owner(&clean, &owner, "total"));
        assert!(!name_rebound_in_owner(&clean, &owner, "rate"));
        // The body binding of a local is still read, and so is a body rebinding
        // of a header parameter.
        assert!(name_rebound_in_owner(&clean, &owner, "age"));
        let rebound = format!("{header}    total = total or 0\n    return total > 1\n");
        let owner = quote_owner(&rebound)?;
        assert!(name_rebound_in_owner(&rebound, &owner, "total"));
        // A single-line header with a default keeps reading as before.
        let single = "def quote(total=5):\n    return total > 1\n";
        let owner = quote_owner(single)?;
        assert!(!name_rebound_in_owner(single, &owner, "total"));
        // Brackets, `#` and an escaped quote inside string defaults, a
        // decorator and `async` keep the header end, and a body rebinding
        // after such a header is still read.
        let quoted = "@cached\nasync def quote(\n    sep: str = \"(#\\\"\",\n    total: int = 0,\n) -> dict[str, int]:\n    return total > 1\n";
        let owner = quote_owner(quoted)?;
        assert!(!name_rebound_in_owner(quoted, &owner, "sep"));
        assert!(!name_rebound_in_owner(quoted, &owner, "total"));
        let rebound = format!("{quoted}    total = 1\n");
        let owner = quote_owner(&rebound)?;
        assert!(name_rebound_in_owner(&rebound, &owner, "total"));
        // A header the span search does not recognize never borrows a later
        // nested definition's span: the body rebinding before it is read.
        let tabbed = "def\tquote(total):\n    total = 10\n    def helper(\n        x,\n    ):\n        return x\n    return total > helper(1)\n";
        let owner = quote_owner(tabbed)?;
        assert!(name_rebound_in_owner(tabbed, &owner, "total"));
        // Nor a later sibling definition's span at the owner's indentation.
        let sibling = "def\tquote(total):\n    total = 10\n    return total > 1\n\n\ndef other(\n    x,\n):\n    return x\n";
        let owner = quote_owner(sibling)?;
        assert!(name_rebound_in_owner(sibling, &owner, "total"));
        Ok(())
    }

    #[test]
    fn guarding_conditions_reads_enclosing_if_arm() -> Result<(), String> {
        let source = "def quote(total):\n    if total > 1000:\n        return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n";
        let owner = quote_owner(source)?;
        let conditions = guarding_conditions(&owner, source, 3)
            .ok_or_else(|| "guarded line must yield conditions".to_string())?;
        assert_eq!(conditions, vec![(1, "total > 1000".to_string())]);
        Ok(())
    }

    #[test]
    fn guarding_conditions_walks_nested_arms_outermost_first() -> Result<(), String> {
        let source = "def quote(total):\n    if total > 0:\n        if total > 1000:\n            return round(total * 1.02, 2)\n    return round(total * 1.05, 2)\n";
        let owner = quote_owner(source)?;
        let conditions = guarding_conditions(&owner, source, 4)
            .ok_or_else(|| "nested guarded line must yield conditions".to_string())?;
        assert_eq!(
            conditions,
            vec![
                (1, "total > 0".to_string()),
                (2, "total > 1000".to_string())
            ]
        );
        Ok(())
    }

    #[test]
    fn guarding_conditions_reads_elif_arm_without_its_chain_head() -> Result<(), String> {
        // The chain head at the same indent is a sibling line for the walk:
        // the elif arm's reach is approximated by its own condition only,
        // which never excludes a row the arm would genuinely take.
        let source = "def quote(total):\n    if total > 1000:\n        return round(total * 1.02, 2)\n    elif total > 0:\n        return round(total * 1.05, 2)\n    return total\n";
        let owner = quote_owner(source)?;
        let conditions = guarding_conditions(&owner, source, 5)
            .ok_or_else(|| "elif arm line must yield conditions".to_string())?;
        assert_eq!(conditions, vec![(3, "total > 0".to_string())]);
        Ok(())
    }

    #[test]
    fn guarding_conditions_fails_open_on_else_and_unguarded_lines() -> Result<(), String> {
        let source = "def quote(total):\n    if total > 1000:\n        return round(total * 1.02, 2)\n    else:\n        return round(total * 1.05, 2)\n";
        let owner = quote_owner(source)?;
        assert!(guarding_conditions(&owner, source, 3).is_some());
        // An `else` arm is taken whenever the chain is reached, so no row can
        // ever be provably excluded.
        assert!(guarding_conditions(&owner, source, 5).is_none());
        let unguarded = "def quote(total):\n    return round(total * 1.05, 2)\n";
        let owner = quote_owner(unguarded)?;
        assert!(guarding_conditions(&owner, unguarded, 2).is_none());
        Ok(())
    }

    #[test]
    fn walk_guards_reads_the_if_elif_chain_of_an_else_arm() -> Result<(), String> {
        let source = "def quote(total):\n    if total > 1000:\n        return 1\n    elif total > 10:\n        return 2\n    else:\n        return 3\n";
        let owner = quote_owner(source)?;
        let walk =
            walk_guards(&owner, source, 7).ok_or_else(|| "else arm must be read".to_string())?;
        assert!(walk.conditions.is_empty());
        assert_eq!(
            walk.else_chains,
            vec![
                (1, "total > 1000".to_string()),
                (3, "total > 10".to_string())
            ]
        );
        Ok(())
    }

    #[test]
    fn walk_guards_never_bridges_unrelated_headers_into_a_chain() -> Result<(), String> {
        // The shapes below are not valid Python, so the chain reader is driven
        // directly with a parsed dummy owner instead of through the AST.
        let owner = quote_owner("def quote(total):\n    return total\n")?;
        let chain = |source: &str, else_index: usize| {
            let lines: Vec<&str> = source.lines().collect();
            else_chain_conditions(&lines, else_index, owner.start_line)
        };
        // Blank lines and comments between arms belong to the chain.
        let chained = "def quote(total):\n    if total > 1:\n        return 1\n\n    # note\n    elif total > 0:\n        return 2\n    else:\n        return 3\n";
        assert_eq!(
            chain(chained, 7).map(|c| c.into_iter().map(|(_, t)| t).collect::<Vec<_>>()),
            Some(vec!["total > 0".to_string(), "total > 1".to_string()])
        );
        // An unrelated same-indent statement between the head and the `else`.
        let statement = "def quote(total):\n    if total > 1:\n        return 1\n    total = 2\n    else:\n        return 3\n";
        assert_eq!(chain(statement, 4), None);
        // Header text that only appears in a comment is not a header.
        let comment = "def quote(total):\n    # if total > 1:\n    else:\n        return 3\n";
        assert_eq!(chain(comment, 2), None);
        // A header with no indented body is not a block opener.
        let no_body = "def quote(total):\n    if total > 1:\n    elif total > 0:\n        return 2\n    else:\n        return 3\n";
        assert_eq!(chain(no_body, 4), None);
        Ok(())
    }

    #[test]
    fn conditional_expressions_are_not_a_single_comparison() {
        assert!(has_boolean_operator("x > 1 if flag else 0"));
        assert!(has_boolean_operator("(x > 1) if flag else (x > 2)"));
        assert!(has_boolean_operator("x > 1 or flag"));
        assert!(!has_boolean_operator("total > 1000 and kind == 'else if'"));
        assert!(!has_boolean_operator("elsewhere > 1 and iffy < 2"));
    }

    #[test]
    fn walk_guards_fails_open_on_loop_else() -> Result<(), String> {
        let source = "def quote(xs):\n    for x in xs:\n        if x > 1000:\n            return 1\n    else:\n        return 3\n";
        let owner = quote_owner(source)?;
        assert!(walk_guards(&owner, source, 6).is_none());
        Ok(())
    }

    #[test]
    fn compare_literal_values_uses_python_scalar_semantics() {
        assert_eq!(compare_literal_values("100", "==", "100.0"), Some(true));
        assert_eq!(compare_literal_values("100", ">", "1000"), Some(false));
        assert_eq!(compare_literal_values("2000", ">", "1000"), Some(true));
        assert_eq!(compare_literal_values("1", "<=", "1.0"), Some(true));
        assert_eq!(compare_literal_values("\"a\"", "==", "\"a\""), Some(true));
        assert_eq!(compare_literal_values("1", "!=", "2"), Some(true));
        // A number against a string is unreadable, which fails open.
        assert_eq!(compare_literal_values("100", ">", "\"a\""), None);
        assert_eq!(compare_literal_values("\"a\"", "<", "\"b\""), None);
    }

    #[test]
    fn compare_literal_values_fails_open_on_undecoded_literals() {
        // Hex / escaped text compares on its source, not its value (#9919).
        assert_eq!(compare_literal_values("0x10", "==", "16"), None);
        assert_eq!(compare_literal_values("16", "!=", "0x10"), None);
        assert_eq!(compare_literal_values("0x10", "==", "0x10"), None);
        assert_eq!(compare_literal_values("1e3", "==", "1000"), None);
        assert_eq!(compare_literal_values("\"\\x41\"", "==", "\"A\""), None);
        assert_eq!(compare_literal_values("\"A\"", "!=", "'\\x41'"), None);
        // Prefixed strings are not plain strings.
        for prefixed in ["r\"A\"", "b\"A\"", "f\"A\""] {
            assert_eq!(compare_literal_values(prefixed, "==", "\"A\""), None);
        }
        assert_eq!(compare_literal_values("1000", "==", "1000.0"), Some(true));
        // Plain decimals and plain strings still evaluate.
        assert_eq!(compare_literal_values("16", "==", "16.0"), Some(true));
        assert_eq!(compare_literal_values("\"A\"", "==", "'A'"), Some(true));
        assert_eq!(compare_literal_values("\"A\"", "==", "\"B\""), Some(false));
        assert_eq!(compare_literal_values("None", "!=", "0"), Some(true));
        assert_eq!(compare_literal_values("0", "!=", "None"), Some(true));
        assert_eq!(compare_literal_values("None", "==", "0"), Some(false));
        assert_eq!(compare_literal_values("None", "==", "None"), Some(true));
        // Ordering still refuses to compare across kinds.
        assert_eq!(compare_literal_values("None", "<", "0"), None);
        // The shared boundary equality keeps the pair unknown.
        assert_eq!(literals_equal("None", "0"), None);
    }

    #[test]
    fn walks_fail_open_on_a_header_that_opens_a_multiline_string() -> Result<(), String> {
        let owner = quote_owner("def quote(total):\n    return total\n")?;
        // for/else after an `if`: the `for` header line is masked string text.
        let source = "def quote(total):\n    if total > 1:\n        y = 1\n    for s in (\"\"\"\na\"\"\", \"b\"):\n        pass\n    else:\n        return 3\n";
        let lines: Vec<&str> = source.lines().collect();
        assert_eq!(else_chain_conditions(&lines, 6, owner.start_line), None);
        // Line 8 is the `return 3` inside the loop's `else`; line 7 is the
        // `else:` itself.
        assert!(walk_guards(&owner, source, 8).is_none());
        // Control: a plain `if`/`else` chain is still read.
        let plain =
            "def quote(total):\n    if total > 1:\n        return 1\n    else:\n        return 3\n";
        let lines: Vec<&str> = plain.lines().collect();
        assert!(else_chain_conditions(&lines, 3, owner.start_line).is_some());
        // A loop body under a string-opening header is not under the `if`.
        let body = "def quote(total):\n    if total > 1:\n        return 1\n    for s in (\"\"\"\na\"\"\", \"b\"):\n        return 2\n";
        assert!(walk_guards(&owner, body, 6).is_none());
        // Every block keyword that can open a string on its header fails open.
        for header in [
            "while x and ",
            "if x == ",
            "elif x == ",
            "async for s in ",
            "async with ",
            "match ",
            "case ",
        ] {
            let source = format!(
                "def quote(total):\n    if total > 1:\n        return 1\n    {header}(\"\"\"\na\"\"\"):\n        return 2\n"
            );
            assert!(walk_guards(&owner, &source, 6).is_none(), "{header}");
        }
        // Control: a docstring continuation line that merely starts with a
        // block keyword begins inside the string and does not fail open.
        let docstring = "def quote(total):\n    if total > 1:\n        \"\"\"\n    for each item\n        \"\"\"\n        return 1\n";
        let walk = walk_guards(&owner, docstring, 6)
            .ok_or_else(|| "docstring text must not fail the walk open".to_string())?;
        assert_eq!(walk.conditions, vec![(1, "total > 1".to_string())]);
        Ok(())
    }

    #[test]
    fn compare_literal_values_equates_bool_like_python() {
        // Python compares `True == 1` and `False == 0`; boundary and guard
        // paths share [`literals_equal`] for that semantics.
        assert_eq!(compare_literal_values("True", "==", "1"), Some(true));
        assert_eq!(compare_literal_values("1", "==", "True"), Some(true));
        assert_eq!(compare_literal_values("False", "==", "0"), Some(true));
        assert_eq!(compare_literal_values("2", "==", "True"), Some(false));
        assert_eq!(compare_literal_values("True", "!=", "1"), Some(false));
        assert_eq!(compare_literal_values("True", "==", "False"), Some(false));
    }

    #[test]
    fn keyword_outside_quotes_respects_word_boundaries() {
        assert!(keyword_outside_quotes("total > 1000 or force", "or"));
        assert!(keyword_outside_quotes("not total > 1000", "not"));
        assert!(!keyword_outside_quotes("notary > 100", "not"));
        assert!(!keyword_outside_quotes("total > \"or\"", "or"));
        assert!(!keyword_outside_quotes("force_flag > 0", "or"));
    }

    #[test]
    fn condition_holds_fails_open_on_or_guard() {
        // `total > 1000 or force` is entered through `force` alone; reading
        // only the comparison would exclude a row that entered the arm.
        let source = "def quote(total, force):\n    if total > 1000 or force:\n        return 42\n";
        let row = test_row(&[("total", "100.0"), ("force", "True")]);
        assert_eq!(
            condition_holds("total > 1000 or force", 1, &row, &[], source, 0),
            None
        );
    }

    #[test]
    fn condition_holds_fails_open_on_not_guard() {
        // `not total > 1000` reverses the comparison; a row the comparison
        // fails enters the arm, so the raw comparison must not exclude it.
        let source = "def quote(total):\n    if not total > 1000:\n        return 42\n";
        let row = test_row(&[("total", "2000.0")]);
        assert_ne!(
            condition_holds("not total > 1000", 1, &row, &[], source, 0),
            Some(false)
        );
    }

    #[test]
    fn condition_holds_still_excludes_simple_false_comparison() {
        let source = "def quote(total):\n    if total > 1000:\n        return 42\n";
        let row = test_row(&[("total", "100.0")]);
        assert_eq!(
            condition_holds("total > 1000", 1, &row, &[], source, 0),
            Some(false)
        );
    }

    #[test]
    fn eval_comparison_fails_open_on_rebound_parameter() {
        // `total = 2000` between the header and the guard means the guard
        // reads 2000 regardless of the call binding, so the binding cannot
        // exclude the row.
        let source =
            "def quote(total):\n    total = 2000\n    if total > 1000:\n        return 42\n";
        let row = test_row(&[("total", "100.0")]);
        assert_eq!(
            eval_comparison("total > 1000", 2, &row, &[], source, 0),
            None
        );
        // Without the rebinding the same binding honestly excludes the row.
        let plain = "def quote(total):\n    if total > 1000:\n        return 42\n";
        assert_eq!(
            eval_comparison("total > 1000", 1, &row, &[], plain, 0),
            Some(false)
        );
    }

    #[test]
    fn condition_holds_fails_open_on_or_after_a_false_conjunct() {
        // #7874: `total > 1000 and ready or force` parses as
        // `(total > 1000 and ready) or force`. The whole-condition boolean
        // check must run before any conjunct is evaluated, so the first
        // conjunct returning false cannot exclude a row that enters through
        // `force`.
        let source = "def quote(total, force, ready):\n    if total > 1000 and ready or force:\n        return 42\n";
        let row = test_row(&[("total", "100.0"), ("force", "True"), ("ready", "False")]);
        assert_eq!(
            condition_holds("total > 1000 and ready or force", 1, &row, &[], source, 0),
            None
        );
    }

    #[test]
    fn condition_holds_fails_open_on_leading_or_operand_order() {
        // The reversed operand order names `force` first; it is the same
        // whole-condition `or` and must fail open the same way (#7874).
        let source = "def quote(total, force, ready):\n    if force or total > 1000 and ready:\n        return 42\n";
        let row = test_row(&[("total", "100.0"), ("force", "True"), ("ready", "False")]);
        assert_eq!(
            condition_holds("force or total > 1000 and ready", 1, &row, &[], source, 0),
            None
        );
    }

    #[test]
    fn condition_holds_reads_a_false_conjunct_past_an_unreadable_one() {
        // #11889: `A and B` is false whenever either side is, so an unreadable
        // conjunct hides neither a false one before it nor after it; a true
        // comparison beside an unreadable one stays undecided.
        let source =
            "def quote(total, force):\n    if force and total > 1000:\n        return 42\n";
        let small = test_row(&[("total", "5")]);
        let large = test_row(&[("total", "2000")]);
        for condition in ["force and total > 1000", "total > 1000 and force"] {
            assert_eq!(
                condition_holds(condition, 1, &small, &[], source, 0),
                Some(false),
                "{condition}"
            );
            assert_eq!(
                condition_holds(condition, 1, &large, &[], source, 0),
                None,
                "{condition}"
            );
        }
    }

    #[test]
    fn condition_holds_confirms_simple_true_comparison() {
        // The passing sibling of the #7874 controls: a plain true guard
        // still holds, so a discriminating row keeps its credit.
        let source = "def quote(total):\n    if total > 1000:\n        return 42\n";
        let row = test_row(&[("total", "2000.0")]);
        assert_eq!(
            condition_holds("total > 1000", 1, &row, &[], source, 0),
            Some(true)
        );
    }

    #[test]
    fn eval_comparison_fails_open_on_multi_character_augmented_rebinding() {
        // #7874: `**=`, `//=`, shifts and bitwise augmented assignments
        // rebind the parameter exactly like `+=`, so the call binding cannot
        // exclude the row.
        for assignment in [
            "total **= 2",
            "total //= 2",
            "total >>= 1",
            "total <<= 1",
            "total |= 1",
            "total &= 1",
            "total ^= 1",
        ] {
            let source = format!(
                "def quote(total):\n    {assignment}\n    if total > 1000:\n        return 42\n"
            );
            let row = test_row(&[("total", "100.0")]);
            assert_eq!(
                eval_comparison("total > 1000", 2, &row, &[], &source, 0),
                None,
                "{assignment} must fail open"
            );
        }
    }

    #[test]
    fn eval_comparison_fails_open_on_tuple_rebinding() {
        // #7874: `total, other = 2000, 0` rebinds `total` through a
        // destructuring target.
        let source = "def quote(total):\n    total, other = 2000, 0\n    if total > 1000:\n        return 42\n";
        let row = test_row(&[("total", "100.0")]);
        assert_eq!(
            eval_comparison("total > 1000", 2, &row, &[], source, 0),
            None
        );
    }

    /// #15292: the guard-side scan starts below a multi-line `def` header, so
    /// its annotated defaults are not rebindings, while body rebindings and
    /// headers the span search does not recognize keep the refusal.
    #[test]
    fn rebound_scan_starts_below_a_multi_line_header() {
        let header = "def quote(\n    self,\n    total: int | None = None,\n    rate: float = 1.0,\n) -> int:\n";
        let clean = format!("{header}    if total > 1000:\n        return 42\n");
        assert!(!parameter_rebound_before(&clean, 1, 5, "total"));
        assert!(!parameter_rebound_before(&clean, 1, 5, "rate"));
        let rebound =
            format!("{header}    total = total or 0\n    if total > 1000:\n        return 42\n");
        assert!(parameter_rebound_before(&rebound, 1, 6, "total"));
        assert!(!parameter_rebound_before(&rebound, 1, 6, "rate"));
        // A decorator, `async` and brackets inside a string default keep the
        // header end.
        let quoted = "@cached\nasync def quote(\n    sep: str = \"(#\\\"\",\n    total: int = 0,\n) -> int:\n    if total > 1000:\n        return 42\n";
        assert!(!parameter_rebound_before(quoted, 1, 5, "total"));
        assert!(!parameter_rebound_before(quoted, 1, 5, "sep"));
        // An unrecognized header never borrows a later nested definition's
        // span: the rebinding above that definition is still read.
        let tabbed = "def\tquote(total):\n    total = 10\n    def helper(\n        x,\n    ):\n        return x\n    if total > 1000:\n        return 42\n";
        assert!(parameter_rebound_before(tabbed, 1, 6, "total"));
        // The last target of a parenthesized or bracketed tuple is a
        // rebinding; a parenthesized read in a comparison is not.
        for target in ["(_, total) = (0, 2000)", "[_, total] = [0, 2000]"] {
            let unpacked =
                format!("{header}    {target}\n    if total > 1000:\n        return 42\n");
            assert!(
                parameter_rebound_before(&unpacked, 1, 6, "total"),
                "{target}"
            );
        }
        let grouped = format!(
            "{header}    seen = (total) == 2000\n    if total > 1000:\n        return 42\n"
        );
        assert!(!parameter_rebound_before(&grouped, 1, 6, "total"));
        // A loop above the guard still widens the scan to the whole owner.
        let looped = format!(
            "{header}    for step in range(3):\n        if total > 1000:\n            return 42\n        total = step\n"
        );
        assert!(parameter_rebound_before(&looped, 1, 6, "total"));
        assert!(!parameter_rebound_before(&looped, 1, 6, "rate"));
    }

    #[test]
    fn rebound_scan_keeps_comparison_lines_readable() {
        // Negative controls for the conservative scan: comparisons and
        // unrelated assignments never rebind the parameter.
        let source = "def quote(total):\n    seen = total != 2000\n    if total > 1000:\n        return 42\n";
        let row = test_row(&[("total", "100.0")]);
        assert_eq!(
            eval_comparison("total > 1000", 2, &row, &[], source, 0),
            Some(false)
        );
        // A destructuring comparison (`==`) is not an assignment either.
        let tuple_compare = "def quote(total, other):\n    if total > 1000:\n        return 42\n";
        assert_eq!(
            eval_comparison("total > 1000", 1, &row, &[], tuple_compare, 0),
            Some(false)
        );
    }

    #[test]
    fn compare_literal_values_orders_large_integers_exactly() {
        // #7874: integers beyond 2^53 keep exact Python ordering instead of
        // collapsing to the same f64.
        assert_eq!(
            compare_literal_values("9007199254740993", ">", "9007199254740992"),
            Some(true)
        );
        assert_eq!(
            compare_literal_values("9007199254740992", "<", "9007199254740993"),
            Some(true)
        );
        assert_eq!(
            compare_literal_values("9007199254740992", ">=", "9007199254740992"),
            Some(true)
        );
        // Float literals round at parse time in Python too: both become
        // 9007199254740992.0, so the f64 path keeps them unordered.
        assert_eq!(
            compare_literal_values("9007199254740993.0", ">", "9007199254740992.0"),
            Some(false)
        );
        // Mixed integer/float forms still order by value.
        assert_eq!(compare_literal_values("100", ">", "99.5"), Some(true));
    }

    #[test]
    fn rebinding_scan_finds_parameter_later_on_the_line() {
        // The parameter is an assignment target even when it is not the
        // first token: reversed destructuring, parenthesized/bracketed
        // targets, chained assignments, and the walrus operator all rebind
        // it before the guard reads it.
        let row = test_row(&[("total", "100.0")]);
        for assignment in [
            "other, total = 2000, 0",
            "(total, other) = (2000, 0)",
            "[total, other] = [2000, 0]",
            "other = total = 2000",
            "x = (total := 2000)",
        ] {
            let source = format!(
                "def quote(total):\n    {assignment}\n    if total > 1000:\n        return 42\n"
            );
            assert_eq!(
                eval_comparison("total > 1000", 2, &row, &[], &source, 0),
                None,
                "{assignment} must fail open"
            );
        }
    }

    #[test]
    fn rebinding_after_guard_inside_loop_fails_open() {
        // A rebinding later in the loop body changes what the guard reads
        // on the next iteration; linear scanning cannot prove execution
        // order there, so the whole owner is scanned and the row stays.
        let source = "def quote(total):\n    for _ in range(3):\n        if total > 1000:\n            return 42\n        total *= 20\n";
        let row = test_row(&[("total", "100.0")]);
        assert_eq!(
            eval_comparison("total > 1000", 2, &row, &[], source, 0),
            None
        );
    }

    #[test]
    fn eval_comparison_fails_open_on_parenthesized_loop_target() {
        // A parenthesized tuple loop target (`for (other, total) in ..`)
        // binds `total` before the guard runs; the closing parenthesis and
        // a star-prefixed target must not hide the rebinding from the scan.
        let row = test_row(&[("total", "100.0")]);
        for header in [
            "    for (other, total) in [(0, 2000)]:",
            "    for other, *total in [(0, 2000)]:",
        ] {
            let source = format!(
                "def quote(total):\n{header}\n        if total > 1000:\n            return 42\n"
            );
            assert_eq!(
                eval_comparison("total > 1000", 2, &row, &[], &source, 0),
                None,
                "{header} must fail open"
            );
        }
    }

    #[test]
    fn rebinding_scan_keeps_reads_and_attributes_readable() {
        // Reading the parameter, comparisons, and attribute access on a
        // same-named field never rebind the parameter.
        let row = test_row(&[("total", "100.0")]);
        let read =
            "def quote(total):\n    other = total + 1\n    if total > 1000:\n        return 42\n";
        assert_eq!(
            eval_comparison("total > 1000", 2, &row, &[], read, 0),
            Some(false)
        );
        let compare =
            "def quote(total):\n    total == 2000\n    if total > 1000:\n        return 42\n";
        assert_eq!(
            eval_comparison("total > 1000", 2, &row, &[], compare, 0),
            Some(false)
        );
    }
}
