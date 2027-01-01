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
//! - the diff removes no `if`: old code that chose by a value answered some of
//!   the inputs the new condition turns away;
//! - every strong related call binds readable inputs and `X` is provably false
//!   for each of them, with every operand Python evaluates read (an `and`
//!   chain up to its first false operand, every operand once an `or` is
//!   involved): one that cannot be read may raise, which a test notices. A
//!   grouped `and` / `or` inside an operand is not read;
//! - the owner does not call itself, so no other input arrives from inside;
//! - the owner is named nowhere but in those calls and in import lines that
//!   keep its name. A helper, a fixture, another function, an alias, a
//!   renamed import, `partial`, `getattr` or a test with a weaker assertion
//!   may pass an input no row holds;
//! - the added body holds no `yield`, no compound statement or `import`,
//!   and binds only a parameter or a name the function spells nowhere else:
//!   anything more changes the function for inputs that never enter the arm;
//! - the owner is a module-level function. A method runs under names this
//!   scan never reads: a base class or a protocol calls it.
//!
//! Anything else keeps the existing verdict.

use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{strong_owner_call_rows_expanding_loops, unrebound_constants};
use super::guard_activation::GuardedArmGap;
use super::related_tests::PythonRelatedCandidate;
use super::{PythonOwner, PythonTest};
use crate::{domain::ValueContext, value_origins::LocatedValueFact as ValueFact};

/// The condition of a one-line `if X:` header.
fn header_condition(trimmed: &str) -> Option<&str> {
    let condition = trimmed.strip_prefix("if ")?.trim_end().strip_suffix(':')?;
    let condition = condition.trim();
    (!condition.is_empty() && !condition.contains('#')).then_some(condition)
}

/// Whether a removed line chose between two answers, by an `if` header or a
/// conditional expression. The observed inputs may then have run its other one.
pub(super) fn chooses(removed: &str) -> bool {
    let code = removed.trim();
    !code.starts_with('#') && (code.starts_with("if ") || code.contains(" if "))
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
                        || trimmed
                            .strip_prefix("else")
                            .is_some_and(|rest| rest.trim_start().starts_with(':'))));
        }
        if !is_added(index + 1) || removed_has(trimmed) {
            return false;
        }
        body_lines += 1;
    }
    body_lines > 0
}

/// How often `name` stands in `text` as a whole identifier.
pub(super) fn mentions(text: &str, name: &str) -> usize {
    let is_ident = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    text.match_indices(name)
        .filter(|(start, _)| {
            let end = start + name.len();
            (*start == 0 || !is_ident(text.as_bytes()[start - 1]))
                && !text.as_bytes().get(end).is_some_and(|byte| is_ident(*byte))
        })
        .count()
}

/// Whether an import line binds `name` under another name, or holds a
/// second statement that may use it.
fn import_hides_a_use(line: &str, name: &str) -> bool {
    let is_ident = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    line.contains(';')
        || line.match_indices(name).any(|(start, _)| {
            let before = &line[..start];
            let after = &line[start + name.len()..];
            !before.ends_with(is_ident)
                && after
                    .trim_start()
                    .strip_prefix("as")
                    .filter(|rest| rest.starts_with(char::is_whitespace))
                    .is_some_and(|rest| {
                        after.starts_with(char::is_whitespace)
                            && rest.trim_start().split(|ch| !is_ident(ch)).next() != Some(name)
                    })
        })
}

/// Whether the workspace names the owner only on its own `def` line, on
/// import lines that keep its name and inside test functions. Any other mention (a helper, a
/// fixture, another production function) may call it with an input no test
/// call row holds.
pub(super) fn owner_named_only_in_tests<'s>(
    owner: &PythonOwner,
    sources: impl Iterator<Item = (&'s std::path::Path, &'s str)>,
    tests: &[PythonTest],
) -> bool {
    let name = owner.name.as_str();
    if name.is_empty() {
        return false;
    }
    for (file, source) in sources {
        if !source.contains(name) {
            continue;
        }
        let own_file = file == std::path::Path::new(&owner.file);
        // Inside the parentheses of a wrapped `from x import (` statement.
        let mut wrapped_import = false;
        let index_of_lines = super::line_index::line_index(source);
        for (index, line) in source.lines().enumerate() {
            // A line of a multi-line string is prose, never an import.
            let in_string = index_of_lines
                .triple(index)
                .is_none_or(|(masked, _)| masked);
            let starts_import = !in_string && {
                let trimmed = line.trim_start();
                trimmed.starts_with("from ") || trimmed.starts_with("import ")
            };
            let in_import = wrapped_import || starts_import;
            if in_import {
                // `as` split from its name by a line break hides a rename.
                let text = line.trim();
                if text.starts_with("as ") || text.ends_with(" as") || text.ends_with('\\') {
                    return false;
                }
            }
            if starts_import {
                wrapped_import = line.contains('(');
            }
            if wrapped_import && line.contains(')') {
                wrapped_import = false;
            }
            if mentions(line, name) == 0 {
                continue;
            }
            if in_import {
                if import_hides_a_use(line, name) {
                    return false;
                }
                continue;
            }
            let number = index + 1;
            let trimmed = line.trim_start();
            let own_def = own_file
                && (owner.start_line..=owner.end_line).contains(&number)
                && trimmed
                    .strip_prefix("async ")
                    .unwrap_or(trimmed)
                    .strip_prefix("def ")
                    .is_some_and(|rest| rest.trim_start().starts_with(name));
            if own_def {
                if trimmed.len() != line.len() {
                    // A method or a nested function: a base class, a
                    // protocol or the enclosing function may call it under
                    // no spelling this scan reads (`json.dumps(o, cls=Enc)`
                    // runs `Enc.default`).
                    return false;
                }
                continue;
            }
            let in_test = tests.iter().any(|test| {
                test.file == file
                    && (test.line..test.line + test.body_text.lines().count()).contains(&number)
            });
            if !in_test {
                return false;
            }
        }
    }
    true
}

