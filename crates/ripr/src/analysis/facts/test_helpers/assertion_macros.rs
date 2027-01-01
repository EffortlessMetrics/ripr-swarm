//! Same-file assertion macros called from tests (#9122).
//!
//! `assert_next_eq!(io, frame)` defined by a local `macro_rules!` hides its
//! assertion inside a token tree, so the test read as having no assertion.
//! This producer credits the call only from the macro's own transcriber text:
//!
//! - every arm of the unique, scoped, un-gated definition must itself show
//!   an assertion the ordinary extractor recognizes (`assert!`,
//!   `assert_eq!`, ...). A macro that only logs, or has one arm without such
//!   evidence, credits nothing. A hand-rolled `if bad { panic!() }` body
//!   shows no recognized assertion and stays the opaque custom assertion
//!   macro limit (#7089) rather than becoming an oracle here;
//! - the assertion must be attributable: in every arm, at least one
//!   recognized assertion names a `$fragment` that arm's matcher binds and is
//!   not a tautology of literals or of one operand against itself
//!   (`assert!(true)`, `assert_eq!(1, 1)`, `assert_eq!($x, $x)`). A
//!   transcriber that asserts nothing about its input proves nothing about
//!   the call. A macro that invokes itself, or whose matchers cannot take
//!   the call's argument count, credits nothing;
//! - the credit is capped at `unknown`: the call-site arguments, repetitions
//!   and conditional arms are not evaluated, so the transcriber cannot prove
//!   what the call pins and must never read as a weak/medium/strong oracle.
//!   It records that an assertion exists, the same grade the ordinary
//!   extractor gives a helper call whose callee it cannot see into;
//! - the call is a plain statement of the test's own body (see
//!   `syntax::local_macro_calls`), the test holds no `use` item, and the
//!   macro is defined in the test's own file. Macros from other files or
//!   crates (`tokio_test::assert_ready!`) contribute nothing.

mod bound_assertions;
pub(crate) use bound_assertions::unread_bound_assertion_macro;

