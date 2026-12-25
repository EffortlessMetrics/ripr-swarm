//! Looks for an input that the two versions of a function answer differently.
//!
//! The tested calls all give one value, so a test that notices the edit needs
//! another input. The search changes one argument of a tested call at a time,
//! to nearby values and to values built from the literals of the changed line,
//! and runs both versions. An edit that changes no result (`a * b` made
//! `b * a`) has no such input: there is nothing a test could notice, so the
//! finding keeps its class.

use super::super::PythonOwner;
use super::{Module, Names, Run, Value};
use rustpython_parser::{Mode, Tok, lexer::lex};

/// The positional and the keyword arguments of one call.
pub(super) type Arguments = (Vec<Value>, Vec<(String, Value)>);

/// Tested calls the search starts from, and calls it runs in all.
const MAX_STARTS: usize = 8;
const MAX_RUNS: usize = 600;
/// Calls that may give no answer: a loop that never ends costs a whole run.
const MAX_UNREAD: usize = 60;
/// Lists inside lists that are varied.
const MAX_DEPTH: usize = 3;
/// The longest input or value a message shows.
const SHOWN: usize = 60;

/// An input that tells the two versions apart.
pub(super) struct TellingInput {
    /// `n == -1`, and what both versions return for it. `None` when they are
    /// too long to show.
    pub(super) shown: Option<(String, String)>,
}

pub(super) fn telling_input(
    owner: &PythonOwner,
    versions: (&Module<'_>, &Module<'_>),
    given: &[Arguments],
    changed_lines: &[&str],
) -> Option<TellingInput> {
    let mut search = Search {
        owner,
        versions,
        literals: literals(changed_lines),
        runs: 0,
        unread: 0,
        found: false,
    };
    let shown = given
        .iter()
        .take(MAX_STARTS)
        .find_map(|start| search.near(start));
    (search.found || shown.is_some()).then_some(TellingInput { shown })
}

struct Search<'s, 'a> {
    owner: &'s PythonOwner,
    versions: (&'s Module<'a>, &'s Module<'a>),
    literals: Vec<Value>,
    runs: usize,
    unread: usize,
    /// Some input gave two values, shown or not.
    found: bool,
}

impl Search<'_, '_> {
    /// The first call near `start` with two answers that can be shown.
    fn near(&mut self, (positional, keywords): &Arguments) -> Option<(String, String)> {
        let omitted = self.omitted(positional.len(), keywords);
        for at in 0..positional.len() + keywords.len() + omitted.len() {
            let after = at.checked_sub(positional.len());
            let (name, tested) = match after {
                None => (
                    self.owner.parameters.get(at)?.name.clone(),
                    positional.get(at)?.clone(),
                ),
                Some(at) => keywords.iter().chain(&omitted).nth(at)?.clone(),
            };
            for value in nearby(&tested, &self.literals, MAX_DEPTH) {
                let (mut positional, mut keywords) = (positional.clone(), keywords.clone());
                match after {
                    None => *positional.get_mut(at)? = value.clone(),
                    Some(at) => match keywords.get_mut(at) {
                        Some(keyword) => keyword.1 = value.clone(),
                        None => keywords.push((name.clone(), value.clone())),
                    },
                }
                if self.runs >= MAX_RUNS || self.unread > MAX_UNREAD {
                    return None;
                }
                self.runs += 1;
                let (old, new) = self.versions;
                let answer = |module| {
                    Run::new(module, None).call(
                        &self.owner.name,
                        positional.clone(),
                        keywords.clone(),
                    )
                };
                let (Some(before), Some(after)) = (answer(old), answer(new)) else {
                    self.unread += 1;
                    continue;
                };
                if before.equals(&after) != Some(false) {
                    continue;
                }
                self.found = true;
                let short = |value: &Value| value.repr().filter(|text| text.len() <= SHOWN);
                let given = positional.iter().map(Value::repr).chain(
                    keywords
                        .iter()
                        .map(|(name, value)| Some(format!("{name}={}", value.repr()?))),
                );
                let call = given
                    .collect::<Option<Vec<_>>>()
                    .map(|given| format!("{}({})", self.owner.name, given.join(", ")))
                    .filter(|call| call.len() <= SHOWN);
                if let (Some(value), Some(before), Some(after), Some(call)) =
                    (short(&value), short(&before), short(&after), call)
                {
                    return Some((
                        format!("{name} == {value}"),
                        format!(
                            "`{call}` returns `{before}` with the old line and `{after}` with the new one"
                        ),
                    ));
                }
            }
        }
        None
    }

    /// The parameters a call leaves out, with their defaults.
    fn omitted(&self, positional: usize, keywords: &[(String, Value)]) -> Vec<(String, Value)> {
        let (_, module) = self.versions;
        let Some(function) = module.functions.get(self.owner.name.as_str()) else {
            return Vec::new();
        };
        let arguments = &function.args;
        let listed = arguments.posonlyargs.iter().chain(&arguments.args);
        listed
            .skip(positional)
            .chain(&arguments.kwonlyargs)
            .filter_map(|parameter| {
                let name = parameter.def.arg.as_str();
                let default = parameter.default.as_deref()?;
                let given = keywords.iter().any(|(keyword, _)| keyword == name);
                let value = Run::new(module, None).value(default, &Names::new());
                Some((name.to_string(), value.filter(|_| !given)?))
            })
            .collect()
    }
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
        Value::Dict(entries) => {
            let mut dicts = vec![Vec::new()];
            for (at, (key, value)) in entries.iter().take(MAX_STARTS).enumerate() {
                for value in nearby(value, literals, inside) {
                    let mut entries = entries.clone();
                    if let Some(entry) = entries.get_mut(at) {
                        *entry = (key.clone(), value);
                    }
                    dicts.push(entries);
                }
            }
            dicts.into_iter().map(Value::Dict).collect()
        }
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
