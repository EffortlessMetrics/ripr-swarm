//! Looks for an input that the two versions of a function answer differently.
//!
//! The tested calls all give one value, so a test that notices the edit needs
//! another input. The search changes one argument of a tested call at a time,
//! to nearby values and to values built from the literals of the changed line
//! and the other arguments, and runs both versions. A second round first turns
//! one `bool` argument over, for `x > 100 or flag`. An edit that changes no result (`sum(n)` made
//! `sum(n, 0)`) has no such input, and then the credit stays.

use super::super::PythonOwner;
use super::{Module, Run, Value};
use rustpython_parser::{Mode, Tok, lexer::lex};

/// The positional and the keyword arguments of one call.
pub(super) type Arguments = (Vec<Value>, Vec<(String, Value)>);

/// Tested calls the search starts from, and calls it runs in all.
const MAX_STARTS: usize = 8;
const MAX_RUNS: usize = 1200;
/// Calls that may give no answer: a loop that never ends costs a whole run.
const MAX_UNREAD: usize = 60;
/// Lists inside lists that are varied.
const MAX_DEPTH: usize = 3;
/// The longest input or value a message shows.
const SHOWN: usize = 60;

/// An input that tells the two versions apart.
pub(super) struct TellingInput {
    /// `n == -1`.
    pub(super) input: String,
    /// How both versions end for it.
    pub(super) results: String,
}

pub(super) fn telling_input(
    owner: &PythonOwner,
    (old, new): (&Module<'_>, &Module<'_>),
    given: &[Arguments],
    changed_lines: &[&str],
) -> Option<TellingInput> {
    let literals = literals(changed_lines);
    let mut runs = 0;
    let mut unread = 0;
    let starts: Vec<Arguments> = given.iter().take(MAX_STARTS).cloned().collect();
    let turned: Vec<Arguments> = starts.iter().flat_map(with_a_flag_turned).collect();
    for (positional, keywords) in starts.iter().chain(&turned) {
        for at in 0..positional.len() + keywords.len() {
            let (name, tested) = match at.checked_sub(positional.len()) {
                None => (owner.parameters.get(at)?.name.as_str(), positional.get(at)?),
                Some(at) => {
                    let (name, value) = keywords.get(at)?;
                    (name.as_str(), value)
                }
            };
            // `x - y > 100`: the bound of `x` stands `y` away from the literal.
            let others = positional
                .iter()
                .chain(keywords.iter().map(|(_, value)| value))
                .enumerate()
                .filter(|(other, _)| *other != at)
                .filter_map(|(_, value)| match value {
                    Value::Int(value) => Some(*value),
                    _ => None,
                });
            let mut values = nearby(tested, &literals, MAX_DEPTH);
            if let Value::Int(tested) = tested {
                values.extend(beside(*tested, &literals, others));
            }
            for value in values {
                runs += 1;
                if runs > MAX_RUNS {
                    return None;
                }
                let (mut positional, mut keywords) = (positional.clone(), keywords.clone());
                match at.checked_sub(positional.len()) {
                    None => *positional.get_mut(at)? = value.clone(),
                    Some(at) => keywords.get_mut(at)?.1 = value.clone(),
                }
                let answer = |module| {
                    Run::new(module).answer(&owner.name, positional.clone(), keywords.clone())
                };
                let (Some(before), Some(after)) = (answer(old), answer(new)) else {
                    unread += 1;
                    if unread > MAX_UNREAD {
                        return None;
                    }
                    continue;
                };
                // Values that cannot be compared tell nothing.
                if before.alike(&after, |left, right| left.equals(right) != Some(false)) {
                    continue;
                }
                let verbs = (before.verb(), after.verb());
                let texts = (value.repr(), before.shown(SHOWN), after.shown(SHOWN), {
                    let mut given = Vec::new();
                    given.extend(positional.iter().map(Value::repr));
                    given.extend(
                        keywords
                            .iter()
                            .map(|(name, value)| Some(format!("{name}={}", value.repr()?))),
                    );
                    given.into_iter().collect::<Option<Vec<_>>>()
                });
                let (Some(value), Some(before), Some(after), Some(given)) = texts else {
                    continue;
                };
                let call = format!("{}({})", owner.name, given.join(", "));
                if [&value, &before, &after, &call]
                    .iter()
                    .any(|text| text.len() > SHOWN)
                {
                    continue;
                }
                return Some(TellingInput {
                    input: format!("{name} == {value}"),
                    results: if verbs.0 == verbs.1 {
                        format!(
                            "`{call}` {} `{before}` with the old line and `{after}` with the new one",
                            verbs.0
                        )
                    } else {
                        format!(
                            "`{call}` {} `{before}` with the old line and {} `{after}` with the new one",
                            verbs.0, verbs.1
                        )
                    },
                });
            }
        }
    }
    None
}