use super::super::{OracleFact, RustIndex, SourceText, TestFact};
use crate::analysis::extract::{
    extract_assertions, extract_identifier_tokens, mask_comments_and_strings,
    retain_reached_oracles,
};
use crate::analysis::syntax::{
    ImportedMacros, LocalMacroCall, MacroArm, SPLICED_LINES, local_macro_calls,
    local_macro_calls_many, macro_scope, splice_imported_macros,
};
use crate::domain::{OracleKind, OracleStrength};
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub(crate) fn credit_same_file_assertion_macros(index: &mut RustIndex) {
    // As for the helper pass: a run scope when the caller has none (#12947).
    let _pass_memo = crate::analysis::syntax::run_memo::enter();
    let candidate_files = index
        .tests()
        .iter()
        .map(|test| &test.file)
        .collect::<std::collections::BTreeSet<_>>();
    let files = index
        .files()
        .iter()
        .filter(|(file, facts)| {
            !facts.used_lexical_fallback
                && candidate_files.contains(file)
                && facts.source.contains("macro_rules")
        })
        .collect::<Vec<_>>();
    let sources = files
        .iter()
        .map(|(_, facts)| facts.source.as_ref())
        .collect::<Vec<&str>>();
    // Each overlapping index of one diff run reads the same test files, so
    // the full-file parse is memoized per run (#12947). A pool worker keeps
    // the nested fan-out it had, since the batch computes serially there.
    let parsed = if rayon::current_thread_index().is_none() {
        local_macro_calls_many(&sources)
    } else {
        sources
            .par_iter()
            .map(|source| local_macro_calls(source))
            .collect()
    };
    let calls_by_file: BTreeMap<PathBuf, Vec<LocalMacroCall>> = files
        .iter()
        .zip(parsed)
        .map(|((file, _), calls)| ((*file).clone(), calls))
        .filter(|(_, calls)| !calls.is_empty())
        .collect();
    if calls_by_file.is_empty() {
        return;
    }

    let mut credited: BTreeMap<(PathBuf, usize, String), Credit> = BTreeMap::new();
    for test in index.tests().iter() {
        let Some(calls) = calls_by_file.get(&test.file) else {
            continue;
        };
        if test_holds_use_item(test) {
            continue;
        }
        let mut oracles = calls
            .iter()
            .filter(|call| {
                call.function == test.name
                    && test.start_line <= call.start_line
                    && call.end_line <= test.end_line
            })
            // Never for a call the ordinary extractor itself reads as an
            // assertion: a local macro that reuses a recognized assertion
            // macro's name keeps that macro's own grade. An unrelated
            // assertion sharing the line does not suppress the credit.
            .filter(|call| extract_assertions(&call.text, 1).is_empty())
            .filter_map(macro_call_oracle)
            .collect::<Vec<_>>();
        // The same never-run statements the ordinary extractor drops.
        retain_reached_oracles(&mut oracles, &test.body, test.start_line);
        if oracles.is_empty() {
            continue;
        }
        let mut credit = Credit::default();
        for oracle in oracles {
            let expansion = calls
                .iter()
                .find(|call| call.start_line == oracle.line && call.text.trim() == oracle.text)
                .and_then(expand_call);
            match expansion {
                // The call's text in the body is replaced by the expansion
                // (see `Credit::rewrites`) so later stages that find the
                // statement by its text read an ordinary assertion.
                Some(mut expanded) if test.body.matches(oracle.text.as_str()).count() == 1 => {
                    // The ordinary extractor keeps a statement's `;` in the
                    // fact's text, and the file scan keys on it.
                    let terminated = test
                        .body
                        .split_once(oracle.text.as_str())
                        .is_some_and(|(_, after)| after.trim_start().starts_with(';'));
                    if terminated && !expanded.oracle.text.ends_with(';') {
                        expanded.oracle.text.push(';');
                    }
                    credit.rewrites.push((oracle.text, expanded.statement));
                    credit.oracles.push(expanded.oracle);
                }
                _ => credit.oracles.push(oracle),
            }
        }
        credited.insert(
            (test.file.clone(), test.start_line, test.name.clone()),
            credit,
        );
    }
    if credited.is_empty() {
        return;
    }
    index.for_each_test_mut(|test| {
        let Some(credit) = credited.get(&(test.file.clone(), test.start_line, test.name.clone()))
        else {
            return;
        };
        test.assertions.extend(credit.oracles.iter().cloned());
        test.assertions
            .sort_by(|left, right| left.line.cmp(&right.line).then(left.text.cmp(&right.text)));
        if credit.rewrites.is_empty() {
            return;
        }
        let mut body = test.body.as_str().to_string();
        for (call_text, statement) in &credit.rewrites {
            body = body.replacen(call_text.as_str(), statement, 1);
        }
        test.body = SourceText::owned(body);
    });
}

/// `source` with every call the credit path rewrote in its test's body
/// replaced by the assertion it stands for, line count preserved. The
/// owner-pin admission scans this view, so an expanded statement is found at
/// the call's line the way a hand-written one is (#10650).
///
/// The view expands a call only when its test's current body no longer holds
/// the call text but holds the expansion. That is the credit path's own
/// decision (use items, control flow, unreached statements, duplicate call
/// text and the rest are all decided there), so the function slice the scan
/// fingerprints equals the test body exactly and a declined call can never
/// make the two differ. Borrowed when nothing expands.
pub(crate) fn expanded_assertion_view<'a, 't>(
    source: &'a str,
    tests: impl IntoIterator<Item = &'t TestFact>,
) -> Cow<'a, str> {
    if !source.contains("macro_rules") {
        return Cow::Borrowed(source);
    }
    let tests = tests.into_iter().collect::<Vec<_>>();
    let mut calls = local_macro_calls(source);
    calls.sort_by_key(|call| std::cmp::Reverse(call.start_line));
    let line_starts = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(index, _)| index + 1))
        .collect::<Vec<_>>();
    let mut view: Option<String> = None;
    for call in &calls {
        if !extract_assertions(&call.text, 1).is_empty() {
            continue;
        }
        let Some(expanded) = expand_call(call) else {
            continue;
        };
        let text = call.text.trim();
        let rewritten = tests.iter().any(|test| {
            call.function == test.name
                && test.start_line <= call.start_line
                && call.end_line <= test.end_line
                && !test.body.contains(text)
                && test.body.contains(expanded.statement.as_str())
        });
        if !rewritten {
            continue;
        }
        let Some(&start) = line_starts.get(call.start_line.saturating_sub(1)) else {
            continue;
        };
        let current = view.as_deref().unwrap_or(source);
        // The region's end comes from the current view: an earlier edit on
        // the same line changed its byte length, and expansions keep the
        // newline count, so the call's lines end after this many newlines.
        let mut end = start;
        for _ in call.start_line..=call.end_line.max(call.start_line) {
            match current.get(end..).and_then(|rest| rest.find('\n')) {
                Some(offset) => end += offset + 1,
                None => {
                    end = current.len();
                    break;
                }
            }
        }
        if start > end || !current.is_char_boundary(start) || !current.is_char_boundary(end) {
            continue;
        }
        let region = &current[start..end];
        if region.matches(text).count() != 1 {
            continue;
        }
        let replaced = region.replacen(text, &expanded.statement, 1);
        view.get_or_insert_with(|| source.to_string())
            .replace_range(start..end, &replaced);
    }
    view.map_or(Cow::Borrowed(source), Cow::Owned)
}

