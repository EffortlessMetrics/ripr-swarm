//! Methods a test runs on an object the changed module built for it.
//!
//! ```python
//! @lru_cache
//! async def double(x): ...
//!
//! assert double.cache_info() == (0, 0, 128, 0)
//! ```
//!
//! The test names neither `AsyncLRUCacheWrapper` nor its `_state`, but
//! `lru_cache` builds the first and `cache_info` calls the second. The same
//! holds for `Request(...).prepare()`, whose body builds a `PreparedRequest`.
//!
//! The relation is reach only: it never carries an oracle, so it never reads
//! `exposed`. It is asked only for a method no other relation reaches, and it
//! takes a test that
//!
//! - uses a top-level function or class of the owner's file, through an import
//!   of it, whose code may build the owner's class or a subclass that inherits
//!   the owner;
//! - calls a method that leads to the owner on that class by name, unless
//!   building the class already runs the owner;
//! - makes a check, and replaces no method on the way.
//!
//! Which object the call is made on is not read. That is why the finding says
//! that ripr cannot tell, and not that the test covers the line.

use super::super::{PythonOwner, PythonTest};
use super::same_class_callers::{
    chain_may_be_replaced, inherited_by_descendants, inherited_method_callers, is_dunder,
    is_method, same_class_method_callers,
};
use super::{
    HelperOwnerCallCandidate, PythonRelatedCandidate, PythonRelationKind,
    contains_any_attribute_call, sort_candidates, test_references_owner_class, top_level_function,
};
use std::collections::{BTreeMap, BTreeSet};

/// Most calls followed from a function or class to the one that builds the
/// object, and most of them kept.
const MAX_BUILDER_DEPTH: usize = 4;
const MAX_BUILDERS: usize = 32;

pub(super) fn built_object_candidates<'a>(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
) -> Vec<HelperOwnerCallCandidate<'a>> {
    if !is_method(owner)
        || owner.class_path.is_empty()
        || owner.class_path.contains('.')
        || is_dunder(&owner.name)
    {
        return Vec::new();
    }
    let mut own: Vec<PythonOwner> = same_class_method_callers(owner, owners)
        .into_iter()
        .cloned()
        .collect();
    own.extend(inherited_method_callers(owner, owners));
    let mut classes = vec![(owner.clone(), own)];
    classes.extend(inherited_by_descendants(owner, owners));
    let calls = calls_by_name(owner, owners);
    let mut found: Vec<HelperOwnerCallCandidate<'a>> = Vec::new();
    for (inherited, callers) in &classes {
        let builders = builders_of(&inherited.class_path, &calls);
        if builders.is_empty() {
            continue;
        }
        for test in all_tests {
            if test.assertions.is_empty()
                || found
                    .iter()
                    .any(|seen| std::ptr::eq(seen.candidate.test, test))
                || !builders
                    .iter()
                    .any(|builder| test_references_owner_class(test, owner, builder))
                || test
                    .decorators
                    .iter()
                    .any(|decorator| decorator.contains("patch"))
            {
                continue;
            }
            let entry = callers.iter().chain([inherited]).find(|entry| {
                (entry.name == "__init__"
                    || !is_dunder(&entry.name)
                        && contains_any_attribute_call(&test.body_text, &entry.name))
                    && !chain_may_be_replaced(test, inherited, entry, owners, callers)
            });
            let Some(entry) = entry else {
                continue;
            };
            found.push(HelperOwnerCallCandidate {
                candidate: PythonRelatedCandidate {
                    test,
                    relation: if super::super::test_activation::activation_control(test).is_some() {
                        PythonRelationKind::ActivationLimited
                    } else {
                        PythonRelationKind::HelperOwnerCall
                    },
                    forwarder: None,
                },
                caller: entry.qualified_name.clone(),
                via: Vec::new(),
                cross_module: false,
                import_time: false,
            });
        }
    }
    sort_candidates(&mut found);
    found
}

/// For each top-level function and class of the owner's file, the bare names
/// its code calls. The methods of a class count as the class's code.
fn calls_by_name<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> BTreeMap<&'o str, BTreeSet<&'o str>> {
    let mut calls: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for other in owners.iter().filter(|other| other.file == owner.file) {
        let name = if top_level_function(other) {
            other.name.as_str()
        } else if is_method(other) && !other.class_path.contains('.') {
            other.class_path.as_str()
        } else {
            continue;
        };
        calls
            .entry(name)
            .or_default()
            .extend(other.module_callees.iter().map(String::as_str));
    }
    calls
}

/// The names whose code may build `class`, itself left out.
fn builders_of<'o>(class: &str, calls: &BTreeMap<&'o str, BTreeSet<&'o str>>) -> BTreeSet<&'o str> {
    let mut builders: BTreeSet<&str> = BTreeSet::new();
    let mut frontier: Vec<&str> = vec![class];
    for _ in 0..MAX_BUILDER_DEPTH {
        let hop: Vec<&'o str> = calls
            .iter()
            .filter(|(name, called)| {
                **name != class
                    && !builders.contains(**name)
                    && frontier.iter().any(|callee| called.contains(callee))
            })
            .map(|(name, _)| *name)
            .take(MAX_BUILDERS.saturating_sub(builders.len()))
            .collect();
        if hop.is_empty() {
            break;
        }
        builders.extend(&hop);
        frontier = hop;
    }
    builders
}
