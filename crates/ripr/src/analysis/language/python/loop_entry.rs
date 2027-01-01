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
//!
//! The same proof covers an `if` arm inside a loop body
//! (`python_unentered_in_loop_if_gap`): when the loop's first statement is
//! `if <element> <op> <literal>:`, a changed line in that arm runs only
//! for an element satisfying the comparison, so it never runs when every
//! element of every observed literal sequence provably fails it.

use super::arm_activation::strip_comment;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{literals_equal, strong_owner_call_rows_with_gaps, unrebound_constants};
use super::guard_activation::{
    GuardedArmGap, compare_literal_values, keyword_outside_quotes, leading_whitespace,
    line_rebinds_parameter, owner_body_start, parameter_rebound_before,
};
use super::related_tests::PythonRelatedCandidate;
use super::self_container_reader::builtin_is_unshadowed;
use super::{PythonOwner, PythonTest};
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
    // `drop(xs)`) leaves the call-time elements unread: the loop no longer
    // iterates the display the row bound.
    let body_start = owner_body_start(owner_source, owner);
    let reader = SequenceReader::new(owner_source, &search.sequence);
    if !reader.iterates_the_sequence(lines[search.for_index])
        || reader.may_change_in(&lines, body_start..search.for_index)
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
        some_call_raises: false,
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

/// The readable `if` directly inside a loop, above the changed line.
struct InLoopIf {
    /// Zero-based index of the `for` header line.
    for_index: usize,
    /// Zero-based index of the `if` header line.
    if_index: usize,
    /// The owner parameter the loop iterates.
    sequence: String,
    /// The loop element variable the `if` compares.
    element: String,
    /// The `if` condition text, as written.
    condition: String,
    /// The single comparison operator in the condition.
    operator: String,
    /// The literal the element is compared against.
    bound: String,
    /// Whether the element is the left operand of the comparison.
    element_on_left: bool,
}

/// The strong related call rows whose literal sequences are the elements the
/// loop of `in_loop` reads, or `None` when the owner may rebind the sequence
/// or the element, may change the sequence in place, does not plainly iterate
/// it, or when some strong call's arguments are unread.
fn observed_element_rows(
    owner: &PythonOwner,
    owner_source: &str,
    lines: &[&str],
    in_loop: &InLoopIf,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<Vec<super::boundary::CallRow>> {
    if parameter_rebound_before(
        owner_source,
        owner.start_line,
        in_loop.for_index,
        &in_loop.sequence,
    ) {
        return None;
    }
    let body_start = owner_body_start(owner_source, owner);
    let for_indent = leading_whitespace(lines[in_loop.for_index]);
    let body_end = lines
        .iter()
        .enumerate()
        .skip(in_loop.for_index + 1)
        .find(|(_, raw)| is_code(raw) && leading_whitespace(raw) <= for_indent)
        .map_or(lines.len(), |(index, _)| index);
    // Inside another loop, a statement after this loop runs before its next
    // pass, so the rest of the owner is read too.
    let nested_in_loop = lines
        .get(body_start..in_loop.for_index)
        .unwrap_or(&[])
        .iter()
        .any(|raw| {
            let text = raw.trim_start();
            leading_whitespace(raw) < for_indent
                && ["for ", "while ", "async for "]
                    .iter()
                    .any(|keyword| text.starts_with(keyword))
        });
    let scan_end = if nested_in_loop {
        owner.end_line.min(lines.len())
    } else {
        body_end
    };
    // A statement that may change the sequence in place leaves the iterated
    // elements unread: later elements need not be the display the row bound.
    let reader = SequenceReader::new(owner_source, &in_loop.sequence);
    let rebinds_in_loop = (in_loop.for_index + 1..body_end).any(|index| {
        // The `if` header itself only reads the element; a name followed by
        // its `:` is not a rebinding there.
        index != in_loop.if_index
            && (line_rebinds_parameter(lines[index], &in_loop.sequence)
                || line_rebinds_parameter(lines[index], &in_loop.element))
    });
    if rebinds_in_loop
        || !reader.iterates_the_sequence(lines[in_loop.for_index])
        || reader.may_change_in(lines, body_start..in_loop.for_index)
        || reader.may_change_in(lines, in_loop.for_index + 1..scan_end)
    {
        return None;
    }
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_with_gaps(owner, &constants, related_candidates, focus);
    if rows.is_empty() || gaps {
        return None;
    }
    Some(rows)
}

/// Evidence that the changed line sits inside an `if` arm in a loop body
/// that no strong related call enters: the arm runs only for an element
/// satisfying its condition, and every element of every literal sequence
/// a strong call binds provably fails it. Returns `None` when the line is
/// not such an arm, when any observed element may satisfy the condition,
/// or when static evidence cannot read the loop or the condition.
pub(super) fn python_unentered_in_loop_if_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    let lines: Vec<&str> = owner_source.lines().collect();
    let in_loop = enclosing_in_loop_if(owner, owner_source, &lines, changed_line)?;
    let rows = observed_element_rows(
        owner,
        owner_source,
        &lines,
        &in_loop,
        related_candidates,
        focus,
    )?;
    for row in &rows {
        let elements = row.elements.get(&in_loop.sequence)?;
        for element in elements {
            let (left, right) = if in_loop.element_on_left {
                (element.as_str(), in_loop.bound.as_str())
            } else {
                (in_loop.bound.as_str(), element.as_str())
            };
            match compare_literal_values(left, &in_loop.operator, right) {
                // An element that satisfies the condition, or one the
                // literal reader cannot decide, keeps the credit.
                Some(true) | None => return None,
                Some(false) => {}
            }
        }
    }
    let subject = in_loop.sequence.as_str();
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
    Some(GuardedArmGap {
        discriminator: in_loop.condition.clone(),
        observed_values,
        reason: format!(
            "every strong related test input binds {} to elements that all fail `{}` (observed {} values: {}); the line inside the `if` in the loop never runs under an observed input",
            in_loop.sequence,
            in_loop.condition,
            in_loop.sequence,
            observed.join(", ")
        ),
        chained_receiver: false,
        no_input_runs: false,
        some_call_raises: false,
    })
}