/// One statement-level call of an assertion-forwarding macro defined in
/// another file, with the std assertion it stands for (#12886).
pub(crate) struct ForwardedCall {
    /// The call's source text in the test body.
    pub call_text: String,
    /// The assertion statement the call expands to.
    pub statement: String,
    /// The expansion's own grade. Never credited: the caller only names a
    /// limit from it.
    pub strength: OracleStrength,
}

/// Calls in `test` of macros that `imported` brings from other files and
/// whose single arm expands exactly to one graded assertion over the call's
/// arguments (the same bounded shape the same-file credit expands). Nothing
/// here is written to the index: this is the limit-only side of #12886, so a
/// call that does not expand, a macro that ignores its operand, an ambiguous
/// or unresolved definition and a test holding a `use` item all yield nothing.
pub(crate) fn imported_forwarding_calls(
    source: &str,
    imported: &ImportedMacros,
    test: &TestFact,
) -> Vec<ForwardedCall> {
    if imported.is_empty() || test_holds_use_item(test) {
        return Vec::new();
    }
    let Some(scope) = macro_scope(&imported.definitions) else {
        return Vec::new();
    };
    let Some(spliced) = splice_imported_macros(source, imported) else {
        return Vec::new();
    };
    local_macro_calls(&spliced)
        .iter()
        .filter(|call| {
            scope
                .macros
                .iter()
                .any(|defined| defined.name == call.macro_name)
                && call.function == test.name
                && test.start_line + SPLICED_LINES <= call.start_line
                && call.end_line <= test.end_line + SPLICED_LINES
        })
        .filter(|call| extract_assertions(&call.text, 1).is_empty())
        .filter(|call| {
            // The same never-run statements the same-file credit drops, in
            // the file's own line numbers.
            let Some(mut oracle) = macro_call_oracle(call) else {
                return false;
            };
            let Some(line) = oracle.line.checked_sub(SPLICED_LINES) else {
                return false;
            };
            oracle.line = line;
            let mut oracles = vec![oracle];
            retain_reached_oracles(&mut oracles, &test.body, test.start_line);
            !oracles.is_empty()
        })
        .filter_map(|call| {
            let expanded = expand_call(call)?;
            Some(ForwardedCall {
                call_text: call.text.trim().to_string(),
                statement: expanded.statement,
                strength: expanded.oracle.strength,
            })
        })
        .collect()
}

/// What one test earns from its same-file assertion macro calls.
#[derive(Default)]
struct Credit {
    oracles: Vec<OracleFact>,
    /// `(call text, expansion)` pairs applied to the test's body, for calls
    /// that expand exactly.
    rewrites: Vec<(String, String)>,
}

/// A `use` item can import a same-named macro over the local definition.
fn test_holds_use_item(test: &TestFact) -> bool {
    mask_comments_and_strings(&test.body)
        .split(|character: char| !(crate::analysis::is_name_letter(character) || character == '_'))
        .any(|word| word == "use")
}

