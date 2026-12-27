//! What a check for one value (`t.true(x)`, `toBeNull()`) can say about a
//! changed line (#21212).
//!
//! Such a check is as exact as `toBe(true)`, but `true` is what most inputs
//! give. It says little about a line on the way there: an assignment
//! (`node = parent(node)`) or a call (`expect(spy.calledOnce).to.be.true` beside
//! a changed argument). It is a witness of a changed `return` only where the
//! tested call certainly gives another value before and after.

use super::classifier::{
    owner_source_lines, plain_changed_return, returned_line_expression,
    ts_mask_literals_and_comments, ts_observed_owner_call_arguments,
};
use super::literal_eval::expected_literal_splits_versions;
use super::returned_value_witness::changed_return_is_first_statement;
use super::{TypeScriptAssertion, TypeScriptOwner, TypeScriptTest};
use crate::domain::{OracleKind, ProbeFamily};
use std::path::Path;

/// The matchers whose expected value is in their name.
const NAMED_VALUE_MATCHERS: [&str; 10] = [
    "true",
    "false",
    "null",
    "undefined",
    "isTrue",
    "isFalse",
    "isNull",
    "isUndefined",
    "toBeNull",
    "toBeUndefined",
];

/// The one value a matcher that takes no expected argument accepts: AVA
/// `t.true(x)`, chai `assert.isTrue(x)` and `expect(x).to.be.true` pass only
/// for the boolean `true` itself, and `toBeNull()` only for `null`, as
/// `toBe(true)` and `toBe(null)` do. `None` for every other method, and for a
/// boolean projection (`t.true(x > 0)`), a comparison or a combination of
/// values, which stay the truthiness check they were.
///
/// The caller answers for the library: tape's `t.true` is an alias of `t.ok`
/// and accepts any truthy value.
pub(super) fn single_value_matcher(method: &str, observed: Option<&str>) -> Option<&'static str> {
    let expected = match method {
        "true" | "isTrue" => "true",
        "false" | "isFalse" => "false",
        "null" | "isNull" | "toBeNull" => "null",
        "undefined" | "isUndefined" | "toBeUndefined" => "undefined",
        _ => return None,
    };
    let masked = ts_mask_literals_and_comments(observed?);
    reads_one_value(&masked).then_some(expected)
}

/// Calls whose boolean says something about their argument, not what it is.
const PREDICATE_ROOTS: [&str; 7] = [
    "Array", "Boolean", "Number", "Object", "String", "isFinite", "isNaN",
];

/// Whether masked `code` is one value: a name, or a chain of calls and members
/// (`await get(x)?.open`). Any operator between values, and a negation, makes
/// its boolean say little about them.
fn reads_one_value(code: &str) -> bool {
    let mut code = code.trim();
    for prefix in ["await ", "new "] {
        code = code.strip_prefix(prefix).unwrap_or(code).trim_start();
    }
    let root = code.find(|ch| !is_word(ch)).unwrap_or(code.len());
    if root == 0 || PREDICATE_ROOTS.contains(&&code[..root]) {
        return false;
    }
    let mut depth = 0usize;
    code.char_indices().all(|(at, ch)| {
        let rest = code[at + ch.len_utf8()..].trim_start();
        match ch {
            '(' | '[' | '{' => {
                depth += 1;
                depth > 1 || ch != '{'
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                true
            }
            _ if depth > 0 || is_word(ch) || ch == '.' => true,
            '?' => rest.starts_with('.'),
            // `list.first!.open`
            '!' => rest.is_empty() || rest.starts_with(['.', '[']),
            // A chain broken over lines.
            _ => {
                ch.is_whitespace()
                    && (rest.starts_with(['.', '?']) || code[..at].trim_end().ends_with('.'))
            }
        }
    })
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '$')
}

/// Why a check for one value says nothing about the changed line.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OneValueMiss {
    /// The line does something on the way to the checked value.
    OnTheWay,
    /// The tested input gives the same value before and after.
    SameValue,
    /// The two values of the tested input are not known.
    Unknown,
}

