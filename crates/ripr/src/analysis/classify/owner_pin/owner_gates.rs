//! Assertion admission in the builds that hold the changed function (#22553).
//!
//! `#[cfg(feature = "cookies")] mod cookie;` compiles the module and the tests
//! inside it together. A build without the feature holds no changed function,
//! so the gate cannot be the reason a test of that module misses the change,
//! provided that the tests are run with the feature at all. Where a plain
//! `cargo test` or a command of the project does so, the admission is read as
//! in a build that satisfies every condition the changed function itself is
//! compiled under. A gate only the test carries still refuses it.

use super::OwnerPinSyntax;
use crate::analysis::facts::SourceRoleProvenanceEdgeKind;
use crate::analysis::facts::test_gate_is_default_enabled;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use crate::analysis::syntax::{conditions_by_fn, conditions_of_module_declaration};
use ra_ap_syntax::{AstNode, ast};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What every build that holds one changed function satisfies.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct OwnerGates {
    /// The function's file: a Cargo feature belongs to its package only.
    file: PathBuf,
    /// Predicates as [`crate::analysis::facts::satisfied_condition`] writes
    /// them.
    conditions: BTreeSet<String>,
}

/// The conditions each function of one file is under, by name and line.
pub(super) type FileConditions = BTreeMap<(String, usize), Option<BTreeSet<String>>>;

impl OwnerGates {
    /// What this function's builds satisfy also holds in every build with
    /// `other`: the two need the same or `other` needs more. A feature of
    /// another package is another feature.
    fn hold_with(&self, other: &Self, index: &RustIndex) -> bool {
        self.conditions.is_subset(&other.conditions)
            && (!self.conditions.iter().any(|one| names_a_feature(one))
                || index.member_crates.share_a_package(&self.file, &other.file))
    }
}

fn names_a_feature(condition: &str) -> bool {
    condition.contains("feature=")
}

impl OwnerPinSyntax {
    /// This reading for the builds that hold `owner`; the plain reading when
    /// `owner` carries no condition ripr cannot evaluate.
    pub(in crate::analysis) fn for_owner(
        self: &Arc<Self>,
        owner: Option<&FunctionSummary>,
        index: &RustIndex,
    ) -> Arc<Self> {
        self.for_owner_and_tests(owner, &[], index)
    }

    /// [`Self::for_owner`], read once the related tests are known. When each
    /// of them is under the owner's conditions too, no build pairs one with a
    /// twin of the owner that another `cfg` puts in its place, so the owner's
    /// own gates leave its name settled.
    pub(in crate::analysis) fn for_owner_and_tests(
        self: &Arc<Self>,
        owner: Option<&FunctionSummary>,
        tests: &[&TestSummary],
        index: &RustIndex,
    ) -> Arc<Self> {
        let gates = owner.and_then(|owner| {
            let gates = self.gates_of(&owner.file, &owner.name, owner.start_line, index)?;
            if gates.conditions.is_empty() {
                return None;
            }
            // Without a run of the tests that holds the function, no test
            // checks it: crediting one would claim a check nobody makes.
            let to_name = index
                .member_crates
                .tested_build_with(&gates.file, &gates.conditions)?;
            Some((gates, to_name))
        });
        let Some((gates, to_name)) = gates else {
            return Arc::clone(self);
        };
        let settled = !tests.is_empty()
            && tests.iter().all(|test| {
                self.gates_of(&test.file, &test.name, test.start_line, index)
                    .is_some_and(|other| gates.hold_with(&other, index))
            });
        let key = (gates, settled);
        self.gated.get_or_build(&key, || {
            let mut reading = self.under(&key.0, index);
            reading.owner_name_settled = settled;
            reading.build_to_name = to_name;
            reading
        })
    }