/// Whether the added body changes what the function does for an input that
/// never enters it. A `yield` makes the function a generator; a name the
/// body binds becomes a local of the whole function, so a read of the module
/// or builtin of that name elsewhere raises `UnboundLocalError`. Both fail a
/// test whatever the condition says. Only plain statements that bind a
/// parameter, or a name the function spells nowhere else, are let through.
fn added_body_changes_the_rest(owner: &PythonOwner, source: &str, header_index: usize) -> bool {
    const REFUSED: [&str; 16] = [
        "yield", "import", "del", "global", "nonlocal", "for", "with", "while", "try", "match",
        "def", "class", "lambda", "async", "await", "except",
    ];
    let all: Vec<&str> = source.lines().collect();
    let indent = |line: &str| line.len() - line.trim_start().len();
    let runs = |line: &str| !matches!(line.trim_start().chars().next(), None | Some('#'));
    let Some(header) = all.get(header_index) else {
        return true;
    };
    let body_end = all
        .iter()
        .enumerate()
        .skip(header_index + 1)
        .find(|(_, line)| runs(line) && indent(line) <= indent(header))
        .map_or(all.len(), |(index, _)| index);
    let body = header_index + 1..body_end;
    let owner_lines = owner.start_line.saturating_sub(1)..owner.end_line.min(all.len());
    let is_parameter = |name: &str| {
        owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == name)
    };
    for line in all.get(body.clone()).unwrap_or(&[]) {
        if !runs(line) {
            continue;
        }
        // A `;` holds a second statement, and `name: type` alone makes the
        // name local. Neither is read further.
        let annotation_only = !line.contains('=')
            && line.split_once(':').is_some_and(|(name, kind)| {
                let name = name.trim();
                !kind.trim().is_empty()
                    && name != "else"
                    && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
            });
        if line.contains(":=")
            || line.contains(';')
            || annotation_only
            || REFUSED.iter().any(|word| mentions(line, word) > 0)
        {
            return true;
        }
        // The targets of an assignment: the text before the last `=` that is
        // no part of a comparison and stands outside every bracket (a call
        // keyword and a default are inside one).
        let bytes = line.as_bytes();
        let mut depth = 0usize;
        let mut last = None;
        for (at, byte) in bytes.iter().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b'=' if depth == 0 && bytes.get(at + 1) != Some(&b'=') => {
                    let before = |back: usize| at.checked_sub(back).map(|index| bytes[index]);
                    let shift = matches!(
                        (before(2), before(1)),
                        (Some(b'<'), Some(b'<')) | (Some(b'>'), Some(b'>'))
                    );
                    if shift || !matches!(before(1), Some(b'=' | b'!' | b'<' | b'>')) {
                        last = Some(at);
                    }
                }
                _ => {}
            }
        }
        let Some(at) = last else {
            continue;
        };
        let targets = &line[..at];
        for target in targets.split([',', '=']) {
            let name = target
                .trim_end_matches(|ch: char| "+-*/%&|^@<>".contains(ch))
                .trim()
                .trim_matches(['(', ')', '[', ']', '*', ' ']);
            let plain =
                !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_');
            if !plain {
                // An attribute, an item or a call keyword: no new local, or
                // not a shape this reads.
                if name.contains(['.', '[']) {
                    continue;
                }
                return true;
            }
            if is_parameter(name) {
                continue;
            }
            let named_elsewhere = owner_lines.clone().any(|index| {
                !body.contains(&index)
                    && all
                        .get(index)
                        .is_some_and(|other| mentions(other, name) > 0)
            });
            if named_elsewhere {
                return true;
            }
        }
    }
    false
}