/// Like [`telling_input`], but uses `callable` (for constructors) and only
/// needs to find one input whose [`super::raised::Answer`] differs (#22273).
pub(super) fn telling_outcome_separator(
    owner: &PythonOwner,
    callable: &str,
    (old, new): (&Module<'_>, &Module<'_>),
    given: &[Arguments],
    changed_lines: &[&str],
) -> Option<TellingInput> {
    let literals = literals(changed_lines);
    let mut runs = 0;
    let mut unread = 0;
    for (positional, keywords) in given.iter().take(MAX_STARTS) {
        for at in 0..positional.len() + keywords.len() {
            let (name, tested) = match at.checked_sub(positional.len()) {
                None => (owner.parameters.get(at)?.name.as_str(), positional.get(at)?),
                Some(at) => {
                    let (name, value) = keywords.get(at)?;
                    (name.as_str(), value)
                }
            };
            for value in nearby(tested, &literals, MAX_DEPTH) {
                runs += 1;
                if runs > MAX_RUNS {
                    return None;
                }
                let (mut positional, mut keywords) = (positional.clone(), keywords.clone());
                match at.checked_sub(positional.len()) {
                    None => *positional.get_mut(at)? = value.clone(),
                    Some(at) => keywords.get_mut(at)?.1 = value.clone(),
                }
                let answer = |module| {
                    Run::new(module).answer(callable, positional.clone(), keywords.clone())
                };
                let (Some(before), Some(after)) = (answer(old), answer(new)) else {
                    unread += 1;
                    if unread > MAX_UNREAD {
                        return None;
                    }
                    continue;
                };
                if before.alike(&after, |left, right| left.equals(right) != Some(false)) {
                    continue;
                }
                let verbs = (before.verb(), after.verb());
                let texts = (value.repr(), before.shown(SHOWN), after.shown(SHOWN), {
                    let mut given = Vec::new();
                    given.extend(positional.iter().map(Value::repr));
                    given.extend(
                        keywords
                            .iter()
                            .map(|(name, value)| Some(format!("{name}={}", value.repr()?))),
                    );
                    given.into_iter().collect::<Option<Vec<_>>>()
                });
                let (Some(value), Some(before), Some(after), Some(given)) = texts else {
                    continue;
                };
                let call = format!("{callable}({})", given.join(", "));
                if [&value, &before, &after, &call]
                    .iter()
                    .any(|text| text.len() > SHOWN)
                {
                    continue;
                }
                return Some(TellingInput {
                    input: format!("{name} == {value}"),
                    results: if verbs.0 == verbs.1 {
                        format!(
                            "`{call}` {} `{before}` with the old line and `{after}` with the new one",
                            verbs.0
                        )
                    } else {
                        format!(
                            "`{call}` {} `{before}` with the old line and {} `{after}` with the new one",
                            verbs.0, verbs.1
                        )
                    },
                });
            }
        }
    }
    None
}

/// The call with one `bool` argument turned over, once for each it has.
fn with_a_flag_turned((positional, keywords): &Arguments) -> Vec<Arguments> {
    (0..positional.len() + keywords.len())
        .filter_map(|at| {
            let (mut positional, mut keywords) = (positional.clone(), keywords.clone());
            let flag = match at.checked_sub(positional.len()) {
                None => positional.get_mut(at)?,
                Some(at) => &mut keywords.get_mut(at)?.1,
            };
            let Value::Bool(set) = flag else {
                return None;
            };
            *set = !*set;
            Some((positional, keywords))
        })
        .collect()
}

/// Integers that stand another argument away from a literal.
fn beside(tested: i128, literals: &[Value], others: impl Iterator<Item = i128>) -> Vec<Value> {
    let mut found = Vec::new();
    for other in others {
        found.push(Some(other));
        for literal in literals {
            if let Value::Int(literal) = literal {
                found.extend([
                    literal.checked_add(other),
                    literal.checked_sub(other),
                    other.checked_sub(*literal),
                    literal.checked_div(other),
                ]);
            }
        }
    }
    found
        .into_iter()
        .flatten()
        .filter(|value| *value != tested)
        .map(Value::Int)
        .collect()
}

/// The number and text literals of the lines.
fn literals(lines: &[&str]) -> Vec<Value> {
    let mut found: Vec<Value> = Vec::new();
    for (token, _) in lines
        .iter()
        .flat_map(|line| lex(line, Mode::Module))
        .flatten()
    {
        let value = match token {
            Tok::Int { value } => value.to_string().parse().ok().map(Value::Int),
            Tok::Float { value } => value.is_finite().then_some(Value::Float(value)),
            Tok::String { value, kind, .. } if !kind.is_any_fstring() && value.is_ascii() => {
                Some(Value::Str(value))
            }
            _ => None,
        };
        if let Some(value) = value
            && found.iter().all(|known| known.equals(&value) != Some(true))
        {
            found.push(value);
        }
    }
    found
}

