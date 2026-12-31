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
//! A test's own helpers, the plain functions of its file and the plain methods
//! of its class, are followed too, with the checks they hold (#21506).
//!
//! A test whose file the same diff changes is followed as it stands now, and
//! counts only when it passes with the new line and fails with the old one.
//!
//! The module, the test's file and the `conftest.py` files over it must leave
//! the names the run used alone: the module names nothing that writes a
//! namespace, no workspace file assigns an attribute of such a name, and the
//! test has no fixture, no control, no setup around it and no decorator but a
//! fully read `parametrize`, each of whose cases runs on its own.

mod helpers;
mod interpreter;

use super::super::module_constants::{ModuleBindingFacts, body_bound_names, mentions_identifier};
use super::super::module_value::{
    ModuleEdit, keep_unshadowed, mentions_reflection, names_may_differ, names_stdlib_module,
    with_line_replaced,
};
use super::super::related_tests::import_source_module_matches_owner;
use super::super::source_facts::parse_module_result;
use super::super::source_utils::test_body;
use super::super::{PythonFramework, PythonOwner, PythonTest};
use helpers::test_helpers;
use interpreter::{CheckPlace, Item, Outcome, Program, Run, TestHelper, TestNames, literal_text};
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};

/// Words with which a module can change its own functions and classes without
/// an assignment the interpreter sees.
const NAMESPACE_WRITERS: [&str; 20] = [
    "setattr",
    "delattr",
    "globals",
    "vars",
    "locals",
    "exec",
    "eval",
    "modules",
    "reload",
    "_getframe",
    "currentframe",
    "f_globals",
    "__globals__",
    "__dict__",
    "__code__",
    "__defaults__",
    "__builtins__",
    "get_objects",
    "get_referrers",
    "get_referents",
];

/// Attributes whose assignment changes what a function or an object does
/// under its own name.
const OBJECT_SLOTS: [&str; 9] = [
    "__code__",
    "__defaults__",
    "__kwdefaults__",
    "__class__",
    "__bases__",
    "__init__",
    "__new__",
    "__setattr__",
    "__getattribute__",
];

/// Whether a `conftest.py` over the test names `name` beside a way to write a
/// namespace (`setattr(ages, "parse_age", fake)`).
fn conftest_writes(test: &PythonTest, name: &str) -> bool {
    test.constant_rebinding.conftests.iter().any(|text| {
        mentions_identifier(text, name)
            && NAMESPACE_WRITERS
                .iter()
                .chain(&["patch", "monkeypatch"])
                .any(|word| mentions_identifier(text, word))
    })
}

/// A test the edit turns, and the sentence that says so.
pub(in super::super) struct FollowedTest<'a> {
    pub(in super::super) test: &'a PythonTest,
    pub(in super::super) sentence: String,
}

/// The first `asked` test that the edit turns: one of its checks passes on one
/// side only.
pub(in super::super) fn followed_test<'a>(
    edit: &ModuleEdit<'_>,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    asked: &dyn Fn(&PythonTest) -> bool,
) -> Option<FollowedTest<'a>> {
    let old_line_text = edit.old_line_text?;
    let module_owner = owners
        .iter()
        .find(|candidate| candidate.is_module_owner() && candidate.file == edit.file)?;
    let foreign = &module_owner.foreign_writes;
    if foreign.names_may_differ_elsewhere()
        || OBJECT_SLOTS.iter().any(|slot| foreign.assigns_named(slot))
    {
        return None;
    }
    // The cheap question first: does any test import the module at all.
    let importing: Vec<&'a PythonTest> = all_tests
        .iter()
        .filter(|test| {
            asked(test)
                && test.imports.iter().any(|import| {
                    !names_stdlib_module(&import.source_module)
                        && import_source_module_matches_owner(import, module_owner, &test.file)
                })
                && runs_alone(test, all_tests)
        })
        .collect();
    if importing.is_empty() {
        return None;
    }
    let old_source = with_line_replaced(edit.new_source, edit.line, old_line_text)?;
    let mut programs = Vec::new();
    for source in [old_source.as_str(), edit.new_source] {
        if names_may_differ(source)
            || NAMESPACE_WRITERS
                .iter()
                .any(|word| mentions_identifier(source, word))
        {
            return None;
        }
        let Mod::Module(module) = parse_module_result(edit.file, source).ok()? else {
            return None;
        };
        if ModuleBindingFacts::of(source, &module.body).assigns_dunder()
            || module.body.iter().any(stores_through_a_call)
        {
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
        if imports_two_copies(test, module_owner) {
            return None;
        }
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
        let helpers = test_helpers(test);
        let ((helper, range), passes_now, visited) =
            turned_check(test, old, new, &spellings, &helpers)?;
        let untouched = visited.iter().all(|name| {
            !foreign.assigns_named(name)
                && !conftest_writes(test, name)
                && !test.constant_rebinding.altered_helpers.contains(name)
                && !test.constant_rebinding.assigns_attribute(name)
                && (spellings.contains_key(name) || !test.constant_rebinding.rebinds(name))
        });
        if !untouched {
            return None;
        }
        // A test changed beside the code counts as it stands now: it has to
        // pass with the new line, and the old one has to fail it.
        if test.constant_rebinding.edited_in_diff && !passes_now {
            return None;
        }
        let check = match helper {
            Some(place) => {
                let helper = helpers.get(place)?;
                let text = helper
                    .source
                    .get(usize::from(range.start())..usize::from(range.end()))?;
                let words: Vec<&str> = text.split_whitespace().collect();
                format!("`{}` in `{}`", words.join(" "), helper.name)
            }
            // The extractor has to know the check too.
            None => {
                let assertion = test
                    .assertions
                    .iter()
                    .find(|assertion| assertion.source_range == Some(range))?;
                format!("`{}`", assertion.text)
            }
        };
        let (passes, fails) = if passes_now {
            ("new", "old")
        } else {
            ("old", "new")
        };
        Some(FollowedTest {
            test,
            sentence: format!(
                "Following `{}` step by step, {check} passes with the {passes} line and fails with the {fails} one.",
                test.name
            ),
        })
    })
}

