#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Whether some test of the run may notice a changed constructor argument,
//! whatever the assertion at hand reads (#20798 review).
//!
//! A separate test that calls `role_of("ann")`, or reads `self.user.role` of
//! an object its `setUp` built, fails on the edit. One such test is enough to
//! keep the credit, so any use this reader cannot follow counts as noticing.

use super::{collect_result_bindings, dedented, result_locals, result_reads};
use crate::analysis::language::is_test_file;
use crate::analysis::language::python::related_tests::owner_module_callees;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::{PythonOwner, PythonTest};
use rustpython_parser::ast::Mod;
use std::collections::BTreeSet;
use std::path::Path;

/// The members of a built object, by whether reading one can reach the
/// changed attribute.
#[derive(Default)]
pub(super) struct Members {
    pub(super) unread: Vec<String>,
    pub(super) reading: BTreeSet<String>,
}

pub(super) fn a_test_may_notice(
    members: &Members,
    owner: &PythonOwner,
    (owners, all_tests): (&[PythonOwner], &[PythonTest]),
) -> bool {
    let callers = callers_of(owner, owners);
    all_tests.iter().any(|test| {
        let texts: Vec<&str> = test_texts(test).collect();
        let uses_owner = texts
            .iter()
            .any(|text| words(text).any(|(word, _)| word == owner.name));
        let uses_caller = texts
            .iter()
            .any(|text| words(text).any(|(word, _)| callers.contains(word)));
        if !uses_owner {
            // `self.user.role` of an object another function of the file built.
            let same_module = !owner_module_callees(test, owner).is_empty();
            return uses_caller || same_module && reads_attribute(&texts, &members.reading);
        }
        uses_caller
            || reads_attribute(&texts, &members.reading)
            || texts
                .iter()
                .any(|text| !reads_results_blindly(text, test, owner, &members.unread))
    })
}

/// The test's own body, then the test-file helpers it calls and the fixtures
/// it requests.
fn test_texts(test: &PythonTest) -> impl Iterator<Item = &str> {
    std::iter::once(test.body_text.as_str())
        .chain(test.replacing_helpers.iter().map(String::as_str))
        .chain(
            test.fixture_defs
                .iter()
                .map(|fixture| fixture.body_text.as_str()),
        )
}

/// The product functions that may run the owner, directly or through others.
fn callers_of<'o>(owner: &PythonOwner, owners: &'o [PythonOwner]) -> BTreeSet<&'o str> {
    let mut callers = BTreeSet::new();
    loop {
        let more: Vec<&str> = owners
            .iter()
            .filter(|other| !other.is_module_owner() && !is_test_file(&other.file))
            .filter(|other| other.name != owner.name && !callers.contains(other.name.as_str()))
            .filter(|other| refers_to(other, |word| word == owner.name || callers.contains(word)))
            .map(|other| other.name.as_str())
            .collect();
        if more.is_empty() {
            return callers;
        }
        callers.extend(more);
    }
}

fn refers_to(function: &PythonOwner, named: impl Fn(&str) -> bool) -> bool {
    let imports = function
        .imports
        .iter()
        .chain(&function.local_import_callees);
    function
        .module_callees
        .iter()
        .chain(&function.opaque_callees)
        .chain(&function.value_refs)
        .chain(&function.alias_callees)
        .chain(&function.same_class_callees)
        .chain(&function.module_attribute_callees)
        .chain(
            function
                .local_import_callees
                .iter()
                .map(|import| &import.alias),
        )
        .map(|word| word.rsplit('.').next().unwrap_or(word))
        .any(|word| {
            named(word)
                || imports
                    .clone()
                    .any(|import| import.alias == word && named(&import.imported))
        })
}

/// Each name-like word of the text, and whether a `.` stands before it.
fn words(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let start = text.as_ptr() as usize;
    text.split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .filter(|word| !word.is_empty())
        .map(move |word| {
            let at = word.as_ptr() as usize - start;
            (word, text[..at].ends_with('.'))
        })
}

fn reads_attribute(texts: &[&str], attributes: &BTreeSet<String>) -> bool {
    texts
        .iter()
        .any(|text| words(text).any(|(word, dotted)| dotted && attributes.contains(word)))
}

/// Whether every mention of the owner in the text is a call whose result the
/// text reads through `unread` alone.
fn reads_results_blindly(
    text: &str,
    test: &PythonTest,
    owner: &PythonOwner,
    unread: &[String],
) -> bool {
    let mentions = words(text).filter(|(word, _)| *word == owner.name).count();
    if mentions == 0 {
        return true;
    }
    let Ok(Mod::Module(module)) =
        parse_module_result(Path::new("<python-test-body>"), &dedented(text))
    else {
        return false;
    };
    let callees = owner_module_callees(test, owner);
    let locals = result_locals(&module.body, &callees, unread);
    let mut bound = BTreeSet::new();
    collect_result_bindings(&module.body, &callees, &mut bound);
    let reads = result_reads(&module.body, &callees, &locals, unread);
    // Each such local adds its own store and the call it is bound to.
    bound == locals
        && reads.mentions == mentions
        && reads.calls == mentions
        && reads.results == reads.through_member + 2 * locals.len()
}