/// Values to try in place of `tested`, the plainest first.
fn nearby(tested: &Value, literals: &[Value], depth: usize) -> Vec<Value> {
    let Some(inside) = depth.checked_sub(1) else {
        return Vec::new();
    };
    let mut values = match tested {
        Value::None => Vec::new(),
        Value::Bool(value) => vec![Value::Bool(!value)],
        Value::Int(value) => integers(*value, literals),
        Value::Float(value) => {
            let mut floats: Vec<f64> = Vec::new();
            for literal in literals {
                match literal {
                    Value::Int(value) if value.unsigned_abs() < 1 << 40 => {
                        let value = *value as f64;
                        floats.extend([value, value + 0.5, value - 0.5]);
                    }
                    Value::Float(value) => floats.extend([*value, value + 0.5, value - 0.5]),
                    _ => {}
                }
            }
            floats.extend([0.0, 1.0, -1.0, 0.5, 2.5, -value, value + 1.0, value - 1.0]);
            floats.extend([12.25, 1.234, 1234.5678]);
            floats
                .into_iter()
                .filter(|value| value.is_finite())
                .map(Value::Float)
                .collect()
        }
        Value::Str(text) => texts(text, literals).into_iter().map(Value::Str).collect(),
        Value::List(items) => lists(items, literals, inside)
            .into_iter()
            .map(Value::List)
            .collect(),
        Value::Tuple(items) => lists(items, literals, inside)
            .into_iter()
            .map(Value::Tuple)
            .collect(),
        Value::Dict(_) => vec![Value::Dict(Vec::new())],
    };
    values.retain(|value| value.equals(tested) != Some(true));
    values
}

fn integers(value: i128, literals: &[Value]) -> Vec<Value> {
    let mut integers = Vec::new();
    for literal in literals {
        if let Value::Int(literal) = literal {
            integers.extend([
                Some(*literal),
                literal.checked_add(1),
                literal.checked_sub(1),
            ]);
        }
    }
    integers.extend([Some(0), Some(1), Some(-1), Some(2)]);
    integers.extend([
        value.checked_add(1),
        value.checked_sub(1),
        value.checked_neg(),
        Some(10),
        Some(100),
        Some(1000),
    ]);
    // A limit on a computed operand (`n * n < 9`, `n * 2 < 50`) is reached far
    // from the literal.
    for literal in literals {
        if let Value::Int(literal) = literal {
            integers.extend([literal.checked_isqrt(), Some(literal / 2)]);
            // The operand may be a tenth or a hundredth of the input.
            integers.extend([10, 100].map(|scale| literal.checked_mul(scale)));
        }
    }
    integers.extend((3..=9).map(Some));
    let mut values: Vec<Value> = integers.into_iter().flatten().map(Value::Int).collect();
    if value.unsigned_abs() < 1 << 40 {
        values.push(Value::Float(value as f64 + 0.5));
    }
    values
}

fn texts(text: &str, literals: &[Value]) -> Vec<String> {
    let mut texts = Vec::new();
    for literal in literals {
        match literal {
            Value::Str(part) if !part.is_empty() => texts.extend([
                part.clone(),
                part.repeat(2),
                format!("x{part}"),
                format!("{part}x"),
                format!("x{part}y{part}z"),
                part.to_ascii_uppercase(),
            ]),
            // A length limit.
            Value::Int(length @ 0..=40) => {
                for length in [*length, length + 1] {
                    texts.extend(
                        usize::try_from(length)
                            .ok()
                            .and_then(|length| LETTERS.get(..length))
                            .map(str::to_string),
                    );
                }
            }
            _ => {}
        }
    }
    texts.extend([
        String::new(),
        text.to_ascii_uppercase(),
        text.to_ascii_lowercase(),
        format!("{text} "),
        format!(" {text}"),
        format!("{text}{text}"),
        format!("{text} {text}"),
        text.chars().rev().collect(),
        "a".to_string(),
        "A b".to_string(),
        "1".to_string(),
    ]);
    texts
}

const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz";

fn lists(items: &[Value], literals: &[Value], depth: usize) -> Vec<Vec<Value>> {
    let mut lists = vec![Vec::new()];
    if let Some(first) = items.first() {
        let others = nearby(first, literals, depth);
        lists.push([items, std::slice::from_ref(first)].concat());
        lists.extend(others.iter().map(|other| vec![other.clone()]));
        lists.extend(
            others
                .iter()
                .map(|other| [items, std::slice::from_ref(other)].concat()),
        );
        lists.extend(
            others
                .iter()
                .map(|other| [std::slice::from_ref(other), items].concat()),
        );
    }
    let mut reversed = items.to_vec();
    reversed.reverse();
    lists.push(reversed);
    lists
}
