//! Tests that reach a nested class's method through its enclosing class
//! (#20581).
//!
//! The routes are the owner's `nested_class_entries` facts
//! (`same_class_callees/nested_class.rs`). A test relates when it runs an
//! entry on the enclosing class: it constructs the class for an `__init__`
//! entry, or calls the entry method on a receiver bound to the class, with
//! the receiver rules of the same-class route. The relation is the weak
//! `helper_owner_call`: reach only, never an oracle.
//!
//! A test that may replace a name on the route (a patch writer or a mock
//! import beside the name, an assignment to it, a patch decorator) relates
//! nothing.

use super::super::super::same_class_callees::nested_class::NestedClassEntry;
use super::super::super::{PythonOwner, PythonTest};
use super::super::{
    HelperOwnerCallCandidate, PythonRelatedCandidate, PythonRelationKind,
    literal_owner_instance_fixture, owner_class_locals,
};
use super::{
    NameBindings, contains_word, dotted_name, has_patch_writer, is_method, parsed_replaces_name,
    writes_into_class,
};
use rustpython_parser::ast::{Expr, Stmt};
use std::collections::BTreeMap;

type ParsedTestScope = (Vec<String>, Vec<Stmt>);

/// The weak candidates for `owner` through its nested-class entries, for the
/// tests `related` does not hold yet. The first entry to reach a test wins.
pub(in super::super) fn nested_class_candidates<'a>(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    related: &[HelperOwnerCallCandidate<'a>],
) -> Vec<HelperOwnerCallCandidate<'a>> {
    let mut found: Vec<HelperOwnerCallCandidate<'a>> = Vec::new();
    let mut scopes: BTreeMap<*const PythonTest, Option<ParsedTestScope>> = BTreeMap::new();
    for entry in &owner.class_facts.nested_class_entries {
        let Some(caller) = entry_caller(owner, owners, entry) else {
            continue;
        };
        for test in all_tests {
            let scope = scopes.entry(test as *const _).or_insert_with(|| {
                super::super::super::sink_alignment::parse_test_function_scope(&test.body_text)
            });
            if related
                .iter()
                .chain(&found)
                .any(|seen| std::ptr::eq(seen.candidate.test, test))
                || !runs_entry_scoped(test, scope.as_ref(), &caller)
                || may_replace_route(test, owner, entry)
            {
                continue;
            }
            found.push(HelperOwnerCallCandidate {
                candidate: PythonRelatedCandidate {
                    test,
                    relation: if super::super::super::test_activation::activation_control(test)
                        .is_some()
                    {
                        PythonRelationKind::ActivationLimited
                    } else {
                        PythonRelationKind::HelperOwnerCall
                    },
                    forwarder: None,
                },
                caller: caller.qualified_name.clone(),
                via: entry.via.clone(),
                cross_module: false,
                import_time: false,
            });
        }
    }
    // One test that certainly runs shows the reach. A skipped-if test beside
    // it adds nothing here, and would raise its own limit over the finding.
    let runs = |found: &HelperOwnerCallCandidate<'_>| {
        found.candidate.relation == PythonRelationKind::HelperOwnerCall
    };
    if found.iter().any(runs) {
        found.retain(runs);
    }
    found
}

/// The entry as an owner of the enclosing class. An inherited method has no
/// owner under that class, so a method the class does define stands in: the
/// receiver rules read its file, class and name only.
fn entry_caller(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    entry: &NestedClassEntry,
) -> Option<PythonOwner> {
    let mut caller = owners
        .iter()
        .find(|other| {
            other.file == owner.file && other.class_path == entry.class && is_method(other)
        })?
        .clone();
    caller.name.clone_from(&entry.method);
    caller.qualified_name = format!("{}.{}", entry.class, entry.method);
    Some(caller)
}

fn runs_entry_scoped(
    test: &PythonTest,
    scope: Option<&ParsedTestScope>,
    caller: &PythonOwner,
) -> bool {
    if !test.body_text.contains(caller.class_path.as_str())
        && test.setup_receivers.is_empty()
        && test.fixtures.is_empty()
        && !test
            .imports
            .iter()
            .any(|import| import.imported == caller.class_path && import.alias != import.imported)
    {
        return false;
    }
    if caller.name == "__init__" {
        constructs_class_of_scoped(test, caller, scope)
    } else {
        super::calls_caller_on_class_bound_receiver_scoped(test, caller, caller, scope)
    }
}

/// Whether the test builds an instance of the caller's class: in its body,
/// in a setup hook of its class, or through a literal instance fixture.
fn constructs_class_of_scoped(
    test: &PythonTest,
    caller: &PythonOwner,
    scope: Option<&ParsedTestScope>,
) -> bool {
    let class = caller.class_path.as_str();
    let mut spellings = owner_class_locals(test, caller, class);
    if spellings.is_empty() {
        return false;
    }
    if test
        .setup_receivers
        .iter()
        .any(|receiver| spellings.contains(&receiver.callee))
        || test
            .fixtures
            .iter()
            .any(|fixture| literal_owner_instance_fixture(test, caller, fixture))
    {
        return true;
    }
    let parsed_scope;
    let scope_ref: &(Vec<String>, Vec<Stmt>) = match scope {
        Some(pair) => pair,
        None => {
            let Some(parsed) =
                super::super::super::sink_alignment::parse_test_function_scope(&test.body_text)
            else {
                return false;
            };
            parsed_scope = parsed;
            &parsed_scope
        }
    };
    let (parameters, statements) = (&scope_ref.0, &scope_ref.1);
    spellings.retain(|spelling| {
        let root = spelling.split('.').next().unwrap_or_default();
        !parameters.iter().any(|parameter| parameter == root)
            && !NameBindings::read(statements, root, &[]).other
    });
    let mut constructs = false;
    super::super::super::module_callees::own_scope_expressions(statements, &mut |expr| {
        constructs |= matches!(expr, Expr::Call(call)
            if dotted_name(&call.func).is_some_and(|name| spellings.contains(&name)));
    });
    constructs
}

/// Whether the test may run something else in place of a name on the route:
/// the owner, a method between it and the entry, either class, or the entry.
fn may_replace_route(test: &PythonTest, owner: &PythonOwner, entry: &NestedClassEntry) -> bool {
    if test
        .decorators
        .iter()
        .any(|decorator| decorator.contains("patch"))
    {
        return true;
    }
    let body = test.body_text.as_str();
    let nested = owner.class_path.rsplit('.').next().unwrap_or_default();
    let mut names: Vec<&str> = entry.route_names().collect();
    names.extend([nested, owner.name.as_str(), entry.method.as_str()]);
    if names.iter().any(|name| parsed_replaces_name(body, name)) {
        return true;
    }
    let mock_import = test.imports.iter().any(|import| {
        [&import.imported, &import.alias, &import.source_module]
            .iter()
            .any(|name| {
                let lower = name.to_ascii_lowercase();
                lower.contains("patch") || lower.contains("mock")
            })
    });
    (mock_import || has_patch_writer(body))
        && (writes_into_class(body, &entry.class)
            || writes_into_class(body, nested)
            || names
                .iter()
                .any(|name| *name != "__init__" && contains_word(body, name)))
}

#[cfg(test)]
mod tests;
