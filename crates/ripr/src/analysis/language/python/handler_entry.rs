//! `try` statement entry evidence for the Python preview adapter (#17965;
//! extends RIPR-SPEC-0260).
//!
//! `guard_activation.rs` proves that a changed line inside an `if` arm never
//! runs under any observed input. An `except` handler and the `else` clause of
//! a `try` statement hide an edit the same way: the handler runs only when the
//! `try` body raises, the `else` clause only when it does not. A happy-path
//! test (`to_int("4") == 4`) passes with any edit to the handler.
//!
//! This reader proves non-entry and nothing else. It engages only when the
//! whole `try` body is a few one-line statements whose only expressions that
//! can raise are, on a bare owner parameter the owner has not rebound:
//!
//! - `int(p)` and `float(p)` with the builtin intact;
//! - `TABLE[p]` on a module-level literal dict nothing mutates.
//!
//! and every strong related call binds that parameter to a literal whose
//! outcome is certain (`int("4")` completes, `int("x")` raises, a held key
//! completes, a missing key raises). Anything else fails open and keeps the
//! existing verdict: a `try` body with any other statement, a call or
//! attribute this vocabulary does not hold, a `try` inside a loop, `with`,
//! `match` or nested scope, a literal with a prefix, escape, whitespace or
//! sign the conversion rules would need care for, or a strong call no row
//! binds.
//!
//! Real-mutant data decided the direction (#17965): on the schema package
//! every one of 123 `exposed` mutants inside a handler or `try ... else` was
//! caught by the suite, so "entry not shown" is not evidence of a gap. Only a
//! proof that no observed input enters withholds credit.

use super::PythonOwner;
use super::arm_activation::{
    ScalarKind, builtin_names_intact, closes_cleanly, literal_table_keys, scalar_kind,
    strip_comment, table_mutated,
};
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{CallRow, strong_owner_call_rows_with_gaps, unrebound_constants};
use super::guard_activation::{
    GuardedArmGap, compare_literal_values, leading_whitespace, owner_body_start,
    parameter_rebound_before,
};
use super::module_constants::mentions_identifier;
use super::related_tests::PythonRelatedCandidate;
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact;

/// Longest digit run a numeric conversion is read for. Longer inputs can
/// overflow a float or hit the interpreter's int-string limit.
const MAX_DIGITS: usize = 15;

/// Which clause of the `try` statement holds the changed line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Clause {
    /// An `except` handler: runs only when the `try` body raises.
    Handler,
    /// The `else` clause: runs only when the `try` body completes.
    Else,
}

/// One expression in the `try` body that can raise.
enum Probe {
    /// `int(p)` or `float(p)`.
    Convert {
        function: &'static str,
        parameter: String,
    },
    /// `TABLE[p]` with the table's literal keys.
    Lookup {
        table: String,
        parameter: String,
        keys: Vec<String>,
    },
}

impl Probe {
    fn parameter(&self) -> &str {
        match self {
            Probe::Convert { parameter, .. } | Probe::Lookup { parameter, .. } => parameter,
        }
    }

    fn text(&self) -> String {
        match self {
            Probe::Convert {
                function,
                parameter,
            } => format!("{function}({parameter})"),
            Probe::Lookup {
                table, parameter, ..
            } => format!("{table}[{parameter}]"),
        }
    }
}

/// One statement of a readable `try` body.
struct Step {
    probe: Option<Probe>,
    returns: bool,
}

/// How one observed row leaves the `try` body.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Exit {
    /// A probe raises: a handler may run, the `else` clause does not.
    Raises,
    /// A `return` runs: neither a handler nor the `else` clause runs.
    Returns,
    /// The body runs to its end: the `else` clause runs, no handler does.
    Completes,
}

