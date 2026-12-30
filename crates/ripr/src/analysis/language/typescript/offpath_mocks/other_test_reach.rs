//! Whether test files outside the related set still load the owner (#21299,
//! #22201).
//!
//! Rule 13b (`ts_unread_ref_write`) and rule 13 (`ts_unread_returned_member`)
//! ask this only when they would otherwise lower credit. Rule 13 requires an
//! intermediary file on the path to name the unread returned member.

use super::super::types::{TypeScriptRelatedCandidate, TypeScriptTest};
use super::{
    ModuleGraphInputs, module_loaded_by_other_tests, module_loaded_by_other_tests_naming_members,
};
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Test files that hold a related oracle assertion on the owner.
pub(crate) fn oracle_test_files(related: &[TypeScriptRelatedCandidate<'_>]) -> HashSet<PathBuf> {
    related
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .map(|candidate| candidate.test.file.clone())
        .collect()
}

/// Defers [`module_loaded_by_other_tests`] until the closure runs.
pub(crate) fn lazy_module_loaded_by_other_tests<'a>(
    owner_module: String,
    owner_name: String,
    is_method: bool,
    all_tests: &'a [TypeScriptTest],
    read_files: HashSet<PathBuf>,
    module_graph: &'a ModuleGraphInputs<'a>,
) -> Rc<dyn Fn() -> bool + 'a> {
    let answer = OnceCell::new();
    Rc::new(move || {
        *answer.get_or_init(|| {
            let read: HashSet<&Path> = read_files.iter().map(PathBuf::as_path).collect();
            module_loaded_by_other_tests(
                (&owner_module, &owner_name),
                is_method,
                all_tests,
                &read,
                module_graph,
            )
        })
    })
}

/// Defers [`module_loaded_by_other_tests_naming_members`] until the closure runs.
pub(crate) fn lazy_other_test_names_members_on_path<'a>(
    owner_module: String,
    owner_name: String,
    is_method: bool,
    all_tests: &'a [TypeScriptTest],
    read_files: HashSet<PathBuf>,
    module_graph: &'a ModuleGraphInputs<'a>,
) -> Rc<dyn Fn(&BTreeSet<String>) -> bool + 'a> {
    Rc::new(move |member_keys| {
        if member_keys.is_empty() {
            return false;
        }
        let read: HashSet<&Path> = read_files.iter().map(PathBuf::as_path).collect();
        let keys: HashSet<&str> = member_keys.iter().map(String::as_str).collect();
        module_loaded_by_other_tests_naming_members(
            (&owner_module, &owner_name),
            is_method,
            all_tests,
            &read,
            module_graph,
            &keys,
        )
    })
}