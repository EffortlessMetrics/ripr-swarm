//! Runs the old and the new version of a changed owner on the inputs its
//! tests write (#18936, #20427, #20428, #20429).
//!
//! `expect(f("abc")).toBe(false)` for `["a", "b"].includes(s)` gaining
//! `"c"`, `expect(pick(5, false)).toBe(false)` for `x > 5 && enabled`
//! becoming `x >= 5 && enabled`: the input reaches the changed text and the
//! owner still returns the same value on both versions, so the assertion
//! passes on both. Rule 18 (`literal_eval`) decides this for a changed
//! `return <expression>;` alone. This reader takes a whole small function:
//! defaults, locals, branches, and the functions and constants of the same
//! file.
//!
//! It only shows that no assertion can tell the two versions apart. Every
//! assertion handed in must read, agree on both versions, and one of
//! them must call the owner. The two versions must also differ on some input
//! near a tested one, so a rewrite that changes nothing is not called unseen.
//! Anything the reader does not model ends the reading with no result:
//! an import, a built-in function, a loop, `this`, `new`, `throw`, module
//! state, a name the test rebinds.
//!
//! [`results_differ`] is the other answer for one written call: both versions
//! read, and they return different values (#22276).

use super::*;
use interpreter::{Binding, Run, declared_names, unwrapped};
use oxc_ast::ast::*;
use oxc_span::GetSpan;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use values::{Value, text};

mod assigned;
mod budget;
mod facts;
mod interpreter;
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
    /// `None` for a table row: the text then holds the row's values and
    /// stands nowhere in the file.
    pub(super) start: Option<u32>,
    pub(super) by_content: bool,
}

/// The assertions of one test file.
pub(super) struct ObservingFile {
    pub(super) path: PathBuf,
    pub(super) source: String,
    /// Names the owner's module is imported under as a whole.
    pub(super) receivers: Vec<String>,
    /// Names the owner is imported under as the whole of its module.
    pub(super) defaults: Vec<String>,
    pub(super) observed: Vec<Observed>,
}

/// Every assertion passes or fails alike on both versions.
pub(super) struct Unseen {
    /// A call on which the versions differ, with both results.
    pub(super) example: Option<Example>,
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
        budget::start();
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
                if !before.same(&after) || (before.has_identity() && !observed.by_content) {
                    return None;
                }
            }
            test.leaves_alone(&new.run.shared)?;
        }
        if new.run.owner_calls.is_empty() || !new.keeps_shared() || !old.keeps_shared() {
            return None;
        }
        let example = separating_call(&mut old, &mut new)?;
        if !budget::is_left() {
            return None;
        }
        Some(Unseen { example })
    })
    .ok()
    .flatten()
}

/// Whether the owner returns different values on the two versions when it is
/// called with `arguments`, each written without a name (`11`, `{ n: 11 }`).
/// `None` when either version, or an argument, is not read to the end.
pub(super) fn results_differ(owner: OwnerVersions, arguments: &[String]) -> Option<bool> {
    judged_results(owner, arguments, None, |before, after, _| {
        (!before.holds_function() && !after.holds_function()).then(|| before.always_differs(after))
    })
}