/// Evidence that the changed line sits in an `except` handler or a
/// `try ... else` clause no strong related call enters. Returns `None` when
/// the line is in neither, when any observed input may enter the clause, or
/// when static evidence cannot read the `try` body.
pub(super) fn python_unentered_try_clause_gap(
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    let lines: Vec<&str> = owner_source.lines().collect();
    let (clause, try_index, header) =
        enclosing_try_clause(owner, owner_source, &lines, changed_line)?;
    let steps = try_body_steps(owner, owner_source, &lines, try_index, related_candidates)?;
    // A straight-line body that returns never completes, so no input reaches
    // the `else` clause: "add an input where the body does not raise" would
    // be advice nobody can follow (#19504).
    let no_input_runs = matches!(clause, Clause::Else) && steps.iter().any(|step| step.returns);
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_with_gaps(owner, &constants, related_candidates, focus);
    if rows.is_empty() || gaps {
        // The premise is "EVERY strong call provably stays out of the
        // clause", which readable rows alone cannot establish.
        return None;
    }
    let mut decisive: Option<&Probe> = None;
    for row in &rows {
        let (exit, probe) = row_exit(&steps, row)?;
        let stays_out = match clause {
            Clause::Handler => exit != Exit::Raises,
            Clause::Else => exit != Exit::Completes,
        };
        if !stays_out {
            return None;
        }
        decisive = decisive.or(probe);
    }
    let named = decisive.or_else(|| steps.iter().find_map(|step| step.probe.as_ref()))?;
    let subject = named.parameter();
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
    let (discriminator, reason) = match clause {
        Clause::Handler => (
            format!("{} raises", named.text()),
            format!(
                "every strong related test input lets the `try` body finish without raising (observed {subject} values: {}); the `{header}` handler never runs under an observed input",
                observed.join(", ")
            ),
        ),
        Clause::Else if no_input_runs => (
            "the `try` body finishes without returning".to_string(),
            "the `try` body returns whenever it does not raise, so the `else` clause of the `try` runs under no input".to_string(),
        ),
        Clause::Else => (
            format!("{} does not raise", named.text()),
            format!(
                "every strong related test input leaves the `try` body early (observed {subject} values: {}); the `else` clause of the `try` never runs under an observed input",
                observed.join(", ")
            ),
        ),
    };
    Some(GuardedArmGap {
        discriminator,
        observed_values,
        reason,
        chained_receiver: false,
        no_input_runs,
        inserted_header: false,
        some_call_raises: false,
    })
}

/// The innermost `except` handler or `try ... else` clause that holds the
/// changed line: the clause, the zero-based index of its `try:` line and the
/// handler header text. `None` when the line is in neither, or when a block
/// this reader does not follow (a loop, `with`, `match`, nested `def` or
/// `class`) sits between the changed line and the owner.
fn enclosing_try_clause<'a>(
    owner: &PythonOwner,
    owner_source: &str,
    lines: &[&'a str],
    changed_line: usize,
) -> Option<(Clause, usize, &'a str)> {
    let changed_index = changed_line.checked_sub(1)?;
    let changed = lines.get(changed_index)?;
    if owner.start_line == 0 || changed.trim().is_empty() {
        return None;
    }
    let body_start = owner_body_start(owner_source, owner);
    let mut indent = leading_whitespace(changed);
    let mut found: Option<(Clause, usize, &'a str)> = None;
    for index in (body_start..changed_index).rev() {
        let raw = lines[index];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || leading_whitespace(raw) >= indent {
            continue;
        }
        indent = leading_whitespace(raw);
        let header = strip_comment(trimmed).trim_end();
        let keyword = header_keyword(header)?;
        if found.is_none() {
            let clause = match keyword {
                "except" => Some(Clause::Handler),
                "else" => Some(Clause::Else),
                _ => None,
            };
            if let Some(clause) = clause
                && let Some(try_index) = try_line(lines, body_start, index, clause)
            {
                found = Some((clause, try_index, header.trim_end_matches(':').trim_end()));
            }
        }
    }
    found
}

/// The block keyword of a header line this reader may walk through, or `None`
/// for any other line (which ends the read).
fn header_keyword(header: &str) -> Option<&'static str> {
    if !header.ends_with(':') {
        return None;
    }
    ["if", "elif", "else", "try", "except", "finally"]
        .into_iter()
        .find(|keyword| {
            header.strip_prefix(keyword).is_some_and(|rest| {
                rest.starts_with([' ', ':', '(']) || (*keyword == "except" && rest.starts_with('*'))
            })
        })
}