/// The oracle one call earns: attributed in every arm, capped at unknown.
fn macro_call_oracle(call: &LocalMacroCall) -> Option<OracleFact> {
    if !call_arguments_fit_an_arm(call) {
        return None;
    }
    for arm in &call.arms {
        if !arm_attributes_an_assertion(&call.macro_name, arm) {
            return None;
        }
    }
    let text = call.text.trim().to_string();
    Some(OracleFact {
        line: call.start_line,
        kind: OracleKind::Unknown,
        strength: OracleStrength::Unknown,
        observed_tokens: extract_identifier_tokens(&text),
        text,
        ok_value_observed: None,
    })
}

struct ExpandedCall {
    /// The assertion statement the call stands for.
    statement: String,
    /// Its ordinary grade, attributed to the call's line.
    oracle: OracleFact,
}

/// The assertion a call whose macro expands exactly stands for: one arm,
/// only comma-separated `$name:expr` fragments, and a transcriber that is a
/// single assertion macro statement. Substituting the call's own argument
/// text for the fragments yields the assertion the test runs, which the
/// ordinary extractor then grades like a hand-written one. Anything else
/// (several arms, other fragment kinds, repetitions, several statements, a
/// generic or closure argument whose commas cannot be split reliably) keeps
/// the capped `unknown` credit.
fn expand_call(call: &LocalMacroCall) -> Option<ExpandedCall> {
    let [arm] = call.arms.as_slice() else {
        return None;
    };
    let names = expr_fragment_names(&arm.matcher)?;
    let arguments = call_arguments(&call.text)?;
    let masked = mask_comments_and_strings(arguments);
    if masked.contains("::<") || masked.contains('|') {
        return None;
    }
    let arguments = split_top_level(arguments, &masked);
    if arguments.len() != names.len() || arguments.iter().any(|argument| argument.is_empty()) {
        return None;
    }
    let statement = single_assertion_statement(&arm.transcriber)?;
    if transcriber_makes_its_own_call(statement, &names) {
        return None;
    }
    let expanded = substitute_fragments(statement, &names, &arguments)?;
    // The expansion replaces the call's text in place, so a line break in
    // either would shift every later line, and a call split from its `;` by a
    // newline would not match the file scan's statement text.
    if expanded.contains('\n') || call.text.trim().contains('\n') {
        return None;
    }
    let mut assertions = extract_assertions(&expanded, call.start_line);
    if assertions.len() != 1 {
        return None;
    }
    let oracle = assertions.remove(0);
    if rank(&oracle.strength) <= rank(&OracleStrength::Unknown) || is_tautology(&oracle.text) {
        return None;
    }
    Some(ExpandedCall {
        statement: expanded,
        oracle,
    })
}