/// #22431: a test may compare the same call directly, after `await`, or
/// through `.resolves`. Only the last requires the call to return a promise
/// or thenable. Keep all three readings in the one bounded call cache.
#[derive(Clone, Copy)]
pub(crate) struct ReturnsExpected {
    pub(super) raw: PrimitiveMatch,
    pub(super) awaited: PrimitiveMatch,
    /// Absent when both results are plain.
    pub(super) resolved: Option<PrimitiveMatch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PrimitiveMatch {
    OnlyNew,
    Neither,
    Both,
    /// The old version alone matches, or the reader cannot decide.
    Other,
}

impl PrimitiveMatch {
    fn between(before: Option<bool>, after: Option<bool>) -> Self {
        match (before, after) {
            (Some(false), Some(true)) => Self::OnlyNew,
            (Some(false), Some(false)) => Self::Neither,
            (Some(true), Some(true)) => Self::Both,
            _ => Self::Other,
        }
    }
}

/// The one thenable the reader can settle: `then: done => done("text")`.
/// No block, second parameter, computed argument or other call is read.
fn supplies_expected(function: &values::Func<'_>, expected: &Value<'_>) -> Option<bool> {
    let [parameter] = function.params.items.as_slice() else {
        return None;
    };
    if !function.expression || function.params.rest.is_some() || parameter.initializer.is_some() {
        return None;
    }
    let name = parameter.pattern.get_identifier_name()?;
    let [Statement::ExpressionStatement(body)] = function.body.statements.as_slice() else {
        return None;
    };
    let Expression::CallExpression(call) = body.expression.get_inner_expression() else {
        return None;
    };
    let [Argument::StringLiteral(literal)] = call.arguments.as_slice() else {
        return None;
    };
    if call.optional || !call.callee.is_specific_id(name.as_str()) {
        return None;
    }
    Some(text(literal.value.as_str())?.same(expected))
}

/// The answer on one version. A plain value can satisfy `await`, but fails
/// a promise matcher. A thenable is itself different from every primitive.
#[derive(Clone, Copy)]
struct VersionMatch {
    raw: Option<bool>,
    awaited: Option<bool>,
    thenable: bool,
}

impl VersionMatch {
    fn read(value: &Value<'_>, expected: &Value<'_>) -> Option<Self> {
        if let Value::Obj(members) = value {
            budget::spend_names(members.len())?;
            if let Some((_, Value::Func(function))) = members.iter().find(|(key, _)| key == "then")
            {
                return Some(Self {
                    raw: Some(false),
                    awaited: supplies_expected(function, expected),
                    thenable: true,
                });
            }
        }
        let raw = if value.same(expected) {
            Some(true)
        } else {
            value.always_differs(expected).then_some(false)
        };
        Some(Self {
            raw,
            awaited: raw,
            thenable: false,
        })
    }