/// Whether a statement of the module stores into what a call returns
/// (`getattr(render, name)["_pad"] = fake`), which may be the namespace.
fn stores_through_a_call(statement: &Stmt) -> bool {
    let Stmt::Assign(assign) = statement else {
        return false;
    };
    assign.targets.iter().any(|target| {
        let mut at = target;
        loop {
            at = match at {
                Expr::Subscript(inner) => inner.value.as_ref(),
                Expr::Attribute(inner) => inner.value.as_ref(),
                other => return matches!(other, Expr::Call(_)),
            };
        }
    })
}

/// Whether the test imports the module by two paths (`app.ages` and
/// `src.app.ages`): Python then runs the file twice, and a class of one copy
/// is not the class of the other.
fn imports_two_copies(test: &PythonTest, module_owner: &PythonOwner) -> bool {
    let paths: BTreeSet<&str> = test
        .imports
        .iter()
        .filter(|import| import_source_module_matches_owner(import, module_owner, &test.file))
        .map(|import| import.source_module.as_str())
        .collect();
    paths.iter().any(|path| {
        paths.iter().any(|other| {
            other
                .strip_suffix(path)
                .is_some_and(|package| package.ends_with('.'))
        })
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
    (takes_self(test)
        || (test.framework == PythonFramework::Pytest && test.name == test.qualified_name))
        && test.collected_from.is_none()
        && !test.doctest_example
        // A runner without the right plugin or base never runs the body.
        && !test.body_text.contains(&format!("async def {}", test.name))
        && cases_read
        && test.generated_inputs.is_empty()
        && test
            .fixtures
            .iter()
            .all(|fixture| test.direct_parametrized.contains(fixture))
        && !rebinding.module_opaque
        // Not `implicit_reach`: a helper runs only where the run meets it.
        && !rebinding.setup_reach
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

/// Whether the test is a `self` method of a class of its module.
fn takes_self(test: &PythonTest) -> bool {
    let one_class = test
        .qualified_name
        .strip_suffix(test.name.as_str())
        .and_then(|class| class.strip_suffix('.'))
        .is_some_and(|class| !class.contains('.') && !test.constant_rebinding.rebinds(class));
    let written = format!("def {}(self", test.name);
    one_class
        && test
            .body_text
            .match_indices(&written)
            .any(|(at, _)| test.body_text[at + written.len()..].starts_with([')', ',']))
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
    helpers: &[TestHelper],
) -> Option<(CheckPlace, bool, BTreeSet<String>)> {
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
        helpers,
        unittest: test.framework == PythonFramework::Unittest,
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
        let mut arguments: BTreeMap<_, _> = case
            .iter()
            .filter_map(|(name, value)| Some((name.clone(), Item::Plain(literal_text(value)?))))
            .collect();
        if test.name != test.qualified_name {
            if bound.contains("self") {
                return None;
            }
            arguments.insert("self".to_string(), Item::TestCase);
        }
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