/// The zero-based index of the `try:` line the clause header at `clause_index`
/// belongs to. Between the two only `except` headers may sit at that indent,
/// so an `else:` of an `if`, `for` or `while` is never read as a `try` clause.
fn try_line(
    lines: &[&str],
    body_start: usize,
    clause_index: usize,
    clause: Clause,
) -> Option<usize> {
    let indent = leading_whitespace(lines.get(clause_index)?);
    let mut handlers = usize::from(clause == Clause::Handler);
    for index in (body_start..clause_index).rev() {
        let raw = lines[index];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let line_indent = leading_whitespace(raw);
        if line_indent > indent {
            continue;
        }
        if line_indent < indent {
            return None;
        }
        let header = strip_comment(trimmed).trim_end();
        match header_keyword(header)? {
            "except" => handlers += 1,
            "try" if header == "try:" && handlers > 0 => return Some(index),
            _ => return None,
        }
    }
    None
}

/// The statements of the `try` body opened at `try_index`, when every one is
/// in the closed vocabulary. `None` for anything else.
fn try_body_steps(
    owner: &PythonOwner,
    owner_source: &str,
    lines: &[&str],
    try_index: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<Vec<Step>> {
    let try_indent = leading_whitespace(lines.get(try_index)?);
    let mut steps = Vec::new();
    let mut body_indent = None;
    let mut assigned: Vec<&str> = Vec::new();
    for raw in lines.get(try_index + 1..)? {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = leading_whitespace(raw);
        if indent <= try_indent {
            break;
        }
        if *body_indent.get_or_insert(indent) != indent {
            return None;
        }
        let statement = strip_comment(trimmed).trim_end();
        if statement.contains(';')
            || statement.contains('\\')
            || statement.contains(":=")
            || !closes_cleanly(statement)
        {
            return None;
        }
        let mut target_name = None;
        let (expression, returns) = if statement == "pass" {
            steps.push(Step {
                probe: None,
                returns: false,
            });
            continue;
        } else if statement == "return" {
            steps.push(Step {
                probe: None,
                returns: true,
            });
            continue;
        } else if let Some(rest) = statement.strip_prefix("return ") {
            (rest.trim(), true)
        } else if let Some((target, value)) = statement.split_once(" = ")
            && is_identifier(target.trim())
        {
            target_name = Some(target.trim());
            (value.trim(), false)
        } else {
            (statement, false)
        };
        let probe = if is_inert(expression, owner, &assigned) {
            None
        } else {
            let probe = read_probe(
                expression,
                owner,
                owner_source,
                try_index,
                related_candidates,
            )?;
            // A parameter the body assigned on an earlier line no longer
            // holds the value the call bound.
            if assigned.contains(&probe.parameter()) {
                return None;
            }
            Some(probe)
        };
        assigned.extend(target_name);
        steps.push(Step { probe, returns });
    }
    steps
        .iter()
        .any(|step| step.probe.is_some())
        .then_some(steps)
}

/// An expression that cannot raise: a scalar literal, an owner parameter or a
/// name the `try` body assigned on an earlier line.
fn is_inert(expression: &str, owner: &PythonOwner, assigned: &[&str]) -> bool {
    scalar_kind(expression).is_some()
        || (is_identifier(expression)
            && (assigned.contains(&expression)
                || owner
                    .parameters
                    .iter()
                    .any(|parameter| parameter.name == expression)))
}

fn read_probe(
    expression: &str,
    owner: &PythonOwner,
    owner_source: &str,
    try_index: usize,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<Probe> {
    let is_free_parameter = |name: &str| {
        owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == name)
            && !parameter_rebound_before(owner_source, owner.start_line, try_index, name)
            && !scope_statement_names(owner_source, owner, name)
    };
    for function in ["int", "float"] {
        if let Some(argument) = expression
            .strip_prefix(function)
            .and_then(|rest| rest.strip_prefix('('))
            .and_then(|rest| rest.strip_suffix(')'))
        {
            let argument = argument.trim();
            if !is_identifier(argument)
                || !is_free_parameter(argument)
                || !builtin_names_intact(owner, owner_source, &[function])
            {
                return None;
            }
            return Some(Probe::Convert {
                function,
                parameter: argument.to_string(),
            });
        }
    }
    let (table, key) = expression.strip_suffix(']')?.split_once('[')?;
    let (table, key) = (table.trim(), key.trim());
    if !is_identifier(table) || !is_identifier(key) || !is_free_parameter(key) {
        return None;
    }
    // The table must be one that no test and no other owner code can change.
    let mutated_by_test = related_candidates.iter().any(|candidate| {
        let test = candidate.test;
        mentions_identifier(&test.body_text, table)
            || test
                .fixture_defs
                .iter()
                .any(|fixture| mentions_identifier(&fixture.body_text, table))
            || test.constant_rebinding.assigns_attribute(table)
            || test.constant_rebinding.rebinds(table)
    });
    let shadowed_in_owner = owner
        .parameters
        .iter()
        .any(|parameter| parameter.name == table)
        || parameter_rebound_before(owner_source, owner.start_line, try_index, table)
        || scope_statement_names(owner_source, owner, table);
    if mutated_by_test || shadowed_in_owner || subscript_table_mutated(owner_source, table) {
        return None;
    }
    let keys = literal_table_keys(owner_source, table)?;
    Some(Probe::Lookup {
        table: table.to_string(),
        parameter: key.to_string(),
        keys,
    })
}

/// [`table_mutated`] counts every use that is not `.get(`. A `TABLE[k]` read
/// is what this reader is about, so the same scan runs with each plain
/// subscript read rewritten to a `.get(` call first. A subscript store
/// (`TABLE[k] = v`), `del` or augmented store keeps its spelling and still
/// counts as a mutation.
fn subscript_table_mutated(source: &str, table: &str) -> bool {
    let mut rewritten = String::with_capacity(source.len());
    for line in source.lines() {
        let trimmed = line.trim_start();
        let reads_only = !["del ", "for ", "async for ", "with ", "async with "]
            .iter()
            .any(|prefix| trimmed.starts_with(prefix))
            && !line_stores_subscript(line, table);
        if reads_only {
            rewritten.push_str(&line.replace(&format!("{table}["), &format!("{table}.get(")));
        } else {
            rewritten.push_str(line);
        }
        rewritten.push('\n');
    }
    table_mutated(&rewritten, table)
}

/// Whether `line` stores through `table[...]` (plain or augmented).
fn line_stores_subscript(line: &str, table: &str) -> bool {
    let needle = format!("{table}[");
    line.match_indices(&needle).any(|(start, _)| {
        let rest = &line[start + needle.len()..];
        let mut depth = 1usize;
        for (offset, ch) in rest.char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        let after = rest[offset + 1..].trim_start();
                        let plain = after.starts_with('=') && !after.starts_with("==");
                        let augmented = after.split_once('=').is_some_and(|(operator, _)| {
                            !operator.is_empty()
                                && operator.len() <= 3
                                && operator.chars().all(|ch| "+-*/%&|^<>@".contains(ch))
                                && !matches!(operator, "<" | ">")
                        });
                        // `TABLE[k], other = ..`, `TABLE[k]: int = ..` and
                        // `(TABLE[k]) = ..` store as well. A `,`, `:`, `)`
                        // or `]` followed by any assignment sign is read as
                        // a store; a keyword argument in a call that only
                        // reads the table over-reads, which keeps credit.
                        let target_list = after.starts_with([',', ':', ')', ']'])
                            && assignment_sign_follows(after);
                        return plain
                            || augmented
                            || target_list
                            || after.starts_with('[')
                            || after.starts_with('.');
                    }
                }
                _ => {}
            }
        }
        true
    })
}

