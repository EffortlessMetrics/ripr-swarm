//! What a check for one value (`t.true(x)`, `toBeNull()`) can say about a
//! changed line (#21212).
//!
//! Such a check is as exact as `toBe(true)`, but `true` is what most inputs
//! give. It notices a changed `return`. It does not notice an assignment on the
//! way there (`node = parent(node)`), and it does not notice a rewritten
//! return that gives the tested input the same value before and after.

use super::classifier::{owner_call_arguments, ts_mask_literals_and_comments};
use super::literal_eval::expected_literal_splits_versions;
use super::{TypeScriptAssertion, TypeScriptOwner};
use crate::domain::{OracleKind, ProbeFamily};
use std::path::PathBuf;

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

#[derive(Default)]
pub(super) enum SingleValueReach {
    /// The changed line is no return, assignment or field.
    #[default]
    NotAsked,
    /// The changed line assigns something on the way to the outcome.
    Assignment,
    /// The changed line returns `new` instead of `old`.
    Return {
        file: PathBuf,
        owner: String,
        params: Vec<String>,
        old: String,
        new: String,
    },
}

impl SingleValueReach {
    pub(super) fn read(
        family: &ProbeFamily,
        old: Option<&str>,
        new: &str,
        owner: &TypeScriptOwner,
    ) -> Self {
        if matches!(family, ProbeFamily::FieldConstruction) {
            return Self::Assignment;
        }
        let returned = |line: &str| {
            let value = line.trim().strip_prefix("return ")?.trim_end();
            Some(value.strip_suffix(';').unwrap_or(value).to_string())
        };
        match (family, old.and_then(returned), returned(new)) {
            (ProbeFamily::ReturnValue, Some(old), Some(new)) => Self::Return {
                file: owner.file.clone(),
                owner: owner.name.clone(),
                params: owner.params.clone(),
                old,
                new,
            },
            _ => Self::NotAsked,
        }
    }

    /// Whether `assertion` checks for one value and does not notice the change.
    pub(super) fn is_missed_by(&self, assertion: &TypeScriptAssertion) -> bool {
        if assertion.oracle_kind != OracleKind::ExactValue
            || !NAMED_VALUE_MATCHERS.contains(&assertion.matcher.as_str())
        {
            return false;
        }
        match self {
            Self::NotAsked => false,
            Self::Assignment => true,
            Self::Return {
                file,
                owner,
                params,
                old,
                new,
            } => {
                let (Some(observed), Some(expected)) = (
                    assertion.observed_expression.as_deref(),
                    assertion.expected_value_or_variant.as_deref(),
                ) else {
                    return false;
                };
                let calls = owner_call_arguments(observed, owner, &[]);
                !calls.is_empty()
                    && calls.iter().all(|arguments| {
                        expected_literal_splits_versions(
                            file, old, new, params, arguments, expected,
                        ) == Some(false)
                    })
            }
        }
    }
}
