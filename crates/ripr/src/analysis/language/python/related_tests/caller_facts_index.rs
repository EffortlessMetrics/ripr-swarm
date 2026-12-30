//! Per-run caller facts for Python helper and cross-module reach (#20759).
//!
//! Built once per diff run and shared across every changed line of every owner
//! so cross-module caller caps and same-module caller walks do not rescan the
//! whole workspace per probe.

use super::super::PythonOwner;
use super::{
    OwnerKey, calls_owner_through_local_import, cross_module_attribute_binding,
    cross_module_owner_binding, owner_key, top_level_function,
};
use crate::domain::OwnerKind;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[cfg(test)]
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    pub(in crate::analysis::language::python) static CROSS_MODULE_CALLER_PROBE_STEPS: Cell<usize> =
        const { Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    pub(in crate::analysis::language::python) static INDEX_BUILD_OWNER_TOUCHES: Cell<usize> =
        const { Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    pub(in crate::analysis::language::python) static CROSS_MODULE_RESOLVE_OWNER_SCANS: Cell<usize> =
        const { Cell::new(0) };
}

/// Workspace caller facts indexed once per owner slice.
pub(crate) struct PythonCallerFactsIndex<'o> {
    owners: &'o [PythonOwner],
    owner_key_to_position: HashMap<OwnerKey, usize>,
    unique_top_level: Vec<bool>,
    /// Cross-module caller positions resolved lazily per callee owner position.
    cross_module_lazy: RefCell<Vec<Option<Vec<usize>>>>,
    /// Callers in `file` whose bare or alias callees name a callee.
    same_file_callers_by_bare_name: HashMap<(PathBuf, String), Vec<usize>>,
    top_level_name_count: HashMap<(PathBuf, String), usize>,
    /// Function owners in a file keyed by `qualified_name`.
    function_by_qualified_name: HashMap<(PathBuf, String), usize>,
    /// Any parsed owner in a file keyed by `qualified_name` (nested defs).
    owner_by_qualified_name: HashMap<(PathBuf, String), usize>,
}

impl<'o> PythonCallerFactsIndex<'o> {
    pub(super) fn build(owners: &'o [PythonOwner]) -> Self {
        let mut unique_top_level = vec![false; owners.len()];
        let mut top_level_name_count: HashMap<(PathBuf, String), usize> = HashMap::new();
        let mut same_file_callers_by_bare_name: HashMap<(PathBuf, String), Vec<usize>> =
            HashMap::new();
        let mut owner_key_to_position = HashMap::new();
        let mut function_by_qualified_name = HashMap::new();
        let mut owner_by_qualified_name = HashMap::new();

        for (position, owner) in owners.iter().enumerate() {
            #[cfg(test)]
            INDEX_BUILD_OWNER_TOUCHES.with(|touches| touches.set(touches.get() + 1));
            owner_key_to_position.insert(owner_key(owner), position);
            if owner.owner_kind.is_some() && !owner.is_module_owner() {
                owner_by_qualified_name
                    .insert((owner.file.clone(), owner.qualified_name.clone()), position);
            }
            if owner.owner_kind == Some(OwnerKind::Function) && !owner.is_module_owner() {
                function_by_qualified_name
                    .insert((owner.file.clone(), owner.qualified_name.clone()), position);
            }
            if top_level_function(owner) {
                let key = (owner.file.clone(), owner.name.clone());
                *top_level_name_count.entry(key).or_default() += 1;
            }
            if !owner.is_module_owner() && owner.owner_kind.is_some() {
                for callee in owner
                    .module_callees
                    .iter()
                    .chain(owner.alias_callees.iter())
                {
                    same_file_callers_by_bare_name
                        .entry((owner.file.clone(), callee.clone()))
                        .or_default()
                        .push(position);
                }
            }
        }

        for (position, owner) in owners.iter().enumerate() {
            unique_top_level[position] = super::helper_owner_is_unique_top_level_function_cached(
                owner,
                owners,
                Some(&top_level_name_count),
            );
        }

        for callers in same_file_callers_by_bare_name.values_mut() {
            callers.sort_unstable();
            callers.dedup();
        }

        Self {
            owners,
            owner_key_to_position,
            unique_top_level,
            cross_module_lazy: RefCell::new((0..owners.len()).map(|_| None).collect()),
            same_file_callers_by_bare_name,
            top_level_name_count,
            function_by_qualified_name,
            owner_by_qualified_name,
        }
    }

