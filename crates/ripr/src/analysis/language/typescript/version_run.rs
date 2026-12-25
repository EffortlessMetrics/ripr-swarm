//! Runs the old and the new version of a changed owner on the inputs its
//! tests write (#18936, #20427, #20428, #20429).
//!
//! `expect(f("abc")).toBe(false)` for `["a", "b"].includes(s)` gaining
//! `"c"`, `expect(pick(5, false)).toBe(false)` for `x > 5 && enabled`
//! becoming `x >= 5 && enabled`: the input reaches the changed text and the
//! owner still returns the same value on both versions, so the assertion
//! passes on both. Rule 18 (`literal_eval`) decides this for a changed
//! `return <expression>;` alone. This reader takes a whole small function:
//! defaults, destructuring, `const` locals, branches, loops, callbacks and
//! the functions and constants of the same file.
//!
//! It only shows that no assertion can tell the two versions apart. Every
//! assertion handed in must read, agree on both versions, and one of
//! them must call the owner. The two versions must also differ on some input
//! near a tested one, so a rewrite that changes nothing is not called unseen.
//! Anything the reader does not model ends the reading with no result:
//! an import, `this`, `new`, `throw`, module state, a clock, a name the test
//! rebinds. It never grants credit.

use super::*;
use interpreter::{Binding, Run, declared_names, unwrapped};
use oxc_ast::ast::*;
use oxc_span::GetSpan;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use values::{Value, text};

mod builtins;
mod facts;
mod interpreter;
mod pattern;
mod test_scope;
#[cfg(test)]
mod tests;
mod values;

/// The owner before and after the change of one line.
pub(super) struct OwnerVersions {
    pub(super) file: PathBuf,
    pub(super) name: String,
    pub(super) old_source: String,
    pub(super) new_source: String,
    /// The byte range of the changed line in each source.
    pub(super) old_line: Range<u32>,
    pub(super) new_line: Range<u32>,
}

/// One assertion: what it observes, where, and whether its matcher
/// compares arrays and objects by content.
pub(super) struct Observed {
    pub(super) text: String,
    pub(super) sees: Sees,
    /// `None` for a table row: the text then holds the row's values and
    /// stands nowhere in the file.
    pub(super) start: Option<u32>,
    pub(super) by_content: bool,
}

/// How much of the observed value the matcher reads. Two values that agree
/// on that give the assertion one outcome (#20695, #20696).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Sees {
    Value,
    /// `toBeTruthy()`: whether the value is truthy.
    Truthiness,
    /// `toBeDefined()`, `toBeNull()`: whether it is `undefined` or `null`.
    Presence,
    /// `expect(() => f(0)).not.toThrow()`: whether the call finishes.
    Completion,
}

impl Sees {
    /// Whether an assertion that reads this much has one outcome for both
    /// values.
    fn same<'a>(self, before: &Value<'a>, after: &Value<'a>, by_content: bool) -> bool {
        match self {
            Self::Value if by_content => before.same_content(after),
            Self::Value => before.same(after) && !before.has_identity(),
            Self::Truthiness => before.truthy() == after.truthy(),
            Self::Presence => {
                let absent = |value: &Value<'a>| {
                    (
                        matches!(value, Value::Undefined),
                        matches!(value, Value::Null),
                    )
                };
                absent(before) == absent(after)
            }
            // `TestFile::value` ran the callback to its end on both.
            Self::Completion => true,
        }
    }
}

/// The assertions of one test file.
pub(super) struct ObservingFile {
    pub(super) path: PathBuf,
    pub(super) source: String,
    /// Names the owner's module is imported under as a whole.
    pub(super) receivers: Vec<String>,
    pub(super) observed: Vec<Observed>,
}

/// Every assertion passes or fails alike on both versions.
pub(super) struct Unseen {
    /// A call on which the versions differ, with both results.
    pub(super) example: Option<Example>,
    /// Built-in globals the reading used; the caller checks that no test
    /// file replaces one.
    pub(super) globals: BTreeSet<&'static str>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Example {
    pub(super) call: String,
    pub(super) before: String,
    pub(super) after: String,
}

const MAX_SOURCE: usize = 200_000;
const MAX_ASSERTIONS: usize = 200;