/// Whether the transcriber calls something whose inputs the call's arguments
/// do not supply: `assert_eq!(surcharge(5), $expected)` runs `surcharge(5)`
/// whatever the call site wrote, so the call line's own inputs say nothing
/// about what the assertion exercises and the expansion would be graded
/// against the wrong ones. A call is the call site's own when every argument
/// holds a `$fragment` (`gate($x)`, `gate($x + 1)`); a method on a bare
/// fragment (`$value.len()`), the `Some`/`Ok`/`Err` constructors and nested
/// macros are read too. Any other head, capitalised or not, may be the owner.
fn transcriber_makes_its_own_call(statement: &str, names: &[String]) -> bool {
    let masked = mask_comments_and_strings(statement);
    masked.match_indices('(').any(|(open, _)| {
        let before = &masked[..open];
        let head = before.trim_end_matches(|character: char| {
            crate::analysis::is_name_letter(character) || character == '_'
        });
        let callee = &before[head.len()..];
        if callee.is_empty() || matches!(callee, "Some" | "Ok" | "Err") {
            return false;
        }
        if let Some(receiver) = head.strip_suffix('.') {
            let name = receiver
                .rsplit(|character: char| {
                    !(crate::analysis::is_name_letter(character) || character == '_')
                })
                .next()
                .unwrap_or_default();
            if receiver.ends_with(&format!("${name}"))
                && names.iter().any(|fragment| fragment == name)
            {
                return false;
            }
        }
        let mut depth = 0usize;
        let close = masked[open..]
            .char_indices()
            .find_map(|(offset, character)| {
                match character {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(open + offset)
            });
        let Some(close) = close else {
            return true;
        };
        let inner = &masked[open + 1..close];
        let arguments = split_top_level(inner, inner);
        arguments.is_empty() || arguments.iter().any(|argument| !argument.contains('$'))
    })
}

/// The `$name` of every fragment when the matcher is exactly
/// `$a:expr, $b:expr, ..`.
fn expr_fragment_names(matcher: &str) -> Option<Vec<String>> {
    let inner = delimited_inner(matcher)?;
    let masked = mask_comments_and_strings(inner);
    if masked.contains("$(") {
        return None;
    }
    split_top_level(inner, &masked)
        .into_iter()
        .map(|part| {
            let (name, kind) = part.strip_prefix('$')?.split_once(':')?;
            let name_ok = !name.is_empty()
                && name.chars().all(|character| {
                    crate::analysis::is_name_letter(character) || character == '_'
                });
            (name_ok && kind.trim() == "expr").then(|| name.to_string())
        })
        .collect()
}

/// Comma-split at bracket depth zero over the original text, using its
/// masked twin (same byte length) to find the structure.
fn split_top_level<'a>(text: &'a str, masked: &str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, byte) in masked.bytes().enumerate() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    let last = text[start..].trim();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// The transcriber's lone `name!( .. )` statement, outer braces and the
/// trailing `;` removed. `None` for several statements or any other shape.
fn single_assertion_statement(transcriber: &str) -> Option<&str> {
    let mut text = delimited_inner(transcriber)?;
    loop {
        text = text.trim().trim_end_matches(';').trim();
        match delimited_inner(text) {
            Some(inner) if text.starts_with('{') => text = inner,
            _ => break,
        }
    }
    let masked = mask_comments_and_strings(text);
    let (name, rest) = masked.split_once('!')?;
    let name_ok = !name.trim().is_empty()
        && name.trim().chars().all(|character| {
            crate::analysis::is_name_letter(character) || character == '_' || character == ':'
        });
    (name_ok && parenthesized_whole(rest.trim()).is_some()).then_some(text)
}

/// `statement` with each `$name` replaced by its call argument, wrapped in
/// parentheses unless it is a plain path, call or literal. `None` when a
/// `$` remains, so an unbound fragment never reads as an assertion.
fn substitute_fragments(statement: &str, names: &[String], arguments: &[&str]) -> Option<String> {
    let masked = mask_comments_and_strings(statement);
    let mut expanded = String::new();
    let mut index = 0;
    while index < statement.len() {
        let rest = &masked[index..];
        if let Some(after) = rest.strip_prefix('$') {
            let name = after
                .chars()
                .take_while(|character| {
                    crate::analysis::is_name_letter(character) || *character == '_'
                })
                .collect::<String>();
            let position = names.iter().position(|candidate| *candidate == name)?;
            let argument = arguments.get(position)?;
            if is_atomic_operand(argument) {
                expanded.push_str(argument);
            } else {
                expanded.push('(');
                expanded.push_str(argument);
                expanded.push(')');
            }
            index += 1 + name.len();
            continue;
        }
        let character = statement[index..].chars().next()?;
        expanded.push(character);
        index += character.len_utf8();
    }
    (!mask_comments_and_strings(&expanded).contains('$')).then_some(expanded)
}

/// A path, field or method chain, call or literal: safe to splice into
/// another expression without parentheses. A prefix operator is not atomic:
/// an `$x:expr` fragment is opaque, so `$x.len()` over `&v` is `(&v).len()`,
/// not `&v.len()`.
fn is_atomic_operand(argument: &str) -> bool {
    let masked = mask_comments_and_strings(argument.trim());
    let mut depth = 0usize;
    masked.chars().all(|character| match character {
        '(' | '[' | '{' => {
            depth += 1;
            true
        }
        ')' | ']' | '}' => {
            depth = depth.saturating_sub(1);
            true
        }
        _ => {
            depth > 0
                || crate::analysis::is_name_letter(character)
                || matches!(character, '_' | ':' | '.' | '"' | '\'')
        }
    })
}

/// Whether some arm's matcher can take the call's top-level argument count.
/// A matcher with a repetition or a non-comma separator is not counted and
/// fits; the every-arm attribution rule still applies to it.
fn call_arguments_fit_an_arm(call: &LocalMacroCall) -> bool {
    let Some(arguments) = call_arguments(&call.text) else {
        return false;
    };
    let given = top_level_arguments(arguments).len();
    call.arms.iter().any(|arm| {
        let Some(matcher) = delimited_inner(&arm.matcher) else {
            return false;
        };
        let masked = mask_comments_and_strings(matcher);
        if masked.contains("$(") || masked.contains(';') || masked.contains("=>") {
            return true;
        }
        top_level_arguments(matcher).len() == given
    })
}