/// Whether every mention of the owner in a test is one of the calls `rows`
/// read. A test without a strong row, an alias, `partial`, `getattr` or a
/// second call on the line may run the owner with an input no row holds.
pub(super) fn every_test_mention_is_a_row(
    owner: &PythonOwner,
    tests: &[PythonTest],
    rows: &[super::boundary::CallRow],
) -> bool {
    // The rows are counted once per line, so a suite of thousands of tests
    // stays linear.
    let mut written: std::collections::HashMap<(&std::path::Path, usize), usize> =
        std::collections::HashMap::new();
    for row in rows {
        *written.entry((row.file.as_path(), row.line)).or_default() += 1;
    }
    tests.iter().all(|test| {
        let mut spellings = vec![owner.name.as_str()];
        spellings.extend(
            test.imports
                .iter()
                .filter(|import| import.imported == owner.name)
                .map(|import| import.alias.as_str()),
        );
        spellings.sort_unstable();
        spellings.dedup();
        if !spellings.iter().any(|name| test.body_text.contains(name)) {
            return true;
        }
        test.body_text.lines().enumerate().all(|(offset, line)| {
            let trimmed = line.trim_start();
            if (trimmed.starts_with("from ") || trimmed.starts_with("import "))
                && !import_hides_a_use(line, &owner.name)
            {
                return true;
            }
            let named: usize = spellings.iter().map(|name| mentions(line, name)).sum();
            named == 0
                || named
                    <= written
                        .get(&(test.file.as_path(), test.line + offset))
                        .copied()
                        .unwrap_or(0)
        })
    })
}

/// How the reason of an added-condition gap starts; the classifier words the
/// finding by it.
pub(super) const ADDED_CONDITION_REASON: &str =
    "no strong related test input satisfies the added condition";

/// Evidence that the added `if` header at the 1-based `header_line` holds for
/// no strong related call. The caller establishes that the arm is all new
/// ([`added_if_arm_is_all_new`]).
pub(super) fn python_added_condition_gap(
    owner: &PythonOwner,
    owner_source: &str,
    header_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    tests: &[PythonTest],
) -> Option<GuardedArmGap> {
    if owner.term_facts.calls_own_name() {
        return None;
    }
    let lines = super::line_index::line_index(owner_source);
    let header_index = header_line.checked_sub(1)?;
    let condition = header_condition(lines.line(header_index)?.trim())?.to_string();
    if added_body_changes_the_rest(owner, owner_source, header_index) {
        return None;
    }
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_expanding_loops(owner, &constants, related_candidates, focus);
    if rows.is_empty() || gaps || !every_test_mention_is_a_row(owner, tests, &rows) {
        return None;
    }
    let holds = |text: &str, row: &super::boundary::CallRow| {
        super::guard_atoms::guard_condition_holds(
            owner,
            text,
            header_index,
            row,
            &constants,
            owner_source,
        )
    };
    // Python stops at the first operand that decides the condition, and an
    // operand it does evaluate may raise. A call stays on its old path only
    // when every operand it evaluates is read: up to the first false one of
    // an `and` chain, or all of them once an `or` is involved.
    let disjuncts = super::guard_atoms::split_top_level(&condition, " or ");
    let conjuncts = super::guard_atoms::split_top_level(&condition, " and ");
    // The reader answers for a grouped `(a and b)` as a whole, which hides
    // an operand of the group that raises first.
    let grouped = disjuncts
        .iter()
        .flat_map(|disjunct| super::guard_atoms::split_top_level(disjunct, " and "))
        .any(|operand| {
            // Words inside a string literal are no operators.
            let mut quote = None;
            let code: String = operand
                .chars()
                .map(|ch| match quote {
                    Some(open) if ch == open => {
                        quote = None;
                        ch
                    }
                    Some(_) => '_',
                    None if ch == '"' || ch == '\'' => {
                        quote = Some(ch);
                        ch
                    }
                    None => ch,
                })
                .collect();
            code.contains(" and ") || code.contains(" or ")
        });
    if grouped {
        return None;
    }
    let never_holds = rows.iter().all(|row| {
        if holds(&condition, row) != Some(false) {
            return false;
        }
        if disjuncts.len() > 1 {
            return disjuncts
                .iter()
                .flat_map(|disjunct| super::guard_atoms::split_top_level(disjunct, " and "))
                .all(|operand| holds(operand.trim(), row).is_some());
        }
        if conjuncts.len() < 2 {
            return true;
        }
        for operand in &conjuncts {
            match holds(operand.trim(), row) {
                Some(false) => return true,
                Some(true) => {}
                None => return false,
            }
        }
        false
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
            "{ADDED_CONDITION_REASON} `{condition}`, so each observed input runs the code it ran before the change"
        ),
        discriminator: condition,
        observed_values,
        chained_receiver: false,
        no_input_runs: false,
        some_call_raises: false,
    })
}