/// `Some` when every observed expression has the same value on both versions
/// and a nearby input separates them.
pub(super) fn change_is_unseen(owner: OwnerVersions, files: Vec<ObservingFile>) -> Option<Unseen> {
    let observed: usize = files.iter().map(|file| file.observed.len()).sum();
    if !(1..=MAX_ASSERTIONS).contains(&observed)
        || owner.new_source.len() > MAX_SOURCE
        || files.iter().any(|file| file.source.len() > MAX_SOURCE)
    {
        return None;
    }
    let path = owner.file.clone();
    let source = owner.new_source.clone();
    parse_on_worker(&path, &source, move |path, _, allocator| {
        let old = Version::read(
            path,
            &owner.old_source,
            &owner.name,
            &owner.old_line,
            allocator,
        )?;
        let new = Version::read(
            path,
            &owner.new_source,
            &owner.name,
            &owner.new_line,
            allocator,
        )?;
        let (mut old, mut new) = (old, new);
        for file in &files {
            let test = test_scope::TestFile::read(file, &owner.name, allocator)?;
            for observed in &file.observed {
                let before = test.value(observed, &mut old, allocator)?;
                let after = test.value(observed, &mut new, allocator)?;
                if !observed.sees.same(&before, &after, observed.by_content) {
                    return None;
                }
            }
            test.leaves_alone(&new.run.shared)?;
        }
        if new.run.owner_calls.is_empty() || !new.keeps_shared() || !old.keeps_shared() {
            return None;
        }
        let example = separating_call(&mut old, &mut new)?;
        let globals = old.run.globals.union(&new.run.globals).copied().collect();
        Some(Unseen { example, globals })
    })
    .ok()
    .flatten()
}

/// One version of the owner's file, ready to run.
struct Version<'a> {
    run: Run<'a>,
    owner: Value<'a>,
    name: &'a str,
    facts: facts::FileFacts,
    /// Literals on the changed line, for the probe inputs.
    literals: facts::LineLiterals,
}

impl<'a> Version<'a> {
    fn read(
        path: &Path,
        source: &str,
        name: &str,
        line: &Range<u32>,
        allocator: &'a Allocator,
    ) -> Option<Self> {
        let program = parsed(path, source, allocator)?;
        let name: &'a str = allocator.alloc_str(name);
        let facts = facts::FileFacts::read(program, &[]);
        let names = steady_names(&program.body, &facts);
        let declared = names.iter().filter(|(known, _)| *known == name).count();
        let (_, binding) = names.iter().find(|(known, _)| *known == name)?;
        // The changed line must be the owner's own.
        let span = match binding {
            Binding::Function(function) => function.span,
            Binding::Pending(initializer) => unwrapped(initializer).span(),
            _ => return None,
        };
        // A one-line owner starts in the middle of its changed line.
        if declared != 1 || span.start > line.end || span.end < line.start {
            return None;
        }
        let mut run = Run::new();
        let module = run.frame(None, true, names);
        let owner = run.follow_owner(name, module)?;
        Some(Self {
            run,
            owner,
            name,
            literals: facts::LineLiterals::read(program, line, span),
            facts,
        })
    }

    /// Whether every array or object constant the run read is private to the
    /// file and only read there.
    fn keeps_shared(&self) -> bool {
        self.run
            .shared
            .iter()
            .all(|name| self.facts.only_reads(name) && !self.facts.exported.contains(*name))
            && self
                .run
                .globals
                .iter()
                .all(|name| !self.facts.written.contains(*name))
    }
}

fn parsed<'a>(path: &Path, source: &str, allocator: &'a Allocator) -> Option<&'a Program<'a>> {
    let source: &'a str = allocator.alloc_str(source);
    let parsed = Parser::new(allocator, source, source_type_for(path)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    Some(allocator.alloc(parsed.program))
}

/// The names `statements` declare; one the file writes, or declares with
/// `var` anywhere, is not followed.
fn steady_names<'a>(
    statements: &'a [Statement<'a>],
    facts: &facts::FileFacts,
) -> Vec<(&'a str, Binding<'a>)> {
    let mut names = declared_names(statements);
    for (name, binding) in &mut names {
        if facts.written.contains(*name) || facts.hoisted.contains(*name) {
            *binding = Binding::Unread;
        }
    }
    names
}

