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
//! an import, a caught error, module state, a clock, a name the test
//! rebinds. This part never grants credit; `witness` asks the converse
//! question and can.
//!
//! [`results_differ`] is the other answer for one written call: both versions
//! read, and they return different values (#22276).

use super::*;
use interpreter::{Binding, Call, Run, declared_names, unwrapped};
use oxc_ast::ast::*;
use oxc_span::GetSpan;
use replay::ReadThrough;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use values::{Value, text};

mod assigned;
mod budget;
mod builtins;
mod classes;
mod facts;
mod held;
mod interpreter;
mod pattern;
mod replay;
mod test_command;
mod test_scope;
#[cfg(test)]
mod tests;
mod values;
mod witness;

pub(super) use test_command::runs_as_read;
pub(super) use witness::{Pin, PinnedFile, Witness, change_is_witnessed};

/// The owner before and after the change of one line.
pub(super) struct OwnerVersions {
    pub(super) file: PathBuf,
    /// The function, or the class of a method.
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
    /// The function inside the owner that holds the changed text, as a caller
    /// reaches it, when only its own calls tell the versions apart (#22824).
    pub(super) called: Option<String>,
    /// A call on which the versions differ, with both results.
    pub(super) example: Option<Example>,
    /// Built-in globals the reading used; the caller checks that no test
    /// file replaces one.
    pub(super) globals: BTreeSet<&'static str>,
    /// For a class, what of each test file ran from start to end.
    pub(super) read: Vec<ReadThrough>,
    /// Where the class stands in the new source.
    pub(super) class: Range<usize>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Example {
    pub(super) call: String,
    pub(super) before: String,
    pub(super) after: String,
    /// The value the test has to write another way for it, and that way.
    pub(super) given: Option<(String, String)>,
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
        let (mut old, mut new) = both_versions(path, &owner, allocator)?;
        let class = match &new.owner {
            Value::Class(of) => replay::range(of.class.span),
            _ => 0..0,
        };
        let is_class = !class.is_empty();
        let mut on_an_object = None;
        let mut makes_an_object = false;
        let mut read = Vec::new();
        for file in &files {
            let test = test_scope::TestFile::read(file, &owner.name, allocator)?;
            let mut through = ReadThrough::default();
            for observed in &file.observed {
                let before = test.value(observed, &mut old, allocator)?;
                let after = test.value(observed, &mut new, allocator)?;
                if !before.same(&after) || (before.has_identity() && !observed.by_content) {
                    return None;
                }
                if is_class {
                    makes_an_object |= new.run.made > 0;
                    if let Some(at) = observed.start
                        && !through.covers(at)
                    {
                        through.add(
                            test.read_through(at, &mut old),
                            test.read_through(at, &mut new),
                        );
                    }
                    on_an_object = on_an_object.or_else(|| {
                        separating_input(observed, &test, &mut old, &mut new, allocator)
                    });
                }
            }
            test.leaves_alone(&new.run.shared_in_test)?;
            // `a` of a `beforeEach` in a test that calls another method of it.
            if is_class {
                let mut names = through.shared.clone();
                names.insert(owner.name.clone());
                for at in test.tests_naming(&names) {
                    if !through.covers(at) {
                        through.add(
                            test.read_through(at, &mut old),
                            test.read_through(at, &mut new),
                        );
                    }
                }
            }
            if is_class && on_an_object.is_none() {
                on_an_object = file.observed.iter().find_map(|observed| {
                    separating_setup(observed, &test, &through, &mut old, &mut new, allocator)
                });
            }
            read.push(through);
        }
        if !makes_an_object && new.run.owner_calls.is_empty() && new.run.held_calls.is_empty()
            || !new.keeps_shared()
            || !old.keeps_shared()
        {
            return None;
        }
        let calls = [
            old.run.owner_calls.clone(),
            new.run.owner_calls.clone(),
            old.run.held_calls.clone(),
            new.run.held_calls.clone(),
        ];
        let [old_owner, new_owner, old_held, new_held] = calls;
        let name = new.name;
        let own = if is_class {
            on_an_object.map(Some)
        } else {
            separating_call(&mut old, &mut new, name, (&old_owner, &new_owner))
        };
        let (called, example) = match own {
            Some(example) => (None, example),
            None => {
                let label = new.held_label.clone()?;
                let example = separating_call(&mut old, &mut new, &label, (&old_held, &new_held))
                    .or_else(|| {
                    separating_owner_input(&mut old, &mut new, &label, &new_owner, &new_held)
                        .map(Some)
                })?;
                (Some(label), example)
            }
        };
        if !budget::is_left() {
            return None;
        }
        let globals = old.run.globals.union(&new.run.globals).copied().collect();
        Some(Unseen {
            called,
            example,
            globals,
            read,
            class,
        })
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
fn supplies_expected<'a>(function: &values::Func<'a>, expected: &Value<'a>) -> Option<bool> {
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
    fn read<'a>(value: &Value<'a>, expected: &Value<'a>) -> Option<Self> {
        if matches!(value, Value::Instance(_)) {
            // Its class may have a `then`.
            return None;
        }
        if let Value::Promise(settled) = value {
            return Some(Self {
                raw: Some(false),
                awaited: Self::read(settled, expected)?.awaited,
                thenable: true,
            });
        }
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
    judge: for<'a> fn(&Value<'a>, &Value<'a>, Option<&Value<'a>>) -> Option<T>,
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
        let (old, new) = both_versions(path, &owner, allocator)?;
        for mut version in [old, new] {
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
            // This answer can grant credit, and no test file is at hand here
            // that shows whether a test replaces the built-in.
            let is_plain = version.run.globals.iter().all(|name| *name == "Boolean");
            let is_plain = is_plain && !version.run.looped;
            if !version.keeps_shared() || version.run.shared_holds_more || !is_plain {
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

/// The old and the new version of the owner's file.
fn both_versions<'a>(
    path: &Path,
    owner: &OwnerVersions,
    allocator: &'a Allocator,
) -> Option<(Version<'a>, Version<'a>)> {
    let line = |source: &'_ str, line: &Range<u32>| -> Option<Vec<u8>> {
        Some(source.get(line.start as usize..line.end as usize)?.into())
    };
    let old = line(&owner.old_source, &owner.old_line)?;
    let new = line(&owner.new_source, &owner.new_line)?;
    let shorter = old.len().min(new.len());
    let same =
        |pairs: &mut dyn Iterator<Item = (&u8, &u8)>| pairs.take_while(|(a, b)| a == b).count();
    let head = same(&mut old.iter().zip(&new));
    let tail = same(&mut old.iter().rev().zip(new.iter().rev())).min(shorter - head);
    let (head, tail) = (u32::try_from(head).ok()?, u32::try_from(tail).ok()?);
    let read = |source: &str, line: &Range<u32>| {
        let changed = line.start + head..line.end - tail;
        Version::read(path, source, &owner.name, line, &changed, allocator)
    };
    let old = read(&owner.old_source, &owner.old_line)?;
    let mut new = read(&owner.new_source, &owner.new_line)?;
    if old.held_label != new.held_label {
        new.held_label = None;
    }
    Some((old, new))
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
    /// The name of [`Run::held`] as a caller reaches it.
    held_label: Option<String>,
}

impl<'a> Version<'a> {
    fn read(
        path: &Path,
        source: &str,
        name: &str,
        line: &Range<u32>,
        changed: &Range<u32>,
        allocator: &'a Allocator,
    ) -> Option<Self> {
        let program = parsed(path, source, allocator)?;
        let name: &'a str = allocator.alloc_str(name);
        let facts = facts::FileFacts::read(program, &[]);
        if !facts.keeps_builtins(source) {
            return None;
        }
        let mut names = steady_names(&program.body, &facts);
        let mut known_as = name;
        if !names.iter().any(|(known, _)| *known == name) {
            known_as = assigned::ASSIGNED;
            names.push((known_as, assigned::assigned_function(program, name)?));
        }
        let declared = names.iter().filter(|(known, _)| *known == known_as).count();
        let (_, binding) = names.iter().find(|(known, _)| *known == known_as)?;
        if matches!(binding, Binding::Class(_)) && !facts::exports_under_its_name(program, name) {
            return None;
        }
        // The changed line must be the owner's own.
        let span = match binding {
            Binding::Function(function) => function.span,
            Binding::Class(class) => class.span,
            Binding::Pending(initializer) => unwrapped(initializer).span(),
            _ => return None,
        };
        // A one-line owner starts in the middle of its changed line.
        if declared != 1 || span.start > line.end || span.end < line.start {
            return None;
        }
        let held = held::held_function(binding, name, changed, &facts);
        // The last entry of a name wins, so the file's own come after.
        names.splice(0..0, facts.own_builtins());
        let mut run = Run::new();
        run.held = held.as_ref().map(|held| held.body);
        let module = run.frame(None, true, names);
        let owner = run.follow_owner(known_as, module)?;
        Some(Self {
            run,
            owner,
            name,
            literals: facts::LineLiterals::read(program, line, span.start..span.end),
            held_label: held.map(|held| held.label),
            facts,
        })
    }

