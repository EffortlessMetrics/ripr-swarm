//! A plain test run on both sides of the edit (#21436, #21437).
//!
//! ```python
//! def parse_age(x):
//!     if x < 0:            # -> x < -1
//!         raise ValueError("negative")
//!     return x
//!
//! def test_parse_age():
//!     with pytest.raises(ValueError):
//!         parse_age(-1)
//! ```
//!
//! Whether that test notices the edit does not follow from its oracle: the
//! same check with `-5` passes on both sides. The rules that grade an oracle
//! by its form therefore call the test weak. Small code answers the question
//! itself. This pass runs the test, statement by statement, over the changed
//! module as it was and as it is ([`interpreter`]), and credits a check that
//! one side passes and the other fails. `witness.rs` answers the same question
//! for `==` on one function's result; this pass is asked where that one finds
//! nothing.
//!
//! On top of the values, operators, built-ins and methods of
//! `version_run.rs`, the interpreter knows the following, and reads everything
//! else as unknown, which credits nothing:
//!
//! - module functions, classes with no base whose instances hold plain
//!   attributes, `@property`, and exception classes with an empty body;
//! - assignments, `if`, `for`, `while`, `return`, `raise` and `assert`, and in
//!   the test `with pytest.raises(E)`, with or without a plain `match=`.
//!
//! What the module and the test must leave alone is what `call_chain.rs`
//! asks (#9226), read from the same facts: no workspace file reflects,
//! writes a dunder, shares the module's name or may rebind a name the run
//! used, the module names no dynamic writer, and the test has no fixture, no
//! control and no decorator but a fully read `parametrize`, each of whose
//! cases runs on its own.

mod interpreter;

use super::super::call_chain::has_dynamic_word;
use super::super::module_constants::{ModuleBindingFacts, body_bound_names, mentions_identifier};
use super::super::module_value::{
    ModuleEdit, keep_unshadowed, mentions_reflection, names_may_differ, names_stdlib_module,
    with_line_replaced,
};
use super::super::related_tests::import_source_module_matches_owner;
use super::super::source_facts::parse_module_result;
use super::super::source_utils::test_body;
use super::super::{PythonFramework, PythonOwner, PythonTest};
use interpreter::{Item, Outcome, Program, Run, TestNames, literal_text};
use rustpython_parser::ast::Mod;
use rustpython_parser::text_size::TextRange;
use std::collections::{BTreeMap, BTreeSet};

/// The sentence that names a test the edit turns: one of its checks passes on
/// one side only.
pub(in super::super) fn followed_test(
    edit: &ModuleEdit<'_>,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
) -> Option<String> {
    let old_line_text = edit.old_line_text?;
    let module_owner = owners
        .iter()
        .find(|candidate| candidate.is_module_owner() && candidate.file == edit.file)?;
    let foreign = &module_owner.foreign_writes;
    if foreign.may_replace_reader_code()
        || foreign.writes_dunder()
        || foreign.reflection_elsewhere()
        || foreign.shares_module_name()
        || foreign.names_may_differ_elsewhere()
    {
        return None;
    }
    // The cheap question first: does any test import the module at all.
    let importing: Vec<&PythonTest> = all_tests
        .iter()
        .filter(|test| {
            test.imports.iter().any(|import| {
                !names_stdlib_module(&import.source_module)
                    && import_source_module_matches_owner(import, module_owner, &test.file)
            }) && runs_alone(test, all_tests)
        })
        .collect();
    if importing.is_empty() {
        return None;
    }
    let old_source = with_line_replaced(edit.new_source, edit.line, old_line_text)?;
    let mut programs = Vec::new();
    for source in [old_source.as_str(), edit.new_source] {
        if has_dynamic_word(source) || mentions_reflection(source) || names_may_differ(source) {
            return None;
        }
        let Mod::Module(module) = parse_module_result(edit.file, source).ok()? else {
            return None;
        };
        if ModuleBindingFacts::of(source, &module.body).assigns_dunder() {
            return None;
        }
        programs.push(Program::of(source, &module.body));
    }
    let [old, new] = programs.as_slice() else {
        return None;
    };
    let entries: BTreeSet<&String> = new.entries().collect();
    let entries: Vec<&String> = old
        .entries()
        .filter(|entry| entries.contains(entry))
        .collect();
    importing.into_iter().find_map(|test| {
        let spellings: BTreeMap<String, String> = entries
            .iter()
            .flat_map(|entry| {
                spellings_of(test, module_owner, entry)
                    .into_iter()
                    .map(|spelling| (spelling, (*entry).clone()))
            })
            .collect();
        if spellings.is_empty() {
            return None;
        }
        let (range, passes_now, visited) = turned_check(test, old, new, &spellings)?;
        let untouched = visited.iter().all(|name| {
            !foreign.may_rebind(name, edit.file)
                && !test.constant_rebinding.assigns_attribute(name)
                && (spellings.contains_key(name) || !test.constant_rebinding.rebinds(name))
        });
        // The extractor has to know the check too.
        let assertion = test
            .assertions
            .iter()
            .find(|assertion| untouched && assertion.source_range == Some(range))?;
        let (passes, fails) = if passes_now {
            ("new", "old")
        } else {
            ("old", "new")
        };
        Some(format!(
            "Following `{}` step by step, `{}` passes with the {passes} line and fails with the {fails} one.",
            test.name, assertion.text
        ))
    })
}

