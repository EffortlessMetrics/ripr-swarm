//! What a check for one value (`t.true(x)`, `toBeNull()`) can say about a
//! changed line (#21212).
//!
//! Such a check is as exact as `toBe(true)`, but `true` is what most inputs
//! give. It notices a changed `return`. It does not notice an assignment on the
//! way there (`node = parent(node)`), and it does not notice a rewritten
//! return that gives the tested input the same value before and after.

use super::classifier::owner_call_arguments;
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