#[derive(Default)]
pub(super) enum SingleValueReach {
    /// Another reader judges the changed line.
    #[default]
    NotAsked,
    /// The changed line acts on the way to the outcome.
    OnTheWay,
    /// The changed line decides something, below returns of these texts. The
    /// readers of a condition judge the input it takes.
    Decided(Vec<String>),
    /// The changed line gives the owner's result.
    Returned(Option<Box<ReturnedValues>>),
}

/// The two versions of a returned expression that every call evaluates.
pub(super) struct ReturnedValues {
    owner: TypeScriptOwner,
    old: String,
    new: String,
}

impl SingleValueReach {
    pub(super) fn read(
        family: &ProbeFamily,
        line: usize,
        old: Option<&str>,
        new: &str,
        owner: &TypeScriptOwner,
        workspace_root: Option<&Path>,
    ) -> Self {
        match family {
            ProbeFamily::FieldConstruction | ProbeFamily::SideEffect => Self::OnTheWay,
            ProbeFamily::ReturnValue => Self::Returned(
                ReturnedValues::read(line, old, new, owner, workspace_root).map(Box::new),
            ),
            ProbeFamily::Predicate => {
                Self::Decided(earlier_returns(line, owner, workspace_root).unwrap_or_default())
            }
            _ => Self::NotAsked,
        }
    }

    /// Why `assertion` checks for one value and is no witness of the change.
    /// `None` for every other check, and for one that certainly passes on one
    /// version only.
    pub(super) fn missed_by(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
    ) -> Option<OneValueMiss> {
        if assertion.oracle_kind != OracleKind::ExactValue
            || !NAMED_VALUE_MATCHERS.contains(&assertion.matcher.as_str())
        {
            return None;
        }
        match self {
            Self::NotAsked => None,
            Self::OnTheWay => Some(OneValueMiss::OnTheWay),
            Self::Decided(returned) => {
                let expected = assertion.expected_value_or_variant.as_deref()?;
                returned
                    .iter()
                    .any(|value| may_be(value, expected))
                    .then_some(OneValueMiss::Unknown)
            }
            Self::Returned(values) => {
                match values
                    .as_ref()
                    .and_then(|values| values.are_told_apart_by(test, assertion))
                {
                    Some(true) => None,
                    Some(false) => Some(OneValueMiss::SameValue),
                    None => Some(OneValueMiss::Unknown),
                }
            }
        }
    }
}

impl ReturnedValues {
    /// `None` when a call may not reach the return, or may reach it with other
    /// values in its parameters than the call gives them.
    fn read(
        line: usize,
        old: Option<&str>,
        new: &str,
        owner: &TypeScriptOwner,
        workspace_root: Option<&Path>,
    ) -> Option<Self> {
        let old = old?;
        let (old, new) = if owner.start_line == line && owner.end_line == line {
            arrow_results(old, new)?
        } else {
            if !changed_return_is_first_statement(line, owner, workspace_root) {
                return None;
            }
            match plain_changed_return(line, new, Some(old), owner, workspace_root) {
                Some(values) => values,
                // An owner without parameters gives constants only.
                None if owner.params.is_empty() => (
                    returned_line_expression(old)?,
                    returned_line_expression(new)?,
                ),
                None => return None,
            }
        };
        Some(Self {
            owner: owner.clone(),
            old: old.to_string(),
            new: new.to_string(),
        })
    }

    /// Whether `assertion` passes on one version only, for an owner call it
    /// observes whole.
    fn are_told_apart_by(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
    ) -> Option<bool> {
        let owner = &self.owner;
        let expected = assertion.expected_value_or_variant.as_deref()?;
        let arguments =
            ts_observed_owner_call_arguments(test, assertion, &[&owner.name], owner, &[])?;
        // Only the parameters the result reads matter, so any other argument
        // may be of a kind the evaluator does not know.
        let reads = |name: &str| {
            [&self.old, &self.new]
                .into_iter()
                .any(|expression| expression.split(|ch| !is_word(ch)).any(|word| word == name))
        };
        let mut params = vec![String::new()];
        let mut values = vec!["0".to_string()];
        for (at, param) in owner.params.iter().enumerate() {
            if reads(param) {
                params.push(param.clone());
                values.push(with_empty_values_named(arguments.get(at)?)?);
            }
        }
        expected_literal_splits_versions(
            &owner.file,
            &with_empty_values_named(&self.old)?,
            &with_empty_values_named(&self.new)?,
            &params,
            &values,
            &with_empty_values_named(expected)?,
        )
    }
}

