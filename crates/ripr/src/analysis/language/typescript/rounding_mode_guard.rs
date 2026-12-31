//! RIPR-SPEC-0248 rule 2: a rounding-function swap needs a tested input
//! that the two functions treat differently.
//!
//! `Math.round(((f - 32) * 5) / 9)` becoming `Math.floor(((f - 32) * 5) / 9)`
//! changes the result only when the pre-rounding value is fractional. An
//! exact assertion on `fromFahrenheit(212)` passes on both versions when the
//! operand folds to the whole number 100, however exact the matcher is. So an
//! `exposed` ladder result whose change swaps one of `Math.round`,
//! `Math.floor`, `Math.ceil` and `Math.trunc` for another keeps its credit
//! unless some observed owner call folds the operand to a value where the two
//! functions differ, or some call cannot be folded at all.

use super::loop_rows::{LoopRows, enclosing_loop_rows_in};
use super::*;
use std::collections::{HashMap, HashSet};

const ROUNDING_FUNCTIONS: [&str; 4] = ["round", "floor", "ceil", "trunc"];

/// The side of a [`RoundingSwap`] that has no rounding call: the operand's
/// own value.
pub(crate) const ROUNDING_IDENTITY: &str = "identity";

/// One rounding-function swap on a changed line. `old_function` or
/// `new_function` is [`ROUNDING_IDENTITY`] when the edit adds or removes the
/// rounding call around an unchanged operand (#17778).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RoundingSwap {
    pub(crate) old_function: &'static str,
    pub(crate) new_function: &'static str,
    /// The single argument of the new line's rounding call, as written.
    pub(crate) operand: String,
}

/// What the observed owner calls show about a [`RoundingSwap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoundingWitness {
    /// Some observed call folds to a value the two functions treat
    /// differently, or some call or relation cannot be folded.
    Discriminates,
    /// Every observed call folds to a whole number.
    AllWhole,
    /// Every observed call folds to a fractional value both functions round
    /// to the same integer.
    SameResult,
}

/// Every `Math.<fn>(` occurrence of `line` with `fn` a rounding function:
/// the offset just after `Math.` and the function.
fn rounding_calls(line: &str) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    for (index, _) in line.match_indices("Math.") {
        if line[..index]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
        {
            continue;
        }
        let rest = &line[index + "Math.".len()..];
        if let Some(function) = ROUNDING_FUNCTIONS.into_iter().find(|function| {
            rest.strip_prefix(function)
                .is_some_and(|tail| tail.trim_start().starts_with('('))
        }) {
            found.push((index + "Math.".len(), function));
        }
    }
    found
}

