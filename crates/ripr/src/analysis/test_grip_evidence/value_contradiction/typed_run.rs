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
//! the type Rust gives them, booleans, strings, records, tuples, arrays,
//! `Option` and `Result`. When every test that names the owner is evaluated
//! to its end and passes on both versions, no test tells them apart.
//!
//! Everything a run could do that the sources do not decide gives no answer: a
//! function outside the owner's module, a method beyond a short list, another
//! macro, a mutable reference, an attribute, a closure that assigns, a `collect`
//! into anything but a list or a text, and an input where the
//! arithmetic leaves its type or anything else panics. The reading only
//! withholds credit, so no answer keeps the reading of the test as it was.

mod closures;
mod context;
mod grid;
mod imports;
mod lists;
mod machine;
mod reader;
mod texts;
mod values;

use super::{InvisibilityReason, Value, code_name_tokens, owner_name_rebinds_in_test};
use crate::analysis::RustIndex;
use crate::analysis::facts::{FunctionSummary, TestSummary};
use context::Context;
use grid::separation_grid;
use imports::Imports;
use lists::example_lists;
use machine::Machine;
use ra_ap_syntax::AstNode;
use reader::{Program, Type};
use texts::example_texts;
use values::Data;

/// The parameters and record parameters' fields whose values are varied to
/// find a call that tells the versions apart.
const MAX_INPUTS: usize = 4;

/// Tried beside the grid: a remainder, a shift or a cast may differ only below
/// zero or above a signed byte.
const SIGN_AND_WIDTH: [i128; 2] = [-1, 200];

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
        .collect();
    if tests.is_empty() || !tests.iter().all(|test| runs_as_written(test, owner, index)) {
        return None;
    }
    let baseline = current.replacen(after, before, 1);
    let context = Context::of(owner, source, changed_lines)?;
    let bodies: Vec<&str> = tests.iter().map(|test| test.body.as_str()).collect();
    let current = (current, Program::read(current, &context, &bodies)?);
    let baseline = (
        baseline.as_str(),
        Program::read(&baseline, &context, &bodies)?,
    );
    let mut called = false;
    let mut asserted = false;
    let mut same_values = true;
    for (test, body) in tests.iter().zip(bodies) {
        let imports = Imports::of(test, owner, &context, index);
        let file = index.files().get(&test.file).map(|file| file.data());
        let file = file
            .as_ref()
            .zip(imports.as_ref())
            .map(|(file, imports)| (&*file.source, imports));
        let returned = |program: &Program| {
            let test = program.read_test((&test.name, body), file, &context)?;
            Machine::passing_test(program, &test)
        };
        let ((new, asserts), (old, _)) = (returned(&current.1)?, returned(&baseline.1)?);
        called |= !new.is_empty();
        asserted |= asserts && !new.is_empty();
        same_values &=
            new.len() == old.len() && new.iter().zip(&old).all(|(new, old)| new.same(old));
    }
    // An equivalent rewrite passes every test too, and no test could tell it
    // apart: that is not a gap in these.
    if !called || !versions_differ(&current, &baseline, &context) {
        return None;
    }
    if same_values {
        return Some(InvisibilityReason::SameValueAtEveryAssertedInput);
    }
    // Tests that assert nothing reach a difference; what they lack is an
    // assertion, not another input.
    asserted.then_some(InvisibilityReason::RelationalTruthUnchanged)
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

/// What one input of the owner can hold.
enum Input {
    Integer,
    Bool,
    Text,
    /// One of these lists.
    List(Vec<Data>),
}

