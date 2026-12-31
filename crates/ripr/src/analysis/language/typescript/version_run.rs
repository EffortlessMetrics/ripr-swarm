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
//! Anything the reader does not model ends the reading with no result: a
//! package, `this`, module state, a clock, a name the test rebinds.
//!
//! [`results_differ`] is the other answer for one written call: both versions
//! read, and they return different values (#22276).

use super::*;
use interpreter::{Binding, Export, Run, declared_names, unwrapped};
use oxc_ast::ast::*;
use oxc_ast_visit::Visit;
use oxc_span::GetSpan;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use values::{Value, text, whole};

mod budget;
mod builtins;
#[cfg(test)]
mod class_tests;
mod collections;
mod facts;
mod interpreter;
mod json;
mod modules;
#[cfg(test)]
mod near_twin_tests;
#[cfg(test)]
mod noticed_tests;
#[cfg(test)]
mod order_tests;
mod pattern;
mod test_scope;
#[cfg(test)]
mod tests;
mod unread_checks;
mod unread_setup;
mod values;

/// The owner before and after the change of one line.
pub(super) struct OwnerVersions {
    pub(super) file: PathBuf,
    pub(super) name: String,
    /// The class the owner is a member of.
    pub(super) class: Option<String>,
    pub(super) old_source: String,
    pub(super) new_source: String,
    /// The file before the whole edit, when the edit changed more than this
    /// line.
    pub(super) before_edit: Option<BeforeEdit>,
    /// The byte range of the changed line in each source.
    pub(super) old_line: Range<u32>,
    pub(super) new_line: Range<u32>,
    pub(super) load: Load,
}

/// The file as it stood before an edit of several lines.
pub(super) struct BeforeEdit {
    pub(super) source: String,
    /// The byte range of the old line there. An added line has none.
    pub(super) line: Option<Range<u32>>,
}

impl BeforeEdit {
    /// Whether this file leaves the answer to the one line: the tested values
    /// are the same here, or the calls whose values differ ran the old line
    /// here and the new one there, so the difference is not the edit leading
    /// them to the line or away from it. `None` when this file or a result is
    /// not read.
    fn agrees(
        &self,
        owner: &OwnerVersions,
        path: &Path,
        files: &[ObservingFile],
        allocator: &Allocator,
    ) -> Option<bool> {
        let mut same = true;
        // The lines around an added one are not matched up: any will do.
        let whole = 0..u32::try_from(self.source.len()).ok()?;
        let line = self.line.as_ref().unwrap_or(&whole);
        let name = (owner.class.as_deref(), owner.name.as_str());
        let named = owner.class.as_ref().unwrap_or(&owner.name);
        let load = &owner.load;
        let mut before = Version::read(path, &self.source, name, line, load, allocator)?;
        let mut after = Version::read(
            path,
            &owner.new_source,
            name,
            &owner.new_line,
            load,
            allocator,
        )?;
        before.runs_like(&mut after);
        for file in files {
            let test = test_scope::TestFile::read(file, named, allocator)?;
            test.link(&mut before, load, allocator)?;
            test.link(&mut after, load, allocator)?;
            for observed in &file.observed {
                before.run.changed_ran = false;
                after.run.changed_ran = false;
                let then = test.values(observed, &mut before, allocator)?;
                let now = test.values(observed, &mut after, allocator)?;
                if observed.agree(&then, &now) {
                    continue;
                }
                same = false;
                if before.skips_the_line() || after.skips_the_line() {
                    return Some(false);
                }
            }
        }
        Some(same || self.line.is_some())
    }
}

/// The file a relative import in another file names, with its text.
pub(super) type Load = Box<dyn Fn(&Path, &str) -> Option<(PathBuf, String)> + Send>;

/// One assertion: what it observes, where, and whether its matcher
/// compares arrays and objects by content.
pub(super) struct Observed {
    pub(super) text: String,
    /// `None` for a table row: the text then holds the row's values and
    /// stands nowhere in the file.
    pub(super) start: Option<u32>,
    pub(super) by_content: bool,
    /// What `toBe` compares with. An array or an object is then alike on both
    /// versions when it is this very one on both, or on neither.
    pub(super) expected: Option<String>,
    /// An expected side that is code (`toEqual(array)`), so it can move with
    /// the edit, or be what the owner wrote to.
    pub(super) computed: Option<String>,
    /// The matcher runs the observed callback and looks at what it throws.
    pub(super) throws: bool,
    /// The equality and its expected side, whether or not that is code.
    pub(super) equality: Option<(Equality, String)>,
}

/// How a matcher compares two whole values.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Equality {
    /// `Object.is`.
    Same,
    /// `toEqual`: by content, without classes and `undefined` members.
    Content,
    /// `toStrictEqual`, `deepStrictEqual`: by content.
    StrictContent,
}

