//! Looks for an input that the two versions of a function answer differently.
//!
//! The tested calls all give one value, so a test that notices the edit needs
//! another input. The search changes one argument of a tested call at a time,
//! then two, to nearby values, to values built from the literals of the changed
//! line and the other arguments, and to the number where the answer changes. It
//! runs both versions. An edit that changes no result (`a * b` made
//! `b * a`) has no such input: there is nothing a test could notice, so the
//! finding keeps its class.

use super::super::module_constants::visit_exprs_in_statements;
use super::methods::{Arguments, Given};
use super::{Answer, Expr, Names, ast};

use super::super::PythonOwner;
use super::{Module, Run, Value};
use rustpython_parser::{
    Mode, Tok,
    lexer::{LexicalErrorType, lex},
};

/// Tested calls the search starts from, and calls it runs in all.
const MAX_STARTS: usize = 8;
const MAX_RUNS: usize = 2000;
/// Calls that may give no answer: a loop that never ends costs a whole run.
const MAX_UNREAD: usize = 150;
/// Lists inside lists that are varied.
const MAX_DEPTH: usize = 3;
/// Items of one list or dict that are varied.
const MAX_ITEMS: usize = 4;
/// Values one of these items takes.
const MAX_VALUES: usize = 40;
/// Values one argument takes while another is varied.
const MAX_PAIRED: usize = 8;
/// Places looked at where the answer changes between two numbers.
const MAX_CHANGES: usize = 3;
/// A number past the limits a function usually compares with.
const FAR: i128 = 1_000_000;
/// The longest literal that counts as a mark in a text.
const MAX_MARKS: usize = 4;
/// The longest input or value a message shows.
const SHOWN: usize = 60;

/// An input that tells the two versions apart.
pub(super) struct TellingInput {
    /// `n == -1`, and how both versions end for it. `None` when they are
    /// too long to show.
    pub(super) shown: Option<(String, String)>,
}

pub(super) fn telling_input(
    owner: &PythonOwner,
    versions: (&Module<'_>, &Module<'_>),
    given: &[Given],
    changed_lines: &[&str],
) -> Option<TellingInput> {
    let literals = literals(changed_lines);
    let mut search = Search {
        owner,
        versions,
        joined: joined(owner, versions.1, &literals),
        literals,
        runs: 0,
        unread: 0,
        found: false,
    };
    let given = given.get(..MAX_STARTS).unwrap_or(given);
    let shown = given
        .iter()
        .find_map(|start| search.near(start, None))
        .or_else(|| given.iter().find_map(|start| search.near_pairs(start)));
    (search.found || shown.is_some()).then_some(TellingInput { shown })
}

struct Search<'s, 'a> {
    owner: &'s PythonOwner,
    versions: (&'s Module<'a>, &'s Module<'a>),
    literals: Vec<Value>,
    /// Texts of several literals ([`joined`]).
    joined: Vec<Joined>,
    runs: usize,
    unread: usize,
    /// Some input gave two values, shown or not.
    found: bool,
}

/// A text of several literals.
struct Joined {
    /// The core between the marks of the changed line, or beside them:
    /// `split("=")[0]` keeps what stands on one side.
    whole: [Value; 3],
    /// What both hold without the marks of the changed line.
    core: Value,
}

/// An argument the search varies.
struct Varied {
    /// One of the arguments the object is built from.
    of_object: bool,
    /// Its place among the positional and then the keyword arguments; a
    /// parameter the call leaves out comes after them.
    at: usize,
    name: String,
    tested: Value,
}

/// How both versions end for one input.
enum Told {
    Same(Answer),
    Apart(Option<(String, String)>),
    Unread,
}

