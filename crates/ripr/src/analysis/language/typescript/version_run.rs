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

use super::*;
use interpreter::{Binding, Run, declared_names, unwrapped};
use oxc_ast::ast::*;
use oxc_span::GetSpan;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use values::{Value, text};

mod budget;
mod builtins;
mod classes;
mod facts;
mod interpreter;
mod pattern;
mod replay;
mod test_scope;
#[cfg(test)]
mod tests;
mod values;
mod witness;

pub(super) use witness::{Pin, PinnedFile, Witness, change_is_witnessed};

/// The owner before and after the change of one line.
pub(super) struct OwnerVersions {
    pub(super) file: PathBuf,
    /// The function, or the class of a method.
    pub(super) name: String,
    /// The function of the same file the tests call instead of the owner.
    pub(super) entry: Option<String>,
    pub(super) old_source: String,
    pub(super) new_source: String,
    /// The byte range of the changed line in each source.
    pub(super) old_line: Range<u32>,
    pub(super) new_line: Range<u32>,
}

/// One assertion: what it observes, where, and whether its matcher
/// compares arrays and objects by content.
#[derive(Clone)]
pub(super) struct Observed {
    pub(super) text: String,
    /// `None` for a table row: the text then holds the row's values and
    /// stands nowhere in the file.
    pub(super) start: Option<u32>,
    pub(super) by_content: bool,
}

/// The assertions of one test file.
#[derive(Clone)]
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
/// and a nearby input separates them. `equal_is_enough` drops the second
/// half, for a finding that is no gap only when a test sees the change.
pub(super) fn change_is_unseen(
    owner: OwnerVersions,
    files: Vec<ObservingFile>,
    equal_is_enough: bool,
) -> Option<Unseen> {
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
            None,
            &owner.old_line,
            allocator,
        )?;
        let new = Version::read(
            path,
            &owner.new_source,
            &owner.name,
            None,
            &owner.new_line,
            allocator,
        )?;
        let (mut old, mut new) = (old, new);
        let is_class = matches!(new.owner, Value::Class(_));
        let mut on_an_object = None;
        let mut makes_an_object = false;
        for file in &files {
            let test = test_scope::TestFile::read(file, &owner.name, allocator)?;
            for observed in &file.observed {
                let before = test.value(observed, &mut old, allocator)?;
                let after = test.value(observed, &mut new, allocator)?;
                if !before.same(&after) || (before.has_identity() && !observed.by_content) {
                    return None;
                }
                if is_class {
                    makes_an_object |= new.run.made > 0;
                    on_an_object = on_an_object.or_else(|| {
                        separating_input(observed, &test, &mut old, &mut new, allocator)
                    });
                }
            }
            test.leaves_alone(&new.run.test_shared)?;
        }
        let runs = makes_an_object || !new.run.owner_calls.is_empty();
        if !runs || !new.keeps_shared() || !old.keeps_shared() {
            return None;
        }
        let equal = equal_is_enough && budget::is_left();
        let example = if is_class {
            on_an_object.map(Some)
        } else {
            separating_call(&mut old, &mut new)
        };
        let example = example.filter(|_| budget::is_left());
        if example.is_none() && !equal {
            return None;
        }
        let example = example.flatten();
        let globals = old.run.globals.union(&new.run.globals).copied().collect();
        Some(Unseen { example, globals })
    })
    .ok()
    .flatten()
}

/// One version of the owner's file, ready to run.
struct Version<'a> {
    run: Run<'a>,
    /// The function the tests call: the owner, or the entry above it.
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
        entry: Option<&str>,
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
            Binding::Class(class) => class.span,
            Binding::Pending(initializer) => unwrapped(initializer).span(),
            _ => return None,
        };
        // A one-line owner starts in the middle of its changed line.
        if declared != 1 || span.start > line.end || span.end < line.start {
            return None;
        }
        let called: &'a str = entry.map_or(name, |entry| allocator.alloc_str(entry));
        if entry.is_some()
            && (names.iter().filter(|(known, _)| *known == called).count() != 1
                || !facts::exports_under_its_name(program, called))
        {
            return None;
        }
        let mut run = Run::new();
        let module = run.frame(None, true, names);
        let owner = run.follow_owner(called, module)?;
        Some(Self {
            run,
            owner,
            name: called,
            literals: facts::LineLiterals::read(program, line),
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
    let mut words = old.literals.words.clone();
    words.extend(new.literals.words.iter().cloned());
    let mut numbers = old.literals.numbers.clone();
    numbers.extend(&new.literals.numbers);
    let mut probes = 0;
    let mut unwritten = false;
    for call in tested {
        let axes: Vec<Vec<Value<'a>>> = call
            .iter()
            .map(|value| near(value, &words, &numbers))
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
    let mut words = old.literals.words.clone();
    words.extend(new.literals.words.iter().cloned());
    let mut numbers = old.literals.numbers.clone();
    numbers.extend(&new.literals.numbers);
    for (span, literal) in facts::literals_of(parsed(&test.path, text, allocator)?) {
        for near in near(&literal, &words, &numbers) {
            let call = format!(
                "{}{}{}",
                text.get(..span.start as usize)?,
                near.written()?,
                text.get(span.end as usize..)?
            );
            let moved = Observed {
                text: call.clone(),
                ..observed.clone()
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