/// Whether the two versions return different values at some input.
fn versions_differ(
    (current_text, current): &(&str, Program),
    (baseline_text, baseline): &(&str, Program),
    context: &Context<'_>,
) -> bool {
    let differ = || {
        let parameters = &current.functions.first()?.parameters;
        let types = parameters.iter().map(|(_, ty)| ty);
        let zeros = types
            .clone()
            .map(|ty| example(ty, context, false, MAX_INPUTS))
            .collect::<Option<Vec<Data>>>()?;
        let mut inputs = Vec::new();
        let mut integers = separation_grid(1, current_text, baseline_text);
        integers.extend(SIGN_AND_WIDTH);
        for (ty, zero) in types.zip(&zeros) {
            match ty {
                Type::List(part) => {
                    let spelled = spelled_parts(part, &integers, [current_text, baseline_text]);
                    inputs.push(Input::List(example_lists(part, &spelled)));
                }
                _ => collect_inputs(zero, &mut inputs),
            }
        }
        if inputs.len() > MAX_INPUTS {
            return None;
        }
        let mut integers = separation_grid(inputs.len(), current_text, baseline_text);
        integers.extend(SIGN_AND_WIDTH);
        let texts = example_texts(inputs.len(), [current_text, baseline_text]);
        let sizes: Vec<usize> = inputs
            .iter()
            .map(|input| match input {
                Input::Integer => integers.len(),
                Input::Bool => 2,
                Input::Text => texts.len(),
                Input::List(lists) => lists.len(),
            })
            .collect();
        for mut call in 0..sizes.iter().product::<usize>() {
            let mut chosen = Vec::new();
            for size in &sizes {
                chosen.push(call % size);
                call /= size;
            }
            let mut chosen = chosen.into_iter();
            let mut arguments = zeros.clone();
            let mut lists = inputs.iter().filter_map(|input| match input {
                Input::List(lists) => Some(lists),
                _ => None,
            });
            for (argument, (_, ty)) in arguments.iter_mut().zip(parameters) {
                if matches!(ty, Type::List(_)) {
                    *argument = lists.next()?.get(chosen.next()?)?.clone();
                    continue;
                }
                fill(argument, (&integers, &texts), &mut chosen)?;
            }
            let new = Machine::owner_at(current, arguments.clone());
            let old = Machine::owner_at(baseline, arguments);
            if let (Some(new), Some(old)) = (new, old)
                && !new.same(&old)
            {
                return Some(());
            }
        }
        None
    };
    differ().is_some()
}

/// The integers that fit the type, or the texts, that the versions spell.
fn spelled_parts(part: &Type, integers: &[i128], versions: [&str; 2]) -> Vec<Data> {
    match part {
        Type::Int(ty) => {
            let fitting = integers.iter().filter(|value| ty.holds(**value));
            fitting.map(|value| Data::Int(*value, Some(*ty))).collect()
        }
        Type::Text => {
            let texts = example_texts(1, versions).into_iter();
            texts.map(Data::Text).collect()
        }
        _ => Vec::new(),
    }
}

/// A value of the type, with zero, `false` and `""` for its inputs: what
/// `Default` gives when every record in it derives the trait, as `derived`
/// asks.
fn example(ty: &Type, context: &Context<'_>, derived: bool, depth: usize) -> Option<Data> {
    let depth = depth.checked_sub(1)?;
    Some(match ty {
        Type::Int(ty) => Data::Int(0, Some(*ty)),
        Type::Bool => Data::Bool(false),
        Type::Text => Data::Text(String::new()),
        Type::Record(name) => {
            let record = context
                .record(name)
                .filter(|record| !derived || record.derives_default())?;
            let fields = record.fields().iter().map(|(field, ty)| {
                let value = match reader::declared(ty, None, context)? {
                    Type::Other => empty(&ty.syntax().text().to_string())?,
                    ty => example(&ty, context, derived, depth)?,
                };
                Some((field.clone(), value))
            });
            Data::Record(record.shape(), fields.collect::<Option<_>>()?)
        }
        Type::List(_) => Data::Array(Vec::new()),
        Type::Other => return None,
    })
}

/// `vec![]` and `None`, for a field that no input fills.
fn empty(ty: &str) -> Option<Data> {
    if ty.starts_with("Vec<") {
        return Some(Data::Array(Vec::new()));
    }
    ty.starts_with("Option<")
        .then_some(Data::Variant("None", None))
}

fn collect_inputs(value: &Data, inputs: &mut Vec<Input>) {
    match value {
        Data::Int(..) => inputs.push(Input::Integer),
        Data::Bool(_) => inputs.push(Input::Bool),
        Data::Text(_) => inputs.push(Input::Text),
        Data::Record(_, fields) => {
            for (_, field) in fields {
                collect_inputs(field, inputs);
            }
        }
        _ => {}
    }
}

/// Puts the chosen values into `value`, in the order of [`collect_inputs`].
fn fill(
    value: &mut Data,
    (integers, texts): (&[i128], &[String]),
    chosen: &mut std::vec::IntoIter<usize>,
) -> Option<()> {
    match value {
        Data::Int(number, _) => *number = *integers.get(chosen.next()?)?,
        Data::Bool(truth) => *truth = chosen.next()? == 1,
        Data::Text(text) => *text = texts.get(chosen.next()?)?.clone(),
        Data::Record(_, fields) => {
            for (_, field) in fields {
                fill(field, (integers, texts), chosen)?;
            }
        }
        _ => {}
    }
    Some(())
}

#[cfg(test)]
mod tests;