/// `Some` when the two lines differ only in one `Math.<fn>` name, both
/// rounding functions.
pub(crate) fn ts_rounding_swap(old_line: &str, new_line: &str) -> Option<RoundingSwap> {
    let (old_line, new_line) = (old_line.trim(), new_line.trim());
    let old_calls = rounding_calls(old_line);
    let new_calls = rounding_calls(new_line);
    if old_calls.len() != new_calls.len() || old_calls.is_empty() {
        return None;
    }
    let normalize = |line: &str, calls: &[(usize, &'static str)]| {
        let mut text = line.to_string();
        for (offset, function) in calls.iter().rev() {
            text.replace_range(*offset..*offset + function.len(), "@");
        }
        text
    };
    if normalize(old_line, &old_calls) != normalize(new_line, &new_calls) {
        return None;
    }
    let mut differing = old_calls
        .iter()
        .zip(&new_calls)
        .filter(|((_, old), (_, new))| old != new);
    let ((_, old_function), (offset, new_function)) = differing.next()?;
    if differing.next().is_some() {
        return None;
    }
    let after = new_line[offset + new_function.len()..].trim_start();
    let mut operands = balanced_call_arguments(after.strip_prefix('(')?)?;
    if operands.len() != 1 {
        return None;
    }
    Some(RoundingSwap {
        old_function,
        new_function,
        operand: operands.remove(0).trim().to_string(),
    })
}

/// `Some` when the two lines differ only in one `Math.<fn>(operand)` call,
/// with `fn` a rounding function, written around an otherwise unchanged
/// `operand` on one side (#17778): `return value;` to
/// `return Math.trunc(value);`, or the reverse. The side without the call is
/// [`ROUNDING_IDENTITY`].
pub(crate) fn ts_rounding_wrap(old_line: &str, new_line: &str) -> Option<RoundingSwap> {
    let (old_line, new_line) = (old_line.trim(), new_line.trim());
    if let Some((function, operand)) = unwrapped_rounding_call(new_line, old_line) {
        return Some(RoundingSwap {
            old_function: ROUNDING_IDENTITY,
            new_function: function,
            operand,
        });
    }
    let (function, operand) = unwrapped_rounding_call(old_line, new_line)?;
    Some(RoundingSwap {
        old_function: function,
        new_function: ROUNDING_IDENTITY,
        operand,
    })
}

/// The one rounding call of `wrapped` whose removal (keeping its single
/// argument) gives exactly `plain`, with that argument.
fn unwrapped_rounding_call(wrapped: &str, plain: &str) -> Option<(&'static str, String)> {
    let wrapped_calls = rounding_calls(wrapped);
    if wrapped_calls.len() != rounding_calls(plain).len() + 1 {
        return None;
    }
    wrapped_calls.into_iter().find_map(|(offset, function)| {
        let call_start = offset - "Math.".len();
        let after_name = &wrapped[offset + function.len()..];
        let open = after_name.len() - after_name.trim_start().len();
        let inner = after_name[open..].strip_prefix('(')?;
        let mut operands = balanced_call_arguments(inner)?;
        if operands.len() != 1 {
            return None;
        }
        let operand = operands.remove(0);
        // The argument text sits right after `(`; the call closes right after
        // it, so the call spans `Math.fn(` + argument + `)`.
        let argument_start = offset + function.len() + open + 1;
        let argument_text = wrapped.get(argument_start..)?;
        let close = argument_start + argument_text.find(operand.as_str())? + operand.len();
        let tail = wrapped.get(close..)?.strip_prefix(')')?;
        let unwrapped = format!("{}{}{}", &wrapped[..call_start], operand.trim(), tail);
        (unwrapped == plain && !operand.trim().is_empty())
            .then(|| (function, operand.trim().to_string()))
    })
}

/// JavaScript `Math.round`: halves round toward positive infinity.
fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

fn apply_rounding(function: &str, value: f64) -> Option<f64> {
    Some(match function {
        "round" => js_round(value),
        "floor" => value.floor(),
        "ceil" => value.ceil(),
        "trunc" => value.trunc(),
        ROUNDING_IDENTITY => value,
        _ => return None,
    })
}

/// A call argument that is a plain, optionally negated numeric literal.
fn signed_literal_argument(argument: &str) -> Option<f64> {
    let argument = argument.trim();
    let (negative, digits) = match argument.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, argument),
    };
    let value = numeric_literal_value(digits)?.parse::<f64>().ok()?;
    Some(if negative { -value } else { value })
}