impl Search<'_, '_> {
    /// The first call near `start` with two answers that can be shown. `also` is
    /// an argument of `start` that no test gives.
    fn near(&mut self, start: &Given, also: Option<&str>) -> Option<(String, String)> {
        for varied in self.varied(start) {
            let mut answered = Vec::new();
            let mut values = nearby(&varied.tested, &self.literals, MAX_DEPTH);
            if let Value::Int(tested) = varied.tested {
                values.extend(beside(tested, &self.literals, others(start, &varied)));
            }
            if matches!(varied.tested, Value::Str(_)) {
                values.extend(self.joined.iter().flat_map(|joined| joined.whole.clone()));
            }
            for value in values {
                match self.told(start, &varied, &value, also)? {
                    Told::Apart(Some(shown)) => return Some(shown),
                    Told::Same(answer) => {
                        if let Value::Int(value) = value {
                            answered.push((value, answer));
                        }
                    }
                    Told::Apart(None) | Told::Unread => {}
                }
            }
            if let Some(shown) = self.between(start, &varied, answered, also) {
                return Some(shown);
            }
        }
        None
    }

    /// `2 * x > 100` made `2 * x >= 100` differs at `x == 50` only, and no
    /// literal says so. The answer changes between two of the numbers tried, so
    /// the place where it changes is looked for.
    fn between(
        &mut self,
        start: &Given,
        varied: &Varied,
        mut answered: Vec<(i128, Answer)>,
        also: Option<&str>,
    ) -> Option<(String, String)> {
        if answered.is_empty() {
            return None;
        }
        for far in [FAR, -FAR] {
            if let Told::Same(answer) = self.told(start, varied, &Value::Int(far), also)? {
                answered.push((far, answer));
            }
        }
        answered.sort_by_key(|(value, _)| *value);
        let mut changes: Vec<_> = answered
            .windows(2)
            .filter_map(|pair| match pair {
                [(low, before), (high, after)] if apart(before, after) => {
                    Some((*low, *high, before.verb() != after.verb(), before.clone()))
                }
                _ => None,
            })
            .collect();
        // `return n` changes everywhere; where a call starts to raise shows more.
        changes.sort_by_key(|(_, _, raises, _)| !raises);
        for (mut low, mut high, raises, before) in changes.into_iter().take(MAX_CHANGES) {
            let as_before = |answer: &Answer| {
                if raises {
                    answer.verb() == before.verb()
                } else {
                    !apart(answer, &before)
                }
            };
            while high - low > 1 {
                let middle = low + (high - low) / 2;
                match self.told(start, varied, &Value::Int(middle), also)? {
                    Told::Apart(Some(shown)) => return Some(shown),
                    Told::Same(answer) if as_before(&answer) => low = middle,
                    Told::Same(_) => high = middle,
                    Told::Apart(None) | Told::Unread => break,
                }
            }
        }
        None
    }

    /// Two arguments changed at once: `x >= 100 and flag` needs `flag` true.
    fn near_pairs(&mut self, start: &Given) -> Option<(String, String)> {
        let varied = self.varied(start);
        if varied.len() < 2 {
            return None;
        }
        for varied in varied {
            let values = nearby(&varied.tested, &self.literals, MAX_DEPTH);
            let holding = self.holding_core(&varied.tested).into_iter();
            let long = past_a_bound(&varied.tested, &self.literals);
            for value in holding.chain(long).chain(values).take(MAX_PAIRED) {
                let start = put(start, &varied, &value)?;
                let also = value.repr().filter(|text| text.len() <= SHOWN);
                let also = also.map(|value| format!("{} == {value}", varied.name));
                if let Some(shown) = self.near(&start, also.as_deref()) {
                    return Some(shown);
                }
                if self.spent() {
                    return None;
                }
            }
        }
        None
    }

    /// What stands beside a joined text for the function to find: `names` of
    /// `if host not in names`, once the marks around the host are gone.
    fn holding_core(&self, tested: &Value) -> Vec<Value> {
        let cores = self.joined.iter().map(|joined| joined.core.clone());
        match tested {
            Value::Str(_) => cores.collect(),
            Value::List(_) => cores.map(|core| Value::List(vec![core])).collect(),
            Value::Tuple(_) => cores.map(|core| Value::Tuple(vec![core])).collect(),
            _ => Vec::new(),
        }
    }

    fn spent(&self) -> bool {
        self.runs >= MAX_RUNS || self.unread > MAX_UNREAD
    }

