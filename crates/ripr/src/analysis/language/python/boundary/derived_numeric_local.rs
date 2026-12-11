//! #17746: a predicate on a local derived from one parameter.
//!
//! `n = abs(float(value))` followed by `if n == 1 and not gnu:` compares a
//! local, so a call's literal argument for `value` never reached the
//! comparison and an exact boundary assertion stayed unconfirmed. The
//! `len(parameter)` rule (#11103) already reads one such local. This reads a
//! second shape: a once-bound local whose value is the parameter itself or
//! the parameter under `abs`, `float` and `int`, in any nesting.
//!
//! The value is computed only for literals whose result is certain:
//! - the bare parameter keeps whatever literal the call bound;
//! - `float` and `abs` take a plain decimal integer or a plain `d.d` float
//!   literal, optionally negative (`float(1)` equals `1`, so the spelling is
//!   kept; `abs` drops the sign);
//! - `int` takes a plain decimal integer only (no truncation is computed).
//!
//! Any other derivation (`value * 2`, a method call, a second argument) is
//! not read, so the operand stays unresolved. All or nothing across the
//! strong rows, like the `len` rule: one row with an unreadable argument
//! could sit on the boundary unseen.
//!
//! Static evidence only: this places a literal, it does not run the test.

use super::{
    Binding, CallRow, PythonOwner, is_python_identifier_char, is_simple_operand,
    name_rebound_in_owner, owner_binding_lines,
};
use crate::analysis::language::python::guard_activation::owner_body_start;

/// One builtin applied on the way from the parameter to the local.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Abs,
    Float,
    Int,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Self::Abs => "abs",
            Self::Float => "float",
            Self::Int => "int",
        }
    }
}

/// The owner parameter `local` derives from and the builtins applied to it,
/// innermost first, when the local's single binding in the owner is
/// `local = <chain>(parameter)` (or the bare parameter) above the changed
/// line, the parameter is never rebound, and the module binds none of the
/// builtins the chain names.
pub(super) fn parameter(
    owner_source: &str,
    owner: &PythonOwner,
    local: &str,
    changed_line_text: &str,
) -> Option<(String, Vec<Step>)> {
    if !is_simple_operand(local) || local.contains('.') {
        return None;
    }
    let bindings = owner_binding_lines(owner_source, owner, local);
    let [(binding_index, binding)] = bindings.as_slice() else {
        return None;
    };
    // A parameter of the same name keeps the call's value on any path that
    // skips the binding, and a binding nested in a branch or loop may not
    // run, so the binding must be a statement of the owner body itself.
    if owner
        .parameters
        .iter()
        .any(|parameter| parameter.name == local)
        || !binds_at_body_level(owner_source, owner, *binding_index)
    {
        return None;
    }
    let suffix = binding.strip_prefix(local)?.trim_start();
    let value = match suffix.strip_prefix(':') {
        Some(annotated) => annotated.split_once('=')?.1.trim(),
        None => suffix.strip_prefix('=')?.trim(),
    };
    // `n = value == 1` and `n == value` are not a plain binding of a chain.
    if value.starts_with('=') {
        return None;
    }
    let mut steps = Vec::new();
    let mut inner = value;
    loop {
        let step = [Step::Abs, Step::Float, Step::Int]
            .into_iter()
            .find_map(|step| {
                let argument = inner
                    .strip_prefix(step.name())?
                    .trim_start()
                    .strip_prefix('(')?
                    .strip_suffix(')')?;
                Some((step, argument.trim()))
            });
        match step {
            Some((step, argument)) => {
                steps.push(step);
                inner = argument;
            }
            None => break,
        }
    }
    steps.reverse();
    let argument = inner;
    let parameter_ok = !argument.is_empty()
        && argument.chars().all(is_python_identifier_char)
        && !argument.starts_with(|ch: char| ch.is_ascii_digit())
        && argument != local
        && owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == argument)
        && !name_rebound_in_owner(owner_source, owner, argument);
    if !parameter_ok {
        return None;
    }
    let builtins: Vec<&str> = steps.iter().map(|step| step.name()).collect();
    if !binding_shape::confirms_single_binding(
        owner_source,
        owner,
        local,
        argument,
        binding_index + 1,
        &builtins,
    ) {
        return None;
    }
    // A parameter or any module binding of the builtin's name may shadow it.
    let shadowed = steps.iter().any(|step| {
        owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == step.name())
            || crate::analysis::language::python::related_tests::text_binds_name(
                owner_source,
                step.name(),
            )
    });
    if shadowed {
        return None;
    }
    let changed_index = owner_source
        .lines()
        .enumerate()
        .skip(owner.start_line)
        .take(owner.end_line.saturating_sub(owner.start_line))
        .find(|(_, line)| line.trim() == changed_line_text.trim())
        .map(|(index, _)| index)?;
    (*binding_index < changed_index).then(|| (argument.to_string(), steps))
}

