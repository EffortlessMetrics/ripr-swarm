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

#[cfg(test)]
mod earlier_exit_tests;
mod earlier_exits;
#[cfg(test)]
mod issue_22075_tests;

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{
    CallRow, canonical_decimal, literals_equal, resolve_operand, simple_comparison_operands,
    strong_owner_call_rows_expanding_loops, unrebound_constants, weaker_owner_call_rows,
};
use super::discriminators::python_string_literal_value;
use super::module_constants::PythonModuleConstant;
use super::related_tests::PythonRelatedCandidate;
use crate::{domain::ValueContext, value_origins::LocatedValueFact as ValueFact};
use earlier_exits::{EarlierExit, earlier_exits};
use std::collections::HashMap;

/// How the reason starts when an earlier arm takes observed inputs (#20271).
pub(super) const KEPT_OFF_REASON: &str =
    "every strong related test input is kept off the changed line";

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
    /// The changed line sits in a clause no input can run (an `else` behind
    /// a `try` body that always returns), so no test input is missing.
    pub(super) no_input_runs: bool,
    /// A related call was set aside because it raises before the changed line
    /// (`raising_calls.rs`, #21846).
    pub(super) some_call_raises: bool,
}

impl GuardedArmGap {
    /// No input is shown to get past an earlier exit, and no concrete input
    /// can be named that would (#20142).
    pub(super) fn passage_not_established(&self) -> bool {
        self.discriminator.is_empty() && !self.no_input_runs && !self.way_in_not_named()
    }

    /// Every observed input is kept off the line, and what an input must meet
    /// to run it is more than ripr can spell (#20271).
    pub(super) fn way_in_not_named(&self) -> bool {
        self.discriminator.is_empty() && self.reason.starts_with(KEPT_OFF_REASON)
    }
}

/// Evidence that a changed line sits inside guarding arm(s) no strong
/// related call enters. Returns `None` when the line is unguarded, when any
/// observed input may enter the arm, or when static evidence cannot read the
/// enclosing structure — every one keeps the caller's existing verdict.
/// A call that raises above the line counts as one that may enter.
pub(super) fn python_guarded_arm_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    arm_gap_beside_raising_calls(
        owner,
        owner_source,
        changed_line,
        related_candidates,
        focus,
        &|| false,
    )
}

/// [`python_guarded_arm_gap`] with the calls that raise above the line set
/// aside (`raising_calls.rs`). `every_path_is_read` answers whether the rows
/// hold every input the tests give the owner; it is asked only before a
/// raising call is set aside.
pub(super) fn arm_gap_beside_raising_calls(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    every_path_is_read: &dyn Fn() -> bool,
) -> Option<GuardedArmGap> {
    guarded_arm_gap(
        owner,
        owner_source,
        changed_line,
        related_candidates,
        focus,
        every_path_is_read,
        ArmReading::default(),
    )
}

/// [`python_guarded_arm_gap`] for one test, whatever the strength of its
/// assertions (#21981). `None` too when one of its calls cannot be read, or may
/// get past an earlier exit.
pub(super) fn one_test_guarded_arm_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    candidate: &PythonRelatedCandidate<'_>,
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    let candidates = std::slice::from_ref(candidate);
    let constants = unrebound_constants(owner, candidates);
    let rows = super::boundary::owner_call_rows_for_candidate(owner, &constants, candidate)?;
    guarded_arm_gap(
        owner,
        owner_source,
        changed_line,
        candidates,
        focus,
        &|| false,
        ArmReading {
            old_side_parameters: None,
            read_rows: Some(rows),
        },
    )
    .filter(|gap| !gap.passage_not_established())
}