    /// Runs both versions with `value` in the place of `varied`. `None` when
    /// the search has run enough.
    fn told(
        &mut self,
        start: &Given,
        varied: &Varied,
        value: &Value,
        also: Option<&str>,
    ) -> Option<Told> {
        if self.spent() {
            return None;
        }
        self.runs += 1;
        let given = put(start, varied, value)?;
        let (old, new) = self.versions;
        let (Some(before), Some(after)) = (self.answer(old, &given), self.answer(new, &given))
        else {
            self.unread += 1;
            return Some(Told::Unread);
        };
        if !apart(&before, &after) {
            // Values that cannot be compared tell nothing.
            let same = before.alike(&after, |left, right| left.equals(right) == Some(true));
            return Some(if same {
                Told::Same(before)
            } else {
                Told::Unread
            });
        }
        self.found = true;
        let verbs = (before.verb(), after.verb());
        let short = |value: &Value| value.repr().filter(|text| text.len() <= SHOWN);
        let call = given.text(self.owner).filter(|call| call.len() <= SHOWN);
        let (Some(value), Some(before), Some(after), Some(call)) =
            (short(value), before.shown(SHOWN), after.shown(SHOWN), call)
        else {
            return Some(Told::Apart(None));
        };
        let also = also.map(|also| format!("{also} and ")).unwrap_or_default();
        Some(Told::Apart(Some((
            format!("{also}{} == {value}", varied.name),
            if verbs.0 == verbs.1 {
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
        ))))
    }

    fn answer(&self, module: &Module<'_>, given: &Given) -> Option<Answer> {
        Some(module.answer(self.owner, given)?.0)
    }

    fn varied(&self, start: &Given) -> Vec<Varied> {
        let (_, module) = self.versions;
        let called = module.changed(self.owner).map(|function| function.args);
        let mut varied = arguments(called, start.object.is_some(), &start.call, false);
        if let Some(object) = &start.object {
            varied.extend(arguments(module.built_with(self.owner), true, object, true));
        }
        varied
    }
}

/// The arguments of a call and the parameters it leaves out, with their
/// defaults. `bound` skips `self`.
fn arguments(
    called: Option<&ast::Arguments>,
    bound: bool,
    (positional, keywords): &Arguments,
    of_object: bool,
) -> Vec<Varied> {
    let Some(called) = called else {
        return Vec::new();
    };
    let listed: Vec<_> = called
        .posonlyargs
        .iter()
        .chain(&called.args)
        .skip(usize::from(bound))
        .collect();
    let nothing = Module::read("", &[]);
    let by_position = positional.iter().zip(&listed).map(|(value, parameter)| {
        let name = parameter.def.arg.to_string();
        (name, value.clone())
    });
    let omitted = listed
        .iter()
        .skip(positional.len())
        .copied()
        .chain(&called.kwonlyargs)
        .filter_map(|parameter| {
            let name = parameter.def.arg.as_str();
            let default = parameter.default.as_deref()?;
            let given = keywords.iter().any(|(keyword, _)| keyword == name);
            let value = Run::new(&nothing).value(default, &Names::new());
            Some((name.to_string(), value.filter(|_| !given)?))
        });
    let known = positional.len() + keywords.len();
    by_position
        .chain(keywords.iter().cloned())
        .enumerate()
        .chain(omitted.map(|omitted| (known, omitted)))
        .map(|(at, (name, tested))| Varied {
            of_object,
            at,
            name,
            tested,
        })
        .collect()
}

/// `start` with `value` in the place of one argument.
fn put(start: &Given, varied: &Varied, value: &Value) -> Option<Given> {
    let mut given = start.clone();
    let (positional, keywords) = if varied.of_object {
        given.object.as_mut()?
    } else {
        &mut given.call
    };
    match varied.at.checked_sub(positional.len()) {
        None => *positional.get_mut(varied.at)? = value.clone(),
        Some(at) => match keywords.get_mut(at) {
            Some(keyword) => keyword.1 = value.clone(),
            None => keywords.push((varied.name.clone(), value.clone())),
        },
    }
    Some(given)
}

/// Whether the two ends surely differ.
fn apart(before: &Answer, after: &Answer) -> bool {
    !before.alike(after, |left, right| left.equals(right) != Some(false))
}

/// The other integers the call or its object is given: `x - y > 100` has the
/// bound of `x` stand `y` away from the literal.
fn others(start: &Given, varied: &Varied) -> Vec<i128> {
    let of = |of_object: bool, (positional, keywords): &Arguments| {
        positional
            .iter()
            .chain(keywords.iter().map(|(_, value)| value))
            .enumerate()
            .filter(|(at, _)| of_object != varied.of_object || *at != varied.at)
            .filter_map(|(_, value)| match value {
                Value::Int(value) => Some(*value),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let mut found = of(false, &start.call);
    if let Some(object) = &start.object {
        found.extend(of(true, object));
    }
    found
}

/// Integers that stand another argument away from a literal.
fn beside(tested: i128, literals: &[Value], others: Vec<i128>) -> Vec<Value> {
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
        .flat_map(|line| {
            // A line can be a part of a longer statement. A closing bracket alone
            // is skipped. Inside an open one the tokenizer returns the same error
            // for ever at the end, so stop there (#22134).
            lex(line, Mode::Module).take_while(
                |token| !matches!(token, Err(error) if matches!(error.error, LexicalErrorType::Eof)),
            )
        })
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

/// Texts that hold the marks of the changed line and those the function and its
/// helpers look for: `host.strip("[]x")` counts only for a host that also
/// passes `host.count(":") > 1` further on.
fn joined(owner: &PythonOwner, module: &Module<'_>, literals: &[Value]) -> Vec<Joined> {
    let mut edges = String::new();
    let mut texts: Vec<&str> = literals
        .iter()
        .filter_map(|literal| match literal {
            Value::Str(text) if is_mark(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    // `"[]x"` holds `"[]"`.
    texts.sort_by_key(|text| std::cmp::Reverse(text.len()));
    for text in texts {
        if !edges.contains(text) {
            edges.push_str(text);
        }
    }
    let Some(changed) = module.changed(owner) else {
        return Vec::new();
    };
    let mut inner = String::new();
    let mut called = Vec::new();
    let mut read = |body: &[ast::Stmt], called: &mut Vec<String>| {
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Constant(constant) => {
                if let ast::Constant::Str(text) = &constant.value
                    && is_mark(text)
                    && inner.len() < MAX_MARKS
                    && !edges.contains(text.as_str())
                    && !inner.contains(text.as_str())
                {
                    inner.push_str(text);
                }
            }
            Expr::Name(name) => called.push(name.id.to_string()),
            _ => {}
        });
    };
    read(changed.body, &mut called);
    for name in std::mem::take(&mut called) {
        if let Some(helper) = module.functions.get(name.as_str()) {
            read(helper.body, &mut called);
        }
    }
    if edges.is_empty() || inner.is_empty() {
        return Vec::new();
    }
    [1, 2, 4]
        .into_iter()
        .map(|times: usize| {
            let (before, after) = (times.div_ceil(2), times / 2);
            let core = format!("{}B{}", inner.repeat(before), inner.repeat(after));
            Joined {
                whole: [
                    format!("{edges}{core}{edges}"),
                    format!("{core}{edges}B"),
                    format!("B{edges}{core}"),
                ]
                .map(Value::Str),
                core: Value::Str(core),
            }
        })
        .collect()
}

/// A short text such as `"://"`, and no sentence.
fn is_mark(text: &str) -> bool {
    text.is_ascii() && (1..=MAX_MARKS).contains(&text.len())
}

/// Values to try in place of `tested`, the plainest first.
fn nearby(tested: &Value, literals: &[Value], depth: usize) -> Vec<Value> {
    let Some(inside) = depth.checked_sub(1) else {
        return Vec::new();
    };
    let mut values = match tested {
        // Of the kinds the code may take, all but the right one are not read.
        Value::None => unseen(literals),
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
        Value::Dict(entries) => dicts(entries, literals, inside)
            .into_iter()
            .map(Value::Dict)
            .collect(),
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
    let lengths = lengths(literals).into_iter();
    texts.extend(lengths.filter_map(|length| LETTERS.get(..length).map(str::to_string)));
    texts
}

const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz";

fn lists(items: &[Value], literals: &[Value], depth: usize) -> Vec<Vec<Value>> {
    let mut lists = vec![Vec::new()];
    let others = match items.first() {
        Some(first) => nearby(first, literals, depth),
        None => unseen(literals),
    };
    for (at, item) in items.iter().enumerate().take(MAX_ITEMS) {
        let (before, after) = (items.get(..at), items.get(at + 1..));
        let around = before.zip(after);
        lists.extend(around.iter().flat_map(|(before, after)| {
            nearby(item, literals, depth)
                .into_iter()
                .take(MAX_VALUES)
                .map(|other| [before, std::slice::from_ref(&other), after].concat())
        }));
    }
    lists.extend(others.iter().map(|other| vec![other.clone()]));
    for other in items.first().into_iter().chain(&others) {
        lists.push([items, std::slice::from_ref(other)].concat());
        lists.push([std::slice::from_ref(other), items].concat());
    }
    lists.push(items.iter().rev().cloned().collect());
    // Limits on the length.
    let repeated = if items.is_empty() { &others } else { items };
    let of_length = |length| repeated.iter().cycle().take(length).cloned().collect();
    lists.extend(lengths(literals).into_iter().map(of_length));
    lists
}

fn dicts(entries: &[(Value, Value)], literals: &[Value], depth: usize) -> Vec<Vec<(Value, Value)>> {
    let mut dicts = vec![Vec::new()];
    for (at, (key, value)) in entries.iter().enumerate().take(MAX_ITEMS) {
        let mut without = entries.to_vec();
        without.remove(at);
        dicts.push(without);
        for other in nearby(value, literals, depth).into_iter().take(MAX_VALUES) {
            let mut changed = entries.to_vec();
            if let Some(entry) = changed.get_mut(at) {
                *entry = (key.clone(), other);
            }
            dicts.push(changed);
        }
    }
    // A key the changed line names.
    for key in literals {
        if matches!(key, Value::Str(_))
            && entries
                .iter()
                .all(|(known, _)| known.equals(key) != Some(true))
        {
            for value in unseen(&[]) {
                dicts.push([entries, &[(key.clone(), value)]].concat());
            }
        }
    }
    dicts
}

/// `zip(a, b[:2])` drops an item only where both lists are longer than two.
fn past_a_bound(tested: &Value, literals: &[Value]) -> Option<Value> {
    let longest = literals.iter().filter_map(|literal| match literal {
        Value::Int(length @ 0..=40) => usize::try_from(*length).ok(),
        _ => None,
    });
    let length = longest.max()?.checked_add(1)?;
    let grown =
        |items: &[Value]| -> Vec<Value> { items.iter().cycle().take(length).cloned().collect() };
    match tested {
        Value::List(items) if (1..length).contains(&items.len()) => Some(Value::List(grown(items))),
        Value::Tuple(items) if (1..length).contains(&items.len()) => {
            Some(Value::Tuple(grown(items)))
        }
        _ => None,
    }
}

/// Values for a place that shows none.
fn unseen(literals: &[Value]) -> Vec<Value> {
    let plain = [
        Value::Int(1),
        Value::Int(2),
        Value::Str("a".to_string()),
        Value::Bool(true),
    ];
    plain.into_iter().chain(literals.iter().cloned()).collect()
}

/// The lengths near a limit the changed line names, then the short ones.
fn lengths(literals: &[Value]) -> Vec<usize> {
    let mut lengths: Vec<usize> = literals
        .iter()
        .filter_map(|literal| match literal {
            Value::Int(length @ 0..=40) => usize::try_from(*length).ok(),
            _ => None,
        })
        .flat_map(|length| [length, length + 1, length.saturating_sub(1)])
        .collect();
    lengths.extend(1..=12);
    lengths
}

#[cfg(test)]
mod tests;