    fn resolved(self) -> Option<bool> {
        if self.thenable {
            self.awaited
        } else {
            Some(false)
        }
    }
}

/// Which version of the owner returns the value `expected` writes (#22299).
/// `None` when a result or `expected` is not read, or for an expected array
/// or object.
pub(super) fn versions_that_return(
    owner: OwnerVersions,
    arguments: &[String],
    expected: &str,
) -> Option<ReturnsExpected> {
    judged_results(
        owner,
        arguments,
        Some(expected),
        |before, after, expected| {
            let expected = expected?;
            if expected.has_identity() {
                return None;
            }
            let old = VersionMatch::read(before, expected)?;
            let new = VersionMatch::read(after, expected)?;
            Some(ReturnsExpected {
                raw: PrimitiveMatch::between(old.raw, new.raw),
                awaited: PrimitiveMatch::between(old.awaited, new.awaited),
                resolved: (old.thenable || new.thenable)
                    .then(|| PrimitiveMatch::between(old.resolved(), new.resolved())),
            })
        },
    )
}

/// Calls both versions with `arguments` and hands the two results, the old one
/// first, and the value `expected` writes to `judge`.
fn judged_results<T: Send + 'static>(
    owner: OwnerVersions,
    arguments: &[String],
    expected: Option<&str>,
    judge: fn(&Value<'_>, &Value<'_>, Option<&Value<'_>>) -> Option<T>,
) -> Option<T> {
    if owner.new_source.len() > MAX_SOURCE {
        return None;
    }
    let path = owner.file.clone();
    // A comment or a comma cannot join two arguments: each must parse alone.
    let written: Vec<String> = arguments
        .iter()
        .map(String::as_str)
        .chain(expected)
        .map(|text| format!("({text}\n);"))
        .collect();
    let has_expected = expected.is_some();
    let source = owner.new_source.clone();
    parse_on_worker(&path, &source, move |path, _, allocator| {
        budget::start();
        let mut results = Vec::new();
        let mut wanted = None;
        for (source, line) in [
            (&owner.old_source, &owner.old_line),
            (&owner.new_source, &owner.new_line),
        ] {
            let mut version = Version::read(path, source, &owner.name, line, allocator)?;
            let nameless = version.run.frame(None, true, Vec::new());
            let mut input = Vec::new();
            for text in &written {
                let [Statement::ExpressionStatement(only)] =
                    parsed(path, text, allocator)?.body.as_slice()
                else {
                    return None;
                };
                input.push(version.run.value(&only.expression, nameless)?);
            }
            if has_expected {
                wanted = Some(input.pop()?);
            }
            let function = version.owner.clone();
            results.push(version.run.call(&function, input)?);
            if !version.keeps_shared() || version.run.shared_holds_more {
                return None;
            }
        }
        let [before, after] = results.as_slice() else {
            return None;
        };
        let answer = judge(before, after, wanted.as_ref());
        budget::is_left().then_some(answer).flatten()
    })
    .ok()
    .flatten()
}

/// Whether nothing in `source` gives the name `Boolean` another meaning.
pub(super) fn keeps_builtin_boolean(path: &Path, source: &str) -> bool {
    parse_on_worker(path, source, |path, source, allocator| {
        let program = parsed(path, source, allocator)?;
        Some(!facts::FileFacts::read(program, &[]).replaces_boolean())
    })
    .ok()
    .flatten()
    .unwrap_or(false)
}

/// One version of the owner's file, ready to run.
struct Version<'a> {
    run: Run<'a>,
    owner: Value<'a>,
    name: &'a str,
    facts: facts::FileFacts,
    /// Literals on the changed line, for the probe inputs.
    literals: facts::LineLiterals,
    /// Literals of the whole owner, for a line that only runs past a
    /// condition written elsewhere in it (#22779).
    owner_literals: facts::LineLiterals,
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
        let mut names = steady_names(&program.body, &facts);
        facts.hide_replaced_boolean(&mut names);
        names.extend(attached_function(&program.body, name));
        let mut known_as = name;
        if !names.iter().any(|(known, _)| *known == name) {
            known_as = assigned::ASSIGNED;
            names.push((known_as, assigned::assigned_function(program, name)?));
        }
        let declared = names.iter().filter(|(known, _)| *known == known_as).count();
        let (_, binding) = names.iter().find(|(known, _)| *known == known_as)?;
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
        let owner = run.follow_owner(known_as, module)?;
        Some(Self {
            run,
            owner,
            name,
            literals: facts::LineLiterals::read(program, line),
            owner_literals: facts::LineLiterals::read(program, &(span.start..span.end)),
            facts,
        })
    }

    /// Whether every array or object constant the run read is private to the
    /// file and only read there.
    fn keeps_shared(&self) -> bool {
        // In the owner's file, `fn` of `fn.member` is a function. An object
        // of that name is what a test imported, and the test file is checked
        // on its own.
        let function = self.name.split_once('.').map(|(function, _)| function);
        self.run
            .shared
            .iter()
            .filter(|name| Some(**name) != function)
            .all(|name| self.facts.only_reads(name) && !self.facts.exported.contains(*name))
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

/// The value of a top-level `fn.member = <function>;` under the dotted name of
/// its owner (#20989), which no identifier can spell.
fn attached_function<'a>(
    statements: &'a [Statement<'a>],
    name: &'a str,
) -> impl Iterator<Item = (&'a str, Binding<'a>)> {
    let parts = name.split_once('.');
    statements.iter().filter_map(move |statement| {
        let Statement::ExpressionStatement(statement) = statement else {
            return None;
        };
        let Expression::AssignmentExpression(assign) = &statement.expression else {
            return None;
        };
        let AssignmentTarget::StaticMemberExpression(target) = &assign.left else {
            return None;
        };
        let (function, member) = parts?;
        (assign.operator == AssignmentOperator::Assign
            && target.property.name == member
            && target.object.is_specific_id(function))
        .then_some((name, Binding::Pending(&assign.right)))
    })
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
    let mut words = old.literals.words.clone();
    words.extend(new.literals.words.iter().cloned());
    let mut numbers = old.literals.numbers.clone();
    numbers.extend(&new.literals.numbers);
    if let Some(found) = separating_call_near(old, new, &words, &numbers) {
        return Some(found);
    }
    let line = (words.len(), numbers.len());
    for word in &new.owner_literals.words {
        if !words.contains(word) {
            words.push(word.clone());
        }
    }
    for number in &new.owner_literals.numbers {
        if !numbers.contains(number) {
            numbers.push(*number);
        }
    }
    if (words.len(), numbers.len()) == line {
        return None;
    }
    separating_call_near(old, new, &words, &numbers)
}