impl Equality {
    fn passes<'v>(self, seen: &Value<'v>, expected: &Value<'v>) -> bool {
        expected.is_plain_data()
            && match self {
                Self::Same => seen.same(expected) && !expected.has_identity(),
                Self::Content => seen.passes_to_equal(expected),
                Self::StrictContent => seen.same_content(expected),
            }
    }
}

impl Observed {
    /// Whether the matcher sees the same in what the two versions gave.
    fn agree<'v>(&self, before: &[Value<'v>], after: &[Value<'v>]) -> bool {
        before.len() == after.len()
            && before.iter().zip(after).all(|(before, after)| {
                // `.resolves` compares what the promise holds.
                let (before, after) = (before.settled(), after.settled());
                if self.by_content {
                    before.same_content(after)
                } else {
                    before.same(after) && !before.has_identity()
                }
            })
    }

    /// The question `toBe` asks, for values that only have an identity.
    fn very_one<'v>(&self, before: &[Value<'v>], after: &[Value<'v>]) -> Option<Self> {
        let expected = self.expected.as_ref()?;
        let known = before
            .iter()
            .chain(after)
            .all(|value| value.has_identity() && !matches!(value, Value::Promise(_)));
        known.then(|| Self {
            text: format!("Object.is(({}), ({expected}))", self.text),
            expected: None,
            computed: None,
            equality: None,
            ..*self
        })
    }

    /// Whether the test passes on `version` as far as this equality goes:
    /// it holds for each row it runs under.
    fn passes<'v>(
        &self,
        test: &test_scope::TestFile<'v>,
        version: &mut Version<'v>,
        allocator: &'v Allocator,
    ) -> Option<bool> {
        let (equality, expected) = self.equality.as_ref()?;
        let both = Self {
            text: format!("[({}), ({expected})]", self.text),
            expected: None,
            computed: None,
            equality: None,
            ..*self
        };
        let pairs = test.values(&both, version, allocator)?;
        let passes = |pair: &Value<'v>| {
            matches!(pair, Value::Arr(pair)
                if matches!(&pair[..], [seen, expected]
                    if equality.passes(seen.settled(), expected)))
        };
        Some(pairs.iter().all(passes))
    }

    /// The observed and the expected value together.
    fn with_expected(&self) -> Option<Self> {
        let expected = self.computed.as_ref()?;
        Some(Self {
            text: format!("[({}), ({expected})]", self.text),
            by_content: true,
            expected: None,
            computed: None,
            equality: None,
            ..*self
        })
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
    /// The versions were seen to differ in the order of what they return
    /// alone: `new Set([a, b])` and `new Set([b, a])`.
    pub(super) reordered: bool,
    /// Built-in globals the reading used; the caller checks that no test
    /// file replaces one.
    pub(super) globals: BTreeSet<&'static str>,
    /// The tests leave another object behind on each version.
    pub(super) moved: Option<bool>,
    /// The parts of each test file that ran statement by statement, beside
    /// the observed expressions.
    pub(super) ran: Vec<Vec<Range<u32>>>,
    /// The initializers of each test file that both versions read to the end:
    /// `const r = f(5).trim()`.
    pub(super) initializers: Vec<Vec<Range<u32>>>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Example {
    pub(super) call: String,
    pub(super) before: String,
    pub(super) after: String,
}

const MAX_SOURCE: usize = 200_000;
pub(super) const MAX_ASSERTIONS: usize = 200;

/// Rows one assertion may run under.
const MAX_ROWS: usize = 400;

/// What tells the two versions apart near the tested calls.
enum Separation {
    Written(Example),
    /// A call does, but it or its results cannot be written.
    Unwritten,
    /// Only the order of the entries or members.
    Order,
}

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
            (owner.class.as_deref(), &owner.name),
            &owner.old_line,
            &owner.load,
            allocator,
        )?;
        let new = Version::read(
            path,
            &owner.new_source,
            (owner.class.as_deref(), &owner.name),
            &owner.new_line,
            &owner.load,
            allocator,
        )?;
        let (mut old, mut new) = (old, new);
        old.runs_like(&mut new);
        let mut ran = Vec::new();
        let mut initializers = Vec::new();
        let mut moved = false;
        if let Some(before) = &owner.before_edit
            && !before
                .agrees(&owner, path, &files, allocator)
                .unwrap_or(before.line.is_some())
        {
            return None;
        }
        let member = match &owner.class {
            Some(class) if owner.name == "constructor" => class,
            _ => &owner.name,
        };
        for file in &files {
            let named = owner.class.as_ref().unwrap_or(&owner.name);
            let test = test_scope::TestFile::read(file, named, allocator)?;
            test.link(&mut old, &owner.load, allocator)?;
            test.link(&mut new, &owner.load, allocator)?;
            let from = new.run.next_frame();
            let from_old = old.run.next_frame();
            for observed in &file.observed {
                let before = test.values(observed, &mut old, allocator)?;
                let after = test.values(observed, &mut new, allocator)?;
                moved |= !old.run.left_alike(&mut new.run);
                let mut alike = observed.agree(&before, &after);
                if let (false, Some(very)) = (alike, observed.very_one(&before, &after)) {
                    let before = test.values(&very, &mut old, allocator)?;
                    let after = test.values(&very, &mut new, allocator)?;
                    alike = very.agree(&before, &after);
                }
                if let (true, Some(both)) = (alike, observed.with_expected()) {
                    let before = test.values(&both, &mut old, allocator)?;
                    let after = test.values(&both, &mut new, allocator)?;
                    alike = both.agree(&before, &after);
                }
                // Other values, but the test expects neither to be another:
                // an `if` passes over the assertion, or `toEqual` does not
                // look at what differs.
                if !alike && !both_pass(observed, &test, &mut old, &mut new, allocator) {
                    return None;
                }
            }
            let parts = std::mem::take(&mut new.run.order.ran).into_iter();
            let mut parts: Vec<Range<u32>> = parts.map(|(start, end)| start..end).collect();
            if new.run.order.stateful && test.may_miss_a_check(&parts, member) {
                return None;
            }
            let read =
                &std::mem::take(&mut old.run.conditions) & &std::mem::take(&mut new.run.conditions);
            if !test.counts_assertions() {
                parts.extend(read.into_iter().map(|(start, end)| start..end));
            }
            ran.push(parts);
            let read_from = |run: &Run<'_>, from: usize| -> BTreeSet<(u32, u32)> {
                let read = run.initializers.iter();
                read.filter(|(file, ..)| *file >= from)
                    .map(|(_, start, end)| (*start, *end))
                    .collect()
            };
            let both = &read_from(&old.run, from_old) & &read_from(&new.run, from);
            initializers.push(both.into_iter().map(|(start, end)| start..end).collect());
            test.leaves_alone(&new.run, from)?;
            if !new.imported.is_empty() && !test.mocks_nothing() {
                return None;
            }
        }
        if new.run.owner_calls.is_empty() || !new.keeps_shared() || !old.keeps_shared() {
            return None;
        }
        // No nearby call that runs the line is needed to know that the tested
        // ones do not.
        let skipped = new.skips_the_line() && (old.skips_the_line() || old.line_is_empty);
        let separation = separating_call(&mut old, &mut new);
        if separation.is_none() && !skipped && !moved {
            return None;
        }
        let reordered = matches!(separation, Some(Separation::Order));
        let example = match separation {
            Some(Separation::Written(example)) => Some(example),
            _ => None,
        };
        if !budget::is_left() {
            return None;
        }
        let globals = old.run.globals.union(&new.run.globals).copied().collect();
        Some(Unseen {
            example,
            reordered,
            globals,
            moved: new.run.order.stateful.then_some(moved),
            ran,
            initializers,
        })
    })
    .ok()
    .flatten()
}

