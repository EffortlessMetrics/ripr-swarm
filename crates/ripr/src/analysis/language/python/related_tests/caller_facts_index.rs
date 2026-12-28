//! Per-run caller facts for Python helper and cross-module reach (#20759).
//!
//! Built once per diff run and shared across every changed line of every owner
//! so cross-module caller caps and same-module caller walks do not rescan the
//! whole workspace per probe.

use super::super::PythonOwner;
use super::{
    calls_owner_through_local_import, cross_module_attribute_binding, cross_module_owner_binding,
    top_level_function,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[cfg(test)]
use std::cell::Cell;

#[cfg(test)]
thread_local! {
    pub(in crate::analysis::language::python) static CROSS_MODULE_CALLER_PROBE_STEPS: Cell<usize> =
        const { Cell::new(0) };
}

/// Workspace caller facts indexed once per owner slice.
pub(crate) struct PythonCallerFactsIndex<'o> {
    owners: &'o [PythonOwner],
    unique_top_level: Vec<bool>,
    /// Cross-module caller owner positions per callee owner position, workspace order.
    cross_module_callers: Vec<Vec<usize>>,
    /// Callers in `file` whose `module_callees` name a bare `callee`.
    same_file_callers_by_bare_name: HashMap<(PathBuf, String), Vec<usize>>,
    top_level_name_count: HashMap<(PathBuf, String), usize>,
}

impl<'o> PythonCallerFactsIndex<'o> {
    pub(super) fn build(owners: &'o [PythonOwner]) -> Self {
        let mut unique_top_level = vec![false; owners.len()];
        let mut top_level_name_count: HashMap<(PathBuf, String), usize> = HashMap::new();
        let mut same_file_callers_by_bare_name: HashMap<(PathBuf, String), Vec<usize>> =
            HashMap::new();

        for (position, owner) in owners.iter().enumerate() {
            if top_level_function(owner) {
                let key = (owner.file.clone(), owner.name.clone());
                *top_level_name_count.entry(key).or_default() += 1;
            }
            if !owner.is_module_owner() && owner.owner_kind.is_some() {
                for callee in &owner.module_callees {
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

        let mut cross_module_callers = vec![Vec::new(); owners.len()];
        for (owner_pos, owner) in owners.iter().enumerate() {
            if !unique_top_level[owner_pos] {
                continue;
            }
            for (caller_pos, caller) in owners.iter().enumerate() {
                if cross_module_edge(caller, owner, owners) {
                    cross_module_callers[owner_pos].push(caller_pos);
                }
            }
        }
        for callers in &mut cross_module_callers {
            callers.sort_unstable();
            callers.dedup();
        }
        for callers in same_file_callers_by_bare_name.values_mut() {
            callers.sort_unstable();
            callers.dedup();
        }

        Self {
            owners,
            unique_top_level,
            cross_module_callers,
            same_file_callers_by_bare_name,
            top_level_name_count,
        }
    }

    pub(super) fn owner_position(&self, owner: &PythonOwner) -> Option<usize> {
        self.owners
            .iter()
            .position(|candidate| std::ptr::eq(candidate, owner))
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

    pub(super) fn cross_module_callers_exceed_cap(&self, owner: &PythonOwner, cap: usize) -> bool {
        let Some(owner_pos) = self.owner_position(owner) else {
            return false;
        };
        if !self.unique_top_level[owner_pos] {
            return false;
        }
        self.cross_module_callers[owner_pos].len() > cap
    }

    pub(super) fn cross_module_callers_for_owner<'a>(
        &'a self,
        owner: &PythonOwner,
    ) -> Vec<&'a PythonOwner> {
        let Some(owner_pos) = self.owner_position(owner) else {
            return Vec::new();
        };
        if !self.unique_top_level[owner_pos] {
            return Vec::new();
        }
        self.cross_module_callers[owner_pos]
            .iter()
            .filter_map(|caller_pos| self.owners.get(*caller_pos))
            .collect()
    }

    pub(super) fn cross_module_caller_positions(&self, owner: &PythonOwner) -> &[usize] {
        let Some(owner_pos) = self.owner_position(owner) else {
            return &[];
        };
        if !self.unique_top_level[owner_pos] {
            return &[];
        }
        self.cross_module_callers[owner_pos].as_slice()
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
