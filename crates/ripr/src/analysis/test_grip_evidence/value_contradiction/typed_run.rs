//! A whole test run on both versions of an owner (#21085).
//!
//! The other readings here compare the two versions at the calls an assertion
//! spells, and each of them reads a few spellings of an owner and of an
//! operand. A record taken apart by a `let`, unwrapped, written to, or passed
//! back to the owner, and an owner that calls a helper, names a constant,
//! casts or takes a record were left unread, so such a test kept its credit
//! on inputs where both versions return the same thing.
//!
//! This evaluates the test body itself, once with each version: integers with
//! the type Rust gives them, decimal numbers, booleans, characters, strings, records, tuples, arrays,
//! `Option` and `Result`. When every test that names the owner is evaluated
//! to its end and passes on both versions, no test tells them apart.
//!
//! Everything a run could do that the sources do not decide gives no answer: a
//! function outside the owner's module, a method beyond a short list, another
//! macro, a mutable reference that is kept or returned, an attribute, a closure that assigns, a `collect`
//! into anything but a list, a text, or an `Option` or `Result` of one, and an input where the
//! arithmetic leaves its type or anything else panics. The reading only
//! withholds credit, so no answer keeps the reading of the test as it was.

mod callers;
mod characters;
mod closures;
mod context;
mod decimals;
mod durations;
mod grid;
mod imports;
mod inputs;
mod instances;
mod integers;
mod lists;
mod locals;
mod machine;
mod parsing;
mod reader;
mod texts;
mod values;
mod written;

use super::{InvisibilityReason, Value, code_name_tokens, owner_name_rebinds_in_test};
use crate::analysis::RustIndex;
use crate::analysis::facts::{FunctionSummary, TestSummary};
use context::Context;
use imports::Imports;
use inputs::versions_differ;
use machine::Machine;
use reader::{Program, Type};
use values::Data;

/// A function whose parameters all have one primitive integer type and whose
/// result is that type or `bool`, read from its own text.
pub(super) struct IntegerFunction(Program);

impl IntegerFunction {
    pub(super) fn read(text: &str) -> Option<Self> {
        let program = Program::read(text, &Context::alone(), &[])?;
        let function = program.functions.first()?;
        let (_, integer) = function.parameters.first()?;
        let one_type = matches!(integer, Type::Int(_))
            && function.parameters.iter().all(|(_, ty)| ty == integer)
            && (function.returns == *integer || function.returns == Type::Bool);
        one_type.then_some(Self(program))
    }

    pub(super) fn run(&self, arguments: &[i128]) -> Option<Value> {
        let arguments = arguments.iter().map(|value| Data::Int(*value, None));
        match Machine::owner_at(&self.0, arguments.collect())? {
            Data::Int(value, _) => Some(Value::Int(value)),
            Data::Bool(value) => Some(Value::Bool(value)),
            _ => None,
        }
    }
}

/// Why no test tells the `after` version of `owner` from the `before` one:
/// every test that names the owner passes on both, although the versions
/// return different values at some other input. `None` when a test is not
/// evaluated, or does not pass, on one of them.
pub(in crate::analysis) fn tests_pass_on_both_versions(
    owner: &FunctionSummary,
    (before, after): (&str, &str),
    tests: &[&TestSummary],
    source: &str,
    changed_lines: &[usize],
    index: &RustIndex,
) -> Option<InvisibilityReason> {
    let current = owner.body.as_str();
    if before == after || current.matches(after).count() != 1 {
        return None;
    }
    let tests: Vec<&&TestSummary> = tests
        .iter()
        .filter(|test| code_name_tokens(test.body.as_str(), &owner.name) > 0)
        .filter(|test| !callers::names_only_others(test, owner, index))
        .collect();
    if tests.is_empty() || !tests.iter().all(|test| runs_as_written(test, owner, index)) {
        return None;
    }
    let baseline = current.replacen(after, before, 1);
    let context = Context::of(owner, source, changed_lines)?;
    // Other code may convert without the owner's name, which is not followed.
    if context.converts()
        && context
            .self_type()
            .is_none_or(|ty| callers::converts_unnamed(ty, index))
    {
        return None;
    }
    let instances = instances::of_versions([current, &baseline]).into_iter();
    let mut runs = instances.map(|versions| instance_run(owner, versions, &tests, &context, index));
    let mut passes = None;
    // A literal may have any number type that something else in the test asks
    // for, so a type that tells the versions apart keeps the credit.
    let apart = runs.any(|run| match run {
        Some(Run::Passes(reason)) => {
            passes.get_or_insert(reason);
            false
        }
        Some(Run::Fails) => true,
        None => false,
    });
    passes.filter(|_| !apart)
}