/// The first assertion, by its file and its place there, that passes on one
/// version and fails on the other, with the built-in globals its reading used. Each `Observed` holds an equality and its expected side in `computed`.
///
/// This answer grants credit, so every doubt ends the reading of one
/// assertion: a test that may not run it, a file that replaces a module, a
/// value that is no plain data (#22921).
pub(super) fn assertion_that_notices(
    owner: OwnerVersions,
    files: Vec<ObservingFile>,
) -> Option<(usize, usize, BTreeSet<&'static str>)> {
    let observed: usize = files.iter().map(|file| file.observed.len()).sum();
    if !(1..=MAX_ASSERTIONS).contains(&observed)
        || owner.new_source.len() > MAX_SOURCE
        || files.iter().any(|file| file.source.len() > MAX_SOURCE)
    {
        return None;
    }
    let path = owner.file.clone();
    let source = owner.new_source.clone();
    parse_on_worker(&path, &source, move |_, _, allocator| {
        budget::start();
        for (at, file) in files.iter().enumerate() {
            for (place, observed) in file.observed.iter().enumerate() {
                let read = notices(&owner, file, observed, allocator);
                if !budget::is_left() {
                    return None;
                }
                if let Some(globals) = read {
                    return Some((at, place, globals));
                }
            }
        }
        None
    })
    .ok()
    .flatten()
}