/// [`separating_call`] with these literals beside the tested arguments.
fn separating_call_near<'a>(
    old: &mut Version<'a>,
    new: &mut Version<'a>,
    words: &[String],
    numbers: &[f64],
) -> Option<Option<Example>> {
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
    let mut probes = 0;
    let mut unwritten = false;
    for call in tested {
        let axes: Vec<Vec<Value<'a>>> = call
            .iter()
            .map(|value| near(value, words, numbers))
            .collect();
        // One argument moved at a time, then two.
        let mut inputs: Vec<Vec<Value<'a>>> = Vec::new();
        if old.literals.fallback || new.literals.fallback {
            inputs.extend(without_a_value(&call));
        }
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
            if before.same(&after) {
                continue;
            }
            let written: Option<Vec<String>> = input.iter().map(Value::written).collect();
            if let (Some(written), Some(before), Some(after)) =
                (written, before.written(), after.written())
            {
                // `0` and `-0`: no example a reader could act on.
                if before == after {
                    continue;
                }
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

/// `call` with one value left out, for a changed line that reads a missing
/// one (`a ?? 7`): the last argument, another argument as `undefined`, a
/// member of an object.
fn without_a_value<'a>(call: &[Value<'a>]) -> Vec<Vec<Value<'a>>> {
    let mut inputs = Vec::new();
    for (at, value) in call.iter().enumerate() {
        if at + 1 == call.len() {
            inputs.push(call.iter().take(at).cloned().collect());
        }
        let mut replaced = vec![Value::Undefined, Value::Null];
        if let Value::Obj(members) = value {
            for left_out in 0..members.len().min(6) {
                let mut members = members.to_vec();
                members.remove(left_out);
                replaced.extend(Value::object(members));
            }
        }
        for value in replaced {
            let mut input = call.to_vec();
            if let Some(slot) = input.get_mut(at) {
                *slot = value;
            }
            inputs.push(input);
        }
    }
    inputs
}

/// Values of the same kind near `value`, drawing on the changed line's own
/// literals.
fn near<'a>(value: &Value<'a>, words: &[String], numbers: &[f64]) -> Vec<Value<'a>> {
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
            axis.extend(
                [
                    string.to_ascii_uppercase(),
                    string.to_ascii_lowercase(),
                    format!(" {string} "),
                    format!("{string}{string}"),
                    String::new(),
                    "a".to_string(),
                    "A b".to_string(),
                ]
                .map(text),
            );
            axis.into_iter().flatten().collect()
        }
        Value::Arr(items) => {
            let mut axis = Vec::new();
            axis.extend(Value::array(items.iter().rev().cloned().collect()));
            axis.extend(Value::array(Vec::new()));
            for (at, item) in items.iter().enumerate().take(3) {
                for moved in near(item, words, numbers) {
                    let mut items = items.to_vec();
                    if let Some(slot) = items.get_mut(at) {
                        *slot = moved.clone();
                    }
                    axis.extend(Value::array(items));
                }
            }
            axis
        }
        Value::Obj(members) => {
            let mut axis = Vec::new();
            for (at, (_, member)) in members.iter().enumerate().take(6) {
                for moved in near(member, words, numbers) {
                    let mut members = members.to_vec();
                    if let Some(slot) = members.get_mut(at) {
                        slot.1 = moved;
                    }
                    axis.extend(Value::object(members));
                }
            }
            axis
        }
        _ => Vec::new(),
    }
}
