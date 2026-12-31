//! #21959: a selected arm whose old and new body give one number for the
//! tested input does not observe the change.
//!
//! `Some(a) => a * 2` (from `a + 2`) under `assert_eq!(f(Some(2)), 4)` runs
//! the changed arm and passes on both versions. Where both one-line bodies
//! are integer arithmetic over literals, the names the arm's pattern binds
//! and the owner's parameters, and the call spells each of those as a plain
//! integer, both bodies are evaluated. Anything else (a field, a call, a cast,
//! a local) is not read, and the arm's selection stands. The reading can only
//! withhold credit.

use super::{
    FunctionSummary, arm_pattern_text, find_fat_arrow, function_parameters, is_identifier,
    literal_value, parameter_declaration, parameter_may_change, parameter_name,
    reference_scrutinee, same_pattern, split_top_level_arguments, variant_parts, without_comments,
};
use crate::analysis::classify::value_transfer::{
    EvalOutcome, ExactInputs, TypedValue, evaluate_initializer,
};
use crate::analysis::extract::integer_element;

/// Both versions of a changed one-line arm body, and where the names they
/// read come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ArmBodyChange {
    current: String,
    before: String,
    names: Vec<(String, NameSource)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameSource {
    /// The whole scrutinee (`n => n * 2`).
    Input,
    /// Entry `N` of the scrutinee's tuple payload (`Some(a) => ..`).
    Payload(usize),
    /// The owner's parameter `N`, without the `self` receiver.
    Parameter(usize),
}

impl ArmBodyChange {
    /// `None` unless `current` and `before` are the same arm with two
    /// different arithmetic bodies whose every name is read.
    pub(super) fn read(owner: &FunctionSummary, current: &str, before: &str) -> Option<Self> {
        let pattern = arm_pattern_text(current)?;
        if !same_pattern(&arm_pattern_text(before)?, &pattern) {
            return None;
        }
        let bound = pattern_names(&pattern)?;
        let (current, before) = (arithmetic_body(current)?, arithmetic_body(before)?);
        if current == before {
            return None;
        }
        let parameters = function_parameters(owner);
        let mut names: Vec<(String, NameSource)> = Vec::new();
        for name in body_names(&current).chain(body_names(&before)) {
            if names.iter().any(|(known, _)| known == name) {
                continue;
            }
            let source = match bound.iter().find(|(known, _)| known == name) {
                Some((_, source)) => *source,
                None => {
                    let index = parameters
                        .iter()
                        .position(|parameter| parameter_name(parameter) == name)?;
                    let mutable = parameter_declaration(owner, name)?.mutable;
                    if parameter_may_change(owner, name, mutable) {
                        return None;
                    }
                    NameSource::Parameter(index)
                }
            };
            names.push((name.to_string(), source));
        }
        let change = Self {
            current,
            before,
            names,
        };
        change.differs_somewhere().then_some(change)
    }

    /// Whether some input tells the two bodies apart. `6` and `2 + 4`, or
    /// `a * 2` and `a + a`, are one number everywhere: a test that pins the arm
    /// cannot do more, and keeps its credit. The bodies are compared at small
    /// and large numbers and around each number they spell. Where no input is
    /// read at all, they count as different.
    fn differs_somewhere(&self) -> bool {
        let spelled = [&self.current, &self.before]
            .into_iter()
            .flat_map(|body| body.split(|ch: char| !ch.is_ascii_digit()))
            .filter_map(|digits| digits.parse::<u32>().ok())
            .flat_map(|number| [number.saturating_sub(1), number, number.saturating_add(1)]);
        let values = [0, 1, 2, 3, 7, 101, 10_007]
            .into_iter()
            .chain(spelled)
            .collect::<Vec<u32>>();
        let mut read = false;
        // Each name takes each value beside fixed others, and all take it at once.
        for varied in 0..=self.names.len() {
            for value in &values {
                let mut inputs = ExactInputs::new();
                for (index, (name, _)) in self.names.iter().enumerate() {
                    let given = if index == varied || varied == self.names.len() {
                        value.to_string()
                    } else {
                        (2 * index + 3).to_string()
                    };
                    inputs.insert(name.clone(), given);
                }
                match (
                    number(&self.current, &inputs),
                    number(&self.before, &inputs),
                ) {
                    (None, None) => {}
                    (current, before) if current != before => return true,
                    _ => read = true,
                }
            }
        }
        !read
    }