/// A call near a tested one on which the two versions return different
/// values. The outer `None` means that no such call was found; the example is
/// absent when it cannot be written down briefly.
fn separating_call<'a>(old: &mut Version<'a>, new: &mut Version<'a>) -> Option<Option<Example>> {
    const TESTED_CALLS: usize = 6;
    const PROBES: usize = 600;
    let mut tested: Vec<Vec<Value<'a>>> = Vec::new();
    for call in &new.run.owner_calls {
        let known = tested.iter().any(|known| {
            known.len() == call.len() && known.iter().zip(call).all(|(a, b)| a.same(b))
        });
        if !known && tested.len() < TESTED_CALLS {
            tested.push(call.clone());
        }
    }
    let hints = old.literals.joined(&new.literals);
    let mut probes = 0;
    let mut unwritten = false;
    for call in tested {
        let call = with_omitted(call, &new.owner);
        let axes: Vec<Vec<Value<'a>>> = call
            .iter()
            .enumerate()
            .map(|(at, value)| {
                if matches!(value, Value::Undefined) {
                    return written_type_values(&new.owner, at, &hints);
                }
                let mut axis = near(value, &hints);
                axis.extend(sharing_a_name(value, &call, at));
                axis
            })
            .collect();
        // One argument moved at a time, then two.
        let mut inputs: Vec<Vec<Value<'a>>> = Vec::new();
        for (at, axis) in axes.iter().enumerate() {
            for value in axis {
                let mut input = call.clone();
                *input.get_mut(at)? = value.clone();
                inputs.push(input);
            }
        }
        for (at, axis) in axes.iter().enumerate() {
            for (other, second) in axes.iter().enumerate().skip(at + 1) {
                for value in axis {
                    for with in second {
                        if inputs.len() < PROBES {
                            let mut input = call.clone();
                            *input.get_mut(at)? = value.clone();
                            *input.get_mut(other)? = with.clone();
                            inputs.push(input);
                        }
                    }
                }
            }
        }
        for input in inputs {
            probes += 1;
            if probes > PROBES {
                return unwritten.then_some(None);
            }
            let (before, after) = (old.owner.clone(), new.owner.clone());
            let (Some(before), Some(after)) = (
                old.run.call(&before, input.clone()),
                new.run.call(&after, input.clone()),
            ) else {
                continue;
            };
            if before.same_content(&after) {
                continue;
            }
            // `f("a")`, not `f("a", undefined)`.
            let given = input
                .iter()
                .rposition(|value| !matches!(value, Value::Undefined))
                .map_or(0, |last| last + 1);
            let written: Option<Vec<String>> =
                input.iter().take(given).map(Value::written).collect();
            if let (Some(written), Some(before), Some(after)) =
                (written, before.written(), after.written())
            {
                return Some(Some(Example {
                    call: format!("{}({})", new.name, written.join(", ")),
                    before,
                    after,
                }));
            }
            unwritten = true;
        }
    }
    unwritten.then_some(None)
}

/// The object `value` with a member that another object argument also has,
/// so that the order in which the two are merged shows.
fn sharing_a_name<'a>(value: &Value<'a>, call: &[Value<'a>], at: usize) -> Option<Value<'a>> {
    let Value::Obj(members) = value else {
        return None;
    };
    let (name, held) = call
        .iter()
        .enumerate()
        .filter(|(other, _)| *other != at)
        .find_map(|(_, other)| match other {
            Value::Obj(others) => others
                .iter()
                .find(|(name, _)| !members.iter().any(|(known, _)| known == name)),
            _ => None,
        })?;
    let moved = near(held, &facts::LineLiterals::default())
        .into_iter()
        .find(|moved| !moved.same(held))?;
    let mut members = members.to_vec();
    members.push((name.clone(), moved));
    Some(Value::Obj(std::rc::Rc::new(members)))
}

/// `call` with an `undefined` for each optional parameter it leaves out.
fn with_omitted<'a>(mut call: Vec<Value<'a>>, owner: &Value<'a>) -> Vec<Value<'a>> {
    if let Value::Func(function) = owner {
        while call.len() < function.params.items.len() {
            call.push(Value::Undefined);
        }
    }
    call
}

/// Values for an argument no tested call gives (`banner(name, version?)`),
/// of the primitive type the parameter is written with. A parameter with no
/// such type gives none: a value it can never hold separates nothing.
fn written_type_values<'a>(
    owner: &Value<'a>,
    at: usize,
    hints: &facts::LineLiterals,
) -> Vec<Value<'a>> {
    let Value::Func(function) = owner else {
        return Vec::new();
    };
    let Some(annotation) = function
        .params
        .items
        .get(at)
        .and_then(|parameter| parameter.type_annotation.as_ref())
    else {
        return Vec::new();
    };
    let of_type = |written: &TSType<'a>| match written {
        TSType::TSStringKeyword(_) => near(&Value::Str("a".into()), hints),
        TSType::TSNumberKeyword(_) => near(&Value::Num(1.0), hints),
        TSType::TSBooleanKeyword(_) => vec![Value::Bool(true), Value::Bool(false)],
        _ => Vec::new(),
    };
    match &annotation.type_annotation {
        TSType::TSUnionType(union) => union.types.iter().flat_map(of_type).collect(),
        written => of_type(written),
    }
}