/// How the reason of a changed-loop-condition gap starts; the classifier
/// words the finding by it.
pub(super) const LOOP_CONDITION_REASON: &str =
    "every element the strong related test calls pass gets the same answer from";

/// Evidence that a changed `if` condition on a loop element gives every
/// observed element the answer the old condition gave (#23715). The changed
/// line is the `if` that opens the body of a `for` over an owner parameter,
/// and both its old and its new text compare the element with one literal:
/// `if x > 10:` edited to `if x >= 10:`. When every element of every literal
/// sequence a strong call binds is decided the same way by both, the loop
/// takes the same path for each, so no strong oracle can notice the edit.
/// Returns `None`, keeping the verdict, when either side is another shape,
/// when some element is decided differently or cannot be decided, and under
/// every limit of [`observed_element_rows`].
pub(super) fn python_in_loop_condition_same_answer_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    old_line_text: Option<&str>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    tests: &[PythonTest],
) -> Option<GuardedArmGap> {
    // A call of the owner from its own body passes elements no row holds. A
    // decorator may keep the owner for a caller that never names it (a
    // registry) or run it with arguments of its own.
    if owner.term_facts.calls_own_name() || !owner.decorators.is_empty() {
        return None;
    }
    let lines: Vec<&str> = owner_source.lines().collect();
    let if_index = changed_line.checked_sub(1)?;
    let changed = lines.get(if_index)?;
    let old = old_line_text?;
    if owner.start_line == 0 || leading_whitespace(old) != leading_whitespace(changed) {
        return None;
    }
    let body_start = owner_body_start(owner_source, owner);
    let if_indent = leading_whitespace(changed);
    let for_index = (body_start..if_index).rev().find(|index| {
        let raw = lines[*index];
        is_code(raw) && leading_whitespace(raw) < if_indent
    })?;
    if !strip_comment(lines[for_index].trim()).starts_with("for ") {
        return None;
    }
    let in_loop = in_loop_if_between(owner, &lines, if_index, for_index)?;
    let old_text = strip_comment(old.trim()).trim_end();
    let old_condition = old_text.strip_prefix("if ")?.strip_suffix(':')?.trim();
    let (old_operator, old_bound, old_on_left) =
        element_comparison(old_condition, &in_loop.element)?;
    if old_condition == in_loop.condition {
        return None;
    }
    // The owner's own file may call it, wrap it or rebind it after the `def`.
    // An export list (`__all__ = ["tally"]`, or one quoted name on a line of
    // it) only names it.
    let named_in_its_file = owner_source.lines().enumerate().any(|(index, line)| {
        let code = strip_comment(line).trim();
        let export = code.starts_with("__all__")
            || code
                .trim_end_matches(',')
                .trim_matches(|quote| quote == '"' || quote == '\'')
                == owner.name;
        index + 1 != owner.start_line
            && !export
            && super::added_condition::mentions(code, &owner.name) > 0
    });
    if named_in_its_file {
        return None;
    }
    let rows = observed_element_rows(
        owner,
        owner_source,
        &lines,
        &in_loop,
        related_candidates,
        focus,
    )?;
    let decide = |element: &str, operator: &str, bound: &str, on_left: bool| {
        if on_left {
            compare_literal_values(element, operator, bound)
        } else {
            compare_literal_values(bound, operator, element)
        }
    };
    for row in &rows {
        for element in row.elements.get(&in_loop.sequence)? {
            let before = decide(element, &old_operator, &old_bound, old_on_left)?;
            let after = decide(
                element,
                &in_loop.operator,
                &in_loop.bound,
                in_loop.element_on_left,
            )?;
            if before != after {
                return None;
            }
        }
    }
    // A parametrized or looped case hands the test a name, and the test may
    // change the list before the call (`xs.append(10)`), so only a call
    // written with its display is read.
    if rows.iter().any(|row| row.expansion.is_some()) {
        return None;
    }
    // A test that names the owner anywhere but in a read call (a weaker
    // assertion, a helper, a fixture, an alias, `partial`, `map`) may pass
    // the very element the two conditions decide differently.
    if !super::added_condition::every_test_mention_is_a_row(owner, tests, &rows) {
        return None;
    }
    // Code outside the test functions runs too: a helper, a fixture, a
    // `setUp`, a module-level value or a class attribute. A file whose code
    // there names the owner, or that was not read, keeps the verdict.
    let named_outside_tests = tests.iter().any(|test| {
        test.constant_rebinding
            .outside_test_names
            .as_deref()
            .is_none_or(|names| {
                names.iter().any(|name| {
                    name == &owner.name
                        || test
                            .imports
                            .iter()
                            .any(|import| import.imported == owner.name && &import.alias == name)
                })
            })
    });
    if named_outside_tests {
        return None;
    }
    let subject = in_loop.sequence.as_str();
    // The rows hold a display's items as elements, not as a scalar binding.
    let display = |row: &super::boundary::CallRow| {
        row.elements
            .get(subject)
            .map(|elements| format!("[{}]", elements.join(", ")))
    };
    let mut observed_values: Vec<LocatedValueFact> = rows
        .iter()
        .filter_map(|row| {
            display(row).map(|value| LocatedValueFact {
                file: Some(row.file.clone()),
                line: row.line,
                text: row.text.clone(),
                value: format!("{subject} = {value}"),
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
    let mut observed: Vec<String> = rows.iter().filter_map(display).collect();
    observed.sort();
    observed.dedup();
    // An element the two comparisons provably decide differently, when one of
    // the two literals or an integer beside them is such an element. Two
    // conditions that no element tells apart (`x == 1` and `x == True`) name
    // none.
    let mut candidates = vec![old_bound.clone(), in_loop.bound.clone()];
    for bound in [&old_bound, &in_loop.bound] {
        if let Ok(number) = bound.parse::<i64>() {
            candidates.extend(
                [number.checked_sub(1), number.checked_add(1)]
                    .into_iter()
                    .flatten()
                    .map(|near| near.to_string()),
            );
        }
    }
    let telling = candidates.into_iter().find(|candidate| {
        let before = decide(candidate, &old_operator, &old_bound, old_on_left);
        let after = decide(
            candidate,
            &in_loop.operator,
            &in_loop.bound,
            in_loop.element_on_left,
        );
        matches!((before, after), (Some(before), Some(after)) if before != after)
    });
    Some(GuardedArmGap {
        discriminator: telling.map_or_else(
            || {
                format!(
                    "an element of {subject} that `{}` and `{old_condition}` decide differently",
                    in_loop.condition
                )
            },
            |element| format!("{element} in {subject}"),
        ),
        observed_values,
        reason: format!(
            "{LOOP_CONDITION_REASON} `{}` and the earlier `{old_condition}` (observed {subject} values: {})",
            in_loop.condition,
            observed.join(", ")
        ),
        chained_receiver: false,
        no_input_runs: false,
        some_call_raises: false,
    })
}

/// The `if` arm directly inside a `for` loop that holds the changed line.
/// `None` when the line is not directly in such an arm, when the `if` is
/// not the loop body's first statement (an earlier statement may rebind
/// the element before the condition reads it), or when the loop header or
/// the condition is outside the closed readable shape.
fn enclosing_in_loop_if(
    owner: &PythonOwner,
    owner_source: &str,
    lines: &[&str],
    changed_line: usize,
) -> Option<InLoopIf> {
    let changed_index = changed_line.checked_sub(1)?;
    let changed = lines.get(changed_index)?;
    if owner.start_line == 0 || changed.trim().is_empty() {
        return None;
    }
    let body_start = owner_body_start(owner_source, owner);
    let changed_indent = leading_whitespace(changed);
    let mut indent = changed_indent;
    let mut if_index = None;
    let mut for_index = None;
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
        let text = strip_comment(trimmed).trim_end();
        if if_index.is_none() {
            if !text.starts_with("if ") {
                return None;
            }
            if_index = Some(index);
            continue;
        }
        if !text.starts_with("for ") {
            return None;
        }
        for_index = Some(index);
        break;
    }
    in_loop_if_between(owner, lines, if_index?, for_index?)
}

/// The readable `if` at `if_index` as the first statement of the `for` at
/// `for_index`, both zero-based.
fn in_loop_if_between(
    owner: &PythonOwner,
    lines: &[&str],
    if_index: usize,
    for_index: usize,
) -> Option<InLoopIf> {
    // The `if` must be the loop body's first statement.
    let first_body = (for_index + 1..if_index).find(|index| {
        let trimmed = lines[*index].trim();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    });
    if first_body.is_some() {
        return None;
    }
    let header = strip_comment(lines[for_index].trim()).trim_end();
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
    let if_text = strip_comment(lines[if_index].trim()).trim_end();
    let condition = if_text.strip_prefix("if ")?.strip_suffix(':')?.trim();
    let (operator, bound, element_on_left) = element_comparison(condition, element)?;
    Some(InLoopIf {
        for_index,
        if_index,
        sequence: sequence.to_string(),
        element: element.to_string(),
        condition: condition.to_string(),
        operator,
        bound,
        element_on_left,
    })
}

/// A condition that is one comparison of `element` with one literal: its
/// operator, the literal, and whether the element is the left operand.
fn element_comparison(condition: &str, element: &str) -> Option<(String, String, bool)> {
    if condition.contains(":=")
        || ["or", "and", "not", "if", "else"]
            .iter()
            .any(|keyword| keyword_outside_quotes(condition, keyword))
    {
        return None;
    }
    let (operator, operator_at) = single_comparison_operator(condition)?;
    let left = condition[..operator_at].trim();
    let right = condition[operator_at + operator.len()..].trim();
    let (bound, element_on_left) = if left == element {
        (right, true)
    } else if right == element {
        (left, false)
    } else {
        return None;
    };
    // The other operand must be one literal: no name (a parameter bound is
    // a different shape), call, display or compound expression.
    if bound.is_empty()
        || bound.contains('(')
        || bound.contains('[')
        || bound.contains('{')
        || (is_identifier(bound) && !matches!(bound, "True" | "False" | "None"))
        || (bound.chars().any(char::is_whitespace)
            && !((bound.starts_with('"') && bound.ends_with('"'))
                || (bound.starts_with('\'') && bound.ends_with('\''))))
    {
        return None;
    }
    Some((operator.to_string(), bound.to_string(), element_on_left))
}

/// The condition's single comparison operator and its byte offset, when
/// there is exactly one outside string literals.
fn single_comparison_operator(condition: &str) -> Option<(&str, usize)> {
    let bytes = condition.as_bytes();
    let mut quote: Option<u8> = None;
    let mut found: Option<(&str, usize)> = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(_) if byte == b'\\' => index += 1,
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'\'' || byte == b'"' => quote = Some(byte),
            None => {
                let operator = ["==", "!=", "<=", ">="]
                    .iter()
                    .find(|op| bytes[index..].starts_with(op.as_bytes()))
                    .map_or_else(
                        || match byte {
                            b'<' => Some("<"),
                            b'>' => Some(">"),
                            _ => None,
                        },
                        |op| Some(*op),
                    );
                if let Some(operator) = operator {
                    if found.is_some() {
                        return None;
                    }
                    found = Some((operator, index));
                    index += operator.len() - 1;
                }
            }
        }
        index += 1;
    }
    found
}

/// Reads whether an owner may change the sequence it iterates, so that the
/// loop sees elements other than the display a row bound.
struct SequenceReader<'a> {
    owner_source: &'a str,
    sequence: &'a str,
}