/// What the tests do on both versions.
enum Run {
    /// All pass on both, although the versions differ at some other input.
    Passes(InvisibilityReason),
    /// All pass on the current version, and one does not on the other.
    Fails,
}

/// [`tests_pass_on_both_versions`] for one choice of the owner's type
/// parameters.
fn instance_run(
    owner: &FunctionSummary,
    [current, baseline]: [String; 2],
    tests: &[&&TestSummary],
    context: &Context<'_>,
    index: &RustIndex,
) -> Option<Run> {
    let bodies: Vec<&str> = tests.iter().map(|test| test.body.as_str()).collect();
    let current = (current.as_str(), Program::read(&current, context, &bodies)?);
    let baseline = (
        baseline.as_str(),
        Program::read(&baseline, context, &bodies)?,
    );
    // Another file may hold a second `From`, for an argument of another type.
    let of_a_known_type = |function: &reader::Function| {
        let mut parameters = function.parameters.iter();
        parameters.all(|(_, ty)| *ty != Type::Other)
    };
    if context.converts() && !current.1.functions.first().is_some_and(of_a_known_type) {
        return None;
    }
    let mut called = false;
    let mut asserted = false;
    let mut same_values = true;
    let mut fails = false;
    for (test, body) in tests.iter().zip(bodies) {
        let imports = Imports::of(test, owner, context, index);
        let file = index.files().get(&test.file).map(|file| file.data());
        let file = file
            .as_ref()
            .zip(imports.as_ref())
            .map(|(file, imports)| (&*file.source, imports));
        let returned = |program: &Program| {
            let test = program.read_test((&test.name, body, test.start_line), file, context)?;
            Machine::passing_test(program, &test)
        };
        let (new, asserts) = returned(&current.1)?;
        called |= !new.is_empty();
        let Some((old, _)) = returned(&baseline.1) else {
            fails = true;
            continue;
        };
        asserted |= asserts && !new.is_empty();
        same_values &=
            new.len() == old.len() && new.iter().zip(&old).all(|(new, old)| new.same(old));
    }
    if fails {
        return called.then_some(Run::Fails);
    }
    // An equivalent rewrite passes every test too, and no test could tell it
    // apart: that is not a gap in these.
    if !called || !versions_differ(&current, &baseline, context) {
        return None;
    }
    if same_values {
        return Some(Run::Passes(
            InvisibilityReason::SameValueAtEveryAssertedInput,
        ));
    }
    // Tests that assert nothing reach a difference; what they lack is an
    // assertion, not another input.
    asserted.then_some(Run::Passes(InvisibilityReason::RelationalTruthUnchanged))
}

/// Whether the harness runs the test once, as its body is written, and the
/// owner's name in it means the owner.
fn runs_as_written(test: &TestSummary, owner: &FunctionSummary, index: &RustIndex) -> bool {
    let plain = test.attrs.iter().all(|attribute| {
        let attribute: String = attribute.split_whitespace().collect();
        attribute == "#[test]"
            || ["#[allow(", "#[expect(", "#[doc"]
                .iter()
                .any(|start| attribute.starts_with(start))
    });
    plain
        && !test.attrs.is_empty()
        && test.generated.is_none()
        && !owner_name_rebinds_in_test(test, owner, Some(index))
}

#[cfg(test)]
mod tests;