/// Fold the swap's operand for the arguments of every owner call in every
/// related test. Any piece that cannot be read, from an unmapped relation to
/// a non-literal argument, reads `Discriminates`, which keeps the ladder
/// verdict.
pub(crate) fn ts_rounding_witness(
    swap: &RoundingSwap,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> RoundingWitness {
    witness_or_keep(
        swap,
        owner,
        candidates,
        all_tests,
        alias_map,
        workspace_root,
    )
    .unwrap_or(RoundingWitness::Discriminates)
}

fn witness_or_keep(
    swap: &RoundingSwap,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<RoundingWitness> {
    let mut all_whole = true;
    for bindings in observed_numeric_calls(owner, candidates, all_tests, alias_map, workspace_root)?
    {
        let value = fold_numeric_expression(&swap.operand, &bindings)?;
        if !value.is_finite() {
            return None;
        }
        let old = apply_rounding(swap.old_function, value)?;
        let new = apply_rounding(swap.new_function, value)?;
        // Both sides are whole numbers for a swap; one side keeps the
        // operand's own value when the call is added or removed.
        if (old - new).abs() > f64::EPSILON * old.abs().max(new.abs()).max(1.0) {
            return Some(RoundingWitness::Discriminates);
        }
        all_whole &= value.fract() == 0.0;
    }
    Some(if all_whole {
        RoundingWitness::AllWhole
    } else {
        RoundingWitness::SameResult
    })
}

/// `true` when the owner can run again inside one tested call: its body names
/// itself (a self call, or itself handed on as a callback), or other code in
/// its own file calls it (a helper the owner may call back through). A body
/// or file that cannot be read counts as re-entrant.
fn owner_may_reenter(owner: &TypeScriptOwner, source: &str, root: &Path) -> bool {
    let Some(body) = super::mock_payload_guard::masked_owner_body(source) else {
        return true;
    };
    if !super::mock_payload_guard::identifier_offsets(&body, &owner.name).is_empty() {
        return true;
    }
    let Some(file) = super::read_source_text(&root.join(&owner.file)) else {
        return true;
    };
    let calls = |text: &str| {
        let masked = ts_mask_literals_and_comments(text);
        super::mock_payload_guard::identifier_offsets(&masked, &owner.name)
            .into_iter()
            .filter(|at| {
                masked[at + owner.name.len()..]
                    .trim_start()
                    .starts_with(['(', '<', '?', '!', '.'])
            })
            .count()
    };
    // A method is called as a member (`this.total(..)` in a sibling method),
    // and no declaration is written that way.
    if matches!(owner.owner_kind, OwnerKind::ClassMethod | OwnerKind::Method) {
        let masked = ts_mask_literals_and_comments(&file);
        let member_read = |at: usize| masked[..at].trim_end().ends_with('.');
        if member_and_plain_mentions(&masked, &owner.name)
            .into_iter()
            .any(member_read)
        {
            return true;
        }
    }
    // The owner's own text holds its declaration; any further call-like
    // mention in the file is another caller.
    calls(&file) > calls(source)
}

/// The numeric-literal arguments of every owner call in every related test,
/// one binding list per call (a parameter whose argument is not a plain
/// signed numeric literal has no binding). `None` when any piece cannot be
/// read: an unmapped relation, an unstable parameter, an owner that calls
/// itself or is called from its own file, a test file that feeds
/// the owner an input this reader never sees, or no call at all. Callers keep
/// the ladder verdict on `None`.
pub(crate) fn observed_numeric_calls(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<Vec<Vec<(String, f64)>>> {
    let calls = observed_call_arguments(owner, candidates, all_tests, alias_map, workspace_root)?;
    Some(
        calls
            .into_iter()
            .map(|arguments| {
                owner
                    .params
                    .iter()
                    .enumerate()
                    .filter_map(|(index, param)| {
                        arguments
                            .get(index)
                            .and_then(|a| signed_literal_argument(a))
                            .map(|value| (param.clone(), value))
                    })
                    .collect()
            })
            .collect(),
    )
}

/// `classes` plus the receivers in `body` that hold an instance of one of
/// them: the text before the dot in `new C().total(..)` (read as empty) and a
/// local whose one mention that is no member read is `const c = new C(..)`.
/// `None` when some mention of the method `name` has any other receiver, or
/// a computed member call could be the method.
fn class_and_instance_receivers(
    body: &str,
    masked: &str,
    name: &str,
    classes: Vec<String>,
) -> Option<Vec<String>> {
    if masked.len() != body.len() || masked.contains("](") {
        return None;
    }
    let mut receivers = classes.clone();
    for at in member_and_plain_mentions(masked, name) {
        let before = masked[..at].trim_end().strip_suffix('.')?.trim_end();
        let receiver = if before.ends_with(')') {
            let opened = opening_parenthesis(before)?;
            constructs_one_of(before[..opened].trim_end(), &classes).then(String::new)?
        } else {
            let start = before
                .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '$')))
                .map_or(0, |at| at + 1);
            let local = &before[start..];
            if before[..start].trim_end().ends_with('.')
                || !(classes.iter().any(|class| class == local)
                    || holds_one_instance(masked, local, &classes))
            {
                return None;
            }
            local.to_string()
        };
        if !receivers.contains(&receiver) {
            receivers.push(receiver);
        }
    }
    Some(receivers)
}

/// Byte offsets of `name` as a whole word of `masked`, member reads included.
fn member_and_plain_mentions(masked: &str, name: &str) -> Vec<usize> {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    masked
        .match_indices(name)
        .filter(|(at, _)| {
            !masked[..*at].ends_with(part) && !masked[at + name.len()..].starts_with(part)
        })
        .map(|(at, _)| at)
        .collect()
}