/// The built-in globals read on the way when `observed` tells the versions
/// apart. Each assertion gets versions of its own, so that nothing a reading
/// left half done reaches the next one.
fn notices(
    owner: &OwnerVersions,
    file: &ObservingFile,
    observed: &Observed,
    allocator: &Allocator,
) -> Option<BTreeSet<&'static str>> {
    let named = owner.class.as_ref().unwrap_or(&owner.name);
    let test = test_scope::TestFile::read(file, named, allocator)?;
    if !test.mocks_nothing() || test.its_setup_is_unread() {
        return None;
    }
    let name = (owner.class.as_deref(), owner.name.as_str());
    let (path, load) = (owner.file.as_path(), &owner.load);
    let mut old = Version::read(
        path,
        &owner.old_source,
        name,
        &owner.old_line,
        load,
        allocator,
    )?;
    let mut new = Version::read(
        path,
        &owner.new_source,
        name,
        &owner.new_line,
        load,
        allocator,
    )?;
    old.runs_like(&mut new);
    let both = observed.with_expected()?;
    let before = outcomes(&test, &both, observed.by_content, &mut old, load, allocator)?;
    let after = outcomes(&test, &both, observed.by_content, &mut new, load, allocator)?;
    let holds = |rows: &[Outcome]| !rows.is_empty() && rows.iter().all(|row| row.passes);
    let fails = |rows: &[Outcome]| rows.iter().any(|row| row.fails);
    // A test written with the change fails without it; one that is older fails
    // with it (#23586).
    (holds(&after) && fails(&before) || holds(&before) && fails(&after))
        .then(|| old.run.globals.union(&new.run.globals).copied().collect())
}

/// What an equality says for one row. Neither holds when the two values are
/// alike for some matchers alone.
struct Outcome {
    passes: bool,
    fails: bool,
}

/// The outcome of the equality in `both` on one version, once for each row it
/// runs under. `None` unless the test is sure to run it.
fn outcomes<'a>(
    test: &test_scope::TestFile<'a>,
    both: &Observed,
    by_content: bool,
    version: &mut Version<'a>,
    load: &Load,
    allocator: &'a Allocator,
) -> Option<Vec<Outcome>> {
    test.link(version, load, allocator)?;
    let from = version.run.next_frame();
    let mut rows = Vec::new();
    for pair in test.values(both, version, allocator)? {
        let Value::Arr(pair) = pair else {
            return None;
        };
        let [seen, expected] = &pair[..] else {
            return None;
        };
        if !seen.is_plain_data() || !expected.is_plain_data() {
            return None;
        }
        rows.push(Outcome {
            passes: if by_content {
                seen.same_content(expected)
            } else {
                seen.same(expected) && !expected.has_identity()
            },
            fails: seen.always_differs(expected),
        });
    }
    test.leaves_alone(&version.run, from)?;
    let is_sure = !version.run.unsure
        && !version.run.owner_calls.is_empty()
        && !version.run.shared_holds_more
        && version.keeps_shared();
    is_sure.then_some(rows)
}

/// Whether the test passes on both versions as far as `observed` goes.
fn both_pass<'a>(
    observed: &Observed,
    test: &test_scope::TestFile<'a>,
    old: &mut Version<'a>,
    new: &mut Version<'a>,
    allocator: &'a Allocator,
) -> bool {
    !test.counts_assertions()
        && observed.passes(test, old, allocator) == Some(true)
        && observed.passes(test, new, allocator) == Some(true)
}

/// Whether the owner returns different values on the two versions when it is
/// called with `arguments`, each written without a name (`11`, `{ n: 11 }`).
/// `None` when either version, or an argument, is not read to the end.
pub(super) fn results_differ(owner: OwnerVersions, arguments: &[String]) -> Option<bool> {
    judged_results(owner, arguments, None, |before, after, _| {
        (!before.holds_function() && !after.holds_function()).then(|| before.always_differs(after))
    })
}

/// How two equal calls compare, on the old version and on the new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResultsAlike {
    /// `===` and `Object.is` find them equal.
    Same,
    /// Only a matcher that compares content does, or one that takes `NaN`.
    ByContent,
}

/// `None` when a call with `arguments` fails or is not read to the end on
/// either version, or returns something that holds a function.
pub(super) fn results_alike(owner: OwnerVersions, arguments: &[String]) -> Option<ResultsAlike> {
    judged_results(owner, arguments, None, |before, after, _| {
        let results = [before, after];
        if results.iter().any(|value| value.holds_function()) {
            return None;
        }
        let is_same = |value: &&Value<'_>| match value {
            Value::Num(number) => !number.is_nan(),
            other => !other.has_identity(),
        };
        Some(if results.iter().all(is_same) {
            ResultsAlike::Same
        } else {
            ResultsAlike::ByContent
        })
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
    fn read<'v>(value: &Value<'v>, expected: &Value<'v>) -> Option<Self> {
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
    judge: for<'v> fn(&Value<'v>, &Value<'v>, Option<&Value<'v>>) -> Option<T>,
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
            let mut version = Version::read(
                path,
                source,
                (owner.class.as_deref(), &owner.name),
                line,
                &owner.load,
                allocator,
            )?;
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

/// One version of the owner's file, ready to run.
struct Version<'a> {
    run: Run<'a>,
    /// The owner, or the class it is a member of.
    owner: Value<'a>,
    name: &'a str,
    /// The owner's name inside that class.
    member: Option<&'a str>,
    facts: facts::FileFacts,
    /// The owner's file: its path, its frame and its text.
    path: PathBuf,
    module: usize,
    program: &'a Program<'a>,
    /// What the modules the file and the tests import do to their own names,
    /// each with its frame.
    imported: Vec<(usize, facts::FileFacts)>,
    /// The names the test file at hand imports.
    test_imports: Vec<(&'a str, Binding<'a>)>,
    /// Literals on the changed line, for the probe inputs.
    literals: facts::LineLiterals,
    line_is_empty: bool,
}