/// What the owner returns above `line`: the input at the changed bound may
/// already have left there with the checked value.
fn earlier_returns(
    line: usize,
    owner: &TypeScriptOwner,
    workspace_root: Option<&Path>,
) -> Option<Vec<String>> {
    let lines = owner_source_lines(owner, workspace_root)?;
    let head = lines.get(..line.checked_sub(owner.start_line)?)?.join("\n");
    Some(returned_texts(&head))
}

/// The text behind each `return` of `code`, up to the end of its line.
fn returned_texts(code: &str) -> Vec<String> {
    let masked = ts_mask_literals_and_comments(code);
    masked
        .match_indices("return")
        .filter(|(at, word)| {
            !masked[..*at].ends_with(is_word) && !masked[at + word.len()..].starts_with(is_word)
        })
        .filter_map(|(at, word)| {
            let text = code.get(at + word.len()..)?;
            let end = masked[at + word.len()..].find([';', '}', '\n']);
            Some(text.get(..end.unwrap_or(text.len()))?.trim().to_string())
        })
        .collect()
}

/// Whether the returned text `value` may be the value `expected`. Another
/// plain literal is not.
fn may_be(value: &str, expected: &str) -> bool {
    let is_literal = matches!(value, "true" | "false" | "null" | "undefined")
        || value.parse::<f64>().is_ok()
        || (value.starts_with(['"', '\''])
            // The mask keeps the quotes and blanks the text between them.
            && ts_mask_literals_and_comments(value)
                .chars()
                .all(|ch| ch.is_whitespace() || matches!(ch, '"' | '\'')));
    let value = if value.is_empty() { "undefined" } else { value };
    value == expected || !(is_literal || value == "undefined")
}

/// The two results of `const f = (x) => result;` on one line.
fn arrow_results<'t>(old: &'t str, new: &'t str) -> Option<(&'t str, &'t str)> {
    let result = |line: &'t str| {
        let (head, result) = line.split_once("=>")?;
        let result = result.trim();
        let result = result.strip_suffix(';').unwrap_or(result).trim_end();
        (!result.starts_with('{') && !result.contains("=>")).then_some((head, result))
    };
    let ((old_head, old), (new_head, new)) = (result(old)?, result(new)?);
    (old_head == new_head).then_some((old, new))
}

/// `expression` with each `null` and `undefined` spelled as a string of its
/// own, for an evaluator that knows numbers, strings and booleans. `None`
/// where one is more than a value on its own: `null + 1`, `typeof null`.
fn with_empty_values_named(expression: &str) -> Option<String> {
    let masked = ts_mask_literals_and_comments(expression);
    if masked.len() != expression.len() {
        return None;
    }
    let mut named = String::new();
    let mut copied = 0;
    let mut at = 0;
    while let Some(start) = masked[at..].find(is_word).map(|found| at + found) {
        let end = masked[start..]
            .find(|ch| !is_word(ch))
            .map_or(masked.len(), |found| start + found);
        at = end;
        let word = &masked[start..end];
        if !matches!(word, "null" | "undefined") {
            continue;
        }
        let before = masked[..start].trim_end();
        let after = masked[end..].trim_start();
        if !(before.is_empty() || before.ends_with(['?', ':']))
            || before.ends_with("??")
            || !(after.is_empty() || after.starts_with(':'))
        {
            return None;
        }
        named.push_str(&expression[copied..start]);
        named.push_str(&format!("'<{word}>'"));
        copied = end;
    }
    named.push_str(&expression[copied..]);
    Some(named)
}

#[cfg(test)]
mod tests;
