//! A changed comparison joined to boolean parameters by `||` (#20206).
//!
//! In `if flag || price >= 100` the comparison decides the result only when
//! `flag` is false, so a boundary call that passes `flag = true` takes the
//! branch on either side of a `>` to `>=` edit. This reading only ever
//! withholds boundary credit, and only when it has read every call of the
//! owner in full: each one spells the guards as `true` or `false` and the
//! compared argument as a plain decimal number, and none of them holds every
//! guard false while sitting on the boundary. Anything it cannot read that
//! way keeps the reading the condition had without it.

use super::super::rust_index::{FunctionSummary, RustIndex};
use crate::domain::Probe;

/// `flag` asks for the argument `true`; `!flag` asks for `false`.
type Guard = (String, bool);

struct Disjunction {
    guards: Vec<Guard>,
    left: String,
    operator: &'static str,
    right: String,
}

impl Disjunction {
    /// The compared parameter and the boundary literal.
    fn compared(&self, parameters: &[String]) -> Option<(&str, &str)> {
        let is_parameter = |operand: &str| parameters.iter().any(|name| name == operand);
        match (is_parameter(&self.left), is_parameter(&self.right)) {
            (true, false) => Some((&self.left, &self.right)),
            (false, true) => Some((&self.right, &self.left)),
            _ => None,
        }
    }
}

fn is_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        && text.chars().all(is_word)
}

/// A plain decimal integer (`100`, `10_000`), read as its value.
fn decimal(text: &str) -> Option<u128> {
    (text.starts_with(|ch: char| ch.is_ascii_digit())
        && text.chars().all(|ch| ch.is_ascii_digit() || ch == '_'))
    .then(|| text.replace('_', "").parse().ok())
    .flatten()
}

/// `a || !b || x > 100`: operands that are each a plain name, a negated
/// plain name, or the one ordering comparison between a name and a number.
fn parse(predicate: &str) -> Option<Disjunction> {
    let plain = predicate
        .chars()
        .all(|ch| is_word(ch) || matches!(ch, ' ' | '!' | '<' | '>' | '=' | '|'));
    if !plain {
        return None;
    }
    let mut guards = Vec::new();
    let mut comparison = None;
    for operand in predicate.split("||") {
        let operand = operand.trim();
        if operand.contains('|') {
            return None;
        }
        if let Some(operator) = [">=", "<=", ">", "<"]
            .into_iter()
            .find(|operator| operand.contains(operator))
        {
            let (left, right) = operand.split_once(operator)?;
            let (left, right) = (left.trim(), right.trim());
            let sides_are_plain = [left, right]
                .iter()
                .all(|side| is_identifier(side) || decimal(side).is_some());
            if !sides_are_plain || comparison.is_some() {
                return None;
            }
            comparison = Some((left.to_string(), operator, right.to_string()));
        } else {
            let (name, negated) = match operand.strip_prefix('!') {
                Some(name) => (name.trim(), true),
                None => (operand, false),
            };
            if !is_identifier(name) || matches!(name, "true" | "false") {
                return None;
            }
            guards.push((name.to_string(), negated));
        }
    }
    let (left, operator, right) = comparison?;
    (!guards.is_empty()).then_some(Disjunction {
        guards,
        left,
        operator,
        right,
    })
}