    /// Whether every array or object constant the run read is private to the
    /// file and only read there.
    fn keeps_shared(&self) -> bool {
        self.run.shared.iter().all(|name| {
            self.facts.only_reads(name)
                    // The tests' own use of an owner that is an object is
                    // judged in their files.
                    && (*name == self.name || !self.facts.exported.contains(*name))
        }) && self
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

/// A call of the held function that separates the versions once the owner is
/// called with another argument: `scale(0)(5)` becomes `scale(1)(5)`.
fn separating_owner_input<'a>(
    old: &mut Version<'a>,
    new: &mut Version<'a>,
    label: &str,
    owner_calls: &[Call<'a>],
    held_calls: &[Call<'a>],
) -> Option<Example> {
    const CALLS: usize = 6;
    let numbers = new.literals.numbers.clone();
    let words = new.literals.words.clone();
    for (_, given) in owner_calls.iter().take(CALLS) {
        for (at, value) in given.iter().enumerate() {
            for moved in near(value, &words, &numbers) {
                let mut input = given.clone();
                *input.get_mut(at)? = moved;
                let handed = |version: &mut Version<'a>| {
                    let owner = version.owner.clone();
                    let made = version.run.call(&owner, input.clone())?;
                    version.run.held_in(&made)
                };
                let (Some(before), Some(after)) = (handed(old), handed(new)) else {
                    continue;
                };
                for (_, call) in held_calls.iter().take(CALLS) {
                    let (Some(before), Some(after)) = (
                        old.run.call(&before, call.clone()),
                        new.run.call(&after, call.clone()),
                    ) else {
                        continue;
                    };
                    if before.same(&after) || before.is_opaque() || after.is_opaque() {
                        continue;
                    }
                    let list = |values: &[Value<'a>]| -> Option<String> {
                        let written: Option<Vec<_>> = values.iter().map(Value::written).collect();
                        Some(written?.join(", "))
                    };
                    let example = || {
                        let made = label.replacen("..", &list(&input)?, 1);
                        Some(Example {
                            call: format!("{made}({})", list(call)?),
                            before: before.written()?,
                            after: after.written()?,
                            given: None,
                        })
                    };
                    if let Some(example) = example()
                        && label.contains("(..)")
                        && example.before != example.after
                    {
                        return Some(example);
                    }
                }
            }
        }
    }
    None
}

/// A call near a tested one on which the two versions return different
/// values. The outer `None` means that no such call was found; the example is
/// absent when it cannot be written down briefly.
fn separating_call<'a>(
    old: &mut Version<'a>,
    new: &mut Version<'a>,
    name: &str,
    calls: (&[Call<'a>], &[Call<'a>]),
) -> Option<Option<Example>> {
    const TESTED_CALLS: usize = 6;
    const PROBES: usize = 600;
    // Each version calls its own function: pair them by their order.
    if calls.0.len() != calls.1.len() {
        return None;
    }
    let mut tested: Vec<(&Value<'a>, &Value<'a>, &Vec<Value<'a>>)> = Vec::new();
    for ((before, _), (after, call)) in calls.0.iter().zip(calls.1) {
        let known = tested.iter().any(|(_, _, known)| {
            known.len() == call.len() && known.iter().zip(call).all(|(a, b)| a.same(b))
        });
        if !known && tested.len() < TESTED_CALLS {
            tested.push((before, after, call));
        }
    }
    let mut words: Vec<String> = Vec::new();
    for word in old.literals.words.iter().chain(&new.literals.words) {
        if !words.contains(word) {
            words.push(word.clone());
        }
    }
    let mut numbers: Vec<f64> = Vec::new();
    for number in old.literals.numbers.iter().chain(&new.literals.numbers) {
        if !numbers.contains(number) {
            numbers.push(*number);
        }
    }
    let mut probes = 0;
    let mut unwritten = false;
    for (before, after, call) in tested {
        let axes: Vec<Vec<Value<'a>>> = call
            .iter()
            .map(|value| near(value, &words, &numbers))
            .collect();
        // One argument moved at a time, then two.
        let mut inputs: Vec<Vec<Value<'a>>> = Vec::new();
        if old.literals.fallback || new.literals.fallback {
            inputs.extend(without_a_value(call));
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
            let (Some(before), Some(after)) = (
                old.run.call(before, input.clone()),
                new.run.call(after, input.clone()),
            ) else {
                continue;
            };
            // Two functions never compare as the same.
            if before.same(&after) || before.is_opaque() || after.is_opaque() {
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
                    call: format!("{name}({})", written.join(", ")),
                    before,
                    after,
                    given: None,
                }));
            }
            unwritten = true;
        }
    }
    unwritten.then_some(None)
}