    /// The conditions on a function, on its file and on every `mod`
    /// declaration that leads to it. `None` when it is reached in more than
    /// one way, or when no build can satisfy them all.
    fn gates_of(
        &self,
        file: &Path,
        name: &str,
        line: usize,
        index: &RustIndex,
    ) -> Option<OwnerGates> {
        let file = file.to_path_buf();
        let source_of = |file: &Path| {
            index
                .files()
                .get(file)
                .filter(|facts| !facts.used_lexical_fallback)
                .map(|facts| facts.source.clone())
        };
        let in_file = self.file_conditions.get_or_build(&file, || {
            source_of(&file).map_or_else(BTreeMap::new, |source| conditions_by_fn(&source))
        });
        let mut conditions = in_file.get(&(name.to_string(), line))?.clone()?;
        let above = self.conditions_above.get_or_build(&file, || {
            let context = index.execution_context(&file)?;
            let children: BTreeSet<_> = context.edges.iter().map(|edge| &edge.child).collect();
            if context.roots.len() != 1 || children.len() != context.edges.len() {
                return None;
            }
            let mut conditions = BTreeSet::new();
            for edge in &context.edges {
                if edge.kind != SourceRoleProvenanceEdgeKind::Module {
                    return None;
                }
                conditions.extend(conditions_of_module_declaration(
                    &source_of(&edge.parent)?,
                    edge.line,
                    &edge.declaration,
                )?);
            }
            Some(conditions)
        });
        conditions.extend(above.as_ref().clone()?);
        let contradicts = |condition: &String| {
            condition
                .strip_prefix("cfg(not(")
                .and_then(|rest| rest.strip_suffix("))"))
                .is_some_and(|inner| conditions.contains(&format!("cfg({inner})")))
        };
        (!conditions.iter().any(contradicts)).then_some(OwnerGates { file, conditions })
    }

    /// Whether every `cfg` on `node`, an item of `file`, holds in the builds
    /// this reading is for. Always `false` for the plain reading.
    pub(super) fn owner_builds_keep(
        &self,
        node: &impl ast::HasAttrs,
        file: &Path,
        index: &RustIndex,
    ) -> bool {
        if !self.owner_name_settled {
            return false;
        }
        let features = self.test_build_features(file, index);
        node.attrs().filter(super::attribute_may_drop).all(|attr| {
            test_gate_is_default_enabled(&attr.syntax().text().to_string(), features.as_ref())
        })
    }

    /// A reading that takes `gates` as satisfied. The workspace macro scan
    /// reads no build condition, so its result is shared; every answer that
    /// may read one starts empty.
    fn under(&self, gates: &OwnerGates, index: &RustIndex) -> Self {
        self.complete_workspace_site_scan(index);
        Self {
            satisfied: Some(gates.clone()),
            ambiguous_macro_bindings: self.ambiguous_macro_bindings.clone(),
            scoped_macro_bindings: self.scoped_macro_bindings.clone(),
            crate_macro_bindings: self.crate_macro_bindings.clone(),
            expansion_macro_bindings: self.expansion_macro_bindings.clone(),
            workspace_site_scan: self.workspace_site_scan.clone(),
            macro_rules_names: self.macro_rules_names.clone(),
            macro_visibility: self.macro_visibility.clone(),
            resolved_modules: self.resolved_modules.clone(),
            execution_contexts: self.execution_contexts.clone(),
            target_roots: self.target_roots.clone(),
            workspace_macro_names: self.workspace_macro_names.clone(),
            withheld: self.withheld.clone(),
            edited_files: self.edited_files.clone(),
            ..Self::default()
        }
    }

    /// Says which builds a credit read under these conditions speaks for, so a
    /// reader whose test run leaves the feature off knows to switch it on.
    pub(in crate::analysis) fn build_condition_note(&self) -> Option<String> {
        let conditions: Vec<String> = self
            .build_to_name
            .iter()
            .filter_map(|condition| condition.strip_prefix("cfg(")?.strip_suffix(')'))
            .map(|condition| format!("`{condition}`"))
            .collect();
        (!conditions.is_empty()).then(|| {
            format!(
                "build condition: the changed code is compiled only with {}; its tests check it in such a build",
                conditions.join(" and ")
            )
        })
    }

    /// The Cargo features and conditions a test build of `file` is read with:
    /// the package's defaults, and what the changed function needs.
    pub(super) fn test_build_features(
        &self,
        file: &Path,
        index: &RustIndex,
    ) -> Option<BTreeSet<String>> {
        let Some(gates) = &self.satisfied else {
            return index.member_crates.default_test_features(file);
        };
        let own_package = index.member_crates.share_a_package(file, &gates.file);
        let conditions = gates
            .conditions
            .iter()
            .filter(|condition| own_package || !names_a_feature(condition));
        let seeds = conditions
            .clone()
            .filter_map(|condition| {
                condition
                    .strip_prefix("cfg(feature=\"")?
                    .strip_suffix("\")")
            })
            .map(str::to_string);
        let mut features = index
            .member_crates
            .test_features_with(file, seeds.collect())?;
        features.extend(conditions.cloned());
        Some(features)
    }
}