    /// Whether both bodies are one number for a call that passes `input` to
    /// the `match` and `arguments` to the owner.
    pub(super) fn agrees(&self, input: &str, arguments: &[&str]) -> bool {
        let payload = variant_parts(input)
            .and_then(|parts| parts.payload)
            .and_then(split_top_level_arguments)
            .unwrap_or_default();
        let mut inputs = ExactInputs::new();
        for (name, source) in &self.names {
            let value = match source {
                NameSource::Input => Some(input),
                NameSource::Payload(index) => payload.get(*index).map(|entry| entry.trim()),
                NameSource::Parameter(index) => arguments.get(*index).copied(),
            };
            let Some(value) = value else {
                return false;
            };
            let value = reference_scrutinee::borrowed_argument(value).unwrap_or(value);
            // The call's text is in the test's scope: `n` there is a local of
            // the test, not the arm's `n`, and it is not read.
            let Some(value) = plain_number(value.trim()) else {
                return false;
            };
            inputs.insert(name.clone(), value.to_string());
        }
        number(&self.current, &inputs)
            .is_some_and(|value| number(&self.before, &inputs) == Some(value))
    }
}

/// The number an argument spells, with no name in it: `2`, `2u32` or `(1 + 1)`.
fn plain_number(argument: &str) -> Option<usize> {
    match integer_element(argument) {
        Some(value) => usize::try_from(value).ok(),
        None => number(argument, &ExactInputs::new()),
    }
}

/// The number `body` is for `inputs`.
fn number(body: &str, inputs: &ExactInputs) -> Option<usize> {
    match evaluate_initializer(body, inputs) {
        EvalOutcome::Exact {
            value: TypedValue::Index(value),
            ..
        } => Some(value),
        _ => None,
    }
}

/// The names the pattern binds, or `None` when it may bind one this reading
/// does not place (`n @ 1..=9`, `Kind::B { size }`, `Some((a, b))`).
fn pattern_names(pattern: &str) -> Option<Vec<(String, NameSource)>> {
    let binding = |text: &str| {
        let name = text.trim();
        let name = name.strip_prefix("ref ").unwrap_or(name).trim();
        (is_identifier(name)
            && name.starts_with(crate::analysis::starts_value_name)
            && !matches!(name, "true" | "false"))
        .then(|| name.to_string())
    };
    let pattern = pattern.trim();
    if let Some(name) = binding(pattern) {
        return Some(vec![(name, NameSource::Input)]);
    }
    let Some(parts) = variant_parts(pattern) else {
        // Literals, ranges and alternatives of names without a payload.
        return (!pattern.contains(['(', '{', '[', '@', '&'])
            && !pattern
                .split(|ch: char| ch.is_whitespace())
                .any(|word| word == "if"))
        .then(Vec::new);
    };
    let Some(payload) = parts.payload else {
        return Some(Vec::new());
    };
    if !pattern.ends_with(')') {
        return None;
    }
    let mut names = Vec::new();
    for (index, entry) in split_top_level_arguments(payload)?.iter().enumerate() {
        let entry = entry.trim();
        if let Some(name) = binding(entry) {
            names.push((name, NameSource::Payload(index)));
        } else if entry != "_" && literal_value(entry).is_none() {
            return None;
        }
    }
    Some(names)
}

/// The arm's body when it is integer arithmetic over names and literals, with
/// the `*` of each dereferenced name blanked.
fn arithmetic_body(arm: &str) -> Option<String> {
    let body = without_comments(&arm[find_fat_arrow(arm)? + 2..])?;
    let body = body.trim().trim_end_matches(',').trim_end();
    if body.is_empty()
        || !body.chars().all(|ch| {
            crate::analysis::is_name_letter(ch) || ch.is_whitespace() || "_+-*/%()".contains(ch)
        })
    {
        return None;
    }
    let mut before = None;
    Some(
        body.chars()
            .map(|ch| {
                let dereferences = ch == '*' && before.is_none_or(|last| "(+-*/%".contains(last));
                if !ch.is_whitespace() && !dereferences {
                    before = Some(ch);
                }
                if dereferences { ' ' } else { ch }
            })
            .collect::<String>()
            .trim()
            .to_string(),
    )
}

/// The words of an arithmetic body that are not numbers.
fn body_names(body: &str) -> impl Iterator<Item = &str> {
    body.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .filter(|word| !word.is_empty() && !word.starts_with(|ch: char| ch.is_ascii_digit()))
}

#[cfg(test)]
mod tests;