impl<'a> Version<'a> {
    fn read(
        path: &Path,
        source: &str,
        (class, name): (Option<&str>, &str),
        line: &Range<u32>,
        load: &Load,
        allocator: &'a Allocator,
    ) -> Option<Self> {
        let program = parsed(path, source, allocator)?;
        let member: Option<&'a str> = class.map(|_| allocator.alloc_str(name));
        let name: &'a str = allocator.alloc_str(class.unwrap_or(name));
        let facts = facts::FileFacts::read(program, &[]);
        if !facts.keeps_builtins() {
            return None;
        }
        let mut names = steady_names(&program.body, &facts);
        let declared = names.iter().filter(|(known, _)| *known == name).count();
        let (_, binding) = names.iter().find(|(known, _)| *known == name)?;
        // The changed line must be the owner's own.
        let span = match (binding, member) {
            (Binding::Function(function), None) => function.span,
            (Binding::Pending(initializer), None) => unwrapped(initializer).span(),
            (Binding::Class(class), Some(member)) => {
                interpreter::classes::member_of(class, member, false)
                    .or_else(|| interpreter::classes::member_of(class, member, true))?
                    .span
            }
            _ => return None,
        };
        // A one-line owner starts in the middle of its changed line.
        if declared != 1 || span.start > line.end || span.end < line.start {
            return None;
        }
        // The last entry of a name wins, so the file's own come after.
        names.splice(0..0, facts.own_builtins());
        let mut run = Run::new();
        let module = run.frame(None, true, names);
        let imported = modules::link(&mut run, module, path, program, load, allocator)?;
        run.changed = statement_of(source, line)
            .map(|(start, end)| oxc_span::Span::new(start, end))
            .filter(|span| facts::is_statement(program, *span));
        let owner = run.follow_owner(name, member, module)?;
        Some(Self {
            run,
            owner,
            name,
            member,
            literals: facts::LineLiterals::read(program, line, span),
            line_is_empty: statement_of(source, line).is_none(),
            facts,
            path: path.to_path_buf(),
            module,
            program,
            imported,
            test_imports: Vec::new(),
        })
    }

    /// Both versions run the tests in order when an object changes in one.
    fn runs_like(&mut self, other: &mut Self) {
        let stateful = self.run.order.stateful || other.run.order.stateful;
        self.run.order.stateful = stateful;
        other.run.order.stateful = stateful;
    }

    /// Whether the changed line is a whole statement that no call ran.
    fn skips_the_line(&self) -> bool {
        self.run.changed.is_some() && !self.run.changed_ran
    }