/// Values of the same kind near `value`, drawing on the literals the
/// file writes, those of the changed line first.
fn near<'a>(value: &Value<'a>, hints: &facts::LineLiterals) -> Vec<Value<'a>> {
    let (words, numbers) = (&hints.words, &hints.numbers);
    match value {
        Value::Bool(flag) => vec![Value::Bool(!flag)],
        Value::Num(number) => {
            let mut axis = Vec::new();
            for near in numbers.iter().chain([number]) {
                axis.extend([*near, near + 1.0, near - 1.0].map(Value::Num));
            }
            axis.extend([0.0, 1.0, -1.0].map(Value::Num));
            axis
        }
        Value::Str(string) => {
            let mut axis = Vec::new();
            for word in words {
                axis.extend(
                    [
                        word.clone(),
                        format!("{string}{word}"),
                        format!("{word}{string}"),
                        format!("{string}{word}{string}{word}{string}"),
                    ]
                    .map(text),
                );
            }
            // A text just past each written length.
            let filler = if string.is_empty() { "a" } else { string };
            for length in numbers
                .iter()
                .filter(|length| (1.0..=200.0).contains(*length))
            {
                axis.push(text(
                    filler
                        .chars()
                        .cycle()
                        .take(*length as usize + 1)
                        .collect::<String>(),
                ));
            }
            axis.extend(
                [
                    string.to_ascii_uppercase(),
                    string.to_ascii_lowercase(),
                    format!(" {string} "),
                    format!("{string}{string}"),
                    String::new(),
                    "a".to_string(),
                    "A b".to_string(),
                    "a/b?c=d".to_string(),
                ]
                .map(text),
            );
            axis.into_iter().flatten().collect()
        }
        Value::Arr(items) => {
            let mut axis = vec![
                Value::array(items.iter().rev().cloned().collect()),
                Value::array(Vec::new()),
            ];
            for (at, item) in items.iter().enumerate().take(3) {
                for moved in near(item, hints) {
                    let mut items = items.to_vec();
                    if let Some(slot) = items.get_mut(at) {
                        *slot = moved.clone();
                    }
                    axis.push(Value::array(items));
                }
            }
            // One and two more items, the last one moved.
            let more = match items.last() {
                Some(last) => near(last, hints),
                None => words.iter().filter_map(text).collect(),
            };
            for moved in more.into_iter().take(12) {
                let mut longer = items.to_vec();
                longer.push(moved);
                axis.push(Value::array(longer.clone()));
                longer.extend(items.iter().cloned());
                axis.push(Value::array(longer));
            }
            // One item three lists deep.
            if items.iter().any(|item| matches!(item, Value::Arr(_))) {
                let nested =
                    Value::array(vec![Value::array(vec![Value::array(vec![Value::Num(
                        1.0,
                    )])])]);
                axis.push(nested);
            }
            // A list just past each written length.
            for length in numbers
                .iter()
                .filter(|length| (1.0..=64.0).contains(*length))
            {
                axis.push(Value::array(
                    items
                        .iter()
                        .cycle()
                        .take(*length as usize + 1)
                        .cloned()
                        .collect(),
                ));
            }
            axis
        }
        Value::Obj(members) => {
            let mut axis = vec![Value::Obj(std::rc::Rc::new(
                members.iter().rev().cloned().collect(),
            ))];
            // A member the code names and the tested object lacks.
            for name in &hints.names {
                if !members.iter().any(|(known, _)| known == name) {
                    let mut members = members.to_vec();
                    members.push((name.clone(), Value::Num(2.0)));
                    axis.push(Value::Obj(std::rc::Rc::new(members)));
                }
            }
            for (at, (_, member)) in members.iter().enumerate().take(6) {
                for moved in near(member, hints) {
                    let mut members = members.to_vec();
                    if let Some(slot) = members.get_mut(at) {
                        slot.1 = moved;
                    }
                    axis.push(Value::Obj(std::rc::Rc::new(members)));
                }
            }
            axis
        }
        _ => Vec::new(),
    }
}