/// What a changed input of a class's test may be made of. An object keeps what
/// it was made with, so a limit in its code may hide a small difference.
fn drawn_on(old: &Version<'_>, new: &Version<'_>) -> (Vec<String>, Vec<f64>) {
    let mut words = old.literals.words.clone();
    words.extend(new.literals.words.iter().cloned());
    let mut numbers = old.literals.numbers.clone();
    numbers.extend(&new.literals.numbers);
    numbers.extend([100.0, -100.0]);
    (words, numbers)
}

/// Literals of a test's own statements to try another value for.
const SETUP_LITERALS: usize = 8;

/// The observed text as it is, after a literal before it was changed so that
/// the two versions give different values: `new Account(100)` for
/// `new Account(0)`.
fn separating_setup<'a>(
    observed: &Observed,
    test: &test_scope::TestFile<'a>,
    through: &ReadThrough,
    old: &mut Version<'a>,
    new: &mut Version<'a>,
    allocator: &'a Allocator,
) -> Option<Example> {
    let (words, numbers) = drawn_on(old, new);
    let start = observed.start?;
    let literals = facts::literals_of(test.program())
        .into_iter()
        .filter(|literal| literal.span.start < start && through.runs(literal.span.start))
        .take(SETUP_LITERALS);
    for literal in literals {
        for near in near(&literal.value, &words, &numbers) {
            let value = |version: &mut Version<'a>| {
                version.run.moved = Some((literal.node, near.clone()));
                let value = test.value(observed, version, allocator);
                version.run.moved = None;
                value?.written()
            };
            if let (Some(before), Some(after)) = (value(old), value(new))
                && before != after
            {
                return Some(Example {
                    call: observed.text.trim().to_string(),
                    before,
                    after,
                    given: Some((literal.value.written()?, near.written()?)),
                });
            }
        }
    }
    None
}