    /// What the owner gives for `input`, or throws.
    fn outcome(&mut self, split: usize, input: Input<'a>) -> Option<Value<'a>> {
        match self.member {
            Some(member) => self.run.member_outcome(&self.owner, member, split, input),
            None => {
                let owner = self.owner.clone();
                self.run.outcome(&owner, input)
            }
        }
    }

    /// The call with `input` as a test writes it.
    fn written_call(&self, split: usize, input: &[Value<'a>]) -> Option<String> {
        let list = |values: &[Value<'a>]| -> Option<String> {
            let written = values.iter().map(|value| match value {
                Value::Num(number) if *number == 0.0 && number.is_sign_negative() => {
                    Some("-0".to_string())
                }
                value => value.written(),
            });
            Some(written.collect::<Option<Vec<String>>>()?.join(", "))
        };
        let (name, all) = (self.name, list(input)?);
        let (Some(member), Value::Class(class, _)) = (self.member, &self.owner) else {
            return Some(format!("{name}({all})"));
        };
        if member == "constructor" {
            return Some(format!("new {name}({all})"));
        }
        let Some(own) = interpreter::classes::member_of(class, member, false) else {
            return Some(format!("{name}.{member}({all})"));
        };
        let (made, args) = input.split_at(split.min(input.len()));
        let made = format!("new {name}({}).{member}", list(made)?);
        Some(if own.kind == MethodDefinitionKind::Get {
            made
        } else {
            format!("{made}({})", list(args)?)
        })
    }

    /// Whether every array or object constant the run read is private to its
    /// file and only read there.
    fn keeps_shared(&self) -> bool {
        std::iter::once((self.module, &self.facts))
            .chain(self.imported.iter().map(|(frame, facts)| (*frame, facts)))
            .all(|(frame, facts)| {
                let mut shared = self.run.shared.iter().filter(|(file, _)| *file == frame);
                let mut instances = self.run.instances.iter().filter(|(file, _)| *file == frame);
                shared.all(|(_, name)| facts.only_reads(name) && !facts.exported.contains(*name))
                    && instances.all(|(_, name)| facts.only_asks(name))
                    && self
                        .run
                        .globals
                        .iter()
                        .all(|name| !facts.written.contains(*name))
            })
    }
}

/// The place of the text on `line`, without the space around it.
fn statement_of(source: &str, line: &Range<u32>) -> Option<(u32, u32)> {
    let text = source.get(usize::try_from(line.start).ok()?..usize::try_from(line.end).ok()?)?;
    let start = text.len() - text.trim_start().len();
    let end = text.trim_end().len();
    let place = |at: usize| Some(line.start + u32::try_from(at).ok()?);
    (start < end).then(|| Some((place(start)?, place(end)?)))?
}

fn parsed<'a>(path: &Path, source: &str, allocator: &'a Allocator) -> Option<&'a Program<'a>> {
    let source: &'a str = allocator.alloc_str(source);
    let parsed = Parser::new(allocator, source, source_type_for(path)).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    Some(allocator.alloc(parsed.program))
}

/// The names `line` of a function in `source` reads that neither the line, the
/// file nor the language declares. `None` for a line that is no whole statement.
pub(super) fn names_from_around(path: &Path, source: &str, line: &str) -> Option<Vec<String>> {
    let line = line.to_string();
    parse_on_worker(path, source, move |path, source, allocator| {
        let around = declared_names(&parsed(path, source, allocator)?.body);
        let alone = format!("async function* _() {{\n{line}\n}}");
        let mut names = facts::LineNames::default();
        names.visit_program(parsed(path, &alone, allocator)?);
        let is_known = |name: &String| {
            names.own.contains(name)
                || around.iter().any(|(known, _)| known == name)
                || values::is_global(name)
        };
        Some(
            names
                .read
                .iter()
                .filter(|name| !is_known(name))
                .cloned()
                .collect(),
        )
    })
    .ok()
    .flatten()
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
fn separating_call<'a>(old: &mut Version<'a>, new: &mut Version<'a>) -> Option<Separation> {
    const TESTED_CALLS: usize = 40;
    const PROBES: usize = 1_500;
    // Each version gets the arguments its own run made: a callback knows the
    // names around it by their place in that run.
    if old.run.owner_calls.len() != new.run.owner_calls.len() {
        return None;
    }
    let mut tested: Vec<(usize, &[Value<'a>], &[Value<'a>])> = Vec::new();
    let receivers = old.run.owner_receivers.iter().zip(&new.run.owner_receivers);
    for ((before, after), (split, other)) in
        (old.run.owner_calls.iter().zip(&new.run.owner_calls)).zip(receivers)
    {
        if split != other {
            return None;
        }
        let known = tested.iter().any(|(_, _, known)| {
            known.len() == after.len() && known.iter().zip(after).all(|(a, b)| a.same(b))
        });
        let alike =
            before.len() == after.len() && before.iter().zip(after).all(|(a, b)| a.same_input(b));
        if alike && !known && tested.len() < TESTED_CALLS {
            tested.push((*split, before, after));
        }
    }
    let hints = old.literals.joined(&new.literals);
    let missing = old.literals.fallback || new.literals.fallback;
    let mut single = Vec::new();
    let mut double = Vec::new();
    for (split, before, after) in tested {
        let (one, two) = inputs_near(before, &hints, &new.owner, missing, PROBES)?;
        let (other_one, other_two) = inputs_near(after, &hints, &new.owner, missing, PROBES)?;
        let split = move |(before, after)| (split, before, after);
        // The tested call itself, on a new object and once more on that one.
        let itself = new
            .run
            .order
            .stateful
            .then(|| (before.to_vec(), after.to_vec()));
        single.push(
            itself
                .into_iter()
                .chain(one.into_iter().zip(other_one))
                .map(split),
        );
        if double.len() < PROBES {
            double.extend(two.into_iter().zip(other_two).map(split));
        }
    }
    let single = in_turns(single);
    budget::start_probes();
    old.run.start_probes();
    new.run.start_probes();
    let (mut unwritten, mut reordered) = (false, false);
    for (split, old_input, input) in single.into_iter().chain(double).take(PROBES) {
        let (Some(before), Some(after)) = (
            old.outcome(split, old_input),
            new.outcome(split, input.clone()),
        ) else {
            continue;
        };
        if before.same_content(&after) {
            // The call may still leave another object behind.
            if let (Some(before), Some(after)) = (&old.run.order.left, &new.run.order.left) {
                unwritten |= !before.may_be_alike(after);
            }
            reordered |= !before.same(&after);
            continue;
        }
        if let (Some(call), Some(before), Some(after)) = (
            new.written_call(split, &input),
            before.written(),
            after.written(),
        ) {
            // `0` and `-0`: no example a reader could act on.
            if before == after {
                continue;
            }
            return Some(Separation::Written(Example {
                call,
                before,
                after,
            }));
        }
        unwritten |= before.always_differs(&after);
    }
    if unwritten {
        Some(Separation::Unwritten)
    } else {
        reordered.then_some(Separation::Order)
    }
}

/// The first of each list, then the second of each, and so on: one tested
/// call with many inputs near it does not use up the budget of the rest.
fn in_turns<T>(mut lists: Vec<impl Iterator<Item = T>>) -> Vec<T> {
    let mut all = Vec::new();
    loop {
        let before = all.len();
        all.extend(lists.iter_mut().filter_map(Iterator::next));
        if all.len() == before {
            return all;
        }
    }
}

/// The arguments of one call.
type Input<'a> = Vec<Value<'a>>;

/// Inputs near `call`: one argument moved at a time, then two, at most
/// `limit` of these.
fn inputs_near<'a>(
    call: &[Value<'a>],
    hints: &facts::LineLiterals,
    owner: &Value<'a>,
    missing: bool,
    limit: usize,
) -> Option<(Vec<Input<'a>>, Vec<Input<'a>>)> {
    let axes: Vec<Vec<Value<'a>>> = call
        .iter()
        .enumerate()
        .map(|(at, value)| {
            let mut axis = near(value, hints);
            if hints.asks_identity && matches!(value, Value::Num(_)) {
                axis.push(Value::Num(-0.0));
            }
            axis.extend(sharing_a_name(value, call, at));
            if takes_any_type(owner, at) {
                axis.extend(other_types(value));
                axis.extend(with_a_written_member(value, hints));
                axis.extend(hints.words.iter().filter_map(|word| builtins::tagged(word)));
            }
            axis
        })
        .collect();
    let mut single: Vec<Input<'a>> = Vec::new();
    let mut double: Vec<Input<'a>> = Vec::new();
    if missing {
        single.extend(without_a_value(call));
    }
    for (at, axis) in axes.iter().enumerate() {
        for value in axis {
            let mut input = call.to_vec();
            *input.get_mut(at)? = value.clone();
            single.push(input);
        }
    }
    single.extend(with_a_default_replaced(owner, call, hints));
    for (at, axis) in axes.iter().enumerate() {
        for (other, second) in axes.iter().enumerate().skip(at + 1) {
            for value in axis {
                for with in second {
                    if double.len() < limit {
                        let mut input = call.to_vec();
                        *input.get_mut(at)? = value.clone();
                        *input.get_mut(other)? = with.clone();
                        double.push(input);
                    }
                }
            }
        }
    }
    Some((single, double))
}

/// The calls that write the first argument `call` leaves to a literal default,
/// with a value near that default.
fn with_a_default_replaced<'a>(
    owner: &Value<'a>,
    call: &[Value<'a>],
    hints: &facts::LineLiterals,
) -> Vec<Input<'a>> {
    let Value::Func(function) = owner else {
        return Vec::new();
    };
    let default = function
        .params
        .items
        .get(call.len())
        .and_then(|parameter| parameter.initializer.as_deref())
        .and_then(|default| match default {
            Expression::NumericLiteral(number) => Some(Value::Num(number.value)),
            Expression::BooleanLiteral(flag) => Some(Value::Bool(flag.value)),
            Expression::StringLiteral(letters) => text(letters.value.as_str()),
            _ => None,
        });
    let moved = default.map(|default| near(&default, hints));
    let with = |value| call.iter().cloned().chain([value]).collect();
    moved.into_iter().flatten().map(with).collect()
}