/// The text between a call's outer delimiters.
fn call_arguments(call_text: &str) -> Option<&str> {
    let (_, rest) = call_text.trim().split_once('!')?;
    delimited_inner(rest.trim())
}

fn delimited_inner(text: &str) -> Option<&str> {
    let text = text.trim();
    let mut characters = text.chars();
    let open = characters.next()?;
    let close = characters.next_back()?;
    matches!((open, close), ('(', ')') | ('[', ']') | ('{', '}'))
        .then(|| &text[open.len_utf8()..text.len() - close.len_utf8()])
}

/// Comma-split at bracket depth zero; an empty list is zero arguments.
fn top_level_arguments(text: &str) -> Vec<String> {
    let masked = mask_comments_and_strings(text);
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut current = String::new();
    for character in masked.chars() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(character);
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
        .into_iter()
        .map(|part| part.trim().to_string())
        .collect()
}

/// Whether an arm holds a recognized assertion over one of its own fragments.
fn arm_attributes_an_assertion(macro_name: &str, arm: &MacroArm) -> bool {
    let masked = mask_comments_and_strings(&arm.transcriber);
    if invokes_macro(&masked, macro_name) {
        return false;
    }
    let fragments = matcher_fragments(&arm.matcher);
    if fragments.is_empty() {
        return false;
    }
    if may_not_run_every_time(&masked) {
        return false;
    }
    let mut assertions = extract_assertions(&arm.transcriber, 1);
    retain_reached_oracles(&mut assertions, &arm.transcriber, 1);
    assertions.iter().any(|assertion| {
        rank(&assertion.strength) > rank(&OracleStrength::Unknown)
            && assertion_uses_fragment(&assertion.text, &fragments)
            && !is_tautology(&assertion.text)
    })
}

/// Fail-closed: a transcriber with a branch, loop, match, closure, early
/// exit or repetition may skip its assertion, so none of it is credited.
fn may_not_run_every_time(masked: &str) -> bool {
    const KEYWORDS: [&str; 10] = [
        "if", "else", "while", "for", "loop", "match", "return", "break", "continue", "async",
    ];
    if masked.contains("$(") {
        return true;
    }
    if masked
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .any(|word| KEYWORDS.contains(&word))
    {
        return true;
    }
    // A closure opens with `|` where no operand can precede it.
    masked.match_indices('|').any(|(index, _)| {
        let before = masked[..index].trim_end();
        before.is_empty()
            || before.ends_with("move")
            || before.ends_with(['(', ',', '=', '{', ';', ':'])
    })
}

/// A transcriber that calls its own macro recurses into arms read nowhere.
fn invokes_macro(masked: &str, name: &str) -> bool {
    let needle = format!("{name}!");
    masked.match_indices(&needle).any(|(index, _)| {
        !masked[..index]
            .chars()
            .next_back()
            .is_some_and(|before| crate::analysis::is_name_letter(before) || before == '_')
    })
}

/// `$name` fragments an arm's matcher binds (`$name:kind`).
fn matcher_fragments(matcher: &str) -> Vec<String> {
    let masked = mask_comments_and_strings(matcher);
    let characters = masked.chars().collect::<Vec<_>>();
    let mut fragments = Vec::new();
    for (index, character) in characters.iter().enumerate() {
        if *character != '$' {
            continue;
        }
        let name = characters[index + 1..]
            .iter()
            .take_while(|c| crate::analysis::is_name_letter(*c) || **c == '_')
            .collect::<String>();
        let after = index + 1 + name.chars().count();
        if !name.is_empty() && characters.get(after) == Some(&':') {
            fragments.push(name);
        }
    }
    fragments
}

fn assertion_uses_fragment(assertion: &str, fragments: &[String]) -> bool {
    let Some((_, operands)) = leading_operands(assertion) else {
        return false;
    };
    let asserted = operands.join(" , ");
    fragments.iter().any(|name| {
        let needle = format!("${name}");
        asserted.match_indices(&needle).any(|(index, _)| {
            !asserted[index + needle.len()..]
                .chars()
                .next()
                .is_some_and(|after| crate::analysis::is_name_letter(after) || after == '_')
        })
    })
}

