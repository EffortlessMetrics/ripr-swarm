//! Per-run caller facts for Python helper and cross-module reach (#20759).
//!
//! Built once per diff run and shared across every changed line of every owner
//! so cross-module caller caps and same-module caller walks do not rescan the
//! whole workspace per probe.

use super::super::PythonOwner;
use super::{
    OwnerKey, calls_owner_through_local_import, cross_module_attribute_binding,
    cross_module_owner_binding, named_once_at_top_level, owner_key, top_level_function,
};
use crate::domain::OwnerKind;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;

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

/// A file and a name in it, both borrowed from the owners.
type FileName<'o> = (&'o Path, &'o str);

/// Workspace caller facts indexed once per owner slice.
pub(crate) struct PythonCallerFactsIndex<'o> {
    owners: &'o [PythonOwner],
    owner_key_to_position: HashMap<OwnerKey, usize>,
    /// Cross-module caller positions resolved lazily per callee owner position.
    cross_module_lazy: RefCell<Vec<Option<Vec<usize>>>>,
    /// Callers in `file` whose bare or alias callees name a callee.
    same_file_callers_by_bare_name: HashMap<FileName<'o>, Vec<usize>>,
    top_level_name_count: HashMap<FileName<'o>, usize>,
    /// The first function owner of a file with each `qualified_name`: a name
    /// defined twice resolves to the definition a scan of the owners meets
    /// first.
    function_by_qualified_name: HashMap<FileName<'o>, usize>,
    /// Every `qualified_name` an owner of a file has.
    qualified_names: HashSet<FileName<'o>>,
}

impl<'o> PythonCallerFactsIndex<'o> {
    pub(super) fn build(owners: &'o [PythonOwner]) -> Self {
        let mut top_level_name_count: HashMap<FileName<'o>, usize> = HashMap::new();
        let mut same_file_callers_by_bare_name: HashMap<FileName<'o>, Vec<usize>> = HashMap::new();
        let mut owner_key_to_position = HashMap::new();
        let mut function_by_qualified_name = HashMap::new();
        let mut qualified_names = HashSet::new();

        for (position, owner) in owners.iter().enumerate() {
            #[cfg(test)]
            INDEX_BUILD_OWNER_TOUCHES.with(|touches| touches.set(touches.get() + 1));
            let file = owner.file.as_path();
            owner_key_to_position
                .entry(owner_key(owner))
                .or_insert(position);
            qualified_names.insert((file, owner.qualified_name.as_str()));
            if owner.owner_kind == Some(OwnerKind::Function) {
                function_by_qualified_name
                    .entry((file, owner.qualified_name.as_str()))
                    .or_insert(position);
            }
            if top_level_function(owner) {
                *top_level_name_count
                    .entry((file, owner.name.as_str()))
                    .or_default() += 1;
            }
            if !owner.is_module_owner() && owner.owner_kind.is_some() {
                for callee in owner
                    .module_callees
                    .iter()
                    .chain(owner.alias_callees.iter())
                {
                    same_file_callers_by_bare_name
                        .entry((file, callee.as_str()))
                        .or_default()
                        .push(position);
                }
            }
        }

        for callers in same_file_callers_by_bare_name.values_mut() {
            callers.dedup();
        }

        Self {
            owners,
            owner_key_to_position,
            cross_module_lazy: RefCell::new(vec![None; owners.len()]),
            same_file_callers_by_bare_name,
            top_level_name_count,
            function_by_qualified_name,
            qualified_names,
        }
    }

    pub(super) fn function_in_file(
        &self,
        file: &Path,
        qualified_name: &str,
    ) -> Option<&'o PythonOwner> {
        self.function_by_qualified_name
            .get(&(file, qualified_name))
            .and_then(|position| self.owners.get(*position))
    }

    pub(super) fn qualified_name_defined_in_file(&self, file: &Path, qualified_name: &str) -> bool {
        self.qualified_names.contains(&(file, qualified_name))
    }

    pub(super) fn owner_position(&self, owner: &PythonOwner) -> Option<usize> {
        self.owner_key_to_position.get(&owner_key(owner)).copied()
    }

    pub(super) fn is_unique_top_level(&self, owner: &PythonOwner) -> bool {
        named_once_at_top_level(owner, || {
            self.top_level_binding_count(&owner.file, &owner.name)
        })
    }

    pub(super) fn same_file_callers<'a>(
        &'a self,
        file: &'a Path,
        bare_name: &'a str,
    ) -> &'a [usize] {
        self.same_file_callers_by_bare_name
            .get(&(file, bare_name))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(super) fn top_level_binding_count(&self, file: &Path, name: &str) -> usize {
        self.top_level_name_count
            .get(&(file, name))
            .copied()
            .unwrap_or(0)
    }

    fn resolve_cross_module_positions(&self, owner_pos: usize) -> Vec<usize> {
        let mut cache = self.cross_module_lazy.borrow_mut();
        if cache[owner_pos].is_none() {
            let owner = &self.owners[owner_pos];
            let mut row = Vec::new();
            if self.is_unique_top_level(owner) {
                for (caller_pos, caller) in self.owners.iter().enumerate() {
                    #[cfg(test)]
                    CROSS_MODULE_RESOLVE_OWNER_SCANS.with(|scans| scans.set(scans.get() + 1));
                    if cross_module_edge(caller, owner, self.owners) {
                        row.push(caller_pos);
                    }
                }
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
