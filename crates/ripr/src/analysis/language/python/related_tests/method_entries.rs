//! Methods as the way into a changed helper (#23362).
//!
//! A helper that no test calls itself is often called by a class method:
//! `Store.prune` imports `keep_latest` from another module and calls it, or
//! `Store.prune` calls `self._sweep`, which does. The caller walk
//! (`module_function_caller_chain`) follows functions across a module boundary
//! and the methods of the helper's own file that call it, because a test's bare
//! `prune(` is not shown to reach a method of another module (review of
//! #13890).
//!
//! These callers are read apart, and the proof stands on the test: it must
//! call the method on a receiver bound to its class (`Store().prune(`, a local,
//! a setup or fixture instance), under the rules of
//! [`super::same_class_callers::test_calls_method_entry`]. The relation is
//! the reach-only one of every caller, so it never carries an oracle. A test
//! another caller already relates keeps that caller.

use super::same_class_callers::same_class_method_callers;
use super::{
    CallScope, CallerScan, HelperCaller, HelperOwnerCallCandidate, MAX_CROSS_MODULE_CALLERS,
    MAX_HELPER_CALLERS, calls_in_own_scope, calls_owner_from_other_module,
    calls_the_imported_helper_in_own_scope, calls_through_local_alias,
    helper_owner_is_unique_top_level_function, push_candidates_from_callers,
};
use crate::analysis::language::python::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;

fn is_method(owner: &PythonOwner) -> bool {
    matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) && !owner.class_path.is_empty()
}

/// Methods of other modules that call the owner through an exact binding of it
/// or of its module. Empty unless the owner is a unique top-level function of
/// its file.
pub(super) fn other_module_methods<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> Vec<&'o PythonOwner> {
    if !helper_owner_is_unique_top_level_function(owner, owners) {
        return Vec::new();
    }
    owners
        .iter()
        .filter(|caller| {
            is_method(caller)
                && calls_owner_from_other_module(caller, owner, owners)
                && calls_the_imported_helper_in_own_scope(caller, owner, owners)
        })
        .collect()
}

/// The methods that lead to `owner` and that `callers`, the walk over
/// functions, does not hold: the methods of another module that call it or call
/// a followed function of their file, then the methods of the same class that
/// reach any of these through `self.`. Bounded like that walk; more than
/// [`MAX_CROSS_MODULE_CALLERS`] direct ones are not followed.
pub(super) fn method_entries<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
    callers: &[HelperCaller<'o>],
) -> Vec<HelperCaller<'o>> {
    let mut entries: Vec<HelperCaller<'o>> = Vec::new();
    let add = |entries: &mut Vec<HelperCaller<'o>>, entry: HelperCaller<'o>| {
        if entries.len() < MAX_HELPER_CALLERS
            && !entries
                .iter()
                .chain(callers)
                .any(|(seen, _, _)| std::ptr::eq(*seen, entry.0))
        {
            entries.push(entry);
        }
    };
    let direct = other_module_methods(owner, owners);
    if direct.len() <= MAX_CROSS_MODULE_CALLERS {
        for method in direct {
            add(&mut entries, (method, true, Vec::new()));
        }
    }
    for (function, crossed, via) in callers {
        if !crossed || !helper_owner_is_unique_top_level_function(function, owners) {
            continue;
        }
        for method in owners.iter().filter(|method| {
            method.file == function.file
                && is_method(method)
                && (method.module_callees.contains(&function.name)
                    && calls_in_own_scope(
                        method,
                        Some(function),
                        &function.name,
                        CallScope::Textual,
                    )
                    || calls_through_local_alias(method, &function.name))
        }) {
            add(&mut entries, (method, true, through(function, via)));
        }
    }
    let direct: Vec<HelperCaller<'o>> = callers
        .iter()
        .filter(|(caller, _, _)| is_method(caller))
        .chain(&entries)
        .cloned()
        .collect();
    for (method, crossed, via) in direct {
        for outer in same_class_method_callers(method, owners) {
            add(&mut entries, (outer, crossed, through(method, &via)));
        }
    }
    entries
}

/// The path to the owner from a caller of `callee`, in call order.
fn through(callee: &PythonOwner, via: &[String]) -> Vec<String> {
    std::iter::once(callee.name.clone())
        .chain(via.iter().cloned())
        .collect()
}

/// The tests that call one of `methods` on a receiver of its class, without
/// those `related` already holds.
pub(super) fn candidates<'a>(
    owner: &PythonOwner,
    methods: Vec<HelperCaller<'_>>,
    all_tests: &'a [PythonTest],
    owners: &[PythonOwner],
    related: &[HelperOwnerCallCandidate<'a>],
) -> Vec<HelperOwnerCallCandidate<'a>> {
    if methods.is_empty() {
        return Vec::new();
    }
    let scan = CallerScan {
        bound_methods_only: true,
        seen: related
            .iter()
            .map(|helper| {
                let test = helper.candidate.test;
                (test.file.as_path(), test.qualified_name.as_str())
            })
            .collect(),
        ..CallerScan::default()
    };
    push_candidates_from_callers(owner, methods, all_tests, true, owners, scan).found
}