    pub(super) fn function_in_file<'a>(
        &'a self,
        file: &Path,
        qualified_name: &str,
    ) -> Option<&'a PythonOwner> {
        self.function_by_qualified_name
            .get(&(file.to_path_buf(), qualified_name.to_string()))
            .and_then(|position| self.owners.get(*position))
    }

    pub(super) fn qualified_name_defined_in_file(&self, file: &Path, qualified_name: &str) -> bool {
        self.owner_by_qualified_name
            .contains_key(&(file.to_path_buf(), qualified_name.to_string()))
    }

    pub(super) fn owner_position(&self, owner: &PythonOwner) -> Option<usize> {
        self.owner_key_to_position.get(&owner_key(owner)).copied()
    }

    pub(super) fn is_unique_top_level(&self, owner: &PythonOwner) -> bool {
        self.owner_position(owner)
            .is_some_and(|position| self.unique_top_level[position])
    }

    pub(super) fn same_file_callers(&self, file: &Path, bare_name: &str) -> &[usize] {
        self.same_file_callers_by_bare_name
            .get(&(file.to_path_buf(), bare_name.to_string()))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(super) fn top_level_binding_count(&self, file: &Path, name: &str) -> usize {
        self.top_level_name_count
            .get(&(file.to_path_buf(), name.to_string()))
            .copied()
            .unwrap_or(0)
    }

    fn resolve_cross_module_positions(&self, owner_pos: usize) -> Vec<usize> {
        let mut cache = self.cross_module_lazy.borrow_mut();
        if cache[owner_pos].is_none() {
            let owner = &self.owners[owner_pos];
            let mut row = Vec::new();
            if self.unique_top_level[owner_pos] {
                for (caller_pos, caller) in self.owners.iter().enumerate() {
                    #[cfg(test)]
                    CROSS_MODULE_RESOLVE_OWNER_SCANS.with(|scans| scans.set(scans.get() + 1));
                    if cross_module_edge(caller, owner, self.owners) {
                        row.push(caller_pos);
                    }
                }
                row.sort_unstable();
                row.dedup();
            }
            cache[owner_pos] = Some(row);
        }
        cache[owner_pos].clone().unwrap_or_default()
    }

    pub(super) fn cross_module_callers_exceed_cap(&self, owner: &PythonOwner, cap: usize) -> bool {
        let Some(owner_pos) = self.owner_position(owner) else {
            return false;
        };
        self.resolve_cross_module_positions(owner_pos).len() > cap
    }

    pub(super) fn cross_module_callers_for_owner<'a>(
        &'a self,
        owner: &PythonOwner,
    ) -> Vec<&'a PythonOwner> {
        let Some(owner_pos) = self.owner_position(owner) else {
            return Vec::new();
        };
        self.resolve_cross_module_positions(owner_pos)
            .iter()
            .filter_map(|caller_pos| self.owners.get(*caller_pos))
            .collect()
    }

    pub(super) fn cross_module_caller_positions(&self, owner: &PythonOwner) -> Vec<usize> {
        let Some(owner_pos) = self.owner_position(owner) else {
            return Vec::new();
        };
        self.resolve_cross_module_positions(owner_pos)
    }

    #[cfg(test)]
    pub(super) fn record_cross_module_probe_steps(&self, owner: &PythonOwner) {
        let steps = self.cross_module_caller_positions(owner).len();
        CROSS_MODULE_CALLER_PROBE_STEPS.with(|counter| counter.set(counter.get() + steps));
    }
}

fn cross_module_edge(caller: &PythonOwner, owner: &PythonOwner, owners: &[PythonOwner]) -> bool {
    top_level_function(caller)
        && (cross_module_owner_binding(caller, owner, owners)
            .is_some_and(|local| caller.module_callees.iter().any(|callee| callee == local))
            || calls_owner_through_local_import(caller, owner)
            || cross_module_attribute_binding(caller, owner, owners)
                .is_some_and(|spelled| caller.module_attribute_callees.contains(&spelled)))
}