/// Whether `text` holds a `=` that is not part of `==`, `!=`, `<=` or `>=`.
fn assignment_sign_follows(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.iter().enumerate().any(|(index, byte)| {
        *byte == b'='
            && bytes.get(index + 1) != Some(&b'=')
            && !matches!(
                index.checked_sub(1).and_then(|before| bytes.get(before)),
                Some(b'=' | b'!' | b'<' | b'>')
            )
    })
}

/// Whether the owner body names `name` in a `global`, `nonlocal` or `del`
/// statement, any of which changes what the name reads.
fn scope_statement_names(owner_source: &str, owner: &PythonOwner, name: &str) -> bool {
    owner_source
        .lines()
        .skip(owner.start_line)
        .take(owner.end_line.saturating_sub(owner.start_line))
        .any(|line| {
            let trimmed = line.trim_start();
            ["global ", "nonlocal ", "del "]
                .iter()
                .any(|prefix| trimmed.starts_with(prefix))
                && mentions_identifier(trimmed, name)
        })
}

/// How `row` leaves the `try` body and the probe that decided it; `None`
/// when a probe's outcome on the row's input is not certain.
fn row_exit<'a>(steps: &'a [Step], row: &CallRow) -> Option<(Exit, Option<&'a Probe>)> {
    let mut last = None;
    for step in steps {
        if let Some(probe) = &step.probe {
            let value = &row.bindings.get(probe.parameter())?.value;
            if probe_raises(probe, value)? {
                return Some((Exit::Raises, Some(probe)));
            }
            last = Some(probe);
        }
        if step.returns {
            return Some((Exit::Returns, last));
        }
    }
    Some((Exit::Completes, last))
}