impl<'a> SequenceReader<'a> {
    /// Builtins that cannot change a list, tuple, set or dict passed as their
    /// only argument, nor hand it back under another name.
    const READ_ONLY_BUILTINS: [&'static str; 11] = [
        "len", "print", "sum", "min", "max", "any", "all", "bool", "repr", "str", "sorted",
    ];

    fn new(owner_source: &'a str, sequence: &'a str) -> Self {
        Self {
            owner_source,
            sequence,
        }
    }

    /// Whether the `for` header iterates the sequence itself. `enumerate`
    /// does, unless the module binds that name.
    fn iterates_the_sequence(&self, header: &str) -> bool {
        !header.contains("enumerate(") || builtin_is_unshadowed(self.owner_source, "enumerate")
    }

    /// Whether any code line of `range` may change the sequence.
    fn may_change_in(&self, lines: &[&str], range: std::ops::Range<usize>) -> bool {
        lines
            .get(range)
            .unwrap_or(&[])
            .iter()
            .any(|raw| is_code(raw) && self.may_change(strip_comment(raw)))
    }

    /// Whether `text` names the sequence anywhere but as the only argument of
    /// a read-only builtin. An alias (`ys = xs`), a helper call (`add(xs)`) or
    /// a method through any spelling (`(xs).append(1)`, `list.append(xs, 1)`)
    /// can all change it, so every other mention counts as a change.
    fn may_change(&self, text: &str) -> bool {
        text.match_indices(self.sequence).any(|(start, name)| {
            let (before, after) = (&text[..start], &text[start + name.len()..]);
            // `totals` or `subtotal` is another name, `self.total` another
            // binding.
            if before
                .chars()
                .next_back()
                .is_some_and(|ch| is_identifier_char(ch) || ch == '.')
                || after.chars().next().is_some_and(is_identifier_char)
            {
                return false;
            }
            !self.is_read_only_argument(before, after)
        })
    }

    fn is_read_only_argument(&self, before: &str, after: &str) -> bool {
        let Some(callee) = before.trim_end().strip_suffix('(') else {
            return false;
        };
        if !after.trim_start().starts_with(')') {
            return false;
        }
        let name_start = callee
            .char_indices()
            .rev()
            .take_while(|(_, ch)| is_identifier_char(*ch))
            .last()
            .map_or(callee.len(), |(index, _)| index);
        let (receiver, name) = callee.split_at(name_start);
        Self::READ_ONLY_BUILTINS.contains(&name)
            && !receiver.trim_end().ends_with('.')
            && builtin_is_unshadowed(self.owner_source, name)
    }
}

/// Whether the line holds code: not blank and not a comment.
fn is_code(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty() && !trimmed.starts_with('#')
}

fn is_identifier_char(ch: char) -> bool {
    crate::analysis::is_name_letter(ch) || ch == '_'
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}
