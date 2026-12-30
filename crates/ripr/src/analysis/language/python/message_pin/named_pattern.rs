//! Message patterns an error assertion takes from a name (#21881).
//!
//! `pytest.raises(ValueError, match=expected)` reads like the literal when
//! `expected` can only be string literals: a parametrize column, a local the
//! test binds once above the assertion, or a constant of the test module. A
//! column gives one pattern for each row, and each has to pin nothing for the
//! assertion to pin nothing.

use super::super::source_facts::parse_module_result;
use super::super::test_local_literal::{
    body_keeps_parameter, test_local_value, test_module_constant,
};
use super::super::{PythonAssertion, PythonTest};
use super::{is_strong_error_variant, literal_pattern_text, pattern_argument, several_arguments};
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::path::Path;

/// Each assertion of `test` with each pattern it may take. `None` where the
/// assertion has no pattern this reads.
pub(super) fn with_patterns(test: &PythonTest) -> Vec<(&PythonAssertion, Option<String>)> {
    let mut read = Vec::new();
    for assertion in &test.assertions {
        let patterns = if is_strong_error_variant(assertion) {
            message_patterns(test, assertion)
        } else {
            None
        };
        match patterns {
            Some(patterns) => {
                read.extend(
                    patterns
                        .into_iter()
                        .map(|pattern| (assertion, Some(pattern))),
                );
            }
            None => read.push((assertion, None)),
        }
    }
    read
}

/// The patterns of one error assertion, at least one.
fn message_patterns(test: &PythonTest, assertion: &PythonAssertion) -> Option<Vec<String>> {
    let (argument, escaped) = pattern_argument(&assertion.text)?;
    let Expr::Name(name) = &argument else {
        return Some(vec![literal_pattern_text(&argument, escaped)?]);
    };
    // Another line may tell the messages apart (`"positive" in str(e.value)`).
    if several_arguments::reads_caught_exception(&test.body_text) {
        return None;
    }
    let mut patterns = Vec::new();
    for value in values_of(test, assertion, name.id.as_str())? {
        let pattern = literal_pattern_text(&expression(&value)?, escaped)?;
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    (!patterns.is_empty()).then_some(patterns)
}

/// Whether the pattern of `assertion` is a parametrize column.
pub(super) fn from_a_table(test: &PythonTest, assertion: &PythonAssertion) -> bool {
    matches!(pattern_argument(&assertion.text), Some((Expr::Name(name), _))
        if test.direct_parametrized.iter().any(|taken| taken == name.id.as_str()))
}

/// The source text of every value `name` may have at the assertion.
fn values_of(test: &PythonTest, assertion: &PythonAssertion, name: &str) -> Option<Vec<String>> {
    if test.direct_parametrized.iter().any(|taken| taken == name) {
        let cases = test.parametrize.as_ref()?;
        if cases.may_have_more || !body_keeps_parameter(test, name) {
            return None;
        }
        return cases
            .cases
            .iter()
            .map(|case| case.get(name).cloned())
            .collect();
    }
    let at = test
        .body_text
        .find(assertion.text.trim())
        .unwrap_or(test.body_text.len());
    let value = test_module_constant(test, name)
        .or_else(|| test_local_value(test, name, at, |text| Some(text.to_string())))?;
    Some(vec![value])
}

fn expression(text: &str) -> Option<Expr> {
    let Ok(Mod::Module(module)) =
        parse_module_result(Path::new("<message-pattern>"), &format!("({text}\n)"))
    else {
        return None;
    };
    match module.body.into_iter().next()? {
        Stmt::Expr(statement) => Some(*statement.value),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