/// Whether the line at zero-based `binding_index` is indented exactly like
/// the first statement of the owner body, so no branch, loop or handler
/// decides whether it runs.
fn binds_at_body_level(owner_source: &str, owner: &PythonOwner, binding_index: usize) -> bool {
    let indent = |line: &str| line.len() - line.trim_start().len();
    let body_indent = owner_source
        .lines()
        .skip(owner_body_start(owner_source, owner))
        .find(|line| !line.trim().is_empty())
        .map(indent);
    let binding_indent = owner_source.lines().nth(binding_index).map(indent);
    body_indent.is_some() && body_indent == binding_indent
}

/// Bind `local` in every row to the value `steps` give the literal the row's
/// call passes for `parameter`. All or nothing; returns whether it was bound.
pub(super) fn derive(rows: &mut [CallRow], local: &str, parameter: &str, steps: &[Step]) -> bool {
    let values: Option<Vec<Binding>> = rows
        .iter()
        .map(|row| {
            let bound = row.bindings.get(parameter)?;
            Some(Binding {
                value: apply(&bound.value, steps)?,
                from_default: bound.from_default,
            })
        })
        .collect();
    let Some(values) = values.filter(|values| !values.is_empty()) else {
        return false;
    };
    for (row, value) in rows.iter_mut().zip(values) {
        row.bindings.insert(local.to_string(), value);
    }
    true
}

/// `literal` after `steps`, or `None` when a step's result is not certain
/// from the literal's text.
fn apply(literal: &str, steps: &[Step]) -> Option<String> {
    let mut value = literal.trim().to_string();
    for step in steps {
        let (negative, magnitude) = match value.strip_prefix('-') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, value.as_str()),
        };
        let digits =
            |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let integer = digits(magnitude);
        let float = magnitude
            .split_once('.')
            .is_some_and(|(whole, fraction)| digits(whole) && digits(fraction));
        value = match step {
            Step::Int if integer => value,
            // `float` of an integer keeps the integer spelling only when
            // binary64 holds that integer exactly: `float(9007199254740993)`
            // is `9007199254740992.0`, so the local is not the literal
            // (review on #18214).
            Step::Float if integer => {
                if !float_holds_integer(magnitude) {
                    return None;
                }
                value
            }
            Step::Float if float => value,
            Step::Abs if integer || float => {
                if negative {
                    magnitude.to_string()
                } else {
                    value
                }
            }
            _ => return None,
        };
    }
    Some(value)
}

/// Whether binary64 holds the unsigned decimal integer `digits` exactly:
/// its significant bits, after the trailing zero bits, fit the 53-bit
/// mantissa. An integer too large to read is not held.
fn float_holds_integer(digits: &str) -> bool {
    digits
        .parse::<u128>()
        .is_ok_and(|integer| integer == 0 || (integer >> integer.trailing_zeros()) < (1u128 << 53))
}

mod binding_shape;

#[cfg(test)]
mod tests;