/// The macro name and its asserted operands: one for `assert!`, two for the
/// rest. Later arguments are diagnostic messages and prove nothing. `None`
/// when the shape is not read (generic turbofish commas are not split).
fn leading_operands(assertion: &str) -> Option<(String, Vec<String>)> {
    let masked = mask_comments_and_strings(assertion);
    if masked.contains("::<") {
        return None;
    }
    let (name, rest) = masked.trim().split_once('!')?;
    let name = name.rsplit("::").next().unwrap_or(name).trim();
    let name = name.strip_prefix("debug_").unwrap_or(name).to_string();
    let inner = delimited_inner(rest.trim().trim_end_matches(';'))?;
    let count = if name == "assert" { 1 } else { 2 };
    let operands = top_level_arguments(inner).into_iter().take(count).collect();
    Some((name, operands))
}

/// `assert!(true)`-style conditions and `assert_eq!(a, a)`-style comparisons
/// of one operand with itself, or of two literals, prove nothing.
fn is_tautology(assertion: &str) -> bool {
    let Some((_, operands)) = leading_operands(assertion) else {
        return true;
    };
    match operands.as_slice() {
        [condition] => constant_condition(condition),
        [left, right] => same_operand(left, right) || (is_literal(left) && is_literal(right)),
        _ => true,
    }
}

fn is_literal(argument: &str) -> bool {
    let argument = argument.trim();
    argument == "true"
        || argument == "false"
        || (!argument.is_empty()
            && argument
                .chars()
                .all(|c| c.is_ascii_digit() || c == '_' || c == '.'))
}

/// Whitespace-free operand with trailing `.clone()` calls removed.
fn normalized_operand(operand: &str) -> String {
    let mut text = operand
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    while let Some(stripped) = text.strip_suffix(".clone()") {
        text = stripped.to_string();
    }
    text
}

fn same_operand(left: &str, right: &str) -> bool {
    normalized_operand(left) == normalized_operand(right)
}

/// Split at a top-level operator outside brackets.
fn split_top<'a>(text: &'a str, operator: &str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if depth == 0 && bytes[index..].starts_with(operator.as_bytes()) => {
                parts.push(&text[start..index]);
                index += operator.len();
                start = index;
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    parts.push(&text[start..]);
    parts
}

/// The inside of `( .. )` when the opening paren closes at the last char.
fn parenthesized_whole(text: &str) -> Option<&str> {
    if !text.starts_with('(') || !text.ends_with(')') {
        return None;
    }
    let mut depth = 0usize;
    for (index, byte) in text.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return (index + 1 == text.len()).then(|| &text[1..index]);
                }
            }
            _ => {}
        }
    }
    None
}

/// A condition that is constant whatever the fragments hold: a literal,
/// `x == x`, `x || true`, `true || x`, `!false`.
fn constant_condition(condition: &str) -> bool {
    let condition = condition.trim();
    if is_literal(condition) {
        return true;
    }
    if let Some(inner) = parenthesized_whole(condition) {
        return constant_condition(inner);
    }
    let alternatives = split_top(condition, "||");
    if alternatives.len() > 1 {
        return alternatives.iter().any(|part| constant_condition(part));
    }
    let conjuncts = split_top(condition, "&&");
    if conjuncts.len() > 1 {
        return conjuncts.iter().all(|part| constant_condition(part));
    }
    if let Some(negated) = condition.strip_prefix('!') {
        return is_literal(negated.trim());
    }
    for operator in ["==", "<=", ">="] {
        if let [left, right] = split_top(condition, operator).as_slice() {
            return same_operand(left, right);
        }
    }
    false
}

/// Evidence order: `Unknown` is the floor of what counts as evidence.
fn rank(strength: &OracleStrength) -> u8 {
    match strength {
        OracleStrength::Strong => 5,
        OracleStrength::Medium => 4,
        OracleStrength::Weak => 3,
        OracleStrength::Smoke => 2,
        OracleStrength::Unknown => 1,
        OracleStrength::None => 0,
    }
}