/// An operand can explain what the inputs do *at* the chain, even when a
/// preceding exit may intercept some of them (#22311). Only qualify the
/// wording here. Only the guarded-arm gap can establish that all inputs miss.
pub(super) fn earlier_exit_may_intercept(
    owner: &PythonOwner,
    source: &str,
    line: usize,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> bool {
    let exits = earlier_exits(owner, source, line);
    if exits.conditional.is_empty() {
        return false;
    }
    let constants = unrebound_constants(owner, candidates);
    let (rows, gaps) = strong_owner_call_rows_expanding_loops(owner, &constants, candidates, focus);
    gaps || rows.is_empty()
        || rows.iter().any(|row| {
            exits
                .conditional
                .iter()
                .any(|exit| exit.leaves(owner, row, &constants, source) != Some(false))
        })
}

/// A repairable branch skipped by every directly observed call, regardless of
/// what those calls assert. Only a plain guarded raise or an already established
/// numeric fallback edit can introduce this input-first diagnosis (#10705).
pub(super) struct MissingBranchInput {
    pub(super) input: String,
    pub(super) reason: String,
}

pub(super) fn missing_branch_input(
    owner: &PythonOwner,
    source: &str,
    line: usize,
    change: (&str, &str),
    fallback: Option<&super::call_variant::PythonCallVariantEvidence>,
    candidates: &[PythonRelatedCandidate<'_>],
    run: super::constant_arithmetic::RunOwnersAndTests<'_>,
) -> Option<MissingBranchInput> {
    use rustpython_parser::Tok;
    let (old, changed) = change;
    let (guard_line, condition, input, reason) = if let Some(variant) = fallback {
        // A falsey argument separates the versions only if the numeric
        // defaults differ in value. A spelling edit such as 1_0 to 10
        // alone cannot make the argument a repair target.
        if !changed.trim_start().starts_with("return ")
            || !super::constant_arithmetic::runs_on_every_call(source, owner, line)
        {
            return None;
        }
        let numeric_fallback = |text: &str| {
            let tokens = super::call_variant::spellings(text)?;
            let [
                (Tok::Name { name }, _),
                (Tok::Or, _),
                (Tok::Int { .. } | Tok::Float { .. }, value),
            ] = tokens.as_slice()
            else {
                return None;
            };
            Some((name.clone(), super::boundary::literal_value(value)?))
        };
        let (old_name, old_value) = numeric_fallback(&variant.old_call)?;
        let (name, new_value) = numeric_fallback(&variant.new_call)?;
        if old_name != name || literals_equal(&old_value, &new_value) != Some(false) {
            return None;
        }
        (
            line.checked_sub(1)?,
            format!("not {name}"),
            format!("a falsey `{name}` such as `0`"),
            format!(
                "Every observed call to `{}` passes a truthy `{name}`, so none takes the changed fallback.",
                owner.name
            ),
        )
    } else {
        let (old_type, old_message) = super::message_pin::single_raise_message(old)?;
        let (new_type, new_message) = super::message_pin::single_raise_message(changed)?;
        if old_type != new_type || old_message == new_message {
            return None;
        }
        let conditions = entered_if_conditions(owner, source, line, false)?;
        let [(guard_line, condition)] = conditions.as_slice() else {
            return None;
        };
        // Name an input a caller can actually supply. A guard such as
        // `b == 0 and b == 1` also rejects every observed call.
        let tokens = super::call_variant::spellings(condition)?;
        let (parameter, value) = match tokens.as_slice() {
            [(Tok::Name { name }, _), (Tok::EqEqual, _), (_, value)]
            | [(_, value), (Tok::EqEqual, _), (Tok::Name { name }, _)] => (name, value),
            _ => return None,
        };
        if super::boundary::literal_value(value).is_none()
            || !owner.parameters.iter().any(|p| p.name == *parameter)
            || !owner.term_facts.is_stable_parameter(parameter)
            || !super::constant_arithmetic::runs_on_every_call(source, owner, guard_line + 1)
        {
            return None;
        }
        (
            *guard_line,
            condition.clone(),
            format!("an input where `{condition}`"),
            format!(
                "No observed call to `{}` takes the changed exception branch (`{condition}`).",
                owner.name
            ),
        )
    };
    let constants = unrebound_constants(owner, candidates);
    let mut saw_call = false;
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        for row in super::boundary::owner_call_rows_for_candidate(owner, &constants, candidate)? {
            if super::guard_atoms::guard_condition_holds(
                owner, &condition, guard_line, &row, &constants, source,
            ) != Some(false)
            {
                return None;
            }
            saw_call = true;
        }
    }
    // Unknown helper, recursive, indirect or fixture paths may supply another input.
    (saw_call
        && !owner.term_facts.calls_own_name()
        && super::constant_arithmetic::owner_paths_enumerated(owner, Some(source), candidates, run))
    .then_some(MissingBranchInput { input, reason })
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
    every_path_is_read: &dyn Fn() -> bool,
    parameters: &[String],
) -> Option<GuardedArmGap> {
    guarded_arm_gap(
        owner,
        owner_source,
        changed_line,
        related_candidates,
        focus,
        every_path_is_read,
        ArmReading {
            old_side_parameters: Some(parameters),
            read_rows: None,
        },
    )
}

/// What a caller of [`guarded_arm_gap`] already settled about the reading.
#[derive(Default)]
struct ArmReading<'a> {
    /// The parameters a condition may name, when the line is an old one.
    old_side_parameters: Option<&'a [String]>,
    /// Call rows read by the caller, in place of the strong candidates' ones.
    read_rows: Option<Vec<CallRow>>,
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

fn raises_at_a_condition_row(
    row: &CallRow,
    readable_guards: &[(usize, String)],
    exits: &[EarlierExit],
    readable_chains: &[(usize, String)],
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    owner_source: &str,
) -> bool {
    let raises_at = |(line, condition): &(usize, String), first: bool| {
        condition_raises(
            condition,
            *line,
            row,
            constants,
            owner_source,
            owner.start_line,
            first,
        )
    };
    readable_guards.iter().any(|guard| raises_at(guard, false))
        || exits
            .iter()
            .filter_map(EarlierExit::tested_condition)
            .chain(readable_chains.iter().cloned())
            .any(|exit| raises_at(&exit, true))
}

fn row_shown_to_pass_exit(
    exits: &[EarlierExit],
    target: &EarlierExit,
    owner: &PythonOwner,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
) -> bool {
    for exit in exits {
        if exit.line == target.line {
            return exit.leaves(owner, row, constants, owner_source) == Some(false);
        }
        match exit.leaves(owner, row, constants, owner_source) {
            Some(true) => return false,
            Some(false) => continue,
            None => return false,
        }
    }
    false
}

fn raising_clause(sites: &[(std::path::PathBuf, usize)]) -> String {
    if sites.is_empty() {
        return String::new();
    }
    if sites.len() == 1 {
        let (_, line) = &sites[0];
        return format!(
            "; the related call on test line {line} raises before the changed line runs"
        );
    }
    let line = sites[0].1;
    if sites.iter().all(|(_, listed)| *listed == line) {
        let files = sites
            .iter()
            .map(|(file, _)| file.display().to_string())
            .collect::<Vec<_>>()
            .join(" and ");
        return format!(
            "; the related calls on test line {line} in {files} raise before the changed line runs"
        );
    }
    let listed = sites
        .iter()
        .map(|(file, line)| {
            if sites.iter().filter(|(_, other)| other == line).count() > 1 {
                format!("{line} in {}", file.display())
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("; the related calls on test lines {listed} raise before the changed line runs")
}

fn guarded_arm_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    every_path_is_read: &dyn Fn() -> bool,
    reading: ArmReading<'_>,
) -> Option<GuardedArmGap> {
    let ArmReading {
        old_side_parameters,
        read_rows,
    } = reading;
    let GuardWalk {
        conditions,
        else_chains,
        changes_elif,
    } = walk_guards(owner, owner_source, changed_line).unwrap_or_default();
    let exits = earlier_exits(owner, owner_source, changed_line);
    if let Some((keyword, line)) = exits.always {
        // Nothing the tests pass can matter: the line is never reached.
        return Some(GuardedArmGap {
            discriminator: String::new(),
            observed_values: Vec::new(),
            reason: format!(
                "the `{keyword}` statement on line {line} leaves the owner on every input before the changed line"
            ),
            chained_receiver: false,
            no_input_runs: true,
            some_call_raises: false,
        });
    }
    let mut exits: Vec<EarlierExit> = exits
        .conditional
        .into_iter()
        .filter(|exit| {
            old_side_parameters.is_none_or(|parameters| exit.reads_only_parameters(parameters))
        })
        .collect();
    if conditions.is_empty() && exits.is_empty() && else_chains.is_empty() {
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
    // `p in COLORS` on a module tuple constant reads as the display it
    // names (`membership_constant.rs`); any other condition is unchanged.
    let spelled = |list: Vec<(usize, String)>| -> Vec<(usize, String)> {
        list.into_iter()
            .map(|(line, condition)| {
                let condition = super::membership_constant::spell_module_tuples(
                    &condition,
                    line,
                    owner,
                    owner_source,
                    related_candidates,
                );
                (line, condition)
            })
            .collect()
    };
    let readable_guards = spelled(readable_guards);
    for exit in &mut exits {
        exit.map_condition(|condition, line| {
            super::membership_constant::spell_module_tuples(
                condition,
                line,
                owner,
                owner_source,
                related_candidates,
            )
        });
    }
    let readable_chains = spelled(readable_whole(&else_chains));
    let constants = unrebound_constants(owner, related_candidates);
    let (mut rows, gaps) = match read_rows {
        Some(rows) => (rows, false),
        None => {
            strong_owner_call_rows_expanding_loops(owner, &constants, related_candidates, focus)
        }
    };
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
    let holds = |(condition_line, condition): &(usize, String), row: &CallRow| {
        super::guard_atoms::guard_condition_holds(
            owner,
            condition,
            *condition_line,
            row,
            &constants,
            owner_source,
        )
    };
    let fails_a_guard = |row: &CallRow| {
        readable_guards
            .iter()
            .any(|guard| holds(guard, row) == Some(false))
    };
    let exit_raises = |exit: &EarlierExit, row: &CallRow| {
        exit.tested_condition().is_some_and(|(line, condition)| {
            condition_raises(
                &condition,
                line,
                row,
                &constants,
                owner_source,
                owner.start_line,
                true,
            )
        })
    };
    // A row that satisfies an earlier `if X: return ...` leaves the owner
    // before the changed line, so the line never runs for it.
    let leaves =
        |exit: &EarlierExit, row: &CallRow| exit.leaves(owner, row, &constants, owner_source);
    let exits_early = |row: &CallRow| {
        for exit in &exits {
            match leaves(exit, row) {
                Some(true) => return true,
                Some(false) => continue,
                None if exit_raises(exit, row) => return true,
                None => continue,
            }
        }
        false
    };
    // A row that satisfies any condition of the `if`/`elif` chain owning an
    // `else` arm takes an earlier arm, so the `else` arm holding the changed
    // line never runs for it (#9184).
    let takes_chain_arm = |row: &CallRow| {
        readable_chains
            .iter()
            .any(|chain| holds(chain, row) == Some(true))
    };
    let excluded = |row: &CallRow| fails_a_guard(row) || exits_early(row) || takes_chain_arm(row);
    // Not shown to get past a loop or `match` exit (#20142).
    let unproven = |row: &CallRow| {
        exits.iter().any(|exit| match leaves(exit, row) {
            Some(_) => false,
            None if exit_raises(exit, row) => false,
            None => exit.needs_proof_of_passage(),
        })
    };
    let mut raising_sites: Vec<(std::path::PathBuf, usize)> = Vec::new();
    let expected_raises = (!super::raising_calls::is_wrapped(owner))
        .then(|| super::raising_calls::ExpectedRaises::read(owner, related_candidates))
        .flatten();
    let raises_before_changed = |row: &CallRow| {
        expected_raises.as_ref().is_some_and(|expected| {
            expected.contains(row)
                && raises_at_a_condition_row(
                    row,
                    &readable_guards,
                    &exits,
                    &readable_chains,
                    owner,
                    &constants,
                    owner_source,
                )
        })
    };
    let raises = |row: &CallRow| raises_before_changed(row);
    // A raising row can also satisfy an early exit; set it aside whenever only
    // non-raising rows remain excluded (`raising_calls.rs`, #21846, #22075).
    let should_partition_raising = expected_raises.is_some()
        && rows.iter().any(raises)
        && rows.iter().filter(|row| !raises(row)).all(excluded);
    // Whether every excluded row is shown to leave; otherwise some row is
    // only not shown to get past a loop or `match` exit.
    let mut every_exit_shown = rows.iter().all(excluded);
    if (!every_exit_shown && !rows.iter().all(|row| excluded(row) || unproven(row)))
        || should_partition_raising
    {
        // A call that raises before the changed line runs it no more than one
        // that leaves a guard untaken (`raising_calls.rs`, #21846). Such calls
        // are set aside when each call that remains is shown to leave.
        expected_raises.as_ref()?;
        let (kept, raising): (Vec<CallRow>, Vec<CallRow>) =
            rows.into_iter().partition(|row| !raises(row));
        // The raising call hid any path to the owner that no row shows (a
        // helper, an alias), so none may be left to enter the arm unseen.
        // A test with a weaker assertion may enter the arm too, and notice.
        let weaker = weaker_owner_call_rows(owner, &constants, related_candidates, focus)?;
        if kept.is_empty()
            || !kept.iter().all(excluded)
            || !weaker.iter().all(|row| excluded(row) || raises(row))
            || !every_path_is_read()
        {
            return None;
        }
        for row in &raising {
            raising_sites.push((row.file.clone(), row.line));
        }
        raising_sites.sort_unstable();
        raising_sites.dedup();
        rows = kept;
        every_exit_shown = true;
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

    if !every_exit_shown {
        let names = exits
            .iter()
            .filter(|exit| {
                exit.needs_proof_of_passage()
                    && !rows.iter().any(|row| {
                        row_shown_to_pass_exit(&exits, exit, owner, row, &constants, owner_source)
                    })
            })
            .map(|exit| format!("`{}`", exit.header()))
            .collect::<Vec<_>>()
            .join(", ");
        if !names.is_empty() {
            return Some(GuardedArmGap {
                discriminator: String::new(),
                observed_values,
                reason: format!(
                    "no strong related test input is shown to get past the preceding early exit ({names}), which leaves the owner before the changed line"
                ),
                chained_receiver: false,
                no_input_runs: false,
                some_call_raises: false,
            });
        }
        if !rows
            .iter()
            .all(|row| excluded(row) || raises_before_changed(row))
        {
            return None;
        }
    }

    let early_exits: Vec<(usize, String)> = exits
        .iter()
        .filter_map(|exit| Some((exit.line, exit.condition()?)))
        .collect();
    // Each sentence below must be true of the rows (#17848): `grade(95)` exits
    // at `score >= 90` but satisfies `score >= 70`, `grade(10)` the reverse.
    let quoted = |list: &[(usize, String)]| {
        list.iter()
            .map(|(_, condition)| format!("`{condition}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let observed_in = |lists: &[&[(usize, String)]]| {
        let mut observed: Vec<String> = lists
            .iter()
            .flat_map(|list| list.iter())
            .flat_map(|(_, condition)| {
                condition_observed_values(condition, &rows)
                    .into_iter()
                    .map(|value| format!("{} = {value}", condition_lhs(condition)))
            })
            .collect();
        observed.sort();
        observed.dedup();
        if observed.is_empty() {
            String::new()
        } else {
            format!("; observed {}", observed.join(", "))
        }
    };
    // An exit is named when some input takes it, and a guard when some input
    // fails it. A condition no input evaluates supports neither sentence.
    let settled = |listed: &[(usize, String)], readable: &[(usize, String)], result: bool| {
        listed
            .iter()
            .filter(|(line, _)| {
                readable
                    .iter()
                    .filter(|(readable_line, _)| readable_line == line)
                    .any(|condition| rows.iter().any(|row| holds(condition, row) == Some(result)))
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    let taken_exits: Vec<(usize, String)> = early_exits
        .iter()
        .filter(|(line, _)| {
            exits
                .iter()
                .filter(|exit| exit.line == *line)
                .any(|exit| rows.iter().any(|row| leaves(exit, row) == Some(true)))
        })
        .cloned()
        .collect();
    let failed_guards = settled(&conditions, &readable_guards, false);
    let exiting_rows = rows.iter().filter(|row| exits_early(row)).count();
    let every_row_exits = exiting_rows == rows.len();
    // The calls set aside are strong inputs that no sentence below describes.
    let (each, no) = if raising_sites.is_empty() {
        ("each", "no")
    } else {
        ("each other", "no other")
    };
    let mut parts = Vec::new();
    let mut guards_named = false;
    if every_row_exits {
        parts.push(format!(
            "{each} strong related test input satisfies at least one preceding early-exit condition ({}) and exits the owner before the changed line{}",
            quoted(&taken_exits),
            observed_in(&[&taken_exits])
        ));
    } else if exiting_rows > 0 && else_chains.is_empty() {
        guards_named = true;
        parts.push(format!(
            "{each} strong related test input either satisfies a preceding early-exit condition ({}) and exits the owner before the changed line, or leaves an enclosing guard ({}) untaken{}",
            quoted(&taken_exits),
            quoted(&failed_guards),
            observed_in(&[&taken_exits, &failed_guards])
        ));
    } else if exiting_rows > 0 {
        parts.push(format!(
            "some strong related test inputs satisfy a preceding early-exit condition ({}) and exit the owner before the changed line{}",
            quoted(&taken_exits),
            observed_in(&[&taken_exits])
        ));
    }
    if !else_chains.is_empty() {
        let kept_off = if every_row_exits {
            String::new()
        } else if exiting_rows > 0 {
            ", and each other strong related test input is kept off it by this chain or an enclosing guard".to_string()
        } else {
            format!(
                ", and {each} strong related test input is kept off it by this chain or an enclosing guard"
            )
        };
        let place = if changes_elif {
            "the changed line is reached only when no earlier arm of its `if`/`elif` chain is taken"
        } else {
            "the changed line sits in the `else` arm of an `if`/`elif` chain"
        };
        let entered = if changes_elif {
            ""
        } else {
            " that is entered only when none of them hold"
        };
        parts.push(format!(
            "{place} ({}){entered}{kept_off}{}",
            quoted(&else_chains),
            observed_in(&[&else_chains])
        ));
    }
    if !guards_named {
        for (line, condition) in &failed_guards {
            let every_row_fails = rows.iter().all(|row| {
                readable_guards
                    .iter()
                    .filter(|(readable_line, _)| readable_line == line)
                    .any(|guard| holds(guard, row) == Some(false))
            });
            if !every_row_fails {
                continue;
            }
            let observed = condition_observed_values(condition, &rows);
            parts.push(format!(
                "{no} strong related test input satisfies `{condition}`{}",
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
    }
    if parts.is_empty() {
        // Every input fails some guard, but no one guard fails for all of them.
        parts.push(format!(
            "{each} strong related test input leaves an enclosing guard ({}) untaken{}",
            quoted(&failed_guards),
            observed_in(&[&failed_guards])
        ));
    }
    let raising = raising_clause(&raising_sites);
    let reason = format!(
        "{}{raising}; the changed line never executes under an observed input",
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
        no_input_runs: false,
        some_call_raises: !raising_sites.is_empty(),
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
    guarded_channel_retained(owner, owner_source, changed_line, related_candidates, focus)
        && python_line_entered_by_every_call(
            owner,
            owner_source,
            changed_line,
            related_candidates,
            focus,
        )
}

/// Whether every strong related call provably enters every plain `if` guard
/// around a changed line, without the effect-channel retention requirement of
/// [`python_guard_entered_by_every_call`]. This answers only line reach; it is
/// strict in the same way and returns `false` for unguarded, unreadable or
/// potentially intercepted control flow.
pub(super) fn python_line_entered_by_every_call(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> bool {
    let Some(conditions) = entered_if_conditions(owner, owner_source, changed_line, false) else {
        return false;
    };
    let constants = unrebound_constants(owner, related_candidates);
    // A credit on rows that enter the guard: a second run of the owner
    // takes none of those rows away (#19548).
    let (rows, gaps) = super::boundary::strong_owner_call_rows_as_written(
        owner,
        &constants,
        related_candidates,
        focus,
    );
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

/// Whether the calls that `candidate` writes on `lines` are each read to miss
/// `changed_line`: a guard around it fails, an earlier exit is taken, or an
/// earlier arm of its chain runs. A call that no row shows is the caller's to
/// rule out.
pub(super) fn python_calls_between_miss_line(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    candidate: &PythonRelatedCandidate<'_>,
    lines: std::ops::Range<usize>,
    focus: &PythonAssertionFocus,
) -> bool {
    let Some(walk) = walk_guards(owner, owner_source, changed_line) else {
        return false;
    };
    let exits = earlier_exits(owner, owner_source, changed_line);
    let candidates = std::slice::from_ref(candidate);
    let constants = unrebound_constants(owner, candidates);
    let (mut rows, gaps) =
        strong_owner_call_rows_expanding_loops(owner, &constants, candidates, focus);
    rows.retain(|row| lines.contains(&row.line));
    let holds = |(line, condition): &(usize, String), row: &CallRow| {
        super::guard_atoms::guard_condition_holds(
            owner,
            condition,
            *line,
            row,
            &constants,
            owner_source,
        )
    };
    !gaps
        && !rows.is_empty()
        && !super::raising_calls::is_wrapped(owner)
        && rows.iter().all(|row| {
            walk.conditions
                .iter()
                .any(|guard| holds(guard, row) == Some(false))
                || walk
                    .else_chains
                    .iter()
                    .any(|chain| holds(chain, row) == Some(true))
                || exits
                    .conditional
                    .iter()
                    .any(|exit| exit.leaves(owner, row, &constants, owner_source) == Some(true))
        })
}

/// Whether the calls that `candidate` writes on `lines` are read to enter
/// every plain `if` around `raise_line`. The guards are read as the exclusion
/// reader reads them (`not x`, `x is None`), so this only keeps a credit that
/// another rule would withhold; it grants none.
pub(super) fn python_calls_between_enter_line(
    owner: &PythonOwner,
    owner_source: &str,
    raise_line: usize,
    candidate: &PythonRelatedCandidate<'_>,
    lines: std::ops::Range<usize>,
    focus: &PythonAssertionFocus,
) -> bool {
    let Some(conditions) = entered_if_conditions(owner, owner_source, raise_line, true) else {
        return false;
    };
    let candidates = std::slice::from_ref(candidate);
    let constants = unrebound_constants(owner, candidates);
    let (mut rows, gaps) =
        super::boundary::strong_owner_call_rows_as_written(owner, &constants, candidates, focus);
    rows.retain(|row| lines.contains(&row.line));
    !gaps
        && !rows.is_empty()
        && rows.iter().all(|row| {
            conditions.iter().all(|(condition_line, condition)| {
                super::guard_atoms::guard_condition_holds(
                    owner,
                    condition,
                    *condition_line,
                    row,
                    &constants,
                    owner_source,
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
/// they hold. `None` for any other enclosing or preceding shape. A condition
/// that ends in a bare name is read only with `bare_tests`.
fn entered_if_conditions(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    bare_tests: bool,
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
    let ends =
        super::guard_credit::prefix_line_ends(owner, owner_source, changed_index, bare_tests)?;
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
    /// is excluded when any one is provably true (#9184). An `elif` the change
    /// edits is tested only then too, so the arms before it are here as well.
    else_chains: Vec<(usize, String)>,
    /// Whether some of `else_chains` stand before a changed `elif`.
    changes_elif: bool,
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
    let lines = super::line_index::line_index(owner_source);
    let changed_index = changed_line.checked_sub(1)?;
    if owner.start_line == 0 || changed_index >= lines.len() {
        return None;
    }
    let changed = lines.line(changed_index)?;
    if changed.trim().is_empty() {
        return None;
    }
    let mut threshold = lines.indent(changed_index)?;
    let mut conditions = Vec::new();
    let mut else_chains = Vec::new();
    let mut changes_elif = false;
    // Docstring text that reads like `else:` / `if X:` is not a branch.
    let body_start = owner_body_start(owner_source, owner);
    // A changed `elif` is tested only when no arm before it was taken:
    // `f(3)` never compares `3` in `if x > 1: ... elif x in (1, 3):`.
    if changed.trim_start().starts_with("elif ")
        && !lines.triple(changed_index)?.0
        && let Some(arms) = else_chain_conditions(&lines, changed_index, body_start)
    {
        else_chains.extend(arms);
        changes_elif = true;
    }
    for index in (body_start..changed_index).rev() {
        let (masked, starts_in_code) = lines.triple(index)?;
        let trimmed = lines.line(index)?.trim();
        let indent = lines.indent(index)?;
        // A header that opens a multi-line string cannot be read or skipped:
        // stepping over it would attach an earlier sibling's guard.
        if masked_header_opens_string(trimmed, masked, starts_in_code) && indent < threshold {
            return None;
        }
        if masked {
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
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
            if !condition.trim_end().ends_with(':') && trimmed.starts_with("elif ") {
                // A condition on several lines, which may hold the changed
                // line: only the arms before it are read.
                else_chains.extend(else_chain_conditions(&lines, index, body_start)?);
                changes_elif = true;
                threshold = indent;
                continue;
            }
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
        changes_elif,
    })
}

/// The conditions of the `if`/`elif` chain that the `else:` at `else_index`
/// closes, each with its header line index. Walks the chain's same-indent
/// sibling headers upward to the `if`; `None` when a sibling is anything
/// else (`for`/`while`/`try` `else`, or a source shape this reader does not
/// expect), which fails open.
fn else_chain_conditions(
    lines: &super::line_index::LineIndex,
    else_index: usize,
    body_start: usize,
) -> Option<Vec<(usize, String)>> {
    let else_indent = lines.indent(else_index)?;
    let mut chain = Vec::new();
    for index in (body_start..else_index).rev() {
        let trimmed = lines.line(index)?.trim();
        let (masked, starts_in_code) = lines.triple(index)?;
        let indent = lines.indent(index)?;
        // A sibling header that opens a multi-line string (a `for`/`while`
        // whose `else` this is) is unreadable and must not be stepped over.
        if masked_header_opens_string(trimmed, masked, starts_in_code) && indent <= else_indent {
            return None;
        }
        if masked {
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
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
        if !header_opens_deeper_block(lines, index, else_indent, else_index) {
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
    lines: &super::line_index::LineIndex,
    header_index: usize,
    chain_indent: usize,
    limit: usize,
) -> bool {
    (header_index + 1..=limit)
        .filter(|index| lines.triple(*index).is_some_and(|(masked, _)| !masked))
        .filter_map(|index| Some((index, lines.line(index)?.trim())))
        .find(|(_, trimmed)| !trimmed.is_empty() && !trimmed.starts_with('#'))
        .is_some_and(|(index, _)| {
            lines
                .indent(index)
                .is_some_and(|indent| indent > chain_indent)
        })
}

/// A masked line that begins in code (not inside a string a prior line opened)
/// and starts with a block keyword: a header whose own line opens a
/// multi-line string. Its condition is unreadable and masking skips it, so a
/// walk must fail open rather than step over it (#9919).
fn masked_header_opens_string(trimmed: &str, masked: bool, starts_in_code: bool) -> bool {
    // Read the keyword boundary, not a required ASCII space: Python accepts
    // `for\ts in ...`, `for(s)in ...` and `while(...)` on these headers.
    let keyword = trimmed
        .split(|ch: char| !crate::analysis::is_name_letter(ch) && ch != '_')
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
pub(super) fn scan_triple_quotes(lines: &[&str]) -> Vec<(bool, bool)> {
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
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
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
/// Neither is a `NAME.startswith(..)` / `NAME.endswith(..)` atom over string
/// literals.
pub(super) fn conjunct_can_rebind(conjunct: &str) -> bool {
    let conjunct = conjunct.trim();
    // `NAME.startswith("lit")` calls a builtin `str` method on literals, or
    // is left unread (`str_affix_guard.rs`).
    if super::str_affix_guard::is_affix_conjunct(conjunct) {
        return false;
    }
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
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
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

/// Whether the name at byte `at` of `line` can stand in a target list: it is
/// not held by the parentheses of a call opened on this line. A call argument
/// is never a target, whatever the lines around it do, so
/// `value = lookup(word, table)`, `lookup(word, key=1)` and
/// `d[g(word, 1)] = 2` bind nothing through `word,` (#23254).
///
/// Everything else keeps the fail-open refusal, because one line cannot tell
/// a target from a value: a display on the value side (`value = [word, 1]`),
/// a list that began on an earlier line, a parenthesis after a keyword
/// (`for(word, other) in ..`), a `case` header, whose class pattern
/// `Point(x=word, y=1)` captures inside what reads as a call, a name after
/// `as`, a name the scan reaches inside a string or a comment, and any line
/// with a triple quote, which may close a string that began above.
fn may_be_assignment_target(line: &str, at: usize) -> bool {
    const KEYWORDS: [&str; 25] = [
        "and", "as", "assert", "async", "await", "case", "del", "elif", "else", "except", "for",
        "from", "if", "import", "in", "is", "lambda", "match", "not", "or", "raise", "return",
        "while", "with", "yield",
    ];
    let at = at.min(line.len());
    let before = &line[..at];
    if case_header_opens(line.trim_start())
        || before.trim_end().ends_with(" as")
        || line.contains("\"\"\"")
        || line.contains("'''")
    {
        return true;
    }
    let bytes = before.as_bytes();
    // One entry per open bracket: whether it is a call's parenthesis.
    let mut open: Vec<bool> = Vec::new();
    // End of the last code token, to read what stands before a `(`.
    let mut last_code_end = 0;
    let mut quote: Option<u8> = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(opened) = quote {
            if byte == b'\\' {
                index += 1;
            } else if byte == opened {
                quote = None;
            }
            index += 1;
            continue;
        }
        match byte {
            b'#' => return true,
            b'"' | b'\'' => quote = Some(byte),
            b'(' => {
                let head = &bytes[..last_code_end];
                let word_start = head
                    .iter()
                    .rposition(|byte| !is_identifier_byte(*byte))
                    .map_or(0, |position| position + 1);
                let word = &before[word_start..last_code_end];
                let calls = match head.last() {
                    Some(b')' | b']') => true,
                    Some(_) if !word.is_empty() => {
                        !KEYWORDS.contains(&word)
                            && !word.starts_with(|first: char| first.is_ascii_digit())
                    }
                    _ => false,
                };
                open.push(calls);
            }
            b'[' | b'{' => open.push(false),
            b')' | b']' | b'}' => {
                open.pop();
            }
            _ => {}
        }
        if !byte.is_ascii_whitespace() {
            last_code_end = index + 1;
        }
        index += 1;
    }
    quote.is_some() || !open.iter().any(|calls| *calls)
}

/// True when `line` names `name` as an assignment target anywhere on the
/// line: plain, annotated, augmented, destructuring, chained, or walrus
/// binding. Conservative (refuses on ambiguous shapes like a subscript
/// slice, which only over-refuses in the safe fail-open direction); it
/// never awards credit. Requires identifier-bounded occurrences so `totals`
/// or `subtotal` never match, and skips attribute access (`self.total`)
/// which names a different binding.
pub(super) fn line_rebinds_parameter(line: &str, name: &str) -> bool {
    line_rebinds(line, name, false)
}

/// Whether the lines hold a `case` header. A class pattern
/// (`case Point(x=name, y=1):`, over one line or several) captures inside
/// what reads as a call, and a single line cannot tell the two apart, so a
/// source with such a line keeps a call argument followed by a comma as a
/// possible target (review on #23716).
fn has_case_line(lines: &[&str]) -> bool {
    // Python also ends a line at a bare carriage return, which `str::lines`
    // does not, so a line holding one is several lines read as one: a call
    // on the first would seem to hold a target on the next. Such a source
    // keeps the earlier reading as well.
    lines.iter().any(|line| {
        let text = line.strip_suffix('\r').unwrap_or(line);
        text.contains('\r') || case_header_opens(text.trim_start())
    })
}

/// [`line_rebinds_parameter`], with `calls_let_go` saying whether a name
/// followed by a comma inside a call's own parentheses is let go (#23254).
/// Only a reader that has seen the whole source and found no `case` line
/// passes `true`.
fn line_rebinds(line: &str, name: &str, calls_let_go: bool) -> bool {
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
        if rest.starts_with(':') && !ends_a_reading_header(line, start, rest) {
            return true;
        }
        // Destructuring targets later in the target list: `(total, other) =
        // ..`, `[total, other] = ..`, `total, other = ..`. Refuse when the
        // line is an assignment.
        if rest.starts_with(',')
            && line_is_assignment(line)
            && !(calls_let_go && !may_be_assignment_target(line, start))
        {
            return true;
        }
        // The last target of a bracketed list is followed by its closer
        // before the operator or the next target: `(other, total) = ..`,
        // `[other, total] = ..`, `(a, (b, total)), c = ..`. A subscript
        // store (`seen[total] = ..`) over-refuses, which is the safe
        // fail-open direction; a call argument on an assignment line
        // (`x = f(g(total), 1)`) is held by the call and binds nothing.
        let closed =
            rest.trim_start_matches(|ch: char| matches!(ch, ')' | ']') || ch.is_whitespace());
        if closed.len() != rest.len()
            && (closed
                .strip_prefix('=')
                .is_some_and(|after| !after.starts_with('='))
                || (closed.starts_with(',')
                    && line_is_assignment(line)
                    && !(calls_let_go && !may_be_assignment_target(line, start))))
        {
            return true;
        }
    }
    false
}

/// Whether the colon after the name at `start` ends the header of an `if`,
/// `elif`, `while`, `for` or `match` (`match top:`, `if not top:`), which only
/// reads the name (#22125). `case top:` and `with .. as top:` bind it, and so do
/// `if (top := 9):` and the statement after the header (`if x: top: int = 9`).
fn ends_a_reading_header(line: &str, start: usize, rest: &str) -> bool {
    let before = line[..start].trim_start();
    let keyword = before
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .next()
        .unwrap_or_default();
    matches!(keyword, "if" | "elif" | "while" | "for" | "match")
        && !before.contains(':')
        && !before.contains("lambda")
        && !rest.starts_with(":=")
}

/// Whether any of the zero-based `lines` of `source` holds a character in code
/// that does not fold to itself (outside comments and strings; a fullwidth low
/// line folds to `_`, so letters and digits are not the whole set). Python folds
/// identifiers by NFKC, so such a spelling may bind a parameter without
/// containing its text (`\u{1d4f4}\u{1d4f2}\u{1d4f7}\u{1d4ed} = "error"`
/// binds `kind`). A reader that only refuses on a rebinding takes such a
/// line as one (#13769); a reader that reports a gap on a rebinding must
/// not, so this stays out of [`owner_binding_lines`]. A non-ASCII docstring,
/// string or comment is not code and binds nothing. When the string reader
/// cannot follow the text to its end (an f-string whose quote pairing it
/// cannot prove), a non-ASCII character it took for string text counts as
/// code: a missed rebinding here is a wrong gap.
fn folding_code_in_lines(source: &str, lines: std::ops::Range<usize>) -> bool {
    if source.is_ascii() || lines.is_empty() {
        return false;
    }
    // Most non-ASCII text is a docstring or comment elsewhere in the module;
    // only a range that holds some pays for the string reader.
    if source
        .lines()
        .skip(lines.start)
        .take(lines.len())
        .all(|line| line.chars().all(crate::analysis::folds_to_itself))
    {
        return false;
    }
    let mut hidden = super::related_tests::PythonHiddenCode::new(source);
    let mut hidden_in_range = false;
    let mut line = 0usize;
    for (idx, ch) in source.char_indices() {
        if ch == '\n' {
            line += 1;
            if line >= lines.end {
                break;
            }
        } else if !crate::analysis::folds_to_itself(ch) && line >= lines.start {
            if !hidden.hides(idx) {
                return true;
            }
            hidden_in_range = true;
        }
    }
    hidden_in_range && hidden.hides_unproven_rest()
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
    if folding_code_in_lines(owner_source, owner_start..scan_end) {
        return true;
    }
    let calls_let_go = !has_case_line(&lines);
    let mut index = owner_start;
    while index < scan_end {
        let Some(raw) = lines.get(index) else {
            break;
        };
        if let Some(end) = multiline_header_end(&lines, index, scan_end) {
            if header_line_rebinds(&joined_header_text(&lines, index, end), name, calls_let_go)
                || multiline_header_span_rebinds(&lines, index, end, name)
            {
                return true;
            }
            index = end + 1;
            continue;
        }
        let trimmed = raw.trim();
        if inside_multiline_header_continuation(&lines, index, owner_start, scan_end)
            && multiline_header_target_line(trimmed, name)
        {
            return true;
        }
        if header_line_rebinds(trimmed, name, calls_let_go) {
            return true;
        }
        index += 1;
    }
    false
}

/// True when a statement header on `trimmed` may bind `name` in a way the
/// assignment reading misses (#19502): an `as name` target that is not the
/// last thing before the colon (`with a() as name, b():`, a parenthesized
/// `with` item on its own line, `case [_, _] as name if ..:`), a capture in
/// a `case` pattern (`case (name,):`, `case {"k": name}:`, `case [*name]:`),
/// and an `async for` target. Only for a reader whose every use of a
/// rebinding is a refusal: any bare mention of the name on a line that
/// starts with `case` counts (a value the pattern's guard reads, a call
/// statement `case(name)`, `case = name`), as does ` as name` in a string.
fn header_target_rebinds(trimmed: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix("async ")
        && for_target_rebinds(rest.trim_start(), name)
    {
        return true;
    }
    // `case` as a whole word: `case [x]:`, `case[x]:`, `case{"k": x}:`.
    let case_line = trimmed.strip_prefix("case").is_some_and(|rest| {
        rest.bytes()
            .next()
            .is_some_and(|byte| !is_identifier_byte(byte))
    });
    let bytes = trimmed.as_bytes();
    let mut search = 0;
    while let Some(offset) = trimmed[search..].find(name) {
        let start = search + offset;
        let end = start + name.len();
        search = end;
        if start > 0 && (is_identifier_byte(bytes[start - 1]) || bytes[start - 1] == b'.') {
            continue;
        }
        if bytes.get(end).is_some_and(|byte| is_identifier_byte(*byte)) {
            continue;
        }
        if case_line {
            return true;
        }
        // `as name`, and a name inside a bracketed target list
        // (`as (name, other)`, `as[name]`, `as ((a, b), name)`).
        let before = trimmed[..start].trim_end();
        let direct = before.len() != trimmed[..start].len() && ends_with_word_as(before);
        if direct || inside_as_target_list(&trimmed[..start]) {
            return true;
        }
    }
    false
}

/// Whether the end of `before` lies inside a bracket opened right after a
/// keyword `as` (optional whitespace between) and not closed since: the
/// next name is then one of that `as` clause's targets. Brackets are
/// balanced, so a nested target list (`as ((a, b), name)`) still counts and
/// a later item (`as (a, b), other(name)`) does not.
fn inside_as_target_list(before: &str) -> bool {
    let bytes = before.as_bytes();
    let mut at = 0;
    while let Some(offset) = before[at..].find("as") {
        let keyword = at + offset;
        at = keyword + 2;
        if keyword > 0 && is_identifier_byte(bytes[keyword - 1]) {
            continue;
        }
        let opener = before[at..]
            .find(|ch: char| !ch.is_whitespace())
            .map(|skip| at + skip);
        let Some(opener) = opener.filter(|&opener| matches!(bytes[opener], b'(' | b'[')) else {
            continue;
        };
        let mut depth = 0usize;
        let mut open = true;
        for &byte in &bytes[opener..] {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        open = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if open {
            return true;
        }
    }
    false
}

/// Whether `text` ends in the keyword `as` (not `has`, `alias`).
fn ends_with_word_as(text: &str) -> bool {
    text.strip_suffix("as").is_some_and(|head| {
        head.as_bytes()
            .last()
            .is_none_or(|byte| !is_identifier_byte(*byte))
    })
}

/// True when a `for` header's targets bind `name`: `for name in ..`,
/// `for a, name in ..`, and parenthesized, bracketed or star targets. Python
/// binds every target before the body runs, so decoration around the name
/// must not hide it (`for (other, total) in ..`).
fn peel_outer_grouping(mut targets: &str) -> &str {
    targets = targets.trim();
    while let Some(stripped) = targets
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
        .or_else(|| {
            targets
                .strip_prefix('[')
                .and_then(|inner| inner.strip_suffix(']'))
        })
    {
        targets = stripped.trim();
    }
    targets
}

fn for_target_rebinds(trimmed: &str, name: &str) -> bool {
    let trimmed = trimmed
        .strip_prefix("async ")
        .map(str::trim_start)
        .unwrap_or(trimmed);
    trimmed
        .strip_prefix("for ")
        .and_then(|rest| rest.split(" in ").next())
        .is_some_and(|targets| {
            peel_outer_grouping(targets).split(',').any(|target| {
                let normalized = target
                    .trim()
                    .trim_start_matches(['(', '[', '*'])
                    .trim_end_matches([')', ']']);
                normalized == name
            })
        })
}

/// Whether `needle` appears outside quotes and brackets in `text`.
fn outside_brackets(text: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    let mut index = 0;
    while index < bytes.len() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if bytes[index] == b'\\' {
                escaped = true;
            } else if bytes[index] == open {
                quote = None;
            }
            index += 1;
            continue;
        }
        if depth == 0
            && index + needle.len() <= bytes.len()
            && bytes[index..index + needle.len()] == *needle
        {
            return true;
        }
        match bytes[index] {
            b'\'' | b'"' => quote = Some(bytes[index]),
            b'(' | b'[' | b'{' => depth += 1,
            b')' if depth > 0 => depth -= 1,
            b']' if depth > 0 => depth -= 1,
            b'}' if depth > 0 => depth -= 1,
            b')' | b']' | b'}' => {}
            _ => {}
        }
        index += 1;
    }
    false
}

fn case_header_opens(trimmed: &str) -> bool {
    trimmed.strip_prefix("case").is_some_and(|rest| {
        rest.bytes()
            .next()
            .is_some_and(|byte| !is_identifier_byte(byte))
    })
}

/// Last line of a `for`/`case` header that continues below `start`.
fn multiline_header_end(lines: &[&str], start: usize, end: usize) -> Option<usize> {
    let first = lines.get(start)?.trim();
    let head = first
        .strip_prefix("async ")
        .map(str::trim_start)
        .unwrap_or(first);
    let closes_with = if head.starts_with("for ") && !outside_brackets(head, " in ") {
        " in "
    } else if case_header_opens(head) && !outside_brackets(head, ":") {
        ":"
    } else {
        return None;
    };
    (start..end.min(lines.len())).find(|index| outside_brackets(lines[*index].trim(), closes_with))
}

fn joined_header_text(lines: &[&str], start: usize, end: usize) -> String {
    lines[start..=end]
        .iter()
        .map(|raw| raw.trim())
        .collect::<Vec<_>>()
        .join(" ")
}

fn header_line_rebinds(joined: &str, name: &str, calls_let_go: bool) -> bool {
    line_rebinds(joined, name, calls_let_go)
        || for_target_rebinds(joined, name)
        || header_target_rebinds(joined, name)
        || import_binds(joined, name)
        || inline_suite(joined).is_some_and(|suite| import_binds(suite, name))
}

/// Bare `name` or `name,` on a continuation line of a joined `for`/`case` header.
fn multiline_header_target_line(text: &str, name: &str) -> bool {
    text == name || text.strip_suffix(',').map(str::trim) == Some(name)
}

fn multiline_header_span_rebinds(lines: &[&str], start: usize, end: usize, name: &str) -> bool {
    let first = lines.get(start).map(|line| line.trim()).unwrap_or("");
    let head = first
        .strip_prefix("async ")
        .map(str::trim_start)
        .unwrap_or(first);
    if !head.starts_with("for ") && !case_header_opens(head) {
        return false;
    }
    (start + 1..=end).any(|index| {
        lines
            .get(index)
            .is_some_and(|line| multiline_header_target_line(line.trim(), name))
    })
}

fn inside_multiline_header_continuation(
    lines: &[&str],
    index: usize,
    start: usize,
    end: usize,
) -> bool {
    let mut at = start;
    while at < end {
        if let Some(header_end) = multiline_header_end(lines, at, end) {
            if at < index && index <= header_end {
                return true;
            }
            at = header_end + 1;
            continue;
        }
        at += 1;
    }
    false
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
        trimmed.strip_prefix("def").is_some_and(|rest| {
            !rest.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
        })
    };
    let earlier_definition = owner_source
        .lines()
        .skip(start_line.checked_sub(1)?)
        .take(def_line.checked_sub(start_line)?)
        .any(starts_definition);
    (!earlier_definition && header_end > start_line && header_end < end_line).then_some(header_end)
}

/// True when the owner body may bind `name`: [`name_rebound_in_owner`], or
/// a non-ASCII character in the body's code, which may spell `name` by NFKC
/// (#13769). Only for a reader whose every use of a rebinding is a refusal.
pub(super) fn name_may_be_rebound_in_owner(
    owner_source: &str,
    owner: &PythonOwner,
    name: &str,
) -> bool {
    name_rebound_in_owner(owner_source, owner, name)
        || folding_code_in_lines(
            owner_source,
            owner_body_start(owner_source, owner)..owner.end_line,
        )
}

/// Every owner-body line (zero-based index into `owner_source`, trimmed text)
/// that binds `name`, by the same over-refusing reading as
/// [`name_rebound_in_owner`].
pub(super) fn owner_binding_lines<'a>(
    owner_source: &'a str,
    owner: &PythonOwner,
    name: &str,
) -> Vec<(usize, &'a str)> {
    // Each changed line of one large function asks about the same operands.
    // Rescanning the whole owner per line made such diffs quadratic (#16443),
    // so the last owner's answers are kept by name as byte ranges of its own
    // source text, and rebuilt as slices of the caller's identical text.
    // The scan reads only lines before `owner.end_line`, so the text through
    // the end of that line is its whole input: the cache keys on it, and a
    // module's unrelated tail is neither copied nor compared.
    let prefix_end = owner
        .end_line
        .checked_sub(1)
        .and_then(|last| owner_source.match_indices('\n').nth(last))
        .map_or(owner_source.len(), |(offset, _)| offset + 1);
    let prefix = owner_source.get(..prefix_end).unwrap_or(owner_source);
    LAST_OWNER_BINDINGS.with_borrow_mut(|last| {
        let entry = match last {
            Some(entry)
                if entry.start_line == owner.start_line
                    && entry.end_line == owner.end_line
                    && entry.source == prefix =>
            {
                entry
            }
            _ => last.insert(OwnerBindings {
                source: prefix.to_owned(),
                start_line: owner.start_line,
                end_line: owner.end_line,
                by_name: HashMap::new(),
                string_lines: std::cell::OnceCell::new(),
            }),
        };
        let ranges = entry
            .by_name
            .entry(name.to_owned())
            .or_insert_with(|| scan_owner_binding_lines(prefix, owner, name));
        if ranges.is_empty() {
            return Vec::new();
        }
        // Text inside a string binds nothing: a docstring's `depth : int`
        // reads like an annotated assignment (#20731).
        let string_lines = entry.string_lines.get_or_init(|| string_lines(prefix));
        ranges
            .iter()
            .filter(|(index, _)| !string_lines.contains(index))
            .filter_map(|(index, range)| Some((*index, owner_source.get(range.clone())?)))
            .collect()
    })
}

struct OwnerBindings {
    source: String,
    start_line: usize,
    end_line: usize,
    by_name: HashMap<String, Vec<(usize, std::ops::Range<usize>)>>,
    /// Lines a string literal holds whole, read once a name needs them.
    string_lines: std::cell::OnceCell<std::collections::BTreeSet<usize>>,
}

/// The zero-based lines that lie wholly inside a string literal: every line
/// after the one it opens on, the closing line included when nothing but a
/// comment follows it. Empty when the text cannot be read.
fn string_lines(source: &str) -> std::collections::BTreeSet<usize> {
    let mut lines = std::collections::BTreeSet::new();
    if !source.contains("\"\"\"") && !source.contains("'''") {
        return lines;
    }
    let starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let line_of = |offset: usize| starts.partition_point(|start| *start <= offset) - 1;
    for token in rustpython_parser::lexer::lex(source, rustpython_parser::Mode::Module) {
        let Ok((token, range)) = token else {
            return std::collections::BTreeSet::new();
        };
        if !matches!(token, rustpython_parser::Tok::String { .. }) {
            continue;
        }
        let end = usize::from(range.end());
        let (first, last) = (line_of(range.start().into()), line_of(end));
        let rest = source
            .get(end..)
            .and_then(|rest| rest.lines().next())
            .unwrap_or_default()
            .trim();
        let whole = rest.is_empty() || rest.starts_with('#');
        lines.extend(first + 1..last + usize::from(whole && last > first));
    }
    lines
}

thread_local! {
    static LAST_OWNER_BINDINGS: std::cell::RefCell<Option<OwnerBindings>> = const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    pub(super) static OWNER_BINDING_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Length of the text the owner-binding cache holds, for tests that pin
/// that a module's tail is not kept.
#[cfg(test)]
fn cached_owner_binding_source_len() -> Option<usize> {
    LAST_OWNER_BINDINGS.with_borrow(|last| last.as_ref().map(|entry| entry.source.len()))
}

fn scan_owner_binding_lines(
    owner_source: &str,
    owner: &PythonOwner,
    name: &str,
) -> Vec<(usize, std::ops::Range<usize>)> {
    #[cfg(test)]
    OWNER_BINDING_SCANS.with(|count| count.set(count.get() + 1));
    // A multi-line signature's continuation lines (`    max_age: int | None =
    // None,`) read like annotated assignments, so the scan starts after the
    // whole header (#15292). The shared header owner gives no span for a
    // one-line or unrecognized header, which keeps the over-refusing reading
    // from the line after `owner.start_line`.
    let body_start = owner_header_end(owner_source, owner).unwrap_or(owner.start_line);
    let line_texts: Vec<&str> = owner_source.lines().collect();
    let calls_let_go = !has_case_line(&line_texts);
    let end = owner.end_line;
    let mut offset = 0;
    owner_source
        .split_inclusive('\n')
        .map(|raw| {
            // Same lines as `str::lines`; the offset keeps each trimmed
            // text's byte range for the cache.
            let start = offset + (raw.len() - raw.trim_start().len());
            offset += raw.len();
            (start, raw.trim())
        })
        .enumerate()
        .skip(body_start)
        .take(owner.end_line.saturating_sub(body_start))
        .filter(|(index, (_, line))| {
            if inside_multiline_header_continuation(&line_texts, *index, body_start, end) {
                return false;
            }
            if let Some(header_end) = multiline_header_end(&line_texts, *index, end) {
                return header_line_rebinds(
                    &joined_header_text(&line_texts, *index, header_end),
                    name,
                    calls_let_go,
                ) || multiline_header_span_rebinds(&line_texts, *index, header_end, name);
            }
            // A condition header ends in `:`, which the annotated-assignment
            // reading of `name:` would take for a rebinding; only a walrus
            // can bind inside one. A one-line suite after the header
            // (`if gnu: n = 0`) is a statement and binds as usual
            // (review on #18214).
            let condition = ["if ", "elif ", "while "]
                .iter()
                .any(|keyword| line.starts_with(keyword));
            if condition && !line.contains(":=") {
                // A header whose `:` is not on this line (`if (` continued
                // below) binds nothing here; its closing line is read as a
                // statement of its own, and a rule that needs the complete
                // answer confirms it against the syntax tree.
                return inline_suite(line).is_some_and(|suite| {
                    line_rebinds(suite, name, calls_let_go) || import_binds(suite, name)
                });
            }
            header_line_rebinds(line, name, calls_let_go)
        })
        .map(|(index, (start, line))| (index, start..start + line.len()))
        .collect()
}

/// Whether an `import` statement in `text` binds `name`: `import a.b` binds
/// `a`, `import a as n` and `from m import x as n` bind `n`, and
/// `from m import n` binds `n` (review on #18214). A star import, or a
/// parenthesized name list that continues on later lines, may bind any name
/// and counts as a binding (fail closed). `;`-separated statements are read
/// one by one.
fn import_binds(text: &str, name: &str) -> bool {
    text.split(';').any(|statement| {
        let statement = statement.trim();
        if let Some(names) = statement.strip_prefix("import ") {
            return names.split(',').any(|item| {
                let item = item.trim();
                let bound = match item.split_once(" as ") {
                    Some((_, alias)) => alias.trim(),
                    None => item.split('.').next().unwrap_or(item).trim(),
                };
                bound == name
            });
        }
        let Some(names) = statement
            .strip_prefix("from ")
            .and_then(|rest| rest.split_once(" import "))
            .map(|(_, names)| names.trim())
        else {
            return false;
        };
        if names == "*" || (names.contains('(') && !names.contains(')')) {
            return true;
        }
        names
            .trim_start_matches('(')
            .trim_end_matches(')')
            .split(',')
            .any(|item| {
                let item = item.trim();
                let bound = item
                    .split_once(" as ")
                    .map_or(item, |(_, alias)| alias.trim());
                bound == name
            })
    })
}

/// The text after a compound header's `:` on the same line, trimmed:
/// `Some("")` for a header that ends the line (a comment counts as empty),
/// None when the header's `:` cannot be found outside brackets and strings,
/// which is a header continued on a later line.
fn inline_suite(line: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (at, ch) in line.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.checked_sub(1)?,
            // `lambda x: ..` in the condition has its own colon.
            ':' if depth == 0 && !line[..at].contains("lambda") => {
                let suite = line[at + 1..].trim();
                return Some(if suite.starts_with('#') { "" } else { suite });
            }
            '#' => return None,
            _ => {}
        }
    }
    None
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
    let (left, op, right) = resolved_comparison(
        text,
        condition_line,
        row,
        constants,
        owner_source,
        owner_start,
    )?;
    compare_literal_values(&left, &op, &right)
}

/// The two operand values and the operator [`eval_comparison`] compares.
fn resolved_comparison(
    text: &str,
    condition_line: usize,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
    owner_start: usize,
) -> Option<(String, String, String)> {
    let (start, len) = comparison_operator(text)?;
    // `size < 1024**3` reads as `size < 1073741824` (`integer_expression.rs`);
    // any other comparison is unchanged.
    let folded = super::integer_expression::fold_comparison_operands(text, start, len);
    let (text, start) = match &folded {
        Some((folded, start)) => (folded.as_str(), *start),
        None => (text, start),
    };
    let (left, right) = simple_comparison_operands(text, start, len)?;
    for operand in [&left, &right] {
        // A bare name the owner rebinds before the guard reads a different
        // value from the one the call bound (`total = 2000` above
        // `if total > 1000`), so the call binding cannot exclude the row.
        if !operand.contains('.')
            && operand
                .chars()
                .next()
                .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
            && parameter_rebound_before(owner_source, owner_start, condition_line, operand)
        {
            return None;
        }
    }
    let left = resolve_operand(&left, row, constants)?;
    let right = resolve_operand(&right, row, constants)?;
    Some((left, text[start..start + len].to_string(), right))
}

/// Whether evaluating `condition` for `row` raises, or stops at a false
/// operand ahead of the comparison that would: either way it is not true. With
/// `certainly` only the first operand counts, so the condition is known to
/// raise whatever the others say, and nothing after it runs.
fn condition_raises(
    condition: &str,
    condition_line: usize,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
    owner_start: usize,
    certainly: bool,
) -> bool {
    if has_boolean_operator(condition) {
        return false;
    }
    super::guard_atoms::split_top_level(condition, " and ")
        .into_iter()
        .take(if certainly { 1 } else { usize::MAX })
        .take_while(|conjunct| !conjunct_can_rebind(conjunct))
        .any(|conjunct| {
            resolved_comparison(
                conjunct.trim(),
                condition_line,
                row,
                constants,
                owner_source,
                owner_start,
            )
            .is_some_and(|(left, op, right)| {
                super::raising_calls::ordering_raises(&left, &op, &right)
            })
        })
}

/// The span of the single comparison operator in `text` (outside quotes),
/// or None for zero or several operators — several cannot be evaluated
/// honestly, and zero means there is no comparison to read.
pub(super) fn comparison_operator(text: &str) -> Option<(usize, usize)> {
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

/// Whether the integer literal's magnitude is at most 2**53, the range in
/// which every integer is an exact f64. An unparsed literal is not.
fn integer_literal_is_exact_f64(text: &str) -> bool {
    const EXACT_F64_INTEGER_LIMIT: i128 = 1 << 53;
    text.parse::<i128>()
        .is_ok_and(|value| (-EXACT_F64_INTEGER_LIMIT..=EXACT_F64_INTEGER_LIMIT).contains(&value))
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
            // An int against a float: Python orders them exactly, and an
            // integer beyond 2**53 has no exact f64, so the rounded
            // comparison can read the wrong side (`9007199254740993 >
            // 9007199254740992.0` holds, but both round to the same f64).
            // Refuse (fail open) there; a smaller integer is exact in f64,
            // so the parsed comparison matches the runtime (#13769).
            if [left_text, right_text]
                .iter()
                .any(|text| is_integer_literal(text) && !integer_literal_is_exact_f64(text))
            {
                return None;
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
mod tests;