/// The observed text of a class's test with one of its literals changed, so
/// that the two versions give different values.
fn separating_input<'a>(
    observed: &Observed,
    test: &test_scope::TestFile<'a>,
    old: &mut Version<'a>,
    new: &mut Version<'a>,
    allocator: &'a Allocator,
) -> Option<Example> {
    let text = observed.text.trim();
    let (words, numbers) = drawn_on(old, new);
    for literal in facts::literals_of(parsed(&test.path, text, allocator)?) {
        let span = literal.span;
        for near in near(&literal.value, &words, &numbers) {
            let call = format!(
                "{}{}{}",
                text.get(..span.start as usize)?,
                near.written()?,
                text.get(span.end as usize..)?
            );
            let moved = Observed {
                text: call.clone(),
                start: observed.start,
                by_content: observed.by_content,
            };
            let (Some(before), Some(after)) = (
                test.value(&moved, old, allocator),
                test.value(&moved, new, allocator),
            ) else {
                continue;
            };
            if before.same(&after) {
                continue;
            }
            if let (Some(before), Some(after)) = (before.written(), after.written())
                && before != after
            {
                return Some(Example {
                    call,
                    before,
                    after,
                    given: None,
                });
            }
        }
    }
    None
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
            if items.is_empty() {
                let numbers = vec![Value::Num(2.0), Value::Num(3.0)];
                axis.extend(Value::array(numbers));
                axis.extend(text("a").and_then(|word| Value::array(vec![word])));
            }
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