/// Whether the owner declares its parameter `at` as `unknown` or `any`.
fn takes_any_type(owner: &Value<'_>, at: usize) -> bool {
    let Value::Func(function) = owner else {
        return false;
    };
    function
        .params
        .items
        .get(at)
        .and_then(|parameter| parameter.type_annotation.as_ref())
        .is_some_and(|annotation| {
            matches!(
                annotation.type_annotation,
                TSType::TSUnknownKeyword(_) | TSType::TSAnyKeyword(_)
            )
        })
}

/// A few values of every other type.
fn other_types<'a>(value: &Value<'a>) -> Vec<Value<'a>> {
    let member = ("a".to_string(), Value::Num(1.0));
    [
        text("1"),
        text("-1"),
        text(""),
        Some(Value::Num(1.0)),
        Some(Value::Num(-1.0)),
        Some(Value::Num(0.0)),
        Some(Value::Bool(true)),
        Some(Value::Null),
        Some(Value::Undefined),
        Value::array(Vec::new()),
        Value::array(vec![Value::Num(1.0)]),
        Value::object(Vec::new()),
        Value::object(vec![member]),
    ]
    .into_iter()
    .flatten()
    .filter(|other| {
        other.kind() != value.kind()
            || matches!(other, Value::Null) != matches!(value, Value::Null)
            || matches!(other, Value::Arr(_)) != matches!(value, Value::Arr(_))
    })
    .collect()
}

