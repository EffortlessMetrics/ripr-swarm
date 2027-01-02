//! Related-test selection: which tests plausibly exercise a probe's owner.
//!
//! [`RelatedTestCandidateIndex`] is a deterministic prefilter over the Rust
//! test set (call names, assertion tokens, trigrams). It only narrows
//! candidates; every selected test still passes the relation, package, shadow
//! and confidence checks in this file, and queries the bounded indexes cannot
//! represent safely fall back to the full test set. Cross-package relations consume
//! path-dependency adjacency owned by `analysis/workspace`.

mod fmt_dispatch;
mod fmt_live;
mod fmt_option_branch;

use super::super::rust_index::{
    FunctionSummary, RustIndex, TestSummary, extract_identifier_tokens,
};
use super::text::is_rust_whitespace;
use crate::analysis::extract::{
    ShadowAuthority, direct_call_start_offset_in_body, is_passed_by_name,
    mask_comments_and_strings, string_literal_spans,
};
use crate::analysis::facts::cfg_predicates::attribute_build_availability;
use crate::analysis::facts::{FunctionContainer, FunctionImplContext, OracleFact};
use crate::analysis::seam_cache::path_dependencies::PathDependencySection;
use crate::analysis::sync_memo::SyncMemo;
use crate::analysis::syntax::unraw_identifier;
use crate::analysis::workspace::{PathDependencyAdjacency, PathDependencyGraphStatus};
use crate::domain::{Probe, RelationConfidence, RelationReason, SymbolId};
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasArgList, HasGenericArgs, HasLoopBody, HasModuleItem, HasName},
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

pub(in crate::analysis::classify) mod assoc_entry_name;
pub(in crate::analysis) use assoc_entry_name::enters_chain_by_name_alone;
mod callback_closure;
mod dependent_test_hosts;
mod dispatch_target;
mod doctest_file_route;
mod doctest_method;
pub(in crate::analysis::classify) use dispatch_target::{
    declared_unrestricted_pub, path_may_be_alias,
};
mod drop_dispatch;
mod equality_dispatch;
mod factory_receiver;
mod generic_sibling;
mod implicit_dispatch;
mod instantiation_sibling;
mod into_dispatch;
mod invoked_closure;
pub(super) mod item_receiver;
mod iterator_dispatch;
mod member_qualifier;
mod module_helper;
pub(in crate::analysis::classify) use module_helper::{
    may_be_mounted_module_function, test_root_binds_module_function,
};
pub(in crate::analysis) mod operator_dispatch;
mod parent_tuple_import;
mod parse_dispatch;
pub(in crate::analysis::classify) use parse_dispatch::ParseAssertionPrep;
mod path_arg;
mod root_rebinding;
mod root_type_rival;
mod std_receiver;
mod std_trait_rival;
mod trait_receiver;
pub(in crate::analysis::classify) mod tuple_receiver;
mod typed_dependency_receiver;
mod unwrapped_constructor;
pub(in crate::analysis::classify) use operator_dispatch::stringified_ranges;

pub(in crate::analysis) use equality_dispatch::is_partial_eq_method;
pub(in crate::analysis) use fmt_dispatch::{
    assertion_pins_display_string, changes_only_string_literals, display_dispatch_is_unambiguous,
    is_display_fmt_owner,
};

/// #18342: the one production function that formats the self type of a
/// `Display`/`Debug` `fmt` owner, the reach edge above that `fmt`.
pub(in crate::analysis::classify) fn fmt_dispatch_production_caller<'i>(
    index: &'i RustIndex,
    owner: &FunctionSummary,
) -> Option<&'i FunctionSummary> {
    fmt_dispatch::production_dispatch_caller(index, owner)
}

/// Per-pass workspace dependency context for the #2972 cross-crate admit.
/// Built once per classification pass in the Rust adapter and shared by
/// every probe; `None` (no workspace root, narrower diff passes) disables
/// the admit entirely.
pub(in crate::analysis) struct DependencyEdgeContext<'a> {
    /// Adjacency over the captured path-dependency provenance.
    pub(in crate::analysis) adjacency: &'a PathDependencyAdjacency,
    /// Discovered manifest directory prefixes (`/`-separated, trailing `/`,
    /// including the empty root prefix when the scan root has its own
    /// manifest) — the same inventory authority the #3616 diff-scope
    /// expansion threads through, so both sides of a candidate relation
    /// attribute to their nearest owning manifest instead of a synthesized
    /// package prefix.
    pub(in crate::analysis) manifest_dir_prefixes: &'a [String],
    /// The classified index, for the full source of the test's file: `use`
    /// statements live at module level, outside the test function body the
    /// test summary carries (#3619 review).
    pub(in crate::analysis) index: &'a RustIndex,
    /// Nearest-manifest identities of the packages with at least one
    /// analyzable Rust file the index does not hold (#6617). Empty when the
    /// index spans the workspace. A narrowed (Draft/Fast) index can still
    /// carry the whole owner package, which is all the inherent type-path
    /// admit needs; every other admit keeps the whole-workspace
    /// precondition.
    pub(in crate::analysis) unindexed_manifests: &'a BTreeSet<String>,
    /// Packages hosting indexed tests, populated on the first unresolved finding.
    pub(in crate::analysis) test_host_manifests: std::sync::OnceLock<BTreeSet<String>>,
    /// Indexed functions grouped by name, built on the first
    /// [`DependentPackageAdmission`] question. That admit asks
    /// which functions share one name, once per (finding, test file, entry),
    /// and scanning every indexed function for each question dominated
    /// ripr's own self-check.
    pub(in crate::analysis) functions_by_name:
        std::sync::OnceLock<std::collections::HashMap<&'a str, Vec<&'a FunctionSummary>>>,
    /// The scan root, for reading a manifest's package and library name.
    pub(in crate::analysis) root: &'a std::path::Path,
    /// Admitted SCIP reference bindings when the caller supplied a matching
    /// index and manifest (#8116).
    pub(in crate::analysis) scip_bindings: Option<&'a crate::analysis::scip::ScipReferenceBindings>,
}

/// #6617: the nearest-manifest identity of every package that has an
/// analyzable Rust file outside `indexed_files`. A file no discovered
/// manifest covers names no package and is skipped: it cannot belong to the
/// owner package the consumer asks about.
pub(in crate::analysis) fn manifests_with_unindexed_files(
    manifest_dir_prefixes: &[String],
    analyzable_files: &[std::path::PathBuf],
    indexed_files: &[std::path::PathBuf],
) -> BTreeSet<String> {
    let indexed: BTreeSet<String> = indexed_files
        .iter()
        .map(|file| normalize_path(file))
        .collect();
    analyzable_files
        .iter()
        .filter(|file| !indexed.contains(&normalize_path(file)))
        .filter_map(|file| nearest_manifest_identity(manifest_dir_prefixes, file))
        .collect()
}

/// Minimum token length for the `assertions_reference_owner` signal.
/// Tokens shorter than this threshold are too common to safely assert ownership.
const ASSERTION_TOKEN_MIN_LEN: usize = 5;

const RELATION_TRIGRAM_WIDTH: usize = 3;

/// Run-scoped masked-source cache for helper-entry call lines (#13868).
///
/// `masked_call_line` used to re-request the FULL masked test file on
/// every (probe x candidate test x matching call x hop) evaluation: an
/// `extract::mask` memo compare and copy for sources inside its
/// 16 KiB-2 MiB / 8-slot window, or a full re-mask outside it. This memo
/// masks each indexed test file once per classification run and hands back
/// only the requested line. Entries are pure in their file key, so a
/// concurrent first miss may build the same mask twice and the first insert
/// wins (`SyncMemo` semantics); the sequential build count is exact.
#[derive(Clone, Debug, Default)]
struct MaskedCallLineCache {
    by_file: SyncMemo<BTreeMap<std::path::PathBuf, std::sync::Arc<str>>>,
    /// Mask builds through this cache, so a test can tell a hit from a
    /// rebuild. Sequential runs only: concurrent first misses may each
    /// build once before the first insert wins.
    #[cfg(test)]
    builds: SyncMemo<usize>,
    /// Indexed-path `masked_call_line` invocations, for the exact
    /// fixture-count assertions (probes x tests x calls x hops).
    #[cfg(test)]
    calls: SyncMemo<usize>,
}

impl MaskedCallLineCache {
    fn masked_line(
        &self,
        index: &RustIndex,
        test: &TestSummary,
        line: usize,
        text: &str,
    ) -> String {
        #[cfg(test)]
        {
            *self.calls.borrow_mut() += 1;
        }
        // A test with no indexed file (a synthetic index) keeps the call
        // fact's own line text; every real analysis indexes the test file.
        let Some(facts) = index.files().get(&test.file) else {
            return text.to_string();
        };
        let masked = self.masked_source(&test.file, &facts.source);
        line.checked_sub(1)
            .and_then(|at| masked.lines().nth(at).map(str::to_string))
            .unwrap_or_default()
    }

    fn masked_source(&self, file: &Path, source: &str) -> std::sync::Arc<str> {
        if let Some(found) = self.by_file.borrow().get(file) {
            return std::sync::Arc::clone(found);
        }
        // Built outside the lock: other files keep reading while one file
        // is masked. A concurrent duplicate build is identical.
        let built: std::sync::Arc<str> = std::sync::Arc::from(mask_comments_and_strings(source));
        #[cfg(test)]
        {
            *self.builds.borrow_mut() += 1;
        }
        std::sync::Arc::clone(
            self.by_file
                .borrow_mut()
                .entry(file.to_path_buf())
                .or_insert(built),
        )
    }

    #[cfg(test)]
    fn builds_for_test(&self) -> usize {
        *self.builds.borrow()
    }

    #[cfg(test)]
    fn calls_for_test(&self) -> usize {
        *self.calls.borrow()
    }
}

/// Deterministic candidate-generation indexes for Rust test relations.
///
/// This is deliberately only a prefilter. Every selected test still passes
/// through the existing relation, package, shadow, and confidence logic below,
/// so indexed and legacy semantics stay identical. Queries that cannot be
/// represented safely by the bounded indexes fall back to the complete test
/// set instead of under-emitting.
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct RelatedTestCandidateIndex {
    by_call_name: BTreeMap<String, Vec<usize>>,
    by_assertion_token: BTreeMap<String, Vec<usize>>,
    by_test_name_trigram: BTreeMap<[u8; RELATION_TRIGRAM_WIDTH], Vec<usize>>,
    by_path_trigram: BTreeMap<[u8; RELATION_TRIGRAM_WIDTH], Vec<usize>>,
    by_test_stem: BTreeMap<String, Vec<usize>>,
    by_function_name: BTreeMap<String, Vec<usize>>,
    /// Tests whose body spells `assert_eq!`/`assert_ne!` (or a `debug_`
    /// twin): candidates for an owner a comparison macro runs without
    /// naming it (`PartialEq::eq`, #8999).
    by_equality_assert: Vec<usize>,
    common_tokens: CommonTestTokens,
    // Deny-only, per-pass memo. No-property suites leave it empty, so probes
    // do not rescan ordinary bodies or property token trees.
    property_only_calls: BTreeMap<usize, BTreeSet<String>>,
    all_tests: Vec<usize>,
    /// Tests whose body may format a value (`format!`, `write!`, `to_string`),
    /// the candidates for a changed `Display`/`Debug` `fmt` owner.
    fmt_dispatch_tests: Vec<usize>,
    /// Run-scoped reveal memo filled lazily from the same index; valid for
    /// exactly as long as the candidate lists above are.
    file_use_statements: super::FileUseStatements,
    /// Run-scoped activation memo, keyed by slots of the same index.
    test_value_facts: super::TestValueFacts,
    owner_pin_syntax: super::OwnerPinSyntax,
    /// Run-scoped `FmtContext` memo by owner slot (#9260).
    fmt_contexts: fmt_dispatch::FmtContextMemo,
    /// Run-scoped masked test-file sources for helper-entry call lines
    /// (#13868): one mask build per indexed test file per run.
    masked_call_lines: MaskedCallLineCache,
    /// Source-expansion facts for this immutable classification run.
    implicit_expansion: super::ImplicitExpansionMemo,
    /// Run-scoped unseen-reach scan. `includes_external_docs` parses each
    /// file; asking per owner re-parsed the crate on every changed function.
    unseen_reach: super::UnseenReachNames,
    /// Run-scoped #5830 caller-walk memo, keyed by owner slot (#7024).
    owner_caller_names: super::super::classifier::OwnerCallerNames,
    /// The analysis root that probe paths are joined onto, while index and
    /// test paths stay relative to it (#6791). `None` when the caller did not
    /// name one; same-file matching then infers the changed file's path.
    analysis_root: Option<std::path::PathBuf>,
    /// The production declarations the diff changes (#20854).
    moved_expectations: super::MovedExpectations,
    /// Tests the diff adds or changes (#8387). Ranking only; see
    /// [`super::DiffTouchedTests`].
    diff_touched: super::DiffTouchedTests,
    /// The files the diff changes (#20375). Empty in a run without a diff.
    changed_files: super::ChangedRustFiles,
    /// #18826: every changed file's added and removed line counts; `None`
    /// (not computed) credits no rendering.
    changed_line_counts: Option<super::ChangedLineCounts>,
    /// Changed single-line constants with their old and new declarations
    /// (RIPR-SPEC-0048), for the value-flow check.
    changed_consts: super::ChangedConsts,
    /// Blanket trait impl entry method names keyed by the owner method they
    /// call on `self` (#6732 candidate prefilter).
    blanket_proxy_call_names: BTreeMap<String, Vec<String>>,
    /// #14852: whether the diff's base side may rebind `vec` or a standard
    /// assertion macro ([`super::base_side_may_rebind_trusted_macros`]).
    /// `None` (not computed) reads as yes.
    base_may_rebind_trusted_macros: Option<bool>,
    /// #14852: the run's out-of-line `mod` declarations and the diff's
    /// changes to them, for the shared base-owner identity. Unread (every
    /// owner refuses) unless the run read them.
    module_declarations: Option<crate::analysis::diff::ModuleDeclarations>,
    /// #16041: the tests that reach each indexed function through a generic
    /// entry's trait dispatch, built on the first owner no relation reaches.
    generic_dispatch: std::sync::OnceLock<super::GenericDispatchReach>,
}

impl RelatedTestCandidateIndex {
    pub(in crate::analysis) fn new(index: &RustIndex) -> Self {
        let mut candidates = Self::default();

        for (function_index, function) in index.functions().iter().enumerate() {
            push_index(
                &mut candidates.by_function_name,
                unraw_identifier(&function.name).to_owned(),
                function_index,
            );
        }

        for (test_index, test) in index.tests().iter().enumerate() {
            candidates.all_tests.push(test_index);
            if fmt_dispatch::body_may_dispatch_fmt(&test.body) {
                candidates.fmt_dispatch_tests.push(test_index);
            }
            if test.body.contains("assert_eq!") || test.body.contains("assert_ne!") {
                candidates.by_equality_assert.push(test_index);
            }
            let refused =
                crate::analysis::extract::property_macros::property_only_call_names(&test.body);
            if !refused.is_empty() {
                candidates.property_only_calls.insert(test_index, refused);
            }

            for call in &test.calls {
                push_index(&mut candidates.by_call_name, call.name.clone(), test_index);
            }
            // Preserve the existing body-text fallback without rescanning the
            // full body for every probe. The scanner intentionally sees raw
            // comments/strings exactly as body_contains_owner_call does.
            for call_name in lexical_body_call_names(&test.body) {
                push_index(&mut candidates.by_call_name, call_name, test_index);
            }

            for assertion in &test.assertions {
                for token in &assertion.observed_tokens {
                    push_index(
                        &mut candidates.by_assertion_token,
                        token.clone(),
                        test_index,
                    );
                }
            }

            let lowered_name = test.name.to_ascii_lowercase();
            index_trigrams(
                &mut candidates.by_test_name_trigram,
                lowered_name.as_bytes(),
                test_index,
            );
            let normalized_path = normalize_path(&test.file);
            index_trigrams(
                &mut candidates.by_path_trigram,
                normalized_path.as_bytes(),
                test_index,
            );
            if let Some(stem) = cross_host_stem(&test.file)
                && !stem.is_empty()
            {
                push_index(&mut candidates.by_test_stem, stem, test_index);
            }
            if let Some(stem) = module_stem(&test.file)
                && cross_host_stem(&test.file).as_ref() != Some(&stem)
            {
                push_index(&mut candidates.by_test_stem, stem, test_index);
            }
        }
        candidates.common_tokens = CommonTestTokens::new(index.tests());
        candidates.unseen_reach = super::UnseenReachNames::build(index);
        candidates.blanket_proxy_call_names =
            super::transitive_reach::blanket_proxy_call_names_by_owner(index).clone();

        candidates
    }

    /// The run-scoped per-file `use` scan shared by every probe classified
    /// against this index.
    pub(in crate::analysis) fn file_use_statements(&self) -> &super::FileUseStatements {
        &self.file_use_statements
    }

    pub(in crate::analysis) fn implicit_expansion(&self) -> &super::ImplicitExpansionMemo {
        &self.implicit_expansion
    }

    pub(in crate::analysis) fn owner_pin_syntax(&self) -> &super::OwnerPinSyntax {
        &self.owner_pin_syntax
    }

    /// Pays the workspace macro-site scan once, ahead of the classify
    /// workers (#9211). Call it on a classify-pool thread before any probe is
    /// queued.
    pub(in crate::analysis) fn prime_workspace_macro_scan(&self, index: &RustIndex) {
        self.owner_pin_syntax.prime_workspace_macro_scan(index);
    }

    /// The run-scoped generic-dispatch reach over `index` (#16041).
    pub(in crate::analysis) fn generic_dispatch(
        &self,
        index: &RustIndex,
        workspace_complete: bool,
    ) -> &super::GenericDispatchReach {
        self.generic_dispatch
            .get_or_init(|| super::GenericDispatchReach::build(index, workspace_complete))
    }

    pub(in crate::analysis) fn unseen_reach_names(&self) -> &super::UnseenReachNames {
        &self.unseen_reach
    }

    /// Record the root that probe paths are joined onto, so same-file
    /// matching strips it exactly instead of inferring the changed file from
    /// indexed path tails (#6791).
    pub(in crate::analysis) fn with_analysis_root(mut self, root: &Path) -> Self {
        self.analysis_root = Some(root.to_path_buf());
        self
    }

    /// Whether `probe` sits in a root build script no package source mounts:
    /// the exact answer the related-test gate uses (same root-relative path).
    pub(in crate::analysis) fn probe_in_unmounted_build_script(
        &self,
        probe: &Probe,
        owner_fn: Option<&FunctionSummary>,
        index: &RustIndex,
    ) -> bool {
        probe_index_path(
            &probe.location.file,
            self.analysis_root.as_deref(),
            owner_fn,
            index,
        )
        .is_some_and(|relative| root_build_script_unmounted(index, &relative))
    }

    /// #9871: the probe's file as the index keys it (root-relative), the same
    /// resolution the related-test gate uses.
    pub(in crate::analysis) fn probe_index_file(
        &self,
        probe: &Probe,
        index: &RustIndex,
    ) -> Option<std::path::PathBuf> {
        probe_index_path(
            &probe.location.file,
            self.analysis_root.as_deref(),
            None,
            index,
        )
        .map(std::path::PathBuf::from)
    }

    /// Record the production declarations the diff changes (#20854).
    pub(in crate::analysis) fn with_moved_expectations(
        mut self,
        moved: super::MovedExpectations,
    ) -> Self {
        self.moved_expectations = moved;
        self
    }

    pub(in crate::analysis) fn moved_expectations(&self) -> &super::MovedExpectations {
        &self.moved_expectations
    }

    /// Record which tests the diff adds or changes, so they lead their
    /// confidence tier (#8387). Never admits a test or raises a confidence.
    pub(in crate::analysis) fn with_diff_touched(
        mut self,
        diff_touched: super::DiffTouchedTests,
    ) -> Self {
        self.diff_touched = diff_touched;
        self
    }

    /// Record the files the diff changes (#20375).
    pub(in crate::analysis) fn with_changed_files(
        mut self,
        files: super::ChangedRustFiles,
    ) -> Self {
        self.changed_files = files;
        self
    }

    pub(in crate::analysis) fn changed_files(&self) -> &super::ChangedRustFiles {
        &self.changed_files
    }

    pub(in crate::analysis) fn diff_touched(&self) -> &super::DiffTouchedTests {
        &self.diff_touched
    }

    /// Record every changed file's line counts (#18826); `None` when the diff
    /// the adapter saw is not the whole diff.
    pub(in crate::analysis) fn with_changed_line_counts(
        mut self,
        counts: Option<super::ChangedLineCounts>,
    ) -> Self {
        self.changed_line_counts = counts;
        self
    }

    pub(in crate::analysis) fn changed_line_counts(&self) -> Option<&super::ChangedLineCounts> {
        self.changed_line_counts.as_ref()
    }

    /// Record the diff's changed constants for the value-flow check.
    pub(in crate::analysis) fn with_changed_consts(
        mut self,
        changed_consts: super::ChangedConsts,
    ) -> Self {
        self.changed_consts = changed_consts;
        self
    }

    pub(in crate::analysis) fn changed_consts(&self) -> &super::ChangedConsts {
        &self.changed_consts
    }

    /// Record the diff-wide base-side macro rebinding answer (#14852).
    pub(in crate::analysis) fn with_base_may_rebind_trusted_macros(
        mut self,
        rebinds: bool,
    ) -> Self {
        self.base_may_rebind_trusted_macros = Some(rebinds);
        self
    }

    /// Record the run's module declaration reading (#14852).
    pub(in crate::analysis) fn with_module_declarations(
        mut self,
        modules: crate::analysis::diff::ModuleDeclarations,
    ) -> Self {
        self.module_declarations = Some(modules);
        self
    }

    /// #15104: record a module declaration reading of every index file that
    /// may declare a module or hold a gate outside one (#14952), for a run
    /// without a diff (a repo scan): no declaration changed.
    pub(in crate::analysis) fn with_unchanged_module_declarations(
        self,
        index: &crate::analysis::rust_index::RustIndex,
    ) -> Self {
        let modules = crate::analysis::diff::ModuleDeclarations::read(
            index
                .files()
                .iter()
                .filter(|(_, facts)| {
                    !facts.module_declarations.is_empty()
                        || crate::analysis::diff::may_declare_module(&facts.source)
                        || crate::analysis::diff::ModuleDeclarations::may_hold_outside_gate(
                            &facts.source,
                        )
                })
                .map(|(path, facts)| (path.as_path(), facts.data().source.as_ref())),
            std::iter::empty(),
        );
        self.with_module_declarations(modules)
    }

    /// The run's module declaration reading; an unread one when the run did
    /// not compute it.
    pub(in crate::analysis) fn module_declarations(
        &self,
    ) -> &crate::analysis::diff::ModuleDeclarations {
        static UNREAD: std::sync::LazyLock<crate::analysis::diff::ModuleDeclarations> =
            std::sync::LazyLock::new(crate::analysis::diff::ModuleDeclarations::unread);
        self.module_declarations.as_ref().unwrap_or(&UNREAD)
    }

    /// Whether the diff's base side may rebind `vec` or a standard assertion
    /// macro; yes when the run did not compute it.
    pub(in crate::analysis) fn base_may_rebind_trusted_macros(&self) -> bool {
        self.base_may_rebind_trusted_macros.unwrap_or(true)
    }

    /// Fold in the macro bindings of files a narrowed diff index withheld
    /// (#5320), so the owner-pin ambiguity unions match the full selection.
    pub(in crate::analysis) fn with_withheld_macro_bindings(
        mut self,
        withheld: super::WithheldMacroBindings,
    ) -> Self {
        self.owner_pin_syntax = std::mem::take(&mut self.owner_pin_syntax).with_withheld(withheld);
        self
    }

    /// Record what the diff edits for the followed owner names (#21350).
    pub(in crate::analysis) fn with_edited_files(mut self, edited: super::EditedFiles) -> Self {
        self.owner_pin_syntax =
            std::mem::take(&mut self.owner_pin_syntax).with_edited_files(edited);
        self
    }

    /// The run-scoped per-(test, owner) value facts shared by every probe
    /// classified against this index.
    pub(in crate::analysis) fn test_value_facts(&self) -> &super::TestValueFacts {
        &self.test_value_facts
    }

    /// The run-scoped #5830 caller-walk memo shared by every probe
    /// classified against this index (#7024).
    pub(in crate::analysis) fn owner_caller_names(
        &self,
    ) -> &super::super::classifier::OwnerCallerNames {
        &self.owner_caller_names
    }

    fn fmt_contexts(&self) -> &fmt_dispatch::FmtContextMemo {
        &self.fmt_contexts
    }

    /// The call's source line as code, read from this run's cached mask of
    /// the test's file (#13868). Falls back to the call fact's own text
    /// when the test file is not indexed.
    fn masked_call_line(
        &self,
        index: &RustIndex,
        test: &TestSummary,
        line: usize,
        text: &str,
    ) -> String {
        self.masked_call_lines.masked_line(index, test, line, text)
    }

    #[cfg(test)]
    fn masked_call_line_builds_for_test(&self) -> usize {
        self.masked_call_lines.builds_for_test()
    }

    #[cfg(test)]
    fn masked_call_line_calls_for_test(&self) -> usize {
        self.masked_call_lines.calls_for_test()
    }

    fn candidate_indices(
        &self,
        probe: &Probe,
        owner_fn: Option<&FunctionSummary>,
        helper_chain: Option<&super::helper_transfer::HelperChain>,
        seam_callee: Option<&str>,
    ) -> Vec<usize> {
        let owner_name = owner_fn
            .map(|function| function.name.as_str())
            .unwrap_or("");
        let probe_tokens = extract_identifier_tokens(&probe.expression);
        let file_name = normalized_file_stem(&probe.location.file);
        let mut selected = BTreeSet::new();
        let mut scan_all = false;

        if !owner_name.is_empty() {
            extend_bucket(
                &mut selected,
                self.by_call_name.get(owner_name).map(Vec::as_slice),
            );
            for proxy in self
                .blanket_proxy_call_names
                .get(owner_name)
                .map(Vec::as_slice)
                .unwrap_or(&[])
            {
                extend_bucket(
                    &mut selected,
                    self.by_call_name.get(proxy.as_str()).map(Vec::as_slice),
                );
            }

            let lowered_owner = owner_name.to_ascii_lowercase();
            if !extend_substring_bucket(
                &mut selected,
                &self.by_test_name_trigram,
                lowered_owner.as_bytes(),
            ) {
                scan_all = true;
            }
            // The one-pass raw-body call-name scanner indexes ordinary ASCII
            // identifier tokens. Preserve Unicode/raw-identifier correctness
            // by falling back rather than assuming a missing lexical call.
            if !owner_name
                .bytes()
                .all(|byte| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_')
            {
                scan_all = true;
            }
        }

        // A changed `Display`/`Debug` `fmt` is reached through formatting
        // that never spells `fmt`.
        if owner_fn.is_some_and(fmt_dispatch::is_fmt_dispatch_owner) {
            selected.extend(self.fmt_dispatch_tests.iter().copied());
        }
        if owner_fn.is_some_and(equality_dispatch::has_partial_eq_shape) {
            extend_bucket(&mut selected, Some(self.by_equality_assert.as_slice()));
        }
        // Operator, loop, scope-end, `str::parse` and `.into()` syntax has no token worth
        // indexing; same-file tests of such an impl are scanned in full.
        if owner_fn.is_some_and(implicit_dispatch::has_implicit_shape) {
            scan_all = true;
        }

        if owner_fn.is_none() {
            for token in probe_tokens
                .iter()
                .filter(|token| token.len() >= ASSERTION_TOKEN_MIN_LEN)
            {
                extend_bucket(
                    &mut selected,
                    self.by_assertion_token.get(token).map(Vec::as_slice),
                );
            }
        }

        // The raw stem and the module stem (`serialize` for `serialize/mod.rs`)
        // both feed the prefilter, which only narrows and must stay a superset
        // of what `find_related_tests` matches.
        for probe_stem in [
            cross_host_stem(&probe.location.file),
            module_stem(&probe.location.file),
        ]
        .into_iter()
        .flatten()
        .filter(|stem| !stem.is_empty())
        {
            for stem in [
                probe_stem.clone(),
                format!("{probe_stem}_test"),
                format!("{probe_stem}_tests"),
            ] {
                extend_bucket(
                    &mut selected,
                    self.by_test_stem.get(&stem).map(Vec::as_slice),
                );
            }
        }

        let module_name = module_stem(&probe.location.file).unwrap_or_default();
        for name in [&file_name, &module_name] {
            if !name.is_empty()
                && !extend_substring_bucket(&mut selected, &self.by_path_trigram, name.as_bytes())
            {
                scan_all = true;
            }
        }

        for token in probe_tokens.iter().filter(|token| token.len() > 2) {
            let lowered = token.to_ascii_lowercase();
            // len() > 2 guarantees at least one byte trigram.
            let _ = extend_substring_bucket(
                &mut selected,
                &self.by_test_name_trigram,
                lowered.as_bytes(),
            );
        }

        if let Some(chain) = helper_chain {
            for hop in &chain.hops {
                extend_bucket(
                    &mut selected,
                    self.by_call_name
                        .get(hop.caller.name.as_str())
                        .map(Vec::as_slice),
                );
                // A hop whose caller is a `Display`/`Debug` `fmt` is reached
                // through formatting that never spells `fmt` (#8999).
                if fmt_dispatch::is_fmt_dispatch_owner(&hop.caller) {
                    selected.extend(self.fmt_dispatch_tests.iter().copied());
                }
            }
        }

        if let Some(callee) = seam_callee {
            extend_bucket(
                &mut selected,
                self.by_call_name.get(callee).map(Vec::as_slice),
            );
        }

        if scan_all {
            self.all_tests.clone()
        } else {
            selected.into_iter().collect()
        }
    }

    fn function_indices(&self, name: &str) -> &[usize] {
        self.by_function_name
            .get(unraw_identifier(name))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

fn push_index<K: Ord>(map: &mut BTreeMap<K, Vec<usize>>, key: K, index: usize) {
    let bucket = map.entry(key).or_default();
    if bucket.last().copied() != Some(index) {
        bucket.push(index);
    }
}

fn index_trigrams(
    map: &mut BTreeMap<[u8; RELATION_TRIGRAM_WIDTH], Vec<usize>>,
    text: &[u8],
    index: usize,
) {
    for window in text.windows(RELATION_TRIGRAM_WIDTH) {
        let key = [window[0], window[1], window[2]];
        push_index(map, key, index);
    }
}

/// Add a conservative substring candidate bucket.
///
/// A query shorter than the trigram width cannot be represented, so callers
/// must use the full-set fallback. For longer queries the first trigram is a
/// necessary condition for substring containment; the existing exact contains
/// check below remains authoritative.
fn extend_substring_bucket(
    selected: &mut BTreeSet<usize>,
    map: &BTreeMap<[u8; RELATION_TRIGRAM_WIDTH], Vec<usize>>,
    query: &[u8],
) -> bool {
    if query.len() < RELATION_TRIGRAM_WIDTH {
        return false;
    }
    let key = [query[0], query[1], query[2]];
    extend_bucket(selected, map.get(&key).map(Vec::as_slice));
    true
}

fn extend_bucket(selected: &mut BTreeSet<usize>, bucket: Option<&[usize]>) {
    if let Some(bucket) = bucket {
        selected.extend(bucket.iter().copied());
    }
}

/// Extract the identifier tokens that the existing raw-body fallback
/// would accept as call-shaped names. This is the same boundary rule as
/// body_contains_owner_call for ordinary Rust identifiers: the whole token
/// must be followed only by whitespace and an opening parenthesis. Comments
/// and strings remain visible because the existing fallback also examines raw
/// body text.
fn lexical_body_call_names(body: &str) -> BTreeSet<String> {
    let bytes = body.as_bytes();
    let is_ident = |at: usize| crate::analysis::is_name_byte_at(bytes, at);
    let mut names = BTreeSet::new();
    let mut cursor = 0usize;

    while cursor < bytes.len() {
        let starts_ident = is_ident(cursor) && (cursor == 0 || !is_ident(cursor - 1));
        if !starts_ident {
            cursor += 1;
            continue;
        }

        let start = cursor;
        cursor += 1;
        while is_ident(cursor) {
            cursor += 1;
        }
        let end = cursor;
        // Mirror `body_contains_owner_call`'s `trim_start()` exactly: the
        // legacy scanner accepts any Unicode whitespace before the call
        // parenthesis, so indexing with an ASCII-only whitespace skip could
        // drop a candidate the full scan still finds.
        if body[end..].trim_start().starts_with('(') {
            names.insert(body[start..end].to_string());
        }
    }

    names
}

/// #3714: the converted callee of a wrapper error seam
/// (`callee(..).map_err(..)` whose changed expression carries no parseable
/// variant), for error-shaped probes. A test whose captured calls include
/// this callee reaches the changed behavior through the wrapper even when
/// its name carries no owner or probe-token affinity — the name-anchored
/// weak-signal gate would otherwise leave the seam with no related tests at
/// all. A parseable variant (`Err(Type::Variant)`) means the changed
/// expression IS the variant identity; the pre-existing variant-bound paths
/// own attribution there, so this returns `None`.
fn wrapper_seam_callee(probe: &Probe) -> Option<(String, Option<String>)> {
    if !matches!(
        probe.family,
        crate::domain::ProbeFamily::ErrorPath | crate::domain::ProbeFamily::ReturnValue
    ) {
        return None;
    }
    if super::text::exact_error_variant(&probe.expression).is_some() {
        return None;
    }
    let trimmed = probe.expression.trim();
    let trimmed = trimmed
        .strip_prefix("return ")
        .unwrap_or(trimmed)
        .trim_start();
    // The conversion applied to the seam's result is the LAST top-level
    // `.map_err`: an argument may carry its own nested conversion whose
    // receiver is not the seam callee (#3714 round-1 review, devin ik).
    // Harmless outer grouping is stripped by the shared scanner, so the
    // conversion index refers to the same string the chain is cut from
    // (#3714 round-2 review, devin hGdAZ).
    let unwrapped = super::reveal::without_harmless_outer_groups(trimmed);
    let conversion = super::reveal::last_top_level_map_err_dot(unwrapped)?;
    // The chain itself may be parenthesized (`(try_x(raw)).map_err(..)`);
    // strip its own outer grouping before the head extraction
    // (#3714 round-2 review, devin hGdAZ).
    let chain = super::reveal::without_harmless_outer_groups(unwrapped[..conversion].trim_end());
    // The converted callee is the identifier of the LAST top-level call in
    // the chain: an identifier at bracket depth zero immediately followed by
    // `(`. Chains (`self.client().try_x(..)`) resolve to the innermost hop,
    // statement labels and braced blocks before the call are skipped, and a
    // bare value receiver (`value.map_err(..)`, no call) yields no candidate
    // and fails closed.
    let bytes = chain.as_bytes();
    let mut depth = 0isize;
    let mut best: Option<&str> = None;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => {
                if depth == 0 {
                    // Skip balanced turbofish/generic argument lists and
                    // `::` separators ending before the paren
                    // (`parse::<View<'_>>(raw)` -> `parse`,
                    // `try_parse_summary::<'a>(raw)` -> `try_parse_summary`).
                    let mut name_end = index;
                    loop {
                        if name_end > 0 && bytes[name_end - 1] == b'>' {
                            let mut angle = 0isize;
                            let mut scan = name_end;
                            let mut matched = false;
                            while scan > 0 {
                                scan -= 1;
                                match bytes[scan] {
                                    b'>' => angle += 1,
                                    b'<' => {
                                        angle -= 1;
                                        if angle == 0 {
                                            name_end = scan;
                                            matched = true;
                                            break;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if matched {
                                continue;
                            }
                        }
                        if name_end >= 2 && &bytes[name_end - 2..name_end] == b"::" {
                            name_end -= 2;
                            continue;
                        }
                        break;
                    }
                    if let Some(name_start) = chain[..name_end]
                        .char_indices()
                        .rev()
                        // Keep the `::` path so the qualifier is available to
                        // the namesake check; a `.` or `)` still ends it.
                        .take_while(|(_, ch)| {
                            crate::analysis::is_name_letter(ch) || *ch == '_' || *ch == ':'
                        })
                        .map(|(position, _)| position)
                        .last()
                    {
                        // A leading `::` or a qualified-self call
                        // (`<T as Tr>::f`) leaves leading colons; trim them so
                        // the bare path still passes the first-character check.
                        let name = chain[name_start..name_end].trim_start_matches(':');
                        if name
                            .chars()
                            .next()
                            .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
                        {
                            best = Some(name);
                        }
                    }
                }
                depth += 1;
            }
            b')' => depth -= 1,
            _ => {}
        }
        index += 1;
    }
    best.map(|name| {
        let (qualifier, name) = name
            .rsplit_once("::")
            .map_or((None, name), |(qualifier, name)| {
                (Some(qualifier.to_string()), name)
            });
        (name.to_string(), qualifier)
    })
}

/// Whether a same-named local definition or `let` binding defeats this call
/// site under the active shadow authority (#3727, #19929).
fn call_site_shadows_callee(
    shadow_authority: ShadowAuthority<'_>,
    masked_body: &str,
    stored_body: &str,
    start_line: usize,
    callee: &str,
    call: &crate::analysis::facts::CallFact,
) -> bool {
    let body_line = call.line.saturating_sub(start_line);
    let call_offset =
        direct_call_start_offset_in_body(stored_body, body_line, callee, call.text.as_ref());
    match call_offset {
        Some(offset) => {
            shadow_authority.body_shadows_call_at(masked_body, callee, offset, body_line)
        }
        None => shadow_authority.body_shadows_callee_at_line(masked_body, callee, body_line),
    }
}

/// Whether a captured call's explicit qualifier conflicts with the wrapper's
/// qualified callee. A call with no qualifier, or the same qualifier, does
/// not conflict; a different qualifier names another function (#5335).
fn call_qualifier_conflicts(text: &str, name: &str, wrapper_qualifier: Option<&str>) -> bool {
    let Some(wrapper_qualifier) = wrapper_qualifier else {
        return false;
    };
    // The call side keeps only the last segment, so compare the wrapper's
    // last segment too: `crate::strict::decode` and `strict::decode` name the
    // same terminal module here (#5335).
    let wrapper_qualifier = wrapper_qualifier
        .rsplit("::")
        .next()
        .unwrap_or(wrapper_qualifier);
    // A relative path keyword does not name a specific module, so it cannot
    // distinguish the wrapper from a concrete-qualified call (#5335).
    if matches!(wrapper_qualifier, "Self" | "self" | "super" | "crate") {
        return false;
    }
    for (index, _) in text.match_indices(name) {
        let before = text[..index].chars().next_back();
        let after = text[index + name.len()..].trim_start();
        if before.is_some_and(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
            || !after.starts_with('(')
        {
            continue;
        }
        let prefix = text[..index].trim_end();
        if let Some(prefix) = prefix.strip_suffix("::") {
            let qualifier = prefix
                .char_indices()
                .rev()
                .take_while(|(_, ch)| crate::analysis::is_name_letter(ch) || *ch == '_')
                .map(|(position, _)| position)
                .last()
                .map(|start| &prefix[start..]);
            if let Some(qualifier) = qualifier {
                // A relative path keyword on either side does not name a
                // specific module, so it cannot distinguish the wrapper from
                // the call (#5335).
                if matches!(qualifier, "Self" | "self" | "super" | "crate") {
                    continue;
                }
                if qualifier != wrapper_qualifier {
                    return true;
                }
            }
        }
    }
    false
}

#[derive(Clone, Copy)]
enum RelatedTestCandidates<'a> {
    Indexed(&'a RelatedTestCandidateIndex),
    #[cfg(test)]
    FullScan,
}

#[cfg(test)]
pub(in crate::analysis) fn find_related_tests<'a>(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    index: &'a RustIndex,
    workspace_complete: bool,
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
) -> Vec<(&'a TestSummary, RelationReason)> {
    let candidate_index = RelatedTestCandidateIndex::new(index);
    let indexed = find_related_tests_with_candidate_index(
        probe,
        owner_fn,
        index,
        workspace_complete,
        helper_chain,
        dependency_edges,
        &candidate_index,
    );
    let full_scan = find_related_tests_with_candidates(
        probe,
        owner_fn,
        index,
        workspace_complete,
        helper_chain,
        dependency_edges,
        RelatedTestCandidates::FullScan,
    );

    let parity_rows = |related: &[(&TestSummary, RelationReason)]| {
        related
            .iter()
            .map(|(test, reason)| {
                (
                    normalize_path(&test.file),
                    test.name.clone(),
                    test.start_line,
                    *reason,
                    reason.confidence(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        parity_rows(&indexed),
        parity_rows(&full_scan),
        "indexed related-test candidate selection diverged from the independent full-scan oracle for probe: {}",
        probe.expression
    );

    indexed
}

pub(in crate::analysis) fn find_related_tests_with_candidate_index<'a>(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    index: &'a RustIndex,
    workspace_complete: bool,
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    candidate_index: &RelatedTestCandidateIndex,
) -> Vec<(&'a TestSummary, RelationReason)> {
    find_related_tests_with_candidates(
        probe,
        owner_fn,
        index,
        workspace_complete,
        helper_chain,
        dependency_edges,
        RelatedTestCandidates::Indexed(candidate_index),
    )
}

/// [`find_related_tests_with_candidate_index`] that also names the tests only
/// a helper-built value connects to the change (#5334).
#[allow(
    clippy::too_many_arguments,
    reason = "the related-test finder's explicit inputs and the route switch"
)]
pub(in crate::analysis) fn find_related_tests_marking_helper_values<'a>(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    index: &'a RustIndex,
    workspace_complete: bool,
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    candidate_index: &RelatedTestCandidateIndex,
    helper_values: bool,
) -> RelatedWithHelperValues<'a> {
    let mut helper_value_only = Vec::new();
    let related = collect_related_tests(
        probe,
        owner_fn,
        index,
        workspace_complete,
        helper_chain,
        dependency_edges,
        RelatedTestCandidates::Indexed(candidate_index),
        helper_values.then_some(&mut helper_value_only),
    );
    RelatedWithHelperValues {
        related,
        helper_value_only,
    }
}

/// Related tests, and which of them are related only by a helper-built value.
pub(in crate::analysis) struct RelatedWithHelperValues<'a> {
    pub(in crate::analysis) related: Vec<(&'a TestSummary, RelationReason)>,
    pub(in crate::analysis) helper_value_only: Vec<&'a TestSummary>,
}

/// A helper-chain hop whose caller is a `Display`/`Debug` `fmt` owner (#8999):
/// the caller, the indexed functions named like it (the exactly-one-impl gate)
/// and its memoized dispatch context.
/// #20090: the test's own format strings and those of every workspace
/// function it calls use plain placeholders only, so no formatter option
/// (width, precision, `#`, sign, zero padding) is set when it formats.
fn test_sets_no_format_option(test: &TestSummary, index: &RustIndex) -> bool {
    fmt_option_branch::formats_without_options(&test.body)
        && test.calls.iter().all(|call| {
            index
                .functions()
                .iter()
                .filter(|function| function.name == call.name)
                .all(|function| fmt_option_branch::formats_without_options(&function.body))
        })
}

struct FmtEntryHop<'a> {
    caller: &'a FunctionSummary,
    /// The caller's impl self type, for the entity-identity refusals.
    self_type: String,
    /// #20090: every call below this hop sits in a block of the `fmt` body
    /// that runs only when a formatter option is set.
    needs_format_option: bool,
    same_name_ids: Vec<&'a str>,
    context: std::sync::Arc<Option<fmt_dispatch::FmtContext>>,
}

/// A helper-chain hop whose caller is a plain inherent method (#8999): the
/// public entry a test reaches as `value.method(..)` without naming the helper.
struct MethodEntryHop<'a> {
    caller: &'a FunctionSummary,
    /// The caller's impl self type, for receiver binding and the
    /// entity-identity refusals.
    self_type: String,
    identity: super::call_identity::OwnerCallIdentity,
    /// #5330: the caller delegates to the free function of its own name, the
    /// one entry whose receivers a test factory's return type may type.
    namesake: bool,
}

/// #5334: a helper-chain hop whose caller is an inherent associated function
/// without a receiver (`Version::parse(text)`): the public entry a test reaches
/// as the spelled path `Type::name(..)`.
struct AssocEntryHop<'a> {
    caller: &'a FunctionSummary,
    /// `None` when the type's declaration does not settle by its path; the
    /// entry is then read by its type's name alone (#21301).
    identity: Option<super::call_identity::OwnerCallIdentity>,
}

/// #18589: a helper-chain hop whose caller is a trait impl method taking
/// `self` (heck's `impl ToKebabCase for str { fn to_kebab_case(&self) }`).
struct TraitEntryHop<'a> {
    caller: &'a FunctionSummary,
    /// The caller's impl self type, for receiver typing and the
    /// entity-identity refusals.
    self_type: String,
}

fn find_related_tests_with_candidates<'a>(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    index: &'a RustIndex,
    workspace_complete: bool,
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    candidates: RelatedTestCandidates<'_>,
) -> Vec<(&'a TestSummary, RelationReason)> {
    collect_related_tests(
        probe,
        owner_fn,
        index,
        workspace_complete,
        helper_chain,
        dependency_edges,
        candidates,
        None,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "the related-test finder's explicit inputs and its one mark list"
)]
fn collect_related_tests<'a>(
    probe: &Probe,
    owner_fn: Option<&FunctionSummary>,
    index: &'a RustIndex,
    workspace_complete: bool,
    helper_chain: Option<&super::helper_transfer::HelperChain>,
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    candidates: RelatedTestCandidates<'_>,
    mut helper_value_only: Option<&mut Vec<&'a TestSummary>>,
) -> Vec<(&'a TestSummary, RelationReason)> {
    let reads_helper_values = helper_value_only.is_some();
    let mut related: Vec<(&TestSummary, RelationReason)> = Vec::new();
    let owner_name = owner_fn.map(|f| f.name.as_str()).unwrap_or("");
    // A language keyword (`return`, `while`) names no behavior: relating a
    // test through it linked `ready_return` / `wait_while` to any uncalled
    // owner (#9172).
    let probe_tokens: Vec<String> = extract_identifier_tokens(&probe.expression)
        .into_iter()
        .filter(|token| !RUST_KEYWORDS.contains(&token.as_str()))
        .collect();
    // #3714: the converted callee of a wrapper error seam, if any. A test
    // whose captured calls name it relates weakly (SeamCalleeCall) when no
    // name or file signal fires.
    let seam_callee = wrapper_seam_callee(probe);
    // Module identity, not the bare file stem: `serialize/mod.rs` is module
    // `serialize`, and a crate root (`lib.rs`, `main.rs`) names no module, so
    // `tokenizer/mod.rs` tests are not related to a `serialize/mod.rs` change
    // through the shared stem `mod` (#5395).
    let file_name = module_stem(&probe.location.file).unwrap_or_default();
    let analysis_root = match candidates {
        RelatedTestCandidates::Indexed(candidate_index) => candidate_index.analysis_root.as_deref(),
        #[cfg(test)]
        RelatedTestCandidates::FullScan => None,
    };
    let probe_path = probe_index_path(&probe.location.file, analysis_root, owner_fn, index);
    // #9173: a root build script is unreachable from package tests unless one
    // really mounts it; see `root_build_script_unmounted`.
    if probe_path
        .as_deref()
        .is_some_and(|relative| root_build_script_unmounted(index, relative))
    {
        return Vec::new();
    }
    let owner_package_prefix = owner_fn.and_then(|owner| package_prefix(&owner.file));

    // #2971 ambiguity rule: a call to `owner_name` can bypass the
    // package-prefix guard only when (a) the owner name is unique in the
    // workspace AND (b) the index spans the whole workspace. When multiple
    // crates define functions with the same name, a bare call in crate_b
    // calling `score()` cannot be attributed to crate_a::score — that is the
    // token-coincidence false-exposed family.
    //
    // (b) is not a property of the analysis mode. The diff path indexes only
    // the changed files whenever `include_unchanged_tests` is false — Deep and
    // Ready included — and only the changed packages under Draft/Fast, so a
    // same-named function in an unindexed file is absent from the count and
    // the name would falsely appear unique. The caller therefore derives
    // `workspace_complete` from the file selection that actually built the
    // index, and anything narrower fails closed. This follows the
    // owner_shape.rs precedent of scanning index.functions() for same-name
    // collision.
    //
    // #2972: the same scan also records the nearest-manifest identity of
    // every same-named definition, so the dependency-edge admit below can
    // refuse when a same-named definition shadows the owner in (or near)
    // the calling test's own package. Files that no discovered manifest
    // directory covers (`None`) are tracked separately: an unplaceable
    // same-named definition can never be refuted as the call target. The
    // whole scan is skipped when the workspace index is incomplete — the
    // uniqueness bypass stays off and the admit requires completeness, so
    // the counts would be unused.
    let mut same_name_function_count = 0usize;
    let mut same_name_definition_manifests: BTreeSet<String> = BTreeSet::new();
    let mut same_name_unattributed_definition = false;
    // #4558: the definitions themselves, so a type-path call `T::name(` can
    // set aside those defined outside any impl of `T`.
    let mut same_name_definitions: Vec<&FunctionSummary> = Vec::new();
    // #6617: a narrowed index still scans when a dependency-edge context
    // exists, for the inherent type-path admit's competitor check. The
    // uniqueness bypass and the bare-call admit stay gated on
    // `workspace_complete` below, so a partial count never feeds them.
    if (workspace_complete || dependency_edges.is_some()) && !owner_name.is_empty() {
        let mut record_same_name = |function: &'a FunctionSummary| {
            same_name_function_count += 1;
            same_name_definitions.push(function);
            match dependency_edges.and_then(|context| {
                nearest_manifest_identity(context.manifest_dir_prefixes, &function.file)
            }) {
                Some(manifest) => {
                    same_name_definition_manifests.insert(manifest);
                }
                None => same_name_unattributed_definition = true,
            }
        };
        match candidates {
            RelatedTestCandidates::Indexed(candidate_index) => {
                for &function_index in candidate_index.function_indices(owner_name) {
                    record_same_name(index.functions().at(function_index));
                }
            }
            #[cfg(test)]
            RelatedTestCandidates::FullScan => {
                for function in &index.functions() {
                    if unraw_identifier(&function.name) == unraw_identifier(owner_name) {
                        record_same_name(function);
                    }
                }
            }
        }
    }
    let owner_name_is_unique = workspace_complete && same_name_function_count == 1;
    // #11199: an inherent `Type::method` path value a helper runs. Established
    // once per probe; it needs the owner's same-named definitions to prove no
    // other impl or type could be the target of the path.
    let path_arg_owner = owner_fn.and_then(|owner| {
        if owner_name.is_empty()
            || !matches!(owner.item.container, FunctionContainer::Inherent { .. })
        {
            return None;
        }
        let same_name: Vec<&FunctionSummary> = match candidates {
            RelatedTestCandidates::Indexed(candidate_index) => candidate_index
                .function_indices(owner_name)
                .iter()
                .map(|&function_index| index.functions().at(function_index))
                .collect(),
            #[cfg(test)]
            RelatedTestCandidates::FullScan => index
                .functions()
                .iter()
                .filter(|function| unraw_identifier(&function.name) == unraw_identifier(owner_name))
                .collect(),
        };
        path_arg::PathArgOwner::new(owner, &same_name)
    });
    // #8999: a user `PartialEq::eq`/`ne` a comparison macro runs unnamed.
    let equality_owner = owner_fn.and_then(|owner| equality_dispatch::equality_owner(owner, index));
    // #9567: a user operator, `Iterator::next` or `Drop::drop` that syntax runs
    // unnamed.
    let implicit_owner = owner_fn.and_then(|owner| implicit_dispatch::implicit_owner(owner, index));
    // Same-crate trait impls share a method name (`size_hint` on WhileSome
    // and Combinations). The uniqueness bypass above only gates *cross-crate*
    // package-prefix filtering; this count is the receiver-identity gate
    // (#4760) and uses whatever the index actually contains.
    let indexed_same_name_ids: Vec<&str> = if owner_name.is_empty() {
        Vec::new()
    } else {
        match candidates {
            RelatedTestCandidates::Indexed(candidate_index) => candidate_index
                .function_indices(owner_name)
                .iter()
                .map(|&function_index| index.functions().at(function_index).id.0.as_str())
                .collect(),
            #[cfg(test)]
            RelatedTestCandidates::FullScan => index
                .functions()
                .iter()
                .filter(|function| unraw_identifier(&function.name) == unraw_identifier(owner_name))
                .map(|function| function.id.0.as_str())
                .collect(),
        }
    };

    // #6292/#6537: a module-level owner with same-named module-level rivals
    // in its package is told apart by the call's spelled path. A test whose
    // every call of the name settles on a rival relates through no signal.
    // The identity is shared per analysis run (#7716): its construction and
    // its per-test memo would otherwise repeat for every probe.
    let call_identity = owner_fn
        .filter(|_| indexed_same_name_ids.len() > 1)
        .and_then(|owner| super::call_identity::shared_owner_call_identity(index, owner));

    // For module-level struct/field probes (owner_fn is None) derive the package
    // prefix from the probe's source file so cross-crate spurious matches are
    // still filtered out.
    //
    // #7617: a relative probe path under `--root` is joined onto the root
    // (`ws/member/src/lib.rs`) while test paths are root-relative, so the
    // prefix comes from the root-relative `probe_path`. An absolute probe
    // keeps deriving no prefix, as before.
    let struct_package_prefix = if owner_fn.is_none() {
        if path_is_absolute_form(&probe.location.file) {
            package_prefix(&probe.location.file)
        } else {
            probe_path
                .as_deref()
                .and_then(|relative| package_prefix(Path::new(relative)))
        }
    } else {
        None
    };

    // #3235: an absolute owner/probe path without a `crates/` segment carries
    // no derivable package scope, and the old behavior treated that as "no
    // scoping needed", silently disabling the package guard. When the
    // candidate test's path is *also* absolute, a weak match cannot be scoped
    // at all, so fail closed: only the strong uniquely-owned call path (#2971)
    // may admit. A *relative* test file keeps current behavior — the
    // mixed-form companion flow (absolute probe, relative test files) is
    // production-pinned. A future producer that supplies absolute test paths
    // must carry an explicit relativization authority instead of relying on
    // ambient prefix stripping.
    let owner_scope_unscopable = owner_fn
        .is_some_and(|owner| owner_package_prefix.is_none() && path_is_absolute_form(&owner.file));
    let struct_scope_unscopable = owner_fn.is_none()
        && struct_package_prefix.is_none()
        && path_is_absolute_form(&probe.location.file);

    #[cfg(test)]
    let computed_common_tokens: CommonTestTokens;
    let common_tokens = match candidates {
        RelatedTestCandidates::Indexed(candidate_index) => &candidate_index.common_tokens,
        #[cfg(test)]
        RelatedTestCandidates::FullScan => {
            computed_common_tokens = CommonTestTokens::new(index.tests());
            &computed_common_tokens
        }
    };
    let common_tokens = common_tokens.for_package(
        owner_package_prefix
            .as_deref()
            .or(struct_package_prefix.as_deref()),
    );
    let common_words = &common_tokens.name_words;

    // Probe tokens that are long enough, and specific enough, to assert
    // ownership via assertion text. A token most assertions observe
    // (`format`, `owner` in this repository) ties no test to the probe.
    let long_probe_tokens: Vec<&str> = probe_tokens
        .iter()
        .filter(|t| t.len() >= ASSERTION_TOKEN_MIN_LEN)
        .filter(|t| !GENERIC_PROBE_TOKENS.contains(&t.as_str()))
        .filter(|t| !is_declaration_only_token(&probe.expression, t))
        .filter(|t| !common_tokens.assertion_tokens.contains(t.as_str()))
        .map(String::as_str)
        .collect();
    // #13843: a word that occurs in the probe only inside a string literal
    // is prose, not an identifier. Help text such as `summary: "Show
    // capability status per language"` shares `language` or `status` with
    // thousands of unrelated assertions, so such a word relates a test only
    // when its assertion quotes one of the probe's literals whole.
    let probe_literals = ProbeLiterals::new(&probe.expression);

    let candidate_indices = match candidates {
        RelatedTestCandidates::Indexed(candidate_index) => candidate_index.candidate_indices(
            probe,
            owner_fn,
            helper_chain,
            seam_callee.as_ref().map(|(name, _)| name.as_str()),
        ),
        #[cfg(test)]
        RelatedTestCandidates::FullScan => (0..index.tests().len()).collect(),
    };
    // Tests only the pre-#4434 substring rules relate (a probe token or the
    // source stem anywhere in a test name or path). They are kept only when
    // nothing else relates: an empty list reads as reach `No` and so
    // `no_static_path`, while these proximity-only tests keep reach `Weak`
    // for an owner that may be reached unseen (trait method, named caller).
    let mut substring_only_fallback = Vec::new();
    let owner_name_lc = owner_name.to_ascii_lowercase();
    let doctest_reaching = std::cell::OnceCell::new();
    // #13843: for a module-level probe (no named owner), a word found only
    // inside a string literal is prose; a test name that shares it (`status`,
    // `language`) is no tie, so it does not seed the name-token relation.
    let test_name_words: Vec<String> = probe_tokens
        .iter()
        .filter(|token| owner_fn.is_some() || probe_literals.code_tokens.contains(token.as_str()))
        .filter_map(|token| test_name_word_token(token, common_words))
        .collect();
    // #9260: the context depends only on (index, owner); the run-level memo
    // shares one build across every probe of the owner.
    let fmt_context: std::cell::OnceCell<std::sync::Arc<Option<fmt_dispatch::FmtContext>>> =
        std::cell::OnceCell::new();
    #[cfg(test)]
    let local_fmt_contexts;
    let fmt_contexts = match candidates {
        RelatedTestCandidates::Indexed(candidate_index) => candidate_index.fmt_contexts(),
        #[cfg(test)]
        RelatedTestCandidates::FullScan => {
            local_fmt_contexts = fmt_dispatch::FmtContextMemo::default();
            &local_fmt_contexts
        }
    };
    // #9329: a free-function owner reached through a method-hop chain cannot be
    // the target of a receiver call. A call fact whose only mention of the
    // owner's name is `x.name(..)` (a std `expected.to_string()` inside a test
    // helper) is not a call of the owner, so it neither relates a test by name
    // nor hides the chain entry's `helper_owner_call` relation.
    let receiver_calls_cannot_reach_owner = helper_chain
        .is_some_and(super::helper_transfer::chain_has_method_hop)
        && owner_fn.is_some_and(|owner| {
            owner.item.container == crate::analysis::facts::FunctionContainer::Free
        });
    // #8999: a changed helper whose only chain entry is a `Display`/`Debug`
    // `fmt` is reached by a test that formats a value of that impl's type
    // (`merge.to_string()`) without naming `fmt` or the helper. One entry per
    // fmt hop: the caller, the indexed functions named like it (the
    // exactly-one-impl gate) and the memoized context.
    // #8999: the changed line itself sits in code of the `Display`/`Debug`
    // `fmt` body that a syntactic reading proves never runs (a literal
    // `if false` block, after a `return`), so formatting a value of the type
    // does not run it and is not reach. A name-only call of the owner is a
    // separate signal and unchanged.
    let owner_line_is_dead_fmt_code = owner_fn.is_some_and(|owner| {
        fmt_dispatch::is_fmt_dispatch_owner(owner)
            // The probe path may be absolute and the owner's root-relative;
            // the owner must be the function that contains the probe line.
            && probe.location.file.ends_with(&owner.file)
            && fmt_live::line_is_dead(owner, probe.location.line)
    });
    // #20090: the changed line sits in a block of the `fmt` body that runs
    // only when the caller asked for a formatter option (the `else` of
    // `if f.width().is_none()`). A test that sets none does not run it.
    let owner_line_needs_format_option = owner_fn.is_some_and(|owner| {
        fmt_dispatch::is_fmt_dispatch_owner(owner)
            && probe.location.file.ends_with(&owner.file)
            && fmt_option_branch::line_needs_format_option(owner, probe.location.line)
    });
    let fmt_entry_hops: Vec<FmtEntryHop<'_>> = helper_chain
        .map(|chain| {
            chain
                .hops
                .iter()
                .enumerate()
                // Every hop from the helper up through the fmt caller must be
                // a direct call: a macro hop carries reach only, and a hop
                // below the fmt one is on the path the test's formatting runs.
                .filter(|(at, _)| chain.hops[..=*at].iter().all(|hop| !hop.through_macro))
                // Only a chain that reaches a `Display`/`Debug` `fmt` caller
                // is judged: the cheap owner check runs before the dead-code
                // reading, which re-parses each caller body.
                .filter(|(_, hop)| fmt_dispatch::is_fmt_dispatch_owner(&hop.caller))
                // A call that only sits in code a syntactic reading proves
                // never runs (`if false { bump(n) }`, after a `return`) is not
                // on the path the formatting executes, at any hop up to the
                // fmt caller. Unknown conditions stay live.
                .filter(|(at, _)| {
                    !(0..=*at).any(|hop_at| {
                        let callee = match hop_at {
                            0 => owner_name,
                            _ => chain.hops[hop_at - 1].caller.name.as_str(),
                        };
                        fmt_live::calls_only_in_dead_code(&chain.hops[hop_at].caller, callee)
                    })
                })
                .filter_map(|(at, hop)| {
                    let callee = match at {
                        0 => owner_name,
                        _ => chain.hops[at - 1].caller.name.as_str(),
                    };
                    Some(FmtEntryHop {
                        caller: &hop.caller,
                        needs_format_option: fmt_option_branch::calls_only_under_format_option(
                            &hop.caller,
                            callee,
                        ),
                        self_type: impl_self_type_name(&hop.caller.id.0)?,
                        same_name_ids: index
                            .functions()
                            .iter()
                            .filter(|function| function.name == hop.caller.name)
                            .map(|function| function.id.0.as_str())
                            .collect(),
                        context: fmt_contexts.context(index, &hop.caller),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // #8999: a changed helper whose chain enters a plain inherent method
    // (`VersionReq::matches`) is reached by a test that calls that method on a
    // receiver the test binds to the impl's self type. One entry per method
    // hop. Every hop from the helper up through the method must be a direct
    // call (a macro hop carries reach only), and the method's name must be
    // defined exactly once in the index, so `.matches(` cannot name another
    // type's method of the same name. A prefix with a module-qualified hop
    // uses only this stricter route; ordinary forwarders retain #9638's
    // receiver authority and cannot restore a refused qualified entry.
    let method_entry_hops: Vec<MethodEntryHop<'_>> = helper_chain
        .map(|chain| {
            chain
                .hops
                .iter()
                .enumerate()
                .filter(|(at, _)| {
                    let prefix = &chain.hops[..=*at];
                    prefix.iter().all(|hop| !hop.through_macro)
                        && prefix.iter().any(|hop| hop.module_qualified)
                })
                .map(|(at, hop)| (delegates_to_namesake(chain, at, owner_name), &hop.caller))
                .filter(|(namesake, caller)| {
                    matches!(
                        caller.item.container,
                        crate::analysis::facts::FunctionContainer::Inherent { .. }
                    ) && caller.item.has_self_param
                        && !fmt_dispatch::is_fmt_dispatch_owner(caller)
                        // #19010: the one function of its name, or the one
                        // inherent method of its name for its impl type.
                        && (super::helper_transfer::inherent_entry_is_unique(caller, index)
                            // #5330: or a method that delegates to the free
                            // function of its own name; a receiver call cannot
                            // run the free function, so the pair is not
                            // ambiguous.
                            || (*namesake
                                && super::helper_transfer::inherent_entry_type_is_unambiguous(
                                    index, caller,
                                )))
                })
                .filter_map(|(namesake, caller)| {
                    Some(MethodEntryHop {
                        caller,
                        namesake,
                        self_type: impl_self_type_name(&caller.id.0)?,
                        identity: super::call_identity::inherent_entry_type_identity(
                            index, caller,
                        )?,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // #5334: a chain whose entry is an inherent associated function without a
    // receiver (`impl Version { pub fn parse(text) }`), called by a test as the
    // spelled path `Version::parse(..)`. Every hop up through the entry is a
    // direct call, the entry is the one inherent function of its name on its
    // bare impl type, and no trait, trait impl or unplaced function shares the
    // name. The test's type name is bound by the same lexical authority the
    // receiver entry uses.
    let assoc_entry_hops: Vec<AssocEntryHop<'_>> = helper_chain
        .map(|chain| {
            chain
                .hops
                .iter()
                .enumerate()
                .filter(|(at, _)| {
                    chain.hops[..=*at]
                        .iter()
                        .all(|hop| !hop.through_macro && !hop.module_qualified)
                })
                .map(|(_, hop)| &hop.caller)
                .filter(|caller| {
                    !caller.item.has_self_param
                        && !caller.source_role.is_evidence_role()
                        && !caller
                            .attrs
                            .iter()
                            .chain(&caller.impl_attrs)
                            .any(|attr| attr.replace(' ', "").contains("cfg(test)"))
                })
                .filter_map(|caller| {
                    let identity = assoc_entry_identity(index, caller);
                    // #21301: an inherent entry whose type does not settle by
                    // its path is still read by its type's name.
                    let by_name = || {
                        matches!(caller.item.container, FunctionContainer::Inherent { .. })
                            && super::helper_transfer::inherent_entry_type_is_unambiguous(
                                index, caller,
                            )
                    };
                    (identity.is_some() || by_name()).then_some(AssocEntryHop { caller, identity })
                })
                .collect()
        })
        .unwrap_or_default();
    // #5334: a chain hop that is a free helper of a sibling module file of an
    // integration-test crate (`tests/util/mod.rs`), which the same-file
    // helper credit never lends. Every hop up through it is a direct call.
    let module_helper_hops: Vec<&FunctionSummary> = helper_chain
        .map(|chain| {
            chain
                .hops
                .iter()
                .enumerate()
                .filter(|(at, _)| chain.hops[..=*at].iter().all(|hop| !hop.through_macro))
                .map(|(_, hop)| &hop.caller)
                .filter(|caller| {
                    caller.item.container == FunctionContainer::Free
                        && caller.source_role
                            == crate::analysis::facts::FunctionSourceRole::Production
                })
                .collect()
        })
        .unwrap_or_default();
    // #18589: a chain entry that is a trait impl method taking `self`
    // (`impl ToKebabCase for str { fn to_kebab_case(&self) .. }`). The free
    // call route above cannot see a method call, and the inherent routes
    // refuse a trait impl. A test reaches such an entry only by calling it on
    // a receiver the strict typed trait receiver reading types as the impl's
    // self type, the same reading a changed trait impl method owner uses.
    let trait_entry_hops: Vec<TraitEntryHop<'_>> = helper_chain
        .map(|chain| {
            chain
                .hops
                .iter()
                .enumerate()
                // Every hop up to the entry is a direct call or the #18342
                // formatting dispatch hop (empty call text, right above a
                // `Display`/`Debug` `fmt`). An unexpanded macro-argument hop
                // may never call its callee, and a module-qualified hop keeps
                // the stricter inherent route, as `test_calls_method_entry`.
                .filter(|(at, _)| {
                    chain.hops[..=*at].iter().enumerate().all(|(below, hop)| {
                        !hop.module_qualified
                            && (!hop.through_macro
                                || (below > 0
                                    && hop.call_text.is_empty()
                                    && fmt_dispatch::is_fmt_dispatch_owner(
                                        &chain.hops[below - 1].caller,
                                    )))
                    })
                })
                .map(|(_, hop)| &hop.caller)
                .filter(|caller| {
                    matches!(caller.item.container, FunctionContainer::TraitImpl { .. })
                        && caller.item.has_self_param
                        && !caller.source_role.is_evidence_role()
                        && !fmt_dispatch::is_fmt_dispatch_owner(caller)
                        && !caller
                            .attrs
                            .iter()
                            .chain(&caller.impl_attrs)
                            .any(|attr| attr.replace(' ', "").contains("cfg(test)"))
                })
                .filter_map(|caller| {
                    Some(TraitEntryHop {
                        caller,
                        self_type: impl_self_type_name(&caller.id.0)?,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    #[cfg(test)]
    let full_scan_pin_syntax;
    let pin_syntax = match candidates {
        RelatedTestCandidates::Indexed(candidate_index) => candidate_index.owner_pin_syntax(),
        #[cfg(test)]
        RelatedTestCandidates::FullScan => {
            full_scan_pin_syntax = super::OwnerPinSyntax::default();
            &full_scan_pin_syntax
        }
    };
    // #15932: read once per owner; each test only adds its own crate.
    let owner_is_crate_private = std::cell::OnceCell::new();
    for test_index in candidate_indices {
        let test = index.test_at(test_index);
        // #15932: an integration test cannot name a function its crate does
        // not export, so neither a call of that name (it runs another
        // function) nor a test named after it is a relation to this owner.
        // The namesake call counts as no call at all: every other route (a
        // public entry on the helper chain, a method entry, an equality or
        // formatting dispatch) relates the test exactly as it would without
        // that call.
        let owner_is_out_of_reach = owner_fn.is_some_and(|owner| {
            super::call_identity::is_plain_integration_test(index, test)
                && *owner_is_crate_private.get_or_init(|| {
                    super::call_identity::owner_is_private_to_its_crate(index, owner)
                })
        });
        // Registration proves the callback, not its owner. Match the repo
        // path before any relation can lend evidence, and keep a later
        // policy-modified fact from falling through as an ordinary test.
        if index.is_registered_proptest(test)
            && (index.proptest_source(test).is_none()
                || owner_fn.is_none_or(|owner| {
                    !super::bound_free_owner_calls(index, owner, test, &test.body, pin_syntax)
                }))
        {
            continue;
        }
        // Compute calls_owner BEFORE the package-prefix guard so a cross-crate
        // test that genuinely calls a uniquely-named owner is not filtered out
        // before the strong signal can save it.
        let property_only_owner_call = match candidates {
            RelatedTestCandidates::Indexed(candidates) => candidates
                .property_only_calls
                .get(&test_index)
                .is_some_and(|names| names.contains(owner_name)),
            #[cfg(test)]
            RelatedTestCandidates::FullScan => {
                crate::analysis::extract::property_macros::property_only_call_names(&test.body)
                    .contains(owner_name)
            }
        };
        let spells_owner_name = !owner_name.is_empty()
            && !property_only_owner_call
            && if receiver_calls_cannot_reach_owner {
                // The body fallback must preserve the same free-call identity
                // as captured calls; a receiver spelling cannot restore it.
                test_calls_free_function(test, owner_name)
            } else {
                test.calls.iter().any(|call| call.name == owner_name)
                    || body_contains_owner_call(&test.body, owner_name)
            };
        // #21526: inherent/free call identity is enforced in
        // `owner_call_relation_reason` when the relation is chosen; keeping
        // `calls_owner_by_name` syntax-only here preserves SCIP admission for
        // cross-package field-receiver calls (`wrapper.widget.refresh()`).
        let calls_owner_by_name = spells_owner_name;
        // A formatting macro or `to_string()` on a value typed as the owner's
        // self type runs a changed `Display`/`Debug` `fmt` without naming it.
        let dispatches_to_fmt = !owner_line_is_dead_fmt_code
            && !(owner_line_needs_format_option && test_sets_no_format_option(test, index))
            && owner_fn.is_some_and(|owner| {
                let context = fmt_context.get_or_init(|| fmt_contexts.context(index, owner));
                Option::as_ref(context).is_some_and(|context| {
                    fmt_dispatch::test_dispatches_to_fmt(
                        test,
                        owner,
                        &indexed_same_name_ids,
                        context,
                    )
                })
            });
        // A doc example that only hands the function over by its name
        // (`.map(halver::half)`, #22144) spells no call whose path the doctest
        // reading below can settle, so it is related by that name alone.
        let calls_owner_by_name = calls_owner_by_name
            && (index.doctest_source(test).is_none()
                || body_contains_owner_call(&test.body, owner_name)
                || test
                    .calls
                    .iter()
                    .any(|call| call.name == owner_name && !is_passed_by_name(call)));
        // A doctest compiles as a separate crate. Its file and the spelling
        // of a free call cannot establish that it calls the library owner.
        // An inherent method needs a receiver of its own type, imported from
        // the library (#17427); that admission is its whole call identity.
        let doctest_calls_inherent_owner = calls_owner_by_name
            && index.doctest_source(test).is_some()
            && owner_fn.is_some_and(|owner| {
                doctest_method::doctest_calls_inherent_owner(index, owner, test)
            });
        if calls_owner_by_name
            && index.doctest_source(test).is_some()
            && !doctest_calls_inherent_owner
            && owner_fn.is_none_or(|owner| {
                owner.item.container != crate::analysis::facts::FunctionContainer::Free
                    || !super::call_identity::doctest_calls_free_owner(
                        index, owner, test, pin_syntax,
                    )
            })
        {
            continue;
        }
        // #16078: a test whose every call of the name is spelled through
        // another crate (`pricing::discount(..)`, `std::thread::sleep(..)`)
        // runs that crate's function. The call counts as no call of the
        // owner; every other route relates the test as it would without it.
        let calls_owner_by_name = calls_owner_by_name
            && !owner_fn.is_some_and(|owner| {
                super::call_identity::test_calls_only_name_other_crates(index, owner, test)
            });
        let calls_owner = (calls_owner_by_name && !owner_is_out_of_reach) || dispatches_to_fmt;
        // #8999: `assert_eq!(a, b)` over two values of the owner's type runs
        // the owner's `PartialEq::eq` with no call fact naming it. A distinct
        // signal from `calls_owner`: it bypasses none of the cross-package
        // guards below, so only an in-package, same-file test can use it.
        // Evaluated independently of `calls_owner`: a name-only `Other::eq`
        // call elsewhere in the test must not hide a real macro dispatch.
        let test_source = || {
            index
                .files()
                .get(&test.file)
                .map(|facts| facts.data().source.as_ref())
        };
        // Operator, loop and scope-end syntax (#9567) is the same kind of
        // unnamed owner call as an equality macro (#8999), so it shares the
        // signal.
        let equality_asserts_owner = !property_only_owner_call
            && match (owner_fn, equality_owner.as_ref(), implicit_owner.as_ref()) {
                (Some(owner), Some(equality), _) => {
                    equality_dispatch::test_asserts_equality_through_owner(
                        test,
                        owner,
                        equality,
                        test_source(),
                        index,
                    )
                }
                (Some(owner), None, Some(implicit)) => implicit_dispatch::test_reaches_owner(
                    test,
                    owner,
                    implicit,
                    test_source(),
                    index,
                ),
                _ => false,
            };
        // #3714: captured `calls` facts only — the same authority as
        // `calls_owner`. Never overrides owner attribution. A same-named
        // local definition or binding in the test body defeats the admit
        // (round-1 review, devin hC). #3714 round-2 (devin hIL0i): a `let`
        // binding only shadows uses at or after its own line, so the defeat
        // is positional for `let` shadows; `fn <callee>` items are hoisted
        // and defeat every call in the body. #3728 round-3 (coderabbit,
        // devin): comments and string contents are masked before the scans
        // so mentioned shapes never defeat real calls, and the shadow scans
        // run only after a callee-named captured call exists.
        // #3727 Slice A: the shadow AUTHORITY follows the file's producer
        // flag — parser-backed files decide from the test's parser-produced
        // fact fields; fallback files (or tests whose file is absent from
        // the index) run the byte-level lexical scanners byte-identically.
        // THE FLAG — not set emptiness — is the discriminator: a
        // parser-backed file can legitimately contain zero bindings, and
        // empty fact sets on parser-backed files are real "no shadow"
        // results.
        let test_file_is_parser_backed = index
            .files()
            .get(&test.file)
            .is_some_and(|file_facts| !file_facts.used_lexical_fallback);
        let shadow_authority = if test_file_is_parser_backed {
            ShadowAuthority::ParserBodyFacts {
                nested_fn_names: &test.nested_fn_names,
                let_bindings: &test.let_bindings,
            }
        } else {
            ShadowAuthority::LexicalMaskedBody
        };
        let calls_seam_callee = !calls_owner
            && seam_callee.as_ref().is_some_and(|(callee, qualifier)| {
                // Lazy gate (#3728 round-3 review, gemini): the shadow scans
                // run only after a callee-named captured call exists.
                if !test.calls.iter().any(|call| {
                    call.name == *callee
                        && !call_qualifier_conflicts(&call.text, callee, qualifier.as_deref())
                }) {
                    return false;
                }
                // Scan the comment-and-string-masked body via the shared
                // `mask_comments_and_strings` (char literals included) so a
                // same-named definition inside a comment, string, or char
                // literal can neither phantom-shadow a real call nor be
                // erased by a stray quote byte (#3728 round-3 review,
                // coderabbit + devin round-4). Masking preserves byte
                // layout, so body-relative shadow lines still align with
                // `test.start_line`-relative call lines. The parser-backed
                // authority ignores the masked body: its facts came from
                // real syntax, so comments and strings never became facts.
                let body = mask_comments_and_strings(&test.body);
                test.calls.iter().any(|call| {
                    call.name == *callee
                        // A call with an explicit qualifier that differs from
                        // the wrapper's qualified callee names another
                        // function, so it is not this seam's callee (#5335).
                        && !call_qualifier_conflicts(
                            &call.text,
                            callee,
                            qualifier.as_deref(),
                        )
                        && !call_site_shadows_callee(
                            shadow_authority,
                            &body,
                            &test.body,
                            test.start_line,
                            callee,
                            call,
                        )
                })
            });
        // #3296 review: the test-to-entry edge must also be a direct
        // free-function call site — a method or qualified call sharing
        // the entry's terminal name is not callee identity.
        let calls_helper_entry = helper_chain.is_some_and(|chain| {
            test.calls.iter().any(|call| {
                chain.hops.iter().enumerate().any(|(at, hop)| {
                    hop.caller.name == call.name
                        // #5330: a delegating method named like its callee is
                        // never called bare or by a crate path; a test reaches
                        // it only through the typed receiver route below.
                        && !delegates_to_namesake(chain, at, owner_name)
                        && entry_result_is_read(index, &hop.caller, owner_fn, probe)
                        && ((is_spaced_direct_call_site(
                            &masked_call_line_for(candidates, index, test, call.line, &call.text),
                            &hop.caller.name,
                        ) && imported_own_crate_prefix_is_bound_to_the_library(
                            index,
                            test,
                            &hop.caller,
                            call.line,
                        )) || own_crate_qualified_entry_call(
                            index,
                            test,
                            &hop.caller,
                            call.line,
                        ))
                        // #6780 Devin review: a test-local closure or nested
                        // fn named like the hop caller shadows it, so the
                        // call never reaches the helper.
                        && !super::helper_transfer::test_call_is_shadowed_for_entry(
                            index,
                            test,
                            &hop.caller,
                            call.line,
                        )
                })
            })
        });
        if calls_owner
            && !equality_asserts_owner
            && !calls_helper_entry
            && call_identity.as_ref().is_some_and(|identity| {
                identity.resolve_test(test, index) == super::CallTarget::Other
            })
        {
            continue;
        }
        // #14087: with or without a rival, a bare call that a test-local
        // `const`, `static` or tuple `struct` of the owner's name binds runs
        // that item, not the owner. A test that also calls another hop
        // caller of the helper chain keeps its relation; the test's own
        // name-only hop (its body spells the owner's name) is not one.
        if calls_owner
            && owner_fn.is_some_and(|owner| {
                super::call_identity::test_calls_only_a_local_value_item(index, owner, test)
            })
            && !helper_chain.is_some_and(|chain| {
                chain.hops.iter().any(|hop| {
                    !(hop.caller.file == test.file && hop.caller.start_line == test.start_line)
                        && test.calls.iter().any(|call| call.name == hop.caller.name)
                })
            })
        {
            continue;
        }

        // Token text discarded by a property macro cannot re-enter through
        // raw-body, test-name or file-name affinity. An independent ordinary
        // helper/seam route remains eligible and is judged by its usual owner.
        if property_only_owner_call && !calls_helper_entry && !calls_seam_callee {
            continue;
        }

        // #2971: Only apply the package-prefix guard to weak signals — tests
        // that do not directly call the owner, OR tests that call a bare name
        // that is ambiguous across crates. A cross-crate test that calls a
        // uniquely-named owner is genuinely related and must not be suppressed.
        //
        // #2972: the remaining way an ambiguous-name cross-crate call stays
        // related is GRAPH evidence — one captured, callable forward
        // path-dependency edge from the calling test's package to the owner's
        // package (nearest-manifest attributed on both sides), with no local
        // binding or shadowing definition competing for the bare call. The
        // `calls_owner` signal stays mandatory: an edge never admits on name
        // similarity alone, and no other weak signal can ride through it.
        // #17528: a receiver call on a value typed as the owner's type is
        // attributed by the receiver authority, not by the method's name,
        // so a dependent package's test keeps it when the name is shared.
        // Asked last, and only for a test every other admit refused.
        let typed_receiver_crosses_edge = || {
            calls_owner_by_name
                && !owner_is_out_of_reach
                && owner_fn.is_some_and(|owner| {
                    dependency_edges.is_some_and(|context| {
                        typed_dependency_receiver::typed_receiver_call_crosses_dependency_edge(
                            context,
                            owner,
                            test,
                            workspace_complete,
                            || {
                                indexed_owner_call_relation_reason(
                                    test,
                                    owner_fn,
                                    owner_name,
                                    &indexed_same_name_ids,
                                    index,
                                    false,
                                    workspace_complete,
                                )
                            },
                        )
                    })
                })
        };
        if let Some(prefix) = &owner_package_prefix
            && !normalize_path(&test.file).starts_with(prefix)
            && !(calls_owner && owner_name_is_unique)
            && !calls_helper_entry
            && !(calls_owner
                && owner_fn.is_some_and(|owner| {
                    dependency_edges.is_some_and(|context| {
                        dependency_edge_admits_owner_call(
                            context,
                            owner,
                            test,
                            &SameNameDefinitions {
                                manifests: &same_name_definition_manifests,
                                unattributed: same_name_unattributed_definition,
                                definitions: &same_name_definitions,
                            },
                            workspace_complete,
                        )
                    })
                }))
            && !(calls_owner
                && owner_fn.is_some_and(|owner| {
                    scip_reference_admits_owner_call(dependency_edges, owner, test, &owner.name)
                }))
            && !typed_receiver_crosses_edge()
        {
            continue;
        }
        // Apply the same package-prefix guard for the owner_fn=None path.
        if let Some(prefix) = &struct_package_prefix
            && !normalize_path(&test.file).starts_with(prefix)
        {
            continue;
        }
        // #3235: unscopable-absolute owner against an absolute test file —
        // no package comparison is possible, so weak matches fail closed.
        if owner_scope_unscopable
            && path_is_absolute_form(&test.file)
            && !(calls_owner && owner_name_is_unique)
        {
            continue;
        }
        if struct_scope_unscopable && path_is_absolute_form(&test.file) {
            continue;
        }

        // Signal: a test's assertion observed_tokens intersect the probe's
        // long-enough identifier tokens. Only fires when the probe has no named
        // function owner (i.e. it is a module-level struct/field), so it cannot
        // override the `calls_owner` path for function-bodied probes.
        let assertions_reference_owner = owner_fn.is_none()
            && !long_probe_tokens.is_empty()
            && test.assertions.iter().any(|oracle| {
                oracle.observed_tokens.iter().any(|obs_tok| {
                    obs_tok.len() >= ASSERTION_TOKEN_MIN_LEN
                        && long_probe_tokens.contains(&obs_tok.as_str())
                        && !is_declaration_only_token(&oracle.text, obs_tok)
                        && probe_literals.admits(obs_tok, &oracle.text)
                })
            });

        let test_name = test.name.to_ascii_lowercase();
        let same_test_file =
            same_test_file(&probe.location.file, probe_path.as_deref(), &test.file);
        // Keep the broad path-token association available to callers, but do
        // not publish it as file identity.  A short source stem such as
        // `config` can occur in unrelated test paths (for example
        // `reconfigure.rs`).
        let file_path_token_matches = test_path_names_probe_stem(&test.file, &file_name);
        // The owner's name must start a word of the test name, so `upscaled` does
        // not name `scale` (#21526) while `reminds_after_grace` still names
        // `remind`. Single-character owners keep the broader `contains` rule so a
        // nested `#[path]` helper chain is not dropped when the only test spelling
        // shares the letter (`strong` / `g`, #20044).
        let owner_name_in_test = !owner_name_lc.is_empty()
            && !owner_is_out_of_reach
            && if owner_name_lc.len() < 2 {
                test_name.contains(&owner_name_lc)
            } else if owner_name_lc.len() < 4 {
                // `newest` does not name `new`.
                test_name_has_word(&test_name, &owner_name_lc)
            } else {
                test_name_starts_word(&test_name, &owner_name_lc)
            };
        let token_in_test_name = test_name_words
            .iter()
            .any(|word| test_name_has_word(&test_name, word));
        let same_file_or_named =
            same_test_file || file_path_token_matches || owner_name_in_test || token_in_test_name;

        // #9982: a doctest is named for the item it documents and runs only
        // that item's example. Sharing a name token (`ready` from
        // `Poll::Ready`) with the changed expression relates it to nothing;
        // only a call, a helper or seam route, or an equality dispatch may.
        // The owner's own file adds nothing either: a library keeps the
        // examples of hundreds of functions in one file (#20306). There an
        // example stays when it documents or names a function that runs the
        // owner, and every example stays when the change has no resolved owner
        // to compare with. The route is read last: it is the one lookup here.
        let runs_owner_in_this_file = || {
            same_test_file
                && owner_fn.is_none_or(|owner| {
                    let reaching = doctest_reaching
                        .get_or_init(|| doctest_file_route::functions_reaching(index, owner));
                    doctest_file_route::doctest_runs_owner(index, owner, test, reaching)
                })
        };
        if !calls_owner
            && !equality_asserts_owner
            && !assertions_reference_owner
            && !calls_helper_entry
            && !calls_seam_callee
            && index.doctest_source(test).is_some()
            && !runs_owner_in_this_file()
        {
            continue;
        }

        // #3296 helper transfer: a test that calls a resolved hop's
        // caller directly reaches the owner through the bounded chain
        // (same authority the activation rows consume). The chain is
        // resolved once per probe above the test loop (#3296 review
        // M1 — the per-test re-resolution was O(tests x functions)).
        // A same-file or owner-named test that calls the entry keeps the
        // call relation (#6694, #6672): the typed chain is stronger
        // evidence than file proximity or a name token, and demoting it
        // let a tested wrapper's private helper read as file-level reach.
        // #8999: a fmt entry is judged separately from `calls_helper_entry`
        // so it never rides that signal's cross-package bypasses: only an
        // in-package test can use it.
        // Evaluated independently of `calls_owner`: an unrelated same-named
        // method call elsewhere in the test must not hide a real formatting
        // reach. The in-package check is explicit because a name-only owner
        // call can pass the package guard below.
        // One in-package rule for both entry routes (#8999).
        let test_in_owner_package = match &owner_package_prefix {
            Some(prefix) => normalize_path(&test.file).starts_with(prefix),
            // A root-package owner has no prefix. Only a test that is
            // itself outside every member package (`tests/..`, `src/..`
            // of the root) shares its package; a workspace member's
            // test, and any path that cannot be scoped, fails closed.
            None => {
                // `package_prefix` reads a later `/tests/` or `/src/` segment
                // as a package marker, so a root test at `src/tests/mod.rs`
                // would look like package `src/`. When the discovered
                // manifests are known, the package is the nearest manifest of
                // each file (a member under `examples/` or `tests/` has its
                // own manifest, so it is another package); the path shape is
                // only the fallback and fails closed.
                let same_manifest = dependency_edges.and_then(|context| {
                    let owner = owner_fn?;
                    Some(
                        nearest_manifest_identity(context.manifest_dir_prefixes, &test.file)?
                            == nearest_manifest_identity(
                                context.manifest_dir_prefixes,
                                &owner.file,
                            )?,
                    )
                });
                same_manifest.unwrap_or_else(|| package_prefix(&test.file).is_none())
                    && !path_is_absolute_form(&test.file)
                    && owner_fn.is_some_and(|owner| !path_is_absolute_form(&owner.file))
            }
        };
        // The indexed prefilter holds every owner some blanket impl entry
        // calls on `self`; any other owner skips the per-test function scan.
        let blanket_entry_possible = match candidates {
            RelatedTestCandidates::Indexed(candidate_index) => candidate_index
                .blanket_proxy_call_names
                .contains_key(owner_name),
            #[cfg(test)]
            RelatedTestCandidates::FullScan => true,
        };
        let reaches_owner_through_blanket_impl = workspace_complete
            && test_in_owner_package
            && blanket_entry_possible
            && owner_fn.is_some_and(|owner| {
                super::transitive_reach::test_reaches_trait_owner_through_blanket_impl(
                    test, owner, index,
                )
            });
        let dispatches_to_helper_fmt_entry = !calls_helper_entry
            && !property_only_owner_call
            && test_in_owner_package
            && fmt_entry_hops.iter().any(|entry| {
                !(entry.needs_format_option && test_sets_no_format_option(test, index))
                    && Option::as_ref(&entry.context).is_some_and(|context| {
                        fmt_dispatch::test_dispatches_to_fmt(
                            test,
                            entry.caller,
                            &entry.same_name_ids,
                            context,
                        )
                    })
                    && !impl_identity_is_shadowed(
                        test,
                        entry.caller,
                        &entry.self_type,
                        index
                            .files()
                            .get(&test.file)
                            .map(|facts| facts.data().source.as_ref()),
                        index,
                    )
            });
        // #5334: the same entry read with test-side helper values typed too.
        // Asked only where the rules above give no relation or only a
        // `weak_token_substring` one. It counts only below `fmt`: a changed
        // `fmt` (called by another `fmt`) is not related through a helper
        // value. The classifier keeps what it adds out of every finding these
        // rules relate to some test without it; callers that pass no mark list
        // never read it.
        let formats_a_helper_value = || {
            reads_helper_values
                && !calls_helper_entry
                && !property_only_owner_call
                && test_in_owner_package
                && !owner_fn.is_some_and(fmt_dispatch::is_fmt_dispatch_owner)
                && fmt_entry_hops.iter().any(|entry| {
                    Option::as_ref(&entry.context).is_some_and(|context| {
                        fmt_dispatch::test_dispatches_to_fmt_with_helpers(
                            test,
                            entry.caller,
                            &entry.same_name_ids,
                            context,
                            index,
                        )
                    }) && !impl_identity_is_shadowed(
                        test,
                        entry.caller,
                        &entry.self_type,
                        index
                            .files()
                            .get(&test.file)
                            .map(|facts| facts.data().source.as_ref()),
                        index,
                    )
                })
        };
        // #8999: a plain inherent method entry is judged separately too, on
        // the same in-package terms. The receiver must be bound to the impl's
        // self type by the established receiver rules, and the test must not
        // rebind that type.
        let calls_helper_method_entry = !calls_helper_entry
            && !dispatches_to_helper_fmt_entry
            && !property_only_owner_call
            && test_in_owner_package
            && method_entry_hops.iter().any(|entry| {
                // #19010: the receiver call sits in a same-file assertion
                // helper the test calls; the helper's own body types it.
                helper_borne_method_entry(test, entry, index)
                    || (method_entry_uses_plain_receiver(test, entry, &BTreeSet::new(), index)
                        .is_some_and(|factory_typed| {
                            if factory_typed {
                                return entry.identity.leaves_factory_receiver_method(
                                    test,
                                    index,
                                    &entry.caller.name,
                                );
                            }
                            (method_call_resolves_to_impl(
                                test,
                                &entry.caller.name,
                                &entry.self_type,
                                None,
                            )
                                // #16976: a receiver built by another associated
                                // fn of the impl (`Req::parse("3")`, `..unwrap()`)
                                // is typed by the shared owner-pin receiver reader
                                // the #9638 method-entry route already uses.
                                || method_entry_receivers_typed(test, entry.caller, index))
                                && entry.identity.binds_inherent_entry_type(
                                    test,
                                    index,
                                    &entry.caller.name,
                                )
                        })
                        && !impl_identity_is_shadowed(
                            test,
                            entry.caller,
                            &entry.self_type,
                            index
                                .files()
                                .get(&test.file)
                                .map(|facts| facts.data().source.as_ref()),
                            index,
                        ))
            });
        // #5334: a spelled `Type::name(..)` call of an associated-function
        // entry. In-package only, like the receiver routes; the call's own
        // path must settle on the entry through the shared owner-call
        // identity, and the test's type name must bind to the entry's type.
        let calls_assoc_entry = !calls_helper_entry
            && !calls_helper_method_entry
            && !property_only_owner_call
            && test_in_owner_package
            && assoc_entry_hops
                .iter()
                .any(|entry| test_calls_assoc_entry(test, entry, index));
        // #5334: a bare call of a helper that lives in a sibling module file of
        // the test's own integration-test crate and is the one name the file's
        // lone glob import brings in.
        let calls_module_helper_entry = !calls_helper_entry
            && !property_only_owner_call
            && test_in_owner_package
            && module_helper_hops
                .iter()
                .any(|helper| module_helper::test_calls_module_helper(test, helper, index));
        // #9638: a receiver call of a method hop's caller (`v.grow(8)` for
        // `fn grow(&mut self, ..) { self.try_grow(..) }`). It does not ride
        // the free-call bypasses of `calls_helper_entry`: a receiver call has
        // no crate path that could tie it to the owner's package, so only a
        // test in the owner's package qualifies. The cross-package test pins
        // the outcome; this explicit prefix check is defense in depth that no
        // mutation test pins on its own (the later cross-package `continue`
        // and the receiver-type check refuse the same test).
        let calls_method_entry = !calls_helper_entry
            && test_in_owner_package
            && helper_chain.is_some_and(|chain| {
                super::helper_transfer::test_calls_method_entry(index, test, chain)
            });
        // #18589: a receiver call of a trait impl method entry. In-package
        // only, like the inherent method routes, and never for a test that
        // rebinds the impl's type.
        let calls_trait_method_entry = !calls_helper_entry
            && !calls_method_entry
            && !property_only_owner_call
            && test_in_owner_package
            && trait_entry_hops.iter().any(|entry| {
                test.calls.iter().any(|call| call.name == entry.caller.name)
                    && !impl_identity_is_shadowed(
                        test,
                        entry.caller,
                        &entry.self_type,
                        index
                            .files()
                            .get(&test.file)
                            .map(|facts| facts.data().source.as_ref()),
                        index,
                    )
                    && trait_receiver::typed_receiver_runs_trait_impl(
                        test,
                        entry.caller,
                        &entry.self_type,
                        index,
                        false,
                    )
            });
        // #11199: the test hands `Type::method` to a same-file helper that
        // provably runs the argument. In-file by construction, so it rides no
        // cross-package bypass; a property-only call never reaches here.
        let hands_owner_path_to_helper = !calls_owner
            && !calls_helper_entry
            && !property_only_owner_call
            && path_arg_owner
                .as_ref()
                .is_some_and(|owner| owner.test_hands_path_to_invoking_helper(test, index));
        let helper_chain_reaches = !calls_owner
            && !assertions_reference_owner
            && (calls_helper_entry
                || calls_method_entry
                || calls_trait_method_entry
                || dispatches_to_helper_fmt_entry
                || calls_helper_method_entry
                || calls_assoc_entry
                || calls_module_helper_entry
                || hands_owner_path_to_helper
                || reaches_owner_through_blanket_impl);

        if !calls_owner
            && !equality_asserts_owner
            && !assertions_reference_owner
            && !same_file_or_named
            && !helper_chain_reaches
            && !calls_seam_callee
        {
            if formats_a_helper_value()
                && let Some(marks) = helper_value_only.as_deref_mut()
            {
                marks.push(test);
                related.push((test, RelationReason::HelperOwnerCall));
                continue;
            }
            let substring_named = (!file_name.is_empty()
                && normalize_path(&test.file).contains(&file_name))
                || probe_tokens
                    .iter()
                    .filter(|token| {
                        probe.owner.is_some() || probe_literals.code_tokens.contains(token.as_str())
                    })
                    .any(|token| {
                        // The fallback applies the same generic/common-word and
                        // literal-only gates as the word-boundary path (#9172,
                        // #13843). Probe ownership, not owner resolution, keeps
                        // the named-owner fallback unchanged (#13896).
                        test_name_word_token(token, common_words)
                            .is_some_and(|word| test_name.contains(&word))
                    });
            if substring_named {
                substring_only_fallback.push((test, RelationReason::WeakTokenSubstring));
            }
            continue;
        }

        // Determine the single highest-priority reason for the match so the
        // emitted `RelatedTest` can carry `relation_reason` /
        // `relation_confidence` tags for consumer filtering.
        let reason = if equality_asserts_owner || (calls_owner && doctest_calls_inherent_owner) {
            RelationReason::DirectOwnerCall
        } else if calls_owner {
            // A unique owner name, or a receiver resolved to this impl, is a
            // direct call. An impl method whose name has other workspace
            // definitions cannot be `direct_owner_call` until the receiver
            // is bound to this impl (#4760). A receiver whose type the
            // test's own module shadows is name-only even when unique,
            // whether the shadow is inline (#6951) or in an out-of-line
            // parent module (#6950). A single-file rename of the type
            // refuses the same way (#7067).
            let by_name = indexed_owner_call_relation_reason(
                test,
                owner_fn,
                owner_name,
                &indexed_same_name_ids,
                index,
                dispatches_to_fmt,
                workspace_complete,
            );
            if by_name == RelationReason::WeakTokenSubstring
                && owner_fn.is_some_and(requires_inherent_receiver_identity)
                && owner_fn.is_some_and(|owner| {
                    scip_reference_admits_owner_call(dependency_edges, owner, test, owner_name)
                })
                && !(dispatches_to_helper_fmt_entry
                    || calls_helper_method_entry
                    || reaches_owner_through_blanket_impl)
            {
                RelationReason::DirectOwnerCall
            } else if by_name == RelationReason::WeakTokenSubstring
                && (dispatches_to_helper_fmt_entry
                    || calls_helper_method_entry
                    || reaches_owner_through_blanket_impl)
            {
                // A name-only call (an unrelated same-named method) never hides
                // the formatting reach of a helper-entry `fmt` (#8999).
                RelationReason::HelperOwnerCall
            } else {
                by_name
            }
        } else if helper_chain_reaches {
            // The test calls a function that reaches the owner through
            // the bounded helper-transfer chain (#3296).
            RelationReason::HelperOwnerCall
        } else if assertions_reference_owner {
            // Struct/field probe whose tokens appear in assertion observed_tokens.
            RelationReason::AssertionTargetAffinity
        } else if owner_name_in_test {
            // Test name contains the owner function name.
            RelationReason::OwnerNamedTest
        } else if same_test_file {
            // Test file uses the probe's source stem or one of the canonical
            // `_test`/`_tests` companion conventions.
            RelationReason::SameTestFile
        } else if calls_seam_callee {
            // #3714: the test calls the wrapper seam's converted callee and
            // no name or file signal fired. Name and file proximity keep the
            // label when both hold: the callee-only reach path reads
            // `weak`, and lifting a proximity test onto it would report an
            // uncalled wrapper as `weakly_exposed` instead of
            // `no_static_path` (#5335; RIPR-SPEC-0108 honesty cases
            // `rust_wrapper_callee_only_pin_non_promotion` and
            // `rust_wrapper_foreign_pin_non_promotion`).
            RelationReason::SeamCalleeCall
        } else {
            // A path or test-name token substring is the broadest, least
            // precise match branch. `same_file_or_named` guarantees that one
            // of those weak signals is present here.
            RelationReason::WeakTokenSubstring
        };
        let reason = match helper_value_only.as_deref_mut() {
            Some(marks)
                if reason == RelationReason::WeakTokenSubstring && formats_a_helper_value() =>
            {
                marks.push(test);
                RelationReason::HelperOwnerCall
            }
            _ => reason,
        };

        related.push((test, reason));
    }
    if related.is_empty() {
        related = substring_only_fallback;
    }

    // Tests that call the owner come first: consumers quote the leading
    // entries ("Related tests appear to reach ...", the human "Related test"
    // line), and a name-sorted list let a `weak_token_substring` neighbour
    // (`bytes_mut_unsplit_empty_self` for bytes' `try_get_int`) stand in
    // front of the `direct_owner_call` test that pins the returned value.
    // Within one confidence tier the order stays name, then file.
    //
    // #8387: within one confidence tier a test the diff itself adds or
    // changes leads: the author wrote it for this change. This reorders
    // candidates only; it admits nothing and never lifts a tier.
    let diff_touched = match candidates {
        RelatedTestCandidates::Indexed(candidate_index) => Some(&candidate_index.diff_touched),
        #[cfg(test)]
        RelatedTestCandidates::FullScan => None,
    };
    let touched_by_diff = |test: &TestSummary| {
        diff_touched.is_some_and(|touched| touched.touches(&test.file, test.start_line))
    };
    related.sort_by(|(a, a_reason), (b, b_reason)| {
        relation_rank(*b_reason)
            .cmp(&relation_rank(*a_reason))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.start_line.cmp(&b.start_line))
    });
    // A test related through two reasons is no longer adjacent to itself
    // once confidence leads the sort; keep its first (strongest) entry.
    // A test is its name, file and start line: same-named tests in different
    // inline modules of one file are different tests, and dropping the later
    // one loses its assertions (#9567). The touched signal is deliberately
    // applied only after this dedup, so it can never change which entry
    // survives and is analyzed.
    let mut seen = BTreeSet::new();
    related
        .retain(|(test, _)| seen.insert((test.name.clone(), test.file.clone(), test.start_line)));
    // Stable: name then file order holds within one (tier, touched) group.
    related.sort_by(|(a, a_reason), (b, b_reason)| {
        relation_rank(*b_reason)
            .cmp(&relation_rank(*a_reason))
            .then_with(|| touched_by_diff(b).cmp(&touched_by_diff(a)))
    });
    related
}

/// Restore the finder's final order after a caller replaced or appended
/// entries (#11151): confidence tier, then diff-touched, then name, file and
/// start line. This is the composition of the finder's two stable sorts.
pub(super) fn order_related(
    related: &mut [(&TestSummary, RelationReason)],
    candidate_index: &RelatedTestCandidateIndex,
) {
    let touched = |test: &TestSummary| {
        candidate_index
            .diff_touched()
            .touches(&test.file, test.start_line)
    };
    related.sort_by(|(a, a_reason), (b, b_reason)| {
        relation_rank(*b_reason)
            .cmp(&relation_rank(*a_reason))
            .then_with(|| touched(b).cmp(&touched(a)))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.start_line.cmp(&b.start_line))
    });
}

/// Sort rank of a relation: higher confidence ranks first.
fn relation_rank(reason: RelationReason) -> u8 {
    match reason.confidence() {
        RelationConfidence::High => 3,
        RelationConfidence::Medium => 2,
        RelationConfidence::Low => 1,
        RelationConfidence::Opaque => 0,
    }
}

/// Every same-named definition the ambiguity scan found (#2972, #4558).
struct SameNameDefinitions<'s> {
    /// Nearest-manifest identities of the attributable definitions.
    manifests: &'s BTreeSet<String>,
    /// A definition no discovered manifest covers.
    unattributed: bool,
    /// The definitions themselves, owner included.
    definitions: &'s [&'s FunctionSummary],
}

fn same_line_same_name_call_count(test: &TestSummary, callee: &str, line: usize) -> usize {
    test.calls
        .iter()
        .filter(|call| call.name == callee && call.line == line)
        .count()
}

fn scip_reference_admits_owner_call(
    dependency_edges: Option<&DependencyEdgeContext<'_>>,
    owner: &FunctionSummary,
    test: &TestSummary,
    callee: &str,
) -> bool {
    let Some(context) = dependency_edges else {
        return false;
    };
    let Some(bindings) = context.scip_bindings else {
        return false;
    };
    let Some(owner_range) = context
        .index
        .files()
        .get(&owner.file)
        .and_then(|facts| owner.body.range_in(&facts.data().source))
    else {
        return false;
    };
    // #8116: a test is related through SCIP only when every call it makes to
    // this name resolves to the owner. One call that binds a local function
    // (beside a discarded owner call) leaves the assertion's own callee
    // unestablished, so the whole test keeps the conservative relation.
    if !test.calls.iter().any(|call| call.name == callee) {
        return false;
    }
    test.calls
        .iter()
        .filter(|call| call.name == callee)
        .all(|call| {
            // CallFact.text is trimmed or synthesized deny-only text, not a source span.
            let Some(source_line) = context.index.files().get(&test.file).and_then(|facts| {
                call.line
                    .checked_sub(1)
                    .and_then(|line| facts.data().source.lines().nth(line))
            }) else {
                return false;
            };
            bindings.call_resolves_to_owner(
                context.root,
                &test.file,
                call.line,
                source_line,
                callee,
                &owner.file,
                &owner.name,
                owner_range.clone(),
                same_line_same_name_call_count(test, callee, call.line),
            )
        })
}

/// #2972: whether one captured, callable path-dependency declaration lets
/// an ambiguous-name cross-crate call be attributed to the owner's
/// package. Under-emit is the contract for relation credit, so every
/// boundary fails closed:
///
/// - a `let` binding of the owner name in the test body (a closure or
///   shadowing local, invisible to `index.functions()`) defeats the admit
///   (#2972 review).
/// - the graph must be `Complete`. A `limited` capture is a partial edge
///   inventory and this surface has no disclosure channel, so it fails
///   closed exactly the way the #2971 rule fails closed on an incomplete
///   index; `unavailable` means no adjacency exists and admits nothing.
/// - both the test file and the owner file must attribute to a discovered
///   manifest directory (the #3616 nearest-manifest rule); an
///   unattributable side admits nothing.
/// - a same-named definition inside the calling test's own package is the
///   most plausible call target (a local shadow), a second same-named
///   definition the test's package can also call through a captured
///   callable edge is an equally plausible competing candidate, and an
///   unattributable same-named definition cannot be refuted at all; each
///   defeats the admit, the first two unless the test's scopes bind the call
///   to the dependency (`test_calls_the_dependencys_item`, #22638).
/// - one direct forward declaration in a callable section only: the
///   test's package declares a normal or dev path dependency on the
///   owner's package. A bare call binds names the declaring crate's own
///   dependency declarations provide, so reverse edges (the owner's crate
///   depends on the test crate) and build-only edges admit nothing
///   (#2972 review).
/// - call identity comes from the parser-backed captured `calls` facts
///   only, never from raw body text: a `score(` occurrence inside a
///   comment or string literal fabricates no call (#2972 review round
///   3). Calls the extractor could not capture stay unadmitted.
/// - the captured call must be attributable to THIS dependency: either a
///   qualified call `dependency_name::owner(`, or a bare call whose
///   stripped body imports the owner from the declared dependency name
///   (`use dependency_name::...owner;`, including nested paths and brace
///   lists). Aliased (`as`) and glob (`*`) imports prove nothing for a
///   bare call and are refused; another dependency supplying the same name defeats the
///   admit (#2972 review round 3).
/// - a type-path call `T::name(` (#4558) is admitted before the shadow
///   checks when `T` is the owner's impl self type and is imported from
///   the owner's crate: see `type_path_call_admits_owner`.
/// - the index must span the workspace (`workspace_complete`), except for
///   the type-path route on an inherent-impl owner whose whole package is
///   indexed (#6617): see `type_path_index_covers_competitors`.
fn dependency_edge_admits_owner_call(
    context: &DependencyEdgeContext<'_>,
    owner: &FunctionSummary,
    test: &TestSummary,
    same_name: &SameNameDefinitions<'_>,
    workspace_complete: bool,
) -> bool {
    let owner_name = owner.name.as_str();
    if context.adjacency.status() != PathDependencyGraphStatus::Complete {
        return false;
    }
    let Some(test_manifest) = nearest_manifest_identity(context.manifest_dir_prefixes, &test.file)
    else {
        return false;
    };
    let Some(owner_manifest) =
        nearest_manifest_identity(context.manifest_dir_prefixes, &owner.file)
    else {
        return false;
    };
    let Some(declarations) = context
        .adjacency
        .forward_dependency_declarations(&test_manifest, &owner_manifest)
    else {
        return false;
    };
    // The declared name is the Cargo.toml key; paths spell it with `-`
    // folded to `_` (`tracing-core` is `use tracing_core::...`, #4558).
    let callable_dependency_names: BTreeSet<String> = declarations
        .iter()
        .filter(|(section, _)| {
            matches!(
                section,
                PathDependencySection::Dependencies | PathDependencySection::DevDependencies
            )
        })
        .map(|(_, name)| name.replace('-', "_"))
        .collect();
    if callable_dependency_names.is_empty() {
        return false;
    }
    // Only `[dependencies]` are visible to the test crate's library code,
    // where a re-export chain lives (#4905).
    let library_dependency_names: BTreeSet<String> = declarations
        .iter()
        .filter(|(section, _)| matches!(section, PathDependencySection::Dependencies))
        .map(|(_, name)| name.replace('-', "_"))
        .collect();
    let stripped_body = strip_comments_and_strings(&test.body);
    // Imports are module-scoped and visible file-wide: scan the test's
    // stripped file source, not the function body, so a file-level `use` is
    // seen (#3619 review). Only file-level imports count — a `use` inside a
    // nested module is invisible to tests outside it, so it must not
    // credit them (#3619 review, second round).
    let file_text = match context.index.files().get(&test.file) {
        Some(facts) => stripped_file_and_imports(&facts.source),
        None => {
            let imports = file_level_use_text(&stripped_body);
            std::rc::Rc::new((stripped_body.clone(), imports))
        }
    };
    let file_level_imports = file_text.1.as_str();
    // A `let` binding of the owner name cannot shadow `T::name(`, so the
    // type-path rule runs before the bare-call binding guard (#4558 review).
    if (workspace_complete || type_path_index_covers_competitors(context, &owner_manifest, owner))
        && type_path_call_admits_owner(
            context,
            owner,
            test,
            &callable_dependency_names,
            &ReexportChain {
                owner_manifest: &owner_manifest,
                test_manifest: &test_manifest,
                library_dependency_names: &library_dependency_names,
            },
            &file_text,
            same_name.definitions,
        )
    {
        return true;
    }
    // The bare-call route counts same-named definitions across the
    // workspace: a narrowed index cannot refute an unindexed competitor.
    if !workspace_complete {
        return false;
    }
    if body_binds_owner_name(&test.body, owner_name) {
        return false;
    }
    if same_name.unattributed {
        return false;
    }
    let rival_in_reach = same_name.manifests.contains(&test_manifest)
        || same_name.manifests.iter().any(|manifest| {
            manifest != &owner_manifest
                && has_callable_forward_dependency(context.adjacency, &test_manifest, manifest)
        });
    if rival_in_reach {
        // The calling test's own package, or another one it can call through
        // a captured callable edge, defines the name too. The name alone is
        // then ambiguous; what the test's scopes bind it to may not be
        // (#22638).
        return super::call_identity::test_calls_the_dependencys_item(
            context.index,
            test,
            owner,
            &callable_dependency_names,
        );
    }
    // Call identity is parser-backed (a bare direct call of the owner name
    // among the captured calls) except for one spelling read from the
    // comment-and-string-stripped source: a qualified call through the
    // dependency's declared name, which is unambiguous by construction.
    let bare_call_captured = test.calls.iter().any(|call| {
        call.name == owner_name
            && super::helper_transfer::is_direct_call_site(&call.text, owner_name)
    });
    callable_dependency_names.iter().any(|dependency_name| {
        let qualified = format!("{dependency_name}::{owner_name}");
        let qualified_call = test
            .calls
            .iter()
            .any(|call| is_qualified_owner_call(&call.text, &qualified))
            || is_qualified_owner_call(&stripped_body, &qualified);
        if qualified_call {
            // The call is spelled through this dependency's declared name:
            // unambiguous without an import.
            return true;
        }
        bare_call_captured
            && imports_owner_from_dependency(file_level_imports, dependency_name, owner_name)
    })
}

/// #6617: whether a narrowed index still holds every definition that could
/// compete with an inherent owner for a `T::name(` call, so the type-path
/// admit needs no whole-workspace index.
///
/// Path resolution of `T::name` prefers inherent associated items over
/// trait items, so for an owner declared in an inherent `impl T` block the
/// only possible other target is another inherent `name` on a type named
/// `T`. Inherent impls live in the type's own crate, and whether
/// `dep::...::T` is the owner's type or a type the owner's crate imports is
/// read from the owner's crate (`owner_crate_imports_type_name`): both need
/// the whole owner package indexed, and nothing else. A trait-impl owner
/// keeps the whole-workspace precondition, since a trait default or blanket
/// impl in any crate the test can name could share the path.
fn type_path_index_covers_competitors(
    context: &DependencyEdgeContext<'_>,
    owner_manifest: &str,
    owner: &FunctionSummary,
) -> bool {
    // Both parser facts describe the owner's nearest enclosing impl: a
    // lexical-fallback owner carries `Unknown` for either and never passes.
    let inherent_owner = matches!(
        owner.item.container,
        crate::analysis::facts::FunctionContainer::Inherent { .. }
    ) && matches!(owner.impl_context, FunctionImplContext::Impl { .. });
    inherent_owner && !context.unindexed_manifests.contains(owner_manifest)
}

/// #4558: a captured call spelled `T::name(` where `T` is the owner's impl
/// self type, imported at file level from a dependency declared on the
/// owner's package (`use dep::...::T;`), or spelled `dep::T::name(`.
///
/// Such a call can only reach a definition inside an impl of a type named
/// `T` or one whose context is not established (a trait default method, a
/// blanket impl, a lexical-fallback file), so only those compete with the
/// owner; free functions and methods of other types sharing the name do
/// not. Any competitor refuses, wherever it lives: this rule does not
/// resolve which `T` the import names, it only rules out definitions no
/// `T::name` call could reach. Renamed (`as`) and glob imports never
/// count, and neither does a type alias spelling; the one exception is
/// the file's only glob import, rooted at the dependency, with nothing
/// else naming or binding `T` (#9619, [`sole_glob_import_is_dependency`]).
/// A rename stays refused because the owner pin refuses `use .. as T`
/// rebinds (#7067), so a relation through one could not be credited.
fn type_path_call_admits_owner(
    context: &DependencyEdgeContext<'_>,
    owner: &FunctionSummary,
    test: &TestSummary,
    callable_dependency_names: &BTreeSet<String>,
    reexport: &ReexportChain<'_>,
    file_text: &(String, String),
    same_name_definitions: &[&FunctionSummary],
) -> bool {
    let owner_manifest = reexport.owner_manifest;
    let (stripped_file, file_level_imports) = (file_text.0.as_str(), file_text.1.as_str());
    let FunctionImplContext::Impl { self_type } = &owner.impl_context else {
        return false;
    };
    let owner_name = owner.name.as_str();
    let competitor = same_name_definitions.iter().any(|definition| {
        definition.id != owner.id
            && definition
                .impl_context
                .may_be_target_of_type_path(self_type)
    });
    if competitor {
        return false;
    }
    let type_path = format!("{self_type}::{owner_name}");
    // The captured call's text is the raw source line: mask comments and
    // strings so a quoted `T::name()` beside a real `other.name()` call on
    // the same line is not read as the call (#4558 review).
    let captured = |path: &str| {
        test.calls.iter().any(|call| {
            call.name == owner_name
                && super::helper_transfer::is_direct_call_site(
                    &mask_comments_and_strings(&call.text),
                    path,
                )
        })
    };
    let imported_type_call = captured(&type_path);
    let spelled_through_dependency = callable_dependency_names.iter().any(|dependency_name| {
        captured(&format!("{dependency_name}::{type_path}"))
            || (imported_type_call
                && imports_owner_from_dependency(file_level_imports, dependency_name, self_type))
            || (imported_type_call
                && sole_glob_import_is_dependency(
                    file_level_imports,
                    stripped_file,
                    dependency_name,
                    self_type,
                ))
    }) || (imported_type_call && {
        // File-fact lookups return an owned view. Retain its shared source
        // after the view is released instead of returning a borrow from it.
        let test_source = context
            .index
            .files()
            .get(&test.file)
            .map(|facts| std::sync::Arc::clone(&facts.source));
        type_reexported_from_owner_dependency(
            context,
            reexport,
            test_source.as_deref().unwrap_or(test.body.as_ref()),
            self_type,
        )
    });
    spelled_through_dependency
        && !owner_crate_imports_type_name(context, owner_manifest, &owner.file, self_type)
}

/// The test crate's side of a re-export chain (#4905).
struct ReexportChain<'a> {
    /// Manifest identity of the package holding the owner.
    owner_manifest: &'a str,
    /// Manifest identity of the package holding the calling test.
    test_manifest: &'a str,
    /// Normal `[dependencies]` of the test package on the owner's package
    /// (the only ones its library code can name), `-` folded to `_`.
    library_dependency_names: &'a BTreeSet<String>,
}

/// #4905: the test imports `T` through its own crate's library
/// (`use test_lib::module::T;`) and that library re-exports it from the
/// owner's package: `pub use dep::...::T;` in the module, or one crate-local
/// hop first (`pub use self::level::T;` then, in the mounted `level`
/// module, `pub use dep::...::T;`, the tracing-subscriber shape).
///
/// Fail-closed: the test crate's library name and root must be established
/// from its manifest (`[lib] path` default); `T` must be imported by one
/// plain named path and named by no other `use` anywhere in the test file
/// (no rename, no glob, no `extern crate`, nothing binding the library
/// name); every module on the chain must be mounted by an out-of-line
/// `mod` from the library root and found at exactly one layout file, with
/// no `#[path]`/`include!` in the library; across the library every `use`
/// naming `T` is a hop of the chain, no source declares an item named `T`,
/// and no glob is rooted outside the crate or the standard library. The
/// terminal hop must root at a declared `[dependencies]` entry on the
/// owner's package; the caller still applies the competitor scan and the
/// owner-crate foreign-import guard.
fn type_reexported_from_owner_dependency(
    context: &DependencyEdgeContext<'_>,
    reexport: &ReexportChain<'_>,
    test_source: &str,
    self_type: &str,
) -> bool {
    // A partially indexed test package may hold a competing definition or
    // a second import of `T` the scans below cannot see.
    if reexport.library_dependency_names.is_empty()
        || reexport.test_manifest == reexport.owner_manifest
        || context.unindexed_manifests.contains(reexport.test_manifest)
    {
        return false;
    }
    let crate_dir = reexport
        .test_manifest
        .strip_suffix("Cargo.toml")
        .unwrap_or("");
    let Some(library) = crate::analysis::facts::manifest_library_name(
        &context.root.join(crate_dir.trim_end_matches('/')),
    ) else {
        return false;
    };
    // Re-export admission must see every competing binding after a character
    // literal, not only extern declarations. Keep this masking local to the
    // re-export fallback so direct dependency-import admission is unchanged.
    let masked_test_source = mask_comments_and_strings(test_source);
    let stripped_file = masked_test_source.as_str();
    let file_level_imports = file_level_use_text(stripped_file);
    // The test's import: `use <library>::m1::..::T;` and nothing else names
    // or binds the library identifier or `T` in the test file.
    let imports = super::reveal::flattened_use_paths(&file_level_imports);
    let named: Vec<&super::reveal::UsePath> = imports
        .iter()
        .filter(|import| {
            import.path.rsplit("::").next() == Some(self_type)
                || import.alias.as_deref() == Some(self_type)
        })
        .collect();
    let [import] = named.as_slice() else {
        return false;
    };
    // Scope-blind: a function-local `use other::T;` shadows the file-level
    // import for the calls in its scope, so any second statement naming `T`
    // anywhere in the file refuses.
    let statements_naming_type = use_statement_paths(stripped_file)
        .iter()
        .filter(|statement| {
            statement
                .split(|character: char| !is_ident_char(character))
                .any(|word| word == self_type)
        })
        .count();
    if statements_naming_type != 1
        || import.alias.is_some()
        || import.path.contains('*')
        || file_may_bind_name(stripped_file, &library)
        || file_may_bind_name(stripped_file, self_type)
        || use_statement_paths(stripped_file)
            .iter()
            .any(|statement| statement.contains('*'))
        || has_reexport_guard_tokens(test_source, "extern", "crate")
        || super::reveal::flattened_use_paths(stripped_file)
            .iter()
            .any(|other| {
                // `use external as crate_c;` (or any import ending in the
                // library name) rebinds the root the test's path starts at.
                other.alias.as_deref() == Some(library.as_str())
                    || (other.alias.is_none()
                        && other.path.rsplit("::").next() == Some(library.as_str()))
            })
    {
        return false;
    }
    let mut segments: Vec<String> = import.path.split("::").map(str::to_string).collect();
    if segments.len() < 2 || segments.first() != Some(&library) {
        return false;
    }
    segments.remove(0);
    segments.pop();
    let src_dir = format!("{crate_dir}src/");
    let mut sources: BTreeMap<String, String> = BTreeMap::new();
    let mut naming_imports = 0usize;
    for (file, facts) in context.index.files().iter() {
        let normalized = normalize_path(file);
        if !normalized.starts_with(&src_dir)
            || nearest_manifest_identity(context.manifest_dir_prefixes, file).as_deref()
                != Some(reexport.test_manifest)
        {
            continue;
        }
        let stripped = mask_comments_and_strings(&facts.source);
        // Share the path-remapping authority with call identity. Literal
        // spelling misses whitespace, comments and conditional attributes.
        if super::call_identity::has_path_attribute(&stripped)
            || has_reexport_guard_tokens(&facts.source, "include", "!")
        {
            return false;
        }
        // No item named `T`, and no glob that could bring names in from
        // outside the crate: a glob rooted in the crate only re-exposes
        // items and imports this scan already sees.
        if file_may_bind_name(&stripped, self_type)
            || use_statement_paths(&stripped).iter().any(|statement| {
                statement.contains('*')
                    && !matches!(
                        path_root(statement),
                        "self" | "super" | "crate" | "std" | "core" | "alloc"
                    )
            })
        {
            return false;
        }
        let library_imports = super::reveal::flattened_use_paths(&stripped);
        // A library-local binding of a dependency key (`use x::y as crate_a;`,
        // `mod crate_a`, `extern crate`) would rebind the terminal hop's root.
        if has_reexport_guard_tokens(&facts.source, "extern", "crate")
            || reexport.library_dependency_names.iter().any(|dependency| {
                file_may_bind_name(&stripped, dependency)
                    || library_imports.iter().any(|import| {
                        import.alias.as_deref() == Some(dependency.as_str())
                            || (import.alias.is_none()
                                && import.path.contains("::")
                                && import.path.rsplit("::").next() == Some(dependency.as_str()))
                    })
            })
        {
            return false;
        }
        naming_imports += library_imports
            .iter()
            .filter(|import| {
                import.path.rsplit("::").next() == Some(self_type)
                    || import.alias.as_deref() == Some(self_type)
            })
            .count();
        sources.insert(normalized, stripped);
    }
    // Follow at most two hops: a crate-local `pub use self::m::T;` (or
    // `super::` / `crate::`) to a sibling module, then the terminal
    // `pub use dep::...::T;`. Every import naming `T` in the library must be
    // one of these hops.
    let mut hops = 0usize;
    loop {
        let Some(module_file) = mounted_module_file(&sources, &src_dir, &segments) else {
            return false;
        };
        let Some(module_source) = sources.get(&module_file) else {
            return false;
        };
        let Some(hop) = public_named_import(module_source, self_type, hops == 0) else {
            return false;
        };
        hops += 1;
        let mut path: Vec<String> = hop.split("::").map(str::to_string).collect();
        path.pop();
        let root = path.first().cloned().unwrap_or_default();
        if reexport.library_dependency_names.contains(&root) {
            return naming_imports == hops;
        }
        if hops >= 2 {
            return false;
        }
        let rest = path.get(1..).unwrap_or_default().to_vec();
        segments = match root.as_str() {
            "self" => segments.into_iter().chain(rest).collect(),
            "super" if !segments.is_empty() => {
                let mut parent = segments;
                parent.pop();
                parent.into_iter().chain(rest).collect()
            }
            "crate" => rest,
            _ => return false,
        };
        if segments
            .iter()
            .any(|segment| matches!(segment.as_str(), "self" | "super" | "crate"))
        {
            return false;
        }
    }
}

/// The file of the library module at `segments` (empty: the root
/// `src/lib.rs`), walking from the root: every segment must be mounted by
/// exactly one out-of-line `mod seg;` in its parent (no inline
/// `mod seg { .. }`, which a stray layout file cannot override) and resolve
/// to exactly one of `seg.rs` / `seg/mod.rs`.
fn mounted_module_file(
    sources: &BTreeMap<String, String>,
    src_dir: &str,
    segments: &[String],
) -> Option<String> {
    let mut module_file = format!("{src_dir}lib.rs");
    for (depth, segment) in segments.iter().enumerate() {
        let parent = sources.get(&module_file)?;
        if !declares_one_out_of_line_module(parent, segment) {
            return None;
        }
        let prefix = segments[..=depth].join("/");
        let candidates: Vec<String> = [
            format!("{src_dir}{prefix}.rs"),
            format!("{src_dir}{prefix}/mod.rs"),
        ]
        .into_iter()
        .filter(|candidate| sources.contains_key(candidate))
        .collect();
        let [only] = candidates.as_slice() else {
            return None;
        };
        module_file = only.clone();
    }
    Some(module_file)
}

/// The path of the one module-level `use` in `module_source` that imports
/// `name` unrenamed, when that statement is public: `pub use` when
/// `plain_pub` (the hop a test outside the crate reads), else any `pub`
/// form (`pub(crate)`, `pub(super)`). Brace lists are read item by item.
/// `None` when no or several statements import `name`.
fn public_named_import(module_source: &str, name: &str, plain_pub: bool) -> Option<String> {
    let file_level = file_level_use_text(module_source);
    let mut found: Vec<(String, &str)> = Vec::new();
    for statement in file_level.lines() {
        for import in super::reveal::flattened_use_paths(statement) {
            if import.path.rsplit("::").next() == Some(name)
                || import.alias.as_deref() == Some(name)
            {
                found.push((import.path.clone(), statement));
                if import.alias.is_some() {
                    return None;
                }
            }
        }
    }
    let [(path, statement)] = found.as_slice() else {
        return None;
    };
    // The statement text is copied verbatim from the source; read the
    // visibility written before it. A statement repeated verbatim is
    // ambiguous and refused.
    let at = module_source.find(statement)?;
    if module_source[at + statement.len()..].contains(statement) {
        return None;
    }
    let before = module_source[..at].trim_end();
    let public = if plain_pub {
        before.ends_with("pub") && !before[..before.len() - 3].ends_with(is_ident_char)
    } else {
        (before.ends_with("pub") && !before[..before.len() - 3].ends_with(is_ident_char))
            || (before.ends_with(')') && {
                let open = before.rfind("pub(");
                open.is_some_and(|open| {
                    !before[..open].ends_with(is_ident_char) && !before[open..].contains(';')
                })
            })
    };
    public.then(|| path.clone())
}

/// Whether comment-and-string-stripped `parent` declares module `name`
/// exactly once, out of line (`mod name;`, any visibility), and never inline
/// (`mod name { .. }`).
fn declares_one_out_of_line_module(parent: &str, name: &str) -> bool {
    let bytes = parent.as_bytes();
    let (mut out_of_line, mut inline) = (0usize, 0usize);
    let mut search_from = 0usize;
    let mut depth = 0usize;
    let mut depth_scanned = 0usize;
    while let Some(relative) = parent[search_from..].find("mod") {
        let at = search_from + relative;
        search_from = at + 3;
        // Only module-level declarations mount a child of this file: a
        // `mod seg;` inside `mod inner { .. }` mounts `inner::seg`.
        for byte in &bytes[depth_scanned..at] {
            match byte {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        depth_scanned = at;
        if depth != 0 {
            continue;
        }
        let starts_word = at == 0
            || bytes
                .get(at - 1)
                .is_some_and(|byte| !is_ident_char(char::from(*byte)));
        let rest = &parent[at + 3..];
        if !starts_word || !rest.starts_with(|character: char| character.is_whitespace()) {
            continue;
        }
        let rest = rest.trim_start();
        let Some(after) = rest.strip_prefix(name) else {
            continue;
        };
        if after.starts_with(is_ident_char) {
            continue;
        }
        match after.trim_start().chars().next() {
            Some(';') => out_of_line += 1,
            Some('{') => inline += 1,
            _ => {}
        }
    }
    out_of_line == 1 && inline == 0
}

/// #9619: whether the file's one glob import is rooted at `dependency_name`
/// and nothing else in the file can supply a type named `self_type`: no
/// other glob (of any root), no other `use` statement naming the type, and
/// no item, `let` or parameter binding of the name. `T::owner(` then names
/// the type the glob brings in from the owner's dependency, or fails to
/// compile; a competing definition anywhere in the workspace is refused by
/// [`type_path_call_admits_owner`] either way.
fn sole_glob_import_is_dependency(
    file_level_imports: &str,
    stripped_file: &str,
    dependency_name: &str,
    self_type: &str,
) -> bool {
    let statements = use_statement_paths(file_level_imports);
    let globs: Vec<&&str> = statements
        .iter()
        .filter(|statement| statement.contains('*'))
        .collect();
    let [glob] = globs.as_slice() else {
        return false;
    };
    let rooted_at_dependency = glob
        .strip_prefix(dependency_name)
        .and_then(|rest| rest.trim_start().strip_prefix("::"))
        .is_some_and(|rest| {
            // A path of plain segments ending in `*` (`dep::*` or
            // `dep::module::*`), no brace group: a brace group could hide a
            // second glob or a rename. Which module the glob names does not
            // matter here; a type of that name reaching the call from outside
            // the owner's workspace is refused by the competitor and
            // owner-crate import checks.
            !rest.contains(['{', '}', ',']) && rest.trim_end().ends_with('*')
        });
    // Scope-blind on purpose: a function-local or nested-module `use` can
    // shadow the glob for the call (`use other::LevelFilter;` inside the
    // test), and which scope the call sits in is not resolved here. Any
    // other glob or any import naming the type anywhere in the file refuses
    // the admission; over-refusal only withholds the relation.
    let every_statement = use_statement_paths(stripped_file);
    let other_statement_names_type = every_statement.iter().any(|statement| {
        !statement.contains('*')
            && statement
                .split(|character: char| !is_ident_char(character))
                .any(|word| word == self_type)
    });
    let another_glob_anywhere = every_statement
        .iter()
        .filter(|statement| statement.contains('*'))
        .count()
        > 1;
    rooted_at_dependency
        && !other_statement_names_type
        && !another_glob_anywhere
        && !file_may_bind_name(stripped_file, self_type)
}

/// Whether any library source of the owner's crate brings a type named
/// `self_type` in from another crate, or glob-imports another crate: then
/// `dep::...::T` may name that type rather than the owner's, and nothing
/// here resolves which (#4558 review). `crate::`, `self::` and `super::`
/// paths stay inside the crate and never count. Library source is the
/// crate's `src/` tree when the owner lives there, else every file of the
/// crate. Over-refusal (an unrelated glob) only withholds the relation.
fn owner_crate_imports_type_name(
    context: &DependencyEdgeContext<'_>,
    owner_manifest: &str,
    owner_file: &Path,
    self_type: &str,
) -> bool {
    let crate_dir = owner_manifest.strip_suffix("Cargo.toml").unwrap_or("");
    let src_dir = format!("{crate_dir}src/");
    let owner_in_src = normalize_path(owner_file).starts_with(&src_dir);
    context.index.files().iter().any(|(file, facts)| {
        let normalized = normalize_path(file);
        let in_owner_crate = nearest_manifest_identity(context.manifest_dir_prefixes, file)
            .as_deref()
            == Some(owner_manifest);
        in_owner_crate
            && (!owner_in_src || normalized.starts_with(&src_dir))
            && imports_type_name_from_another_crate(
                &strip_comments_and_strings(&facts.source),
                self_type,
            )
    })
}

/// Whether a `use` statement in `stripped` source could bring a type named
/// `type_name` in from another crate: a statement not rooted at `crate`,
/// `self` or `super` that names the type as a whole word, or a glob whose
/// root is not local. A glob root is local when it is `std`, `core` or
/// `alloc`, a `mod` declared in the same file, or a name this file imports
/// through a local or standard-library path (`use core::num;` then
/// `use num::*;` in tracing-core, #4558 re-walk). A local module's own file
/// is scanned separately, so its re-exports are still seen.
fn imports_type_name_from_another_crate(stripped: &str, type_name: &str) -> bool {
    let statements = use_statement_paths(stripped);
    let is_local_root =
        |root: &str| matches!(root, "crate" | "self" | "super" | "std" | "core" | "alloc");
    let root_is_local = |root: &str| {
        is_local_root(root)
            || declares_module(stripped, root)
            || statements.iter().any(|path| {
                is_local_root(path_root(path))
                    && path
                        .split(|character: char| !is_ident_char(character))
                        .any(|word| word == root)
            })
    };
    statements.iter().any(|path| {
        if matches!(path_root(path), "crate" | "self" | "super") {
            return false;
        }
        let names_type = path
            .split(|character: char| !is_ident_char(character))
            .any(|word| word == type_name);
        names_type || (path.contains('*') && !root_is_local(path_root(path)))
    })
}

fn is_ident_char(character: char) -> bool {
    crate::analysis::is_name_letter(character) || character == '_'
}

/// The trimmed path of every `use` statement in `stripped` source, from the
/// keyword to the terminating `;`.
fn use_statement_paths(stripped: &str) -> Vec<&str> {
    let bytes = stripped.as_bytes();
    let mut paths = Vec::new();
    let mut search_from = 0usize;
    while let Some(relative) = stripped[search_from..].find("use") {
        let at = search_from + relative;
        search_from = at + 3;
        // The keyword ends at any non-identifier character, as in
        // `file_level_use_text`, so a tab- or newline-separated `use` is seen.
        let starts_word = at == 0
            || bytes
                .get(at - 1)
                .is_some_and(|byte| !is_ident_char(char::from(*byte)));
        let ends_word = bytes
            .get(at + 3)
            .is_some_and(|byte| !is_ident_char(char::from(*byte)));
        if !(starts_word && ends_word) {
            continue;
        }
        let rest = &stripped[at + 3..];
        paths.push(rest.split(';').next().unwrap_or(rest).trim());
    }
    paths
}

/// The first path segment of a `use` path, without a leading `::`.
fn path_root(path: &str) -> &str {
    let path = path.strip_prefix("::").unwrap_or(path).trim_start();
    let end = path
        .find(|character: char| !is_ident_char(character))
        .unwrap_or(path.len());
    &path[..end]
}

/// Whether `stripped` source declares `mod name` (inline or out-of-line).
fn declares_module(stripped: &str, name: &str) -> bool {
    let mut words = stripped
        .split(|character: char| !is_ident_char(character))
        .filter(|word| !word.is_empty());
    let mut previous_is_mod = false;
    words.any(|word| {
        let found = previous_is_mod && word == name;
        previous_is_mod = word == "mod";
        found
    })
}

/// Inspect original parser tokens for re-export refusals. A character such
/// as `'"'` must not let a lossy string stripper hide subsequent code. In
/// addition to a direct `include!`, an `include` token inside a macro token
/// tree may be forwarded to a metavariable invocation (`$i!`), and an import
/// may alias the builtin (`use std::include as mount`). Without expansion or
/// macro import resolution, either possible splice refuses the re-export hop.
/// Unrelated macros and include text inside literals/comments remain allowed.
fn has_reexport_guard_tokens(source: &str, first: &str, second: &str) -> bool {
    use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxToken, ast};
    if !source.contains(first) {
        return false;
    }
    if crate::analysis::syntax::rust_nesting_refusal(source).is_some() {
        return true;
    }
    let file = SourceFile::parse(source, Edition::CURRENT).tree();
    let mut previous: Option<SyntaxToken> = None;
    file.syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .any(|token| {
            let is_first = |token: &SyntaxToken| {
                token.text() == first || first == "include" && token.text() == "r#include"
            };
            let found = previous.as_ref().is_some_and(is_first) && token.text() == second;
            let unresolved_include = first == "include"
                && is_first(&token)
                && token.parent_ancestors().any(|node| {
                    ast::TokenTree::can_cast(node.kind()) || ast::UseTree::can_cast(node.kind())
                });
            previous = Some(token);
            found || unresolved_include
        })
}

/// Whether comment-and-string-stripped `source` may bind `name` to something
/// other than a crate: an item (`mod`/`fn`/`struct`/`enum`/`union`/`trait`/
/// `type`/`const`/`static`) or a `let`/`mut` binding named `name`, a closure
/// parameter (`|name|`) or a typed parameter/field (`name:` but not `name::`).
/// Conservative on purpose: any such mention refuses.
fn file_may_bind_name(stripped: &str, name: &str) -> bool {
    const BINDERS: [&str; 11] = [
        "mod", "fn", "struct", "enum", "union", "trait", "type", "const", "static", "let", "mut",
    ];
    let is_name_byte = |byte: u8| byte.is_ascii_alphanumeric() || !byte.is_ascii() || byte == b'_';
    let bytes = stripped.as_bytes();
    let mut previous_word = "";
    let mut index = 0usize;
    while index < bytes.len() {
        if !is_name_byte(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && is_name_byte(bytes[index]) {
            index += 1;
        }
        let mut word = &stripped[start..index];
        // `r#name` is the identifier `name`: read it as one word.
        if word == "r"
            && bytes.get(index) == Some(&b'#')
            && bytes.get(index + 1).is_some_and(|byte| is_name_byte(*byte))
        {
            index += 1;
            let raw_start = index;
            while index < bytes.len() && is_name_byte(bytes[index]) {
                index += 1;
            }
            word = &stripped[raw_start..index];
        }
        if word == name {
            let before = stripped[..start].trim_end().chars().next_back();
            let after = stripped[index..].trim_start();
            if BINDERS.contains(&previous_word)
                // #17528: `|| krate::Ty::new(1)` or `|k| krate::Ty::new(k)`
                // spells a path after the bar; a pattern followed by `::`
                // is a path, never a binding.
                || (before == Some('|') && !after.starts_with("::"))
                || (after.starts_with(':') && !after.starts_with("::"))
            {
                return true;
            }
        }
        previous_word = word;
    }
    false
}

/// #8999: whether `call_text` is an integration test's call of the helper
/// chain's entry `caller`, spelled through the package's own library name
/// (`rr::order_discount(..)` with no `use`).
///
/// Fail-closed admit, only for the one shape whose identity is established:
/// the test sits under `tests/` of the root package, the entry is a
/// module-level item of that package's library (`src/lib.rs` or a `src/`
/// module composed under it, so a binary's modules never match), and the call
/// is spelled exactly `<crate>::<module path of the entry>::<entry>(` (no
/// module segment for a crate-root item) with `<crate>` the root manifest's library identifier
/// (`[lib] name`, else the package name). A test that declares, renames or imports that crate name
/// (or globs anything), binds it locally, or any workspace member / nested
/// package / absolute path keeps the existing refusal.
fn own_crate_qualified_entry_call(
    index: &RustIndex,
    test: &TestSummary,
    caller: &FunctionSummary,
    call_line: usize,
) -> bool {
    own_crate_qualified_entry_path(index, test, caller, call_line).is_some()
}

/// #20001/#20139: whether a helper chain's entry `caller` may relate its tests
/// to `owner`. Inside one package it may. Across packages the only result this
/// analysis reads is a comparison's boundary input, through a hop that spells
/// the crate (RIPR-SPEC-0407) or a bare call of the imported owner. For any
/// other change, relating the test would replace the named reach limit with a
/// gap the test may already close.
fn entry_result_is_read(
    index: &RustIndex,
    caller: &FunctionSummary,
    owner: Option<&FunctionSummary>,
    probe: &Probe,
) -> bool {
    let same_package = owner.is_some_and(|owner| {
        super::call_identity::package_key_in(index, &caller.file)
            == super::call_identity::package_key_in(index, &owner.file)
    });
    same_package || super::infection::probes_a_comparison(probe)
}

/// [`own_crate_qualified_entry_call`] with the established spelling: the
/// `<crate>::<module path>::<entry>` path the call at `call_line` writes,
/// which the helper-transfer entry pin (#9638) reads as the entry's operand.
pub(super) fn own_crate_qualified_entry_path(
    index: &RustIndex,
    test: &TestSummary,
    caller: &FunctionSummary,
    call_line: usize,
) -> Option<String> {
    if test.file == caller.file {
        return same_file_qualified_entry_path(index, test, caller, call_line);
    }
    if !super::call_identity::under_tests_dir(&test.file)
        || path_is_absolute_form(&test.file)
        || path_is_absolute_form(&caller.file)
    {
        return None;
    }
    let test_package = package_prefix(&test.file);
    let caller_package = package_prefix(&caller.file);
    let library_root = super::call_identity::library_root_path(caller_package.as_deref());
    let cross_member_qualified = test_package != caller_package
        && caller_package.is_some()
        && index
            .member_crates
            .import_names(&test.file, &library_root)
            .len()
            == 1;
    if test_package != caller_package && !cross_member_qualified {
        return None;
    }
    // The entry is an item of its package's library: at the crate root,
    // or (#8999) in a `src/` file module or inline module whose path is read
    // from the layout with no `#[path]` remap in the package and no binary
    // sharing the module. #20001: the package may be a workspace member, so
    // the library root is that member's own `src/lib.rs`.
    let composes_under_library_root =
        super::owner_pin::target_root(&caller.file, index, &BTreeSet::new())
            .is_some_and(|root| root == library_root);
    let module = super::call_identity::root_library_item_module_path(index, caller)
        .filter(|_| composes_under_library_root)?;
    let facts = index.files().get(&test.file)?;
    // The one identifier the package's library is imported as: `[lib] name`
    // when set, else the package name (hyphens folded). The package name is
    // not a second spelling when `[lib] name` differs. For the root package
    // this is the root manifest's name; for a member it is the one import
    // name the member's manifest gives this test (#20001).
    let member_crate_name;
    let crate_name = match &caller_package {
        None => index.root_library_name.as_deref()?,
        Some(_) => {
            let names = index.member_crates.import_names(&test.file, &library_root);
            match names.as_slice() {
                [only] => {
                    member_crate_name = only.clone();
                    member_crate_name.as_str()
                }
                _ => return None,
            }
        }
    };
    let masked_file = mask_comments_and_strings(&facts.source);
    let code_line = call_line
        .checked_sub(1)
        .and_then(|line| masked_file.lines().nth(line))?;
    let spelled_path: String = std::iter::once(crate_name)
        .chain(module.iter().map(String::as_str))
        .chain(std::iter::once(caller.name.as_str()))
        .collect::<Vec<_>>()
        .join("::");
    (is_qualified_owner_call(code_line, &spelled_path)
        && own_crate_name_unshadowed_in_test(index, test, crate_name))
    .then_some(spelled_path)
}

/// The path a test in the entry's own file calls it by with no `use`:
/// `super::entry(..)` from `mod tests`, or `crate::entry(..)` in a crate root
/// file (with the entry's inline modules between). The same-file call resolver
/// decides that the path names the entry; it settles no `crate::` path in any
/// other file, whose own module path a same-file reading cannot establish.
fn same_file_qualified_entry_path(
    index: &RustIndex,
    test: &TestSummary,
    entry: &FunctionSummary,
    call_line: usize,
) -> Option<String> {
    if entry.item.container != FunctionContainer::Free {
        return None;
    }
    let facts = index.files().get(&test.file)?;
    let masked = mask_comments_and_strings(&facts.source);
    let code_line = call_line
        .checked_sub(1)
        .and_then(|line| masked.lines().nth(line))?;
    let module = super::call_identity::definition_module_path(entry).unwrap_or_default();
    let crate_path = std::iter::once("crate")
        .chain(module.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("::");
    ["super", crate_path.as_str()]
        .into_iter()
        .find_map(|qualifier| {
            let path = format!("{qualifier}::{}", entry.name);
            (is_qualified_owner_call(code_line, &path)
                && line_call_may_run(&masked, (test.start_line, call_line), &path)
                && super::owner_pin::same_file_free_helper_call_reaches_owner(
                    test,
                    entry,
                    Some(qualifier),
                    index,
                    &index.call_identity_memos.receiver_pin_syntax,
                ))
            .then_some(path)
        })
}

/// The path an integration test spells `owner` through when it calls it by
/// the package's own library path with no `use` (`pkg::owner`,
/// `pkg::module::owner`), for a reader that otherwise evaluates only a bare
/// owner call (the reached-tail pin).
///
/// The path is [`own_crate_qualified_entry_path`]'s, so the same authority
/// that relates the test to the owner decides the spelling: no second
/// resolver. `None` when no call of the owner in `test` is established that
/// way. A call written bare never reaches the authority, so the common
/// spelling pays no file scan here.
pub(in crate::analysis) fn own_crate_qualified_owner_path(
    index: &RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
) -> Option<String> {
    test.calls.iter().find_map(|call| {
        (call.name == owner.name
            && !super::helper_transfer::is_direct_call_site(&call.text, &owner.name))
        .then(|| own_crate_qualified_entry_path(index, test, owner, call.line))
        .flatten()
    })
}

/// Whether `owner` is a top-level `impl` item of a file of the root package's library (`src/lib.rs` or a
/// module composed under it), the only owner a root integration test reaches
/// through the library's own crate name.
fn owner_is_root_library_item(index: &RustIndex, owner: &FunctionSummary) -> bool {
    !path_is_absolute_form(&owner.file)
        && package_prefix(&owner.file).is_none()
        && super::owner_pin::target_root(&owner.file, index, &BTreeSet::new())
            .is_some_and(|root| root == Path::new("src/lib.rs"))
        // The `impl` must be a top-level item of its file: a function-local or
        // inline-module namesake type's method shares the exported type's
        // indexed id, so only the placement tells them apart.
        && owner_impl_is_root_item_of(index, owner, &owner.file)
}

/// #14407: [`library_module_path`] of `file`, or `None` when any indexed
/// file may remap a module to another file with a `path = ..` attribute
/// (plain or inside `cfg_attr`), since the file path then need not name the
/// module.
pub(in crate::analysis) fn indexed_library_module_path(
    index: &RustIndex,
    file: &Path,
) -> Option<Vec<String>> {
    // `#[path = ..]`, `# [path = ..]` and `#[cfg_attr(.., path = ..)]` all
    // put `path =` right after `[` or `,`; a `let path = ..` does not.
    let remaps = index.files().iter().any(|(_, facts)| {
        if !facts.source.contains("path") {
            return false;
        }
        let masked = crate::analysis::extract::mask_comments_and_strings(&facts.source);
        super::owner_pin::whole_word_offsets(&masked, "path")
            .into_iter()
            .any(|offset| {
                let after = masked[offset + "path".len()..].trim_start();
                masked[..offset].trim_end().ends_with(['[', ','])
                    && after.starts_with('=')
                    && !after.starts_with("==")
            })
    });
    if remaps {
        None
    } else {
        library_module_path(file)
    }
}

/// The module path of a root-library file under `src/` (#14407): `src/lib.rs`
/// is the crate root (empty), `src/a.rs` and `src/a/mod.rs` are `a`, and
/// `src/a/b.rs` is `a::b`. Any other file gives `None`.
pub(in crate::analysis) fn library_module_path(file: &Path) -> Option<Vec<String>> {
    let rest = file.strip_prefix("src").ok()?;
    let mut parts: Vec<String> = rest
        .iter()
        .map(|part| part.to_str().map(str::to_string))
        .collect::<Option<_>>()?;
    let last = parts.pop()?;
    let stem = last.strip_suffix(".rs")?;
    if parts.is_empty() && stem == "lib" {
        return Some(Vec::new());
    }
    if parts.is_empty() && stem == "main" {
        return None;
    }
    if stem != "mod" {
        parts.push(stem.to_string());
    }
    (!parts.is_empty()
        && parts.iter().all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        }))
    .then_some(parts)
}

/// Whether `owner`'s `impl` is a top-level item of its own file (#14407), so
/// the file's module path is the type's path.
pub(in crate::analysis) fn owner_impl_is_top_level_item(
    index: &RustIndex,
    owner: &FunctionSummary,
) -> bool {
    owner_impl_is_root_item_of(index, owner, &owner.file)
}

/// Whether the root library file (`src/lib.rs`) puts the owner's impl type
/// `name` at the crate root (#14407): the owner's file is `src/lib.rs` and it
/// declares `name` exactly once, unaliased; or the owner's file is a module
/// of the library that declares `name` once, `src/lib.rs` declares no type of
/// that name, and `src/lib.rs` re-exports it unrenamed by `pub use` of the
/// owner's module path (`pub use a::Ty;`, optionally `crate::`/`self::`
/// prefixed). Anything else, including a re-export from another path, is
/// `false`.
pub(in crate::analysis) fn root_library_names_owner_type(
    index: &RustIndex,
    owner: &FunctionSummary,
    name: &str,
) -> bool {
    library_root_names_owner_type(index, owner, Path::new(""), name)
}

/// [`root_library_names_owner_type`] for the default library root
/// `<package>/src/lib.rs` of the package in directory `package` (empty for
/// the root package, #17528). Module paths are read below that directory.
fn library_root_names_owner_type(
    index: &RustIndex,
    owner: &FunctionSummary,
    package: &Path,
    name: &str,
) -> bool {
    let lib_root = package.join("src/lib.rs");
    let Some(root) = index.files().get(&lib_root) else {
        return false;
    };
    owner_impl_is_top_level_item(index, owner)
        && library_root_names_type_of_file(index, &root.source, &owner.file, package, name)
}

/// [`library_root_names_owner_type`] for the type `name` of the library file
/// `file`, which the caller knows holds it at top level.
fn library_root_names_type_of_file(
    index: &RustIndex,
    root_source: &str,
    file: &Path,
    package: &Path,
    name: &str,
) -> bool {
    let root_count = super::owner_pin::source_type_declaration_count(root_source, name);
    if file == package.join("src/lib.rs") {
        return root_count == 1;
    }
    let Some(module) = file
        .strip_prefix(package)
        .ok()
        .and_then(|relative| indexed_library_module_path(index, relative))
        .filter(|module| !module.is_empty())
    else {
        return false;
    };
    let Some(owner_facts) = index.files().get(file) else {
        return false;
    };
    let target = format!("{}::{name}", module.join("::"));
    let reexports = super::reveal::flattened_pub_use_paths(root_source)
        .into_iter()
        .filter(|item| {
            item.alias
                .as_deref()
                .unwrap_or_else(|| item.path.rsplit("::").next().unwrap_or(item.path.as_str()))
                == name
                || item.path.ends_with("::*")
        })
        .collect::<Vec<_>>();
    root_count == 0
        && super::owner_pin::source_type_declaration_count(&owner_facts.source, name) == 1
        && reexports.len() == 1
        && reexports.iter().all(|item| {
            item.alias.is_none()
                && ["", "crate::", "self::"]
                    .iter()
                    .any(|prefix| item.path == format!("{prefix}{target}"))
        })
}

/// Whether the root library file declares, aliases, renames or `pub use`s any
/// type named `name`, or holds a `pub use` glob, so `krate::name` or a
/// `use krate::*;` glob may bind it (#14407).
pub(in crate::analysis) fn library_root_binds_type_name(index: &RustIndex, name: &str) -> bool {
    let Some(root) = index.files().get(Path::new("src/lib.rs")) else {
        return true;
    };
    super::owner_pin::source_type_declaration_count(&root.source, name) > 0
        || super::reveal::flattened_pub_use_paths(&root.source)
            .iter()
            .any(|item| {
                item.path.ends_with("::*")
                    || item.alias.as_deref().unwrap_or_else(|| {
                        item.path.rsplit("::").next().unwrap_or(item.path.as_str())
                    }) == name
            })
}

/// The factory name [`initializer_names_impl_type`] passes for a
/// crate-qualified struct literal head (`krate::Ty { .. }`): no associated
/// function can be spelled `{`, so it never collides with a constructor name.
const CRATE_QUALIFIED_STRUCT_LITERAL: &str = "{";

/// The factory name for a crate-qualified annotation (`let x: krate::Ty`).
/// Like the literal's, no associated function can be spelled so.
const CRATE_QUALIFIED_ANNOTATION: &str = ":";

/// The root package's library name when `test` may spell the owner's impl type
/// through it (`krate::Ty`): the owner is a top-level item of a file of the
/// root package's library (`src/lib.rs` or a module composed under it) and
/// `test`, an integration test of the root package, names the library
/// unshadowed (#14036, #14407). `None` otherwise, so a crate-qualified
/// spelling then establishes nothing.
pub(in crate::analysis) fn own_crate_qualifier<'a>(
    index: &'a RustIndex,
    test: &TestSummary,
    owner: &FunctionSummary,
) -> Option<&'a str> {
    let krate = index.root_library_name.as_deref()?;
    (owner_is_root_library_item(index, owner)
        && root_library_name_is_unshadowed(index, test, krate))
    .then_some(krate)
}

/// Whether `krate` is the root package's library identifier and `test` — an
/// integration test of the root package — names it unshadowed (#14036).
fn root_library_name_is_unshadowed(index: &RustIndex, test: &TestSummary, krate: &str) -> bool {
    super::call_identity::under_tests_dir(&test.file)
        && !path_is_absolute_form(&test.file)
        && package_prefix(&test.file).is_none()
        && index.root_library_name.as_deref() == Some(krate)
        && own_crate_name_unshadowed_in_test(index, test, krate)
}

/// Whether `crate_name` — the root package's library identifier — names that
/// library from `test` unshadowed (#8999, #14036): the test is a test-crate root
/// (`tests/<name>.rs`, `tests/<name>/main.rs`; a module child resolves paths
/// from a parent file whose bindings this scan does not read), splices no
/// items, and neither the file nor the test body declares, imports, renames or
/// globs the name into something else. The caller has already established the
/// test sits under the root package's `tests/` directory.
fn own_crate_name_unshadowed_in_test(
    index: &RustIndex,
    test: &TestSummary,
    crate_name: &str,
) -> bool {
    own_crate_name_unshadowed_in_test_crate_root(index, &test.file, &test.body, crate_name)
}

/// [`own_crate_name_unshadowed_in_test`] for any function of a test-crate
/// root: `file` is the function's file and `body` its own source text. A
/// same-file helper an integration test calls reads the crate name by the
/// same rules as the test itself (#8387).
pub(super) fn own_crate_name_unshadowed_in_test_crate_root(
    index: &RustIndex,
    file: &Path,
    body: &str,
    crate_name: &str,
) -> bool {
    let normalized_test = normalize_path(file);
    // #20001: read the shape package-relative, so a workspace member's
    // `m/tests/<name>.rs` is a test-crate root just as the root package's is.
    let package_relative = match package_prefix(file) {
        Some(package) => normalized_test
            .strip_prefix(&package)
            .unwrap_or(&normalized_test)
            .to_string(),
        None => normalized_test.clone(),
    };
    let test_segments: Vec<&str> = package_relative.split('/').collect();
    is_test_crate_root_shape(&test_segments)
        && crate_name_unshadowed_in_file(index, file, body, crate_name)
}

/// Whether package-relative path segments name an integration-test crate
/// root: `tests/<name>.rs` or `tests/<name>/main.rs`.
fn is_test_crate_root_shape(segments: &[&str]) -> bool {
    match segments {
        ["tests", file] => file.ends_with(".rs"),
        ["tests", _, "main.rs"] => true,
        _ => false,
    }
}

/// The file and body reading of [`own_crate_name_unshadowed_in_test_crate_root`]
/// once the caller has established `file` is a test-crate root.
fn crate_name_unshadowed_in_file(
    index: &RustIndex,
    file: &Path,
    body: &str,
    crate_name: &str,
) -> bool {
    let Some(facts) = index.files().get(file) else {
        return false;
    };
    // A macro the file defines or calls in item position may splice an item
    // that rebinds the crate name, unless every such macro is in view and
    // none can emit a type-namespace binder (#17827). An item only a
    // WebAssembly build compiles splices nothing into the host build a plain
    // `cargo test` runs (#17829).
    let native_host_build = crate::analysis::syntax::native_host_items::is_native_host_test_build(
        index.member_crates.default_test_features(file).as_ref(),
    );
    if facts.source.contains("include!")
        || (super::call_identity::source_may_splice_items_in(
            &facts.source,
            true,
            native_host_build,
        ) && !super::call_identity::local_macros_cannot_rebind_path_root(
            &facts.source,
            crate_name,
        ))
    {
        return false;
    }
    let stripped_file = strip_comments_and_strings(&facts.source);
    // Any import that may bind the crate name to something else, in the
    // file or in the test body: a glob, or a path ending in that name
    // (`use some_dep::qual_reach;`). `as` renames are read by
    // `file_renames_to`.
    let may_rebind_crate_name = |source: &str| {
        super::reveal::flattened_use_paths(source)
            .iter()
            .any(|import| {
                let unraw = |name: &str| name.strip_prefix("r#").unwrap_or(name).to_string();
                import.path.ends_with('*')
                    || import.path.rsplit("::").next().map(unraw).as_deref() == Some(crate_name)
                    || import.alias.as_deref().map(unraw).as_deref() == Some(crate_name)
            })
    };
    !file_may_bind_name(&stripped_file, crate_name)
        && !body_binds_owner_name(body, crate_name)
        && !super::owner_pin::file_renames_to(&facts.source, crate_name)
        && !super::owner_pin::file_renames_to(&facts.source, &format!("r#{crate_name}"))
        && !may_rebind_crate_name(&facts.source)
        && !may_rebind_crate_name(body)
}

/// `masked_call_line` through the candidate route in force: the indexed
/// route reads this run's cached per-file mask (#13868); the test-only
/// full-scan oracle keeps masking directly so its bytes stay independent
/// of the cache it parity-checks.
fn masked_call_line_for(
    candidates: RelatedTestCandidates<'_>,
    index: &RustIndex,
    test: &TestSummary,
    line: usize,
    text: &str,
) -> String {
    // #21286: a macro-written test is pinned to its invocation line, which
    // spells no call. Its call fact holds the expanded line. An expansion with
    // items of its own may rebind the name and reads as before.
    if super::helper_transfer::LinkReading::follows_added_links()
        && test
            .generated
            .as_ref()
            .is_some_and(|origin| !origin.body_declares_items)
    {
        super::helper_transfer::LinkReading::note_added_link();
        return mask_comments_and_strings(text);
    }
    match candidates {
        RelatedTestCandidates::Indexed(candidate_index) => {
            candidate_index.masked_call_line(index, test, line, text)
        }
        #[cfg(test)]
        RelatedTestCandidates::FullScan => masked_call_line(index, test, line, text),
    }
}

/// The call's source line as code: the line at `line` of the comment/string-
/// masked FULL test file, so text inside a multiline raw string or block
/// comment (or a single-line string) is blanked before the call spelling is
/// matched. A line past the end of an indexed file yields an empty line.
///
/// Test-only: production reads through the run-scoped cache above; this
/// direct form is the full-scan oracle and the byte-parity reference.
#[cfg(test)]
fn masked_call_line(index: &RustIndex, test: &TestSummary, line: usize, text: &str) -> String {
    // A test with no indexed file (a synthetic index) keeps the call fact's own
    // line text; every real analysis indexes the test file.
    let Some(facts) = index.files().get(&test.file) else {
        return text.to_string();
    };
    let masked = mask_comments_and_strings(&facts.source);
    line.checked_sub(1)
        .and_then(|at| masked.lines().nth(at).map(str::to_string))
        .unwrap_or_default()
}

/// Whether the masked line holds a direct call of `name`: the name at a token
/// boundary, not behind a receiver or path qualifier, followed by optional
/// whitespace (comments are already masked to blanks) and `(`.
fn is_spaced_direct_call_site(line: &str, name: &str) -> bool {
    let mut from = 0usize;
    while let Some(relative) = line[from..].find(name) {
        let at = from + relative;
        let end = at + name.len();
        let before = line[..at].chars().next_back();
        let boundary = before
            .is_none_or(|c| !crate::analysis::is_name_letter(c) && !matches!(c, '_' | '.' | ':'));
        let after = line[end..].trim_start();
        if boundary && after.starts_with('(') {
            return true;
        }
        from = end;
    }
    false
}

/// #8999 review: a bare call of an imported entry trusts an own-looking
/// import prefix (`use <lib>::inner::entry;`). When the test file imports a
/// path whose first segment is the root library's name, that name must be the
/// library: not aliased, imported, globbed or declared as a module/binding in
/// the file or body, and no `include`-family macro may splice an unread
/// binding. A file with no such import, or a caller outside the root package,
/// is unaffected.
fn imported_own_crate_prefix_is_bound_to_the_library(
    index: &RustIndex,
    test: &TestSummary,
    caller: &FunctionSummary,
    call_line: usize,
) -> bool {
    let Some(crate_name) = index.root_library_name.as_deref() else {
        return true;
    };
    let Some(facts) = index.files().get(&test.file) else {
        return true;
    };
    if package_prefix(&caller.file).is_some() {
        return true;
    }
    let unraw = |name: &str| name.strip_prefix("r#").unwrap_or(name).to_string();
    // A nearer callable binding of the entry's name (a `const`/`static` of the
    // test file, which a `fn`/`let` shadow scan does not see) refuses.
    if declares_value_named(&facts.source, &caller.name) {
        return false;
    }
    let in_src_unit_test = !super::call_identity::under_tests_dir(&test.file);
    // In a unit test under `src/`, `crate::` is the library itself and goes
    // through the same suffix, declaration and binding proofs.
    let is_lib_first = |first: &str| first == crate_name || (in_src_unit_test && first == "crate");
    let binds_entry_locally = |source: &str| {
        super::reveal::flattened_use_paths(source)
            .iter()
            .any(|import| {
                let segments: Vec<&str> = import.path.split("::").collect();
                let local_root = matches!(segments.first(), Some(&("self" | "crate" | "super")));
                let names_entry = import
                    .alias
                    .as_deref()
                    .or_else(|| segments.last().copied())
                    .map(unraw)
                    .as_deref()
                    == Some(caller.name.as_str());
                if !(local_root && names_entry) {
                    return false;
                }
                if in_src_unit_test {
                    return !(segments.first() == Some(&"crate")
                        || import.alias.is_none()
                            && super::call_identity::unit_test_relative_import_names_entry(
                                index,
                                &test.file,
                                &test.name,
                                test.start_line,
                                &import.path,
                                caller,
                            ));
                }
                if segments.first() == Some(&"self")
                    && import.alias.is_none()
                    && super::owner_pin::integration_test_relative_import_delivers_entry(
                        index,
                        test,
                        &import.path,
                        caller,
                    )
                {
                    return false;
                }
                true
            })
    };
    if binds_entry_locally(&facts.source) || binds_entry_locally(&test.body) {
        return false;
    }
    let uses_prefix = super::reveal::flattened_use_paths(&facts.source)
        .iter()
        .any(|import| {
            // #21285: `use crate::other;` in the entry's own library says
            // nothing about the entry. Only an import that binds its name, or
            // a glob that may, needs the proof.
            if in_src_unit_test
                && super::helper_transfer::LinkReading::follows_added_links()
                && import.path.starts_with("crate::")
                && !import.path.ends_with('*')
                && import
                    .alias
                    .as_deref()
                    .or_else(|| import.path.rsplit("::").next())
                    .map(unraw)
                    .as_deref()
                    != Some(caller.name.as_str())
            {
                super::helper_transfer::LinkReading::note_added_link();
                return false;
            }
            // An absolute `::lib::..` import names the extern crate; it goes
            // through the same proof as the bare-name prefix.
            import
                .path
                .trim_start_matches("::")
                .split("::")
                .next()
                .map(unraw)
                .is_some_and(|first| is_lib_first(&first))
        });
    // A resolved relative import (#9971) carries no library prefix, but its
    // bare call still meets the nearer-binding vetoes below.
    let uses_relative = |source: &str| {
        super::reveal::flattened_use_paths(source)
            .iter()
            .any(|import| {
                let segments: Vec<&str> = import.path.split("::").collect();
                matches!(segments.first(), Some(&("self" | "super")))
                    && segments.last().map(|last| unraw(last)).as_deref()
                        == Some(caller.name.as_str())
            })
    };
    let relative_route = in_src_unit_test
        && !uses_prefix
        && (uses_relative(&facts.source) || uses_relative(&test.body));
    let integration_relative_route = !in_src_unit_test
        && !uses_prefix
        && super::reveal::flattened_use_paths(&facts.source)
            .iter()
            .any(|import| {
                import.path.split("::").next() == Some("self")
                    && import.alias.is_none()
                    && import.path.rsplit("::").next().map(unraw).as_deref()
                        == Some(caller.name.as_str())
                    && super::owner_pin::integration_test_relative_import_delivers_entry(
                        index,
                        test,
                        &import.path,
                        caller,
                    )
            });
    if !uses_prefix && !relative_route && !integration_relative_route {
        return true;
    }
    // Resolve the imported suffix, not just the prefix: every import of the
    // entry's name through the library must spell exactly the entry's module
    // path (`<lib>::<module path>::<entry>`). A path that reaches the name
    // through another module (a re-export such as `pub mod foreign { pub use
    // std::cmp::max; }`, which can leave the crate) or an entry whose module
    // path is unknown refuses.
    let entry_module = super::call_identity::definition_module_path(caller);
    // The library must actually bind that module path to the entry's file: no
    // cfg-selected alternate, `#[path]` remap, duplicate declaration or
    // spliced macro item on any segment.
    let module_bound = entry_module.as_deref().is_some_and(|module| {
        super::call_identity::library_module_path_is_bound(index, caller, module)
    });
    // A crate-root `pub use [crate::|self::]<module path>::<entry>;` re-exports
    // the entry from its own definition. Only top-level root `use` items
    // count (never a `use` inside a decoy module); every root binding of the
    // name must be such a public, plain, unaliased re-export; any other root
    // item named like the entry (a `const`/`static`/`fn`/type), a root glob or
    // a root macro refuses.
    let root_reexports_entry = |module: &[String]| {
        use ra_ap_syntax::{AstNode, ast, ast::HasModuleItem, ast::HasName, ast::HasVisibility};
        let Some(root) = index.files().get(Path::new("src/lib.rs")) else {
            return false;
        };
        let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&root.source) else {
            return false;
        };
        let mut reexports = 0usize;
        for item in parse.tree().items() {
            let named = match &item {
                ast::Item::Use(use_item) => {
                    for import in
                        super::reveal::flattened_use_paths(&use_item.syntax().text().to_string())
                    {
                        if import.path.ends_with('*') {
                            return false;
                        }
                        let bound = import
                            .alias
                            .as_deref()
                            .or_else(|| import.path.rsplit("::").next())
                            .map(unraw);
                        if bound.as_deref() != Some(caller.name.as_str()) {
                            continue;
                        }
                        let segments: Vec<String> = import
                            .path
                            .split("::")
                            .map(unraw)
                            .skip_while(|segment| segment == "crate" || segment == "self")
                            .collect();
                        let public = use_item
                            .visibility()
                            .is_some_and(|visibility| visibility.syntax().text() == "pub");
                        if !public
                            || import.alias.is_some()
                            || super::owner_pin::has_cfg_attr(use_item)
                            || segments.last().map(String::as_str) != Some(caller.name.as_str())
                            || segments[..segments.len() - 1] != *module
                        {
                            return false;
                        }
                        reexports += 1;
                    }
                    continue;
                }
                ast::Item::Fn(i) => i.name(),
                ast::Item::Const(i) => i.name(),
                ast::Item::Static(i) => i.name(),
                ast::Item::Struct(i) => i.name(),
                ast::Item::Enum(i) => i.name(),
                ast::Item::Union(i) => i.name(),
                ast::Item::Trait(i) => i.name(),
                ast::Item::TypeAlias(i) => i.name(),
                ast::Item::Module(i) => i.name(),
                ast::Item::MacroCall(_) | ast::Item::MacroRules(_) | ast::Item::MacroDef(_) => {
                    return false;
                }
                _ => continue,
            };
            if named.is_some_and(|name| name.text().trim_start_matches("r#") == caller.name) {
                return false;
            }
        }
        reexports == 1
    };
    let suffix_resolves = |source: &str| {
        super::reveal::flattened_use_paths(source)
            .iter()
            .all(|import| {
                let segments: Vec<&str> =
                    import.path.trim_start_matches("::").split("::").collect();
                if !segments
                    .first()
                    .map(|first| unraw(first))
                    .is_some_and(|first| is_lib_first(&first))
                {
                    return true;
                }
                let imported_last = segments.last().map(|last| unraw(last));
                let bound = import
                    .alias
                    .as_deref()
                    .map(unraw)
                    .or_else(|| imported_last.clone());
                if bound.as_deref() != Some(caller.name.as_str()) {
                    return true;
                }
                let Some(module) = entry_module.as_ref() else {
                    return false;
                };
                if !module_bound {
                    return false;
                }
                if imported_last.as_deref() != Some(caller.name.as_str()) || segments.len() < 2 {
                    return false;
                }
                let spelled: Vec<String> = segments[1..segments.len() - 1]
                    .iter()
                    .map(|segment| unraw(segment))
                    .collect();
                spelled == *module || (spelled.is_empty() && root_reexports_entry(module))
            })
    };
    // A nearer binding of the entry's name by an import that does not start
    // at the library (a function-local `use other::<entry>;`) shadows the
    // exact-looking file-level import.
    let foreign_binding = |source: &str| {
        super::reveal::flattened_use_paths(source)
            .iter()
            .any(|import| {
                let first = import
                    .path
                    .trim_start_matches("::")
                    .split("::")
                    .next()
                    .map(unraw);
                let bound = import
                    .alias
                    .as_deref()
                    .or_else(|| import.path.rsplit("::").next())
                    .map(unraw);
                bound.as_deref() == Some(caller.name.as_str())
                    && !first.is_some_and(|first| is_lib_first(&first))
            })
    };
    if foreign_binding(&test.body)
        || body_pattern_shadows_a_call(
            &test.body,
            &caller.name,
            call_line.checked_sub(test.start_line),
        )
    {
        return false;
    }
    if relative_route || integration_relative_route {
        return true;
    }
    if !suffix_resolves(&facts.source) || !suffix_resolves(&test.body) {
        return false;
    }
    // #15073: a lone `use <lib>::*;` glob delivers a crate-root entry the way
    // `use <lib>::<entry>;` does: the entry is defined in `src/lib.rs`, or the
    // root re-exports it exactly once, and no other glob in the test file or
    // body could also bring a same-named item in.
    let globs = |source: &str| {
        super::reveal::flattened_use_paths(source)
            .into_iter()
            .filter(|import| import.path.ends_with('*'))
            .collect::<Vec<_>>()
    };
    // The test file's text already holds the test body, so its globs are
    // counted once from the file.
    let all_globs = globs(&facts.source);
    let root_glob_delivers_entry = matches!(all_globs.as_slice(), [only] if {
        let segments: Vec<String> = only
            .path
            .trim_start_matches("::")
            .split("::")
            .map(unraw)
            .collect();
        only.alias.is_none()
            && !in_src_unit_test
            && segments.len() == 2
            && segments[0] == crate_name
            && segments[1] == "*"
    }) && entry_module
        .as_deref()
        .is_some_and(|module| module_bound && (module.is_empty() || root_reexports_entry(module)))
        && !test_file_declares_item_named(&facts.source, &caller.name)
        && glob_and_test_share_the_file_scope(&facts.source, &test.name);
    let rebinds = |source: &str| {
        super::reveal::flattened_use_paths(source)
            .iter()
            .any(|import| {
                (import.path.ends_with('*') && !root_glob_delivers_entry)
                    || import.path.rsplit("::").next().map(unraw).as_deref() == Some(crate_name)
                    || import.alias.as_deref().map(unraw).as_deref() == Some(crate_name)
            })
    };
    let stripped_file = strip_comments_and_strings(&facts.source);
    !super::call_identity::source_may_splice_items(&facts.source, true)
        && !file_may_bind_name(&stripped_file, crate_name)
        && !body_binds_owner_name(&test.body, crate_name)
        && !super::owner_pin::file_renames_to(&facts.source, crate_name)
        && !super::owner_pin::file_renames_to(&facts.source, &format!("r#{crate_name}"))
        && !rebinds(&facts.source)
        && !rebinds(&test.body)
}

/// Whether the test file's one glob import is a top-level item of the file
/// and the test `test_name` is a top-level function of the same file, so the
/// glob is in scope at the test's calls. A glob in a sibling module, a nested
/// block or the test's own body, a test inside a module, or a second `fn`
/// of the test's name anywhere in the file, declines (#15073).
fn glob_and_test_share_the_file_scope(source: &str, test_name: &str) -> bool {
    top_level_globs_beside_test(source, test_name) == Some(1)
}

/// How many glob imports are top-level items of the file, when `test_name`
/// names one `fn` of the file and that is a top-level one.
fn top_level_globs_beside_test(source: &str, test_name: &str) -> Option<usize> {
    use ra_ap_syntax::{AstNode, ast, ast::HasModuleItem, ast::HasName};
    let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
    let mut top_level_globs = 0usize;
    let mut top_level_test = false;
    for item in parse.tree().items() {
        match &item {
            ast::Item::Use(use_item) => {
                top_level_globs +=
                    super::reveal::flattened_use_paths(&use_item.syntax().text().to_string())
                        .iter()
                        .filter(|import| import.path.ends_with('*'))
                        .count();
            }
            ast::Item::Fn(function) => {
                top_level_test |= function
                    .name()
                    .is_some_and(|name| name.text().trim_start_matches("r#") == test_name);
            }
            _ => {}
        }
    }
    // The bare name is the only identity the test carries here, so a
    // same-named function anywhere else in the file (a decoy beside a nested
    // test) could be the one matched: the name must name exactly one `fn`.
    let functions_so_named = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function
                .name()
                .is_some_and(|name| name.text().trim_start_matches("r#") == test_name)
        })
        .count();
    (top_level_test && functions_so_named == 1).then_some(top_level_globs)
}

/// Whether the test file declares any item named `name` at any depth (a `fn`,
/// a tuple or unit `struct`, an enum, a `const`/`static`, a module, a macro),
/// or does not parse cleanly. A file item beats a glob import, so a root glob
/// delivers the library's entry only when no such item exists (#15073).
fn test_file_declares_item_named(source: &str, name: &str) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    let name = name.strip_prefix("r#").unwrap_or(name);
    parse.tree().syntax().descendants().any(|node| {
        let Some(item) = ast::Item::cast(node) else {
            return false;
        };
        let named = match &item {
            ast::Item::Fn(i) => i.name(),
            ast::Item::Const(i) => i.name(),
            ast::Item::Static(i) => i.name(),
            ast::Item::Struct(i) => i.name(),
            ast::Item::Enum(i) => i.name(),
            ast::Item::Union(i) => i.name(),
            ast::Item::Trait(i) => i.name(),
            ast::Item::TypeAlias(i) => i.name(),
            ast::Item::Module(i) => i.name(),
            ast::Item::MacroRules(i) => i.name(),
            ast::Item::MacroDef(i) => i.name(),
            _ => None,
        };
        named.is_some_and(|found| found.text().trim_start_matches("r#") == name)
    })
}

/// Whether the test file declares a `const` or `static` named `name` anywhere
/// (fail-closed: scope-aware visibility is a documented known limit).
fn declares_value_named(source: &str, name: &str) -> bool {
    let name = name.strip_prefix("r#").unwrap_or(name);
    // One walk of the file's tree answers every name. The helper-entry edge
    // asks once per (probe, calling test, hop), so a diff that changes many
    // functions of one file re-walked that file, and often re-parsed it, once
    // per changed function (#11738).
    let declared = crate::analysis::syntax::run_memo::memoize(
        crate::analysis::syntax::run_memo::Product::DeclaredValueNames,
        0,
        source,
        || declared_value_names(source).map(std::rc::Rc::new),
    );
    declared.is_none_or(|names| names.contains(name))
}

/// The names of every `const` and `static` item in `source`, raw prefixes
/// removed; `None` when the source does not parse cleanly.
fn declared_value_names(source: &str) -> Option<BTreeSet<String>> {
    use ra_ap_syntax::{AstNode, ast, ast::HasName};
    #[cfg(test)]
    DECLARED_VALUE_NAME_WALKS.with(|walks| walks.set(walks.get() + 1));
    let parse = crate::analysis::syntax::parse_clean_source_file(source)?;
    Some(
        parse
            .tree()
            .syntax()
            .descendants()
            .filter_map(|node| {
                let named = if let Some(item) = ast::Const::cast(node.clone()) {
                    item.name()
                } else {
                    ast::Static::cast(node)?.name()
                };
                named.map(|n| n.text().trim_start_matches("r#").to_string())
            })
            .collect(),
    )
}

#[cfg(test)]
thread_local! {
    /// Whole-file walks [`declared_value_names`] ran on this thread, so a test
    /// can prove the walk happens once per source within a run.
    static DECLARED_VALUE_NAME_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the test body binds `name` (a `let`, a closure or function
/// parameter, a match arm, or a nested value item: `fn`, `const`, `static`,
/// tuple/unit `struct`) in a lexical scope that contains
/// a direct call of `name`: only such a binding can shadow the imported entry.
/// A binding whose scope holds no call (`let _u = |name: u32| name + 1;`) does
/// not. An unparsable body refuses.
pub(in crate::analysis::classify) fn body_pattern_shadows_a_call(
    body: &str,
    name: &str,
    call_line_in_body: Option<usize>,
) -> bool {
    use ra_ap_syntax::{AstNode, TextRange, ast, ast::HasName};
    let name = name.strip_prefix("r#").unwrap_or(name);
    let wrapped = format!("fn __ripr_test_body() {{\n{body}\n}}\n");
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&wrapped) else {
        return true;
    };
    let root = parse.tree();
    // Direct call sites, including those inside macro arguments (token trees):
    // the name token followed by `(`, not a method, path tail or definition.
    let calls: Vec<TextRange> = root
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            use ra_ap_syntax::SyntaxKind::{
                COLON2, COMMENT, DOT, FN_KW, IDENT, L_PAREN, WHITESPACE,
            };
            let skip = |mut next: Option<ra_ap_syntax::SyntaxToken>, forward: bool| {
                while let Some(token) = &next {
                    if !matches!(token.kind(), WHITESPACE | COMMENT) {
                        break;
                    }
                    next = if forward {
                        token.next_token()
                    } else {
                        token.prev_token()
                    };
                }
                next
            };
            token.kind() == IDENT
                && token.text().trim_start_matches("r#") == name
                && skip(token.next_token(), true).is_some_and(|t| t.kind() == L_PAREN)
                && !skip(token.prev_token(), false)
                    .is_some_and(|t| matches!(t.kind(), DOT | COLON2 | FN_KW))
        })
        .map(|token| token.text_range())
        .collect();
    // The candidate call's own coordinate: only calls on its line are judged
    // (the wrapper adds one line before the body). When no call sits on that
    // line the decision falls back to every call (fail-closed).
    let on_candidate_line: Vec<TextRange> = call_line_in_body
        .map(|line| {
            calls
                .iter()
                .copied()
                .filter(|range| {
                    let offset = usize::from(range.start());
                    wrapped[..offset].matches('\n').count() == line + 1
                })
                .collect()
        })
        .unwrap_or_default();
    let calls = if on_candidate_line.is_empty() {
        calls
    } else {
        on_candidate_line
    };
    let block_of = |node: &ra_ap_syntax::SyntaxNode| {
        node.ancestors()
            .skip(1)
            .find(|a| ast::BlockExpr::can_cast(a.kind()))
            .map(|a| a.text_range())
    };
    let scope_of = |node: &ra_ap_syntax::SyntaxNode| -> Option<TextRange> {
        for ancestor in node.ancestors().skip(1) {
            if ast::ClosureExpr::can_cast(ancestor.kind())
                || ast::Fn::can_cast(ancestor.kind())
                || ast::MatchArm::can_cast(ancestor.kind())
                || ast::ForExpr::can_cast(ancestor.kind())
                || ast::IfExpr::can_cast(ancestor.kind())
                || ast::WhileExpr::can_cast(ancestor.kind())
            {
                return Some(ancestor.text_range());
            }
            if let Some(statement) = ast::LetStmt::cast(ancestor.clone()) {
                let block = block_of(statement.syntax())?;
                let start = statement.syntax().text_range().end();
                return Some(TextRange::new(start, block.end().max(start)));
            }
        }
        block_of(node)
    };
    root.syntax().descendants().any(|node| {
        let binds = if let Some(pattern) = ast::IdentPat::cast(node.clone()) {
            pattern
                .name()
                .is_some_and(|n| n.text().trim_start_matches("r#") == name)
        } else if let Some(item) = ast::Item::cast(node.clone()) {
            // A body-local item that binds the VALUE namespace under the name:
            // a fn, const, static, or a tuple/unit struct (its constructor).
            // Types, traits, modules, enums, unions and braced structs live in
            // the type namespace and cannot shadow a bare call.
            let item_name = match &item {
                ast::Item::Struct(i) => match i.field_list() {
                    Some(ast::FieldList::RecordFieldList(_)) => None,
                    _ => i.name(),
                },
                ast::Item::Fn(i) => i.name(),
                ast::Item::Const(i) => i.name(),
                ast::Item::Static(i) => i.name(),
                _ => None,
            };
            item_name.is_some_and(|n| n.text().trim_start_matches("r#") == name)
        } else {
            false
        };
        if !binds {
            return false;
        }
        if ast::Item::can_cast(node.kind()) {
            // Items are visible throughout their enclosing block.
            return block_of(&node)
                .is_none_or(|scope| calls.iter().any(|call| scope.contains_range(*call)));
        }
        match scope_of(&node) {
            Some(scope) => calls.iter().any(|call| scope.contains_range(*call)),
            None => true,
        }
    })
}

/// Whether `text` invokes the owner through the dependency's declared name,
/// spelled exactly `dependency_name::owner_name(` at a token boundary not
/// preceded by a longer path or a receiver.
fn is_qualified_owner_call(text: &str, qualified_name: &str) -> bool {
    super::helper_transfer::is_direct_call_site(text, qualified_name)
}

/// Whether the test's package declares a callable path dependency on the
/// other manifest: a direct forward edge whose captured section is normal
/// or dev dependencies (consumed by the competing-candidate guard).
/// Normal dependencies are callable from every target of the declaring
/// package; dev dependencies are additionally callable from its test
/// targets, which is the surface being classified. Build dependencies are
/// visible only to the build script, and the reverse direction provides
/// no route from the test crate to the owner — neither is callable here.
fn has_callable_forward_dependency(
    adjacency: &PathDependencyAdjacency,
    test_manifest: &str,
    dependency_manifest: &str,
) -> bool {
    adjacency
        .forward_dependency_declarations(test_manifest, dependency_manifest)
        .is_some_and(|declarations| {
            declarations.iter().any(|(section, _)| {
                matches!(
                    section,
                    PathDependencySection::Dependencies | PathDependencySection::DevDependencies
                )
            })
        })
}

/// The comment-and-string-stripped `source` and its file-level `use` text.
/// The dependency-edge rule asks for this pair once per candidate test per
/// probe, so a check that classifies many probes against one test file
/// rescanned the whole file each time; the run memo keeps one pair per
/// source text for the scope.
fn stripped_file_and_imports(source: &str) -> std::rc::Rc<(String, String)> {
    crate::analysis::syntax::run_memo::memoize(
        crate::analysis::syntax::run_memo::Product::StrippedFileImports,
        0,
        source,
        || {
            let stripped = strip_comments_and_strings(source);
            let imports = file_level_use_text(&stripped);
            std::rc::Rc::new((stripped, imports))
        },
    )
}

/// Whether the stripped body imports the owner name from the declaring
/// dependency: `use dependency_name::...owner_name;` in simple or nested
/// path form, or a brace list `use dependency_name::path::{a, b};` naming
/// the owner as a whole item. Aliased (`as`) and glob (`*`) imports are
/// refused — neither establishes that a bare call binds the owner's name
/// from this dependency — and any brace shape this conservative parser
/// cannot read is skipped (fail closed).
/// Extract the depth-zero `use` statements of a comment-and-string-stripped
/// source: file-level items only. A `use` inside a nested module is
/// invisible to tests outside that module, so nested text is dropped
/// rather than credited (#3619 review). Brace lists inside a `use`
/// statement are kept: their braces do not change the statement's depth.
pub(in crate::analysis) fn file_level_use_text(stripped: &str) -> String {
    let chars: Vec<char> = stripped.chars().collect();
    let mut depth_at = vec![0usize; chars.len() + 1];
    let mut depth = 0usize;
    for (index, ch) in chars.iter().enumerate() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth_at[index + 1] = depth;
    }
    let is_ident_char = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        let use_starts = depth_at[index] == 0
            && chars[index] == 'u'
            && (index == 0 || !is_ident_char(chars[index - 1]))
            && chars.get(index + 1).is_some_and(|ch| *ch == 's')
            && chars.get(index + 2).is_some_and(|ch| *ch == 'e')
            && chars.get(index + 3).is_some_and(|ch| !is_ident_char(*ch));
        if use_starts {
            let mut end = index;
            while end < chars.len() {
                if chars[end] == ';' && depth_at[end] == 0 {
                    break;
                }
                end += 1;
            }
            if end < chars.len() {
                out.extend(&chars[index..=end]);
                out.push('\n');
                index = end + 1;
                continue;
            }
        }
        index += 1;
    }
    out
}

fn imports_owner_from_dependency(stripped: &str, dependency_name: &str, owner_name: &str) -> bool {
    let use_prefix = format!("use {dependency_name}::");
    let mut search_from = 0usize;
    while let Some(rel) = stripped[search_from..].find(&use_prefix) {
        let at = search_from + rel;
        let keyword_delimited = at == 0
            || !stripped.as_bytes().get(at - 1).is_some_and(|byte| {
                (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || *byte == b'_'
            });
        if keyword_delimited && use_path_names_owner(&stripped[at + use_prefix.len()..], owner_name)
        {
            return true;
        }
        search_from = at + use_prefix.len();
    }
    false
}

/// Whether the `use` path beginning after `use dependency_name::` names the
/// owner as an imported item: the path before `;` must equal the owner, end
/// on a `::owner` segment, or — for a brace list — carry the owner as a
/// whole top-level item.
fn use_path_names_owner(rest: &str, owner_name: &str) -> bool {
    let Some(semicolon) = rest.find(';') else {
        return false;
    };
    let path = rest[..semicolon].trim();
    if path.contains(" as ") || path.contains('*') {
        return false;
    }
    match path.find('{') {
        None => path == owner_name || path.ends_with(&format!("::{owner_name}")),
        Some(brace) => {
            let items_text = &path[brace + 1..];
            let Some(items_text) = items_text.strip_suffix('}') else {
                return false;
            };
            if items_text.contains('{') || items_text.contains('}') {
                // Nested brace groups: the conservative parser refuses to
                // guess which level the owner would import from.
                return false;
            }
            items_text.split(',').any(|item| {
                let item = item.trim();
                !item.is_empty()
                    && (item == owner_name || item.ends_with(&format!("::{owner_name}")))
            })
        }
    }
}

/// Nearest discovered manifest directory owning `file` (longest prefix, the
/// same #3616 attribution rule the diff-scope expansion uses), as an
/// adjacency manifest identity. The scan root's own manifest is the empty
/// prefix. `None` when no discovered manifest directory covers the file:
/// the identity is unattributable and the admit fails closed.
/// Whether the package of `user` may name an item of the package of `target`:
/// a path dependency of any section, dev-dependencies included, leads from one
/// to the other, or the dependencies are not all known (#21625).
pub(in crate::analysis) fn package_may_name(
    adjacency: &PathDependencyAdjacency,
    manifest_dir_prefixes: &[String],
    user: &Path,
    target: &Path,
) -> bool {
    let (Some(user), Some(target)) = (
        nearest_manifest_identity(manifest_dir_prefixes, user),
        nearest_manifest_identity(manifest_dir_prefixes, target),
    ) else {
        return true;
    };
    if adjacency.status() != PathDependencyGraphStatus::Complete || user == target {
        return true;
    }
    let mut seen = BTreeSet::from([user.as_str()]);
    let mut pending = vec![user.as_str()];
    while let Some(manifest) = pending.pop() {
        for next in adjacency.forward_neighbors(manifest).into_iter().flatten() {
            if *next == target {
                return true;
            }
            if seen.insert(next) {
                pending.push(next);
            }
        }
    }
    false
}

pub(super) fn nearest_manifest_identity(
    manifest_dir_prefixes: &[String],
    file: &Path,
) -> Option<String> {
    let normalized = normalize_path(file);
    manifest_dir_prefixes
        .iter()
        .filter(|prefix| normalized.starts_with(prefix.as_str()))
        .max_by_key(|prefix| prefix.len())
        .map(|prefix| format!("{prefix}Cargo.toml"))
}

impl<'a> DependencyEdgeContext<'a> {
    /// The indexed functions named `name`, in index order.
    fn functions_named(&self, name: &str) -> &[&'a FunctionSummary] {
        // Read the universe on every call so a probe read trace still
        // records this admit's dependence on the whole function inventory.
        let functions = self.index.functions();
        self.functions_by_name
            .get_or_init(|| {
                let mut by_name = std::collections::HashMap::<_, Vec<_>>::new();
                for function in functions {
                    by_name
                        .entry(function.name.as_str())
                        .or_default()
                        .push(function);
                }
                by_name
            })
            .get(name)
            .map_or(&[], Vec::as_slice)
    }
}

/// #10127: for one owner, whether a test in `test_file` sits in a package that directly
/// declares the owner's package as a dependency, and that package defines no
/// other function of the owner's name. Both package identities come from the
/// discovered manifests (not from `src/`/`tests/` path shapes, which a
/// declared `[lib] path` root does not follow), and the path-dependency
/// graph must be complete. An unattributable file, an unrelated package, a
/// transitive dependent and a dependent that defines its own function of the
/// owner's name (so a bare call there need not reach the owner) all answer
/// `false`, which keeps the finding's actionable gap.
///
/// The answer splits into a question about the test file's package and one about
/// the entry symbol, so each is asked once per owner instead of once per
/// (test file, entry) pair at every level of a reach walk.
pub(in crate::analysis) struct DependentPackageAdmission<'c, 'a> {
    context: &'c DependencyEdgeContext<'a>,
    owner: &'c FunctionSummary,
    /// `None` when no answer can be `true`: the path-dependency graph is
    /// incomplete or the owner's file belongs to no discovered package.
    owner_manifest: Option<String>,
    packages: RefCell<HashMap<PathBuf, bool>>,
    entries: RefCell<HashMap<String, bool>>,
}

impl<'c, 'a> DependentPackageAdmission<'c, 'a> {
    pub(in crate::analysis) fn new(
        context: &'c DependencyEdgeContext<'a>,
        owner: &'c FunctionSummary,
    ) -> Self {
        let owner_manifest = (context.adjacency.status() == PathDependencyGraphStatus::Complete)
            .then(|| nearest_manifest_identity(context.manifest_dir_prefixes, &owner.file))
            .flatten();
        Self {
            context,
            owner,
            owner_manifest,
            packages: RefCell::new(HashMap::new()),
            entries: RefCell::new(HashMap::new()),
        }
    }

    pub(in crate::analysis) fn owner_id(&self) -> &SymbolId {
        &self.owner.id
    }

    pub(in crate::analysis) fn admits(&self, test_file: &Path, entry_symbol: &str) -> bool {
        self.admits_package_of(test_file) && self.admits_entry(entry_symbol)
    }

    /// The test-file half of [`Self::admits`]. When it is `false` for every
    /// file holding a test, no witness can be admitted and no walk is needed.
    pub(in crate::analysis) fn admits_package_of(&self, test_file: &Path) -> bool {
        if let Some(answer) = self.packages.borrow().get(test_file) {
            return *answer;
        }
        let answer = self.compute_package_answer(test_file);
        self.packages
            .borrow_mut()
            .insert(test_file.to_path_buf(), answer);
        answer
    }

    fn compute_package_answer(&self, test_file: &Path) -> bool {
        let context = self.context;
        let Some(owner_manifest) = &self.owner_manifest else {
            return false;
        };
        let Some(test_manifest) =
            nearest_manifest_identity(context.manifest_dir_prefixes, test_file)
        else {
            return false;
        };
        // A partially indexed test package may hold the competing definition
        // this check looks for.
        if *owner_manifest == test_manifest
            || context.unindexed_manifests.contains(&test_manifest)
            || !has_callable_forward_dependency(context.adjacency, &test_manifest, owner_manifest)
        {
            return false;
        }
        // A function of the owner's name in the test's package, or in another
        // package it can call, is a bare-call target as plausible as the
        // owner.
        let shadowed = context
            .functions_named(&self.owner.name)
            .iter()
            .any(|function| {
                function.id != self.owner.id
                    && self.package_of(function).is_some_and(|manifest| {
                        manifest == test_manifest
                            || (manifest != *owner_manifest
                                && has_callable_forward_dependency(
                                    context.adjacency,
                                    &test_manifest,
                                    &manifest,
                                ))
                    })
            });
        !shadowed
    }

    /// The entry half of [`Self::admits`]. A function of the entry symbol's
    /// name in the owner's own package makes the entry identity ambiguous
    /// (the name-only witness graph cannot say which definition the test
    /// calls), and the owner-package one would be a same-package chain
    /// entered from outside, so the gap stays.
    fn admits_entry(&self, entry_symbol: &str) -> bool {
        if let Some(answer) = self.entries.borrow().get(entry_symbol) {
            return *answer;
        }
        let wrapper_in_owner_package = self
            .context
            .functions_named(entry_symbol)
            .iter()
            .any(|function| self.package_of(function) == self.owner_manifest);
        let answer = !wrapper_in_owner_package;
        self.entries
            .borrow_mut()
            .insert(entry_symbol.to_string(), answer);
        answer
    }

    fn package_of(&self, function: &FunctionSummary) -> Option<String> {
        nearest_manifest_identity(self.context.manifest_dir_prefixes, &function.file)
    }
}

/// Whether `body` introduces a local binding of `owner_name` through a
/// `let` declaration (including `let mut`). Such a binding — a closure, a
/// shadowing local — is invisible to `index.functions()` and is the most
/// plausible resolution target for the bare call, so the dependency-edge
/// admit must not fire. Comment text is not distinguished: a spurious
/// match only ever suppresses the admit (under-emit).
fn body_binds_owner_name(body: &str, owner_name: &str) -> bool {
    if owner_name.is_empty() {
        return false;
    }
    let mut search_from = 0usize;
    while let Some(rel) = body[search_from..].find("let") {
        let at = search_from + rel;
        let keyword_delimited = at == 0
            || !body.as_bytes().get(at - 1).is_some_and(|byte| {
                (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || *byte == b'_'
            });
        let after = body[at + 3..].trim_start();
        let after = match after.strip_prefix("mut") {
            Some(tail) if tail.starts_with(char::is_whitespace) => tail.trim_start(),
            _ => after,
        };
        let binds = after.starts_with(owner_name)
            && after[owner_name.len()..]
                .chars()
                .next()
                .is_none_or(|character| {
                    !(crate::analysis::is_name_letter(character) || character == '_')
                });
        if keyword_delimited && binds {
            return true;
        }
        search_from = at + 3;
    }
    false
}

/// Comment- and string-stripped form of a test body: code content only.
/// Mirrors the `value_resolution::strip_comments_and_strings` semantics
/// (line comments, escaped string literals) and adds nested block comments
/// and raw string literals with hash delimiters, carried across lines the
/// way `owner_shape::strip_comments_and_strings` carries them, so import
/// or call evidence can never be fabricated from comment or string text
/// (#2972 review). Every ambiguity strips MORE: a lost evidence site only
/// suppresses the admit.
pub(super) fn strip_comments_and_strings(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    let mut block_depth = 0usize;
    let mut raw_hashes: Option<usize> = None;
    while let Some(ch) = chars.next() {
        if let Some(hashes) = raw_hashes {
            if ch == '"' {
                let mut seen = 0usize;
                while seen < hashes && chars.peek().is_some_and(|next| *next == '#') {
                    let _ = chars.next();
                    seen += 1;
                }
                if seen == hashes {
                    raw_hashes = None;
                }
            }
            if ch == '\n' {
                out.push('\n');
            } else {
                out.push(' ');
            }
            continue;
        }
        if block_depth > 0 {
            match (ch, chars.peek().copied()) {
                ('*', Some('/')) => {
                    let _ = chars.next();
                    block_depth -= 1;
                }
                ('/', Some('*')) => {
                    let _ = chars.next();
                    block_depth += 1;
                }
                _ => {}
            }
            if ch == '\n' {
                out.push('\n');
            } else {
                out.push(' ');
            }
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
                out.push('"');
                continue;
            }
            if ch == '\n' {
                out.push('\n');
            } else {
                out.push(' ');
            }
            continue;
        }
        match ch {
            '/' if chars.peek() == Some(&'/') => {
                for skipped in chars.by_ref() {
                    if skipped == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                let _ = chars.next();
                block_depth += 1;
                out.push(' ');
            }
            '"' => {
                in_string = true;
                out.push('"');
            }
            'r' => {
                let mut hashes = 0usize;
                while chars.peek().is_some_and(|next| *next == '#') {
                    let _ = chars.next();
                    hashes += 1;
                }
                if chars.peek().is_some_and(|next| *next == '"') {
                    let _ = chars.next();
                    raw_hashes = Some(hashes);
                    out.push(' ');
                } else {
                    out.push('r');
                    for _ in 0..hashes {
                        out.push('#');
                    }
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Return whether `test_file` is the changed file itself or its canonical
/// companion test file. `probe_path` is the changed file's root-relative
/// path from [`probe_index_path`]. Companions compare Rust module identity
/// ([`module_stem`]): the module's own name and its `_test`/`_tests`
/// variants. The test-grip relation (`test_grip_evidence/related_tests.rs`)
/// keys `SameTestFile` on the same module identity.
fn same_test_file(probe_file: &Path, probe_path: Option<&str>, test_file: &Path) -> bool {
    // Inline tests in the changed file are its own tests, whatever the file is
    // called. Non-UTF-8 paths fail closed (#3545): lossy conversion could fake
    // a match.
    let Some(test_text) = test_file.to_str() else {
        return false;
    };
    if probe_path.is_some_and(|probe_path| {
        !probe_path.is_empty() && normalize_path(Path::new(test_text)) == probe_path
    }) {
        return true;
    }
    // Compare module identity (#5395): `mod.rs` takes its directory's name and
    // a crate root has none, so `serialize/mod.rs` and `tokenizer/mod.rs` (or
    // two crates' `lib.rs`) no longer pair through a shared bare stem.
    let (Some(probe_stem), Some(test_stem)) = (module_stem(probe_file), module_stem(test_file))
    else {
        return false;
    };
    (test_stem == probe_stem
        || test_stem == format!("{probe_stem}_test")
        || test_stem == format!("{probe_stem}_tests"))
        && probe_path
            .or(probe_file.to_str())
            .is_some_and(|probe| companion_scope_admits(probe, test_text))
}

/// Whether a test file whose module stem matches a changed source file can
/// be that file's companion (#7527). A shared leaf name is not module
/// identity: `src/foo.rs` and `src/bar/foo.rs` are different modules, and a
/// root crate's `src/serialize.rs` is not a member crate's
/// `crates/b/tests/serialize.rs`.
///
/// The changed file's crate is everything before its last `src/` segment.
/// A test under that crate's `src/` must sit beside the changed module (its
/// parent module path, ignoring `tests`/`test` directories) or directly
/// inside it. A test elsewhere in the crate (`tests/foo.rs`,
/// `tests/foo/mod.rs`) keeps the leaf-name match unless its path shape puts
/// it in a nested package. A test outside the crate does not pair.
///
/// A changed file with no `src/` segment, and an absolute path on either
/// side, cannot be scoped; those keep the leaf-name match. The test-grip
/// relation applies the same rule.
pub(in crate::analysis) fn companion_scope_admits(probe_file: &str, test_file: &str) -> bool {
    let probe = normalize_path(Path::new(probe_file));
    let test = normalize_path(Path::new(test_file));
    if path_is_absolute_form(Path::new(&probe)) || path_is_absolute_form(Path::new(&test)) {
        return true;
    }
    let Some((crate_prefix, probe_module)) = split_at_last_src(&probe) else {
        return true;
    };
    let Some(rest) = test.strip_prefix(crate_prefix) else {
        return false;
    };
    let Some(test_module) = rest.strip_prefix("src/") else {
        return package_prefix(Path::new(rest)).is_none();
    };
    let probe_module = module_components(probe_module);
    let test_module = module_components(test_module);
    let (Some((probe_leaf, probe_parent)), Some((test_leaf, test_parent))) =
        (probe_module.split_last(), test_module.split_last())
    else {
        return false;
    };
    let beside: Vec<&str> = test_parent
        .iter()
        .copied()
        .filter(|segment| !matches!(*segment, "tests" | "test"))
        .collect();
    beside == probe_parent
        || (beside == probe_module
            && (test_leaf != probe_leaf || beside.len() != test_parent.len()))
}

/// Split a normalized relative path at its last `src/` directory segment:
/// the crate prefix (empty, or ending in `/`) and the path under `src/`.
fn split_at_last_src(path: &str) -> Option<(&str, &str)> {
    if let Some(at) = path.rfind("/src/") {
        return Some((&path[..=at], &path[at + "/src/".len()..]));
    }
    path.strip_prefix("src/").map(|under| ("", under))
}

/// The module path a file under `src/` names: its directories, then its
/// stem, with `mod.rs` standing for its directory.
fn module_components(under_src: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = under_src.split('/').collect();
    if let Some(last) = parts.last_mut() {
        *last = match last.rfind('.') {
            Some(0) | None => last,
            Some(extension) => &last[..extension],
        };
    }
    if parts.len() > 1 && parts.last() == Some(&"mod") {
        parts.pop();
    }
    parts
}

/// The changed file's path in the index's root-relative form (#6791).
///
/// Probe locations are joined onto the analysis root (`--root`), while index
/// and test paths are root-relative. With the root known, stripping it is
/// exact. Without it (callers that build their own candidate index), the
/// changed file is inferred: the longest indexed
/// path that the probe path ends with on a segment boundary; the owner's file
/// counts as indexed. A shorter match is a different file that only shares a
/// tail, such as the root crate's `src/lib.rs` for a member crate's
/// `crates/a/src/lib.rs`. The owner's file is exact; without an owner this
/// relies on the changed file being indexed. A changed file the workspace
/// walk skips (an ignored directory such as `fixtures/`) is not indexed, and
/// an ownerless probe in it can still resolve to a shorter indexed tail. A
/// probe with no indexed tail keeps its own path, so it can only match a
/// test path exactly. Non-UTF-8 paths fail closed (#3545).
fn probe_index_path(
    probe_file: &Path,
    analysis_root: Option<&Path>,
    owner_fn: Option<&FunctionSummary>,
    index: &RustIndex,
) -> Option<String> {
    let probe_text = probe_file.to_str()?;
    // The analysis root is exact: strip it and the rest is the changed
    // file's root-relative path.
    if let Some(relative) = analysis_root.and_then(|root| probe_file.strip_prefix(root).ok()) {
        let relative = normalize_path(Path::new(relative.to_str()?));
        if !relative.is_empty() {
            return Some(relative);
        }
    }
    let probe_path = normalize_path(Path::new(probe_text));
    let owner_path = owner_fn
        .and_then(|owner| owner.file.to_str())
        .map(|file| normalize_path(Path::new(file)));
    // Longest first: the whole path, then each tail after a `/`. One map
    // lookup per path segment, not a scan of every indexed file.
    let tails = std::iter::once(probe_path.as_str()).chain(
        probe_path
            .match_indices('/')
            .map(|(slash, _)| &probe_path[slash + 1..]),
    );
    let mut tails = tails.filter(|tail| !tail.is_empty());
    // The owner's file is the exact root-relative path, so it wins over an
    // indexed tail that reaches into the root's own segments (root `app`
    // holding both `src/main.rs` and a member `app/src/main.rs`).
    if let Some(owner_path) = owner_path
        && tails.clone().any(|tail| tail == owner_path)
    {
        return Some(owner_path);
    }
    let indexed = tails.find(|tail| index.files().get(Path::new(tail)).is_some());
    Some(indexed.map_or_else(|| probe_path.clone(), str::to_string))
}

/// The Rust module a source path names: its file stem, except that `mod.rs`
/// takes the name of its directory and a crate root (`lib.rs`, `main.rs`)
/// names no module (#5395). `None` when no module identity exists, including
/// non-UTF-8 paths, which fail closed like [`cross_host_stem`].
pub(in crate::analysis) fn module_stem(path: &Path) -> Option<String> {
    let stem = cross_host_stem(path)?;
    match stem.as_str() {
        "" | "lib" | "main" => None,
        "mod" => {
            let text = path.to_str()?.replace('\\', "/");
            let mut parts = text.rsplit('/');
            let _file = parts.next();
            parts
                .next()
                .filter(|dir| !dir.is_empty() && *dir != "." && *dir != ".." && *dir != "src")
                .map(str::to_string)
        }
        _ => Some(stem),
    }
}

/// Extract the file stem on any host: split on both separator flavors
/// (a probe path recorded with `\` must resolve on Unix and vice versa),
/// then strip the extension the way [`std::path::Path::file_stem`] does.
/// Non-UTF-8 paths fail closed — lossy conversion could collapse distinct
/// names into one stem and fake a canonical-companion relation (#3545
/// review).
fn cross_host_stem(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let unified = text.replace('\\', "/");
    let name = unified.rsplit('/').next()?;
    let stem = match name.rfind('.') {
        Some(0) | None => name,
        Some(extension) => &name[..extension],
    };
    Some(stem.to_string())
}

pub(super) fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}

/// Whether a lowercased test name contains a probe token, lowercased, as
/// whole `_`-separated words (`vat` in `vat_boundary_is_checked`,
/// `loyalty_price` in `loyalty_price_rounds`).
///
/// A raw substring test let short tokens and generic Rust names link
/// thousands of unrelated tests (`new` in `renews_`, `Weak` in `weakly_`,
/// `format` in every formatting test), so every probe fanned out to most of
/// the suite. A domain word such as `vat` still links `vat_boundary_..`.
///
/// A single-word token that many test names use (`changed`, `owner`, `line`
/// in this repository's own suite) names no particular code either, so it is
/// skipped when it is one of `common_words`; a multi-word token such as
/// `changed_arm` is specific enough by itself.
///
/// The match only narrows the old substring test: it never splits a
/// CamelCase token into words. Splitting `MalformedSource` related
/// `malformed_source_variant_is_distinct`, a test that never calls the
/// changed code, and its strong assertion then read as the discriminator
/// once another test supplied reach, so a mutation no test catches read
/// `exposed`.
#[cfg(test)]
fn test_name_names_probe_token(
    test_name: &str,
    token: &str,
    common_words: &BTreeSet<String>,
) -> bool {
    test_name_word_token(token, common_words)
        .is_some_and(|word| test_name_has_word(test_name, &word))
}

/// The lowercased form of `token` that `test_name_names_probe_token` looks
/// for, or `None` when the token is too short, generic, or common. It
/// depends only on the probe, so the test loop computes it once per probe.
fn test_name_word_token(token: &str, common_words: &BTreeSet<String>) -> Option<String> {
    if token.len() < 3 || GENERIC_PROBE_TOKENS.contains(&token) {
        return None;
    }
    let lowered = token.to_ascii_lowercase();
    (!common_words.contains(&lowered)).then_some(lowered)
}

/// `format!("_{test_name}_").contains(&format!("_{word}_"))` without the two
/// allocations per (test, token) pair: some occurrence of `word`, overlapping
/// ones included, is bounded by `_` or the name's ends on both sides.
fn test_name_has_word(test_name: &str, word: &str) -> bool {
    let bytes = test_name.as_bytes();
    let mut from = 0;
    while let Some(found) = test_name.get(from..).and_then(|rest| rest.find(word)) {
        let start = from + found;
        let end = start + word.len();
        if (start == 0 || bytes[start - 1] == b'_') && (end == bytes.len() || bytes[end] == b'_') {
            return true;
        }
        from = start + test_name[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Whether some word of `test_name` starts with `word`: `snap_rounds_up` names
/// `round` by an ordinary word ending, `upscaled` does not name `scale`.
fn test_name_starts_word(test_name: &str, word: &str) -> bool {
    test_name
        .match_indices('_')
        .map(|(at, _)| at + 1)
        .chain([0])
        .any(|start| test_name[start..].starts_with(word))
}

/// Tokens so widespread across a package's tests that sharing one ties no
/// test to a probe: test-name words and assertion-observed tokens that more
/// than `max(16, tests / 100)` of that package's tests use. Counted per
/// package (`package_prefix` of the test file) so another crate's common
/// token cannot silence the only local test that asserts it. The floor
/// keeps small workspaces' domain words (`vat`, `loyalty`) usable.
#[derive(Clone, Debug, Default)]
struct CommonTestTokens {
    by_package: BTreeMap<Option<String>, PackageCommonTokens>,
}

#[derive(Clone, Debug, Default)]
struct PackageCommonTokens {
    name_words: BTreeSet<String>,
    assertion_tokens: BTreeSet<String>,
}

static NO_COMMON_TOKENS: PackageCommonTokens = PackageCommonTokens {
    name_words: BTreeSet::new(),
    assertion_tokens: BTreeSet::new(),
};

impl CommonTestTokens {
    fn new<'a>(tests: impl IntoIterator<Item = &'a TestSummary>) -> Self {
        let mut packages: BTreeMap<Option<String>, Vec<&TestSummary>> = BTreeMap::new();
        for test in tests {
            packages
                .entry(package_prefix(&test.file))
                .or_default()
                .push(test);
        }
        let by_package = packages
            .into_iter()
            .map(|(package, tests)| {
                let name_words = common_across_tests(&tests, |test| {
                    test.name
                        .to_ascii_lowercase()
                        .split('_')
                        .filter(|word| !word.is_empty())
                        .map(str::to_string)
                        .collect()
                });
                let assertion_tokens = common_across_tests(&tests, |test| {
                    test.assertions
                        .iter()
                        .flat_map(|assertion| assertion.observed_tokens.iter().cloned())
                        .collect()
                });
                (
                    package,
                    PackageCommonTokens {
                        name_words,
                        assertion_tokens,
                    },
                )
            })
            .collect();
        Self { by_package }
    }

    /// Common tokens among the tests of `package` (the owner's
    /// `package_prefix`); none when that package has no tests.
    fn for_package(&self, package: Option<&str>) -> &PackageCommonTokens {
        self.by_package
            .get(&package.map(str::to_string))
            .unwrap_or(&NO_COMMON_TOKENS)
    }
}

/// Tokens that more than `max(16, tests / 100)` tests carry, counting each
/// test once per token.
fn common_across_tests(
    tests: &[&TestSummary],
    tokens_of: impl Fn(&TestSummary) -> BTreeSet<String>,
) -> BTreeSet<String> {
    let threshold = (tests.len() / 100).max(16);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for test in tests {
        for token in tokens_of(test) {
            *counts.entry(token).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > threshold)
        .map(|(token, _)| token)
        .collect()
}

/// Strict and reserved Rust keywords: syntax, never a behavior name. A raw
/// identifier (`r#match`) tokenizes to its bare word and is dropped too, which
/// only withholds a weak name link (fail closed).
const RUST_KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "Self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// Identifiers that appear in so many Rust bodies that naming one in a test
/// name says nothing about which code the test reaches.
const GENERIC_PROBE_TOKENS: &[&str] = &[
    "String",
    "Result",
    "Option",
    "Error",
    "format",
    "return",
    "clone",
    "collect",
    "expect",
    "unwrap",
    "insert",
    "contains",
    "to_string",
    "as_str",
    "into_iter",
    "value",
    "values",
    "Default",
    "default",
    "assert",
    "assert_eq",
    "false",
    "true",
    "new",
    "len",
    "iter",
    "map",
    "get",
    "set",
    "Some",
    "None",
    "self",
    "Self",
    "Vec",
    "Box",
    "mut",
    "let",
    "str",
    "usize",
    "u32",
    "u64",
    "i32",
    "i64",
    "f64",
    "bool",
    "into",
    "from",
    "test",
    "tests",
];

/// Whether the root-relative `path` is a package's root `build.rs`: the file
/// name is `build.rs` and no `src`, `tests`, `examples` or `benches`
/// directory sits above it. A `package.build = "tools/gen.rs"` script is not
/// recognised and keeps the ordinary relation rules.
pub(in crate::analysis) fn is_root_build_script(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    parts.next() == Some("build.rs")
        && !parts.any(|part| matches!(part, "src" | "tests" | "examples" | "benches"))
}

/// The one authority for "no package test can reach this build script": the
/// root-relative `path` is a root `build.rs` and no source file of its own
/// package mounts it (#9173). Both the related-test gate and the
/// `no_static_path` next step read this answer.
pub(in crate::analysis) fn root_build_script_unmounted(index: &RustIndex, path: &str) -> bool {
    is_root_build_script(path) && !package_mounts_build_script(index, path)
}

/// Whether any indexed source file of the build script's own package mounts
/// it. The package is the script's directory; a file belongs to it only
/// through a conventional target directory (`src`, `tests`, `examples`,
/// `benches`) directly below, so a workspace member (`member/tests/x.rs`)
/// or a nested package (`a/b/src/lib.rs` for `a/build.rs`) does not count.
/// Library, binary and test-helper files all count.
fn package_mounts_build_script(index: &RustIndex, script: &str) -> bool {
    let package_dir = script.strip_suffix("build.rs").unwrap_or("");
    index.files().iter().any(|(file, facts)| {
        let normalized = normalize_path(file);
        let Some(rest) = normalized.strip_prefix(package_dir) else {
            return false;
        };
        let first = rest.split('/').next().unwrap_or("");
        rest.contains('/')
            && matches!(first, "src" | "tests" | "examples" | "benches")
            && source_mounts_build_script(&facts.data().source)
    })
}

/// Whether `source` mounts a build script: an `include!` or `#[path]` whose
/// arguments hold a string-literal path with an exact `build.rs` component.
/// Including the script's generated `OUT_DIR` output is not a mount. Comments and string
/// literals are masked first, so a mention in either, `mybuild.rs`, and
/// `build.rs.bak` do not count; a multi-line argument list is read whole.
fn source_mounts_build_script(source: &str) -> bool {
    if !source.contains("include!") && !source.contains("#[path") {
        return false;
    }
    let (masked, literals) = mask_comments_and_literals(source);
    ["include!", "#[path"].iter().any(|needle| {
        masked.match_indices(needle).any(|(at, _)| {
            let args = &masked[at + needle.len()..];
            let span = &args[..balanced_end(args)];
            literal_ids(span).any(|id| {
                literals.get(id).is_some_and(|literal| {
                    literal.split(['/', '\\']).any(|part| part == "build.rs")
                })
            })
        })
    })
}

/// Replace comments with spaces and every string literal with `"<n>"`
/// (`n` indexes the returned literal contents), so structure scans cannot be
/// fooled by text inside comments or strings. Char literals become `' '`.
fn mask_comments_and_literals(source: &str) -> (String, Vec<String>) {
    let chars: Vec<char> = source.chars().collect();
    let mut masked = String::with_capacity(source.len());
    let mut literals = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0usize;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if chars[i] == '\n' {
                        masked.push('\n');
                    }
                    i += 1;
                }
            }
            masked.push(' ');
        } else if c == 'r'
            && (next == Some('"') || next == Some('#'))
            && raw_string_hashes(&chars, i).is_some()
            && !masked.ends_with(|prev: char| crate::analysis::is_name_letter(prev) || prev == '_')
        {
            let hashes = raw_string_hashes(&chars, i).unwrap_or(0);
            let start = i + 2 + hashes;
            let mut end = start;
            while end < chars.len()
                && !(chars[end] == '"' && (0..hashes).all(|k| chars.get(end + 1 + k) == Some(&'#')))
            {
                end += 1;
            }
            literals.push(chars[start..end.min(chars.len())].iter().collect());
            masked.push_str(&format!("\"{}\"", literals.len() - 1));
            i = (end + 1 + hashes).min(chars.len());
        } else if c == '"' {
            let mut literal = String::new();
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    literal.push(chars[i + 1]);
                    i += 2;
                } else {
                    literal.push(chars[i]);
                    i += 1;
                }
            }
            i += 1;
            literals.push(literal);
            masked.push_str(&format!("\"{}\"", literals.len() - 1));
        } else if c == '\'' && is_char_literal(&chars, i) {
            i += 1;
            if chars.get(i) == Some(&'\\') {
                i += 1;
            }
            while i < chars.len() && chars[i] != '\'' {
                i += 1;
            }
            i += 1;
            masked.push_str("' '");
        } else {
            masked.push(c);
            i += 1;
        }
    }
    (masked, literals)
}

/// The `#` count of a raw string opening at `at` (`r"`, `r#"`), if it is one.
fn raw_string_hashes(chars: &[char], at: usize) -> Option<usize> {
    let mut hashes = 0;
    while chars.get(at + 1 + hashes) == Some(&'#') {
        hashes += 1;
    }
    (chars.get(at + 1 + hashes) == Some(&'"')).then_some(hashes)
}

/// `'x'` and `'\n'` are char literals; `'a` followed by anything else is a
/// lifetime or label.
fn is_char_literal(chars: &[char], at: usize) -> bool {
    match chars.get(at + 1) {
        Some('\\') => true,
        Some(_) => chars.get(at + 2) == Some(&'\''),
        None => false,
    }
}

/// Length of the argument group that starts `args`: through the matching
/// close of an opening bracket, or up to the first unmatched close (`]` of
/// `#[path = "..."]`).
fn balanced_end(args: &str) -> usize {
    let mut depth = 0usize;
    for (at, c) in args.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 {
                    return at;
                }
                depth -= 1;
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    args.len()
}

/// The literal indexes named by `"<n>"` placeholders in masked text.
fn literal_ids(masked: &str) -> impl Iterator<Item = usize> + '_ {
    masked
        .split('"')
        .skip(1)
        .step_by(2)
        .filter_map(|id| id.parse().ok())
}

/// The string literals of a probe expression, split from its code (#13843).
///
/// `code_tokens` are the identifier tokens outside every string literal and
/// comment, plus the `{name}` captures of format strings; `literals` are the
/// contents of each terminated string literal, read by the shared lexical
/// scan ([`string_literal_spans`]), so a quote in a comment, a character
/// literal or an escape never opens one.
struct ProbeLiterals {
    code_tokens: BTreeSet<String>,
    literals: Vec<String>,
}

impl ProbeLiterals {
    fn new(expression: &str) -> Self {
        let masked = mask_comments_and_strings(expression);
        let mut code_tokens: BTreeSet<String> =
            extract_identifier_tokens(&masked).into_iter().collect();
        let literals = literal_contents(expression);
        // A `{name}` or `{name:…}` capture in a formatting macro's template
        // names a live binding (Rust 2021 inline arguments). The same braces
        // in an ordinary string are data and stay out of `code_tokens`.
        for (open, close, _) in string_literal_spans(expression) {
            if opens_format_template(masked.get(..open).unwrap_or_default()) {
                code_tokens.extend(format_captures(&expression[open + 1..close]));
            }
        }
        Self {
            code_tokens,
            literals,
        }
    }

    /// Whether `token` may tie an assertion with `oracle_text` to the probe:
    /// always for a code token, and for a literal-only word only when one of
    /// the assertion's own string literals equals a probe literal holding
    /// that word. Substring containment is not enough: a one-word literal
    /// (`name: "status"`) must not relate every assertion naming `status`.
    fn admits(&self, token: &str, oracle_text: &str) -> bool {
        if self.code_tokens.contains(token) {
            return true;
        }
        let quoted = literal_contents(oracle_text);
        self.literals.iter().any(|literal| {
            extract_identifier_tokens(literal)
                .iter()
                .any(|word| word == token)
                && quoted.iter().any(|candidate| candidate == literal)
        })
    }
}

/// Whether masked code before a literal's quote directly opens the template
/// argument of a formatting macro. Raw-string prefixes are already outside the
/// literal and are ignored along with whitespace and any delimiter spelling.
fn opens_format_template(before: &str) -> bool {
    let before = before.trim_end_matches('#');
    let before = before.strip_suffix('r').unwrap_or(before).trim_end();
    let Some(before) = before.strip_suffix(['(', '[', '{']) else {
        return false;
    };
    let Some(name) = before.trim_end().strip_suffix('!') else {
        return false;
    };
    let name = name.trim_end();
    // #14089: Unicode `XID_Continue` keeps a name with a mark such as the
    // virama U+094D whole, and the found char's width keeps the slice on a
    // char boundary.
    let leaf_start = name
        .char_indices()
        .rev()
        .find(|(_, ch)| !(*ch == '_' || unicode_ident::is_xid_continue(*ch)))
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    matches!(
        &name[leaf_start..],
        "format" | "format_args" | "print" | "println" | "eprint" | "eprintln" | "panic"
    )
}

/// The unprocessed contents of every terminated string literal in `text`.
fn literal_contents(text: &str) -> Vec<String> {
    string_literal_spans(text)
        .into_iter()
        .filter_map(|(open, close, _)| text.get(open + 1..close))
        .filter(|contents| !contents.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// Identifier captures in a format string: `{name}`, `{name:?}`, `{name:>8}`.
/// Escaped `{{` and positional or empty captures yield nothing.
fn format_captures(literal: &str) -> Vec<String> {
    let mut captures = Vec::new();
    let mut rest = literal;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        if let Some(escaped) = after.strip_prefix('{') {
            rest = escaped;
            continue;
        }
        let name: String = after
            .chars()
            .take_while(|ch| crate::analysis::is_name_letter(ch) || *ch == '_')
            .collect();
        let tail = &after[name.len()..];
        if !name.is_empty()
            && !name.starts_with(|ch: char| ch.is_ascii_digit())
            && (tail.starts_with('}') || tail.starts_with(':'))
        {
            captures.push(name);
        }
        rest = after;
    }
    captures
}

/// Weak declaration introducers that are not reserved words: `union` and
/// `macro_rules` are legal identifiers outside a declaration, so they cannot
/// live in `RUST_KEYWORDS`. A token whose every occurrence in `text` is the
/// declaration form (`union Name {`, `union Name<T>`, `macro_rules!`) is syntax
/// shared by unrelated code and must not seed assertion-target affinity
/// (#9171); an occurrence used as an identifier (`a.union(b)`, `let union`)
/// keeps the token.
fn is_declaration_only_token(text: &str, token: &str) -> bool {
    if token != "union" && token != "macro_rules" {
        return false;
    }
    let bytes = text.as_bytes();
    let is_ident = |b: u8| (b.is_ascii_alphanumeric() || !b.is_ascii()) || b == b'_';
    let mut declaration_seen = false;
    let mut start = 0;
    while let Some(found) = text[start..].find(token) {
        let at = start + found;
        let end = at + token.len();
        start = end;
        let bounded =
            (at == 0 || !is_ident(bytes[at - 1])) && (end >= bytes.len() || !is_ident(bytes[end]));
        if !bounded {
            continue;
        }
        let rest = text[end..].trim_start();
        let is_declaration = if token == "macro_rules" {
            rest.starts_with('!')
        } else {
            let after_gap = text[end..].len() > rest.len();
            let name_len = rest.bytes().take_while(|b| is_ident(*b)).count();
            let tail = rest[name_len..].trim_start();
            after_gap
                && name_len > 0
                && !rest.as_bytes()[0].is_ascii_digit()
                && (tail.starts_with('{')
                    || tail.starts_with('<')
                    || tail
                        .strip_prefix("where")
                        .is_some_and(|after| after.bytes().next().is_none_or(|b| !is_ident(b))))
        };
        if !is_declaration {
            // A genuine identifier use keeps the token.
            return false;
        }
        declaration_seen = true;
    }
    declaration_seen
}

/// Whether a test file is named for the probe's source stem: the stem is a
/// whole `_` word of the test file's own stem (`tests/pricing.rs`,
/// `pricing_edge_tests.rs`), or the test file's immediate parent directory is
/// named for it and the file itself has a test-like name (`tests`, `test`,
/// `mod`, `test_*`, `*_test`, `*_tests`: `pricing/tests.rs`,
/// `pricing/boundary_tests.rs`), wherever that directory sits.
///
/// A raw substring of the whole path linked every test under a directory
/// that merely contains the stem (`python.rs` to all of `python/**`,
/// `evidence.rs` to `test_grip_evidence/**`), so one finding listed thousands
/// of related tests.
fn test_path_names_probe_stem(test_file: &Path, stem: &str) -> bool {
    if stem.is_empty() {
        return false;
    }
    let path = normalize_path(test_file);
    let mut components = path.rsplit('/');
    let test_stem = normalized_file_stem(test_file);
    let _file = components.next();
    let parent = components.next().unwrap_or_default();
    let words_name_stem = |text: &str| format!("_{text}_").contains(&format!("_{stem}_"));
    words_name_stem(&test_stem)
        || (parent == stem
            && (test_stem == "tests"
                || test_stem == "test"
                || test_stem == "mod"
                || test_stem.starts_with("test_")
                || test_stem.ends_with("_tests")
                || test_stem.ends_with("_test")))
}

/// Extract a source-file stem after normalizing separators from either host.
/// Analysis inputs can contain paths produced on a different platform than the
/// host running the association pass. Non-UTF-8 paths fail closed: lossy
/// replacement characters can collapse distinct leaf names onto one stem and
/// fabricate file-name affinity (#3599; same guard as the grip-side copy
/// added in #3598).
fn normalized_file_stem(path: &Path) -> String {
    let Some(text) = path.to_str() else {
        return String::new();
    };
    let unified = text.replace('\\', "/").trim_start_matches("./").to_string();
    let file = unified.rsplit('/').next().unwrap_or_default();
    Path::new(file)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .to_string()
}

/// #3235: one authority for recognizing an absolute path form on any host —
/// Unix-rooted, Windows drive-prefixed, or host-absolute. Shared by
/// `package_prefix` (which cannot derive a package scope from such a path
/// without a `crates/` segment) and the package guards in
/// `find_related_tests`, which fail closed when both sides of a candidate
/// relation are unscopable absolute paths.
pub(super) fn path_is_absolute_form(path: &Path) -> bool {
    let normalized = normalize_path(path);
    let has_drive_prefix = normalized.as_bytes().get(1).copied() == Some(b':');
    path.is_absolute() || normalized.starts_with('/') || has_drive_prefix
}

/// The workspace-package scope of a source path (`crates/foo/src/lib.rs`
/// -> `crates/foo/`; a relative path keeps the directories above `crates/`,
/// so `rust/crates/foo/src/lib.rs` -> `rust/crates/foo/`, #15299), or `None`
/// when the path carries no package scope:
/// single-crate relative paths (`src/lib.rs`, `tests/basic.rs`) and
/// absolute paths are unscopable (#3235). Shared with the classifier's
/// evidence stage, whose cross-package same-name defeat gate (#3731 review
/// G1) compares the changed owner's package against each related test's.
pub(in crate::analysis) fn package_prefix(path: &Path) -> Option<String> {
    let normalized = normalize_path(path);
    let crate_relative = normalized
        .strip_prefix("crates/")
        .map(|rest| ("", rest))
        .or_else(|| normalized.rsplit_once("/crates/"));
    if let Some((leading, crate_relative)) = crate_relative
        && let Some((crate_name, package_relative)) = crate_relative.split_once('/')
        && (package_relative.starts_with("src/") || package_relative.starts_with("tests/"))
    {
        // Keep the directories above `crates/`: a workspace nested below the
        // analysis root (`rust/crates/x`) or two workspaces that both have a
        // `crates/x` are distinct packages, not one.
        if path_is_absolute_form(path) {
            return Some(format!("crates/{crate_name}/"));
        }
        let leading = if leading.is_empty() {
            String::new()
        } else {
            format!("{leading}/")
        };
        return Some(format!("{leading}crates/{crate_name}/"));
    }
    if path_is_absolute_form(path) {
        return None;
    }
    for marker in ["/src/", "/tests/"] {
        if let Some(idx) = normalized.rfind(marker) {
            let prefix = &normalized[..idx];
            if prefix.is_empty() {
                return None;
            }
            return Some(format!("{prefix}/"));
        }
    }
    None
}

fn is_ident_byte(byte: u8) -> bool {
    (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_'
}

/// Whether `ch` continues a Rust identifier (Unicode `XID_Continue`, plus `_`).
fn ident_continues(ch: char) -> bool {
    ch == '_' || crate::analysis::is_name_letter(ch) || unicode_ident::is_xid_continue(ch)
}

pub(in crate::analysis) fn ident_boundary(text: &str, start: usize, end: usize) -> bool {
    let before_ok = start == 0
        || text
            .get(..start)
            .and_then(|before| before.chars().next_back())
            .is_none_or(|ch| !ident_continues(ch));
    let after_ok = end >= text.len()
        || text
            .get(end..)
            .and_then(|after| after.chars().next())
            .is_none_or(|ch| !ident_continues(ch));
    before_ok && after_ok
}

/// The name that ends at `end_exclusive`, past any blanks before it.
///
/// It stops at the first character no name can hold, `、` as much as `,`: a
/// caller asks for every name of a file, so a walk through a long run of text
/// outside ASCII would make the check quadratic (#22019).
fn ident_ending_at(text: &str, end_exclusive: usize) -> Option<&str> {
    let head = text
        .get(..end_exclusive.min(text.len()))?
        .trim_end_matches(|ch: char| ch.is_ascii_whitespace());
    let name = head
        .char_indices()
        .rev()
        .take_while(|(_, ch)| ident_continues(*ch))
        .last()
        .map(|(start, _)| &head[start..])?;
    Some(name)
}

fn qualified_head_prefix(prefix: &str) -> bool {
    prefix.ends_with("::") || prefix.ends_with('#')
}

/// The primitive type a suffixed numeric literal names (`5f64`, `0xffu8`,
/// `1_000usize`, `2e3f32`), or `None` for anything else. An unsuffixed
/// literal gets its type from inference, which ripr does not run, so it stays
/// unresolved and fails closed. In hex, octal and binary only an integer
/// suffix counts: `0x1f32` is the integer `0x1f32`, not an `f32`.
fn suffixed_numeric_literal_type(literal: &str) -> Option<&str> {
    const INTEGER_SUFFIXES: [&str; 12] = [
        "i128", "isize", "i16", "i32", "i64", "i8", "u128", "usize", "u16", "u32", "u64", "u8",
    ];
    const FLOAT_SUFFIXES: [&str; 2] = ["f32", "f64"];
    if !literal.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let radix_digits = |body: &str| -> Option<fn(u8) -> bool> {
        let digits: fn(u8) -> bool = if body.starts_with("0x") {
            |b| b.is_ascii_hexdigit()
        } else if body.starts_with("0o") {
            |b| (b'0'..=b'7').contains(&b)
        } else if body.starts_with("0b") {
            |b| b == b'0' || b == b'1'
        } else {
            return None;
        };
        Some(digits)
    };
    for suffix in INTEGER_SUFFIXES {
        let Some(body) = literal.strip_suffix(suffix) else {
            continue;
        };
        let valid = match radix_digits(body) {
            Some(digits) => {
                let rest = &body.as_bytes()[2..];
                rest.iter().any(|&b| b != b'_') && rest.iter().all(|&b| b == b'_' || digits(b))
            }
            None => body.bytes().all(|b| b == b'_' || b.is_ascii_digit()),
        };
        if valid {
            return Some(suffix);
        }
    }
    for suffix in FLOAT_SUFFIXES {
        let Some(body) = literal.strip_suffix(suffix) else {
            continue;
        };
        if radix_digits(body).is_none() && is_decimal_float_body(body) {
            return Some(suffix);
        }
    }
    None
}

/// `1`, `1.5`, `1_0.2_5`, `2e3`, `1.5E-3`: a decimal literal body that a float
/// suffix may follow. A trailing `.` (`1.f64`) is a field access, not a
/// literal, so it is refused.
fn is_decimal_float_body(body: &str) -> bool {
    let digits = |part: &str| {
        part.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && part.bytes().all(|b| b == b'_' || b.is_ascii_digit())
    };
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(at) => (&body[..at], Some(&body[at + 1..])),
        None => (body, None),
    };
    let mantissa_ok = match mantissa.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(mantissa),
    };
    let exponent_ok = exponent.is_none_or(|exp| {
        let exp = exp.strip_prefix(['+', '-']).unwrap_or(exp);
        exp.bytes().any(|b| b.is_ascii_digit())
            && exp.bytes().all(|b| b == b'_' || b.is_ascii_digit())
    });
    mantissa_ok && exponent_ok
}

fn skip_ws_if_paren(text: &str, after_name: usize) -> bool {
    let bytes = text.as_bytes();
    let mut i = after_name;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    bytes.get(i).copied() == Some(b'(')
}

/// Self-type of an impl-method owner from its parser-backed symbol id
/// (`src/lib.rs::impl Iterator for WhileSome::size_hint` → `WhileSome`).
/// `None` for free functions. Generics, references, and path prefixes are
/// stripped so a `let it = WhileSome { .. }` binding can match.
pub(in crate::analysis) fn impl_self_type_name(owner_id: &str) -> Option<String> {
    let impl_rest = owner_id.split("::impl ").nth(1)?;
    let impl_body = impl_rest.rsplit_once("::")?.0;
    let self_ty = match impl_body.rsplit_once(" for ") {
        Some((_, ty)) => ty,
        None => impl_body,
    };
    compact_impl_type_name(self_ty)
}

/// Whether an impl-method owner's self type carries type arguments
/// (`impl Render for Site<u8>`), so its compact name (`Site`) is not the
/// complete identity and a receiver of a sibling specialization would match
/// it (#13041 review). A plain named self type is the only one whose compact
/// name is also its complete identity.
pub(in crate::analysis) fn impl_self_type_is_specialized(owner_id: &str) -> bool {
    let Some(impl_rest) = owner_id.split("::impl ").nth(1) else {
        return false;
    };
    let Some(impl_body) = impl_rest.rsplit_once("::").map(|(body, _)| body) else {
        return false;
    };
    let self_ty = match impl_body.rsplit_once(" for ") {
        Some((_, ty)) => ty,
        None => impl_body,
    };
    let ty = self_ty.trim();
    // A reference self type (`impl Render for &f64`) is a different impl from
    // the value type, and the compact name strips the `&`, so it must be
    // refused rather than credited to the value owner (#13041 review).
    if ty.starts_with('&') {
        return true;
    }
    let ty = ty.strip_prefix("mut ").unwrap_or(ty).trim();
    ty.contains('<')
}

/// Trait of a trait-impl method owner from its symbol id
/// (`src/lib.rs::impl Render for f64::render` → `Render`). `None` for
/// inherent impls and free functions, and for a generic trait
/// (`impl From<f64> for Meters`): its associated functions take the type
/// parameter, not `Self`, as their argument, so `From::from(x)` cannot
/// select one of its impls by `x`.
pub(in crate::analysis) fn impl_trait_name(owner_id: &str) -> Option<String> {
    let impl_rest = owner_id.split("::impl ").nth(1)?;
    let impl_body = impl_rest.rsplit_once("::")?.0;
    let (trait_ty, _) = impl_body.rsplit_once(" for ")?;
    if trait_ty.contains('<') {
        return None;
    }
    compact_impl_type_name(trait_ty)
}

/// The trait named by a trait-impl owner's symbol id, generic or not
/// (`impl From<f64> for Meters::from` → `From`). `None` for inherent impls and
/// free functions.
pub(in crate::analysis) fn owner_trait_name(owner_id: &str) -> Option<String> {
    let impl_rest = owner_id.split("::impl ").nth(1)?;
    let impl_body = impl_rest.rsplit_once("::")?.0;
    let (trait_ty, _) = impl_body.rsplit_once(" for ")?;
    compact_impl_type_name(trait_ty)
}

/// The trait a trait-path call to `owner` dispatches through, for
/// [`method_call_resolves_to_impl`]. Only a method taking `self` is selected
/// by its first argument: an associated function such as
/// `FromF64::from_f64(2.5f64)` takes its `Self` from the expected return
/// type, which ripr does not infer, so it gets no trait and fails closed.
pub(in crate::analysis) fn owner_dispatch_trait(owner: &FunctionSummary) -> Option<String> {
    if !owner.item.has_self_param {
        return None;
    }
    impl_trait_name(&owner.id.0)
}

/// The compact name of an annotation written as one unqualified path segment.
/// `crate::foreign::Widget` keeps its module prefix out of `compact_impl_type_name`,
/// so a qualified annotation is refused here rather than read as `Widget`
/// (#8782 item 1).
fn unqualified_annotation_type_name(ty: &str) -> Option<String> {
    let head = ty.trim();
    let head = head.strip_prefix('&').unwrap_or(head).trim();
    let head = head.strip_prefix("mut ").unwrap_or(head).trim();
    let head = head.strip_prefix("dyn ").unwrap_or(head).trim();
    let head = head.split('<').next()?;
    if head.contains("::") {
        return None;
    }
    compact_impl_type_name(ty)
}

/// The path of an annotation written `krate::Type`, `&krate::Type` or
/// `krate::Type<..>` (#22588). `crate`, `self` and `super` name a module, and
/// a longer path names one the caller does not read.
fn crate_qualified_annotation(ty: &str) -> Option<&str> {
    let ty = ty.trim();
    let ty = ty.strip_prefix('&').unwrap_or(ty).trim_start();
    let ty = ty.strip_prefix("mut ").unwrap_or(ty);
    let path = ty.split('<').next()?.trim();
    let (krate, name) = path.split_once("::")?;
    let plain = |segment: &str| {
        !segment.is_empty()
            && segment
                .chars()
                .all(|c| crate::analysis::is_name_letter(c) || c == '_')
    };
    (plain(krate) && plain(name) && !matches!(krate, "crate" | "self" | "super" | "Self"))
        .then_some(path)
}

fn compact_impl_type_name(ty: &str) -> Option<String> {
    let ty = ty.trim();
    let ty = ty.strip_prefix('&').unwrap_or(ty).trim();
    let ty = ty.strip_prefix("mut ").unwrap_or(ty).trim();
    let ty = ty.strip_prefix("dyn ").unwrap_or(ty).trim();
    let ty = ty.split('<').next()?.trim();
    let name = ty.rsplit("::").next()?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn last_let_statement<'a>(body: &'a str, binding: &str) -> Option<&'a str> {
    if binding.is_empty() {
        return None;
    }
    let bytes = body.as_bytes();
    let mut last = None;
    let mut search = 0usize;
    while let Some(relative) = body[search..].find("let ") {
        let let_at = search + relative;
        let mut i = let_at + 4;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if body[i..].starts_with("mut") && ident_boundary(body, i, i + 3) {
            i += 3;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
        }
        if body[i..].starts_with(binding) && ident_boundary(body, i, i + binding.len()) {
            let stmt_end = body[i..]
                .find(';')
                .map(|offset| i + offset)
                .unwrap_or(body.len());
            let stmt = &body[let_at..stmt_end];
            // A previously admitted annotation may contain a semicolon in a
            // const argument after an inner '='. Its reader now needs the
            // complete type. Preserve the old prefix requirement and keep
            // initializer-only bindings at their existing statement boundary.
            let typed = stmt.find('=').is_some_and(|eq| stmt[..eq].contains(':'));
            last = Some(if typed { &body[let_at..] } else { stmt });
        }
        search = let_at + 1;
    }
    last
}

fn let_binding_in_scope_at(parse_body: &str, let_at: usize, call_at: usize) -> bool {
    const WRAPPER: &str = "fn ripr_receiver_scope() {\n";
    let source = format!("{WRAPPER}{parse_body}\n}}");
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&source) else {
        return true;
    };
    let syntax = parse.tree().syntax().clone();
    let offset = WRAPPER.len() + let_at;
    let token = syntax
        .token_at_offset((offset as u32).into())
        .right_biased()
        .or_else(|| syntax.token_at_offset((offset as u32).into()).left_biased());
    let Some(token) = token else {
        return true;
    };
    let block = token
        .parent()
        .into_iter()
        .flat_map(|node| node.ancestors())
        .find_map(ast::BlockExpr::cast);
    if let Some(block) = block {
        let range = block.syntax().text_range();
        let call_offset = (WRAPPER.len() + call_at) as u32;
        call_offset >= u32::from(range.start()) && call_offset <= u32::from(range.end())
    } else {
        true
    }
}

fn ident_pat_binds_name(pattern: Option<ast::Pat>, name: &str) -> bool {
    let raw = name.trim_start_matches("r#");
    pattern.is_some_and(|pattern| {
        pattern
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .any(|pattern| {
                pattern
                    .name()
                    .is_some_and(|bound| bound.text().trim_start_matches("r#") == raw)
            })
    })
}

/// Whether a closure/`for`/`match` binding or `if let` guard shadows `name`
/// at the call site used by the text receiver matcher (#6858).
fn receiver_binding_shadowed_at(parse_body: &str, name: &str, call_at: usize) -> bool {
    const WRAPPER: &str = "fn ripr_receiver_scope() {\n";
    let source = format!("{WRAPPER}{parse_body}\n}}");
    let offset = WRAPPER.len() + call_at.min(parse_body.len());
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(&source) else {
        return true;
    };
    let syntax = parse.tree().syntax().clone();
    let offset_u32 = offset as u32;
    let token = syntax
        .token_at_offset(offset_u32.into())
        .right_biased()
        .or_else(|| syntax.token_at_offset(offset_u32.into()).left_biased());
    let Some(token) = token else {
        return true;
    };
    for ancestor in token.parent().into_iter().flat_map(|node| node.ancestors()) {
        if let Some(closure) = ast::ClosureExpr::cast(ancestor.clone())
            && closure.param_list().is_some_and(|list| {
                list.params()
                    .any(|param| ident_pat_binds_name(param.pat(), name))
            })
            && closure.body().is_some_and(|body| {
                let body_range = body.syntax().text_range();
                offset_u32 >= u32::from(body_range.start())
                    && offset_u32 <= u32::from(body_range.end())
            })
        {
            return true;
        }
        if let Some(for_loop) = ast::ForExpr::cast(ancestor.clone())
            && ident_pat_binds_name(for_loop.pat(), name)
            && for_loop.loop_body().is_some_and(|body| {
                let body_range = body.syntax().text_range();
                offset_u32 >= u32::from(body_range.start())
                    && offset_u32 <= u32::from(body_range.end())
            })
        {
            return true;
        }
        if let Some(arm) = ast::MatchArm::cast(ancestor.clone())
            && ident_pat_binds_name(arm.pat(), name)
        {
            return true;
        }
        if let Some(if_expr) = ast::IfExpr::cast(ancestor.clone())
            && if_expr.condition().is_some_and(|condition| {
                condition
                    .syntax()
                    .descendants()
                    .filter_map(ast::LetExpr::cast)
                    .any(|binding| ident_pat_binds_name(binding.pat(), name))
            })
        {
            if if_expr.else_branch().is_some_and(|else_branch| {
                let else_range = else_branch.syntax().text_range();
                offset_u32 >= u32::from(else_range.start())
                    && offset_u32 <= u32::from(else_range.end())
            }) {
                continue;
            }
            return true;
        }
        if let Some(while_expr) = ast::WhileExpr::cast(ancestor.clone())
            && while_expr.condition().is_some_and(|condition| {
                condition
                    .syntax()
                    .descendants()
                    .filter_map(ast::LetExpr::cast)
                    .any(|binding| ident_pat_binds_name(binding.pat(), name))
            })
        {
            return true;
        }
    }
    false
}

/// The `let` binding of `name` live at `call_at`, scanning only `prefix`.
fn live_let_statement_before<'a>(
    prefix: &'a str,
    full_body: &'a str,
    parse_body: &str,
    name: &str,
    call_at: usize,
) -> Option<&'a str> {
    if name.is_empty() || call_at == 0 || prefix.is_empty() {
        return None;
    }
    let bytes = prefix.as_bytes();
    let before = prefix.len().min(full_body.len());
    let mut last = None;
    let mut search = 0usize;
    while let Some(relative) = prefix[search..before].find("let ") {
        let let_at = search + relative;
        let mut i = let_at + 4;
        while i < before && i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= before {
            break;
        }
        if prefix[i..before].starts_with("mut") && ident_boundary(prefix, i, i + 3) {
            i += 3;
            while i < before && i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
        }
        if i >= before {
            break;
        }
        if prefix[i..before].starts_with(name) && ident_boundary(prefix, i, i + name.len()) {
            let stmt_end = prefix[i..before]
                .find(';')
                .map(|offset| i + offset)
                .unwrap_or(before);
            if stmt_end >= before || !let_binding_in_scope_at(parse_body, let_at, call_at) {
                search = let_at + 1;
                continue;
            }
            let stmt = &prefix[let_at..stmt_end];
            let typed = stmt.find('=').is_some_and(|eq| stmt[..eq].contains(':'));
            last = Some(if typed { &prefix[let_at..before] } else { stmt });
        }
        search = let_at + 1;
    }
    last
}

/// The type a `let` binding certainly has: its annotation, or a constructor
/// written as one segment (`Tile(1)`, `Tile { .. }`). Unlike
/// [`let_binding_type_head`] an associated call (`Factory::new()`) is not
/// read: its name says nothing about the type it returns.
pub(in crate::analysis) fn let_binding_certain_type_head<'a>(
    body: &'a str,
    binding: &str,
) -> Option<&'a str> {
    let stmt = last_let_statement(body, binding)?;
    let eq = stmt.find('=')?;
    if let Some(colon) = stmt[..eq].find(':') {
        return type_head(&stmt[colon + 1..eq]).and_then(|(segments, _)| segments.last().copied());
    }
    let init = &stmt[eq + 1..];
    if !initializer_is_one_head_expr(init) {
        return None;
    }
    match type_head(init)? {
        (segments, Some(b'(' | b'{')) if segments.len() == 1 => segments.first().copied(),
        _ => None,
    }
}

/// Whether the operand expression ending just before byte `end` of `code`
/// (comments and strings masked) has type `ty`: a unit value, a bound
/// identifier, or a constructor call or struct literal whose head is `ty`.
/// Method chains, fields and anything unbalanced fail closed.
pub(in crate::analysis) fn expr_ending_at_has_type(code: &str, end: usize, ty: &str) -> bool {
    let Some(before) = code.get(..end) else {
        return false;
    };
    let lets = before.rfind(';').map_or("", |at| &before[..=at]);
    let end = before.trim_end().len();
    match code.as_bytes().get(end.wrapping_sub(1)) {
        Some(b')' | b'}') => bracketed_expr_has_type(code, end, ty, lets, false),
        Some(_) => ident_ending_at(code, end)
            .is_some_and(|ident| ident == ty || let_binding_mentions_type(lets, ident, ty)),
        None => false,
    }
}

/// Whether the binding's own type is `type_name`: its annotation
/// (`let x: Site = ..`) or its initializer head (`Site::new(..)`,
/// `Site { .. }`, `&mut Site::default()`). A type named only inside nested
/// arguments (`Cache::new(Site::default())`) is not the binding's type.
pub(in crate::analysis) fn let_binding_mentions_type(
    body: &str,
    binding: &str,
    type_name: &str,
) -> bool {
    let_binding_mentions_type_at(body, body, body, body.len(), binding, type_name)
}

/// Whether the latest `let` of `binding` in `body` (everything before the
/// use, comments and strings masked) is unannotated and initialized by exactly
/// the crate-qualified struct literal `krate::type_name { .. }` (#14407): the
/// same latest-`let` reading [`let_binding_certain_type_head`] gives a
/// one-segment literal. The caller supplies `krate` only after establishing
/// that it names the owner's own library unshadowed ([`own_crate_qualifier`]),
/// and rejects a rebinding after the call itself.
pub(in crate::analysis) fn let_binding_is_crate_qualified_literal(
    body: &str,
    binding: &str,
    krate: &str,
    type_name: &str,
) -> bool {
    // A latest-`let` text read cannot tell block scopes apart, so a second
    // `let` of the same name anywhere before the use refuses (#14407).
    let_statement_count(body, binding) == 1
        && last_let_statement(body, binding).is_some_and(|stmt| {
            stmt.find('=').is_some_and(|eq| {
                !stmt[..eq].contains(':')
                    && initializer_is_crate_qualified_literal(&stmt[eq + 1..], krate, type_name)
            })
        })
}

/// How many `let [mut] binding` statements `body` holds, by the same text
/// reading as [`last_let_statement`].
pub(in crate::analysis) fn let_statement_count(body: &str, binding: &str) -> usize {
    let mut count = 0;
    let mut rest = body;
    while let Some(stmt) = last_let_statement(rest, binding) {
        count += 1;
        let at = stmt.as_ptr() as usize - rest.as_ptr() as usize;
        rest = &rest[..at];
    }
    count
}

/// Whether `init` is one struct literal (`Counter { .. }`,
/// `krate::Counter { .. }`) with nothing after it (#14407).
pub(in crate::analysis) fn initializer_is_struct_literal(init: &str) -> bool {
    let init = init.trim();
    let init = init.strip_suffix(';').map_or(init, str::trim_end);
    initializer_is_one_head_expr(init) && matches!(type_head(init), Some((_, Some(b'{'))))
}

/// Whether `init` is one struct literal whose head is exactly
/// `krate::type_name` (`rg::Counter { n: 5 }`), with nothing after it.
pub(in crate::analysis) fn initializer_is_crate_qualified_literal(
    init: &str,
    krate: &str,
    type_name: &str,
) -> bool {
    let init = init.trim();
    let init = init.strip_suffix(';').map_or(init, str::trim_end);
    initializer_is_one_head_expr(init)
        && matches!(type_head(init), Some((segments, Some(b'{')))
            if segments.as_slice() == [krate, type_name])
}

fn let_binding_mentions_type_at(
    prefix: &str,
    full_body: &str,
    parse_body: &str,
    call_at: usize,
    binding: &str,
    type_name: &str,
) -> bool {
    if receiver_binding_shadowed_at(parse_body, binding, call_at.saturating_sub(1)) {
        return false;
    }
    live_let_statement_before(prefix, full_body, parse_body, binding, call_at).is_some_and(|stmt| {
        if let Some(head) = let_statement_type_head(stmt) {
            head == type_name
        } else if let Some(eq) = stmt.find('=') {
            stmt[..eq].find(':').is_none() && literal_type_head(&stmt[eq + 1..]) == Some(type_name)
        } else {
            false
        }
    })
}

fn let_statement_type_head(stmt: &str) -> Option<&str> {
    let eq = stmt.find('=')?;
    let pattern = &stmt[..eq];
    if let Some(colon) = pattern.find(':') {
        // Full annotation consumption may only narrow the previous compact
        // authority, including its bounded generic-specialization handling.
        let prior_head = type_head(&pattern[colon + 1..])?.0.last().copied()?;
        // The first '=' may belong to an associated-type binding or a const
        // argument. Read the complete annotation before finding its assignment.
        let annotation = &stmt[colon + 1..];
        let (segments, tail) = type_head_tail(annotation, skip_annotation_generic_args)?;
        let [name] = segments.as_slice() else {
            return None;
        };
        if *name != prior_head {
            return None;
        }
        let tail = tail.strip_prefix("::").map_or(tail, str::trim_start);
        let tail = if tail.starts_with('<') {
            &tail[skip_annotation_generic_args(tail.as_bytes(), 0)?..]
        } else {
            tail
        };
        let tail = tail.trim_start();
        return (tail.starts_with('=') && !tail.starts_with("==") && !tail.starts_with("=>"))
            .then_some(*name);
    }
    let init = &stmt[eq + 1..];
    initializer_is_one_head_expr(init)
        .then(|| initializer_type_head(init))
        .flatten()
}

/// Complete a type annotation's generic arguments without treating function
/// arrows or grouped const expressions as angle delimiters. Callers already
/// mask literals and comments. Keep this separate from initializer turbofish
/// admission so preserving annotations cannot widen constructor recognition.
fn skip_annotation_generic_args(bytes: &[u8], open: usize) -> Option<usize> {
    if bytes.get(open) != Some(&b'<') {
        return None;
    }
    let mut depth = 0usize;
    let mut groups = Vec::new();
    for (offset, byte) in bytes.get(open..)?.iter().enumerate() {
        match byte {
            b'(' => groups.push(b')'),
            b'[' => groups.push(b']'),
            b'{' => groups.push(b'}'),
            b')' | b']' | b'}' if groups.pop() != Some(*byte) => return None,
            b'<' if groups.is_empty() => depth += 1,
            b'>' if groups.is_empty() && bytes.get(open + offset - 1) != Some(&b'-') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether an initializer is a single path, call or struct literal with
/// nothing after it: `Site::new().cache()` or `Site::new()?` may have another
/// type, so they do not type the binding from their head.
fn initializer_is_one_head_expr(init: &str) -> bool {
    let init = init.trim();
    let init = init.strip_suffix(';').map_or(init, str::trim_end);
    let init = init.strip_prefix('&').map_or(init, str::trim_start);
    let init = init.strip_prefix("mut ").map_or(init, str::trim_start);
    let bytes = init.as_bytes();
    let Some(&last) = bytes.last() else {
        return false;
    };
    let path_end = match last {
        b')' | b'}' => {
            let open_byte = if last == b')' { b'(' } else { b'{' };
            let Some(open) = matching_open(bytes, bytes.len() - 1, open_byte, last) else {
                return false;
            };
            let mut end = open;
            if open_byte == b'{' {
                while end > 0 && bytes[end - 1].is_ascii_whitespace() {
                    end -= 1;
                }
            }
            end
        }
        _ => bytes.len(),
    };
    path_start(bytes, path_end) == 0
}

/// Type an expression's head evaluates to, from syntax alone: `Site { .. }`,
/// `Site(..)`, one of the conventional constructors (`Site::new(..)`,
/// `Site::default()`, `Site::from(..)`), an enum tuple variant
/// (`Shape::Circle(..)`) or an associated item (`Shape::Circle`).
/// Any other associated call (`Site::make_cache()`) may return another type
/// and fails closed. So do the `new_*`/`from_*`/`with_*` spellings: the prefix
/// is a naming convention, not a return type, and `Site::with_cache()` may
/// return a `Cache` (#8782 item 2). There is no return-type lookup here.
/// Module-qualified heads stay unresolved: this matcher receives only a
/// compact impl name, so the final segment cannot establish type identity.
fn initializer_type_head(expr: &str) -> Option<&str> {
    let (segments, next) = type_head(expr)?;
    match (segments.as_slice(), next) {
        // A CamelCase call after a module segment is a qualified tuple
        // struct, whose root cannot be resolved from the compact impl name.
        ([.., module, call], Some(b'('))
            if is_variant_name(call) && module.starts_with(|c: char| c.is_ascii_lowercase()) =>
        {
            None
        }
        ([ty, call], Some(b'(')) => {
            (is_constructor_name(call) || is_variant_name(call)).then_some(*ty)
        }
        ([last], Some(b'(') | Some(b'{')) => Some(last),
        ([ty, assoc], None) => is_variant_name(assoc).then_some(*ty),
        ([ty], None) => is_variant_name(ty).then_some(*ty),
        _ => None,
    }
}

/// Whether a receiver initializer names `impl_type` for the bounded receiver
/// rule. Only an unqualified spelling counts: a qualifier (`foreign::Site`)
/// is not established as the owner's module. A struct literal, tuple-struct call
/// or CamelCase variant names the type directly; every associated call,
/// including `new`/`from_*`/`with_*`, needs the indexed declaration to return
/// `Self`/the type (`factory`), so a constructor-sounding name alone grants
/// nothing and no index fails closed.
fn initializer_names_impl_type(
    expr: &str,
    impl_type: &str,
    factory: &dyn Fn(&str, &str) -> bool,
) -> bool {
    let Some((segments, next)) = type_head(expr) else {
        return false;
    };
    match (segments.as_slice(), next) {
        ([ty], Some(b'{')) => *ty == impl_type,
        // Tuple-struct call or a free function head; a bare `Ty()` is never
        // the type literal `Ty` when a same-named function could run (#8917).
        ([ty], Some(b'(')) => factory("", ty),
        ([ty, name], Some(b'(')) => *ty == impl_type && factory(ty, name),
        // `krate::Ty { .. }` (#14407): the same crate-prefix authority (checked
        // before the variant arm below, which would otherwise take it); the
        // literal itself names the type, so no constructor is consulted.
        ([krate, ty], Some(b'{')) if *ty == impl_type => {
            factory(&format!("{krate}::{ty}"), CRATE_QUALIFIED_STRUCT_LITERAL)
                // `Ty::Ty { .. }`: a struct variant named like its enum.
                || (*krate == impl_type && is_variant_name(ty))
        }
        ([ty, name], _) => *ty == impl_type && is_variant_name(name),
        // `krate::Ty::name(..)` (#14036): the factory reads the crate prefix
        // through the `krate::Ty` spelling and accepts only the root
        // package's own unshadowed library name.
        ([krate, ty, name], Some(b'(')) if *ty == impl_type => {
            factory(&format!("{krate}::{ty}"), name)
        }
        _ => false,
    }
}

/// The only indexed `fn name` in an inherent `impl ty` block is a synchronous
/// associated fn (no `self`) whose entire return type is `Self` or `ty`.
/// Zero or several declarations, `Result<Self>`-style wrappers and `async`
/// fail closed.
fn associated_fn_returns_own_type(index: &RustIndex, ty: &str, name: &str) -> bool {
    let mut declarations = index.functions().iter().filter(|function| {
        function.name == name
            && matches!(&function.item.container,
                FunctionContainer::Inherent { self_ty } if base_type_name(self_ty) == ty)
    });
    let (Some(function), None) = (declarations.next(), declarations.next()) else {
        return false;
    };
    if function.item.has_self_param {
        return false;
    }
    // An indexed `Inherent` container can come from a const or block ancestor,
    // or from a declaration a `cfg` removes; only a directly callable,
    // always-available inherent fn is the owner's factory.
    super::owner_pin::inherent_factory_declaration_is_authoritative(function, ty, index)
        && declared_return_names_type(function, index, ty)
}

/// Names of the inherent associated fns of `ty` that
/// [`associated_fn_returns_own_type`] vouches for, so a path call `ty::name(..)`
/// is known to build a `ty`.
fn inherent_constructor_names(index: &RustIndex, ty: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for function in index.functions() {
        let inherent = matches!(&function.item.container,
            FunctionContainer::Inherent { self_ty } if base_type_name(self_ty) == ty);
        if inherent
            && !names.contains(&function.name)
            && associated_fn_returns_own_type(index, ty, &function.name)
        {
            names.push(function.name.clone());
        }
    }
    names
}

/// A unique module-level `fn name` (no `self`) whose declared return type is
/// `ty`: positive index evidence for a free-function receiver such as
/// `fixture().method()`. A same-named function, trait or method declaration
/// fails closed.
/// A module-level `fn name` exists in `file` (body or not), regardless of
/// return type. Workspace-wide names would block a file-local unit struct
/// `name()` when an unrelated module declares the same free fn (#8917).
fn free_function_declared(index: &RustIndex, file: &Path, name: &str) -> bool {
    let functions = index.functions();
    let unraw = name.strip_prefix("r#").unwrap_or(name);
    index
        .call_identity_memos
        .function_positions_named(index, unraw)
        .iter()
        .filter_map(|&position| functions.get(position))
        .any(|function| {
            function.file == file
                && function.name == name
                && function.item.container == FunctionContainer::Free
        })
}

fn free_fn_returns_type(index: &RustIndex, name: &str, ty: &str) -> bool {
    // `r#fixture` and `fixture` are one identifier, so a raw-named nested fn
    // shadows the file-level helper.
    let name = name.strip_prefix("r#").unwrap_or(name);
    let functions = index.functions();
    let mut declarations = index
        .call_identity_memos
        .function_positions_named(index, name)
        .iter()
        .filter_map(|&position| functions.get(position));
    let (Some(function), None) = (declarations.next(), declarations.next()) else {
        return false;
    };
    function.item.container == FunctionContainer::Free
        && !function.item.has_self_param
        && declared_return_names_type(function, index, ty)
}

fn declared_return_names_type(function: &FunctionSummary, index: &RustIndex, ty: &str) -> bool {
    declared_return_type(function, index, ty).is_some_and(|returned| {
        let returned = returned.syntax().text().to_string();
        let returned = returned.trim();
        returned == "Self" || base_type_name(returned) == ty
    })
}

/// A unique free `fn name` whose declared return type is a tuple of `arity`
/// elements with `ty` at `position` (#17397): `fn bounded<T>(..) ->
/// (Sender<T>, Receiver<T>)` types `s` in `let (s, _r) = bounded(1);`.
fn free_fn_returns_tuple_element(
    index: &RustIndex,
    name: &str,
    ty: &str,
    element: (usize, usize),
) -> bool {
    free_fn_tuple_element_type(index, name, element).as_deref() == Some(ty)
}

/// The unqualified type name at `position` of the `arity`-tuple that the
/// workspace's only `fn name` declares as its return type. The declaration
/// checks are [`free_fn_returns_type`]'s: a free function with a body, not
/// `async`, and no type parameter spelled like the element (`fn f<Sender>()`
/// returns a type parameter, not the workspace `Sender`). A qualified or
/// generic-parameter element, a different arity, a second declaration of the
/// name or no index answer reads `None`.
pub(in crate::analysis::classify) fn free_fn_tuple_element_type(
    index: &RustIndex,
    name: &str,
    (position, arity): (usize, usize),
) -> Option<String> {
    let name = name.strip_prefix("r#").unwrap_or(name);
    let functions = index.functions();
    let mut declarations = index
        .call_identity_memos
        .function_positions_named(index, name)
        .iter()
        .filter_map(|&position| functions.get(position));
    let (Some(function), None) = (declarations.next(), declarations.next()) else {
        return None;
    };
    if function.item.container != FunctionContainer::Free || function.item.has_self_param {
        return None;
    }
    let returned = declared_return_type(function, index, "")?;
    let element = tuple_receiver::tuple_type_element(&returned, position, arity)?;
    let element = unqualified_annotation_type_name(&element.syntax().text().to_string())?;
    declared_return_type(function, index, &element).map(|_| element)
}

/// The declared return type of an indexed, synchronous function with a body
/// and no type parameter spelled `ty`; anything unknown fails closed.
pub(in crate::analysis::classify) fn declared_return_type(
    function: &FunctionSummary,
    index: &RustIndex,
    ty: &str,
) -> Option<ast::Type> {
    if !function.item.has_body {
        return None;
    }
    // Read the declared return type from the parsed signature: a textual
    // `->` search can land on a where-bound (`F: Fn() -> Self`) instead.
    let parse = index.source_syntax.parse_fragment(&function.body)?;
    let tree = parse.tree();
    let mut fns = tree.syntax().children().filter_map(ast::Fn::cast);
    let (Some(declared), None) = (fns.next(), fns.next()) else {
        return None;
    };
    // Indexed bodies start at `fn` and omit qualifiers such as `async`, so
    // read the complete source declaration. Unknown/ambiguous fails closed.
    if super::function_declaration_is_async(function, index) != Some(false) {
        return None;
    }
    // A type parameter named like the impl type is not that type.
    if ast::HasGenericParams::generic_param_list(&declared).is_some_and(|params| {
        params.generic_params().any(|param| match param {
            ast::GenericParam::TypeParam(param) => param
                .name()
                .is_some_and(|name| name.text().trim_start_matches("r#") == ty),
            _ => false,
        })
    }) {
        return None;
    }
    declared.ret_type().and_then(|ret| ret.ty())
}

/// `Site<T>` -> `Site`: generic arguments never change the nominal head.
fn base_type_name(name: &str) -> &str {
    name.split('<').next().unwrap_or(name).trim()
}

/// The trait name in `impl <this> for Ty`, with generic arguments stripped
/// from every path segment before the final `::` component is read (#8917).
fn impl_trait_name_from_path(trait_path: &str) -> &str {
    let without_generics = trait_path.split('<').next().unwrap_or(trait_path);
    without_generics
        .rsplit("::")
        .next()
        .unwrap_or(without_generics)
        .trim()
}

/// Receiver constructor authority from the index. An inherent declaration of
/// `name` is judged by its declared return type alone. With none, `default`
/// is credited only by positive evidence of `impl Default for ty` or a unique
/// `#[derive(Default)]` type, and `from` only by an `impl From<_> for ty`.
fn associated_constructor_names_own_type(
    index: &RustIndex,
    ty: &str,
    name: &str,
    test_file: Option<&Path>,
) -> bool {
    let inherent = index.functions().iter().any(|function| {
        function.name == name
            && matches!(&function.item.container,
                FunctionContainer::Inherent { self_ty } if base_type_name(self_ty) == ty)
    });
    if inherent {
        return associated_fn_returns_own_type(index, ty, name);
    }
    let trait_impl = |trait_name: &str| {
        index.functions().iter().any(|function| {
            function.name == name
                && matches!(&function.item.container,
                    FunctionContainer::TraitImpl { trait_path, self_ty, .. }
                        if base_type_name(self_ty) == ty
                            && impl_trait_name_from_path(trait_path) == trait_name)
        })
    };
    match name {
        "default" => {
            trait_impl("Default")
                || type_derives_default(index, ty)
                || test_file.is_some_and(|file| type_derives_default_in_file(index, ty, file))
        }
        "from" => trait_impl("From"),
        _ => false,
    }
}

/// Exactly one struct/enum/union named `ty` in the workspace, carrying
/// `#[derive(.. Default ..)]` or `#[cfg_attr(.., derive(.. Default ..))]`.
fn type_derives_default(index: &RustIndex, ty: &str) -> bool {
    if let Ok(cache) = index.call_identity_memos.type_derives_default.lock()
        && let Some(found) = cache.get(ty)
    {
        return *found;
    }
    let computed = type_derives_default_uncached(index, ty);
    if let Ok(mut cache) = index.call_identity_memos.type_derives_default.lock() {
        cache.insert(ty.to_string(), computed);
    }
    computed
}

fn type_derives_default_uncached(index: &RustIndex, ty: &str) -> bool {
    let mut found = Vec::new();
    for (path, facts) in index.files().iter() {
        let source = &facts.data().source;
        if !source.contains(ty) {
            continue;
        }
        let Some(tree) = index.source_syntax.get(index, path).and_then(|s| s.tree()) else {
            continue;
        };
        for adt in tree.syntax().descendants().filter_map(ast::Adt::cast) {
            if adt.name().is_none_or(|name| name.text() != ty) {
                continue;
            }
            let derives = ast::HasAttrs::attrs(&adt).any(attr_derives_default);
            found.push(derives);
        }
    }
    matches!(found.as_slice(), [true])
}

fn attr_derives_default(attr: ast::Attr) -> bool {
    let text = attr.syntax().text().to_string();
    let text = text.trim_start();
    if !(text.starts_with("#[derive(") || text.starts_with("#[cfg_attr(")) {
        return false;
    }
    text.split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
        .any(|word| word == "Default")
}

/// CamelCase final segment (`Circle`), read as an enum tuple variant.
/// SCREAMING_CASE (`Site::FACTORY()`, a const fn pointer) fails closed.
fn is_variant_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.bytes().any(|b| b.is_ascii_lowercase())
}

fn is_constructor_name(name: &str) -> bool {
    matches!(name, "new" | "default" | "from")
}

/// Leading `a::B::c` path of `text` after `&`/`mut`/`dyn`/whitespace, and the
/// first non-space byte after it. A turbofish (`Site::<T>::new`) is skipped;
/// any other generic argument list ends the path.
fn type_head(text: &str) -> Option<(Vec<&str>, Option<u8>)> {
    let (segments, tail) = type_head_tail(text, skip_generic_args)?;
    Some((segments, tail.bytes().next()))
}

fn type_head_tail(
    text: &str,
    skip_args: fn(&[u8], usize) -> Option<usize>,
) -> Option<(Vec<&str>, &str)> {
    let mut rest = text.trim_start();
    loop {
        let trimmed = rest
            .strip_prefix('&')
            .or_else(|| {
                rest.strip_prefix("mut ")
                    .or_else(|| rest.strip_prefix("dyn "))
            })
            .map(str::trim_start);
        match trimmed {
            Some(next) => rest = next,
            None => break,
        }
    }
    // Absolute paths, including suffixes left after a Unicode path prefix
    // was truncated by the ASCII-only backward scanner, are not bare types.
    if rest.starts_with("::") {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut segments = Vec::new();
    let mut end = 0;
    loop {
        let start = end;
        while end < bytes.len() && is_ident_byte(bytes[end]) {
            end += 1;
        }
        if start < end {
            segments.push(&rest[start..end]);
        }
        if !rest[end..].starts_with("::") {
            break;
        }
        end += 2;
        if rest[end..].starts_with('<') {
            end = skip_args(bytes, end)?;
        }
    }
    if segments.is_empty() {
        return None;
    }
    Some((segments, rest[end..].trim_start()))
}

/// Index just past the `<..>` starting at `open`, or `None` if unbalanced.
fn skip_generic_args(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in bytes.get(open..)?.iter().enumerate() {
        match byte {
            b'<' => depth += 1,
            b'>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// `whole_body`: `text` is the masked test body. A captured call line is raw
/// and cut at line ends, so a bracketed receiver read from it could lose the
/// callee before `(` (`f /* c */ (Site::new())` or `f\n(Site::new())`); only
/// the whole masked body may resolve one.
fn text_resolves_method_to_type(
    text: &str,
    method: &str,
    impl_type: &str,
    impl_trait: Option<&str>,
    body_for_lets: &str,
    scope_body: &str,
    whole_body: bool,
) -> bool {
    method_call_sites(text, method).any(|at| {
        call_site_resolves_to_type(
            text,
            at,
            method,
            impl_type,
            impl_trait,
            body_for_lets,
            scope_body,
            whole_body,
        )
    })
}

/// Byte offsets of every `method` token in `text` at an identifier boundary
/// and followed (after whitespace) by `(`: each spelling that may call it.
pub(in crate::analysis) fn method_call_sites<'t>(
    text: &'t str,
    method: &'t str,
) -> impl Iterator<Item = usize> + 't {
    let mut search = 0usize;
    std::iter::from_fn(move || {
        if method.is_empty() {
            return None;
        }
        while let Some(relative) = text.get(search..)?.find(method) {
            let at = search + relative;
            let after = at + method.len();
            search = at + method.chars().next().map_or(1, char::len_utf8);
            if ident_boundary(text, at, after) && skip_ws_if_paren(text, after) {
                return Some(at);
            }
        }
        None
    })
}

/// Whether the call of `method` at byte `at` of `masked` is in the body of a
/// closure bound by a `let` (`let f = || recv.method();`, or a brace body
/// `let f = || { recv.method() };` at any block depth inside it), which the
/// test does not run unless the binding is later called. A call in an
/// assertion operand or a plain initializer is executable (#13041 review).
/// Fail-closed: a closure body we cannot bound counts as uninvoked.
pub(in crate::analysis) fn call_site_in_let_closure(masked: &str, at: usize) -> bool {
    // Read the statement the call sits in, then the head of each block that
    // encloses it: a brace body starts a new statement after its `{`, so the
    // `let .. = ||` that owns it is the text before that brace.
    let mut end = at.min(masked.len());
    loop {
        let start = masked[..end].rfind([';', '{', '}']).map_or(0, |i| i + 1);
        if statement_binds_a_closure(&masked[start..end]) {
            return true;
        }
        let mut depth = 0usize;
        let enclosing = masked[..end].rmatch_indices(['{', '}']).find(|(_, brace)| {
            if *brace == "}" {
                depth += 1;
                false
            } else if depth == 0 {
                true
            } else {
                depth -= 1;
                false
            }
        });
        match enclosing {
            Some((open, _)) => end = open,
            None => return false,
        }
    }
}

/// Whether `statement` is `let .. = [move] |..|` up to its end.
fn statement_binds_a_closure(statement: &str) -> bool {
    let Some(let_at) = statement.rfind("let ") else {
        return false;
    };
    let Some(eq) = statement[let_at..].find('=') else {
        return false;
    };
    let initializer = statement[let_at + eq + 1..].trim_start();
    let initializer = initializer
        .strip_prefix("move ")
        .unwrap_or(initializer)
        .trim_start();
    initializer.starts_with("||")
        || (initializer.starts_with('|') && initializer[1..].contains('|'))
}

/// Whether the call of `method` at byte `at` of `masked` sits inside an
/// `async` block passed to `drop`, which never polls the future, so the call
/// is not executed (#13041 review).
///
/// Only the innermost `async` block that encloses `at` decides: a completed
/// `drop(async { .. });` before the call, or an identifier that contains
/// `async`, does not make a later live call unexecuted (#13041 review).
pub(in crate::analysis) fn call_site_in_dropped_future(masked: &str, at: usize) -> bool {
    let is_ident = |ch: char| ch == '_' || unicode_ident::is_xid_continue(ch);
    let mut search_end = at.min(masked.len());
    while let Some(async_at) = masked[..search_end].rfind("async") {
        search_end = async_at;
        let after_keyword = async_at + "async".len();
        if masked[..async_at].chars().next_back().is_some_and(is_ident)
            || masked[after_keyword..].chars().next().is_some_and(is_ident)
        {
            continue;
        }
        let mut rest = masked[after_keyword..].trim_start();
        if let Some(after_move) = rest.strip_prefix("move")
            && !after_move.chars().next().is_some_and(is_ident)
        {
            rest = after_move.trim_start();
        }
        if !rest.starts_with('{') {
            continue;
        }
        let open = masked.len() - rest.len();
        let Some(close) = matching_close_brace(masked, open) else {
            continue;
        };
        if close < at {
            // This block ends before the call, so it does not contain it.
            continue;
        }
        let head = masked[..async_at].trim_end();
        let Some(callee) = head.strip_suffix('(') else {
            return false;
        };
        let callee = callee.trim_end();
        let passed_to_drop = callee.ends_with("drop")
            && !callee[..callee.len() - "drop".len()]
                .chars()
                .next_back()
                .is_some_and(is_ident);
        return passed_to_drop && masked[close + 1..].trim_start().starts_with(')');
    }
    false
}

/// Whether one of the calls spelled `path` on the 1-based line `call` of
/// `masked` may run when the test that starts on line `test` does. A call in an
/// `async { .. }` block needs something to poll the future, one in a closure a
/// `let` binds needs a call of that closure, and one in a nested item a call of
/// the item. None of those is read here.
fn line_call_may_run(masked: &str, (test, call): (usize, usize), path: &str) -> bool {
    let offset_of = |line: usize| -> usize {
        masked
            .split_inclusive('\n')
            .take(line.saturating_sub(1))
            .map(str::len)
            .sum()
    };
    let from = offset_of(test.min(call));
    let start = offset_of(call) - from;
    let body = &masked[from..];
    let text = body[start..].lines().next().unwrap_or_default();
    let blocks = async_blocks(&body[..start + text.len()], body);
    let mut calls = text
        .match_indices(path)
        .map(|(at, _)| start + at)
        .peekable();
    // `super :: entry(..)` is not found here and keeps its reading.
    calls.peek().is_none()
        || calls.any(|at| {
            !blocks.iter().any(|block| block.contains(&at))
                && !call_site_in_let_closure(body, at)
                && !super::transitive_reach::call_site_in_nested_item(body, at)
        })
}

/// The bodies of the `async` blocks of `masked` that open in its prefix `head`.
fn async_blocks(head: &str, masked: &str) -> Vec<std::ops::Range<usize>> {
    let is_ident = |ch: char| ch == '_' || unicode_ident::is_xid_continue(ch);
    head.match_indices("async")
        .filter_map(|(at, keyword)| {
            let rest = &masked[at + keyword.len()..];
            if masked[..at].chars().next_back().is_some_and(is_ident)
                || rest.chars().next().is_some_and(is_ident)
            {
                return None;
            }
            let rest = rest.trim_start();
            let rest = rest.strip_prefix("move").unwrap_or(rest).trim_start();
            if !rest.starts_with('{') {
                return None;
            }
            let open = masked.len() - rest.len();
            Some(open..matching_close_brace(masked, open).unwrap_or(masked.len()))
        })
        .collect()
}

/// The byte index of the `}` matching the `{` at `open` in masked text.
fn matching_close_brace(masked: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, byte) in masked.as_bytes()[open..].iter().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Keywords that can precede a `!` as an operator, not a macro name. A
/// keyword cannot be a macro path, so `if !(..)`, `while !(..)` and
/// `return !(..)` are negations (#13041 review).
const NON_MACRO_KEYWORDS: &[&str] = &[
    "if", "while", "return", "match", "in", "else", "for", "loop", "unsafe", "async", "move",
    "let", "const", "static", "fn", "impl", "trait", "mod", "struct", "enum", "union", "use",
    "pub", "crate", "super", "self", "Self", "where", "dyn", "ref", "mut", "as", "break",
    "continue", "yield", "await", "try", "do", "box", "type", "extern",
];

/// Macros whose arguments are evaluated, so a call inside one is executable.
/// `stringify!`, `concat!`, `cfg!`, `env!` and the `include*!` family are not
/// here: they read tokens or literals at compile time and run no code
/// (#13041 review).
const EVALUATING_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "assert_matches",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "matches",
    "vec",
    "format",
    "format_args",
    "print",
    "println",
    "eprint",
    "eprintln",
    "write",
    "writeln",
    "panic",
    "todo",
    "unimplemented",
    "unreachable",
    "dbg",
];

/// The macro invocations whose delimiters enclose byte `at`, innermost first.
fn enclosing_macro_names(masked: &str, at: usize) -> Vec<String> {
    let bytes = masked.as_bytes();
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut index = 0usize;
    while index < at.min(bytes.len()) {
        match bytes[index] {
            b'(' | b'[' | b'{' => {
                let before = masked[..index].trim_end();
                let name = before.strip_suffix('!').and_then(|head| {
                    // A keyword before `!` is an operator, not a macro name:
                    // `if !(..)` is a negation. Whitespace before the `!` is
                    // allowed, so `discard !(..)` is still a macro
                    // (#13041 review).
                    let head = head.trim_end();
                    let start = head
                        .char_indices()
                        .rev()
                        .find(|(_, ch)| !(*ch == '_' || unicode_ident::is_xid_continue(*ch)))
                        .map_or(0, |(i, ch)| i + ch.len_utf8());
                    let name = &head[start..];
                    if name.is_empty() || NON_MACRO_KEYWORDS.contains(&name) {
                        return None;
                    }
                    // A path-qualified macro resolves through its path, not
                    // its last segment: `crate::dbg!` may be a repository
                    // macro that discards its tokens. Only the standard
                    // library's own paths keep the known name; any other
                    // qualifier is unresolved and read as discarding
                    // (#13041 review).
                    let qualifier = macro_path_qualifier(&head[..start]);
                    if qualifier.is_empty()
                        || matches!(qualifier.as_str(), "std" | "core" | "alloc")
                    {
                        Some(name.to_string())
                    } else {
                        Some(format!("{qualifier}::{name}"))
                    }
                });
                stack.push(name);
            }
            b')' | b']' | b'}' => {
                stack.pop();
            }
            _ => {}
        }
        index += 1;
    }
    stack.into_iter().rev().flatten().collect()
}

/// The `a::b` path written before a macro name whose text precedes `head`'s
/// end, without a leading `::`; empty when the name is not qualified.
fn macro_path_qualifier(head: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    let mut rest = head.trim_end();
    while let Some(before) = rest.strip_suffix("::") {
        let before = before.trim_end();
        let start = before
            .char_indices()
            .rev()
            .find(|(_, ch)| !(*ch == '_' || unicode_ident::is_xid_continue(*ch)))
            .map_or(0, |(i, ch)| i + ch.len_utf8());
        let segment = &before[start..];
        if segment.is_empty() {
            // A leading `::std::dbg!` names the extern prelude path.
            break;
        }
        segments.push(segment);
        rest = &before[..start];
    }
    segments.reverse();
    segments.join("::")
}

/// Whether `at` in a masked body sits in a statement or block that
/// `#[cfg(any())]` or `#[cfg(false)]` removes, so the call there never runs
/// (#13041 review). `#[cfg(all())]` keeps its code and is not dead.
pub(in crate::analysis) fn call_site_in_dead_cfg(masked: &str, at: usize) -> bool {
    fmt_live::dead_cfg_ranges(masked)
        .iter()
        .any(|&(start, end)| start <= at && at < end)
}

/// Whether the call of `method` at byte `at` of `masked` sits inside a macro
/// invocation whose tokens are not evaluated (`stringify!`, `concat!`). A
/// call inside an evaluating macro (`format!`, `vec!`, `matches!`, the
/// assertion family) is executable. Every enclosing macro is checked, so
/// `stringify!(assert_eq!(..))` is opaque even though the innermost macro
/// evaluates (#13041 review).
pub(in crate::analysis) fn call_site_in_discarded_macro(masked: &str, at: usize) -> bool {
    enclosing_macro_names(masked, at)
        .iter()
        .any(|name| !EVALUATING_MACROS.contains(&name.as_str()))
}

/// Whether the call of `method` spelled at byte `at` of `text` resolves its
/// receiver (or its trait-qualified first argument) to `impl_type`, as
/// [`text_resolves_method_to_type`] reads one site.
#[allow(
    clippy::too_many_arguments,
    reason = "one call site of text_resolves_method_to_type, which takes the same inputs"
)]
fn call_site_resolves_to_type(
    text: &str,
    at: usize,
    method: &str,
    impl_type: &str,
    impl_trait: Option<&str>,
    body_for_lets: &str,
    scope_body: &str,
    whole_body: bool,
) -> bool {
    let bytes = text.as_bytes();
    let after = at + method.len();
    // A binding is read only from `let`s before this call, so a later
    // shadowing `let s = Site::new()` cannot type an earlier `s`. A raw call
    // line has no position in the body, so it does not consult `let`s.
    // Only `let`s finished (`;`) before the call count, so the statement
    // being declared (`let s = Site { x: s.build() }`) cannot type `s`.
    let body_for_lets = if whole_body {
        body_for_lets
            .get(..at)
            .and_then(|before| before.rfind(';').map(|end| &before[..=end]))
            .unwrap_or("")
    } else {
        ""
    };
    if at >= 2 && bytes[at - 2] == b':' && bytes[at - 1] == b':' {
        let qualifier = ident_ending_at(text, at - 2);
        if qualifier.is_some_and(|ty| ty == impl_type) {
            return true;
        }
        // `<f64 as Render>::render(..)` names the impl outright;
        // `Render::render(&-0.0f64)` dispatches on its first
        // argument's type. A raw call line is unmasked, so a form
        // quoted in a string or comment there must not count: only
        // the masked body reads these.
        whole_body
            && (qualified_self_type_matches(text, at - 2, impl_type, impl_trait)
                || (impl_trait.is_some_and(|tr| qualifier == Some(tr))
                    && first_argument_has_type(
                        text,
                        after,
                        impl_type,
                        body_for_lets,
                        text,
                        scope_body,
                        at,
                    )))
    } else if at > 0 && bytes[at - 1] == b'.' {
        if let Some(recv) = ident_ending_at(text, at - 1) {
            recv == impl_type
                // `1.5f64.m()` reads only the fragment after the `.`
                // (`5f64`), which still carries the literal's suffix.
                // A raw call line is unmasked, so a literal quoted in
                // a string or comment there must not type a receiver.
                || (whole_body && suffixed_numeric_literal_type(recv) == Some(impl_type))
                || let_binding_mentions_type_at(
                    body_for_lets,
                    text,
                    scope_body,
                    at,
                    recv,
                    impl_type,
                )
        } else {
            whole_body && receiver_expr_resolves_to_type(text, at - 1, impl_type, body_for_lets)
        }
    } else {
        false
    }
}

/// #15277: whether the test calls `<impl_type as impl_trait>::method(..)`,
/// which names one trait impl outright. It is read for an owner without
/// `self` (`fn make(n: u32) -> Self`), whose trait-qualified call
/// `Make::make(..)` has no receiver to type, so only this spelling settles
/// which impl runs. Comments and strings are masked.
fn fully_qualified_call_names_impl(
    test: &TestSummary,
    method: &str,
    impl_type: &str,
    impl_trait: &str,
) -> bool {
    if method.is_empty() || impl_type.is_empty() {
        return false;
    }
    let masked = mask_comments_and_strings(&test.body);
    let bytes = masked.as_bytes();
    masked.match_indices(method).any(|(at, _)| {
        at >= 2
            && bytes[at - 2] == b':'
            && bytes[at - 1] == b':'
            && ident_boundary(&masked, at, at + method.len())
            && skip_ws_if_paren(&masked, at + method.len())
            && qualified_self_type_matches(&masked, at - 2, impl_type, Some(impl_trait))
    })
}

/// `<f64 as Render>::m(..)`: the qualified path ending at `colons` names
/// `impl_type` as its self type and the owner's trait as its trait. Without a
/// known trait (an inherent owner) the form cannot name this impl.
fn qualified_self_type_matches(
    text: &str,
    colons: usize,
    impl_type: &str,
    impl_trait: Option<&str>,
) -> bool {
    let Some(impl_trait) = impl_trait else {
        return false;
    };
    let bytes = text.as_bytes();
    let mut close = colons;
    while close > 0 && bytes[close - 1].is_ascii_whitespace() {
        close -= 1;
    }
    let Some(close) = close.checked_sub(1) else {
        return false;
    };
    if bytes[close] != b'>' {
        return false;
    }
    let Some(open) = matching_open(bytes, close, b'<', b'>') else {
        return false;
    };
    let Some((self_ty, trait_ty)) = text[open + 1..close].split_once(" as ") else {
        return false;
    };
    // `<Wrapper<u16> as Render>` names one specialisation, but `impl_type`
    // is the compact base name shared by `Wrapper<u8>`; fail closed.
    !self_ty.contains('<')
        && compact_impl_type_name(self_ty).as_deref() == Some(impl_type)
        && compact_impl_type_name(trait_ty).as_deref() == Some(impl_trait)
}

/// Byte range of the first argument of the call whose name ends at
/// `after_name`: from just past the `(` to the first top-level `,` or the
/// closing `)`. `None` when no `(` follows the name or the list never closes.
fn first_argument_span(text: &str, after_name: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut open = after_name;
    while open < bytes.len() && bytes[open].is_ascii_whitespace() {
        open += 1;
    }
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    for (index, &byte) in bytes.iter().enumerate().skip(open + 1) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => return Some((open + 1, index)),
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => return Some((open + 1, index)),
            _ => {}
        }
    }
    None
}

/// Whether the first argument of the call whose name ends at `after_name`
/// has type `impl_type`: a suffixed literal (`&-0.0f64`), a `let` binding
/// typed as `impl_type`, or a struct, tuple-struct or variant literal
/// (`&Site { .. }`, `&Site(1)`). Anything else fails closed.
fn first_argument_has_type(
    text: &str,
    after_name: usize,
    impl_type: &str,
    body_for_lets: &str,
    full_body: &str,
    scope_body: &str,
    call_at: usize,
) -> bool {
    let Some((start, end)) = first_argument_span(text, after_name) else {
        return false;
    };
    let arg = text[start..end].trim();
    let arg = arg.strip_prefix('&').map_or(arg, str::trim_start);
    let arg = arg.strip_prefix("mut ").map_or(arg, str::trim_start);
    let literal = arg.strip_prefix('-').map_or(arg, str::trim_start);
    if let Some(ty) = suffixed_numeric_literal_type(literal) {
        return ty == impl_type;
    }
    if !arg.is_empty() && arg.bytes().all(is_ident_byte) {
        if receiver_binding_shadowed_at(scope_body, arg, call_at.saturating_sub(1)) {
            return false;
        }
        // Trait dispatch reads only an annotation or a literal initializer
        // head; `let s = Site::new();` names no type for the first argument.
        return live_let_statement_before(body_for_lets, full_body, scope_body, arg, call_at)
            .is_some_and(|stmt| {
                let Some(eq) = stmt.find('=') else {
                    return false;
                };
                match stmt[..eq].find(':') {
                    Some(_) => let_statement_type_head(stmt) == Some(impl_type),
                    None => literal_type_head(&stmt[eq + 1..]) == Some(impl_type),
                }
            });
    }
    literal_type_head(arg) == Some(impl_type)
}

/// Type named by a struct literal (`Site { .. }`), tuple-struct literal
/// (`Site(1)`) or enum variant (`Shape::Circle(1)`) that is the whole of
/// `expr`. An associated function or constant (`Site::new()`,
/// `Site::with_cache()`, `Site::CACHE`) may have any declared type, which
/// ripr does not look up, and a turbofish names a specialisation the compact
/// impl type cannot tell apart, so both give `None`.
fn literal_type_head(expr: &str) -> Option<&str> {
    let expr = expr.trim();
    let expr = expr.strip_suffix(';').map_or(expr, str::trim_end);
    let literal = type_head(expr).is_some_and(|(segments, next)| match next {
        Some(b'{') => true,
        Some(b'(') => segments.last().is_some_and(|call| is_variant_name(call)),
        _ => false,
    });
    if !literal || expr.contains("::<") || !initializer_is_one_head_expr(expr) {
        return None;
    }
    initializer_type_head(expr)
}

/// Whether the bracketed receiver expression ending just before the `.` at
/// `dot` has type `impl_type`: `Site::new().m()`, `Site { .. }.m()`,
/// `(site).m()` or `(&Site::default()).m()`. Method chains
/// (`Site::new().with(1).m()`), index expressions and anything unbalanced
/// fail closed rather than matching a type named nearby.
fn receiver_expr_resolves_to_type(
    text: &str,
    dot: usize,
    impl_type: &str,
    body_for_lets: &str,
) -> bool {
    bracketed_expr_has_type(text, dot, impl_type, body_for_lets, false)
}

/// `whole`: the bracketed expression must be all of `text[..end]`, so a
/// parenthesised inner expression such as `(Site::new().cache())` or
/// `(Site::new(), 1)` is not read by its head alone.
fn bracketed_expr_has_type(
    mut text: &str,
    mut end: usize,
    impl_type: &str,
    body_for_lets: &str,
    mut whole: bool,
) -> bool {
    // Iterative so deeply nested parentheses in hostile input cannot
    // exhaust the stack.
    loop {
        let bytes = text.as_bytes();
        let mut close = end;
        while close > 0 && bytes[close - 1].is_ascii_whitespace() {
            close -= 1;
        }
        let Some(close) = close.checked_sub(1) else {
            return false;
        };
        let (open_byte, close_byte) = match bytes[close] {
            b')' => (b'(', b')'),
            b'}' => (b'{', b'}'),
            _ => return false,
        };
        let Some(open) = matching_open(bytes, close, open_byte, close_byte) else {
            return false;
        };
        let mut path_end = open;
        if open_byte == b'{' {
            while path_end > 0 && bytes[path_end - 1].is_ascii_whitespace() {
                path_end -= 1;
            }
        }
        let start = path_start(bytes, path_end);
        let mut before = start;
        while before > 0 && bytes[before - 1].is_ascii_whitespace() {
            before -= 1;
        }
        if whole && before > 0 {
            return false;
        }
        if start == path_end {
            // A bare `( .. )` is a parenthesised expression only when nothing
            // callable precedes it: `f(..)`, `m::<T>(..)`, `mac!(..)`, `x[0](..)`
            // and `(f)(..)` are calls whose result type is unknown.
            // `return (..)`, `break (..)` and a match arm's `=> (..)` still
            // open a parenthesised expression.
            let callable_before = before > 0
                && !ends_with_expression_keyword(&bytes[..before])
                && !bytes[..before].ends_with(b"=>")
                && (is_ident_byte(bytes[before - 1])
                    || matches!(bytes[before - 1], b'>' | b'!' | b')' | b']' | b'?')
                    || !bytes[before - 1].is_ascii());
            if open_byte != b'(' || callable_before {
                return false;
            }
            let inner = text[open + 1..close].trim();
            let inner = inner.strip_prefix('&').map_or(inner, str::trim_start);
            let inner = inner.strip_prefix("mut ").map_or(inner, str::trim_start);
            // `(-0.0f64).m()` / `(&3u8).m()`: a suffixed literal names its type.
            let literal = inner.strip_prefix('-').map_or(inner, str::trim_start);
            if let Some(ty) = suffixed_numeric_literal_type(literal) {
                return ty == impl_type;
            }
            if !inner.is_empty() && inner.bytes().all(is_ident_byte) {
                return inner == impl_type
                    || let_binding_mentions_type(body_for_lets, inner, impl_type);
            }
            text = inner;
            end = inner.len();
            whole = true;
            continue;
        }
        // Rust whitespace includes NEL, line separators and direction marks.
        // Keep a qualifier visible across all of them without changing the
        // separate parenthesis/call checks above.
        let prefix = text[..start].trim_end_matches(is_rust_whitespace);
        if prefix.ends_with('.')
            || qualified_head_prefix(prefix)
            || text[..start]
                .chars()
                .next_back()
                .is_some_and(|ch| !ch.is_ascii() && !is_rust_whitespace(ch))
        {
            return false;
        }
        return initializer_type_head(&text[start..=close]).is_some_and(|head| head == impl_type);
    }
}

/// Start of the `a::B::<T>::c` path ending at `end`, walking back over
/// identifiers, `::` and turbofish argument lists.
fn path_start(bytes: &[u8], end: usize) -> usize {
    let mut start = end;
    loop {
        // Colons only in `::` pairs: a lone `:` is a field or type
        // separator (`field:Site::new()`), not part of the path.
        loop {
            if start > 0 && crate::analysis::is_name_byte_at(bytes, start - 1) {
                start -= 1;
            } else if start >= 2 && bytes[start - 1] == b':' && bytes[start - 2] == b':' {
                start -= 2;
            } else {
                break;
            }
        }
        if start == 0 || bytes[start - 1] != b'>' {
            return start;
        }
        let Some(lt) = matching_open(bytes, start - 1, b'<', b'>') else {
            return start;
        };
        if lt >= 2 && bytes[lt - 2] == b':' && bytes[lt - 1] == b':' {
            start = lt - 2;
        } else {
            return start;
        }
    }
}

/// Whether `bytes` ends with a keyword that takes an expression operand, so a
/// following `(` groups an expression instead of calling a function.
fn ends_with_expression_keyword(bytes: &[u8]) -> bool {
    let Some(word_start) = plain_word_start(bytes) else {
        return false;
    };
    let word = &bytes[word_start..];
    // `break 'outer (..)`: a label after `break` still opens an expression.
    if word_start > 0 && bytes[word_start - 1] == b'\'' {
        let before_label = bytes[..word_start - 1].trim_ascii_end();
        return plain_word_start(before_label)
            .is_some_and(|start| &before_label[start..] == b"break");
    }
    matches!(
        word,
        b"return" | b"break" | b"yield" | b"in" | b"if" | b"while" | b"match" | b"else"
    )
}

/// Start of the ASCII identifier ending `bytes`, or `None` when it is really
/// the tail of `r#return`, `x.r#match`, a macro's `$return` or a non-ASCII
/// `éreturn`.
fn plain_word_start(bytes: &[u8]) -> Option<usize> {
    let word_start = bytes
        .iter()
        .rposition(|byte| !is_ident_byte(*byte))
        .map_or(0, |index| index + 1);
    if word_start > 0 && matches!(bytes[word_start - 1], b'#' | b'.' | b'$' | 0x80..=0xff) {
        return None;
    }
    // `$ return` is still the metavariable `$return`.
    if bytes[..word_start].trim_ascii_end().ends_with(b"$") {
        return None;
    }
    Some(word_start)
}

/// Index of the bracket opening the one closed at `close`, or `None`.
fn matching_open(bytes: &[u8], close: usize, open_byte: u8, close_byte: u8) -> Option<usize> {
    let mut depth = 0usize;
    for index in (0..=close).rev() {
        let byte = bytes[index];
        if byte == close_byte {
            depth += 1;
        } else if byte == open_byte {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// This new reach route accepts literal/annotated receivers only. The shared
/// legacy reader also accepts conventionally named constructors and UFCS by
/// their final type segment; neither establishes this entry's type identity.
fn method_entry_uses_plain_receiver(
    test: &TestSummary,
    hop: &MethodEntryHop<'_>,
    typed_parameters: &BTreeSet<String>,
    index: &RustIndex,
) -> Option<bool> {
    use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasName};
    let entry = hop.caller;
    let self_type = hop.self_type.as_str();
    let method = entry.name.as_str();
    if super::helper_transfer::body_has_unresolved_macro_bindings(&test.body, &test.file, index) {
        return None;
    }
    let parsed = crate::analysis::syntax::parse_clean_source_file(&test.body)?;
    let statements = parsed
        .tree()
        .syntax()
        .children()
        .find_map(ast::Fn::cast)
        .and_then(|function| function.body())
        .and_then(|body| body.stmt_list())?;
    // The legacy receiver reader is not a lexical-scope resolver. A receiver
    // is a plain top-level `let` (or an established helper parameter) whose
    // name no other pattern in the body binds, so a nested `let`, a `for` or
    // `match` binder or an `if let` cannot stand between that `let` and a
    // call site (#19134). Read tokens too: assertion macro arguments hide
    // patterns from AST descendants, so a `let`, `for` or `match` the tree
    // does not show still refuses.
    let mut binders: BTreeMap<String, usize> = BTreeMap::new();
    for pattern in statements
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
    {
        let name = pattern.name()?;
        *binders
            .entry(name.text().trim_start_matches("r#").to_string())
            .or_default() += 1;
    }
    // #19010: a helper's parameters the caller established as the impl type.
    let mut typed_receivers: BTreeSet<String> = typed_parameters.clone();
    if typed_receivers
        .iter()
        .any(|parameter| binders.contains_key(parameter))
    {
        return None;
    }
    // #16976: byte ranges of constructor initializers (`Req::parse("3")`,
    // `Req::parse("3").unwrap()`) whose `Type::` path mention is the
    // receiver's own construction, not a UFCS call of the entry.
    let mut constructor_spans: Vec<std::ops::Range<usize>> = Vec::new();
    // #5330: receivers typed by a test factory's declared return type.
    let mut factory_receivers: BTreeSet<String> = BTreeSet::new();
    let mut lets = 0;
    let mut fors = 0;
    let mut matches = 0;
    for node in statements.syntax().descendants() {
        if ast::LetExpr::can_cast(node.kind()) {
            lets += 1;
        } else if ast::ForExpr::can_cast(node.kind()) {
            fors += 1;
        } else if ast::MatchExpr::can_cast(node.kind()) {
            matches += 1;
        }
    }
    for binding in statements
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
    {
        lets += 1;
        if binding.syntax().parent().as_ref() != Some(statements.syntax()) {
            continue;
        }
        let Some(ast::Pat::IdentPat(pattern)) = binding.pat() else {
            continue;
        };
        let name = pattern.name()?;
        if pattern.pat().is_some()
            || pattern.ref_token().is_some()
            || binders.get(name.text().trim_start_matches("r#")) != Some(&1)
        {
            continue;
        }
        let plain_type = match binding.ty() {
            Some(ty) => ty.syntax().text().to_string().trim() == self_type,
            None => match binding.initializer() {
                Some(ast::Expr::RecordExpr(record)) => record
                    .path()
                    .is_some_and(|path| path.syntax().text().to_string().trim() == self_type),
                Some(initializer) => {
                    let receiver = name.text().trim_start_matches("r#").to_string();
                    let constructed =
                        constructor_initializer_names_type(&initializer, self_type, method)
                            && super::owner_pin::test_receiver_named_type(
                                test,
                                &receiver,
                                super::owner_pin::OwnerScope::new(
                                    &entry.name,
                                    entry.start_line,
                                    &entry.file,
                                ),
                                index,
                            )
                            .as_deref()
                                == Some(self_type);
                    if constructed {
                        let range = initializer.syntax().text_range();
                        constructor_spans.push(range.start().into()..range.end().into());
                    }
                    constructed
                        || (hop.namesake
                            && !binders.contains_key(&callee_name(&initializer))
                            && factory_receiver::initializer_builds_type(
                                &initializer,
                                test,
                                hop,
                                index,
                            )
                            && factory_receivers.insert(receiver))
                }
                None => false,
            },
        };
        if plain_type {
            typed_receivers.insert(name.text().trim_start_matches("r#").to_string());
        }
    }
    let mut let_tokens = 0;
    let mut for_tokens = 0;
    let mut match_tokens = 0;
    let tokens: Vec<_> = statements
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT))
        .collect();
    let mut has_method_site = false;
    let mut factory_typed = true;
    for (at, token) in tokens.iter().enumerate() {
        if token.kind() == SyntaxKind::IDENT && !token.text().is_ascii() {
            return None;
        }
        if token.kind() == SyntaxKind::IDENT
            && token.text().trim_start_matches("r#") == method
            && tokens
                .get(at + 1)
                .is_some_and(|next| next.kind() == SyntaxKind::L_PAREN)
        {
            let receiver_at = at.checked_sub(2)?;
            let receiver = &tokens[receiver_at];
            if tokens[at - 1].kind() != SyntaxKind::DOT
                || receiver.kind() != SyntaxKind::IDENT
                || !typed_receivers.contains(receiver.text().trim_start_matches("r#"))
                || receiver_at.checked_sub(1).is_some_and(|before| {
                    matches!(
                        tokens[before].kind(),
                        SyntaxKind::DOT | SyntaxKind::COLON | SyntaxKind::COLON2
                    )
                })
            {
                return None;
            }
            has_method_site = true;
            factory_typed &= factory_receivers.contains(receiver.text().trim_start_matches("r#"));
        }
        match token.kind() {
            SyntaxKind::LET_KW => let_tokens += 1,
            SyntaxKind::FOR_KW => for_tokens += 1,
            SyntaxKind::MATCH_KW => match_tokens += 1,
            _ => {}
        }
        if matches!(
            token.kind(),
            SyntaxKind::FN_KW
                | SyntaxKind::ASYNC_KW
                | SyntaxKind::USE_KW
                | SyntaxKind::CONST_KW
                | SyntaxKind::STATIC_KW
                | SyntaxKind::TYPE_KW
                | SyntaxKind::STRUCT_KW
                | SyntaxKind::ENUM_KW
                | SyntaxKind::UNION_KW
                | SyntaxKind::TRAIT_KW
                | SyntaxKind::MOD_KW
                | SyntaxKind::EXTERN_KW
                | SyntaxKind::IMPL_KW
        ) || matches!(token.text(), "|" | "||")
        {
            return None;
        }
    }
    if lets != let_tokens || fors != for_tokens || matches != match_tokens || !has_method_site {
        return None;
    }
    let body = mask_comments_and_strings(&test.body);
    let unmixed = body.match_indices(self_type).all(|(at, _)| {
        let before = body[..at].trim_end();
        let after = body[at + self_type.len()..].trim_start();
        (!before.ends_with("::") && !after.starts_with("::"))
            || constructor_spans.iter().any(|span| span.contains(&at))
    });
    unmixed.then_some(factory_typed)
}

/// The bare name an initializer calls (`req` of `req("3")`), or empty.
fn callee_name(initializer: &ra_ap_syntax::ast::Expr) -> String {
    use ra_ap_syntax::{AstNode, ast};
    match initializer {
        ast::Expr::CallExpr(call) => call
            .expr()
            .map(|callee| callee.syntax().text().to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// #5330: whether hop `at` of `chain` is a method that delegates to the free
/// function of its own name (`qualified_hop::namesake_method_delegation`):
/// no other route binds a method-named hop to a same-named callee.
fn delegates_to_namesake(chain: &super::HelperChain, at: usize, owner_name: &str) -> bool {
    let callee = match at.checked_sub(1) {
        None => Some(owner_name),
        Some(below) => chain.hops.get(below).map(|hop| hop.caller.name.as_str()),
    };
    chain.hops.get(at).is_some_and(|hop| {
        hop.module_qualified && hop.caller.item.has_self_param && Some(&*hop.caller.name) == callee
    })
}

/// #19010: the helper-borne form of the #8999 method-entry route. The test
/// holds no `.method(` site of its own; a same-file assertion helper it calls
/// does (`fn assert_match(req: &Req, v: u32) { assert!(req.matches(v)) }`),
/// and the facts pass lent that call to the test with the helper's own line.
/// Each lent call of `entry` must sit in a hosting helper (see
/// `helper_transfer::helper_borne`), and that helper's body, not the test's,
/// must establish the receiver as a value of the entry's impl type by the
/// same rules as a test body: every `.method(` site on a `let` the helper
/// binds to the type's constructor or on a parameter declared exactly `T`,
/// `&T` or `&mut T`, with the entry type bound by an unrenamed import of the
/// data type and no shadow of it.
fn helper_borne_method_entry(
    test: &TestSummary,
    entry: &MethodEntryHop<'_>,
    index: &RustIndex,
) -> bool {
    let lent: Vec<_> = test
        .calls
        .iter()
        .filter(|call| {
            call.name == entry.caller.name
                && !(test.start_line..=test.end_line).contains(&call.line)
        })
        .collect();
    if lent.is_empty() {
        return false;
    }
    let source = index
        .files()
        .get(&test.file)
        .map(|facts| facts.data().source.as_ref());
    lent.iter().all(|call| {
        super::helper_transfer::hosting_helper_for_call(index, test, call).is_some_and(|helper| {
            let typed = super::helper_transfer::helper_typed_parameters(
                &helper,
                entry.caller,
                &entry.self_type,
                index,
            );
            method_entry_uses_plain_receiver(&helper, entry, &typed, index).is_some_and(
                |factory_typed| {
                    if factory_typed {
                        return entry.identity.leaves_factory_receiver_method(
                            &helper,
                            index,
                            &entry.caller.name,
                        );
                    }
                    super::helper_transfer::receivers_are_entry_type_for_call(
                        index,
                        test,
                        entry.caller,
                        call,
                    ) && entry.identity.binds_inherent_entry_type(
                        &helper,
                        index,
                        &entry.caller.name,
                    )
                },
            ) && !impl_identity_is_shadowed(&helper, entry.caller, &entry.self_type, source, index)
        }) && !impl_identity_is_shadowed(test, entry.caller, &entry.self_type, source, index)
    })
}

/// The type binding of a chain entry a test calls as `Type::name(..)`: the one
/// inherent associated function of its name on its type (#5334), or the
/// `from_str` of the one standard `impl FromStr for T` with no other `from_str`
/// a spelled `T::from_str(..)` could run (#20723).
fn assoc_entry_identity(
    index: &RustIndex,
    entry: &FunctionSummary,
) -> Option<super::call_identity::OwnerCallIdentity> {
    if matches!(entry.item.container, FunctionContainer::Inherent { .. }) {
        return super::helper_transfer::inherent_entry_type_is_unambiguous(index, entry)
            .then(|| super::call_identity::assoc_entry_type_identity(index, entry))
            .flatten();
    }
    let self_type = sole_std_from_str_impl_type(entry, index)?;
    if !from_str_names_only_std_or_inherent(index) {
        return None;
    }
    super::call_identity::from_str_entry_type_identity(index, entry, self_type)
}

/// Whether no trait but `FromStr` puts a `from_str` in the workspace. A trait
/// declaration or a foreign-trait impl of that name could be what a test's
/// `Type::from_str(..)` runs when the test imports that trait instead.
fn from_str_names_only_std_or_inherent(index: &RustIndex) -> bool {
    index
        .functions()
        .iter()
        .filter(|function| function.name.trim_start_matches("r#") == "from_str")
        .all(|function| match &function.item.container {
            FunctionContainer::Free
            | FunctionContainer::Local
            | FunctionContainer::Inherent { .. } => true,
            FunctionContainer::TraitImpl { .. } => parse_dispatch::has_parse_shape(function),
            FunctionContainer::Trait { .. } | FunctionContainer::Unknown => false,
        })
}

/// The self type of the one standard `impl FromStr for T` whose `from_str` is
/// `owner` (#5334), by the `str::parse` dispatch's standard-impl authority.
pub(in crate::analysis::classify) fn sole_std_from_str_impl_type<'a>(
    owner: &'a FunctionSummary,
    index: &RustIndex,
) -> Option<&'a str> {
    parse_dispatch::sole_std_impl_type(owner, index)
}

/// #5334: whether `assertion` of a test that reaches `owner` only by
/// `.parse::<T>()` compares something other than the parse result.
pub(in crate::analysis) fn assertion_misses_parse_result(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion_line: usize,
    assertion_text: &str,
    changed_expression: &str,
) -> bool {
    parse_dispatch::assertion_misses_parse_result(
        index,
        owner,
        test,
        assertion_line,
        assertion_text,
        changed_expression,
    )
}

/// #5334: whether `test` calls the associated-function `entry` as the spelled
/// path `Type::name(..)`. The call is read by the shared owner-call identity
/// ([`super::call_identity::text_calls_only_owner`]: a method site, a bare
/// call and a path naming another impl all refuse), the type name must bind
/// to the entry's data type in the test's scope, and the test must not rebind
/// the type. A private entry is unreachable from an integration test.
fn test_calls_assoc_entry(
    test: &TestSummary,
    entry: &AssocEntryHop<'_>,
    index: &RustIndex,
) -> bool {
    // Both readings below need a call of the name; asked first, since the
    // checks after it read syntax and run for every test of the workspace.
    if !test.calls.iter().any(|call| call.name == entry.caller.name) {
        return false;
    }
    if super::call_identity::is_plain_integration_test(index, test)
        && super::call_identity::owner_is_private_to_its_crate(index, entry.caller)
    {
        return false;
    }
    assoc_entry_name::test_calls_entry_by_type_name(test, entry.caller, index)
        || entry.identity.as_ref().is_some_and(|identity| {
            spelled_assoc_call_binds_entry_type(test, entry.caller, identity, index)
        })
}

/// #5334: `test` (or a helper read as one) holds a call fact of `entry` whose
/// spelled path `Type::name(..)` settles on the entry through the shared
/// owner-call identity, with the type name bound to the entry's data type in
/// the test's scope and not rebound by the test.
pub(in crate::analysis::classify) fn spelled_assoc_call_binds_entry_type(
    test: &TestSummary,
    entry: &FunctionSummary,
    identity: &super::call_identity::OwnerCallIdentity,
    index: &RustIndex,
) -> bool {
    let Some(self_type) = impl_self_type_name(&entry.id.0) else {
        return false;
    };
    // The qualifier is the one type segment: `std::path::PathBuf::new()`
    // beside an import of a workspace `PathBuf` names another function.
    let spelled = test.calls.iter().any(|call| {
        call.name == entry.name
            && (test.start_line..=test.end_line).contains(&call.line)
            && super::helper_transfer::call_spells_type_path(&call.text, &entry.name, &self_type)
            && super::call_identity::text_calls_only_owner(index, entry, test, &call.text)
    });
    spelled
        && match entry.item.container {
            FunctionContainer::TraitImpl { .. } => {
                identity.binds_from_str_entry_type(test, index, entry)
            }
            _ => identity.binds_assoc_entry_type(test, index, &entry.name),
        }
        && !impl_identity_is_shadowed(
            test,
            entry,
            &self_type,
            index
                .files()
                .get(&test.file)
                .map(|facts| facts.data().source.as_ref()),
            index,
        )
}

/// #16976: every call line of the test that names `entry` has its receivers
/// typed as the entry's impl type by [`super::helper_transfer::receivers_are_entry_type`],
/// and at least one such line exists.
fn method_entry_receivers_typed(
    test: &TestSummary,
    entry: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let mut lines = test
        .calls
        .iter()
        .filter(|call| call.name == entry.name)
        .peekable();
    lines.peek().is_some()
        && lines.all(|call| {
            super::helper_transfer::receivers_are_entry_type_for_call(index, test, entry, call)
        })
}

/// #16976: whether a receiver `let` initializer is a plain associated-function
/// call on the entry's own impl type (`Req::parse("3")`), optionally unwrapped
/// once (`Req::parse("3").unwrap()`, `.expect(..)`). The path must be exactly
/// `<self_type>::<name>` with a name other than the entry method, so the
/// initializer cannot be a UFCS call of the entry itself. The receiver's type
/// is still decided by the shared owner-pin receiver reader; this only admits
/// the shape, and the reader's answer must name the impl type.
fn constructor_initializer_names_type(
    initializer: &ra_ap_syntax::ast::Expr,
    self_type: &str,
    method: &str,
) -> bool {
    use ra_ap_syntax::{AstNode, ast, ast::HasGenericArgs};
    let call = match initializer {
        ast::Expr::CallExpr(call) => call.clone(),
        ast::Expr::MethodCallExpr(unwrap) => {
            let unwraps = unwrap
                .name_ref()
                .is_some_and(|name| name.text() == "unwrap" || name.text() == "expect");
            match unwrap.receiver() {
                Some(ast::Expr::CallExpr(call)) if unwraps => call,
                _ => return false,
            }
        }
        _ => return false,
    };
    let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
        return false;
    };
    let Some(path) = callee.path() else {
        return false;
    };
    let Some(qualifier) = path.qualifier() else {
        return false;
    };
    let Some(segment) = path.segment() else {
        return false;
    };
    qualifier.qualifier().is_none()
        && qualifier.syntax().text().to_string().trim() == self_type
        && segment.generic_arg_list().is_none()
        && segment
            .name_ref()
            .is_some_and(|name| name.text().trim_start_matches("r#") != method)
}

/// Whether a test invokes `method` on a receiver bound to `impl_type`
/// (constructor, type annotation, UFCS `Type::method`, or `Type { .. }.method`).
/// Unresolved receivers fail closed (#4760).
#[cfg(test)]
fn method_call_resolves_to_impl_type(test: &TestSummary, method: &str, impl_type: &str) -> bool {
    method_call_resolves_to_impl(test, method, impl_type, None)
}

/// Whether a test invokes `method` on a receiver bound to `impl_type`, as
/// `method_call_resolves_to_impl_type` describes. With `impl_trait` from
/// [`owner_dispatch_trait`] it also accepts a trait-qualified call on an argument of
/// that type (`Render::render(&-0.0f64)`, `<f64 as Render>::render(&x)`).
pub(in crate::analysis) fn method_call_resolves_to_impl(
    test: &TestSummary,
    method: &str,
    impl_type: &str,
    impl_trait: Option<&str>,
) -> bool {
    if method.is_empty() || impl_type.is_empty() {
        return false;
    }
    let masked_body = mask_comments_and_strings(&test.body);
    method_call_resolves_to_impl_in(test, &masked_body, method, impl_type, impl_trait)
}

/// [`method_call_resolves_to_impl`] with no trait and the test body already masked
/// by `mask_comments_and_strings`, for callers that ask about one test many
/// times.
pub(in crate::analysis) fn method_call_resolves_to_impl_type_in(
    test: &TestSummary,
    masked_body: &str,
    method: &str,
    impl_type: &str,
) -> bool {
    method_call_resolves_to_impl_in(test, masked_body, method, impl_type, None)
}

/// Whether the call of `method` at byte `at` of `masked_body` resolves its
/// receiver to `impl_type` through `impl_trait`. Callers that must couple
/// execution and receiver at one site use this instead of a whole-body scan,
/// which can pair an executable site with a different site's receiver
/// (#13041 review).
pub(in crate::analysis) fn method_call_site_resolves_to_impl_type_and_trait_in(
    test: &TestSummary,
    masked_body: &str,
    at: usize,
    method: &str,
    impl_type: &str,
    impl_trait: &str,
) -> bool {
    if method.is_empty() || impl_type.is_empty() {
        return false;
    }
    call_site_resolves_to_type(
        masked_body,
        at,
        method,
        impl_type,
        Some(impl_trait),
        masked_body,
        &test.body,
        true,
    )
}

fn method_call_resolves_to_impl_in(
    test: &TestSummary,
    masked_body: &str,
    method: &str,
    impl_type: &str,
    impl_trait: Option<&str>,
) -> bool {
    if method.is_empty() || impl_type.is_empty() {
        return false;
    }
    if text_resolves_method_to_type(
        masked_body,
        method,
        impl_type,
        impl_trait,
        masked_body,
        &test.body,
        true,
    ) {
        return true;
    }
    test.calls.iter().any(|call| {
        call.name == method
            && text_resolves_method_to_type(
                &call.text,
                method,
                impl_type,
                impl_trait,
                masked_body,
                &test.body,
                false,
            )
    })
}

/// #19647: whether every method-call spelling of `owner`'s name on the call
/// line `text` names its receiver as another indexed type that defines a
/// `self` method of that name (`L.check(10)` beside a test-file `impl L {
/// fn check(&self, ..) }`, or a second library type's trait impl). Such a
/// call runs that type's method, never the owner. A receiver the line does
/// not name, or names as the owner's own self type, is not refused here.
pub(in crate::analysis) fn method_calls_name_a_rival_receiver(
    index: &RustIndex,
    owner: &FunctionSummary,
    text: &str,
) -> bool {
    let own_type = match &owner.impl_context {
        FunctionImplContext::Impl { self_type } => Some(self_type.as_str()),
        _ => None,
    };
    let functions = index.functions();
    let rivals = index
        .call_identity_memos
        .function_positions_named(index, owner.name.strip_prefix("r#").unwrap_or(&owner.name))
        .iter()
        .filter_map(|&position| functions.get(position))
        .filter(|other| {
            other.id != owner.id && other.name == owner.name && other.item.has_self_param
        })
        .filter_map(|other| match &other.impl_context {
            FunctionImplContext::Impl { self_type } if Some(self_type.as_str()) != own_type => {
                Some(self_type.as_str())
            }
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let mut sites = method_call_sites(text, &owner.name).peekable();
    sites.peek().is_some()
        && !rivals.is_empty()
        && sites.all(|at| {
            rivals.iter().any(|rival| {
                call_site_resolves_to_type(text, at, &owner.name, rival, None, "", "", false)
            })
        })
}

/// Whether some assertion in `test` resolves an executable inherent call of
/// `owner` on the owner's type (#22216 function-item paths).
pub(in crate::analysis) fn test_assertion_observes_inherent_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
) -> bool {
    let Some(impl_type) = impl_self_type_name(&owner.id.0) else {
        return false;
    };
    if test_body_asserts_owner_method_result_binding(index, owner, test, &impl_type) {
        return true;
    }
    test.assertions.iter().any(|assertion| {
        if super::call_identity::assertion_settles_on_rival_inherent_method(
            index, owner, test, assertion,
        ) {
            return false;
        }
        inherent_receiver_call_resolves_with(
            test,
            &owner.name,
            &impl_type,
            Some(index),
            Some(owner),
            false,
            Some(assertion),
        ) || assertion_reads_owner_method_result_binding(index, owner, test, assertion, &impl_type)
            || super::call_identity::assertion_observes_owner_type_path_call(
                index, owner, test, assertion, &impl_type,
            )
    })
}

fn test_body_asserts_owner_method_result_binding(
    _index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    impl_type: &str,
) -> bool {
    let masked_body = mask_comments_and_strings(&test.body);
    for line in test.body.lines() {
        let Some((binding_name, init)) = super::call_identity::simple_let_initializer_binding(line)
        else {
            continue;
        };
        let init_as_call = if init.ends_with(')') {
            init
        } else {
            format!("{init}()")
        };
        if !text_resolves_method_to_type(
            &init_as_call,
            &owner.name,
            impl_type,
            None,
            &masked_body,
            &test.body,
            false,
        ) {
            continue;
        }
        if test.body.lines().any(|assertion_line| {
            assertion_line.contains("assert")
                && assertion_text_reads_binding(assertion_line, assertion_line, &binding_name)
        }) {
            return true;
        }
    }
    false
}

fn assertion_reads_owner_method_result_binding(
    _index: &RustIndex,
    owner: &FunctionSummary,
    test: &TestSummary,
    assertion: &OracleFact,
    impl_type: &str,
) -> bool {
    let body_lines: Vec<&str> = test.body.lines().collect();
    let Some(assertion_offset) = assertion.line.checked_sub(test.start_line + 1) else {
        return false;
    };
    let read_as = body_lines
        .get(assertion_offset)
        .copied()
        .unwrap_or(assertion.text.as_ref());
    let masked_body = mask_comments_and_strings(&test.body);
    for (offset, line) in body_lines.iter().enumerate() {
        if offset >= assertion_offset {
            break;
        }
        let Some((binding_name, init)) = super::call_identity::simple_let_initializer_binding(line)
        else {
            continue;
        };
        let init_as_call = if init.ends_with(')') {
            init.clone()
        } else {
            format!("{init}()")
        };
        if !text_resolves_method_to_type(
            &init_as_call,
            &owner.name,
            impl_type,
            None,
            &masked_body,
            &test.body,
            false,
        ) {
            continue;
        }
        if method_call_sites(read_as, &binding_name).next().is_some()
            || assertion_text_reads_binding(read_as, assertion.text.as_ref(), &binding_name)
        {
            return true;
        }
    }
    false
}

fn assertion_text_reads_binding(read_as: &str, assertion_text: &str, binding_name: &str) -> bool {
    [read_as, assertion_text].into_iter().any(|text| {
        method_call_sites(text, binding_name).next().is_some()
            || text.split_whitespace().any(|token| token == binding_name)
    })
}

/// An indexed name is not the receiver authority for an inherent method:
/// dependency methods are absent from the workspace's same-name count (#7415).
pub(in crate::analysis) fn requires_inherent_receiver_identity(owner: &FunctionSummary) -> bool {
    owner.item.has_self_param && matches!(owner.item.container, FunctionContainer::Inherent { .. })
}

/// Bounded nominal receiver authority for inherent methods. Read real call
/// syntax and the nearest visible local declaration,
/// never a raw captured-line comment or a binding in an expired inner block.
/// Aliases, receiver value flow and unsupported binding scopes stay unresolved.
/// This does not establish general type or Cargo-target identity.
pub(in crate::analysis) fn inherent_receiver_call_resolves(
    test: &TestSummary,
    method: &str,
    impl_type: &str,
    index: Option<&RustIndex>,
    owner: Option<&FunctionSummary>,
) -> bool {
    inherent_receiver_call_resolves_with(test, method, impl_type, index, owner, false, None)
}

/// `trust_unplaced_standard_root` lifts exactly one input, the target-root
/// placement a `std`/`core`-rooted assertion macro path needs (RIPR-SPEC-0352).
/// It is used only to name a limit and never grants the relation.
fn inherent_receiver_call_resolves_with(
    test: &TestSummary,
    method: &str,
    impl_type: &str,
    index: Option<&RustIndex>,
    owner: Option<&FunctionSummary>,
    trust_unplaced_standard_root: bool,
    assertion: Option<&OracleFact>,
) -> bool {
    inherent_receiver_call_resolves_with_method_return_proof(
        test,
        method,
        impl_type,
        index,
        owner,
        trust_unplaced_standard_root,
        assertion,
        false,
        None,
    )
}

/// Receiver resolution with the bounded method-return initializer reading
/// enabled. This is deliberately separate from the inherent-method authority:
/// trait impl methods need the factory evidence their extra impl-resolution
/// checks consume, while the older callers keep their established behavior.
pub(super) fn inherent_receiver_call_resolution_with_method_returns(
    test: &TestSummary,
    method: &str,
    impl_type: &str,
    index: Option<&RustIndex>,
    owner: Option<&FunctionSummary>,
    trust_unplaced_standard_root: bool,
) -> ReceiverCallResolution {
    let method_return_proof = std::cell::RefCell::new(None);
    let resolves = inherent_receiver_call_resolves_with_method_return_proof(
        test,
        method,
        impl_type,
        index,
        owner,
        trust_unplaced_standard_root,
        None,
        true,
        Some(&method_return_proof),
    );
    ReceiverCallResolution {
        resolves,
        method_return: method_return_proof.into_inner(),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "the boolean and proof cell select the one opt-in receiver authority beside the established inputs"
)]
fn inherent_receiver_call_resolves_with_method_return_proof(
    test: &TestSummary,
    method: &str,
    impl_type: &str,
    index: Option<&RustIndex>,
    owner: Option<&FunctionSummary>,
    trust_unplaced_standard_root: bool,
    assertion: Option<&OracleFact>,
    method_return_types: bool,
    method_return_proof: Option<&std::cell::RefCell<Option<MethodReturnReceiverProof>>>,
) -> bool {
    // The kept answer: every receiver of a test asks again (#8629).
    use parent_tuple_import::rebinds_free_function as test_module_rebinds_free_function;
    let method_return = if method_return_types {
        index
            .zip(method_return_proof)
            .map(|(index, proof)| MethodReturnReceiver {
                index,
                test,
                proof: Some(proof),
            })
    } else {
        None
    };
    // The legacy text scan cannot be a deny gate: its last `let` can live in
    // an expired sibling block, and it cannot read a qualified unit variant.
    // The AST below establishes the same bounded type heads in live scope.
    if method.is_empty() || impl_type.is_empty() {
        return false;
    }
    // The index-owned syntax owner keeps the workspace macro scan to one pass
    // per run; an index-less probe uses a private owner.
    let private_syntax;
    let pin_syntax = match index {
        Some(index) => &index.call_identity_memos.receiver_pin_syntax,
        None => {
            private_syntax = super::OwnerPinSyntax::default();
            &private_syntax
        }
    };
    let unit_struct = |name: &str| {
        index.is_some_and(|index| {
            super::owner_pin::unit_struct_value(name, &test.file, index, pin_syntax)
        })
    };
    let unit_variant = |name: &str| {
        index.is_some_and(|index| {
            super::owner_pin::imported_enum_variant_value(name, impl_type, test, index, pin_syntax)
        })
    };
    // The file-local claims below speak of the test file's own root `ty`, so
    // they bind the probed owner only when its `impl` is a root item of that
    // same file (a sibling module's same-named type is another owner).
    let owner_local = index
        .zip(owner)
        .is_some_and(|(index, owner)| owner_impl_is_root_item_of(index, owner, &test.file));
    // An explicit `use` that binds the receiver type's name to a type from a
    // crate outside the workspace cannot be the owner's own type (#13525), yet
    // the constructor below resolves by that name alone. Decline it. Imports
    // rooted at `crate`/`self`/`super` or at a workspace member are unchanged,
    // so a member-to-member same-named type is still a name-only match.
    if let Some(index) = index
        && !owner_local
        && index
            .call_identity_memos
            .external_import(&test.file, impl_type, || {
                file_imports_name_from_external_crate(index, &test.file, impl_type)
            })
        // #23399: `use meter::Cap;` in a package that renames the owner's
        // crate names the owner's library under its key in the manifest.
        && owner.is_none_or(|owner| {
            let names = super::owner_pin::member_library_names(&test.file, &owner.file, index);
            names.is_empty()
                || file_imports_name_from_external_crate_but(index, &test.file, impl_type, &names)
        })
    {
        return false;
    }
    let factory = |ty: &str, name: &str| {
        // #17874: an annotation's bare type name is the owner's only when
        // the test file neither aliases nor renames that spelling. With no
        // index there is no file to read, and the annotation stands.
        if ty == BODY_PARENT_GLOB_REQUEST || ty == BODY_PARENT_GLOB_VALUE_REQUEST {
            return index.is_some_and(|index| {
                body_parent_glob_adds_nothing(
                    index,
                    test,
                    name,
                    (owner, impl_type),
                    ty == BODY_PARENT_GLOB_VALUE_REQUEST,
                )
            });
        }
        if ty == root_rebinding::ANNOTATION_REQUEST {
            return index.is_none_or(|index| {
                !root_rebinding::file_respells_type(index, &test.file, name, test)
            });
        }
        index.is_some_and(|index| {
            // #20378: a `const` or `static` receiver, typed by its item.
            if let Some(function) = item_receiver::parse_item_request(ty) {
                return function == test.name
                    && item_receiver::item_receiver(index, test, name)
                        .is_some_and(|item| item.type_name == impl_type)
                    && !root_rebinding::file_respells_type(index, &test.file, impl_type, test);
            }
            if let Some(element) = tuple_receiver::parse_tuple_element_request(ty) {
                return !test_module_rebinds_free_function(index, test, name)
                    && free_fn_returns_tuple_element(index, name, impl_type, element);
            }
            // `Ty::ctor(..).unwrap()`: the declared `Option<Self>` or
            // `Result<Self, _>` types the receiver, when the test file binds
            // `Ty` to nothing else.
            if let Some(ty) = ty.strip_prefix(unwrapped_constructor::REQUEST_PREFIX) {
                if let Some((krate, ty)) = ty.split_once("::") {
                    return unwrapped_constructor::returns_wrapped_own_type(index, ty, name)
                        && super::owner_pin::factory_receiver::test_path_names_type(
                            krate, ty, test, index,
                        );
                }
                return !root_rebinding::file_respells_type(index, &test.file, ty, test)
                    && unwrapped_constructor::returns_wrapped_own_type(index, ty, name);
            }
            if ty.is_empty() {
                let head = name;
                if test_module_rebinds_free_function(index, test, head) {
                    // #20447: `mod tests { use crate::test_util::version; .. }`,
                    // where the import itself leads to the one function.
                    return super::owner_pin::factory_receiver::called_function_builds(
                        head, impl_type, test, index, true,
                    );
                }
                // #18914: `use super::Name;` names this file's own tuple
                // struct, which is the owner's type only when the owner's
                // `impl` is a root item of this same file.
                if !owner_local
                    && parent_tuple_import::test_module_imports_parent_tuple_struct(
                        index, test, head,
                    )
                {
                    return false;
                }
                // #20447: a head whose name is not unique in the workspace is
                // settled by the call's own binding in this test.
                if free_fn_returns_type(index, head, impl_type)
                    || super::owner_pin::factory_receiver::called_function_builds(
                        head, impl_type, test, index, false,
                    )
                {
                    return true;
                }
                if free_function_declared(index, &test.file, head) {
                    return false;
                }
                // #18930: the test file's own root type of that name is the
                // bare head when the owner's `impl` lives elsewhere.
                head == impl_type
                    && (owner_local
                        || !index
                            .source_syntax
                            .get(index, &test.file)
                            .and_then(|snapshot| snapshot.tree())
                            .is_some_and(|tree| {
                                root_type_rival::root_declares_rival_type(&tree, impl_type)
                            }))
            } else if name == CRATE_QUALIFIED_ANNOTATION {
                // #22588: the annotation states the type, so only the path's
                // meaning is asked: the workspace's one type of that name,
                // through its library, read where the test stands.
                ty.split_once("::").is_some_and(|(krate, ty)| {
                    super::owner_pin::factory_receiver::test_path_names_type(krate, ty, test, index)
                })
            } else if let Some((krate, ty)) = ty.split_once("::") {
                // A crate-qualified constructor head (`krate::Ty::new()`,
                // #14036) or struct literal (`krate::Ty { .. }`, #14407): the
                // leading segment must be the root package's library name,
                // unshadowed in this test, and the owner an item of that
                // library. A literal names the type itself; an associated
                // call must be a constructor of it.
                owner.is_some_and(|owner| {
                    let root = own_crate_qualifier(index, test, owner) == Some(krate);
                    // #17528: a workspace member's own integration test names
                    // the member's library the same way; that route credits
                    // only a constructor, under the same rules below.
                    (root
                        || name != CRATE_QUALIFIED_STRUCT_LITERAL
                            && member_qualifier::member_test_names_owner_type(
                                index, test, owner, krate, ty,
                            )
                        || name != CRATE_QUALIFIED_STRUCT_LITERAL
                            && super::owner_pin::factory_receiver::test_path_names_type(
                                krate, ty, test, index,
                            ))
                        && if name == CRATE_QUALIFIED_STRUCT_LITERAL {
                            // The literal checks no constructor, so the crate
                            // root must name the owner's own type.
                            root_library_names_owner_type(index, owner, ty)
                        } else {
                            // The constructor is found by the type's base
                            // name alone, so the name must declare one type:
                            // with a second `Ty` in another library module,
                            // `krate::Ty` may be that one (`pub use b::Ty;`
                            // beside the owner's `a::Ty`, #14083 A2).
                            super::owner_pin::workspace_type_name_count(ty, index) == 1
                                && associated_constructor_names_own_type(index, ty, name, None)
                        }
                })
            } else {
                if associated_constructor_names_own_type(
                    index,
                    ty,
                    name,
                    owner_local.then_some(test.file.as_path()),
                ) {
                    return true;
                }
                is_variant_name(name)
                    && !index.functions().iter().any(|function| {
                        function.name == name
                            && matches!(&function.item.container,
                                FunctionContainer::Inherent { self_ty }
                                    if base_type_name(self_ty) == ty)
                    })
            }
        })
    };
    // The test fragment omits its file's imports, so a parameter's type name
    // is the owner only when no `use` or `type` in that file rebinds it.
    // The answer is fixed per probe, so scan the file at most once.
    let unrebound = std::cell::OnceCell::new();
    let owner_unrebound = || {
        *unrebound.get_or_init(|| {
            owner_local
                && index.is_some_and(|index| !file_rebinds_type(index, &test.file, impl_type))
        })
    };
    // #17944: a literal receiver (`"ab".shout()`, `14i32.avg(16)`) names a
    // primitive type by its spelling, so it can type a call to a trait impl
    // on that primitive. The impl's `str` must be the primitive itself: no
    // workspace type of that name, and no `use .. as str` in the impl's file.
    let literal_self = index.zip(owner).is_some_and(|(index, owner)| {
        matches!(owner.item.container, FunctionContainer::TraitImpl { .. })
            && is_primitive_type_qualifier(impl_type)
            && super::owner_pin::workspace_type_name_count(impl_type, index) == 0
            && !file_rebinds_type(index, &owner.file, impl_type)
    });
    // #15277: the one `Deref` wrapper of the owner's type, read only when a
    // call is not otherwise resolved.
    let deref_wrapper = std::cell::OnceCell::new();
    // #17528: an unannotated closure parameter is typed by the bound of the
    // callee the closure is passed to.
    let callback_typed = |closure: &ast::ClosureExpr, position: usize| {
        index.zip(owner).is_some_and(|(index, owner)| {
            callback_closure::Callbacks { test, index }
                .types_parameter(closure, position, impl_type, owner)
        })
    };
    // #17959: `impl Conn<Closed>` defines the method too, so the receiver's
    // generic arguments select it and the name `Conn` alone does not.
    let instantiation = index.zip(owner).and_then(|(index, owner)| {
        instantiation_sibling::InstantiationGate::for_owner(owner, index, &test.file)
    });
    let resolve = |node: SyntaxNode, scope: Option<&SyntaxNode>, variant: &dyn Fn(&str) -> bool| {
        // Every reading below needs the method's own name at the call, and
        // this is the one check that looks at nothing else.
        if !call_spells_method(&node, method) {
            return false;
        }
        if instantiation
            .as_ref()
            .is_some_and(|gate| !gate.admits(&node, scope))
        {
            return false;
        }
        inherent_call_node_resolves(
            node.clone(),
            scope,
            method,
            impl_type,
            (&unit_struct, variant),
            &factory,
            (&owner_unrebound, &callback_typed, literal_self),
            method_return,
            index,
        ) || (ast::MethodCallExpr::cast(node.clone())
            .and_then(|call| call.name_ref())
            .is_some_and(|name| name.text() == method)
            && deref_wrapper
                .get_or_init(|| {
                    index.zip(owner).and_then(|(index, owner)| {
                        super::owner_pin::deref_receiver::deref_wrapper(owner, index)
                    })
                })
                .as_deref()
                .is_some_and(|wrapper| {
                    deref_wrapper_call_resolves(node, scope, method, wrapper, test, index)
                }))
    };
    let resolves = |node, scope: Option<&SyntaxNode>| resolve(node, scope, &unit_variant);
    if let Some(assertion) = assertion {
        assertion_calls_resolve(test, assertion, method, index, pin_syntax, &resolves)
    } else {
        executable_call_resolves(
            test,
            method,
            index,
            pin_syntax,
            trust_unplaced_standard_root,
            &resolves,
        ) || helper_borne_call_resolves(
            test,
            method,
            owner,
            index,
            pin_syntax,
            trust_unplaced_standard_root,
            // The copied helper call has its own module scope. The test's
            // imports cannot establish a bare variant in the helper.
            &|node, scope| resolve(node, scope, &|_| false),
        )
    }
}

/// A call that `facts::test_helpers` copied onto `test` from a credited
/// same-file helper (#13411) sits on the helper's lines, so the test body
/// never holds the `let re = Type::new(..)` that types its receiver. Read that
/// call in the helper's own body, by the same receiver rules as a call written
/// in the test. The helper is the one free function of the test's file whose
/// lines hold the call; any other holder (none, several, a method, a nested
/// function) keeps the name-only relation.
fn helper_borne_call_resolves(
    test: &TestSummary,
    method: &str,
    owner: Option<&FunctionSummary>,
    index: Option<&RustIndex>,
    pin_syntax: &super::OwnerPinSyntax,
    trust_unplaced_standard_root: bool,
    resolves: &dyn Fn(SyntaxNode, Option<&SyntaxNode>) -> bool,
) -> bool {
    let (Some(index), Some(owner)) = (index, owner) else {
        return false;
    };
    let mut borne = test.calls.iter().filter(|call| {
        call.name == method && !(test.start_line..=test.end_line).contains(&call.line)
    });
    // One call site: a second one could hold a different receiver.
    let (Some(call), None) = (borne.next(), borne.next()) else {
        return false;
    };
    // The test file's own functions, not the whole workspace's.
    let Some(file) = index.files().get(&test.file) else {
        return false;
    };
    let mut holders = file
        .functions
        .iter()
        .filter(|function| (function.start_line..=function.end_line).contains(&call.line));
    let (Some(helper), None) = (holders.next(), holders.next()) else {
        return false;
    };
    if helper.item.container != FunctionContainer::Free
        || !helper.nested_fn_names.is_empty()
        || !function_calls_resolve(
            test,
            &helper.body,
            helper.start_line,
            method,
            Some(index),
            pin_syntax,
            trust_unplaced_standard_root,
            resolves,
        )
    {
        return false;
    }
    // Last, because it is the costly check: the direct route resolves a
    // constructor by the impl type's name alone, so a same-named type imported
    // from elsewhere would be credited. The helper route also needs the test
    // file's import to bind that name to the owner's own type (the #8999
    // method-entry authority).
    super::call_identity::inherent_entry_type_identity(index, owner)
        .is_some_and(|identity| identity.binds_inherent_entry_type(test, index, &owner.name))
}

/// A helper-name graph supplies candidates, never executable function identity.
/// Resolve each observed free call in its caller's real source/module scope.
/// Nested local functions and unsupported paths fail closed.
pub(in crate::analysis) fn free_helper_call_resolves(
    caller: &TestSummary,
    helper: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    if helper.item.container != FunctionContainer::Free {
        return false;
    }
    // The index-owned owner, so the workspace trusted-macro scan behind the
    // binding check is paid once per run, not once per (seam, helper) hop.
    let syntax = &index.call_identity_memos.receiver_pin_syntax;
    executable_call_resolves(
        caller,
        &helper.name,
        Some(index),
        syntax,
        false,
        &|node, _| {
            let Some(call) = ast::CallExpr::cast(node) else {
                return false;
            };
            let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                return false;
            };
            let Some(path) = callee.path() else {
                return false;
            };
            let Some(segment) = path.segment() else {
                return false;
            };
            if segment
                .name_ref()
                .is_none_or(|name| name.text() != helper.name)
            {
                return false;
            }
            let prefix = path.qualifier().map(|path| {
                path.syntax()
                    .text()
                    .to_string()
                    .split_whitespace()
                    .collect::<String>()
            });
            super::owner_pin::same_file_free_helper_call_reaches_owner(
                caller,
                helper,
                prefix.as_deref(),
                index,
                syntax,
            )
        },
    )
}

/// All calls of `method` in this exact assertion must bind the candidate.
/// Another call elsewhere in the test supplies no assertion-local authority.
/// Generated, ambiguous or unmapped facts preserve uncertainty.
fn assertion_calls_resolve(
    test: &TestSummary,
    assertion: &OracleFact,
    method: &str,
    index: Option<&RustIndex>,
    pin_syntax: &super::OwnerPinSyntax,
    resolves: &dyn Fn(SyntaxNode, Option<&SyntaxNode>) -> bool,
) -> bool {
    let Some(index) = index else {
        return false;
    };
    let Some(parse) = index.source_syntax.parse_fragment(&test.body) else {
        return false;
    };
    let syntax = parse.tree().syntax().clone();
    let Some(function) = syntax.children().find_map(ast::Fn::cast) else {
        return false;
    };
    let file_for_block_on = test_module_syntax(index, test);
    let mut matching = syntax
        .descendants()
        .filter(|node| node_executes_in(node, function.syntax(), file_for_block_on.as_ref()))
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            let offset = u32::from(call.syntax().text_range().start()) as usize;
            let line = test.start_line
                + test.body[..offset]
                    .bytes()
                    .filter(|byte| *byte == b'\n')
                    .count();
            line == assertion.line
                && mask_comments_and_strings(&call.syntax().text().to_string())
                    .trim()
                    .trim_end_matches(';')
                    .trim()
                    == mask_comments_and_strings(&assertion.text)
                        .trim()
                        .trim_end_matches(';')
                        .trim()
        });
    let (Some(call), None) = (matching.next(), matching.next()) else {
        return false;
    };
    call.path().is_some_and(|path| {
        pin_syntax.targeted_macro_binding_is_unambiguous(
            test,
            assertion.line,
            &path.syntax().text().to_string(),
            index,
        )
    }) && assertion_arguments_resolve_with(
        &call,
        Some(index),
        false,
        OperandNames::All(method),
        resolves,
    )
}

/// Negative oracle authority needs the whole evaluated value, not merely one
/// resolved call inside it. Read only direct candidate invocations with literal
/// arguments and literal/declared-enum comparison values. Locals, constants,
/// fields, arithmetic around calls and conditional expressions stay uncertain.
pub(in crate::analysis::classify) fn assertion_has_closed_candidate_values(
    test: &TestSummary,
    assertion: &OracleFact,
    candidate: &FunctionSummary,
    index: &RustIndex,
    enum_value: &dyn Fn(&ast::Path) -> bool,
) -> bool {
    if test.file != candidate.file {
        return false;
    }
    let text = format!("fn ripr_closed_assertion() {{ {}; }}", assertion.text);
    let Some(parse) = index.source_syntax.parse_fragment(&text) else {
        return false;
    };
    let Some(call) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::MacroCall::cast)
    else {
        return false;
    };
    let Some(path) = call.path() else {
        return false;
    };
    let name = path.syntax().text().to_string();
    let name =
        crate::analysis::syntax::ra::drop_in_assertion_leaf(name.trim()).unwrap_or(name.trim());
    let operands = match name {
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => 2,
        "assert" | "debug_assert" => 1,
        _ => return false,
    };
    let Some(tree) = call.token_tree() else {
        return false;
    };
    let text = tree.syntax().text().to_string();
    let Some(arguments) = text
        .get(1..text.len().saturating_sub(1))
        .and_then(super::reveal::split_top_level_arguments)
    else {
        return false;
    };
    // Custom diagnostics may carry an owner-produced value into an expected
    // panic message. This refusal has no message or should-panic resolver.
    if arguments.len() != operands {
        return false;
    }
    let declared_enum = |path: &ast::Path| {
        let Some(name) = path
            .qualifier()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
        else {
            return false;
        };
        enum_value(path)
            && !file_rebinds_type(index, &test.file, name.text())
            && !super::owner_pin::targeted_type_name_is_unresolved(test, index, name.text())
    };
    let mut candidate_seen = false;
    arguments.into_iter().take(operands).all(|argument| {
        let text = format!("fn ripr_closed_operand() {{ let _ = {argument}; }}");
        let Some(parse) = index.source_syntax.parse_fragment(&text) else {
            return false;
        };
        let Some(value) = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::LetStmt::cast)
            .and_then(|binding| binding.initializer())
        else {
            return false;
        };
        match value {
            ast::Expr::Literal(_) => true,
            ast::Expr::PathExpr(value) => value.path().is_some_and(|path| declared_enum(&path)),
            ast::Expr::MethodCallExpr(call) => {
                let candidate_call = call
                    .name_ref()
                    .is_some_and(|name| name.text() == candidate.name);
                candidate_seen |= candidate_call;
                candidate_call
                    && matches!(call.receiver(), Some(ast::Expr::PathExpr(_)))
                    && call.arg_list().is_some_and(|list| {
                        list.args().all(|arg| matches!(arg, ast::Expr::Literal(_)))
                    })
            }
            ast::Expr::CallExpr(call) => {
                let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                    return false;
                };
                let Some(path) = callee.path() else {
                    return false;
                };
                let candidate_call = path
                    .segment()
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| name.text() == candidate.name);
                candidate_seen |= candidate_call;
                (candidate_call || declared_enum(&path))
                    && call.arg_list().is_some_and(|list| {
                        list.args().all(|arg| matches!(arg, ast::Expr::Literal(_)))
                    })
            }
            _ => false,
        }
    }) && candidate_seen
}

/// Syntax tree of the whole `test` file, for import-aware admission when a
/// probe parses only the test function body as a fragment.
pub(super) fn test_module_syntax(index: &RustIndex, test: &TestSummary) -> Option<SyntaxNode> {
    index
        .source_syntax
        .get(index, &test.file)?
        .tree()
        .map(|tree| tree.syntax().clone())
}

/// Walk only syntax executed by the outer function. Item declarations,
/// closures and async blocks do not execute their bodies by being declared.
/// Even an invoked nested function stays unresolved here; its body cannot
/// borrow the outer function's receiver bindings. Standard assertion operands
/// share the source-aware macro refusal and the same call-site predicate.
fn executable_call_resolves(
    test: &TestSummary,
    callee: &str,
    index: Option<&RustIndex>,
    pin_syntax: &super::OwnerPinSyntax,
    trust_unplaced_standard_root: bool,
    resolves: &dyn Fn(SyntaxNode, Option<&SyntaxNode>) -> bool,
) -> bool {
    function_calls_resolve(
        test,
        &test.body,
        test.start_line,
        callee,
        index,
        pin_syntax,
        trust_unplaced_standard_root,
        resolves,
    )
}

/// The executable calls of one function body (`body`, whose first line is
/// `first_line` of `test`'s file): the test's own body, or a credited
/// same-file helper's (#13411).
///
/// `resolves` admits only a call that spells `callee`, so a body, an assertion
/// or an operand without that text holds no such call and is not parsed.
#[allow(
    clippy::too_many_arguments,
    reason = "one body walk whose inputs both callers already hold"
)]
fn function_calls_resolve(
    test: &TestSummary,
    body: &str,
    first_line: usize,
    callee: &str,
    index: Option<&RustIndex>,
    pin_syntax: &super::OwnerPinSyntax,
    trust_unplaced_standard_root: bool,
    resolves: &dyn Fn(SyntaxNode, Option<&SyntaxNode>) -> bool,
) -> bool {
    if !body.contains(callee) {
        return false;
    }
    let parse = match index {
        Some(index) => index.source_syntax.parse_fragment(body),
        None => crate::analysis::syntax::parse_clean_source_file(body),
    };
    let Some(parse) = parse else {
        return false;
    };
    let syntax = parse.tree().syntax().clone();
    let Some(function) = syntax.children().find_map(ast::Fn::cast) else {
        return false;
    };
    let file_for_block_on = index.and_then(|index| test_module_syntax(index, test));
    let executable =
        |node: &SyntaxNode| node_executes_in(node, function.syntax(), file_for_block_on.as_ref());
    // #17528: a call inside a closure the test binds and then invokes by name
    // runs too. Only plain calls take this wider scope; assertion operands
    // keep the strict boundary below.
    // A closure passed inline to a callee that invokes it runs as well
    // (`callback_closure`), read only for the test's own body: a copied
    // helper body has another item scope.
    let own_body = std::ptr::eq(body, test.body.as_str());
    let callee_runs = |closure: &ast::ClosureExpr| {
        index.is_some_and(|index| {
            own_body && callback_closure::Callbacks { test, index }.runs(closure)
        })
    };
    let invoked = |node: &SyntaxNode| {
        invoked_closure::node_executes_through_invoked_closures(
            node,
            function.syntax(),
            &callee_runs,
            file_for_block_on.as_ref(),
        )
    };
    let binding_admitted = |call: &ast::MacroCall| {
        index.is_none_or(|index| {
            let offset = u32::from(call.syntax().text_range().start()) as usize;
            let line = first_line + body[..offset].bytes().filter(|byte| *byte == b'\n').count();
            call.path().is_some_and(|path| {
                let name = path.syntax().text().to_string();
                if trust_unplaced_standard_root {
                    pin_syntax.macro_binding_is_unambiguous_if_unplaced(test, line, &name, index)
                } else {
                    pin_syntax.targeted_macro_binding_is_unambiguous(test, line, &name, index)
                }
            })
        })
    };
    // The call is typed before its scope is judged: the callee probe types a
    // receiver through this same walk, and only a typed call may ask it.
    syntax
        .descendants()
        .any(|node| resolves(node.clone(), None) && invoked(&node))
        || syntax
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .filter(|call| call.syntax().text().to_string().contains(callee))
            .any(|call| {
                executable(call.syntax())
                    && binding_admitted(&call)
                    && assertion_arguments_resolve(
                        &call,
                        index,
                        trust_unplaced_standard_root,
                        Some(callee),
                        resolves,
                    )
            })
        // #17528: an assertion operand that holds a closure is refused above
        // (its scopes are not the invocation's); `callback_closure` re-reads
        // it in the test's own scope.
        || index.is_some_and(|index| {
            own_body
                && callback_closure::assertion_closure_operands_resolve(
                    body,
                    &function,
                    callee,
                    index,
                    &|call| executable(call.syntax()) && binding_admitted(call),
                    resolves,
                    &callee_runs,
                    file_for_block_on.as_ref(),
                )
        })
}

/// Both source and synthetic assertion trees obey the same execution boundary.
/// Constructing an unpolled future does not execute calls in its body.
pub(super) fn node_executes_in(
    node: &SyntaxNode,
    function: &SyntaxNode,
    file_for_block_on: Option<&SyntaxNode>,
) -> bool {
    let function_body = ast::Fn::cast(function.clone());
    let admits_async_block = |block: &ast::BlockExpr| {
        function_body.as_ref().is_some_and(|body| {
            if let Some(file) = file_for_block_on {
                crate::analysis::syntax::block_expr_scope_executes(block, body, file)
            } else if let Some(file) = function.ancestors().last() {
                crate::analysis::syntax::block_expr_scope_executes(block, body, &file)
            } else {
                false
            }
        })
    };
    node.ancestors()
        .skip(1)
        .take_while(|scope| scope != function)
        .all(|scope| {
            if ast::Item::can_cast(scope.kind()) || ast::ClosureExpr::can_cast(scope.kind()) {
                return false;
            }
            if let Some(block) = ast::BlockExpr::cast(scope)
                && block.async_token().is_some()
            {
                return admits_async_block(&block);
            }
            true
        })
}

/// A bare-spelling probe: whether the name is a value of the owner's type.
type BareValueProbe<'a> = &'a dyn Fn(&str) -> bool;

/// How the receiver is typed beyond its own spelling: `.0` says the owner's
/// type name is unrebound where an annotation spells it; `.1` says the callee
/// a closure is passed to types the closure's parameter at a position as the
/// owner's type (#17528); `.2` says the owner is a trait impl on a primitive,
/// so a literal of that primitive is its receiver (#17944).
type ParamTyping<'a> = (
    &'a dyn Fn() -> bool,
    &'a dyn Fn(&ast::ClosureExpr, usize) -> bool,
    bool,
);

/// What a method-return receiver typing established: the factory method's
/// declared return with every standalone `Self` type token substituted by the
/// receiver type the factory method was called on.
pub(super) type MethodReturnReceiverProof = String;

/// Method-return receiver typing context. The proof cell is populated when
/// the outer receiver's factory read succeeds.
#[derive(Clone, Copy)]
struct MethodReturnReceiver<'a> {
    index: &'a RustIndex,
    /// The test whose call is read: a trait factory counts only when its
    /// trait is established in scope there.
    test: &'a TestSummary,
    proof: Option<&'a std::cell::RefCell<Option<MethodReturnReceiverProof>>>,
}

/// The result of the bounded receiver-resolution read. Ordinary callers use
/// only `resolves`; the trait-impl receiver path also reads how a
/// method-return receiver was established.
pub(super) struct ReceiverCallResolution {
    resolves: bool,
    method_return: Option<MethodReturnReceiverProof>,
}

/// Whether `node` is a call written with the name `method`: `x.method(..)` or
/// `Type::method(..)`.
fn call_spells_method(node: &SyntaxNode, method: &str) -> bool {
    if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
        return call.name_ref().is_some_and(|name| name.text() == method);
    }
    let Some(call) = ast::CallExpr::cast(node.clone()) else {
        return false;
    };
    let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
        return false;
    };
    callee
        .syntax()
        .text()
        .to_string()
        .rsplit("::")
        .next()
        .is_some_and(|name| name.trim() == method)
}

#[allow(
    clippy::too_many_arguments,
    reason = "the receiver authority is passed through the existing resolver without a wider parameter-object refactor"
)]
fn inherent_call_node_resolves(
    node: SyntaxNode,
    original_scope: Option<&SyntaxNode>,
    method: &str,
    impl_type: &str,
    (unit_struct, unit_variant): (BareValueProbe<'_>, BareValueProbe<'_>),
    factory: &dyn Fn(&str, &str) -> bool,
    param_typing: ParamTyping<'_>,
    method_return: Option<MethodReturnReceiver<'_>>,
    receiver_index: Option<&RustIndex>,
) -> bool {
    if !ast::MethodCallExpr::can_cast(node.kind()) && !ast::CallExpr::can_cast(node.kind()) {
        return false;
    }
    // A declared type parameter can hide the nominal owner name. Refuse its
    // spelling without inferring a bound, argument type or factory result.
    if original_scope
        .unwrap_or(&node)
        .ancestors()
        .filter_map(ast::Fn::cast)
        .any(|function| {
            crate::analysis::syntax::function_type_param_names(&function).contains(impl_type)
        })
    {
        return false;
    }
    if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
        return call.name_ref().is_some_and(|name| name.text() == method)
            && call.receiver().is_some_and(|receiver| {
                scoped_receiver_names_type(
                    receiver,
                    original_scope.unwrap_or_else(|| call.syntax()),
                    impl_type,
                    unit_struct,
                    unit_variant,
                    factory,
                    param_typing,
                    method_return,
                    receiver_index,
                )
            });
    }
    // UFCS still needs the actual first argument's receiver type.
    let Some(call) = ast::CallExpr::cast(node) else {
        return false;
    };
    let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
        return false;
    };
    let text = callee.syntax().text().to_string();
    let segments: Vec<_> = text.split("::").map(str::trim).collect();
    matches!(segments.as_slice(), [.., ty, name] if *ty == impl_type && *name == method)
        && call
            .arg_list()
            .and_then(|arguments| arguments.args().next())
            .is_some_and(|receiver| {
                scoped_receiver_names_type(
                    receiver,
                    original_scope.unwrap_or_else(|| call.syntax()),
                    impl_type,
                    unit_struct,
                    unit_variant,
                    factory,
                    param_typing,
                    method_return,
                    receiver_index,
                )
            })
}

/// #15277: a method call whose receiver is built by the owner type's one
/// `Deref` wrapper: `Guard(..)` or `Guard { .. }` inline, or a visible `let`
/// bound to one (or annotated `Guard`). Only the wrapper's own tuple or record
/// constructor types the receiver; a factory, a parameter, a unit value or a
/// path call does not, and UFCS (`Inner::limit(&g)`) is not read here.
fn deref_wrapper_call_resolves(
    node: SyntaxNode,
    scope: Option<&SyntaxNode>,
    method: &str,
    wrapper: &str,
    test: &TestSummary,
    index: Option<&RustIndex>,
) -> bool {
    let Some(index) = index else {
        return false;
    };
    let constructor = |ty: &str, name: &str| {
        // The wrapper route carries no owner to place beside the test.
        if ty == BODY_PARENT_GLOB_REQUEST || ty == BODY_PARENT_GLOB_VALUE_REQUEST {
            return false;
        }
        if ty == root_rebinding::ANNOTATION_REQUEST {
            return !root_rebinding::file_respells_type(index, &test.file, name, test);
        }
        ty.is_empty()
            && name == wrapper
            && !free_function_declared(index, &test.file, wrapper)
            && !parent_tuple_import::rebinds_free_function(index, test, wrapper)
    };
    let refuse = |_: &str| false;
    ast::MethodCallExpr::can_cast(node.kind())
        && inherent_call_node_resolves(
            node,
            scope,
            method,
            wrapper,
            (&refuse, &refuse),
            &constructor,
            (&|| false, &|_, _| false, false),
            None,
            Some(index),
        )
}

/// Whether any indexed file declares `macro_rules! name`, whatever its scope or
/// export. A text scan: a hit only withholds the limit, so a spelling inside a
/// comment or string can at worst keep a gap.
fn workspace_defines_macro(index: &RustIndex, name: &str) -> bool {
    index.files().values().any(|facts| {
        let source = facts.data().source.as_ref();
        source.match_indices("macro_rules").any(|(at, keyword)| {
            // Rust allows whitespace around the `!` and a raw identifier name.
            let after = source[at + keyword.len()..].trim_start();
            after.strip_prefix('!').is_some_and(|rest| {
                let rest = rest.trim_start();
                let rest = rest.strip_prefix("r#").unwrap_or(rest);
                rest.strip_prefix(name)
                    .is_some_and(|rest| !rest.starts_with(is_ident_char))
            })
        })
    })
}

/// Assertion token trees are not expression descendants of the source AST.
/// Parse only their evaluated operands, preserving the original invocation as
/// the lexical scope anchor. Diagnostics and unsupported macros add no proof.
fn assertion_arguments_resolve(
    call: &ast::MacroCall,
    index: Option<&RustIndex>,
    trust_unplaced_standard_root: bool,
    callee: Option<&str>,
    resolves: &dyn Fn(SyntaxNode, Option<&SyntaxNode>) -> bool,
) -> bool {
    let names = match callee {
        Some(callee) => OperandNames::Any(callee),
        None => OperandNames::Unread,
    };
    assertion_arguments_resolve_with(call, index, trust_unplaced_standard_root, names, resolves)
}

/// What the caller knows of the call names in an assertion's operands.
#[derive(Clone, Copy)]
enum OperandNames<'a> {
    /// Nothing: every operand is read.
    Unread,
    /// One resolving call is enough, and it spells this name, so an operand
    /// without the text is not parsed.
    Any(&'a str),
    /// Every call of this name must resolve, so every operand must be read.
    All(&'a str),
}

fn assertion_arguments_resolve_with(
    call: &ast::MacroCall,
    index: Option<&RustIndex>,
    trust_unplaced_standard_root: bool,
    names: OperandNames<'_>,
    resolves: &dyn Fn(SyntaxNode, Option<&SyntaxNode>) -> bool,
) -> bool {
    let all_named_calls = match names {
        OperandNames::All(method) => Some(method),
        OperandNames::Unread | OperandNames::Any(_) => None,
    };
    let Some(path) = call.path() else {
        return false;
    };
    let name = path.syntax().text().to_string();
    // A qualified `std`/`core`/drop-in assertion evaluates the same operands.
    // Its root and binding were verified by the caller's macro-binding gate
    // when an index is present; without an index there is nothing to verify.
    let qualified = crate::analysis::syntax::ra::drop_in_assertion_leaf(name.trim());
    if qualified.is_some() && index.is_none() {
        return false;
    }
    let operands = match qualified.unwrap_or(name.trim()) {
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => 2,
        "assert" | "debug_assert" => 1,
        // `assert_matches!` is no prelude macro, so a bare spelling names
        // whatever an import or crate binds. Only the limit-naming trusted
        // pass reads its first operand, which the std and `assert_matches`
        // crate macros evaluate before matching the pattern; the credit path
        // never does. A workspace macro of the same name may ignore its
        // operand, so one anywhere keeps the gap (#10666).
        "assert_matches"
            if qualified.is_none()
                && trust_unplaced_standard_root
                && index.is_some_and(|index| !workspace_defines_macro(index, "assert_matches")) =>
        {
            1
        }
        _ => return false,
    };
    if qualified.is_none()
        && call.syntax().ancestors().any(|scope| {
            ast::StmtList::cast(scope).is_some_and(|list| {
                list.syntax().children().any(|node| {
                    ast::MacroRules::cast(node.clone())
                        .and_then(|item| item.name())
                        .or_else(|| ast::MacroDef::cast(node).and_then(|item| item.name()))
                        .is_some_and(|bound| bound.text() == name.trim())
                })
            })
        })
    {
        return false;
    }
    let Some(tree) = call.token_tree() else {
        return false;
    };
    let text = tree.syntax().text().to_string();
    let Some(arguments) = text.get(1..text.len().saturating_sub(1)) else {
        return false;
    };
    let Some(arguments) = super::reveal::split_top_level_arguments(arguments) else {
        return false;
    };
    if all_named_calls.is_some() && arguments.len() < operands {
        return false;
    }
    let mut named_call_seen = false;
    for argument in arguments.into_iter().take(operands) {
        if matches!(names, OperandNames::Any(callee) if !argument.contains(callee)) {
            continue;
        }
        let text = format!("fn ripr_receiver_operand() {{ let _ = {argument}; }}");
        let parse = match index {
            Some(index) => index.source_syntax.parse_fragment(&text),
            None => crate::analysis::syntax::parse_clean_source_file(&text),
        };
        let Some(parse) = parse else {
            if all_named_calls.is_some() {
                return false;
            }
            continue;
        };
        let syntax = parse.tree().syntax().clone();
        let Some(wrapper) = syntax.children().find_map(ast::Fn::cast) else {
            if all_named_calls.is_some() {
                return false;
            }
            continue;
        };
        // Operand-local items can bind value constructors or shadow type names.
        // Only the actual synthetic wrapper is exempt, never a same-named item.
        // Locals and pattern scopes also require separate value-flow authority.
        if syntax.descendants().any(|node| {
            ast::ClosureExpr::can_cast(node.kind())
                || ast::ForExpr::can_cast(node.kind())
                || ast::MatchArm::can_cast(node.kind())
                || ast::LetExpr::can_cast(node.kind())
                || (all_named_calls.is_some()
                    && ast::CallExpr::cast(node.clone())
                        .is_some_and(|call| !matches!(call.expr(), Some(ast::Expr::PathExpr(_)))))
                || (ast::Item::can_cast(node.kind()) && node != *wrapper.syntax())
                || ast::LetStmt::cast(node)
                    .is_some_and(|binding| !matches!(binding.pat(), Some(ast::Pat::WildcardPat(_))))
        }) {
            if all_named_calls.is_some() {
                return false;
            }
            continue;
        }
        if let Some(method) = all_named_calls {
            // An opaque nested macro may hide a same-named call; it cannot
            // establish that every relevant operand names this candidate.
            if syntax
                .descendants()
                .any(|node| ast::MacroCall::can_cast(node.kind()))
            {
                return false;
            }
            for node in syntax.descendants() {
                if !node_executes_in(&node, wrapper.syntax(), None) {
                    continue;
                }
                let name = ast::MethodCallExpr::cast(node.clone())
                    .and_then(|call| call.name_ref())
                    .or_else(|| {
                        let call = ast::CallExpr::cast(node.clone())?;
                        let ast::Expr::PathExpr(callee) = call.expr()? else {
                            return None;
                        };
                        callee.path()?.segment()?.name_ref()
                    });
                if name.is_some_and(|name| name.text() == method) {
                    named_call_seen = true;
                    if !resolves(node, Some(call.syntax())) {
                        return false;
                    }
                }
            }
        } else if syntax
            .descendants()
            .filter(|node| node_executes_in(node, wrapper.syntax(), None))
            .any(|node| resolves(node, Some(call.syntax())))
        {
            return true;
        }
    }
    all_named_calls.is_some() && named_call_seen
}

/// The primitive type a literal receiver has by its spelling alone: a string
/// literal is a `str`, a char a `char`, `true` a `bool`, `b'a'` a `u8`, and a
/// numeric literal only with a type suffix (`14i32`). An unsuffixed number,
/// whose type inference picks, and a byte or C string, an array or `CStr`,
/// name none.
fn literal_receiver_type(literal: &ast::Literal) -> Option<String> {
    match literal.kind() {
        ast::LiteralKind::String(_) => Some("str".to_string()),
        ast::LiteralKind::Char(_) => Some("char".to_string()),
        ast::LiteralKind::Bool(_) => Some("bool".to_string()),
        ast::LiteralKind::Byte(_) => Some("u8".to_string()),
        ast::LiteralKind::IntNumber(_) | ast::LiteralKind::FloatNumber(_) => {
            suffixed_numeric_literal_type(literal.syntax().text().to_string().trim())
                .map(str::to_string)
        }
        _ => None,
    }
}

/// Whether `expression` unwraps a constructor of `impl_type` whose declared
/// return type yields that type.
fn unwrapped_constructor_names_type(
    expression: &ast::Expr,
    call: &SyntaxNode,
    impl_type: &str,
    factory: &dyn Fn(&str, &str) -> bool,
) -> bool {
    unwrapped_constructor::unwrapped_constructor_call(expression).is_some_and(|(ty, name)| {
        ty.rsplit("::").next() == Some(impl_type)
            && !enclosing_fn_rebinds_type_name(call, impl_type)
            && factory(
                &format!("{}{ty}", unwrapped_constructor::REQUEST_PREFIX),
                &name,
            )
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "the receiver authority is passed through the existing resolver without a wider parameter-object refactor"
)]
fn scoped_receiver_names_type(
    mut receiver: ast::Expr,
    call: &SyntaxNode,
    impl_type: &str,
    unit_struct: &dyn Fn(&str) -> bool,
    unit_variant: &dyn Fn(&str) -> bool,
    factory: &dyn Fn(&str, &str) -> bool,
    param_typing: ParamTyping<'_>,
    method_return: Option<MethodReturnReceiver<'_>>,
    receiver_index: Option<&RustIndex>,
) -> bool {
    // Parentheses and borrows preserve this bounded receiver identity.
    for _ in 0..32 {
        let inner = match &receiver {
            ast::Expr::ParenExpr(expression) => expression.expr(),
            ast::Expr::RefExpr(expression) => expression.expr(),
            _ => break,
        };
        let Some(inner) = inner else {
            return false;
        };
        receiver = inner;
    }
    match &receiver {
        ast::Expr::PathExpr(_) => {
            let name = receiver.syntax().text().to_string();
            let name = name.trim();
            if !name.is_empty() && name.bytes().all(is_ident_byte) {
                // A bare type name is a value only for a verified unit struct
                // (`Formatter.format(..)`), not a same-spelled constant/import.
                // A bare variant is the owner's value only when exactly one
                // `use` brings that variant of the one workspace enum in (#8782).
                if (name == impl_type && unit_struct(impl_type)) || unit_variant(name) {
                    return true;
                }
                return visible_receiver_binding_names_type(
                    name,
                    call,
                    impl_type,
                    unit_struct,
                    unit_variant,
                    factory,
                    param_typing,
                    method_return,
                    receiver_index,
                );
            }
            // #20378: `super::NAME.method(..)`.
            // Any other path, such as the variant `RenameRule::UpperCase`, is
            // read as an initializer below.
            if item_receiver::is_anchored_item_path(name) && item_names_type(name, call, factory) {
                return true;
            }
        }
        // A literal's type is fixed by its own spelling (#17944): `"ab"` is
        // a `str`, `14i32` an `i32`. Only a caller that established the owner
        // is a trait impl on that primitive passes `literal_self`.
        ast::Expr::Literal(literal) => {
            return param_typing.2 && literal_receiver_type(literal).as_deref() == Some(impl_type);
        }
        ast::Expr::MethodCallExpr(method_call) => {
            return unwrapped_constructor_names_type(&receiver, call, impl_type, factory)
                || method_return_initializer_names_type(
                    method_call,
                    call,
                    impl_type,
                    unit_struct,
                    unit_variant,
                    factory,
                    param_typing,
                    method_return,
                );
        }
        ast::Expr::TryExpr(_) => {
            return unwrapped_constructor_names_type(&receiver, call, impl_type, factory);
        }
        ast::Expr::CallExpr(_) | ast::Expr::RecordExpr(_) => {}
        _ => return false,
    }
    let text = mask_comments_and_strings(&receiver.syntax().text().to_string());
    initializer_is_one_head_expr(&text)
        && initializer_names_impl_type(&text, impl_type, &|ty, name| {
            factory(ty, name)
                && (ty.is_empty() || !enclosing_fn_rebinds_type_name(call, impl_type))
                && (!ty.is_empty()
                    || (!enclosing_fn_binds(call, name, factory)
                        && !enclosing_module_binds(call, name, receiver_index)))
        })
}

/// Same-leaf workspace trait declarations, keyed by the symbol-id prefix of
/// the file and enclosing modules plus the spelling each declaration uses.
/// The prefix is stable across the trait's method rows, so one entry means one
/// declaration site even when the trait declares several methods.
fn same_leaf_trait_declarations(
    owner_trait: &str,
    index: &RustIndex,
) -> BTreeSet<(String, String)> {
    index
        .functions()
        .iter()
        .filter_map(|function| match &function.item.container {
            FunctionContainer::Trait { trait_name }
                if impl_trait_name_from_path(trait_name) == owner_trait =>
            {
                let prefix = function
                    .id
                    .0
                    .rsplit_once("::")
                    .map(|(prefix, _)| prefix)
                    .unwrap_or(&function.id.0);
                Some((
                    prefix.to_string(),
                    trait_name.split_whitespace().collect::<String>(),
                ))
            }
            _ => None,
        })
        .collect()
}

/// The compact type a method receiver read can use for this bounded slice.
/// A generic impl is not evidence that the name alone is covered: `Limit` may
/// be `Limit<u8>` or `Limit<u16>`, and only some specializations implement the
/// trait or carry the method. Reference, pointer and composite self types are
/// not exact receiver evidence either: method lookup can autoref into them,
/// while substituting the outer receiver into `Self` would name the wrong
/// factory return. Concrete substitution needs a concrete receiver.
fn concrete_method_receiver_type(self_ty: &str) -> Option<String> {
    let ty = self_ty.trim();
    if ty.contains('<')
        || ty.starts_with(['&', '*', '[', '(', '<', '!'])
        || ["dyn ", "impl ", "fn(", "fn ", "unsafe ", "extern "]
            .iter()
            .any(|prefix| ty.starts_with(prefix))
    {
        None
    } else {
        compact_impl_type_name(self_ty)
    }
}

/// Receiver types an indexed method can be called on, as compact type names.
/// `unknown` are types whose conditional impl may or may not be compiled for
/// this test; they cannot type the receiver positively, but they also cannot
/// be ignored when another factory appears to win.
#[derive(Default)]
struct IndexedMethodReceiverTypes {
    known: BTreeSet<String>,
    unknown: BTreeSet<String>,
}

impl IndexedMethodReceiverTypes {
    fn known_only(types: BTreeSet<String>) -> Self {
        Self {
            known: types,
            unknown: BTreeSet::new(),
        }
    }
}

/// Receiver types an indexed method can be called on, as compact type names.
/// A trait default is applicable to the types the index proves implement its
/// trait. Empty means no positive receiver type is established; `None` means
/// the container itself is unreadable or too broad for this bounded reading.
fn indexed_method_receiver_types(
    function: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
) -> Option<IndexedMethodReceiverTypes> {
    match &function.item.container {
        FunctionContainer::Inherent { self_ty } => concrete_method_receiver_type(self_ty)
            .map(|ty| IndexedMethodReceiverTypes::known_only(BTreeSet::from([ty]))),
        FunctionContainer::TraitImpl {
            trait_path,
            self_ty,
            ..
        } => {
            let owner_trait = impl_trait_name_from_path(trait_path);
            let declarations = same_leaf_trait_declarations(owner_trait, index);
            if declarations.len() > 1 {
                return None;
            }
            if let Some((_, spelling)) = declarations.iter().next()
                && trait_path.split_whitespace().collect::<String>() != spelling.as_str()
            {
                return None;
            }
            concrete_method_receiver_type(self_ty)
                .map(|ty| IndexedMethodReceiverTypes::known_only(BTreeSet::from([ty])))
        }
        FunctionContainer::Trait { trait_name } => {
            if !function.item.has_body {
                return Some(IndexedMethodReceiverTypes::default());
            }
            let owner_trait = impl_trait_name_from_path(trait_name);
            if super::implicit_call::workspace_trait_is_generic(owner_trait, index) {
                return None;
            }
            // Two same-leaf workspace traits cannot share this implementor
            // set, whether or not both declare this method. When one
            // declaration site remains, count only impls written with its own
            // spelling; an alias or other path form stays unresolved rather
            // than borrowing the wrong implementor set.
            let declarations = same_leaf_trait_declarations(owner_trait, index);
            if declarations.len() != 1 {
                return None;
            }
            let (_, spelling) = declarations.iter().next()?;
            let mut receiver_types = IndexedMethodReceiverTypes::default();
            for other in index.functions() {
                if let FunctionContainer::TraitImpl {
                    trait_path,
                    self_ty,
                    ..
                } = &other.item.container
                    && trait_path.split_whitespace().collect::<String>() == spelling.as_str()
                    && let Some(ty) = concrete_method_receiver_type(self_ty)
                {
                    // The impl supplies the default to its type only in a
                    // build that compiles it. A conditional impl is not
                    // positive coverage, but remains a possible rival when an
                    // inherent or other factory appears to win instead.
                    let stated = test_stated_features(index, test, &other.file);
                    match indexed_impl_factory_availability(other, index, &stated) {
                        FactoryAvailability::Available => {
                            receiver_types.known.insert(ty);
                        }
                        FactoryAvailability::Unknown => {
                            receiver_types.unknown.insert(ty);
                        }
                        FactoryAvailability::Unavailable => {}
                    }
                }
            }
            Some(receiver_types)
        }
        FunctionContainer::Free | FunctionContainer::Local => {
            Some(IndexedMethodReceiverTypes::default())
        }
        FunctionContainer::Unknown => None,
    }
}

/// Replace every standalone `Self` type token in an already compact type
/// spelling. This deliberately handles only the token, not associated `Self::`
/// paths; those remain unreadable and fail the caller's comparison.
fn substitute_self_type(ty: &str, self_ty: &str) -> String {
    let mut substituted = String::with_capacity(ty.len());
    let mut rest = ty;
    while let Some(at) = rest.find("Self") {
        let before = rest[..at].chars().next_back();
        let after = rest[at + "Self".len()..].chars().next();
        if before.is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'))
            && after.is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        {
            substituted.push_str(&rest[..at]);
            substituted.push_str(self_ty);
        } else {
            substituted.push_str(&rest[..at + "Self".len()]);
        }
        rest = &rest[at + "Self".len()..];
    }
    substituted.push_str(rest);
    substituted
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum FactoryReceiverMode {
    Value,
    Ref,
    RefMut,
    Typed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FactoryAvailability {
    Available,
    Unavailable,
    Unknown,
}

/// The feature of an attribute that is exactly `#[cfg(feature = "name")]` or
/// `#![cfg(feature = "name")]`. Any other predicate (`not`, `all`, `any`, a
/// target or `test` atom) and `cfg_attr` are `None`.
fn single_feature_gate(attr_text: &str) -> Option<String> {
    let compact: String = attr_text.split_whitespace().collect();
    let body = compact
        .strip_prefix("#[cfg(")
        .or_else(|| compact.strip_prefix("#![cfg("))?
        .strip_suffix(")]")?;
    let name = body.strip_prefix("feature=\"")?.strip_suffix('"')?;
    (!name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_-+.".contains(character)))
    .then(|| name.to_string())
}

/// Whether the attribute is a `cfg_attr` whose applied attributes are all
/// `doc(..)`: it documents the item and cannot remove it from a build.
fn cfg_attr_applies_only_doc(attr_text: &str) -> bool {
    let compact: String = attr_text.split_whitespace().collect();
    let Some(body) = compact
        .strip_prefix("#[cfg_attr(")
        .and_then(|rest| rest.strip_suffix(")]"))
    else {
        return false;
    };
    let mut depth = 0usize;
    let mut parts = Vec::new();
    let mut start = 0;
    for (offset, character) in body.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '"' => return false,
            ',' if depth == 0 => {
                parts.push(&body[start..offset]);
                start = offset + 1;
            }
            _ => {}
        }
    }
    parts.push(&body[start..]);
    let applied: Vec<&str> = parts
        .iter()
        .skip(1)
        .copied()
        .filter(|part| !part.is_empty())
        .collect();
    !applied.is_empty() && applied.iter().all(|part| part.starts_with("doc("))
}

/// The features the test's own enclosing scopes state as a plain
/// `cfg(feature = "name")`: on the test function, on a module around it, or
/// as an inner attribute of such a module or of the file. The test runs only
/// in a build that enables each of them. Empty when the test is not in the
/// same package as `row_file`, whose features are another namespace.
fn test_stated_features(
    index: &RustIndex,
    test: &TestSummary,
    row_file: &Path,
) -> BTreeSet<String> {
    let mut features = BTreeSet::new();
    if path_is_absolute_form(&test.file)
        || path_is_absolute_form(row_file)
        || package_prefix(&test.file) != package_prefix(row_file)
    {
        return features;
    }
    let Ok(Some(function)) = parent_tuple_import::test_function_node(index, test) else {
        return features;
    };
    for scope in function.syntax().ancestors() {
        features.extend(
            scope
                .children()
                .filter_map(ast::Attr::cast)
                .filter_map(|attr| single_feature_gate(&attr.syntax().text().to_string())),
        );
    }
    features
}

/// The parsed function item behind an indexed method fact, located by the
/// fact's start line and checked by name. Nested items make containment
/// ambiguous, so the innermost matching item wins and anything unreadable
/// fails closed in its caller.
fn indexed_function_node(function: &FunctionSummary, index: &RustIndex) -> Option<ast::Fn> {
    let facts = index.files().get(&function.file)?;
    let source = &facts.data().source;
    // The fact line is the `fn` token's line. Leading indentation is outside
    // the item node, so use the end of that line: every well-formed function
    // item continues at least that far.
    let offset = source
        .split_inclusive('\n')
        .take(function.start_line)
        .map(str::len)
        .sum::<usize>()
        .saturating_sub(1) as u32;
    let tree = index.source_syntax.get(index, &function.file)?.tree()?;
    tree.syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|candidate| {
            let range = candidate.syntax().text_range();
            u32::from(range.start()) <= offset && offset <= u32::from(range.end())
        })
        .filter(|candidate| {
            candidate.name().is_some_and(|name| {
                name.text().trim_start_matches("r#") == function.name.trim_start_matches("r#")
            })
        })
        .max_by_key(|candidate| candidate.syntax().text_range().start())
}

fn factory_receiver_priority(mode: FactoryReceiverMode) -> Option<u8> {
    match mode {
        FactoryReceiverMode::Value => Some(0),
        FactoryReceiverMode::Ref => Some(1),
        FactoryReceiverMode::RefMut => Some(2),
        FactoryReceiverMode::Typed => None,
    }
}

/// How the factory method takes its receiver. Typed receivers (`self:
/// Box<Self>` and kin) are outside this bounded method-resolution reading.
fn indexed_factory_receiver_mode(
    function: &FunctionSummary,
    index: &RustIndex,
) -> Option<FactoryReceiverMode> {
    let self_param = indexed_function_node(function, index)?
        .param_list()?
        .self_param()?;
    Some(if self_param.ty().is_some() {
        FactoryReceiverMode::Typed
    } else if self_param.amp_token().is_none() {
        FactoryReceiverMode::Value
    } else if self_param.mut_token().is_some() {
        FactoryReceiverMode::RefMut
    } else {
        FactoryReceiverMode::Ref
    })
}

/// Whether a method row is compiled in both ordinary and test builds. A row
/// removed in every build (`cfg(any())`) cannot compete; a feature, target,
/// test-only or otherwise conditional row may compete in some builds, so the
/// bounded resolver must refuse rather than invent feature resolution.
fn indexed_factory_availability(
    function: &FunctionSummary,
    index: &RustIndex,
    stated_features: &BTreeSet<String>,
) -> FactoryAvailability {
    indexed_factory_availability_at(function, index, stated_features, false)
}

/// Whether the impl containing one of its method rows is compiled in the
/// builds where the test runs. A cfg on the witness method itself does not
/// remove the impl when the trait supplies that method by default.
fn indexed_impl_factory_availability(
    function: &FunctionSummary,
    index: &RustIndex,
    stated_features: &BTreeSet<String>,
) -> FactoryAvailability {
    indexed_factory_availability_at(function, index, stated_features, true)
}

fn indexed_factory_availability_at(
    function: &FunctionSummary,
    index: &RustIndex,
    stated_features: &BTreeSet<String>,
    skip_function_attrs: bool,
) -> FactoryAvailability {
    let Some(node) = indexed_function_node(function, index) else {
        return FactoryAvailability::Unknown;
    };
    let mut unknown = false;
    for (depth, ancestor) in node.syntax().ancestors().enumerate() {
        if skip_function_attrs && depth == 0 {
            continue;
        }
        let Some(owner) = ast::AnyHasAttrs::cast(ancestor) else {
            continue;
        };
        for attr in ast::HasAttrs::attrs(&owner) {
            let text = attr.syntax().text().to_string();
            match (
                attribute_build_availability(&text, true),
                attribute_build_availability(&text, false),
            ) {
                (Some(false), Some(false)) => return FactoryAvailability::Unavailable,
                (Some(true), Some(true)) => {}
                // The calling test is compiled only under this same feature,
                // so every build that runs it compiles the row too.
                _ if single_feature_gate(&text)
                    .is_some_and(|feature| stated_features.contains(&feature)) => {}
                _ if cfg_attr_applies_only_doc(&text) => {}
                _ => unknown = true,
            }
        }
    }
    if unknown {
        FactoryAvailability::Unknown
    } else {
        FactoryAvailability::Available
    }
}

/// Whether the receiver expression is the owned value this slice can type.
/// An explicit borrow or dereference may invoke a different impl or return
/// `Writer<&mut T>`; ordinary method-call autoref evidence cannot substitute
/// the owned type for `Self` there.
fn factory_receiver_is_owned_value(expr: &ast::Expr) -> bool {
    match expr {
        ast::Expr::ParenExpr(paren) => paren
            .expr()
            .as_ref()
            .is_some_and(factory_receiver_is_owned_value),
        ast::Expr::RefExpr(_) => false,
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Deref) => false,
        _ => true,
    }
}

/// Whether a method-call initializer types a binding/receiver as `impl_type`
/// through the indexed declaration of the one applicable method. The factory
/// method itself is resolved conservatively: exactly one receiver type is
/// established, inherent methods outrank trait methods only at the same
/// receiver priority, an impl override replaces its trait default, and
/// ambiguity or an unreadable container fails closed. The factory method's
/// own receiver uses the established constructor/binding evidence; this first
/// slice does not follow a factory chain.
#[allow(
    clippy::too_many_arguments,
    reason = "the receiver authority is passed through the existing resolver without a wider parameter-object refactor"
)]
fn method_return_initializer_names_type(
    initializer: &ast::MethodCallExpr,
    _call: &SyntaxNode,
    impl_type: &str,
    unit_struct: &dyn Fn(&str) -> bool,
    unit_variant: &dyn Fn(&str) -> bool,
    factory: &dyn Fn(&str, &str) -> bool,
    _param_typing: ParamTyping<'_>,
    method_return: Option<MethodReturnReceiver<'_>>,
) -> bool {
    let Some(context) = method_return else {
        return false;
    };
    let Some(name) = initializer.name_ref() else {
        return false;
    };
    let name = name.text().to_string();
    // Explicit method type arguments select overloads and trait instantiations
    // this name-only reading does not model.
    if initializer.generic_arg_list().is_some() {
        return false;
    }
    let Some(receiver) = initializer.receiver() else {
        return false;
    };
    if !factory_receiver_is_owned_value(&receiver) {
        return false;
    }
    let plain_name = name.strip_prefix("r#").unwrap_or(&name);
    let functions = context.index.functions();
    let positions = context
        .index
        .call_identity_memos
        .function_positions_named(context.index, plain_name);
    let mut methods = Vec::new();
    let mut unknown_receiver_types = BTreeSet::new();
    for &position in positions {
        let Some(function) = functions.get(position) else {
            return false;
        };
        if !function.item.has_self_param {
            continue;
        }
        let stated = test_stated_features(context.index, context.test, &function.file);
        match indexed_factory_availability(function, context.index, &stated) {
            FactoryAvailability::Available => {}
            FactoryAvailability::Unavailable => continue,
            FactoryAvailability::Unknown => return false,
        }
        if matches!(function.item.container, FunctionContainer::Unknown) {
            return false;
        }
        let Some(types) = indexed_method_receiver_types(function, context.index, context.test)
        else {
            return false;
        };
        unknown_receiver_types.extend(types.unknown);
        methods.push((function, types.known));
    }
    if methods.is_empty() {
        return false;
    }
    // This first bounded read does not follow a factory chain: the receiver
    // of the factory method itself needs the established constructor/binding
    // evidence, so `buf.limit(8).writer()` stays unresolved for a later slice.
    let nested = None;
    let mut matched_types = BTreeSet::new();
    for (_, types) in &methods {
        for ty in types {
            // Parameter evidence is candidate-local: the final method owner's
            // type must not type the factory receiver. A callback bound can
            // only be read against an owner declaration, so it is not reused
            // for this nested candidate.
            let candidate_unrebound = || !file_rebinds_type(context.index, &context.test.file, ty);
            let not_callback_typed = |_: &ast::ClosureExpr, _: usize| false;
            let candidate_param_typing = (
                &candidate_unrebound as &dyn Fn() -> bool,
                &not_callback_typed as &dyn Fn(&ast::ClosureExpr, usize) -> bool,
                is_primitive_type_qualifier(ty),
            );
            if scoped_receiver_names_type(
                receiver.clone(),
                receiver.syntax(),
                ty,
                unit_struct,
                unit_variant,
                factory,
                candidate_param_typing,
                nested,
                Some(context.index),
            ) {
                matched_types.insert(ty.clone());
            }
        }
    }
    if matched_types.len() != 1 {
        return false;
    }
    let Some(receiver_type) = matched_types.into_iter().next() else {
        return false;
    };
    if unknown_receiver_types.contains(&receiver_type) {
        return false;
    }
    // The method rows above are only the written ones. A derive or macro
    // expansion the index cannot list may write a same-named method on this
    // receiver, in which case the selected row is not the established
    // factory method.
    if super::implicit_call::unindexed_method_may_take_call(
        &receiver_type,
        plain_name,
        context.index,
    ) {
        return false;
    }
    let applicable: Vec<&FunctionSummary> = methods
        .iter()
        .filter(|(_, types)| types.contains(&receiver_type))
        .map(|(function, _)| *function)
        .collect();
    let mut receiver_ranked = Vec::new();
    for function in applicable {
        let Some(mode) = indexed_factory_receiver_mode(function, context.index) else {
            return false;
        };
        if mode == FactoryReceiverMode::Typed {
            return false;
        }
        receiver_ranked.push((function, mode));
    }
    // Method probing considers a by-value receiver before either autoref
    // form. Inherent methods win only inside the same receiver-priority
    // step; a `&self` inherent method does not displace a `self` trait
    // factory that is available one step earlier.
    let by_value = receiver_ranked
        .iter()
        .any(|(_, mode)| *mode == FactoryReceiverMode::Value);
    let mut applicable: Vec<&FunctionSummary> = if by_value {
        receiver_ranked
            .iter()
            .filter(|(_, mode)| *mode == FactoryReceiverMode::Value)
            .map(|(function, _)| *function)
            .collect()
    } else {
        let modes: BTreeSet<_> = receiver_ranked.iter().map(|(_, mode)| *mode).collect();
        if modes.len() != 1 {
            return false;
        }
        receiver_ranked
            .iter()
            .map(|(function, _)| *function)
            .collect()
    };
    if applicable
        .iter()
        .any(|function| matches!(function.item.container, FunctionContainer::Inherent { .. }))
    {
        applicable.retain(|function| {
            matches!(function.item.container, FunctionContainer::Inherent { .. })
        });
        // Rust skips an inherent method the call site cannot access and runs
        // a trait's method of the same name instead, so an inherent factory
        // wins its step only when the test is shown to reach it.
        if applicable
            .iter()
            .any(|function| !inherent_factory_is_accessible(function, context.index, context.test))
        {
            return false;
        }
    }
    // An impl's override, not the trait's default body, is the method that
    // runs. Drop a default only when the same receiver type and same
    // name-resolved trait supply that override.
    let without_defaults: Vec<&FunctionSummary> = applicable
        .iter()
        .copied()
        .filter(|function| {
            let FunctionContainer::Trait { trait_name } = &function.item.container else {
                return true;
            };
            let owner_trait = impl_trait_name_from_path(trait_name);
            !applicable.iter().any(|other| {
                other.id != function.id
                    && matches!(&other.item.container,
                        FunctionContainer::TraitImpl { trait_path, self_ty, .. }
                            if impl_trait_name_from_path(trait_path) == owner_trait
                                && compact_impl_type_name(self_ty).as_deref()
                                    == Some(receiver_type.as_str()))
            })
        })
        .collect();
    let [selected] = without_defaults.as_slice() else {
        return false;
    };
    let selected_trait = match &selected.item.container {
        FunctionContainer::Trait { trait_name } => Some(impl_trait_name_from_path(trait_name)),
        FunctionContainer::TraitImpl { trait_path, .. } => {
            Some(impl_trait_name_from_path(trait_path))
        }
        _ => None,
    };
    // A trait method is a candidate only where its trait is in scope. When it
    // is not, rustc takes whichever other `name` the call can reach (an
    // inherent autoref method, a blanket or prelude trait), whose return is
    // another type.
    if let Some(owner_trait) = selected_trait
        && !factory_trait_in_scope(context.index, context.test, owner_trait)
    {
        return false;
    }
    // A blanket impl's row names a type parameter, so it was never ranked
    // against the receiver, yet its method applies to every type. Compare
    // receiver-priority steps: a blanket row probed at an earlier step than
    // the selected autoref factory is the one Rust runs. At the same step it
    // beats a trait factory but not an inherent one.
    // An empty blanket impl that relies on its trait's default writes no row
    // and is not read here.
    let selected_by_value = receiver_ranked
        .iter()
        .any(|(function, mode)| function.id == selected.id && *mode == FactoryReceiverMode::Value);
    if !selected_by_value {
        let selected_priority = receiver_ranked
            .iter()
            .find(|(function, _)| function.id == selected.id)
            .and_then(|(_, mode)| factory_receiver_priority(*mode));
        let blanket_beats_selected = methods.iter().any(|(function, _)| {
            let blanket_trait = match &function.item.container {
                FunctionContainer::TraitImpl {
                    trait_path,
                    impl_generics,
                    ..
                } if impl_generics.is_some() => {
                    let trait_name = impl_trait_name_from_path(trait_path);
                    (Some(trait_name) != selected_trait).then_some(trait_name)
                }
                _ => None,
            };
            let Some(blanket_trait) = blanket_trait else {
                return false;
            };
            // Scope decides whether the blanket row can run at all. A
            // definitely absent trait is no rival; an unreadable scope stays
            // a rival because the row may be the one Rust selects.
            let may_be_in_scope =
                factory_trait_in_scope(context.index, context.test, blanket_trait)
                    || !factory_trait_definitely_not_in_scope(
                        context.index,
                        context.test,
                        blanket_trait,
                    );
            may_be_in_scope
                && !receiver_ranked
                    .iter()
                    .any(|(ranked, _)| ranked.id == function.id)
                && selected_priority.is_none_or(|selected_step| {
                    indexed_factory_receiver_mode(function, context.index)
                        .and_then(factory_receiver_priority)
                        .is_none_or(|blanket_step| {
                            blanket_step < selected_step
                                || (blanket_step == selected_step
                                    && !matches!(
                                        selected.item.container,
                                        FunctionContainer::Inherent { .. }
                                    ))
                        })
                })
        });
        if blanket_beats_selected {
            return false;
        }
    }
    let Some(returned) = declared_return_type(selected, context.index, impl_type) else {
        return false;
    };
    let compact: String = returned
        .syntax()
        .text()
        .to_string()
        .split_whitespace()
        .collect();
    let returned_type = substitute_self_type(&compact, &receiver_type);
    if base_type_name(&returned_type) != impl_type {
        return false;
    }
    if let Some(proof) = context.proof {
        *proof.borrow_mut() = Some(returned_type);
    }
    true
}

/// Whether the inherent method `function` is shown to be accessible where
/// `test` calls it. `pub` reaches every crate. Any narrower visibility is read
/// only inside the method's own file: `pub(crate)` covers all of it, and
/// `pub(super)`, `pub(self)`, `pub(in ..)` and no visibility cover at least the
/// module that holds the `impl`, with everything nested in that module.
/// Another file, or a declaration that cannot be read, is not established.
fn inherent_factory_is_accessible(
    function: &FunctionSummary,
    index: &RustIndex,
    test: &TestSummary,
) -> bool {
    let Some(node) = indexed_function_node(function, index) else {
        return false;
    };
    let visibility: String = ast::HasVisibility::visibility(&node)
        .map(|visibility| visibility.syntax().text().to_string())
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    if visibility == "pub" {
        return true;
    }
    if function.file != test.file {
        return false;
    }
    if visibility == "pub(crate)" {
        return true;
    }
    let Some(home) = node
        .syntax()
        .ancestors()
        .find_map(ast::Impl::cast)
        .and_then(|item| enclosing_item_container(item.syntax()))
    else {
        return false;
    };
    let Ok(Some(caller)) = parent_tuple_import::test_function_node(index, test) else {
        return false;
    };
    caller.syntax().ancestors().any(|ancestor| {
        ancestor.kind() == home.kind() && ancestor.text_range() == home.text_range()
    })
}

/// Whether `ident` appears in `text` as a whole identifier.
fn text_mentions_identifier(text: &str, ident: &str) -> bool {
    let bytes = text.as_bytes();
    text.match_indices(ident).any(|(at, _)| {
        let end = at + ident.len();
        (at == 0 || !is_ident_byte(bytes[at - 1]))
            && (end == bytes.len() || !is_ident_byte(bytes[end]))
    })
}

/// Whether an aliased import path names `trait_leaf`. In `use a::Trait::self
/// as Alias` and `use a::Trait::{self as Alias}`, `self` refers to the
/// preceding path segment rather than to a literal item named `self`.
fn aliased_import_targets_trait(path: &str, trait_leaf: &str) -> bool {
    let mut segments = path.rsplit("::");
    let Some(mut leaf) = segments.next() else {
        return false;
    };
    if leaf == "self" {
        leaf = segments.next().unwrap_or(leaf);
    }
    unraw_identifier(leaf) == trait_leaf
}

/// Whether any indexed `use` renames `trait_leaf` itself. A blanket trait can
/// then be in scope under a name the bounded test-scope read never mentions.
fn package_use_may_rename_trait(index: &RustIndex, trait_leaf: &str) -> bool {
    let trait_leaf = unraw_identifier(trait_leaf);
    index.files().values().any(|facts| {
        super::reveal::flattened_use_paths(&facts.source)
            .iter()
            .any(|import| {
                import.alias.is_some() && aliased_import_targets_trait(&import.path, trait_leaf)
            })
    })
}

/// Whether `container` directly binds `name` as an item or import.
fn item_container_binds_name(container: &SyntaxNode, name: &str) -> bool {
    let items: Vec<ast::Item> = if let Some(file) = ast::SourceFile::cast(container.clone()) {
        file.items().collect()
    } else if let Some(list) = ast::ItemList::cast(container.clone()) {
        list.items().collect()
    } else {
        return false;
    };
    let scope = crate::analysis::syntax::name_scope_for_items(&items);
    let name = unraw_identifier(name);
    scope.defines.contains(name)
        || scope.child_modules.contains(name)
        || scope.imports_of(name).next().is_some()
}

/// The item scope `ups` module levels above `home`.
fn item_scope_above(home: &SyntaxNode, ups: usize) -> Option<SyntaxNode> {
    let mut scope = home.clone();
    for _ in 0..ups {
        if ast::SourceFile::can_cast(scope.kind()) {
            return None;
        }
        scope = enclosing_item_container(&scope.parent()?)?;
    }
    Some(scope)
}

/// Whether a `use` in the test scope has a leaf this bounded package read
/// cannot place. Only the standard library and the package's own library name
/// are readable external roots here; an unresolvable relative, crate-local or
/// other external leaf may be a renamed re-export of the trait, so it keeps
/// scope unknown.
fn scope_has_unplaceable_local_use(
    home: &SyntaxNode,
    scope_text: &str,
    crate_root_in_this_file: bool,
    own_library_name: Option<&str>,
) -> bool {
    super::reveal::flattened_use_paths(scope_text)
        .iter()
        .any(|import| {
            if import.path.ends_with('*') {
                return false;
            }
            let segments: Vec<&str> = import
                .path
                .trim_start_matches("::")
                .split("::")
                .filter(|segment| !segment.is_empty())
                .collect();
            let (scope, rest) = match segments.first().copied() {
                Some("self") => (Some(home.clone()), &segments[1..]),
                Some("super") => {
                    let ups = segments
                        .iter()
                        .take_while(|segment| **segment == "super")
                        .count();
                    (item_scope_above(home, ups), &segments[ups..])
                }
                Some("crate") if crate_root_in_this_file => (
                    home.ancestors()
                        .find(|ancestor| ast::SourceFile::can_cast(ancestor.kind())),
                    &segments[1..],
                ),
                Some("crate") => return true,
                Some(_) if segments.len() == 1 => return true,
                Some(root)
                    if matches!(root, "std" | "core" | "alloc")
                        || Some(root) == own_library_name =>
                {
                    return false;
                }
                Some(_) => return true,
                None => return false,
            };
            let [leaf] = rest else {
                return true;
            };
            scope.is_none_or(|scope| !item_container_binds_name(&scope, leaf))
        })
}

/// Whether the bounded scope read can rule out `trait_leaf` at the test's
/// call. Only the test's innermost item scope is read: Rust modules do not
/// inherit their parent module's items, so production declarations outside
/// that scope are not evidence that the trait is in scope. A mention of the
/// trait, any wildcard use, an item/statement macro anywhere in the indexed
/// package that may splice an import or re-export, a package rename of the
/// trait, or an unplaceable local use leaf keeps the answer unknown.
fn factory_trait_definitely_not_in_scope(
    index: &RustIndex,
    test: &TestSummary,
    trait_leaf: &str,
) -> bool {
    let Ok(Some(function)) = parent_tuple_import::test_function_node(index, test) else {
        return false;
    };
    let Some(home) = enclosing_item_container(function.syntax()) else {
        return false;
    };
    let Some(_facts) = index.files().get(&test.file) else {
        return false;
    };
    if package_use_may_rename_trait(index, trait_leaf)
        || index
            .files()
            .values()
            .any(|facts| super::macro_item_names::macro_may_splice_items(&facts.source))
    {
        return false;
    }
    let scope_text = mask_comments_and_strings(&home.text().to_string());
    if text_mentions_identifier(&scope_text, unraw_identifier(trait_leaf)) {
        return false;
    }
    let crate_root_in_this_file = normalize_path(&test.file).ends_with("src/lib.rs");
    if scope_has_unplaceable_local_use(
        &home,
        &scope_text,
        crate_root_in_this_file,
        index.root_library_name.as_deref(),
    ) {
        return false;
    }
    !home
        .descendants()
        .filter_map(ast::UseTree::cast)
        .any(|tree| tree.star_token().is_some())
}

/// Whether the trait named `trait_leaf` is established in scope at the test's
/// call. Established means: the test function's own top-level statements, or
/// an item list around the function, declare the trait or hold a `use` whose
/// path resolves, through inline modules of this same file, to the item list
/// that declares it. `use super::*;` is followed one item list up.
///
/// The read fails closed by rule. Any `cfg` or `cfg_attr` on the `use`, on a
/// module in the resolved path or on the trait declaration leaves the trait
/// unestablished. So does any other binding of the trait's name in a scope
/// that is read: a declared item of that name, or a `use` whose bound name
/// (its `as` name, else its last segment) is the name and which did not
/// resolve to the trait. A `use` in a nested block, a path into another
/// crate and any other glob are not read; a second glob beside
/// `use super::*;` refuses the pass to the parent. One path leaves the test's
/// file: an integration test of the root package that names its own library
/// by crate name is read through [`OwnLibrary::path_names_trait`].
fn factory_trait_in_scope(index: &RustIndex, test: &TestSummary, trait_leaf: &str) -> bool {
    if file_imports_name_from_external_crate(index, &test.file, trait_leaf) {
        return false;
    }
    let Ok(Some(function)) = parent_tuple_import::test_function_node(index, test) else {
        return false;
    };
    let Some(home) = enclosing_item_container(function.syntax()) else {
        return false;
    };
    // An integration test of the root package names that package's library
    // by its crate name; a path through it is read from the library root.
    let own = index
        .root_library_name
        .as_deref()
        .filter(|krate| root_library_name_is_unshadowed(index, test, krate))
        .map(|krate| OwnLibrary { index, krate });
    let own = own.as_ref();
    // A `use` among the function's top-level statements covers the whole
    // body; one in a nested block covers only that block.
    if let Some(statements) = function.body().and_then(|body| body.stmt_list()) {
        match trait_scope_reading(statements.syntax(), &home, &test.file, trait_leaf, own) {
            TraitScope::Established => return true,
            TraitScope::Refused => return false,
            TraitScope::Open { .. } => {}
        }
    }
    let mut scope = Some(home);
    while let Some(node) = scope {
        match trait_scope_reading(&node, &node, &test.file, trait_leaf, own) {
            TraitScope::Established => return true,
            TraitScope::Refused | TraitScope::Open { parent_glob: false } => return false,
            TraitScope::Open { parent_glob: true } => scope = parent_item_container(&node),
        }
    }
    false
}

/// What one scope says about the trait's name.
enum TraitScope {
    /// The scope declares the trait or imports it, and binds the name no
    /// other way.
    Established,
    /// The scope binds the name to something that is not established as the
    /// trait, or under a `cfg`.
    Refused,
    /// The scope does not bind the name; `parent_glob` is whether an ungated
    /// `use super::*;` passes the parent's names through.
    Open { parent_glob: bool },
}

/// Whether `node` carries a `cfg` or `cfg_attr` attribute.
pub(in crate::analysis::classify) fn has_cfg_attribute(node: &SyntaxNode) -> bool {
    ast::AnyHasAttrs::cast(node.clone()).is_some_and(|owner| {
        ast::HasAttrs::attrs(&owner).any(|attr| {
            let text: String = attr
                .syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect();
            text.starts_with("#[cfg(") || text.starts_with("#[cfg_attr(")
        })
    })
}

/// Read the items directly in `scope` (an item list, a source file or a
/// function's statement list). `container` is the item list paths written
/// there are relative to.
fn trait_scope_reading(
    scope: &SyntaxNode,
    container: &SyntaxNode,
    file: &Path,
    trait_leaf: &str,
    own: Option<&OwnLibrary<'_>>,
) -> TraitScope {
    let is_leaf = |text: &str| text.trim_start_matches("r#") == trait_leaf.trim_start_matches("r#");
    let mut established = false;
    let mut bound_otherwise = false;
    let mut parent_glob = false;
    let mut other_glob = false;
    for child in scope.children() {
        let gated = has_cfg_attribute(&child);
        let Some(item) = ast::Use::cast(child.clone()) else {
            // A declared item: its name is its direct `Name` child.
            if child
                .children()
                .find_map(ast::Name::cast)
                .is_some_and(|name| is_leaf(name.text()))
            {
                if ast::Trait::can_cast(child.kind()) && !gated {
                    established = true;
                } else {
                    bound_otherwise = true;
                }
            }
            continue;
        };
        let compact: String = item
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        if compact.ends_with("usesuper::*;") {
            if gated || !compact.starts_with("use") {
                bound_otherwise = true;
            } else {
                parent_glob = true;
            }
            continue;
        }
        other_glob |= item
            .syntax()
            .descendants()
            .filter_map(ast::UseTree::cast)
            .any(|tree| tree.star_token().is_some());
        for tree in item
            .syntax()
            .descendants()
            .filter_map(ast::UseTree::cast)
            .filter(|tree| tree.use_tree_list().is_none() && tree.star_token().is_none())
        {
            let Some(segments) = use_tree_segments(&tree) else {
                bound_otherwise = true;
                continue;
            };
            let Some((last, modules)) = segments.split_last() else {
                continue;
            };
            let names_trait = is_leaf(last)
                && (resolve_inline_module_path(container, modules, file)
                    .is_some_and(|target| container_declares_ungated_trait(&target, trait_leaf))
                    || own.is_some_and(|own| own.path_names_trait(modules, trait_leaf)));
            // `as _` binds no name; any other rename binds its own.
            let bound = match tree.rename() {
                Some(rename) => rename.name().map(|name| name.text().to_string()),
                None => Some(last.clone()),
            };
            if names_trait && !gated {
                established = true;
            } else if names_trait || bound.as_deref().is_some_and(is_leaf) {
                bound_otherwise = true;
            }
        }
    }
    if bound_otherwise {
        TraitScope::Refused
    } else if established {
        TraitScope::Established
    } else if parent_glob && other_glob {
        // Another glob in the scope may bind the name to a different item,
        // and then neither glob supplies it: the parent's trait is not
        // established through this scope.
        TraitScope::Refused
    } else {
        TraitScope::Open { parent_glob }
    }
}

/// The root package's library, as an integration test of that package names
/// it: `krate` is its crate name, established unshadowed in the test file.
struct OwnLibrary<'a> {
    index: &'a RustIndex,
    krate: &'a str,
}

impl OwnLibrary<'_> {
    /// Whether `krate::modules..::trait_leaf` names a trait the library
    /// declares, or re-exports with a plain `pub use`, under no `cfg`.
    fn path_names_trait(&self, modules: &[String], trait_leaf: &str) -> bool {
        let Some((first, rest)) = modules.split_first() else {
            return false;
        };
        first.trim_start_matches("r#") == self.krate
            && library_root(self.index).is_some_and(|(file, root)| {
                library_path_names_trait(self.index, file, root, rest, trait_leaf, 0)
            })
    }
}

/// The root package's library root file and its syntax root.
fn library_root(index: &RustIndex) -> Option<(std::path::PathBuf, SyntaxNode)> {
    let file = Path::new("src/lib.rs");
    let tree = index.source_syntax.get(index, file)?.tree()?;
    Some((file.to_path_buf(), tree.syntax().clone()))
}

/// How many `pub use` hops [`library_path_names_trait`] follows.
const LIBRARY_REEXPORT_HOPS: usize = 4;

/// Whether `modules..::trait_leaf`, read from the item list `container` of
/// library file `file`, names a trait. Each module is an inline `mod` or a
/// `mod name;` of a file's top level whose one module file is indexed, under
/// no `cfg` and no `path` attribute. The last item list must declare the
/// trait under no `cfg`, or bind the name exactly once, by an ungated plain
/// `pub use` that keeps the name, whose own path is read the same way.
/// Anything else is `false`: a glob, a rename, another item of the name, a
/// restricted visibility, `super`, an unindexed module file.
fn library_path_names_trait(
    index: &RustIndex,
    file: std::path::PathBuf,
    container: SyntaxNode,
    modules: &[String],
    trait_leaf: &str,
    hops: usize,
) -> bool {
    let (mut file, mut container) = (file, container);
    for segment in modules {
        let Some(next) = library_child_module(index, &file, &container, segment) else {
            return false;
        };
        (file, container) = next;
    }
    if container_declares_ungated_trait(&container, trait_leaf) {
        return true;
    }
    let is_leaf = |text: &str| text.trim_start_matches("r#") == trait_leaf.trim_start_matches("r#");
    let mut reexport: Option<Vec<String>> = None;
    for child in container.children() {
        let Some(item) = ast::Use::cast(child.clone()) else {
            if child
                .children()
                .find_map(ast::Name::cast)
                .is_some_and(|name| is_leaf(name.text()))
            {
                return false;
            }
            continue;
        };
        for tree in item
            .syntax()
            .descendants()
            .filter_map(ast::UseTree::cast)
            .filter(|tree| tree.use_tree_list().is_none() && tree.star_token().is_none())
        {
            let Some(segments) = use_tree_segments(&tree) else {
                return false;
            };
            let Some(last) = segments.last() else {
                continue;
            };
            let bound = match tree.rename() {
                Some(rename) => rename.name().map(|name| name.text().to_string()),
                None => Some(last.clone()),
            };
            if !bound.as_deref().is_some_and(is_leaf) {
                continue;
            }
            let plain_pub = ast::HasVisibility::visibility(&item)
                .is_some_and(|visibility| visibility.syntax().text() == "pub");
            if tree.rename().is_some()
                || !plain_pub
                || has_cfg_attribute(&child)
                || reexport.is_some()
            {
                return false;
            }
            reexport = Some(segments);
        }
    }
    let Some(segments) = reexport else {
        return false;
    };
    let Some((_, path)) = segments.split_last() else {
        return false;
    };
    if hops >= LIBRARY_REEXPORT_HOPS {
        return false;
    }
    match path.split_first() {
        None => false,
        Some((first, rest)) if first == "crate" => {
            library_root(index).is_some_and(|(file, root)| {
                library_path_names_trait(index, file, root, rest, trait_leaf, hops + 1)
            })
        }
        Some((first, _)) if first == "super" => false,
        Some((first, rest)) if first == "self" => {
            library_path_names_trait(index, file, container, rest, trait_leaf, hops + 1)
        }
        Some(_) => library_path_names_trait(index, file, container, path, trait_leaf, hops + 1),
    }
}

/// The item list of the module `segment` declared directly in `container`
/// of library file `file`, with the file that holds it.
fn library_child_module(
    index: &RustIndex,
    file: &Path,
    container: &SyntaxNode,
    segment: &str,
) -> Option<(std::path::PathBuf, SyntaxNode)> {
    let mut named = container
        .children()
        .filter_map(ast::Module::cast)
        .filter(|module| {
            module.name().is_some_and(|name| {
                name.text().trim_start_matches("r#") == segment.trim_start_matches("r#")
            })
        });
    let (Some(module), None) = (named.next(), named.next()) else {
        return None;
    };
    // Any attribute that can remove or remap the module is not followed;
    // documentation that merely mentions `path` does neither.
    if ast::HasAttrs::attrs(&module).any(|attr| {
        let Some(path) = attr.path() else {
            return true;
        };
        matches!(
            path.syntax().text().to_string().as_str(),
            "cfg" | "cfg_attr" | "path"
        )
    }) {
        return None;
    }
    if let Some(items) = module.item_list() {
        return Some((file.to_path_buf(), items.syntax().clone()));
    }
    // `mod name;` is read only at a file's top level. Its module file sits
    // beside the crate root or a `mod.rs`; any other file, including a nested
    // module itself named `lib` or `main`, has its children under its stem.
    if !ast::SourceFile::can_cast(container.kind()) {
        return None;
    }
    let parent = file.parent()?;
    let stem = file.file_stem()?.to_str()?;
    let crate_root = matches!(stem, "lib" | "main")
        && (file.ends_with("src/lib.rs") || file.ends_with("src/main.rs"));
    let directory = if crate_root || stem == "mod" {
        parent.to_path_buf()
    } else {
        parent.join(stem)
    };
    let name = segment.trim_start_matches("r#");
    let candidates = [
        directory.join(format!("{name}.rs")),
        directory.join(name).join("mod.rs"),
    ];
    let mut indexed = candidates
        .into_iter()
        .filter(|candidate| index.files().get(candidate).is_some());
    let (Some(module_file), None) = (indexed.next(), indexed.next()) else {
        return None;
    };
    let tree = index.source_syntax.get(index, &module_file)?.tree()?;
    Some((module_file, tree.syntax().clone()))
}

/// The item list or source file that holds `node`.
fn enclosing_item_container(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.ancestors().skip(1).find(|ancestor| {
        ast::ItemList::can_cast(ancestor.kind()) || ast::SourceFile::can_cast(ancestor.kind())
    })
}

/// The item list or source file one module up from `container`; `None` at
/// the file root, whose parent is another file.
fn parent_item_container(container: &SyntaxNode) -> Option<SyntaxNode> {
    if ast::SourceFile::can_cast(container.kind()) {
        return None;
    }
    enclosing_item_container(&container.parent()?)
}

/// Whether `container` directly declares `trait trait_leaf` under no `cfg`.
fn container_declares_ungated_trait(container: &SyntaxNode, trait_leaf: &str) -> bool {
    container
        .children()
        .filter_map(ast::Trait::cast)
        .any(|declared| {
            !has_cfg_attribute(declared.syntax())
                && declared.name().is_some_and(|name| {
                    name.text().trim_start_matches("r#") == trait_leaf.trim_start_matches("r#")
                })
        })
}

/// The path segments a leaf use tree names, with the prefix of every
/// enclosing `{..}` list, outermost first. A brace-only group contributes no
/// prefix; `None` means a leaf or path-bearing group itself is unreadable.
/// A path from the extern prelude keeps its leading `::` on the first segment,
/// also when the marker sits on the group (`use ::{std::io::Write};`), so it is
/// never read as a local module.
fn use_tree_segments(tree: &ast::UseTree) -> Option<Vec<String>> {
    let mut trees: Vec<ast::UseTree> = tree
        .syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .collect();
    trees.reverse();
    let mut segments = Vec::new();
    let mut absolute_group = false;
    for part in trees {
        if let Some(path) = part.path() {
            segments.extend(
                path.segments()
                    .map(|segment| segment.syntax().text().to_string()),
            );
        } else if part.use_tree_list().is_none() {
            return None;
        } else {
            absolute_group |= segments.is_empty() && part.coloncolon_token().is_some();
        }
    }
    if absolute_group && let Some(first) = segments.first_mut() {
        first.insert_str(0, "::");
    }
    Some(segments)
}

/// The item list `modules` names from `start`, read only through `self`,
/// `super`, inline `mod name { .. }` items under no `cfg` and, in a crate
/// root file, `crate`. A bare one-segment import, an out-of-line module and
/// a name that is not a module here are `None`.
fn resolve_inline_module_path(
    start: &SyntaxNode,
    modules: &[String],
    file: &Path,
) -> Option<SyntaxNode> {
    let (first, rest) = modules.split_first()?;
    let mut current = start.clone();
    let rest = match first.as_str() {
        "crate" => {
            if !(file.ends_with("src/lib.rs") || file.ends_with("src/main.rs")) {
                return None;
            }
            current = start.ancestors().last()?;
            rest
        }
        "self" => rest,
        _ => modules,
    };
    for segment in rest {
        current = if segment == "super" {
            parent_item_container(&current)?
        } else {
            let module = current
                .children()
                .filter_map(ast::Module::cast)
                .find(|module| {
                    module.name().is_some_and(|name| {
                        name.text().trim_start_matches("r#") == segment.trim_start_matches("r#")
                    })
                })?;
            // A conditionally compiled module is not a path this read
            // follows.
            if has_cfg_attribute(module.syntax()) {
                return None;
            }
            module.item_list()?.syntax().clone()
        };
    }
    Some(current)
}

/// Whether a `use` imports `name` or a glob, which may shadow a same-spelled
/// declaration; imports are never resolved here.
fn use_item_binds(item: &ast::Use, name: &str) -> bool {
    let bare = |text: String| text.trim_start_matches("r#") == name;
    item.syntax().descendants().any(|node| {
        ast::UseTree::cast(node.clone()).is_some_and(|tree| tree.star_token().is_some())
            || ast::NameRef::cast(node.clone()).is_some_and(|bound| bare(bound.text().to_string()))
            || ast::Name::cast(node).is_some_and(|bound| bare(bound.text().to_string()))
    })
}

/// Asks the shared `factory` probe, the way [`root_rebinding::ANNOTATION_REQUEST`]
/// does, whether a `use super::*;` in the test body can leave the name given
/// as the probe's name argument meaning what it means without it
/// ([`body_parent_glob_adds_nothing`]). A real type spelling never starts
/// with `(`.
const BODY_PARENT_GLOB_REQUEST: &str = "(body-parent-glob";

/// [`BODY_PARENT_GLOB_REQUEST`] for a name called as a function (a factory
/// head), which the parent may declare as a `fn`.
const BODY_PARENT_GLOB_VALUE_REQUEST: &str = "(body-parent-glob-value";

/// Whether `item` is exactly `use super::*;`, with no attribute (a `cfg` on
/// it would make what it binds depend on the build) and no other leaf.
fn is_plain_parent_glob(item: &ast::Use) -> bool {
    // The tree's own text: a comment above the import belongs to the item.
    ast::HasAttrs::attrs(item).next().is_none()
        && ast::HasVisibility::visibility(item).is_none()
        && item.use_tree().is_some_and(|tree| {
            let compact: String = tree
                .syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect();
            compact == "super::*"
        })
}

/// Whether a `use super::*;` inside `test`'s body reads like the same import
/// written in the test's module, as far as `name` goes. A block's glob
/// shadows the module's own items and imports, so it does only when neither
/// the module nor any other `use` in the body binds `name` as something else
/// than the parent's (`use super::Name;`), and the parent is in view: the test
/// sits in an inline module whose parent declares the type `name` itself under
/// no `cfg`. Another glob in the test module, an item of the name or an
/// unread macro call in the body, a parent that only imports the name, a test
/// module that is its own file, or an unplaced test function keeps the answer
/// no.
fn body_parent_glob_adds_nothing(
    index: &RustIndex,
    test: &TestSummary,
    name: &str,
    (owner, impl_type): (Option<&FunctionSummary>, &str),
    called: bool,
) -> bool {
    // The probed method must sit in this file, or a same-named type beside
    // the test would take the credit of an owner declared elsewhere.
    let Some(owner) = owner.filter(|owner| owner.file == test.file) else {
        return false;
    };
    let Ok(Some(function)) = parent_tuple_import::test_function_node(index, test) else {
        return false;
    };
    let Some(home) = enclosing_item_container(function.syntax()) else {
        return false;
    };
    if !ast::ItemList::can_cast(home.kind()) {
        return false;
    }
    let Some(parent) = parent_item_container(&home) else {
        return false;
    };
    let name = name.trim_start_matches("r#");
    let declares = |child: &SyntaxNode| {
        child
            .children()
            .find_map(ast::Name::cast)
            .is_some_and(|bound| bound.text().trim_start_matches("r#") == name)
    };
    // The one declaration the parent glob can hand over as the owner's type:
    // a struct, enum or union under no `cfg`. A function, const, static or
    // macro of the name lives in another namespace and leaves the type to
    // the parent's own imports.
    let gated = |child: &SyntaxNode| {
        ast::AnyHasAttrs::cast(child.clone()).is_some_and(|item| {
            ast::HasAttrs::attrs(&item).any(|attr| {
                let text: String = attr
                    .syntax()
                    .text()
                    .to_string()
                    .split_whitespace()
                    .collect();
                text.starts_with("#[cfg(")
            })
        })
    };
    // A called name (a factory head) is read in the value namespace: the
    // parent's own `fn`, or a tuple struct, whose constructor it is. A record
    // struct leaves the call to a same-named constant.
    let declares_type = |child: &SyntaxNode| {
        let fits = if called {
            ast::Fn::can_cast(child.kind())
                || (ast::Struct::can_cast(child.kind())
                    && child
                        .children()
                        .any(|part| ast::TupleFieldList::can_cast(part.kind())))
        } else {
            ast::Struct::can_cast(child.kind())
                || ast::Enum::can_cast(child.kind())
                || ast::Union::can_cast(child.kind())
        };
        fits && !gated(child) && declares(child)
    };
    // The parent must also hold the inherent `impl` the probed method is in,
    // so the type it declares is the owner's and not a namesake.
    let Some(root) = function.syntax().ancestors().last() else {
        return false;
    };
    let source = root.text().to_string();
    let line_of = |offset: ra_ap_syntax::TextSize| {
        source
            .get(..usize::from(offset))
            .map(|before| before.matches('\n').count() + 1)
    };
    let parent_holds_owner = parent.children().filter_map(ast::Impl::cast).any(|block| {
        let range = block.syntax().text_range();
        // `impl real::Name` is another type than the parent's `Name`.
        let bare_owner = block.self_ty().is_some_and(|ty| {
            let text = ty.syntax().text().to_string();
            text.split('<')
                .next()
                .unwrap_or(&text)
                .trim()
                .trim_start_matches("r#")
                == impl_type.trim_start_matches("r#")
        });
        bare_owner
            && block.trait_().is_none()
            && !gated(block.syntax())
            && line_of(range.start())
                .zip(line_of(range.end()))
                .is_some_and(|(start, end)| start <= owner.start_line && owner.start_line <= end)
    });
    let binds_otherwise = |item: &ast::Use| {
        let imports = super::reveal::flattened_use_paths(&item.syntax().text().to_string());
        // An import the reader cannot split (`use{a::Name};`) may bind anything.
        imports.is_empty()
            || imports.iter().any(|import| {
                let mut segments: Vec<&str> = import
                    .path
                    .split("::")
                    .map(|segment| segment.trim().trim_start_matches("r#"))
                    .collect();
                if segments.last() == Some(&"self") {
                    segments.pop();
                }
                let Some(last) = segments.last().copied() else {
                    return true;
                };
                if last == "*" {
                    return true;
                }
                let alias = import
                    .alias
                    .as_deref()
                    .map(|alias| alias.trim_start_matches("r#"));
                alias.unwrap_or(last) == name && (alias.is_some() || segments != ["super", name])
            })
    };
    // A macro call or an `extern crate` in item position may declare or
    // import the name unseen.
    let module_is_quiet = home.children().all(|child| {
        if let Some(item) = ast::Use::cast(child.clone()) {
            is_plain_parent_glob(&item) || !binds_otherwise(&item)
        } else {
            !declares(&child)
                && !ast::MacroCall::can_cast(child.kind())
                && !ast::ExternCrate::can_cast(child.kind())
        }
    });
    // The parent must declare the type itself: its declaration wins over its
    // globs and cannot stand beside an import of the name. A parent that only
    // imports the name (`use super::Name;` there reaches the grandparent), or
    // leaves it to the prelude, is not read.
    let parent_declares_type = parent.children().any(|child| declares_type(&child));
    // In the body, any item of the name (a mock `struct Name`), any other
    // import that may bind it, and any macro call that is not a plain std
    // assertion or printing macro (it may expand to either) shadow the glob.
    let body_is_quiet = function.syntax().descendants().all(|node| {
        if let Some(item) = ast::Use::cast(node.clone()) {
            is_plain_parent_glob(&item) || !binds_otherwise(&item)
        } else if let Some(call) = ast::MacroCall::cast(node.clone()) {
            call.path().is_some_and(|path| {
                let text: String = path
                    .syntax()
                    .text()
                    .to_string()
                    .split_whitespace()
                    .collect();
                // A bare name, or `std`/`core` themselves, can be local when
                // this file declares or imports that name; `::std` cannot.
                let (absolute, text) = match text.strip_prefix("::") {
                    Some(rest) => (true, rest),
                    None => (false, text.as_str()),
                };
                match text.split_once("::") {
                    Some((root_crate @ ("std" | "core"), leaf)) => {
                        BODY_PLAIN_MACROS.contains(&leaf)
                            && (absolute || !file_rebinds_macro(&root, root_crate))
                    }
                    Some(_) => false,
                    None => BODY_PLAIN_MACROS.contains(&text) && !file_rebinds_macro(&root, text),
                }
            })
        } else if ast::Item::can_cast(node.kind()) {
            !declares(&node)
        } else {
            true
        }
    });
    module_is_quiet && parent_declares_type && parent_holds_owner && body_is_quiet
}

/// Whether the file under `root` gives `name` a meaning of its own: any
/// declaration or alias of that name (a `macro_rules!`, a module, a rename),
/// or an import that may bind it. An unaliased import of the same leaf from
/// another crate (`use pretty_assertions::assert_eq;`) is the one import
/// passed over: its root must be no `crate`/`self`/`super` and no name this
/// file declares.
fn file_rebinds_macro(root: &SyntaxNode, name: &str) -> bool {
    // Any name at all, for a module or crate spelling (`std`, an import's
    // root); for the macro itself only a `macro_rules!` or a rename, since a
    // local, field or function of the name (`let vec = vec![..];`) is no macro.
    let declared = |wanted: &str, any_item: bool| {
        root.descendants().filter_map(ast::Name::cast).any(|bound| {
            bound.text().trim_start_matches("r#") == wanted
                && (any_item
                    || bound.syntax().parent().is_some_and(|holder| {
                        ast::MacroRules::can_cast(holder.kind())
                            || ast::Rename::can_cast(holder.kind())
                    }))
        })
    };
    declared(name, matches!(name, "std" | "core"))
        || root.descendants().filter_map(ast::Use::cast).any(|item| {
            let imports = super::reveal::flattened_use_paths(&item.syntax().text().to_string());
            imports.is_empty()
                || imports.iter().any(|import| {
                    let segments: Vec<&str> = import
                        .path
                        .split("::")
                        .map(|segment| segment.trim().trim_start_matches("r#"))
                        .filter(|segment| !segment.is_empty())
                        .collect();
                    let leaf = segments.last().copied().unwrap_or("*");
                    // A glob cannot stand in for a std macro: the bare
                    // call would be ambiguous and not compile.
                    if leaf == "*" {
                        return false;
                    }
                    let alias = import
                        .alias
                        .as_deref()
                        .map(|alias| alias.trim_start_matches("r#"));
                    if alias.unwrap_or(leaf) != name {
                        return false;
                    }
                    let foreign = segments.len() >= 2
                        && segments.first().is_some_and(|first| {
                            !matches!(*first, "crate" | "self" | "super") && !declared(first, true)
                        });
                    alias.is_some() || !foreign
                })
        })
}

/// Std macros that expand to no item and no import, so a test body may use
/// them beside a `use super::*;` that [`body_parent_glob_adds_nothing`] reads.
const BODY_PLAIN_MACROS: [&str; 20] = [
    "write",
    "writeln",
    "todo",
    "unimplemented",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "matches",
    "println",
    "eprintln",
    "print",
    "eprint",
    "dbg",
    "format",
    "vec",
    "panic",
    "unreachable",
];

/// Like [`use_item_binds`], but ignores `use self::*` / `use super::*` that
/// only reach the immediate parent module (#8917 free-fixture rebind), and a
/// `use super::Name;` that names the file root's tuple struct (#18914), and a
/// `use` that binds the workspace's only tuple-struct constructor (#21219).
fn use_item_rebinds_free_function_head(
    item: &ast::Use,
    name: &str,
    index: Option<&RustIndex>,
) -> bool {
    if !use_item_binds(item, name) {
        return false;
    }
    let compact: String = item
        .syntax()
        .text()
        .to_string()
        .split_whitespace()
        .collect();
    !matches!(compact.as_str(), "useself::*;" | "usesuper::*;")
        && !parent_tuple_import::import_may_bind_unique_tuple_constructor(item, name, index)
}

/// Whether the function enclosing `call` binds `name` by pattern or `use`, so
/// a free-function spelling there may be a local closure or import instead.
fn enclosing_fn_binds(call: &SyntaxNode, name: &str, factory: &dyn Fn(&str, &str) -> bool) -> bool {
    call.ancestors()
        .find_map(ast::Fn::cast)
        .is_none_or(|function| {
            let syntax = function.syntax();
            syntax
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .any(|pattern| {
                    pattern.name().is_some_and(|bound| {
                        bound.text().trim_start_matches("r#") == name.trim_start_matches("r#")
                    })
                })
                || syntax.descendants().filter_map(ast::Use::cast).any(|item| {
                    !(is_plain_parent_glob(&item) && factory(BODY_PARENT_GLOB_VALUE_REQUEST, name))
                        && use_item_binds(&item, name)
                })
        })
}

/// Whether the enclosing function declares a type alias spelled `ty`.
fn enclosing_fn_rebinds_type_name(call: &SyntaxNode, ty: &str) -> bool {
    call.ancestors()
        .find_map(ast::Fn::cast)
        .is_some_and(|function| {
            function
                .syntax()
                .descendants()
                .filter_map(ast::TypeAlias::cast)
                .any(|alias| alias.name().is_some_and(|name| name.text() == ty))
        })
}

/// Whether the test's enclosing module (in the indexed file) imports `name`
/// or a glob that may rebind a crate-root free function of the same name.
pub(super) fn test_module_rebinds_free_function(
    index: &RustIndex,
    test: &TestSummary,
    name: &str,
) -> bool {
    // #17874: the file root's own imports, which no inline `mod` holds.
    if root_rebinding::file_root_rebinds_free_function(index, &test.file, name) {
        return true;
    }
    match parent_tuple_import::test_function_node(index, test) {
        Err(()) => true,
        Ok(None) => false,
        Ok(Some(function)) => enclosing_module_binds(function.syntax(), name, Some(index)),
    }
}

/// Whether a parent module item list imports or globs `name` before the call
/// is resolved, so a crate-root free function of the same name may not run.
/// [`use_item_rebinds_free_function_head`] fails closed on a missing index only
/// when a `use` item actually binds `name`.
fn enclosing_module_binds(call: &SyntaxNode, name: &str, index: Option<&RustIndex>) -> bool {
    let Some(function) = call.ancestors().find_map(ast::Fn::cast) else {
        return false;
    };
    function.syntax().ancestors().skip(1).any(|ancestor| {
        ast::Module::cast(ancestor).is_some_and(|module| {
            module.item_list().is_some_and(|list| {
                list.syntax().children().any(|node| {
                    ast::Use::cast(node)
                        .is_some_and(|item| use_item_rebinds_free_function_head(&item, name, index))
                })
            })
        })
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "the receiver authority is passed through the existing resolver without a wider parameter-object refactor"
)]
fn visible_receiver_binding_names_type(
    name: &str,
    call: &SyntaxNode,
    impl_type: &str,
    unit_struct: &dyn Fn(&str) -> bool,
    unit_variant: &dyn Fn(&str) -> bool,
    factory: &dyn Fn(&str, &str) -> bool,
    param_typing: ParamTyping<'_>,
    method_return: Option<MethodReturnReceiver<'_>>,
    receiver_index: Option<&RustIndex>,
) -> bool {
    let (owner_unrebound, callback_typed, _) = param_typing;
    for ancestor in call.ancestors().skip(1) {
        // #17528: a closure binds only its own parameters. When none spells
        // the receiver, the receiver is a captured binding visible around the
        // closure (`let m = ..; let check = || m.is_event();`), so the walk
        // continues outward, as a call outside any closure would. A parameter
        // that does spell it is typed only by a plain annotation, read as an
        // enclosing fn's parameter is (`|m: &Meta| m.is_event()`); an
        // unannotated one only by the bound of the callee the closure is
        // passed to (`callback_closure`); a destructured one still refuses.
        if let Some(closure) = ast::ClosureExpr::cast(ancestor.clone()) {
            let Some(params) = closure.param_list() else {
                return false;
            };
            let mut binding = params.params().filter(|param| {
                param.pat().is_none_or(|pattern| {
                    pattern.syntax().descendants().any(|node| {
                        ast::MacroPat::can_cast(node.kind())
                            || ast::MacroCall::can_cast(node.kind())
                    }) || ident_pat_binds_name(Some(pattern), name)
                })
            });
            match (binding.next(), binding.next()) {
                (None, _) => continue,
                (Some(param), None) => {
                    return (owner_unrebound() && param_names_type(&param, name, impl_type))
                        || params
                            .params()
                            .position(|candidate| candidate.syntax() == param.syntax())
                            .is_some_and(|position| callback_typed(&closure, position));
                }
                _ => return false,
            }
        }
        // A match arm may bind the receiver. This small admission does not
        // infer its type, and never borrows an outer same-spelled binding.
        if ast::MatchArm::can_cast(ancestor.kind()) {
            return false;
        }
        // #6485: a `for` loop binds only its own pattern. When that pattern
        // does not spell the receiver, the receiver is the binding visible
        // around the loop (`let mut stats = ..; for _ in 0..n {
        // stats.record() }`), so the walk continues outward. A pattern that
        // does spell it may bind any type and still refuses, and so does a
        // pattern holding a macro (`for bind!(stats) in ..`), whose expansion
        // may bind any name.
        if let Some(for_loop) = ast::ForExpr::cast(ancestor.clone())
            && for_loop.pat().is_none_or(|pattern| {
                pattern.syntax().descendants().any(|node| {
                    ast::MacroPat::can_cast(node.kind()) || ast::MacroCall::can_cast(node.kind())
                }) || ident_pat_binds_name(Some(pattern), name)
            })
        {
            return false;
        }
        if let Some(condition) = ast::IfExpr::cast(ancestor.clone())
            .and_then(|node| node.condition())
            .or_else(|| ast::WhileExpr::cast(ancestor.clone()).and_then(|node| node.condition()))
            && condition
                .syntax()
                .descendants()
                .filter_map(ast::LetExpr::cast)
                .any(|binding| {
                    binding.pat().is_some_and(|pattern| {
                        pattern
                            .syntax()
                            .descendants()
                            .filter_map(ast::IdentPat::cast)
                            .any(|pattern| {
                                pattern.name().is_some_and(|bound| {
                                    bound.text().trim_start_matches("r#")
                                        == name.trim_start_matches("r#")
                                })
                            })
                    })
                })
        {
            return false;
        }
        if let Some(list) = ast::StmtList::cast(ancestor.clone()) {
            // A `let` of this block is the receiver whatever the parent glob
            // supplies; the glob can still respell the owner's type name, so
            // it is passed over only when it cannot (`use super::*;` in a
            // test body, the shape `ripr agent stub` writes).
            // A `let` of the name under an attribute (`#[cfg(windows)]`) may
            // not be the one that compiles, so it leaves the glob unread.
            let lets_here: Vec<ast::LetStmt> = list
                .syntax()
                .children()
                .filter_map(ast::LetStmt::cast)
                .filter(|binding| binding.syntax().text_range().end() <= call.text_range().start())
                .filter(|binding| {
                    binding.pat().is_some_and(|pattern| {
                        pattern
                            .syntax()
                            .descendants()
                            .filter_map(ast::IdentPat::cast)
                            .filter_map(|pattern| pattern.name())
                            .any(|bound| bound.text().trim_start_matches("r#") == name)
                    })
                })
                .collect();
            let let_bound_here = !lets_here.is_empty()
                && lets_here
                    .iter()
                    .all(|binding| ast::HasAttrs::attrs(binding).next().is_none());
            // Scope-wide items can shadow an outer value even when their
            // declaration follows the call. Imports/globs remain unresolved.
            if list.syntax().children().any(|node| {
                ast::Item::can_cast(node.kind())
                    && ast::AnyHasName::cast(node.clone())
                        .and_then(|item| item.name())
                        .is_some_and(|bound| bound.text().trim_start_matches("r#") == name)
                    || ast::Use::cast(node).is_some_and(|item| {
                        !(let_bound_here
                            && is_plain_parent_glob(&item)
                            && factory(BODY_PARENT_GLOB_REQUEST, impl_type))
                            && use_item_binds(&item, name)
                    })
            }) {
                return false;
            }
            let binding = list
                .syntax()
                .children()
                .filter_map(ast::LetStmt::cast)
                .filter(|binding| binding.syntax().text_range().end() <= call.text_range().start())
                .filter(|binding| {
                    binding.pat().is_some_and(|pattern| {
                        pattern
                            .syntax()
                            .descendants()
                            .filter_map(ast::IdentPat::cast)
                            .any(|pattern| {
                                pattern.name().is_some_and(|bound| {
                                    bound.text().trim_start_matches("r#")
                                        == name.trim_start_matches("r#")
                                })
                            })
                    })
                })
                .last();
            if let Some(binding) = binding {
                // #17397: one element of a flat tuple pattern.
                if let Some(ast::Pat::TuplePat(pattern)) = binding.pat() {
                    return tuple_binding_names_type(
                        &binding,
                        &pattern,
                        name,
                        call,
                        impl_type,
                        factory,
                        receiver_index,
                    );
                }
                let Some(ast::Pat::IdentPat(pattern)) = binding.pat() else {
                    return false;
                };
                if pattern.at_token().is_some() || binding.let_else().is_some() {
                    return false;
                }
                if let Some(annotation) = binding.ty() {
                    let annotation = annotation.syntax().text().to_string();
                    if let Some(path) = crate_qualified_annotation(&annotation) {
                        return path.rsplit("::").next() == Some(impl_type)
                            && factory(path, CRATE_QUALIFIED_ANNOTATION);
                    }
                    return unqualified_annotation_type_name(&annotation).as_deref()
                        == Some(impl_type)
                        && factory(root_rebinding::ANNOTATION_REQUEST, impl_type);
                }
                return binding.initializer().is_some_and(|initializer| {
                    // An assignment cannot change the binding's type.
                    if unwrapped_constructor_names_type(&initializer, call, impl_type, factory) {
                        return true;
                    }
                    if let ast::Expr::MethodCallExpr(method_call) = &initializer
                        && method_return_initializer_names_type(
                            method_call,
                            call,
                            impl_type,
                            unit_struct,
                            unit_variant,
                            factory,
                            param_typing,
                            method_return,
                        )
                    {
                        return true;
                    }
                    let text = mask_comments_and_strings(&initializer.syntax().text().to_string());
                    initializer_is_one_head_expr(&text)
                        && (initializer_names_impl_type(&text, impl_type, &|ty, name| {
                            factory(ty, name)
                                && (ty.is_empty()
                                    || !enclosing_fn_rebinds_type_name(call, impl_type))
                                && (!ty.is_empty()
                                    || (!enclosing_fn_binds(call, name, factory)
                                        && !enclosing_module_binds(call, name, receiver_index)))
                        })
                            // A bare type name is a value only for a verified
                            // unit struct, not a same-spelled constant/import.
                            || (text.trim() == impl_type && unit_struct(impl_type))
                            // #20378: `let e = NAME;` holds the item's value.
                            || (matches!(initializer, ast::Expr::PathExpr(_))
                                && item_names_type(text.trim(), call, factory)))
                });
            }
        }
        if let Some(function) = ast::Fn::cast(ancestor) {
            // #20378: bound by nothing in the function, `NAME` is an item.
            return (owner_unrebound() && fn_param_names_type(&function, name, impl_type))
                || item_names_type(name, call, factory);
        }
    }
    false
}

/// #20378: whether `path`, read in the function around `call`, names a `const`
/// or `static` item whose declared type is the owner's.
fn item_names_type(path: &str, call: &SyntaxNode, factory: &dyn Fn(&str, &str) -> bool) -> bool {
    item_receiver::item_request(call).is_some_and(|request| factory(&request, path))
}

/// Whether `name`, bound by one element of the flat tuple pattern of
/// `binding`, has the owner's type: from the binding's own tuple annotation,
/// or from a bare free-function initializer whose declared return type is a
/// tuple with the owner's type at that position (see [`tuple_receiver`]).
fn tuple_binding_names_type(
    binding: &ast::LetStmt,
    pattern: &ast::TuplePat,
    name: &str,
    call: &SyntaxNode,
    impl_type: &str,
    factory: &dyn Fn(&str, &str) -> bool,
    receiver_index: Option<&RustIndex>,
) -> bool {
    if binding.let_else().is_some() {
        return false;
    }
    let Some((position, arity)) = tuple_receiver::flat_tuple_position(pattern, name) else {
        return false;
    };
    if let Some(annotation) = binding.ty() {
        return tuple_receiver::tuple_type_element(&annotation, position, arity).is_some_and(
            |element| {
                unqualified_annotation_type_name(&element.syntax().text().to_string()).as_deref()
                    == Some(impl_type)
            },
        ) && factory(root_rebinding::ANNOTATION_REQUEST, impl_type);
    }
    let Some(head) = binding
        .initializer()
        .as_ref()
        .and_then(tuple_receiver::bare_call_head)
    else {
        return false;
    };
    !enclosing_fn_binds(call, &head, factory)
        && !enclosing_module_binds(call, &head, receiver_index)
        && factory(
            &tuple_receiver::tuple_element_request(position, arity),
            &head,
        )
}

/// Whether `function` declares a plain parameter `name` whose whole type is
/// the unqualified `impl_type`, optionally behind exactly one `&` or `&mut`
/// (stacked borrows and lifetimes are refused). An rstest fixture is injected through such a parameter, and any enclosing fn's
/// declared parameter type is its nominal type. A qualified path,
/// generic argument list or `impl`/`dyn` type is not the nominal owner.
fn fn_param_names_type(function: &ast::Fn, name: &str, impl_type: &str) -> bool {
    function.param_list().is_some_and(|list| {
        list.params()
            .any(|param| param_names_type(&param, name, impl_type))
    })
}

/// Whether `param`, of a fn or closure, is a plain `name` whose annotated
/// type is the unqualified `impl_type` as [`fn_param_names_type`] reads it.
fn param_names_type(param: &ast::Param, name: &str, impl_type: &str) -> bool {
    let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
        return false;
    };
    if pattern.at_token().is_some() || pattern.name().is_none_or(|bound| bound.text() != name) {
        return false;
    }
    let Some(ty) = param.ty() else {
        return false;
    };
    let text = ty.syntax().text().to_string();
    let text = text.trim();
    let text = text.strip_prefix('&').map_or(text, str::trim_start);
    let text = text.strip_prefix("mut ").unwrap_or(text).trim();
    text == impl_type
}

/// Whether `owner` is declared in `file` inside an `impl` that is a direct item
/// of the file root.
fn owner_impl_is_root_item_of(index: &RustIndex, owner: &FunctionSummary, file: &Path) -> bool {
    if owner.file != file {
        return false;
    }
    let Some(snapshot) = index.source_syntax.get(index, file) else {
        return false;
    };
    // The ranges are read once per file snapshot. Rebuilding them per probe
    // copied the whole file text and recounted its newlines for every `impl`.
    snapshot
        .root_impl_lines()
        .iter()
        .any(|&(start, end)| start <= owner.start_line && owner.start_line <= end)
}

/// Whether `file` has a non-glob `use` whose bound name (its alias, else its
/// last segment) is `name` and whose path is rooted at a crate that is neither
/// `crate`/`self`/`super`, a workspace member, nor a module or type declared in
/// `file` itself.
pub(in crate::analysis::classify) fn file_imports_name_from_external_crate(
    index: &RustIndex,
    file: &Path,
    name: &str,
) -> bool {
    file_imports_name_from_external_crate_but(index, file, name, &[])
}

/// [`file_imports_name_from_external_crate`] with the crate names `known`
/// counted as the workspace's own.
fn file_imports_name_from_external_crate_but(
    index: &RustIndex,
    file: &Path,
    name: &str,
    known: &[String],
) -> bool {
    let Some(tree) = index.source_syntax.get(index, file).and_then(|s| s.tree()) else {
        return false;
    };
    let members = index.workspace_member_crates();
    // With no manifest in the index the workspace's own crate names are
    // unknown, so no root can be called foreign.
    if members.is_empty() {
        return false;
    }
    // A root that names a module or type declared in this file (2018 uniform
    // paths: `mod support; use support::Regex;`) is local, not a crate.
    let local_items: std::collections::BTreeSet<String> = tree
        .syntax()
        .descendants()
        .filter_map(|node| {
            ast::Module::cast(node.clone())
                .and_then(|item| item.name())
                .or_else(|| ast::Adt::cast(node).and_then(|item| item.name()))
        })
        .map(|name| name.text().trim_start_matches("r#").to_string())
        .collect();
    tree.syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .any(|item| {
            let text = item.syntax().text().to_string();
            super::reveal::flattened_use_paths(&text)
                .iter()
                .any(|import| {
                    let last = import.path.rsplit("::").next().unwrap_or("");
                    let bound = import
                        .alias
                        .as_deref()
                        .unwrap_or(last)
                        .trim_start_matches("r#");
                    let root = import
                        .path
                        .trim_start_matches("::")
                        .split("::")
                        .next()
                        .unwrap_or("")
                        .trim_start_matches("r#");
                    last != "*"
                        && bound == name
                        && !matches!(root, "crate" | "self" | "super" | "")
                        && !local_items.contains(root)
                        && !known.iter().any(|known| known == root)
                        && !members
                            .iter()
                            .any(|member| member.replace('-', "_") == root)
                })
        })
}

/// Whether `file` has a `use` that names `ty` or a glob other than `self::*` /
/// `super::*`, or a `type` alias called `ty`: any of which can make a bare
/// `ty` mean a type declared elsewhere.
fn file_rebinds_type(index: &RustIndex, file: &Path, ty: &str) -> bool {
    let Some(tree) = index.source_syntax.get(index, file).and_then(|s| s.tree()) else {
        return true;
    };
    let syntax = tree.syntax();
    let mentions = |node: &SyntaxNode| {
        node.descendants().any(|node| {
            ast::Name::cast(node.clone()).is_some_and(|bound| bound.text() == ty)
                || ast::NameRef::cast(node).is_some_and(|bound| bound.text() == ty)
        })
    };
    for item in syntax.descendants().filter_map(ast::Use::cast) {
        let compact: String = item
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        let glob = item
            .syntax()
            .descendants()
            .filter_map(ast::UseTree::cast)
            .any(|tree| tree.star_token().is_some());
        // `super::*` reaches the file root only from a `mod` declared directly
        // in it; anywhere else `super` is another module that may hold `ty`.
        let reaches_root = match compact.as_str() {
            "useself::*;" => true,
            "usesuper::*;" => item
                .syntax()
                .parent()
                .and_then(|list| list.parent())
                .is_some_and(|module| {
                    ast::Module::can_cast(module.kind())
                        && module
                            .parent()
                            .is_some_and(|parent| ast::SourceFile::can_cast(parent.kind()))
                }),
            _ => false,
        };
        if mentions(item.syntax()) || (glob && !reaches_root) {
            return true;
        }
    }
    // A local alias, trait or module spelled `ty`, or a type declared away
    // from the root or twice, can stand for a different type than the owner.
    let at_root = |node: &SyntaxNode| {
        node.parent()
            .is_some_and(|parent| ast::SourceFile::can_cast(parent.kind()))
    };
    let named = |name: Option<ast::Name>| name.is_some_and(|name| name.text() == ty);
    let mut root_types = 0;
    for node in syntax.descendants() {
        if let Some(alias) = ast::TypeAlias::cast(node.clone()) {
            if named(alias.name()) {
                return true;
            }
        } else if let Some(item) = ast::Trait::cast(node.clone()) {
            if named(item.name()) {
                return true;
            }
        } else if let Some(item) = ast::Module::cast(node.clone()) {
            if named(item.name()) {
                return true;
            }
        } else if let Some(adt) = ast::Adt::cast(node.clone())
            && named(adt.name())
        {
            if !at_root(&node) {
                return true;
            }
            root_types += 1;
        }
    }
    root_types > 1
}

/// A struct/enum/union `ty` declared exactly once in `test_file`, as a direct
/// item of the file root, carrying `#[derive(.. Default ..)]`. The file may not
/// bind `ty` by `use` or `type`, and its only glob imports are `self::*` and
/// `super::*` (a `mod tests` reaching the root), so no outside module can
/// supply a same-named type. The workspace-wide uniqueness of
/// [`type_derives_default`] is too strong for a file-local fixture type that
/// sibling files also spell.
fn type_derives_default_in_file(index: &RustIndex, ty: &str, test_file: &Path) -> bool {
    let Some(tree) = index
        .source_syntax
        .get(index, test_file)
        .and_then(|s| s.tree())
    else {
        return false;
    };
    let syntax = tree.syntax();
    if file_rebinds_type(index, test_file, ty) {
        return false;
    }
    let mut found = Vec::new();
    for adt in syntax.descendants().filter_map(ast::Adt::cast) {
        if adt.name().is_none_or(|name| name.text() != ty) {
            continue;
        }
        let at_root = adt
            .syntax()
            .parent()
            .is_some_and(|parent| ast::SourceFile::can_cast(parent.kind()));
        found.push(at_root && ast::HasAttrs::attrs(&adt).any(attr_derives_default));
    }
    matches!(found.as_slice(), [true])
}

/// Helper last hops borrow the direct owner's complete receiver refusal,
/// including module/type shadowing and source-aware assertion bindings.
pub(in crate::analysis) fn inherent_owner_call_resolves(
    caller: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    requires_inherent_receiver_identity(owner)
        && owner_call_relation_reason(
            caller,
            Some(owner),
            &owner.name,
            &[],
            index
                .files()
                .get(&caller.file)
                .map(|facts| facts.data().source.as_ref()),
            index,
            false,
            false,
        ) == RelationReason::DirectOwnerCall
}

/// After the existing free-call binding gate, require this exact assertion
/// to contain only direct bare calls of the candidate's name. In particular,
/// calling a returned function or a local callable stays unresolved.
pub(in crate::analysis::classify) fn assertion_free_owner_calls_resolve(
    test: &TestSummary,
    assertion: &OracleFact,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    assertion_calls_resolve(
        test,
        assertion,
        &owner.name,
        Some(index),
        &index.call_identity_memos.receiver_pin_syntax,
        &|node, _| {
            let Some(call) = ast::CallExpr::cast(node) else {
                return false;
            };
            let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
                return false;
            };
            callee.path().is_some_and(|path| {
                path.qualifier().is_none()
                    && path
                        .segment()
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|name| name.text() == owner.name)
            })
        },
    )
}

/// Negative oracle attribution needs this assertion's actual receiver,
/// in addition to the complete existing inherent-owner relation gates.
/// A unique indexed leaf name alone cannot name an external receiver.
pub(in crate::analysis::classify) fn assertion_inherent_owner_calls_resolve(
    test: &TestSummary,
    assertion: &OracleFact,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let FunctionContainer::Inherent { self_ty } = &owner.item.container else {
        return false;
    };
    inherent_owner_call_resolves(test, owner, index)
        && inherent_receiver_call_resolves_with(
            test,
            &owner.name,
            self_ty,
            Some(index),
            Some(owner),
            false,
            Some(assertion),
        )
}

/// Whether `caller`'s call of `owner` is a direct call of the production
/// owner under the same relation rules `ripr check` applies (unique name or
/// resolved receiver, no test-module type or trait shadow, no rename). The
/// caller must already be known to call `owner` by name; this only refuses.
/// Same-name workspace functions are read from a full scan, so ambiguity
/// refuses exactly as it does for the check-side relation. The index is read
/// as complete: this only refuses after the check-side relation, which
/// applied the index-completeness gate, already related the caller.
pub(in crate::analysis) fn owner_call_is_direct(
    caller: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let same_name_ids: Vec<&str> = index
        .functions()
        .iter()
        .filter(|function| unraw_identifier(&function.name) == unraw_identifier(&owner.name))
        .map(|function| function.id.0.as_str())
        .collect();
    owner_call_relation_reason(
        caller,
        Some(owner),
        &owner.name,
        &same_name_ids,
        index
            .files()
            .get(&caller.file)
            .map(|facts| facts.data().source.as_ref()),
        index,
        false,
        true,
    ) == RelationReason::DirectOwnerCall
}

/// Whether `test` fails the inherent receiver check for `owner` only because
/// the standard assertion macro binding cannot be verified for lack of
/// target-root placement (RIPR-SPEC-0352). The complete owner-call relation is
/// checked, so shadows and a wrong receiver still refuse. It never grants the
/// relation.
pub(in crate::analysis) fn inherent_owner_call_resolves_if_macros_trusted(
    caller: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let relation = |trust| {
        owner_call_relation_reason_gated(
            caller,
            Some(owner),
            &owner.name,
            &[],
            index
                .files()
                .get(&caller.file)
                .map(|facts| facts.data().source.as_ref()),
            index,
            false,
            trust,
            false,
        )
    };
    requires_inherent_receiver_identity(owner)
        && index
            .call_identity_memos
            .receiver_pin_syntax
            .target_placement_unavailable(&caller.file, index)
        && relation(false) != RelationReason::DirectOwnerCall
        && relation(true) == RelationReason::DirectOwnerCall
}

/// Whether `test` fails the inherent receiver check for `owner` only because
/// the assertion macro around the call is one ripr does not read, with
/// placement available (#12829). `assert_matches!` is no prelude macro, so the
/// credit path never reads its operand; the trusted pass reads the first
/// operand only to name the limit. Binding, shadow and receiver rules are the
/// ones the credit path applies, and placement is available, so no input is
/// lifted except the operand read. It never grants the relation.
pub(in crate::analysis) fn inherent_owner_call_resolves_inside_unreadable_macro(
    caller: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let relation = |trust| {
        owner_call_relation_reason_gated(
            caller,
            Some(owner),
            &owner.name,
            &[],
            index
                .files()
                .get(&caller.file)
                .map(|facts| facts.data().source.as_ref()),
            index,
            false,
            trust,
            false,
        )
    };
    requires_inherent_receiver_identity(owner)
        && !index
            .call_identity_memos
            .receiver_pin_syntax
            .target_placement_unavailable(&caller.file, index)
        && relation(false) != RelationReason::DirectOwnerCall
        && relation(true) == RelationReason::DirectOwnerCall
}

/// Whether `owner`'s inherent call resolves in `caller` once `body` stands in
/// for the test's body: the relation the direct-call path applies, over a body
/// where a cross-file forwarding macro call (#12886) was replaced by the
/// operands it evaluates. The index is untouched and nothing is credited; the
/// answer only lets the caller name a limit. Binding, shadow and receiver rules
/// are the ones the direct relation applies.
pub(in crate::analysis) fn inherent_owner_call_resolves_in_forwarded_body(
    caller: &TestSummary,
    body: String,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    if !requires_inherent_receiver_identity(owner) {
        return false;
    }
    let mut rewritten = caller.clone();
    rewritten.body = crate::analysis::facts::SourceText::owned(body);
    owner_call_relation_reason_gated(
        &rewritten,
        Some(owner),
        &owner.name,
        &[],
        index
            .files()
            .get(&caller.file)
            .map(|facts| facts.data().source.as_ref()),
        index,
        false,
        false,
        false,
    ) == RelationReason::DirectOwnerCall
}

/// Whether the last call of `method` in `prefix` (masked test source cut at
/// the end of one statement, with earlier calls of the same name blanked by
/// the caller) has a receiver bound to `impl_type`, under the same receiver
/// rules as [`method_call_resolves_to_impl`].
pub(in crate::analysis) fn resolves_method_in_prefix(
    prefix: &str,
    method: &str,
    impl_type: &str,
    impl_trait: Option<&str>,
) -> bool {
    if method.is_empty() || impl_type.is_empty() {
        return false;
    }
    text_resolves_method_to_type(prefix, method, impl_type, impl_trait, prefix, prefix, true)
}

/// Whether `owner` is `drop` of a plain `impl Drop for T` of the standard
/// trait. Rust forbids calling a destructor by name, so a test that reaches one
/// does so through scope end, and no assertion-local authority exists that ties
/// its effect to that end (#10553): a sibling-effect read of a shared cell
/// cannot credit it. A local trait named `Drop` is an ordinary trait whose
/// method a test can call.
pub(in crate::analysis) fn is_drop_destructor(owner: &FunctionSummary, index: &RustIndex) -> bool {
    drop_dispatch::drop_owner(owner, index).is_some()
}

/// Whether `test` ends a scope over, or drops, an owned value of the type whose
/// standard `Drop::drop` is `owner` before an assertion. The relation the
/// scope-end carrier builds on (#10814).
pub(in crate::analysis) fn test_drops_destructor_value(
    test: &TestSummary,
    owner: &FunctionSummary,
    test_source: Option<&str>,
    index: &RustIndex,
) -> bool {
    drop_dispatch::drop_owner(owner, index).is_some_and(|drop| {
        drop_dispatch::test_drops_owner_value(test, owner, &drop, test_source, index)
    })
}

/// Whether a `drop(..)` spelled in `source` is the standard function: no local
/// `fn drop`, `mod mem`, renamed or foreign import or binding named `drop`.
pub(in crate::analysis) fn standard_drop_call_unshadowed(
    source: &str,
    file: &std::path::Path,
    index: &RustIndex,
) -> bool {
    !drop_dispatch::standard_drop_may_be_shadowed(source, file, index)
}

/// A bounded, test-local dispatch witness for an indexed trait impl. Naming
/// its type elsewhere, an unknown method, or a same-name free/inherent function
/// is not a witness. Reuse the established receiver binding rules (#4760).
pub(in crate::analysis) fn test_dispatches_trait_impl(
    test: &TestSummary,
    owner: &FunctionSummary,
) -> bool {
    let FunctionContainer::TraitImpl {
        trait_path,
        self_ty,
        ..
    } = &owner.item.container
    else {
        return false;
    };
    let Some(impl_type) = compact_impl_type_name(self_ty) else {
        return false;
    };
    if method_call_resolves_to_impl(
        test,
        &owner.name,
        &impl_type,
        owner_dispatch_trait(owner).as_deref(),
    ) {
        return true;
    }
    let trait_name = trait_path
        .split('<')
        .next()
        .unwrap_or(trait_path)
        .rsplit("::")
        .next()
        .unwrap_or("");
    let body = mask_comments_and_strings(&test.body);
    if matches!(
        (trait_name, owner.name.as_str()),
        ("Iterator", "next") | ("IntoIterator", "into_iter")
    ) {
        if method_call_resolves_to_impl_type_in(test, &body, "for_each", &impl_type) {
            return true;
        }
        for (at, _) in body.match_indices("in") {
            if !ident_boundary(&body, at, at + 2) {
                continue;
            }
            let Some(for_at) = body[..at]
                .rmatch_indices("for")
                .find_map(|(start, _)| ident_boundary(&body, start, start + 3).then_some(start))
            else {
                continue;
            };
            if body[for_at..at].contains([';', '{', '}']) {
                continue;
            }
            let after = &body[at + 2..];
            let Some(end) = after.find('{') else {
                continue;
            };
            let receiver = after[..end].trim();
            let Some(receiver_rel) = after[..end].find(receiver) else {
                continue;
            };
            let use_at = at + 2 + receiver_rel;
            if dispatch_operand_has_type(receiver, &body[..for_at], &impl_type, &test.body, use_at)
            {
                return true;
            }
        }
    }
    let operator = match (trait_name, owner.name.as_str()) {
        ("Add", "add") => "+",
        ("Sub", "sub") => "-",
        ("Mul", "mul") => "*",
        ("Div", "div") => "/",
        ("Rem", "rem") => "%",
        ("BitAnd", "bitand") => "&",
        ("BitOr", "bitor") => "|",
        ("BitXor", "bitxor") => "^",
        ("Shl", "shl") => "<<",
        ("Shr", "shr") => ">>",
        ("AddAssign", "add_assign") => "+=",
        ("SubAssign", "sub_assign") => "-=",
        ("MulAssign", "mul_assign") => "*=",
        ("DivAssign", "div_assign") => "/=",
        ("RemAssign", "rem_assign") => "%=",
        ("BitAndAssign", "bitand_assign") => "&=",
        ("BitOrAssign", "bitor_assign") => "|=",
        ("BitXorAssign", "bitxor_assign") => "^=",
        ("ShlAssign", "shl_assign") => "<<=",
        ("ShrAssign", "shr_assign") => ">>=",
        ("PartialEq", "eq") => "==",
        ("PartialEq", "ne") => "!=",
        ("PartialOrd", "lt") => "<",
        ("PartialOrd", "le") => "<=",
        ("PartialOrd", "gt") => ">",
        ("PartialOrd", "ge") => ">=",
        _ => return false,
    };
    body.match_indices(operator).any(|(at, _)| {
        // A short operator inside another token is not this trait's dispatch.
        let before = body[..at].trim_end();
        let after = &body[at + operator.len()..];
        if after.starts_with(['=', operator.as_bytes()[0] as char]) {
            return false;
        }
        let prior_bindings = before.rfind(';').map_or("", |end| &before[..=end]);
        ident_ending_at(before, before.len()).is_some_and(|receiver| {
            dispatch_operand_has_type(
                receiver,
                prior_bindings,
                &impl_type,
                &test.body,
                before.len(),
            )
        }) || receiver_expr_resolves_to_type(before, before.len(), &impl_type, prior_bindings)
    })
}

fn dispatch_operand_has_type(
    expr: &str,
    preceding: &str,
    impl_type: &str,
    parse_body: &str,
    use_at: usize,
) -> bool {
    let preceding = preceding.rfind(';').map_or("", |end| &preceding[..=end]);
    let expr = expr.trim().strip_prefix('&').unwrap_or(expr).trim();
    let expr = expr.strip_prefix("mut ").unwrap_or(expr).trim();
    if !expr.is_empty() && expr.bytes().all(is_ident_byte) {
        return let_binding_mentions_type_at(
            preceding, parse_body, parse_body, use_at, expr, impl_type,
        );
    }
    bracketed_expr_has_type(expr, expr.len(), impl_type, preceding, true)
}

/// Whether the test's own scope rebinds the owner's impl type or trait (the
/// #6951 / #6950 / #7067 / #7053 / #7087 entity-identity refusals), so a
/// receiver named like the type is not the production type. Shared by the
/// direct owner-call relation and the formatting helper-entry route (#8999).
fn impl_identity_is_shadowed(
    test: &TestSummary,
    owner: &FunctionSummary,
    impl_type: &str,
    test_source: Option<&str>,
    index: &RustIndex,
) -> bool {
    let owner_scope =
        super::owner_pin::OwnerScope::new(owner.name.as_str(), owner.start_line, &owner.file);
    // `r#Window` denotes `Window`: a raw-identifier alias rebinds the name
    // too, mirroring the pin-side single-file check.
    let raw_impl_type = format!("r#{impl_type}");
    if test_source.is_some_and(|source| {
        super::owner_pin::test_module_shadows_type(
            test,
            source,
            impl_type,
            Some(owner_scope),
            index,
        ) || super::owner_pin::file_renames_to(source, impl_type)
            || super::owner_pin::file_renames_to(source, raw_impl_type.as_str())
    }) || super::owner_pin::parent_chain_shadows_type(test, impl_type, owner_scope, index)
    {
        return true;
    }
    // #19619: a qualified call `Type::name(..)` whose type the test's own
    // file declares and brings into scope runs that type, not the owner's.
    if super::call_identity::qualified_calls_bind_test_file_type(index, test, owner, impl_type) {
        return true;
    }
    // #7053: a trait-impl owner is also shadowed by a same-named `trait`
    // declared in the test's own module scope: `Render::render(..)` and
    // `.render()` there name the test-local trait, so the production impl is
    // never called. The refusal is spelling-blind — path-qualified
    // `self::`/`super::`/`crate::` trait paths refuse the same way — and a
    // trait-declaration default-method owner shares it (#7123). A trait the
    // symbol id names (even a generic one) counts, and so does one declared
    // at the root of an out-of-line parent module of the test file (#7087).
    let owner_trait = owner_trait_name(&owner.id.0);
    owner_trait.as_deref().is_some_and(|trait_name| {
        test_source.is_some_and(|source| {
            super::owner_pin::test_module_shadows_trait(
                test,
                source,
                trait_name,
                Some(owner_scope),
                index,
            )
        })
    }) || owner_trait.as_deref().is_some_and(|trait_name| {
        super::owner_pin::parent_chain_shadows_trait(test, trait_name, owner_scope, index)
    })
}

/// Whether the test's own scope rebinds the owner's impl type or trait, so a
/// receiver of that name is not the production type (#11382). The seam-side
/// relation applies the same refusal the finding-level relation applies to a
/// direct owner call. Fails open: a free function, or an owner without an
/// established impl type, is never reported as shadowed.
pub(in crate::analysis) fn owner_impl_identity_shadowed(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let test_source = index
        .files()
        .get(&test.file)
        .map(|facts| facts.data().source.as_ref());
    let Some(impl_type) = impl_self_type_name(&owner.id.0) else {
        // #11469: a trait-declaration default method has no impl
        // self type, but the finding-level relation still refuses a test
        // that rebinds the declaring trait; mirror it through the same
        // shared predicate.
        return trait_declaration_owner_shadowed(test, owner, test_source, index);
    };
    impl_identity_is_shadowed(test, owner, &impl_type, test_source, index)
}

/// Whether every call of `owner`'s name in `test` provably selects a sibling
/// impl of the same generic trait on the same type (#14074), so the test
/// cannot run `owner`. The seam-side relation applies the same refusal the
/// finding-level relation applies to a direct owner call. Fails open: any
/// part that is not established keeps the credit.
pub(in crate::analysis) fn owner_call_selects_generic_sibling(
    test: &TestSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    generic_sibling::every_call_selects_generic_sibling(test, owner, index)
}

/// Whether a same-named `trait` declared in the test's own module scope (or at
/// the root of an out-of-line parent module) shadows a trait-declaration
/// default-method owner (#7123, #7087). The trait name comes from the
/// parser-backed container fact; an unestablished container is never shadowed.
fn trait_declaration_owner_shadowed(
    test: &TestSummary,
    owner: &FunctionSummary,
    test_source: Option<&str>,
    index: &RustIndex,
) -> bool {
    let FunctionContainer::Trait { trait_name } = &owner.item.container else {
        return false;
    };
    let owner_scope =
        super::owner_pin::OwnerScope::new(owner.name.as_str(), owner.start_line, &owner.file);
    test_source.is_some_and(|source| {
        super::owner_pin::test_module_shadows_trait(
            test,
            source,
            trait_name,
            Some(owner_scope),
            index,
        )
    }) || super::owner_pin::parent_chain_shadows_trait(test, trait_name, owner_scope, index)
}

/// [`owner_call_relation_reason`] for the related-test search, whose
/// `same_name_ids` are the index's own functions of the owner's name. The
/// answer then depends on the index, the owner, the test and the two flags,
/// never on the probe, so every probe of one owner shares it (#8629). An owner
/// or test that is not an element of the index is read afresh.
fn indexed_owner_call_relation_reason(
    test: &TestSummary,
    owner_fn: Option<&FunctionSummary>,
    owner_name: &str,
    same_name_ids: &[&str],
    index: &RustIndex,
    fmt_dispatch_resolved: bool,
    workspace_complete: bool,
) -> RelationReason {
    let read = || {
        owner_call_relation_reason(
            test,
            owner_fn,
            owner_name,
            same_name_ids,
            index
                .files()
                .get(&test.file)
                .map(|facts| facts.data().source.as_ref()),
            index,
            fmt_dispatch_resolved,
            workspace_complete,
        )
    };
    let slots = owner_fn
        .and_then(|owner| index.function_slot(owner))
        .zip(index.test_slot(test));
    let Some((owner_slot, test_slot)) = slots else {
        return read();
    };
    index.call_identity_memos.owner_relation(
        (
            index.storage_identity(),
            owner_slot,
            test_slot,
            fmt_dispatch_resolved,
            workspace_complete,
        ),
        read,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "the relation reason carries the index-completeness input beside the existing ones without a parameter struct"
)]
fn owner_call_relation_reason(
    test: &TestSummary,
    owner_fn: Option<&FunctionSummary>,
    owner_name: &str,
    same_name_ids: &[&str],
    test_source: Option<&str>,
    index: &RustIndex,
    fmt_dispatch_resolved: bool,
    workspace_complete: bool,
) -> RelationReason {
    owner_call_relation_reason_gated(
        test,
        owner_fn,
        owner_name,
        same_name_ids,
        test_source,
        index,
        fmt_dispatch_resolved,
        false,
        workspace_complete,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "the gated form adds two inputs to the existing relation reason without a parameter struct"
)]
fn owner_call_relation_reason_gated(
    test: &TestSummary,
    owner_fn: Option<&FunctionSummary>,
    owner_name: &str,
    same_name_ids: &[&str],
    test_source: Option<&str>,
    index: &RustIndex,
    fmt_dispatch_resolved: bool,
    trust_unplaced_standard_root: bool,
    workspace_complete: bool,
) -> RelationReason {
    let indexed_same_name_count = same_name_ids.len();
    let Some(owner) = owner_fn else {
        return RelationReason::DirectOwnerCall;
    };
    // A module-level `fn` is never reached through a receiver or a type
    // path: `ByteSize::kb(1)` calls the associated function, not the free
    // `kb` beside it (#6713). Only a bare or module-qualified spelling is a
    // call of the free function. Fails open when the impl context is not
    // parser-established.
    if owner.impl_context == FunctionImplContext::Free
        && !test_calls_free_function(test, owner_name)
    {
        return RelationReason::WeakTokenSubstring;
    }
    let Some(impl_type) = impl_self_type_name(&owner.id.0) else {
        // #7006: method-call syntax can never resolve to a free function,
        // so a receiver-qualified-only `other.owner(..)` match is the
        // right string on the wrong receiver. Credit `direct_owner_call`
        // only when some observed site spells a free-function call — bare
        // `owner(` or path-qualified `path::owner(`; otherwise the
        // name-only match demotes to `weak_token_substring`. The demotion
        // applies ONLY to an established free function: trait-declaration
        // methods share this branch (their ids carry no `::impl` segment)
        // and impl-block methods never reach it (#3047).
        if !is_established_free_function(owner) {
            // #7123: a trait-declaration owner (a default method — its id
            // carries no `::impl` segment, so it cannot reach the
            // trait-impl shadow checks below) is shadowed by a same-named
            // `trait` declared in the test's own module scope exactly like
            // a trait-impl owner (#7053): `self::Counter::advance(..)`
            // — and every other trait-path spelling — names the
            // test-local trait, so the production default never runs. A
            // same-named trait at the root of an out-of-line parent module
            // refuses the same way (#7087). The trait name comes from the
            // parser-backed container fact; an unestablished container keeps
            // the credit.
            if trait_declaration_owner_shadowed(test, owner, test_source, index) {
                return RelationReason::WeakTokenSubstring;
            }
            // #11113: a trait default method is not an inherent method of a
            // standard collection. When every spelling is a method call on a
            // local the test types as one (`all_named.contains(x)` on a
            // `Vec`), the name match is name-only.
            if let FunctionContainer::Trait { trait_name } = &owner.item.container
                && owner.item.has_self_param
                && std_receiver::method_calls_only_on_std_receivers(
                    test, owner_name, trait_name, index,
                )
            {
                return RelationReason::WeakTokenSubstring;
            }
            // #15273: a default method never runs for a type whose impl
            // overrides it. When every call in the test resolves to such a
            // type, the name match reaches only the overrides.
            if indexed_same_name_count > 1
                && dispatch_target::every_call_runs_an_override(test, owner, same_name_ids, index)
            {
                return RelationReason::WeakTokenSubstring;
            }
            return RelationReason::DirectOwnerCall;
        }
        if !free_function_call_spells_free_call(test, owner_name) {
            return RelationReason::WeakTokenSubstring;
        }
        // #14069: a renaming import can bind the owner's bare name to
        // another function (`use super::other as discount;`). When every
        // spelling in the test is that bare name, the test calls the other
        // function and the owner never runs.
        if super::call_identity::test_calls_only_a_renamed_other_function(index, owner, test) {
            return RelationReason::WeakTokenSubstring;
        }
        // #14552: a test whose every mention of the name is bound by a
        // local of its body (`let dt = |x| x + 1;`, a nested `fn dt`) calls
        // that local, not the owner.
        if super::call_identity::test_calls_only_a_local_binding(index, owner, test) {
            return RelationReason::WeakTokenSubstring;
        }
        // RIPR-SPEC-0005: a free function whose name another module also
        // defines is not reached when the test's own `use` binds the bare
        // name to that other module's twin.
        if indexed_same_name_count > 1
            && test_source
                .and_then(|source| enclosing_modules(source, test.start_line))
                .is_some_and(|module| {
                    test_imports_same_name_twin(
                        &test.body,
                        &test.file,
                        &module,
                        &owner.id.0,
                        owner_name,
                        same_name_ids,
                    )
                })
        {
            return RelationReason::WeakTokenSubstring;
        }
        // #14270: a test that reaches the name only through a module its
        // own file declares and defines the same-named function in names
        // that test-local rival, not the production owner — the same
        // refusal the repo-exposure grip path applies (#13999). The rival
        // sits in another crate class, so no call identity exists above
        // to settle it.
        if super::call_identity::test_calls_only_through_local_rival_module(index, owner, test) {
            return RelationReason::WeakTokenSubstring;
        }
        if indexed_same_name_count > 1
            && super::call_identity::test_assertion_settles_only_on_rival_free_fn(
                index, owner, test,
            )
        {
            return RelationReason::WeakTokenSubstring;
        }
        return RelationReason::DirectOwnerCall;
    };
    // #6951: when the test's own module scope declares the owner's impl
    // type, a bare receiver of that name binds the test-local shadow, not
    // the production type — the same entity-identity refusal as the #6905
    // owner pin. A shadowed receiver keeps a name-only relation instead of
    // direct production reach, in both the unique-name and ambiguous-name
    // branches. No source (or no shadow) preserves existing credit. The
    // owner's own scope is not a shadow (#6957), so a same-file owner
    // supplies its scope while a cross-file owner keeps the fail-closed
    // single-file check; an out-of-line parent module declaring the type
    // refuses the same way (#6950). A single-file `use ... as <type>`
    // rebinds the receiver too (#7067), in either spelling, exactly as it
    // refuses the owner pin.
    if impl_identity_is_shadowed(test, owner, &impl_type, test_source, index) {
        return RelationReason::WeakTokenSubstring;
    }
    // #19641: `demo::b::C::check(..)` names another type `C`'s impl when a
    // module other than the owner's defines it, so the test never runs the
    // owner.
    if indexed_same_name_count > 1
        && super::call_identity::every_type_path_call_names_a_rival_impl(index, owner, test)
    {
        return RelationReason::WeakTokenSubstring;
    }
    // #14074: one type implementing a generic trait twice (`From<u32>` and
    // `From<&str>`) shares a self type and a method name across both impls,
    // so nothing below tells them apart. A test whose every call passes a
    // value written as a sibling's trait argument cannot run this owner.
    if indexed_same_name_count > 1
        && generic_sibling::every_call_selects_generic_sibling(test, owner, index)
    {
        return RelationReason::WeakTokenSubstring;
    }
    if requires_inherent_receiver_identity(owner) {
        if super::call_identity::assertions_settle_only_on_rival_impl(index, owner, test) {
            return RelationReason::WeakTokenSubstring;
        }
        if test_assertion_observes_inherent_owner(index, owner, test) {
            return RelationReason::DirectOwnerCall;
        }
        return if inherent_receiver_call_resolves_with(
            test,
            owner_name,
            &impl_type,
            Some(index),
            Some(owner),
            trust_unplaced_standard_root,
            None,
        ) {
            RelationReason::DirectOwnerCall
        } else {
            RelationReason::WeakTokenSubstring
        };
    }
    // #16040: a standard trait's method of the name is indexed nowhere, so
    // the unique-name credit below cannot see it take the call first.
    if !fmt_dispatch_resolved
        && (std_trait_rival::a_standard_trait_method_may_take_the_call(test, owner, owner_name)
            || std_trait_rival::a_primitive_inherent_method_may_take_the_call(
                test, owner, owner_name,
            ))
    {
        return RelationReason::WeakTokenSubstring;
    }
    // The formatting dispatch already bound the value to this impl's type
    // and trait, and refused a second `fmt` for the same pair.
    if indexed_same_name_count <= 1 || fmt_dispatch_resolved {
        return RelationReason::DirectOwnerCall;
    }
    // #15273: an inherent `area(&self)` on the impl's own type takes
    // `Square(3).area()` before the trait impl does.
    if dispatch_target::inherent_twin_takes_every_call(test, owner, same_name_ids, index) {
        return RelationReason::WeakTokenSubstring;
    }
    let impl_trait = owner_dispatch_trait(owner);
    if method_call_resolves_to_impl(test, owner_name, &impl_type, impl_trait.as_deref())
        || (!owner.item.has_self_param
            && impl_trait_name(&owner.id.0).is_some_and(|impl_trait| {
                fully_qualified_call_names_impl(test, owner_name, &impl_type, &impl_trait)
            }))
        // A changed-files index can omit the module that declares a rival
        // method of the name, so the typed trait receiver reading needs the
        // whole workspace indexed.
        || (workspace_complete
            && trait_receiver::typed_receiver_runs_trait_impl(
                test,
                owner,
                &impl_type,
                index,
                trust_unplaced_standard_root,
            ))
        // #15277: `let s: Box<dyn Trait> = Box::new(Square(3)); s.area()`
        // runs `Square`'s `Trait` impl.
        || impl_trait.as_deref().is_some_and(|trait_name| {
            super::owner_pin::dyn_box::boxed_receiver_calls_impl(
                test, owner_name, &impl_type, trait_name, index,
            )
        })
        // #19634: `use demo::C as D; D::check(..)` names the owner's type
        // through a renaming import whose spelled path settles on it.
        || super::call_identity::renamed_type_call_names_owner(index, owner, test)
    {
        RelationReason::DirectOwnerCall
    } else {
        RelationReason::WeakTokenSubstring
    }
}

/// Whether a `use` written directly in the test body binds `owner_name` to a
/// same-name twin of the owner, so the test's bare `owner_name(..)` calls
/// reach the twin (`use super::retail::*;` beside `wholesale::price_quote`).
/// Comments and strings are masked. A block-level import shadows the module
/// scope, and a named import beats a glob. The import path (after
/// `super`/`self`/`crate`) must end in an inline module that exactly one
/// indexed definition of `owner_name` sits in, and that definition is not
/// the owner; the leading keywords are dropped, so that single match is
/// what makes the path unambiguous. Fail-open: a path-qualified or method
/// call of the name anywhere in the test, a module-level import, an import
/// in a nested block, two globs, an import path no twin matches or the owner
/// also matches (a re-export), and `use super::*` all keep the relation.
/// The inline `mod` names enclosing 1-based `line` of `source`, outermost
/// first; `None` when `line` is past the end of the source.
fn enclosing_modules(source: &str, line: usize) -> Option<Vec<String>> {
    let masked = mask_comments_and_strings(source);
    let offset = if line <= 1 {
        0
    } else {
        masked.match_indices('\n').nth(line - 2)?.0 + 1
    };
    // Rust identifiers may be non-ASCII (`mod módulo`), so the name runs to
    // the previous non-identifier char boundary.
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let mut stack: Vec<Option<String>> = Vec::new();
    for (index, ch) in masked[..offset].char_indices() {
        match ch {
            '{' => {
                let head = masked[..index].trim_end();
                let name_start = head
                    .char_indices()
                    .rev()
                    .find(|(_, ch)| !is_ident(*ch))
                    .map_or(0, |(at, ch)| at + ch.len_utf8());
                let name = &head[name_start..];
                let keyword = head[..name_start].trim_end();
                let is_mod = !name.is_empty()
                    && keyword.ends_with("mod")
                    && !keyword[..keyword.len() - 3]
                        .chars()
                        .next_back()
                        .is_some_and(is_ident);
                stack.push(is_mod.then(|| name.to_string()));
            }
            '}' => {
                stack.pop();
            }
            _ => {}
        }
    }
    Some(stack.into_iter().flatten().collect())
}

fn test_imports_same_name_twin(
    body: &str,
    test_file: &std::path::Path,
    test_module: &[String],
    owner_id: &str,
    owner_name: &str,
    same_name_ids: &[&str],
) -> bool {
    let body = mask_comments_and_strings(body);
    let Some(body_open) = body.find('{') else {
        return false;
    };
    let is_ident = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    // `use` at an identifier boundary followed by any Rust whitespace: a
    // plain `use x;` and a line-wrapped import both count (#7093 review). A
    // substring of a longer identifier (`unused`) is not the keyword.
    let use_starts: Vec<usize> = {
        let mut starts = Vec::new();
        let mut from = 0usize;
        while let Some(offset) = body[from..].find("use") {
            let at = from + offset;
            from = at + 3;
            if body[..at].chars().next_back().is_some_and(is_ident)
                || !body[at + 3..].starts_with(char::is_whitespace)
            {
                continue;
            }
            starts.push(at);
        }
        starts
    };
    // Any qualified or method mention of the name (a call, a fn pointer
    // `super::wholesale::price_quote`, a turbofish) may reach the owner.
    let use_spans: Vec<(usize, usize)> = use_starts
        .iter()
        .map(|&start| {
            let end = body[start..]
                .find(';')
                .map_or(body.len(), |end| start + end);
            (start, end)
        })
        .collect();
    let only_bare_calls = body.match_indices(owner_name).all(|(start, matched)| {
        if use_spans
            .iter()
            .any(|(from, to)| (*from..*to).contains(&start))
            || body[..start].chars().next_back().is_some_and(is_ident)
            || body[start + matched.len()..].starts_with(is_ident)
        {
            return true;
        }
        let before = body[..start].trim_end();
        !before.ends_with("::") && !before.ends_with('.')
    });
    if !only_bare_calls {
        return false;
    }
    let mut named = Vec::new();
    let mut globs = Vec::new();
    for &start in &use_starts {
        if start <= body_open {
            continue;
        }
        // An attributed import (`#[cfg(any())] use ..`, also behind a
        // `pub`/`pub(crate)`) may be compiled out, so the name may still
        // bind the owner: undecided.
        let before = body[..start].trim_end();
        if before.ends_with(']')
            || before.ends_with(')')
            || (before.ends_with("pub")
                && !before[..before.len() - 3]
                    .chars()
                    .next_back()
                    .is_some_and(is_ident))
        {
            return false;
        }
        let rest = &body[start + 3..];
        let path_from = start + 3 + (rest.len() - rest.trim_start().len());
        let Some(path) = body[path_from..].split(';').next() else {
            continue;
        };
        // A brace list or a rename that names the owner (`{price_quote, Quote}`,
        // `price_quote as wq`) may bind the owner itself: undecided.
        if (path.contains('{') || path.contains(" as "))
            && path.match_indices(owner_name).any(|(index, matched)| {
                !path[..index].chars().next_back().is_some_and(is_ident)
                    && !path[index + matched.len()..].starts_with(is_ident)
            })
        {
            return false;
        }
        let path: String = path.chars().filter(|ch| !ch.is_whitespace()).collect();
        let Some((module, leaf)) = path.rsplit_once("::") else {
            continue;
        };
        if leaf != "*" && leaf != owner_name {
            continue;
        }
        let depth = body[body_open..start]
            .chars()
            .fold(0isize, |depth, ch| match ch {
                '{' => depth + 1,
                '}' => depth - 1,
                _ => depth,
            });
        if depth != 1 {
            return false;
        }
        if leaf == "*" {
            globs.push(module.to_string());
        } else {
            named.push(module.to_string());
        }
    }
    let module = match (named.as_slice(), globs.as_slice()) {
        ([module], _) | ([], [module]) => module,
        _ => return false,
    };
    // Resolve the import against the test's own module: `crate` is the file
    // root, `self` and a bare path are the test's module, and each `super`
    // steps out one module.
    let mut path_segments = module.split("::").peekable();
    let mut base: Vec<&str> = test_module.iter().map(String::as_str).collect();
    if path_segments.peek() == Some(&"crate") {
        path_segments.next();
        base.clear();
    } else if path_segments.peek() == Some(&"self") {
        path_segments.next();
    } else {
        while path_segments.peek() == Some(&"super") {
            path_segments.next();
            if base.pop().is_none() {
                return false;
            }
        }
    }
    let imported: Vec<&str> = path_segments.collect();
    let segments: Vec<&str> = base
        .iter()
        .copied()
        .chain(imported.iter().copied())
        .collect();
    // A named `use super::rows` (or `self::rows`) stores only the qualifier
    // prefix in `module`; the leaf is `owner_name` and is not part of
    // `imported`. An empty `imported` with a resolved `segments` path is
    // valid (#7103 / #8059).
    if (imported.is_empty() && segments.is_empty())
        || imported
            .iter()
            .any(|segment| matches!(*segment, "super" | "self" | "crate"))
        || segments
            .iter()
            .any(|segment| !segment.chars().all(is_ident))
    {
        return false;
    }
    // Every same-name definition must sit in the test's own file, and the
    // import must name the twin's full in-file module path. A twin in another
    // file or crate, a file-backed module, or a nested module of the same
    // name may not be what the import binds, so the relation stays.
    let in_file = |id: &str| -> Option<String> {
        let (file, _) = id.split_once(".rs::")?;
        Some(format!("{file}.rs"))
    };
    let test_file = test_file.to_string_lossy().replace('\\', "/");
    let Some(file) = in_file(owner_id) else {
        return false;
    };
    // `crate` names the file root only in a crate root file.
    let crate_root = ["lib.rs", "main.rs"]
        .iter()
        .any(|root| file == *root || file.ends_with(&format!("/{root}")));
    if module.starts_with("crate::") && !crate_root {
        return false;
    }
    if !(test_file == file || test_file.ends_with(&format!("/{file}")))
        || same_name_ids
            .iter()
            .any(|id| in_file(id).as_deref() != Some(file.as_str()))
    {
        return false;
    }
    // The twin must also be the only definition whose path ends in the
    // resolved module path, and the owner's must not.
    let suffix = format!("::{}::{owner_name}", segments.join("::"));
    let twin = format!("{file}::{}::{owner_name}", segments.join("::"));
    let mut matching = same_name_ids.iter().filter(|id| id.ends_with(&suffix));
    matches!((matching.next(), matching.next()), (Some(only), None) if *only == twin)
        && !owner_id.ends_with(&suffix)
}

/// Whether the test spells a call of `name` that can reach a free function:
/// bare `name(` or module-qualified `module::name(`. A receiver call
/// (`value.name(`) and a type-path call (`Type::name(`, `Self::name(`,
/// `<T as Trait>::name(`, `Type::<T>::name(`, `u64::name(`) reach an
/// associated function instead (#6713). A qualifier is read as a type when
/// it starts with an uppercase letter, is a primitive type, or ends in
/// generic arguments; Rust module names are snake_case by convention, so
/// `crate::`, `super::` and `dep::` stay free. Known limits: an uppercase
/// module name loses the call, and a lowercase type alias keeps it.
pub(in crate::analysis) fn test_calls_free_function(test: &TestSummary, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    // Captured calls are single lines; the body is the fallback for a call
    // the call facts did not capture. A `name(` token inside an opaque
    // property macro is macro-internal syntax, not a call the test makes,
    // so the fallback excludes those ranges exactly as
    // [`body_contains_owner_call`] does (#6713 review). Every free-call
    // spelling is checked, not only the first: a macro-internal occurrence
    // must not hide a genuine bare call later in the body.
    test.calls
        .iter()
        .any(|call| call.name == name && call_text_may_call_free_function(&call.text, name))
        || {
            let masked = mask_comments_and_strings(&test.body);
            let opaque =
                crate::analysis::extract::property_macros::opaque_property_macros(&test.body);
            masked.match_indices(name).map(|(at, _)| at).any(|at| {
                is_free_function_call_at(&masked, at, name)
                    && !opaque.iter().any(|item| item.range.contains(&at))
            })
        }
}

/// Whether one captured call's raw source text spells a free-function call
/// of `name`, with comments and strings masked first.
pub(in crate::analysis) fn call_text_may_call_free_function(text: &str, name: &str) -> bool {
    free_function_call_start_in(&mask_comments_and_strings(text), name).is_some()
}

/// #6929: whether an assertion's text calls `name` only through spellings
/// that cannot reach a free function of that name (`Other::parse(..)`,
/// `value.parse(..)`). Such an assertion is about a namesake, so its refusal
/// says nothing about the changed free function: it must neither supply the
/// refused-context reason nor the "Not credited" note. Text that calls no
/// `name` at all is not a namesake call and keeps its refusal.
pub(in crate::analysis) fn assertion_calls_only_a_free_function_namesake(
    text: &str,
    name: &str,
    owner_is_free_function: bool,
) -> bool {
    owner_is_free_function
        && !name.is_empty()
        && body_contains_owner_call(text, name)
        && !call_text_may_call_free_function(text, name)
}

/// The suffix of a captured call's raw source text that starts at its first
/// free-function call of `name`, so an argument reader cannot take the
/// arguments of a same-line `Type::name(..)` instead (#6713). Masking keeps
/// byte offsets, so the masked match indexes the raw text.
pub(in crate::analysis) fn free_function_call_text<'text>(
    text: &'text str,
    name: &str,
) -> Option<&'text str> {
    // Argument readers parse `name(` literally, so only a call spelled that
    // way yields a span: a spaced or turbofish free call followed by a
    // same-line `Type::name(..)` must not lend it that call's arguments.
    let masked = mask_comments_and_strings(text);
    let at = masked.match_indices(name).map(|(at, _)| at).find(|&at| {
        masked[at + name.len()..].starts_with('(') && is_free_function_call_at(&masked, at, name)
    })?;
    text.get(at..)
}

/// Whether one captured call's raw source text spells the bare free-function
/// call `name(` — the only spelling an imported alias can bind to. A
/// module-qualified path (`rival::name(`) names that module's function, not
/// the alias, even when the module name is lowercase (#14508 review).
pub(in crate::analysis) fn call_text_spells_bare_free_call(text: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let masked = mask_comments_and_strings(text);
    let mut calls = masked
        .match_indices(name)
        .map(|(at, _)| at)
        .filter(|&at| is_free_function_call_at(&masked, at, name))
        .peekable();
    calls.peek().is_some()
        && calls.all(|at| {
            let qualifier = masked[..at].trim_end();
            let qualifier = qualifier.strip_suffix("r#").unwrap_or(qualifier);
            !qualifier.trim_end().ends_with("::")
        })
}

/// Whether every call of `name` in one captured call's raw source text is
/// spelled as a free-function call: bare (`name(..)`) or through a module
/// path (`crate::name(..)`). Such a line cannot call an associated function
/// or method of that name, which needs a type path or a receiver (#20678).
pub(in crate::analysis) fn call_text_only_calls_free_function(text: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let masked = mask_comments_and_strings(text);
    let mut calls = masked
        .match_indices(name)
        .map(|(at, _)| at)
        .filter(|&at| {
            let after = at + name.len();
            ident_boundary(&masked, at, after) && call_paren_follows(&masked, after)
        })
        .peekable();
    calls.peek().is_some() && calls.all(|at| is_free_function_call_at(&masked, at, name))
}

/// The text a captured call named like `owner` contributes as an owner
/// call: the whole line for an owner that may be reached through a path or
/// receiver, the free-call suffix for a module-level `fn`, `None` when the
/// line only calls a same-named associated function or method.
pub(in crate::analysis) fn owner_call_text<'text>(
    text: &'text str,
    owner: &FunctionSummary,
) -> Option<&'text str> {
    if owner.impl_context == FunctionImplContext::Free {
        free_function_call_text(text, &owner.name)
    } else {
        Some(text)
    }
}

/// Primitive types whose lowercase name qualifies associated functions
/// (`u64::max(`), so they never name a module.
const PRIMITIVE_TYPE_QUALIFIERS: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16",
    "u32", "u64", "u128", "usize",
];

/// Whether `qualifier` is a primitive type's name (`u64::max(`).
pub(super) fn is_primitive_type_qualifier(qualifier: &str) -> bool {
    PRIMITIVE_TYPE_QUALIFIERS.contains(&qualifier)
}

/// Whether a call's `(` follows a name ending at `after_name`, across
/// whitespace and an optional turbofish (`name::<T>(`).
fn call_paren_follows(text: &str, after_name: usize) -> bool {
    let bytes = text.as_bytes();
    let skip_ws = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    };
    let mut at = skip_ws(after_name);
    if bytes.get(at..at + 2) == Some(b"::") {
        at = skip_ws(at + 2);
        if bytes.get(at) != Some(&b'<') {
            return false;
        }
        let mut depth = 0usize;
        loop {
            match bytes.get(at) {
                Some(b'<') => depth += 1,
                // `->` in a fn-pointer argument is not a closing bracket.
                Some(b'>') if at > 0 && bytes[at - 1] == b'-' => {}
                Some(b'>') => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Some(_) => {}
                None => return false,
            }
            at += 1;
        }
        at = skip_ws(at + 1);
    }
    bytes.get(at) == Some(&b'(')
}

#[cfg(test)]
fn text_has_free_function_call(text: &str, name: &str) -> bool {
    free_function_call_start_in(text, name).is_some()
}

/// Byte offset of the first free-function call of `name` in already-masked
/// `text`.
fn free_function_call_start_in(text: &str, name: &str) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    text.match_indices(name)
        .map(|(at, _)| at)
        .find(|&at| is_free_function_call_at(text, at, name))
}

/// Whether the occurrence of `name` starting at byte `at` of already-masked
/// `text` is a call that can reach a free function (see
/// [`test_calls_free_function`]).
pub(in crate::analysis) fn is_free_function_call_at(text: &str, at: usize, name: &str) -> bool {
    name_may_denote_free_function_at(text, at, name) && {
        let after = at + name.len();
        call_paren_follows(text, after)
    }
}

/// Whether the occurrence of `name` starting at byte `at` of `text` (masked
/// source, or raw source when the caller also admits doctest and string
/// mentions) is spelled so that it can denote a module-level free function:
/// the name at an identifier boundary, not a `fn name` declaration, not a
/// receiver-dot selection (`x.name`, which picks a method or field), and not
/// qualified by a type (`Type::name`, `u64::name`, `<T as Tr>::name`). A bare
/// `name`, a lowercase `module::name` path and a range operand (`0..name`)
/// qualify. Unlike [`is_free_function_call_at`] it does not require a call
/// paren, so a function-pointer use (`.map(name)`) still qualifies.
pub(in crate::analysis) fn name_may_denote_free_function_at(
    text: &str,
    at: usize,
    name: &str,
) -> bool {
    let bytes = text.as_bytes();
    if name.is_empty() || text.get(at..).is_none_or(|rest| !rest.starts_with(name)) {
        return false;
    }
    {
        let after = at + name.len();
        if !ident_boundary(text, at, after) {
            return false;
        }
        let mut before = at;
        // `r#name(` is the same identifier.
        if before >= 2 && &bytes[before - 2..before] == b"r#" {
            before -= 2;
        }
        while before > 0 && bytes[before - 1].is_ascii_whitespace() {
            before -= 1;
        }
        // A receiver dot selects a method; the first dot of a range
        // (`0..bound(x)`) does not — the call is a bare free call computing
        // the bound, the same rule `receiver_dot_before` applies (#7006).
        if before > 0 && bytes[before - 1] == b'.' && (before < 2 || bytes[before - 2] != b'.') {
            return false;
        }
        // A nested `fn name(` declaration defines the name, it does not
        // call it, so it never establishes a free call (#6713 review).
        if ident_ending_at(text, before) == Some("fn") {
            return false;
        }
        if before >= 2 && bytes[before - 2] == b':' && bytes[before - 1] == b':' {
            // `Type::<T>::name` and `<T as Trait>::name` end the qualifier
            // in `>`, which reads as no identifier: a type path.
            return ident_ending_at(text, before - 2).is_some_and(|qualifier| {
                !qualifier.starts_with(|c: char| c.is_ascii_uppercase())
                    && !PRIMITIVE_TYPE_QUALIFIERS.contains(&qualifier)
            });
        }
        // A function named like a primitive type (`fn f32()`) shares its
        // spelling with every `-> f32`, `x: f32 =` and `as f32` (#19141).
        if PRIMITIVE_TYPE_QUALIFIERS.contains(&name)
            && primitive_name_in_type_position(text, before, after)
        {
            return false;
        }
        true
    }
}

/// How far [`primitive_name_in_type_position`] looks back for a `//` on the
/// name's line (#20012).
const LINE_COMMENT_LOOKBACK: usize = 1024;

/// Whether an unqualified primitive-type spelling (`f32`) whose preceding
/// text ends at `before` (whitespace skipped) and which ends at `after`
/// stands where only a type can: a return type (`-> f32`), a cast target
/// (`as f32`), an annotation closed by `=`, `;` or `)` (`x: f32 = ..`,
/// `(x: f32)`), a generic argument (`Vec<f32>`, `<f32 as T>`, `Map<K, f32>`)
/// or a path qualifier (`f32::MAX`), and no call paren follows it. A bare
/// function item fits none of these in ordinary code, and a
/// call (`x < f32()`, `1 << u8()`, `f32::<T>()`) is excluded first. A
/// spelling with a comment directly before or after it and any turbofish
/// keep the naming: the text can be raw source, where a comment hides a
/// call paren (`a < f32 /* c */ ()`) or supplies a `->` that is not code.
///
/// Known limits: a macro that takes `name: f32` or `<f32>` tokens and calls
/// the second one as a function, and a bare function item compared with a
/// function pointer or after a cast (`p < f32`, `a < f32 as usize`), read
/// as type positions.
///
/// Fail closed: every other position answers `false` and keeps the naming,
/// including the ambiguous ones (`a: f32,` is a parameter or a struct
/// literal field, `[f32; 2]` a type or an array of the function, `&f32` a
/// reference type or a borrowed function).
fn primitive_name_in_type_position(text: &str, before: usize, after: usize) -> bool {
    // A call is a call wherever it stands: `x < f32()`, `1 << u8()`.
    if call_paren_follows(text, after) {
        return false;
    }
    let bytes = text.as_bytes();
    let head = &bytes[..before.min(bytes.len())];
    let next_at = bytes.get(after..).and_then(|rest| {
        rest.iter()
            .position(|byte| !byte.is_ascii_whitespace())
            .map(|offset| after + offset)
    });
    let next = next_at.and_then(|at| bytes.get(at)).copied();
    // The text may be raw source, so a comment can sit on either side of the
    // name. One after it can hide a call paren (`a < f32 /* c */ ()`), and
    // the tail of a `//` line before it can end in `->`, `as` or `:`
    // (`g( // ->\n f32 )`): keep the naming. A `*/` before the name matches
    // no rule below.
    if next_at.is_some_and(|at| matches!(bytes.get(at..at + 2), Some(b"/*" | b"//"))) {
        return false;
    }
    // Look back over the name's own line for a `//`, at most
    // `LINE_COMMENT_LOOKBACK` bytes: an unbounded scan made a one-line file
    // quadratic in its length (#20012). A line longer than that keeps the
    // naming, as a comment would.
    let window_start = before
        .min(bytes.len())
        .saturating_sub(LINE_COMMENT_LOOKBACK);
    let window = &head[window_start..];
    let line_start = window.iter().rposition(|byte| *byte == b'\n');
    if line_start.is_none() && window_start > 0 {
        return false;
    }
    let line = &window[line_start.map_or(0, |newline| newline + 1)..];
    if line.windows(2).any(|pair| pair == b"//") {
        return false;
    }
    // `f32::` reads as a path through the type only when a plain segment
    // follows (`f32::MAX`). A turbofish is a call however its brackets
    // scan (`f32::<{ 1 > 0 }>()`, `f32::<u8> /* c */ ()`), and a comment
    // after `::` may hide one.
    let path_segment_follows = next_at.is_some_and(|at| {
        bytes.get(at..at + 2) == Some(b"::")
            && bytes
                .get(at + 2..)
                .and_then(|rest| rest.iter().find(|byte| !byte.is_ascii_whitespace()))
                .is_some_and(|byte| {
                    (byte.is_ascii_alphabetic() || !byte.is_ascii()) || *byte == b'_'
                })
    });
    if next_at.is_some_and(|at| bytes.get(at..at + 2) == Some(b"::")) && !path_segment_follows {
        return false;
    }
    if head.ends_with(b"->") || head.ends_with(b"<") || next == Some(b'>') {
        return true;
    }
    if ident_ending_at(text, before) == Some("as") {
        return true;
    }
    if head.ends_with(b":") && !head.ends_with(b"::") {
        return matches!(next, Some(b'=' | b';' | b')'));
    }
    // `f32::MAX`: a path through the type.
    path_segment_follows
}

/// Whether `owner` is established as a module-level free function: the
/// parser-backed container fact says `Free` and the parameter list has no
/// `self` receiver. The `Unknown` container (lexical fallback, stale
/// cache) fails closed — an unestablished owner keeps the credit — and so
/// does every method container, including trait declarations, which share
/// the `None` self-type branch with free functions (#7006).
pub(in crate::analysis) fn is_established_free_function(owner: &FunctionSummary) -> bool {
    matches!(owner.item.container, FunctionContainer::Free) && !owner.item.has_self_param
}

/// Whether `test` invokes free-function `owner_name` through at least one
/// call site that can resolve to a free function: a bare `owner(` spelling
/// or a path-qualified `path::owner(` spelling, turbofish included. A
/// receiver-qualified `expr.owner(` site is method-call syntax and can
/// never resolve to a free function (#7006).
///
/// Both `calls_owner` authorities are consulted: the captured `calls`
/// facts (whose `text` keeps the original source line) and the raw-body
/// fallback. Either source showing one non-receiver site keeps the
/// credit — only "receiver-qualified everywhere observed" demotes, so a
/// bare spelling one authority misses cannot over-demote.
fn free_function_call_spells_free_call(test: &TestSummary, owner_name: &str) -> bool {
    if owner_name.is_empty() {
        return true;
    }
    if test.calls.iter().any(|call| {
        call.name == owner_name && text_has_non_receiver_call_site(&call.text, owner_name)
    }) {
        return true;
    }
    text_has_non_receiver_call_site(&test.body, owner_name)
}

/// Whether `text` spells at least one call site of `name` that is not
/// receiver-qualified: the name at an identifier boundary, opening an
/// argument list or turbofish, preceded by anything but a receiver dot.
/// Comments and string contents are masked first so a mentioned spelling
/// can neither keep nor cost the credit.
fn text_has_non_receiver_call_site(text: &str, name: &str) -> bool {
    if name.is_empty() {
        return true;
    }
    let masked = mask_comments_and_strings(text);
    let bytes = masked.as_bytes();
    let mut search = 0usize;
    while let Some(relative) = masked[search..].find(name) {
        let at = search + relative;
        let after = at + name.len();
        // Step by the first char's width so a non-ASCII name never leaves
        // `search` inside a multibyte char.
        search = at + name.chars().next().map_or(1, char::len_utf8);
        if !ident_boundary(&masked, at, after) || !call_suffix_follows(&masked, after) {
            continue;
        }
        if fn_keyword_before(&masked, at) {
            continue;
        }
        if !receiver_dot_before(bytes, at) {
            return true;
        }
    }
    false
}

/// Whether the name occurrence ending at `after` opens a call: an argument
/// list `(` or a turbofish `::<...>(..)` with balanced brackets followed
/// by `(`, either after optional whitespace. A bare turbofish
/// `parse::<u8>` without a call is a function-item expression, not a
/// call. The whitespace rule mirrors [`body_contains_owner_call`] exactly
/// (Unicode `trim_start`), so every site that authority admits is
/// classified here too.
fn call_suffix_follows(text: &str, after: usize) -> bool {
    let rest = text[after..].trim_start();
    if rest.starts_with('(') {
        return true;
    }
    let Some(turbo) = rest.strip_prefix("::") else {
        return false;
    };
    let turbo = turbo.trim_start();
    if !turbo.starts_with('<') {
        return false;
    }
    // Scan balanced `<>` (the text is masked, so no strings intervene)
    // and require the opening paren after the closing bracket.
    let mut depth = 0usize;
    for (index, byte) in turbo.bytes().enumerate() {
        if byte == b'<' {
            depth += 1;
        } else if byte == b'>' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return turbo
                    .get(index + 1..)
                    .is_some_and(|tail| tail.trim_start().starts_with('('));
            }
        }
    }
    false
}

/// Whether the `.` before the name occurrence at `at` is a receiver dot.
/// Rust permits trivia between the dot and the method name
/// (`config. parse(..)`, masked comments), so the scan moves backward
/// over whitespace first. Only a single `.` selects a method on its
/// receiver; the second `.` of a range (`0..bound(x)`) leaves a bare call
/// computing the bound, and any other preceding byte (path `::`, open
/// bracket, operator, or start) spells a free-function call.
fn receiver_dot_before(bytes: &[u8], at: usize) -> bool {
    let mut cursor = at;
    while let Some(previous) = cursor.checked_sub(1) {
        match bytes.get(previous).copied() {
            Some(byte) if byte.is_ascii_whitespace() => cursor = previous,
            Some(b'.') => {
                return previous
                    .checked_sub(1)
                    .and_then(|i| bytes.get(i).copied())
                    .is_none_or(|before| before != b'.');
            }
            _ => return false,
        }
    }
    false
}

/// Whether the name occurrence at `at` is declared, not called: a nested
/// `fn name(..)` item satisfies the identifier-and-`(` shape but never
/// invokes the owner. The `fn` keyword must sit directly before the name
/// (modulo trivia) with a keyword boundary, so `my_fn(name)` and calls
/// after a declaration still count.
fn fn_keyword_before(text: &str, at: usize) -> bool {
    let mut cursor = at;
    // `fn r#parse` declares the same name as `parse`; skip one `r#` so the
    // keyword scan sees `fn`, not `#` (#7092 / #7270).
    if text.get(..at).is_some_and(|prefix| prefix.ends_with("r#")) {
        cursor = at.saturating_sub(2);
    }
    while let Some(previous) = cursor.checked_sub(1) {
        match text.as_bytes().get(previous).copied() {
            Some(byte) if byte.is_ascii_whitespace() => cursor = previous,
            _ => break,
        }
    }
    let Some(end) = cursor.checked_sub(1) else {
        return false;
    };
    // `end` is the last non-trivia byte; `fn` must end exactly there.
    let is_fn = text.as_bytes().get(end) == Some(&b'n')
        && end
            .checked_sub(1)
            .and_then(|i| text.as_bytes().get(i).copied())
            == Some(b'f');
    if !is_fn {
        return false;
    }
    end.checked_sub(2)
        .and_then(|i| text.as_bytes().get(i).copied())
        .is_none_or(|before| {
            !(before.is_ascii_alphanumeric() || !before.is_ascii()) && before != b'_'
        })
}

/// True when `body` mentions `owner_name` immediately followed by `(`.
///
/// A fallback for tests whose `calls` facts did not capture the call, e.g. a
/// path-qualified `crate_under_test::internal::inner(10, 3)`.
///
/// The boundary check rejects a longer identifier that merely ends in
/// `owner_name` (`compute_score(`), but deliberately does **not** reject a
/// preceding `.`. A receiver is not evidence of a different function: the
/// owner is frequently an impl method, and `ledger.apply(5)` is the only way a
/// test can call `Ledger::apply` at all. #3047 tried rejecting `.` to suppress
/// cross-crate `other.compute_hash(...)` matches and downgraded every
/// method-owner fixture from `direct_owner_call` to `owner_named_test`.
///
/// Cross-crate uniqueness still gates the package-prefix bypass. Same-crate
/// competing impls of one method name (`size_hint` on WhileSome vs
/// Combinations) stay `calls_owner` here and are demoted from
/// `direct_owner_call` by [`owner_call_relation_reason`] when the receiver
/// is not resolved to this impl (#4760). A receiver-qualified-only match
/// against a free-function owner demotes the same way (#7006): method-call
/// syntax can never resolve to a free function. Full `CallFact` receiver
/// fields remain #3727.
pub(in crate::analysis) fn body_contains_owner_call(body: &str, owner_name: &str) -> bool {
    if owner_name.is_empty() {
        return false;
    }
    let opaque = crate::analysis::extract::property_macros::opaque_property_macros(body);
    body.match_indices(owner_name).any(|(start, _)| {
        if opaque.iter().any(|item| item.range.contains(&start)) {
            return false;
        }
        let end = start.saturating_add(owner_name.len());
        let before_ok = start == 0
            || !body.as_bytes().get(start - 1).is_some_and(|byte| {
                (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || *byte == b'_'
            });
        let after_call = body
            .get(end..)
            .map(|tail| tail.trim_start().starts_with('('))
            .unwrap_or(false);
        before_ok && after_call
    })
}

/// Whether `test` invokes `owner_name` through a call site that spells the
/// owner itself — a bare `owner(..)` call, never a receiver-qualified
/// `other.owner(..)` or path-qualified `Type::owner(..)` spelling.
#[cfg(test)]
mod tests;