/// Whether nothing but the test's own body and its read cases decides what
/// the test does.
fn runs_alone(test: &PythonTest, all_tests: &[PythonTest]) -> bool {
    let rebinding = &test.constant_rebinding;
    let cases_read = if test.parametrized {
        test.parametrize
            .as_ref()
            .is_some_and(|cases| !cases.dropped_expected_failures)
            && test.unsettled_indirect.is_empty()
            && test
                .decorators
                .iter()
                .all(|decorator| decorator == "pytest.mark.parametrize")
    } else {
        test.decorators.is_empty()
    };
    test.framework == PythonFramework::Pytest
        && test.name == test.qualified_name
        && test.collected_from.is_none()
        && !test.doctest_example
        && cases_read
        && test.generated_inputs.is_empty()
        && test
            .fixtures
            .iter()
            .all(|fixture| test.direct_parametrized.contains(fixture))
        && !rebinding.edited_in_diff
        && !rebinding.module_opaque
        && !rebinding.implicit_reach
        && !rebinding.header_reach
        && !rebinding.fixture_substitution
        && !rebinding.assigns_dunder_attribute()
        && super::super::test_activation::activation_control(test).is_none()
        && !mentions_identifier(&test.body_text, "__builtins__")
        && !mentions_reflection(&test.body_text)
        && !names_may_differ(&test.body_text)
        // A later definition of the same name is the one pytest runs.
        && !all_tests.iter().any(|other| {
            !std::ptr::eq(other, test)
                && other.file == test.file
                && other.qualified_name == test.qualified_name
        })
}

/// The names the test calls an entry of the module by: `from M import name`.
fn spellings_of(test: &PythonTest, module_owner: &PythonOwner, name: &str) -> Vec<String> {
    let spellings = test
        .imports
        .iter()
        .filter(|import| {
            import.imported == name
                && !names_stdlib_module(&import.source_module)
                && import_source_module_matches_owner(import, module_owner, &test.file)
        })
        .map(|import| import.alias.clone())
        .collect();
    keep_unshadowed(test, spellings)
}

/// The first check some case of the test passes on one side only, whether
/// the new side is the passing one, and every name either run used.
fn turned_check(
    test: &PythonTest,
    old: &Program,
    new: &Program,
    spellings: &BTreeMap<String, String>,
) -> Option<(TextRange, bool, BTreeSet<String>)> {
    let body = test_body(test)?;
    let bound: BTreeSet<String> = body_bound_names(&body)?.into_iter().collect();
    let rebinding = &test.constant_rebinding;
    let mut pytest_imports = test
        .imports
        .iter()
        .filter(|import| import.alias == "pytest")
        .peekable();
    let plain_pytest = pytest_imports.peek().is_some()
        && pytest_imports
            .all(|import| import.imported == "pytest" && import.source_module.is_empty());
    let builtin = |name: &str| {
        let own_name = if name == "pytest" {
            plain_pytest
        } else {
            !rebinding.module_bound.iter().any(|bound| bound == name)
                && test.imports.iter().all(|import| import.alias != name)
        };
        own_name
            && !rebinding.rebinds(name)
            && test.imports.iter().all(|import| import.imported != "*")
    };
    let names = TestNames {
        spellings,
        builtin: &builtin,
    };
    let cases = match &test.parametrize {
        Some(cases) => cases.cases.clone(),
        None => vec![BTreeMap::new()],
    };
    for case in &cases {
        // A value the interpreter cannot read leaves its name unread.
        if case.keys().any(|name| bound.contains(name)) {
            return None;
        }
        let arguments: BTreeMap<_, _> = case
            .iter()
            .filter_map(|(name, value)| Some((name.clone(), Item::Plain(literal_text(value)?))))
            .collect();
        let mut unread_or_bound = bound.clone();
        unread_or_bound.extend(case.keys().cloned());
        let mut runs = [old, new].map(|program| {
            let mut run = Run::new(program, &names);
            let outcome = run.test(&body, arguments.clone(), &unread_or_bound);
            (outcome, run)
        });
        let [(old_outcome, old_run), (new_outcome, new_run)] = &mut runs;
        let (failed, passed, passes_now) = match (&old_outcome, &new_outcome) {
            (Outcome::Failed(Some(range)), Outcome::Passed) => {
                (*range, (&*old_run, &*new_run), true)
            }
            (Outcome::Passed, Outcome::Failed(Some(range))) => {
                (*range, (&*new_run, &*old_run), false)
            }
            _ => continue,
        };
        // The passing side decided the same check at the same place.
        let (failing, passing) = passed;
        if passing.checks.get(failing.checks.len()) != Some(&failed)
            || passing.checks.get(..failing.checks.len()) != Some(failing.checks.as_slice())
        {
            continue;
        }
        let visited = failing.visited.union(&passing.visited).cloned().collect();
        return Some((failed, passes_now, visited));
    }
    None
}

#[cfg(test)]
mod tests;