/// Whether `probe` raises on the literal `value`; `None` when static
/// evidence cannot tell.
fn probe_raises(probe: &Probe, value: &str) -> Option<bool> {
    match probe {
        Probe::Convert { function, .. } => conversion_raises(function, value),
        Probe::Lookup { keys, .. } => {
            scalar_kind(value)?;
            let mut unknown = false;
            for held in keys {
                match compare_literal_values(value, "==", held) {
                    Some(true) => return Some(false),
                    Some(false) => {}
                    None => unknown = true,
                }
            }
            (!unknown).then_some(true)
        }
    }
}

/// Whether `int(value)` or `float(value)` raises for a scalar literal.
/// Read only for short plain spellings: an unsigned ASCII digit run (with
/// one `.` for a float literal or a `float` string), `True`/`False`, `None`,
/// and for `int` a string of ASCII letters and digits holding a letter.
fn conversion_raises(function: &str, value: &str) -> Option<bool> {
    let digits = |text: &str| {
        !text.is_empty()
            && text.len() <= MAX_DIGITS
            && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    let decimal = |text: &str| {
        text.split_once('.')
            .is_some_and(|(whole, fraction)| digits(whole) && digits(fraction))
    };
    match scalar_kind(value)? {
        ScalarKind::None => Some(true),
        ScalarKind::Bool => Some(false),
        ScalarKind::Int => digits(value).then_some(false),
        ScalarKind::Float => decimal(value).then_some(false),
        ScalarKind::Str => {
            let content = value.get(1..value.len().checked_sub(1)?)?;
            if digits(content) || (function == "float" && decimal(content)) {
                return Some(false);
            }
            // `int` reads base 10 here, so any ASCII letter makes the text
            // unparseable. `float` accepts words (`nan`, `inf`, `1e3`), so
            // nothing is concluded for it.
            (function == "int"
                && !content.is_empty()
                && content.bytes().all(|byte| byte.is_ascii_alphanumeric())
                && content.bytes().any(|byte| byte.is_ascii_alphabetic()))
            .then_some(true)
        }
    }
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}