/// The object `value` with one member that holds a literal the code writes, of
/// whatever type.
fn with_a_written_member<'a>(value: &Value<'a>, hints: &facts::LineLiterals) -> Vec<Value<'a>> {
    let Value::Obj(members) = value else {
        return Vec::new();
    };
    let numbers = hints.numbers.iter().take(3).copied().map(Value::Num);
    let words = hints.words.iter().take(3).filter_map(text);
    let written: Vec<Value<'a>> = numbers.chain(words).collect();
    let mut inputs = Vec::new();
    for at in 0..members.len().min(6) {
        for literal in &written {
            let mut members = members.to_vec();
            if let Some(slot) = members.get_mut(at) {
                slot.1 = literal.clone();
            }
            inputs.extend(Value::object(members));
        }
    }
    inputs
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
    Value::object(members)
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
                        .take(whole(*length) + 1)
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
                    // What tells `Number`, `parseFloat` and `parseInt` apart,
                    // and a split at one blank from a split at many.
                    format!("{string}px"),
                    format!("{string}.5"),
                    "a  b".to_string(),
                ]
                .map(text),
            );
            axis.extend(hints.telling.iter().map(text));
            axis.into_iter().flatten().collect()
        }
        Value::Big(number) => {
            let mut axis = Vec::new();
            let written = numbers.iter().filter(|written| written.fract() == 0.0);
            let written = written.map(|written| *written as i128);
            for near in written.chain([*number, 0]) {
                axis.extend([Some(near), near.checked_add(1), near.checked_sub(1)]);
            }
            axis.into_iter().flatten().map(Value::Big).collect()
        }
        Value::Arr(items) => {
            let mut axis = Vec::new();
            axis.extend(Value::array(items.iter().rev().cloned().collect()));
            axis.extend(Value::array(Vec::new()));
            if items.is_empty() {
                for numbers in [[2.0, 3.0], [2.0, 2.0]] {
                    axis.extend(Value::array(numbers.map(Value::Num).to_vec()));
                }
                axis.extend(text("a").and_then(|word| Value::array(vec![word])));
            }
            // Sorted as text, 10 stands before 9.
            if matches!(items.last(), Some(Value::Num(_))) {
                axis.extend(Value::array([10.0, 9.0].map(Value::Num).to_vec()));
            }
            for (at, item) in items.iter().enumerate().take(3) {
                for moved in near(item, hints) {
                    let mut items = items.to_vec();
                    if let Some(slot) = items.get_mut(at) {
                        *slot = moved.clone();
                    }
                    axis.extend(Value::array(items));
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
                axis.extend(Value::array(longer.clone()));
                longer.extend(items.iter().cloned());
                axis.extend(Value::array(longer));
            }
            // One item three lists deep.
            if items.iter().any(|item| matches!(item, Value::Arr(_))) {
                let one = Value::array(vec![Value::Num(1.0)]);
                let two = one.and_then(|one| Value::array(vec![one]));
                axis.extend(two.and_then(|two| Value::array(vec![two])));
            }
            // A list just past each written length.
            for length in numbers
                .iter()
                .filter(|length| (1.0..=64.0).contains(*length))
            {
                axis.extend(Value::array(
                    items
                        .iter()
                        .cycle()
                        .take(whole(*length) + 1)
                        .cloned()
                        .collect(),
                ));
            }
            axis
        }
        Value::Obj(members) => {
            let mut axis = Vec::new();
            axis.extend(Value::object(members.iter().rev().cloned().collect()));
            axis.extend(Value::object(Vec::new()));
            // A member the code names and the tested object lacks.
            for name in &hints.names {
                if !members.iter().any(|(known, _)| known == name) {
                    let written = numbers.iter().take(2).copied().map(Value::Num);
                    let words = words.iter().take(2).filter_map(text);
                    for held in [Value::Num(2.0)].into_iter().chain(written).chain(words) {
                        let mut members = members.to_vec();
                        members.push((name.clone(), held));
                        axis.extend(Value::object(members));
                    }
                }
            }
            for (at, (_, member)) in members.iter().enumerate().take(6) {
                for moved in near(member, hints) {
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
