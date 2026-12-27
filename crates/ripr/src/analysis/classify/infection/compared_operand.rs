//! An edit that changes what a comparison reads (`p.b > 5` to `p.a > 5`).
//!
//! An input at the boundary separates `>` from `>=`, or one limit from the
//! next, because both versions compare the same value. When the compared
//! operand itself changed, the input at the new operand's boundary says
//! nothing about the old operand. The change counts as reached only when a
//! related test's call gives both operands a value that ripr can read and the
//! two comparisons differ there (#21230).

use super::super::activation::{
    call_arguments, condition_without_layout, function_parameters, record_argument_fields,
    single_comparison,
};
use super::boolean_conditions;
use crate::analysis::rust_index::{FunctionSummary, TestSummary};
use crate::analysis::value_resolution::test_let_bound_literal;
use crate::domain::Probe;

/// One comparison before and after the edit, with the operand each reads.
pub(super) struct ComparedOperandEdit {
    operator: &'static str,
    old_operator: &'static str,
    old: String,
    new: String,
    limit: String,
    /// The compared operand is written left of the operator.
    leading: bool,
}

/// The edit, when it changed the compared operand and no related test's call
/// is read to separate the two versions.
pub(super) fn unseparated_edit(
    probe: &Probe,
    owner: &FunctionSummary,
    related_tests: &[&TestSummary],
) -> Option<ComparedOperandEdit> {
    let edit = compared_operand_edit(&probe.expression, probe.before.as_deref()?)?;
    let parameters = function_parameters(owner);
    let separated = related_tests
        .iter()
        .flat_map(|test| test.calls.iter().map(|call| (test.body.as_str(), call)))
        .filter(|(_, call)| call.name == owner.name)
        .filter_map(|(body, call)| Some((body, call_arguments(&call.text, &owner.name)?)))
        .any(|(body, arguments)| edit.separated_by(&parameters, &arguments, body));
    (!separated).then_some(edit)
}

/// The one changed condition, when both versions compare with the same limit
/// and read a different field or method result. Plain integer operands stay
/// with the reading that evaluates the whole owner.
fn compared_operand_edit(after: &str, before: &str) -> Option<ComparedOperandEdit> {
    let (new, old) = (boolean_conditions(after), boolean_conditions(before));
    if new.len() != old.len() {
        return None;
    }
    let mut changed = new
        .into_iter()
        .zip(old)
        .filter(|(new, old)| condition_without_layout(new) != condition_without_layout(old));
    let (new, old) = changed.next()?;
    if changed.next().is_some() {
        return None;
    }
    let (operator, new_left, new_right) = single_comparison(new)?;
    let (old_operator, old_left, old_right) = single_comparison(old)?;
    let (leading, new, old, limit) = match (new_left == old_left, new_right == old_right) {
        (false, true) => (true, new_left, old_left, new_right),
        (true, false) => (false, new_right, old_right, new_left),
        _ => return None,
    };
    let reads_a_member = |operand: &str| {
        operand
            .split_once('.')
            .is_some_and(|(_, member)| member.starts_with(|ch: char| ch.is_ascii_lowercase()))
    };
    if integer(&limit).is_none() || !(reads_a_member(&new) || reads_a_member(&old)) {
        return None;
    }
    Some(ComparedOperandEdit {
        operator,
        old_operator,
        old,
        new,
        limit,
        leading,
    })
}

impl ComparedOperandEdit {
    pub(super) fn summary(&self) -> String {
        format!(
            "The edit changes the compared value from `{}` to `{}`, and ripr reads no related test input at which the two comparisons differ, so an input at the boundary does not establish that the change is reached",
            self.old, self.new
        )
    }

    /// Whether the versions differ at the call that passes `arguments` in a
    /// test with `body`.
    fn separated_by(&self, parameters: &[String], arguments: &[String], body: &str) -> bool {
        let value = |operand: &str| operand_value(operand, parameters, arguments, body);
        let Some(((old, new), limit)) = value(&self.old)
            .zip(value(&self.new))
            .zip(integer(&self.limit))
        else {
            return false;
        };
        let holds = |operator: &str, compared: i128| {
            let (left, right) = if self.leading {
                (compared, limit)
            } else {
                (limit, compared)
            };
            match operator {
                ">=" => left >= right,
                "<=" => left <= right,
                "==" => left == right,
                "!=" => left != right,
                ">" => left > right,
                _ => left < right,
            }
        };
        holds(self.old_operator, old) != holds(self.operator, new)
    }
}

/// The value one call gives `operand`: a parameter, a parameter's field or
/// the length of a string parameter, trimmed or not. Any other operand, and
/// any argument that does not spell the value, is unread.
fn operand_value(
    operand: &str,
    parameters: &[String],
    arguments: &[String],
    body: &str,
) -> Option<i128> {
    let (parameter, member) = match operand.split_once('.') {
        Some((parameter, member)) => (parameter, Some(member)),
        None => (operand, None),
    };
    let position = parameters.iter().position(|name| name == parameter)?;
    let argument = arguments.get(position)?.trim();
    let Some(member) = member else {
        return integer_in(argument, body);
    };
    if let Some(text) = plain_string(argument) {
        let (text, measure) = match member.strip_prefix("trim().") {
            Some(measure) => (text.trim(), measure),
            None => (text, member),
        };
        return match measure {
            "len()" => i128::try_from(text.len()).ok(),
            "chars().count()" => i128::try_from(text.chars().count()).ok(),
            _ => None,
        };
    }
    let field = std::iter::once(member.to_string()).collect();
    let values = record_argument_fields(argument, &field)?;
    integer_in(values.first()?, body)
}

/// The integer that `text` spells, or that the one immutable `let` of the
/// local it names holds.
fn integer_in(text: &str, body: &str) -> Option<i128> {
    integer(text).or_else(|| integer(&test_let_bound_literal(body, text.trim())?))
}

/// The text of a string literal without escapes.
fn plain_string(argument: &str) -> Option<&str> {
    argument
        .strip_prefix('"')?
        .strip_suffix('"')
        .filter(|text| !text.contains(['"', '\\']))
}

fn integer(text: &str) -> Option<i128> {
    let text = text.trim();
    let digits = text.strip_prefix('-').unwrap_or(text);
    if !digits.starts_with(|ch: char| ch.is_ascii_digit())
        || !digits.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
    {
        return None;
    }
    text.replace('_', "").parse().ok()
}