/// The offset of the `(` that the final `)` of `masked` closes.
fn opening_parenthesis(masked: &str) -> Option<usize> {
    let mut depth = 0usize;
    masked.char_indices().rev().find_map(|(at, c)| {
        match c {
            ')' => depth += 1,
            '(' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(at)
    })
}

/// Whether `head`, the text before a constructor's `(`, ends in `new <class>`.
fn constructs_one_of(head: &str, classes: &[String]) -> bool {
    classes.iter().any(|class| {
        head.strip_suffix(class.as_str())
            .filter(|rest| rest.ends_with(char::is_whitespace))
            .and_then(|rest| rest.trim_end().strip_suffix("new"))
            .is_some_and(|rest| !rest.ends_with(|c: char| c.is_alphanumeric() || "_$.".contains(c)))
    })
}

/// Whether `local` is only ever `const <local> = new <class>(..)` and the
/// receiver of member reads, so nothing else can hold or replace it.
fn holds_one_instance(masked: &str, local: &str, classes: &[String]) -> bool {
    let mut declared = 0;
    let reads_only = super::mock_payload_guard::identifier_offsets(masked, local)
        .into_iter()
        .all(|at| {
            let after = masked[at + local.len()..].trim_start();
            if after.starts_with('.') && !after.starts_with("..") {
                return true;
            }
            declared += 1;
            masked[..at].trim_end().ends_with("const")
                && after.strip_prefix('=').is_some_and(|value| {
                    value
                        .find('(')
                        .is_some_and(|open| constructs_one_of(value[..open].trim_end(), classes))
                })
        });
    reads_only && declared == 1
}

/// The written arguments of every owner call in every related test, one list
/// per call (after test-scope constant substitution and loop-row expansion).
/// `None` under the same refusals as [`observed_numeric_calls`]: an unmapped
/// relation, an unstable parameter, a test file that feeds the owner an input
/// this reader never sees, or no call at all.
pub(crate) fn observed_call_arguments(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<Vec<Vec<String>>> {
    let source = owner.source_text.as_deref()?;
    if owner
        .params
        .iter()
        .any(|name| !ts_parameter_is_stable(source, name))
    {
        return None;
    }
    enumerated_call_arguments(owner, candidates, all_tests, alias_map, workspace_root)
}

/// [`observed_call_arguments`] without the parameter-stability refusal, for a
/// reader that checks itself how the owner uses each parameter (an owner with
/// a callback is never stable by that rule).
pub(crate) fn enumerated_call_arguments(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<Vec<Vec<String>>> {
    enumerate_calls(
        owner,
        candidates,
        all_tests,
        alias_map,
        workspace_root,
        false,
    )
}

/// `true` when [`enumerated_call_arguments`], asked about each candidate on
/// its own, answers for all of them. One pass over the candidates, so a test
/// file is read and checked once however many of its tests relate. The
/// caller must read the owner uses of the file's other tests itself.
pub(crate) fn every_candidate_call_is_enumerated(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    enumerate_calls(
        owner,
        candidates,
        all_tests,
        alias_map,
        workspace_root,
        true,
    )
    .is_some()
}

/// `each_calls` refuses a candidate that adds no call, not only a set of
/// candidates with none.
fn enumerate_calls(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    each_calls: bool,
) -> Option<Vec<Vec<String>>> {
    let root = workspace_root?;
    let source = owner.source_text.as_deref()?;
    let is_method = matches!(owner.owner_kind, OwnerKind::ClassMethod | OwnerKind::Method);
    if candidates.is_empty()
        || !matches!(
            owner.owner_kind,
            OwnerKind::Function
                | OwnerKind::ArrowFunction
                | OwnerKind::ModuleFunction
                | OwnerKind::ClassMethod
                | OwnerKind::Method
        )
        // A decorator can hand the method other arguments.
        || is_method && owner.decorated
        || owner.params.is_empty()
    {
        return None;
    }
    // A recursive owner also runs on values no test passes (`f(4)` reaches
    // `f(2)` and `f(0)`), so the tested arguments are not every input.
    if owner_may_reenter(owner, source, root) {
        return None;
    }
    let mut observed = Vec::new();
    // Per test file: its text and that text's mask, and the name checks
    // already passed. The check reads every body of the file, so it answers
    // alike for each of them.
    let mut files: HashMap<&Path, Option<(String, Option<String>)>> = HashMap::new();
    let mut checked: HashSet<(&Path, Vec<String>, Vec<String>)> = HashSet::new();
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let test = candidate.test;
        if local_identifier_declared_in_test_body(&test.body_text, &owner.name) {
            return None;
        }
        // The names the test calls the owner by, and the receivers a member
        // call through them must start from.
        let (names, receivers): (Vec<String>, Vec<String>) = if is_method {
            let classes =
                class_names_for_class_method_owner(test, owner, alias_map, workspace_root);
            if classes.is_empty() {
                return None;
            }
            (vec![owner.name.clone()], classes)
        } else {
            let receivers =
                unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
            let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root)
                .into_iter()
                .map(str::to_string)
                .collect();
            (names, receivers)
        };
        let file_names: Vec<&str> = names
            .iter()
            .map(String::as_str)
            .chain(receivers.iter().map(String::as_str))
            .collect();
        // No hook, file-level helper or other test-file code may feed the
        // owner an input this reader never sees.
        let loop_rows = files
            .entry(&test.file)
            .or_insert_with(|| {
                super::read_source_text(&root.join(&test.file))
                    .map(super::bounded_read::normalize_crlf)
                    .map(|file| {
                        // A loop over a table is spelled `.. of ..`.
                        let masked = file
                            .contains(" of ")
                            .then(|| super::classifier::ts_mask_keeping_byte_offsets(&file));
                        (file, masked)
                    })
            })
            .as_ref()
            .and_then(|(file, masked)| {
                enclosing_loop_rows_in(file, masked.as_deref()?, test.file_body())
            });
        let inert_text = loop_rows.as_ref().map_or(&[][..], LoopRows::inert_text);
        let key = (
            test.file.as_path(),
            file_names.iter().map(ToString::to_string).collect(),
            inert_text.to_vec(),
        );
        if !checked.contains(&key) {
            if !test_file_names_owner_only_outside_inert_text(
                test,
                all_tests,
                &file_names,
                root,
                inert_text,
            ) {
                return None;
            }
            // Another test of the file that names the owner without being related
            // to it (`const g = priceFor; g(18)`) may pass an input not read here.
            // An `each_calls` caller has read every test of the file itself.
            let read_elsewhere = |other: &TypeScriptTest| {
                other.file == test.file
                    && !candidates
                        .iter()
                        .any(|known| known.test.body_text == other.body_text)
                    && names.iter().any(|name| {
                        let masked = ts_mask_literals_and_comments(&other.body_text);
                        !member_and_plain_mentions(&masked, name).is_empty()
                    })
            };
            if !each_calls && all_tests.iter().any(read_elsewhere) {
                return None;
            }
            checked.insert(key);
        }
        // Match the original registration above, then read only calls the
        // test can execute, including calls through transparent wrappers.
        let body = test.execution_body();
        let masked_body = ts_mask_literals_and_comments(body);
        // A method is also called on an instance the test builds, and those
        // calls are read by the receivers that hold one.
        let receivers = if is_method {
            class_and_instance_receivers(body, &masked_body, &owner.name, receivers)?
        } else {
            receivers
        };
        // An inline literal `it.each` table runs the callback once per row.
        let row_bodies = super::table_rows::each_row_bodies(test.body_text.trim());
        let before = observed.len();
        for name in &names {
            if !every_owner_reference_is_a_call(&masked_body, name, &receivers) {
                return None;
            }
            let calls = match &row_bodies {
                Some(rows) => {
                    // Counted without the title, which may spell a call.
                    let written = owner_call_arguments(&masked_body, name, &receivers);
                    let mut calls = Vec::new();
                    for row in rows {
                        let row_calls = owner_call_arguments(row, name, &receivers);
                        if row_calls.len() != written.len() {
                            return None;
                        }
                        calls.extend(row_calls);
                    }
                    calls
                }
                None => owner_call_arguments(body, name, &receivers),
            };
            for arguments in calls {
                let arguments = substitute_constant_arguments(
                    arguments,
                    test,
                    owner,
                    alias_map,
                    workspace_root,
                );
                // A call fed by loop variables runs once per table row.
                let argument_sets = match &loop_rows {
                    Some(rows) => rows.expand(&arguments),
                    None => vec![arguments],
                };
                observed.extend(argument_sets);
            }
        }
        if each_calls && observed.len() == before {
            return None;
        }
    }
    (!observed.is_empty()).then_some(observed)
}