/// Why no call can tell the old comparison from the new one, when that is
/// what every call of the owner in the workspace shows. `None` leaves the
/// probe to the readings it had before this one.
pub(in crate::analysis) fn boundary_no_call_decides(
    probe: &Probe,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<String> {
    let new = parse(probe.expression.trim())?;
    let old = parse(probe.before.as_deref()?.trim())?;
    // Only the operator moved, between the strict and the inclusive form of
    // one direction: the two versions then differ at the boundary value and
    // nowhere else.
    let flipped = matches!(
        (old.operator, new.operator),
        (">", ">=") | (">=", ">") | ("<", "<=") | ("<=", "<")
    );
    if !flipped || old.guards != new.guards || old.left != new.left || old.right != new.right {
        return None;
    }
    let parameters = super::activation::function_parameters(owner);
    let (compared, boundary) = new.compared(&parameters)?;
    let boundary_value = decimal(boundary)?;
    let position = |name: &str| parameters.iter().position(|parameter| parameter == name);
    let compared_at = position(compared)?;
    let guards = new
        .guards
        .iter()
        .map(|(name, negated)| {
            (name != compared)
                .then(|| position(name))
                .flatten()
                .map(|at| (at, *negated))
        })
        .collect::<Option<Vec<_>>>()?;
    if !owner_reads_callers_values(probe, owner, index, &new, compared) {
        return None;
    }
    let mut definitions = 0usize;
    let mut calls = 0usize;
    for file in index.files().values() {
        let source: &str = &file.data().source;
        if source.contains("include!") {
            return None;
        }
        for (start, _) in source.match_indices(owner.name.as_str()) {
            let after = &source[start + owner.name.len()..];
            if source[..start].chars().next_back().is_some_and(is_word)
                || after.chars().next().is_some_and(is_word)
            {
                continue;
            }
            if source[..start].trim_end().ends_with("fn")
                && source[..start].ends_with(char::is_whitespace)
            {
                definitions += 1;
                continue;
            }
            let after = after.trim_start();
            let Some(arguments) = after.strip_prefix('(') else {
                // A plain import is the one mention that is not a call;
                // a rename, a function value or a macro token may be.
                let line = source[..start]
                    .rsplit('\n')
                    .next()
                    .unwrap_or("")
                    .trim_start();
                let imported = (line.starts_with("use ") || line.starts_with("pub use "))
                    && after.starts_with([';', ',', '}']);
                if imported {
                    continue;
                }
                return None;
            };
            let arguments = &arguments[..arguments.find(')')?];
            let arguments: Vec<&str> = arguments.split(',').map(str::trim).collect();
            let arguments = match arguments.split_last() {
                Some((last, rest)) if last.is_empty() => rest,
                _ => &arguments[..],
            };
            if arguments.len() != parameters.len() {
                return None;
            }
            let fed = decimal(arguments[compared_at])?;
            let mut decides = fed == boundary_value;
            for (at, negated) in &guards {
                // An operand `flag` is false for `false`; `!flag` for `true`.
                let operand_false = match arguments[*at] {
                    "true" => *negated,
                    "false" => !*negated,
                    _ => return None,
                };
                decides &= operand_false;
            }
            if decides {
                return None;
            }
            calls += 1;
        }
    }
    if definitions != 1 || calls == 0 {
        return None;
    }
    let others = new
        .guards
        .iter()
        .map(|(name, negated)| format!("`{name} = {negated}`"))
        .collect::<Vec<_>>()
        .join(" and ");
    Some(format!(
        "the changed boundary `{} {} {}` decides the result only when {others}, and no call of `{}` with {others} passes `{compared}` at the boundary value `{boundary}`, so ripr cannot tell whether a test reaches it",
        new.left, new.operator, new.right, owner.name
    ))
}

/// Whether the changed line is `if <the disjunction> {`, the owner's first
/// decision, in a function without `self` whose body does not mention the
/// condition's parameters before that line.
fn owner_reads_callers_values(
    probe: &Probe,
    owner: &FunctionSummary,
    index: &RustIndex,
    disjunction: &Disjunction,
    compared: &str,
) -> bool {
    let Some(file) = index.files().get(&owner.file) else {
        return false;
    };
    let source: &str = &file.data().source;
    let line = probe.location.line;
    let squash = |text: &str| text.split_whitespace().collect::<String>();
    let opens_the_condition = source
        .lines()
        .nth(line.saturating_sub(1))
        .and_then(|text| text.trim().strip_prefix("if "))
        .and_then(|text| text.strip_suffix('{'))
        .is_some_and(|text| squash(text) == squash(&probe.expression));
    if !opens_the_condition || line <= owner.start_line {
        return false;
    }
    let head = source
        .lines()
        .skip(owner.start_line.saturating_sub(1))
        .take(line - owner.start_line)
        .collect::<Vec<_>>()
        .join("\n");
    let Some((signature, body)) = head.split_once('{') else {
        return false;
    };
    let mentions = |text: &str, name: &str| {
        text.match_indices(name).any(|(start, _)| {
            !text[..start].chars().next_back().is_some_and(is_word)
                && !text[start + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_word)
        })
    };
    !mentions(signature, "self")
        && !mentions(signature, "mut")
        && disjunction
            .guards
            .iter()
            .map(|(name, _)| name.as_str())
            .chain([compared])
            .all(|name| !mentions(body, name))
        && super::activation::changed_line_is_first_decision(owner.start_line, source, line, false)
}
