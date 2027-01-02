use super::PythonFramework;
use super::assertion_selection::{PythonAssertionFocus, select_relevant_assertion};
use super::exception_variant::expected_builtins_outside;
use super::fixtures::literal_owner_instance_fixture;
use super::sink_alignment::AlignmentPrep;
use super::source_utils::normalized_path;
use super::{
    PrefixScan, PythonImport, PythonOracleShape, PythonOwner, PythonTest,
    first_python_string_literal, line_prefix_before, python_callee_start_has_boundary,
    python_prefix_hides_code, python_string_literal_value,
};
use crate::domain::{
    ExposureClass, OracleKind, OracleStrength, OwnerKind, ProbeFamily, RelatedTest,
};
use rayon::prelude::*;
use rustpython_parser::ast::{Expr, Ranged, Stmt};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::reexports;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

mod class_tie;
pub(super) use class_tie::class_no_related_test_names;
pub(super) mod rival_definition_modules;
pub(super) use rival_definition_modules::{RivalDefinitionModules, RivalDefinitionsForName};

#[cfg(test)]
mod assignment_counts_tests;
#[cfg(test)]
mod bound_receiver_tests;
#[cfg(test)]
mod class_tie_tests;
#[cfg(test)]
mod fstring_call_tests;
#[cfg(test)]
mod hidden_code_scan_tests;
#[cfg(test)]
mod import_time_caller_tests;
#[cfg(test)]
mod method_result_local_tests;
#[cfg(test)]
mod repair_receiver_tests;
#[cfg(test)]
mod rival_definition_modules_tests;
#[cfg(test)]
mod unread_test_may_reach_tests;
#[cfg(test)]
mod verify_command_tests;

mod built_objects;
mod dunder_entries;
mod dunder_protocol;
pub(super) mod import_time_calls;
pub(super) mod imported_module_calls;
#[cfg(test)]
mod imported_module_calls_tests;
mod keyword_binds;
pub(super) mod own_definitions;
mod project_names;
mod repair_receiver;
mod route_response;
mod route_response_bindings;
mod same_class_callers;
mod test_local_shadow;

mod method_entries;
pub(super) use dunder_entries::{
    PythonClassFacts, apply_class_facts, operator_entry_in_text_with_factories, with_entry,
};
pub(super) use dunder_protocol::body_exercises_dunder_protocol;
use imported_module_calls::method_named_only_on_other_modules;
#[cfg(test)]
pub(super) use project_names::apply_project_module_names;
use project_names::project_name_binds_rival_definition;
pub(super) use project_names::{
    ProjectNameIndex, apply_project_module_names_with, owner_defining_modules_for,
    owner_import_modules_for,
};
pub(super) use route_response::{
    apply_route_overlaps, rebinds_builtin_dict, route_decorator_lines,
    withdraw_dict_annotated_routes, workspace_registers_routes_indirectly,
    workspace_reshapes_responses,
};
pub(super) use route_response_bindings::{
    identified_inline_route_call, identified_route_response_names,
};
use test_local_shadow::test_local_module_shadows;
pub(super) use test_local_shadow::{
    TestLocalShadow, TestLocalShadowIndex, apply_test_local_shadows,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PythonRelationKind {
    SyntacticCall,
    ImportAliasCall,
    ApiClientRouteCall,
    /// The test calls the route's path and verb through a request client whose
    /// application is not established (#10110). Reach evidence only.
    ApiClientRouteUnidentifiedApp,
    /// The test requests, through Django's test client, a URL whose one route
    /// leads to the owner (`django_routes.rs`, #22527). Reach evidence only;
    /// the response is not compared with what the view changed.
    DjangoViewRequest,
    ConstructCall,
    ConstructorCall,
    LocalBinding,
    /// The test invokes a nested function the enclosing factory returned, by
    /// calling through the factory result inline (`optional(int)("")`, #21866).
    InlineFactoryReturn,
    /// The test reads a plain builtin `@property` owner as an attribute of a
    /// construction of its class, or of a local bound once to one
    /// (`property_read.rs`, #15490). Oracle-eligible, but only the strong
    /// exact read `property_read_credit` establishes lifts the owner's
    /// `decorator_indirection` limit.
    PropertyRead,
    DunderProtocol,
    ProtocolEntryCall,
    /// The test's assertion statically depends on an edited module-level
    /// constant, directly or through a module function it calls with literal
    /// arguments, and distinguishes the old and new values
    /// (`module_value.rs`, #9423, #12950).
    ModuleValueCall,
    /// A resolved module string reader returns different values, but the
    /// selected membership assertion accepts both (#12950).
    ModuleValueRead,
    SameStem,
    TestNameSimilarity,
    FixtureName,
    /// The test calls a same-module caller of the owner, and no test calls the
    /// owner itself (#4568). Reach evidence only; never an oracle.
    HelperOwnerCall,
    /// The test requests, through a client identified as the handler's own
    /// application, a route whose handler directly calls the owner (#14150).
    /// Reach evidence only; never an oracle: the response assertion is not
    /// shown to observe the helper's changed behavior.
    RouteHelperCall,
    /// The test calls a function of another module that imports and calls
    /// the owner, possibly through same-module callers on either side, and no
    /// test calls the owner itself (#12955). Reach evidence only; the
    /// classifier reads it as `static_unknown`, never a graded gap.
    CrossModuleCallerCall,
    /// The test names a pytest fixture whose body calls the owner (#4563).
    /// Reach evidence only; the fixture value is not an oracle.
    FixtureOwnerCall,
    /// The test passes the owner, a click command, to `CliRunner.invoke`
    /// (#9226). Reach evidence only; the command's output is not credited.
    CliRunnerInvoke,
    /// A literal stdlib runner reaches the changed entry guard or its call.
    RunModuleAsMain,
    /// The test compares a function annotation. No call or oracle credit.
    AnnotationRead,
    /// A direct owner call has an explicit sibling argument the reader cannot establish.
    UnreadCallArguments,
    ActivationLimited,
}

impl PythonRelationKind {
    fn rank(self) -> u8 {
        match self {
            Self::SyntacticCall => 5,
            Self::ImportAliasCall => 4,
            Self::ApiClientRouteCall => 4,
            Self::ApiClientRouteUnidentifiedApp | Self::DjangoViewRequest => 2,
            Self::ConstructCall => 4,
            Self::ConstructorCall => 4,
            Self::LocalBinding => 4,
            Self::InlineFactoryReturn => 4,
            Self::PropertyRead => 4,
            Self::DunderProtocol => 3,
            Self::ProtocolEntryCall => 4,
            Self::ModuleValueCall => 4,
            Self::ModuleValueRead => 4,
            Self::SameStem => 3,
            Self::TestNameSimilarity => 2,
            Self::FixtureName => 1,
            Self::FixtureOwnerCall => 2,
            Self::HelperOwnerCall => 2,
            Self::RouteHelperCall => 2,
            Self::CrossModuleCallerCall => 2,
            Self::CliRunnerInvoke | Self::RunModuleAsMain | Self::AnnotationRead => 2,
            Self::UnreadCallArguments | Self::ActivationLimited => 0,
        }
    }

    pub(super) fn uses_oracle(self) -> bool {
        matches!(
            self,
            Self::SyntacticCall
                | Self::ImportAliasCall
                | Self::ApiClientRouteCall
                | Self::ConstructCall
                | Self::ConstructorCall
                | Self::LocalBinding
                | Self::InlineFactoryReturn
                | Self::PropertyRead
                | Self::ProtocolEntryCall
                | Self::ModuleValueCall
                | Self::ModuleValueRead
        )
    }

    pub(super) fn is_uncertain(self) -> bool {
        !self.uses_oracle()
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::SyntacticCall => "syntactic_call",
            Self::ImportAliasCall => "import_alias_call",
            Self::ApiClientRouteCall => "api_client_route_call",
            Self::ApiClientRouteUnidentifiedApp => "api_client_route_unidentified_app",
            Self::DjangoViewRequest => "django_view_request",
            Self::ConstructCall => "construct_call",
            Self::ConstructorCall => "constructor_call",
            Self::LocalBinding => "local_binding",
            Self::InlineFactoryReturn => "inline_factory_return",
            Self::PropertyRead => "property_read",
            Self::DunderProtocol => "dunder_protocol",
            Self::ProtocolEntryCall => "protocol_entry_call",
            Self::ModuleValueCall => "module_value_call",
            Self::ModuleValueRead => "module_value_reader_call",
            Self::SameStem => "same_stem",
            Self::TestNameSimilarity => "test_name_similarity",
            Self::FixtureName => "fixture_name",
            Self::FixtureOwnerCall => "fixture_owner_call",
            Self::HelperOwnerCall => "helper_owner_call",
            Self::RouteHelperCall => "route_helper_call",
            Self::CrossModuleCallerCall => "cross_module_caller_call",
            Self::CliRunnerInvoke => "cli_runner_invoke",
            Self::RunModuleAsMain => "run_module_as_main",
            Self::AnnotationRead => "annotation_read",
            Self::UnreadCallArguments => "call_arguments_unestablished",
            Self::ActivationLimited => "test_activation_unestablished",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PythonRelatedCandidate<'a> {
    pub(super) test: &'a PythonTest,
    pub(super) relation: PythonRelationKind,
    /// The test calls this pure forwarder of the owner instead of the
    /// owner (`parse` in `def parse(s): return to_int(s)`), and its calls are
    /// read as owner calls (`caller_rows.rs`, #19203). `None` for every
    /// ordinary relation.
    pub(super) forwarder: Option<super::forwarder_rows::PythonForwarder<'a>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PythonRepairPlacement {
    pub(super) repair_action: &'static str,
    pub(super) suggested_test_file: String,
    pub(super) suggested_test_name: String,
    pub(super) suggested_test_line: Option<usize>,
    pub(super) suggested_test_node_id: Option<String>,
    pub(super) suggested_test_qualified_name: Option<String>,
    pub(super) verify_command: String,
    pub(super) verify_command_confidence: &'static str,
    pub(super) location_reason: &'static str,
    /// The selected test's always-taken early exit that hides its assertions
    /// (#19498): `path:line` and the `if` condition.
    pub(super) suggested_test_early_exit: Option<String>,
}

/// Owner-level candidates already computed in one diff run (#10750). They
/// depend only on the owner and the run's tests, so every changed line of an
/// owner shares one scan instead of repeating it per line. A memo belongs to
/// one `all_tests` slice; the lifetime ties its candidates to it.
#[derive(Default)]
pub(super) struct RelatedCandidateMemo<'a> {
    by_owner: HashMap<OwnerKey, Vec<PythonRelatedCandidate<'a>>>,
    /// The analysis root, to tell the projects of a monorepo apart.
    root: Option<PathBuf>,
    membership: HashMap<PathBuf, Rc<super::membership_activation::MembershipSites>>,
    helpers: HashMap<OwnerKey, Vec<HelperOwnerCallCandidate<'a>>>,
    dunder_index: Option<Rc<DunderOwnerIndex>>,
    cross_module_over_cap: HashMap<OwnerKey, bool>,
    caller_chain_cut: HashMap<OwnerKey, bool>,
    /// The file last asked about and where its owners stand (#20592).
    file_owners: Option<(PathBuf, std::ops::Range<usize>)>,
    alignment_preps: HashMap<OwnerKey, AlignmentPrep<'a>>,
    alignment_lookup: Option<Rc<TestLookup<'a>>>,
    table_readers: super::table_readers::TableReaderMemo,
    run_again: super::run_again_memo::RunAgainMemo,
    /// [`test_mention_text`] of every test, built on the first owner scan
    /// and shared by the rest (#12515).
    mention_texts: Option<Vec<String>>,
    /// The reading of code that leads from a test to an owner no test relates
    /// to (#21456), and its answer per owner. `None` outside a diff run.
    caller_reach_index: Option<super::caller_reach::CallerReachIndex<'a>>,
    caller_reach: HashMap<OwnerKey, Option<super::caller_reach::CallerReach>>,
}

pub(super) type OwnerKey = (PathBuf, usize, usize, String);

pub(super) fn owner_key(owner: &PythonOwner) -> OwnerKey {
    (
        owner.file.clone(),
        owner.start_line,
        owner.end_line,
        owner.qualified_name.clone(),
    )
}

impl<'a> RelatedCandidateMemo<'a> {
    /// Names the analysis root, so tests of other projects can be told apart.
    pub(super) fn tell_projects_apart_below(&mut self, root: &Path) {
        self.root = Some(root.to_path_buf());
    }

    /// Whether `owner_file` lies in the Python project of `test_file` (#23116).
    /// Tests at the root cover every project below it. Without a root nothing
    /// tells projects apart.
    pub(super) fn tested_project_holds(&self, test_file: &Path, owner_file: &Path) -> bool {
        self.root.as_deref().is_none_or(|root| {
            super::verify_interpreter::nested_project_dir(root, &normalized_path(test_file))
                .is_none_or(|project| owner_file.starts_with(project))
        })
    }

    /// The run's table-reader memo (#16975).
    pub(super) fn table_readers(&mut self) -> &mut super::table_readers::TableReaderMemo {
        &mut self.table_readers
    }

    /// The owner marked as running again inside one call, worked out once per
    /// function of the file (#20592).
    pub(super) fn marked_if_run_again(
        &mut self,
        owner: &PythonOwner,
        owners: &[PythonOwner],
        source: Option<&str>,
    ) -> Option<PythonOwner> {
        self.run_again.marked_if_run_again(owner, owners, source)
    }

    pub(super) fn candidates(
        &mut self,
        owner: &PythonOwner,
        all_tests: &'a [PythonTest],
    ) -> Vec<PythonRelatedCandidate<'a>> {
        let Self {
            by_owner,
            mention_texts,
            ..
        } = self;
        by_owner
            .entry(owner_key(owner))
            .or_insert_with(|| {
                let texts = mention_texts.get_or_insert_with(|| mention_texts_of(all_tests));
                related_test_candidates_with(owner, all_tests, Some(texts))
            })
            .clone()
    }

    /// [`helper_owner_call_candidates`] for the owner, once per run: an owner
    /// no test relates to directly otherwise rescans every test through each
    /// same-module caller on every changed line.
    pub(super) fn helper_candidates(
        &mut self,
        owner: &PythonOwner,
        owners: &[PythonOwner],
        all_tests: &'a [PythonTest],
    ) -> Vec<HelperOwnerCallCandidate<'a>> {
        let by_class = Rc::clone(
            self.dunder_index
                .get_or_insert_with(|| Rc::new(dunder_owner_index(owners))),
        );
        self.helpers
            .entry(owner_key(owner))
            .or_insert_with(|| {
                helper_owner_call_candidates_indexed(owner, owners, all_tests, Some(&by_class))
            })
            .clone()
    }

    /// [`cross_module_callers_exceed_cap`] for the owner, once per run
    /// (#12955): it scans every owner's imports, which repeated per changed
    /// line of an owner no test relates to would cost a workspace scan per line.
    pub(super) fn cross_module_over_cap(
        &mut self,
        owner: &PythonOwner,
        owners: &[PythonOwner],
    ) -> bool {
        *self
            .cross_module_over_cap
            .entry(owner_key(owner))
            .or_insert_with(|| cross_module_callers_exceed_cap(owner, owners))
    }

    pub(super) fn read_caller_reach(&mut self, index: super::caller_reach::CallerReachIndex<'a>) {
        self.caller_reach_index = Some(index);
    }

    /// A test file whose code leads to the owner, once per run (#21456).
    pub(super) fn caller_reach(
        &mut self,
        owner: &PythonOwner,
    ) -> Option<super::caller_reach::CallerReach> {
        let index = self.caller_reach_index.as_ref()?;
        self.caller_reach
            .entry(owner_key(owner))
            .or_insert_with(|| index.reach(owner))
            .clone()
    }

    /// [`helper_caller_chain_cut`] for the owner, once per run (#18927).
    pub(super) fn caller_chain_cut(&mut self, owner: &PythonOwner, owners: &[PythonOwner]) -> bool {
        *self
            .caller_chain_cut
            .entry(owner_key(owner))
            .or_insert_with(|| helper_caller_chain_cut(owner, owners))
    }

    /// The owner's sink-alignment prep, once per owner (#10914): the owner's
    /// import aliases across every test, which repeated per changed line was
    /// most of a large workspace's per-line cost. The test index it reads
    /// covers every test, so the run builds it once and every owner shares it.
    pub(super) fn alignment_prep(
        &mut self,
        owner: &PythonOwner,
        all_tests: &'a [PythonTest],
    ) -> &AlignmentPrep<'a> {
        self.alignment_preps
            .entry(owner_key(owner))
            .or_insert_with(|| {
                let lookup = self
                    .alignment_lookup
                    .get_or_insert_with(|| AlignmentPrep::lookup(all_tests));
                AlignmentPrep::with_lookup(owner, all_tests, Rc::clone(lookup))
            })
    }

    /// A file has one current and one previous revision in a diff run.
    /// Share their sites across owners and keep them available while the
    /// classifier borrows the alignment index.
    pub(super) fn membership_sites(
        &mut self,
        file: &Path,
    ) -> Rc<super::membership_activation::MembershipSites> {
        Rc::clone(self.membership.entry(file.to_owned()).or_default())
    }

    /// [`owners_around`](super::workspace::owners_around) of `file`, found
    /// once for all its changed lines (#20592). `owners` is the run's list.
    pub(super) fn owners_around<'o>(
        &mut self,
        file: &Path,
        owners: &'o [PythonOwner],
    ) -> &'o [PythonOwner] {
        if let Some((kept, range)) = &self.file_owners
            && kept == file
            && let Some(run) = owners.get(range.clone())
        {
            return run;
        }
        let run = super::workspace::owners_around(file, owners);
        let start = run
            .first()
            .and_then(|first| owners.iter().position(|owner| std::ptr::eq(owner, first)))
            .unwrap_or(0);
        self.file_owners = Some((file.to_path_buf(), start..start + run.len()));
        run
    }
}

// Full relation scans on this thread, so a test can pin one scan per owner
// rather than one per changed line (#10750).
#[cfg(test)]
thread_local! {
    pub(super) static RELATED_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// Helper-caller scans that ran on the rayon workers, so a test can pin the
// parallel path rather than only its result (#10914).
#[cfg(test)]
thread_local! {
    pub(super) static PARALLEL_HELPER_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Below this many tests the relation scan stays on the calling thread.
const PARALLEL_RELATION_MIN_TESTS: usize = 512;

/// Workspace sources for relation scans that must read package `__init__.py`
/// `__all__` during star-import reach (#22149).
pub(super) struct ClassifyRelationScope {
    pub(super) workspace_sources: Option<Arc<std::collections::HashMap<PathBuf, String>>>,
}

thread_local! {
    static CLASSIFY_RELATION_SCOPE: std::cell::RefCell<Option<Arc<ClassifyRelationScope>>> =
        const { std::cell::RefCell::new(None) };
}

/// Clears a relation scope installed for one workspace classify run.
pub(super) struct ClassifyRelationGuard {
    active: bool,
}

impl Drop for ClassifyRelationGuard {
    fn drop(&mut self) {
        if self.active {
            CLASSIFY_RELATION_SCOPE.with(|cell| {
                cell.replace(None);
            });
        }
    }
}

/// Install workspace sources for a classify run when no scope is active yet
/// (#22149). Skips cloning `sources` when a workspace pass already installed
/// the scope.
#[must_use]
pub(super) fn install_classify_relation_scope_if_needed(
    workspace_sources: Option<&std::collections::HashMap<PathBuf, String>>,
) -> ClassifyRelationGuard {
    let Some(sources) = workspace_sources else {
        return ClassifyRelationGuard { active: false };
    };
    if CLASSIFY_RELATION_SCOPE.with(|cell| cell.borrow().is_some()) {
        return ClassifyRelationGuard { active: false };
    }
    push_classify_relation_scope(Some(Arc::new(sources.clone())))
}

/// Install workspace sources once for a classify run (#22149).
#[must_use]
pub(super) fn push_classify_relation_scope(
    workspace_sources: Option<Arc<std::collections::HashMap<PathBuf, String>>>,
) -> ClassifyRelationGuard {
    if CLASSIFY_RELATION_SCOPE.with(|cell| cell.borrow().is_some()) {
        return ClassifyRelationGuard { active: false };
    }
    let scope = Arc::new(ClassifyRelationScope { workspace_sources });
    CLASSIFY_RELATION_SCOPE.with(|cell| {
        cell.replace(Some(scope));
    });
    ClassifyRelationGuard { active: true }
}

fn classify_relation_scope() -> Option<Arc<ClassifyRelationScope>> {
    CLASSIFY_RELATION_SCOPE.with(|cell| cell.borrow().clone())
}

fn with_classify_relation_scope<T>(
    scope: Option<Arc<ClassifyRelationScope>>,
    run: impl FnOnce() -> T,
) -> T {
    let Some(scope) = scope else {
        return run();
    };
    CLASSIFY_RELATION_SCOPE.with(|cell| {
        let prior = cell.replace(Some(scope));
        let outcome = run();
        cell.replace(prior);
        outcome
    })
}

pub(super) fn related_test_candidates<'a>(
    owner: &PythonOwner,
    all_tests: &'a [PythonTest],
) -> Vec<PythonRelatedCandidate<'a>> {
    related_test_candidates_with(owner, all_tests, None)
}

/// [`related_test_candidates`] with each test's [`test_mention_text`] at the
/// test's index in `mention_texts`, when the caller built them once for many
/// owners (#12515).
fn related_test_candidates_with<'a>(
    owner: &PythonOwner,
    all_tests: &'a [PythonTest],
    mention_texts: Option<&[String]>,
) -> Vec<PythonRelatedCandidate<'a>> {
    #[cfg(test)]
    RELATED_SCANS.with(|scans| scans.set(scans.get() + 1));
    let mention_texts = mention_texts.filter(|texts| texts.len() == all_tests.len());
    let relate = |(index, test): (usize, &'a PythonTest)| {
        let mention_text = mention_texts
            .and_then(|texts| texts.get(index))
            .map(String::as_str);
        related_test_relation_with(test, owner, mention_text).map(|relation| {
            PythonRelatedCandidate {
                test,
                relation: if super::test_activation::activation_control(test).is_some() {
                    PythonRelationKind::ActivationLimited
                } else {
                    relation
                },
                forwarder: None,
            }
        })
    };
    // Every changed line of a large workspace scans every test (#10750:
    // pandas, ~23k tests). The relation is per-test and pure, and the sort
    // below fixes the order, so a large scan runs on the rayon workers.
    let mut candidates: Vec<PythonRelatedCandidate<'a>> =
        if all_tests.len() >= PARALLEL_RELATION_MIN_TESTS {
            let token = crate::analysis::cancellation::current_token();
            let relation_scope = classify_relation_scope();
            all_tests
                .par_iter()
                .enumerate()
                .filter_map(|entry| {
                    crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                        with_classify_relation_scope(relation_scope.clone(), || relate(entry))
                    })
                })
                .collect()
        } else {
            all_tests.iter().enumerate().filter_map(relate).collect()
        };
    sort_related_candidates(&mut candidates);
    class_tie::list_tied_tests_first(&mut candidates, owner);
    candidates
}

/// Candidate order is owner-level and shared by every changed line of the
/// owner, so it has no changed family: it ranks by the strongest assertion
/// overall (focus `None`). Which assertion a row displays and the classifier
/// judges is the per-change selection in `related_tests_for_candidates`.
pub(super) fn sort_related_candidates(candidates: &mut [PythonRelatedCandidate<'_>]) {
    candidates.sort_by(|left, right| {
        right
            .relation
            .rank()
            .cmp(&left.relation.rank())
            .then_with(|| strongest_rank(right.test).cmp(&strongest_rank(left.test)))
            .then_with(|| left.test.file.cmp(&right.test.file))
            .then_with(|| left.test.name.cmp(&right.test.name))
    });
}

/// Order candidates for one changed line (#15292). Inside a run of
/// candidates that share relation and strongest-assertion rank, a test that
/// passes a keyword argument named like an owner parameter the changed line
/// reads (`max_age=10` for `if age > max_age:`) leads: first one that passes
/// it on a call spelled like the owner, then one that passes it on any other
/// call (a caller that forwards it). The incoming order is kept otherwise, so
/// the first row and the repair placement name a test that supplies the
/// changed input when one exists. Order only: no relation, oracle or class is
/// read from it.
///
/// `helper_row_names_attribute` is `Some(names)` for a reach-only helper row
/// (RIPR-SPEC-0201 item 5, #18345): whether its test names an attribute the
/// changed line reads. Inside a run, the helper rows that name one keep the
/// lead over those that do not, and the keyword order applies inside each
/// group; each helper row stays in a helper row's slot, so a direct row
/// keeps its place (#18375 review).
pub(super) fn prefer_candidates_passing_changed_parameters(
    candidates: &mut [PythonRelatedCandidate<'_>],
    owner: &PythonOwner,
    line_text: &str,
    old_line_text: Option<&str>,
    helper_row_names_attribute: &dyn Fn(&PythonTest) -> Option<bool>,
) {
    let names: Vec<&str> = owner
        .parameters
        .iter()
        .filter(|parameter| !parameter.positional_only)
        .map(|parameter| parameter.name.as_str())
        .filter(|name| !matches!(*name, "self" | "cls"))
        .filter(|name| {
            reads_python_name(line_text, name)
                || old_line_text.is_some_and(|old| reads_python_name(old, name))
        })
        .collect();
    if names.is_empty() || candidates.len() < 2 {
        return;
    }
    let owner_name = owner.name.rsplit('.').next().unwrap_or(&owner.name);
    // Only adjacent candidates of equal rank are reordered, so a rank that
    // moved after the owner-level sort does not move its row here.
    let rank = |candidate: &PythonRelatedCandidate<'_>| {
        (candidate.relation.rank(), strongest_rank(candidate.test))
    };
    for tie in candidates.chunk_by_mut(|left, right| rank(left) == rank(right)) {
        if tie.len() > 1 {
            tie.sort_by_cached_key(|candidate| {
                keyword_pass_order(&candidate.test.body_text, &names, owner_name)
            });
            keep_attribute_helper_rows_first(tie, helper_row_names_attribute);
        }
    }
}

/// Stably moves the helper rows whose test names a changed-line attribute
/// ahead of the other helper rows, within the slots helper rows already hold.
fn keep_attribute_helper_rows_first(
    tie: &mut [PythonRelatedCandidate<'_>],
    helper_row_names_attribute: &dyn Fn(&PythonTest) -> Option<bool>,
) {
    let slots: Vec<(usize, bool)> = tie
        .iter()
        .enumerate()
        .filter_map(|(slot, candidate)| {
            helper_row_names_attribute(candidate.test).map(|names| (slot, names))
        })
        .collect();
    if slots.iter().all(|(_, names)| *names) || slots.iter().all(|(_, names)| !*names) {
        return;
    }
    let mut rows: Vec<(bool, PythonRelatedCandidate<'_>)> = slots
        .iter()
        .filter_map(|&(slot, names)| tie.get(slot).map(|candidate| (names, *candidate)))
        .collect();
    rows.sort_by_key(|(names, _)| !*names);
    for (&(slot, _), (_, candidate)) in slots.iter().zip(rows) {
        if let Some(entry) = tie.get_mut(slot) {
            *entry = candidate;
        }
    }
}

/// Whether `text` mentions `name` as a bare name. An attribute of the same
/// spelling (`policy.max_age`) is another value, not the parameter.
fn reads_python_name(text: &str, name: &str) -> bool {
    let is_ident = |byte: u8| (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_';
    !name.is_empty()
        && text.match_indices(name).any(|(start, _)| {
            let before = &text.as_bytes()[..start];
            let attribute = before
                .iter()
                .rev()
                .find(|byte| !byte.is_ascii_whitespace())
                .is_some_and(|byte| *byte == b'.');
            !attribute
                && !before.last().is_some_and(|byte| is_ident(*byte))
                && !text
                    .as_bytes()
                    .get(start + name.len())
                    .is_some_and(|byte| is_ident(*byte))
        })
}

/// 0 when a call spelled like the owner (`unsign(...)`, `signer.unsign(...)`)
/// passes a keyword argument named one of `names`, 1 when only another call
/// does, 2 when none does. An unparseable body passes none.
fn keyword_pass_order(body_text: &str, names: &[&str], owner_name: &str) -> u8 {
    use rustpython_parser::ast::Expr;
    if !names
        .iter()
        .any(|name| super::mentions_python_name(body_text, name))
    {
        return 2;
    }
    let Ok(rustpython_parser::ast::Mod::Module(module)) =
        super::source_facts::parse_module_result(Path::new("<related-keywords>"), body_text)
    else {
        return 2;
    };
    let mut order = 2;
    super::module_constants::visit_exprs_in_statements(&module.body, &mut |expr| {
        let Expr::Call(call) = expr else {
            return;
        };
        let passes = call.keywords.iter().any(|keyword| {
            keyword
                .arg
                .as_ref()
                .is_some_and(|arg| names.contains(&arg.as_str()))
        });
        if !passes {
            return;
        }
        let on_owner = match call.func.as_ref() {
            Expr::Name(name) => name.id.as_str() == owner_name,
            Expr::Attribute(attribute) => attribute.attr.as_str() == owner_name,
            _ => false,
        };
        order = order.min(if on_owner { 0 } else { 1 });
    });
    order
}

/// Most caller hops followed from a changed helper (#4568, #12955, #18927).
/// A parser's leaf sits four or more bare-name calls below the entry point
/// its tests call (tomli: `loads`, `key_value_rule`, `parse_key_value_pair`,
/// `parse_value`, `parse_inline_table`), so the walk goes well past that;
/// each caller is visited once, which ends a recursive cycle.
pub(super) const MAX_HELPER_CALLER_DEPTH: usize = 12;

/// Most callers followed from one changed helper, over every hop (#18927).
/// Each one costs a scan of every test, so the walk stops here, nearest
/// callers first; [`helper_caller_chain_cut`] lets the classifier read an
/// owner no followed caller relates to a test as unresolved rather than as a
/// gap.
pub(super) const MAX_HELPER_CALLERS: usize = 64;

/// Most functions of other modules followed as direct callers of one changed
/// helper (#12955). Each one costs a scan of every test, so an owner a wide
/// workspace imports everywhere stops here; [`cross_module_callers_exceed_cap`]
/// lets the classifier read that owner as unresolved rather than as a gap.
pub(super) const MAX_CROSS_MODULE_CALLERS: usize = 32;

/// A weak `helper_owner_call` candidate and the caller the test calls
/// (`Version.__init__` for `_validate_epoch`).
#[derive(Clone)]
pub(super) struct HelperOwnerCallCandidate<'a> {
    pub(super) candidate: PythonRelatedCandidate<'a>,
    pub(super) caller: String,
    /// The functions between `caller` and the owner, in call order
    /// (`_modern` for `slugify` -> `_modern` -> `_truncate`, #17855); empty
    /// when `caller` calls the owner itself. Explanation only.
    pub(super) via: Vec<String>,
    /// The path from the test to the owner crosses into the owner's module
    /// from another module that imports it (#12955). Such reach is never
    /// graded: the classifier reads it as `static_unknown`.
    pub(super) cross_module: bool,
    /// The caller reaches the owner only by importing the owner's module,
    /// whose module-level statements call it (#18964): the test is related
    /// through the module import, not through a call the caller makes.
    pub(super) import_time: bool,
}

/// Tests that call a caller of a changed top-level helper, for an owner no
/// test calls itself (#4568). The caller list is bounded to
/// [`MAX_HELPER_CALLER_DEPTH`] hops of bare-name calls; the helper name must be
/// unique in its file, and a caller that rebinds the name or takes it as a
/// parameter makes no edge (`module_callees`). Every candidate is reach-only:
/// the relation never carries an oracle.
///
/// A hop stays in the file of the function it calls, except the first hop may
/// also enter from a top-level function of another module that binds the
/// owner through `from <owner module> import <name>` and bare-calls that
/// binding ([`cross_module_owner_binding`], #12955). A candidate reached that
/// way is `cross_module_caller_call`, and same-module callers are scanned first
/// so a test both reach keeps the same-module reading.
pub(super) fn helper_owner_call_candidates<'a>(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
) -> Vec<HelperOwnerCallCandidate<'a>> {
    helper_owner_call_candidates_indexed(owner, owners, all_tests, None)
}

/// Dunder methods of each (file, class), as positions in the run's owners.
/// Built once per run so a helper's reaching dunders are found without
/// scanning every owner (#13776).
pub(super) type DunderOwnerIndex = HashMap<(PathBuf, String), Vec<usize>>;

pub(super) fn dunder_owner_index(owners: &[PythonOwner]) -> DunderOwnerIndex {
    let mut by_class = DunderOwnerIndex::new();
    for (position, owner) in owners.iter().enumerate() {
        if !owner.class_path.is_empty() && dunder_method_class(owner).is_some() {
            by_class
                .entry((owner.file.clone(), owner.class_path.clone()))
                .or_default()
                .push(position);
        }
    }
    by_class
}

/// The same-class dunder owners whose `self.` call path reaches the method
/// `owner` (`__setitem__` for `Cache.getsizeof`, `__getitem__` for
/// `LFUCache.__touch`), or `None` for an owner no dunder is known to reach.
/// One caller of a changed helper: the caller, whether its path crossed a
/// module boundary (#12955), and the functions between it and the owner in
/// call order (#17855).
type HelperCaller<'o> = (&'o PythonOwner, bool, Vec<String>);

fn dunder_entry_callers<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
    by_class: Option<&DunderOwnerIndex>,
) -> Option<Vec<&'o PythonOwner>> {
    if owner.class_facts.dunder_entries.is_empty()
        || owner.class_path.is_empty()
        || !matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        )
        || is_dunder_name(&owner.name)
    {
        return None;
    }
    let wanted = |candidate: &PythonOwner| {
        candidate.file == owner.file
            && candidate.class_path == owner.class_path
            && owner.class_facts.dunder_entries.contains(&candidate.name)
            && dunder_method_class(candidate).is_some()
    };
    let callers: Vec<&PythonOwner> = match by_class {
        Some(by_class) => by_class
            .get(&(owner.file.clone(), owner.class_path.clone()))
            .into_iter()
            .flatten()
            .filter_map(|position| owners.get(*position))
            .filter(|candidate| wanted(candidate))
            .collect(),
        None => owners
            .iter()
            .filter(|candidate| wanted(candidate))
            .collect(),
    };
    (!callers.is_empty()).then_some(callers)
}

pub(super) fn helper_owner_call_candidates_indexed<'a>(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    by_class: Option<&DunderOwnerIndex>,
) -> Vec<HelperOwnerCallCandidate<'a>> {
    let mut found = class_or_module_helper_candidates(owner, owners, all_tests, by_class);
    // A method of a class nested in a class, through the enclosing class's
    // methods that enter it (`self.Parser.parse(...)`, #20581).
    let nested =
        same_class_callers::nested_class::nested_class_candidates(owner, owners, all_tests, &found);
    if !nested.is_empty() {
        found.extend(nested);
        sort_candidates(&mut found);
    }
    // A method a function of its module calls through an attribute of a
    // typed receiver (`out.flags.is_(...)`, #19633): the tests that reach
    // that function, for a test no other caller already related.
    // Then a function a method calls, reached through the functions that run
    // that method on an object they build (#21667).
    for chain in [
        receiver_attribute_caller_chain(owner, owners),
        method_entry_caller_chain(owner, owners),
    ] {
        if chain.callers.is_empty() {
            continue;
        }
        let mut scan = CallerScan::default();
        scan.seen.extend(found.iter().map(|helper| {
            (
                helper.candidate.test.file.as_path(),
                helper.candidate.test.qualified_name.as_str(),
            )
        }));
        let reached =
            push_candidates_from_callers(owner, chain.callers, all_tests, false, owners, scan)
                .found;
        found.extend(reached);
        sort_candidates(&mut found);
    }
    found
}

/// Whether a [`receiver_method_callees`] entry names `owner`. An unqualified
/// `Class.method` callee is trusted only when `caller_file` is `owner.file`;
/// an import-qualified `M::Class.method` must match `owner` under
/// [`import_source_module_matches_owner`].
fn receiver_import_method_callee_names_owner(
    callee: &str,
    owner: &PythonOwner,
    caller_file: &Path,
) -> bool {
    use super::receiver_attribute_calls::RECEIVER_IMPORT_CALLEE_SEP;

    let (qualified, source_module) = match callee.split_once(RECEIVER_IMPORT_CALLEE_SEP) {
        Some((module_path, rest)) => (rest, Some(module_path)),
        None => (callee, None),
    };
    if qualified != owner.qualified_name {
        return false;
    }
    let Some(module_path) = source_module else {
        return caller_file == owner.file;
    };
    let import = PythonImport {
        alias: String::new(),
        imported: owner.class_path.clone(),
        source_module: module_path.to_string(),
    };
    import_source_module_matches_owner(&import, owner, caller_file)
}

/// The functions of the owner's module that call the method `owner` through
/// an attribute of a typed receiver (`receiver_method_callees`, #19633), and
/// the callers the helper walk finds above each that is a top-level function
/// (`loads` for `create_dict_rule`). Reach only. The owner is a plain method
/// of a top-level class, the only owner of its qualified name in its file.
fn receiver_attribute_caller_chain<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> CallerChain<'o> {
    let mut chain = CallerChain {
        callers: Vec::new(),
        cut: false,
        rebound_unfollowed: false,
        method_caller: None,
    };
    if owner.owner_kind != Some(OwnerKind::Method)
        || owner.class_path.is_empty()
        || owner.class_path.contains('.')
        || owner.qualified_name != format!("{}.{}", owner.class_path, owner.name)
    {
        return chain;
    }
    let mut namesakes = 0usize;
    let mut direct: Vec<&'o PythonOwner> = Vec::new();
    for candidate in owners.iter().filter(|other| other.file == owner.file) {
        if candidate.qualified_name == owner.qualified_name {
            namesakes += 1;
        } else if candidate
            .class_facts
            .receiver_method_callees
            .iter()
            .any(|callee| receiver_import_method_callee_names_owner(callee, owner, &candidate.file))
        {
            direct.push(candidate);
        }
    }
    if namesakes != 1 {
        return chain;
    }
    for candidate in owners.iter().filter(|other| other.file != owner.file) {
        if !top_level_function(candidate) {
            continue;
        }
        if candidate
            .class_facts
            .receiver_method_callees
            .iter()
            .any(|callee| receiver_import_method_callee_names_owner(callee, owner, &candidate.file))
            && !direct.iter().any(|seen| std::ptr::eq(*seen, candidate))
        {
            direct.push(candidate);
        }
    }
    // Only a top-level function is a direct caller here. A method that makes
    // the call is matched by tests on its bare method name, which this
    // relation has no receiver check for, and its own callers are not walked;
    // it is left unfollowed, so the walk is not complete (review of #19633).
    // Above a direct caller the walk is the function owners' one, less the
    // methods it finds.
    let (direct, methods): (Vec<&'o PythonOwner>, Vec<&'o PythonOwner>) = direct
        .into_iter()
        .partition(|caller| top_level_function(caller));
    chain.rebound_unfollowed = !methods.is_empty();
    chain.method_caller = methods
        .iter()
        .map(|method| method.qualified_name.as_str())
        .min();
    let mut callers: Vec<HelperCaller<'o>> = direct
        .iter()
        .map(|caller| {
            let crossed = caller.file != owner.file;
            (*caller, crossed, Vec::new())
        })
        .collect();
    for caller in direct {
        let caller_crossed = caller.file != owner.file;
        if !helper_owner_is_unique_top_level_function(caller, owners) {
            // Which binding of the name a caller further up runs is not read.
            chain.rebound_unfollowed = true;
            continue;
        }
        let above = module_function_caller_chain(caller, owners, CallScope::Textual);
        chain.cut |= above.cut;
        chain.rebound_unfollowed |= above.rebound_unfollowed;
        for (further, crossed, via) in above.callers {
            if std::ptr::eq(further, owner)
                || callers
                    .iter()
                    .any(|(seen, _, _)| std::ptr::eq(*seen, further))
            {
                continue;
            }
            // The function walk takes a method that bare-calls `caller` and
            // matches tests on its method name. For this owner that is left
            // unfollowed like a direct method caller (review of #19636).
            if !top_level_function(further) {
                chain.rebound_unfollowed = true;
                let name = further.qualified_name.as_str();
                if chain.method_caller.is_none_or(|seen| name < seen) {
                    chain.method_caller = Some(name);
                }
                continue;
            }
            let through = via
                .into_iter()
                .chain(std::iter::once(caller.name.clone()))
                .collect();
            callers.push((further, caller_crossed || crossed, through));
        }
    }
    // Same-module callers first, so the cap drops a cross-module one first.
    callers.sort_by_key(|(_, crossed, _)| *crossed);
    if callers.len() > MAX_HELPER_CALLERS {
        callers.truncate(MAX_HELPER_CALLERS);
        chain.cut = true;
    }
    chain.callers = callers;
    chain
}

/// The functions that run a method calling the top-level function `owner` on
/// an object of a known class (#21667): `parse` returns `Parser().run(x)`, and
/// `run` calls `convert(x)`. This joins two walks that already exist and adds
/// no hop of its own: the methods the helper walk finds above `owner`, each
/// through a call its own scope makes, then the caller chain of that method
/// ([`receiver_attribute_caller_chain`]) under its conditions. The methods are
/// never callers again, so nothing is followed through a second object.
/// `via` always names the method, which keeps these rows ungraded reach.
fn method_entry_caller_chain<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> CallerChain<'o> {
    let mut chain = CallerChain {
        callers: Vec::new(),
        cut: false,
        rebound_unfollowed: false,
        method_caller: None,
    };
    // Most modules call no method this way; do not walk for them.
    if !top_level_function(owner)
        || owners
            .iter()
            .all(|other| other.class_facts.receiver_method_callees.is_empty())
        || !helper_owner_is_unique_top_level_function(owner, owners)
    {
        return chain;
    }
    for (method, _, via) in module_function_caller_chain(owner, owners, CallScope::Own).callers {
        if method.owner_kind != Some(OwnerKind::Method) || method.file != owner.file {
            continue;
        }
        let entries = receiver_attribute_caller_chain(method, owners);
        chain.cut |= entries.cut;
        chain.rebound_unfollowed |= entries.rebound_unfollowed;
        for (caller, crossed, above) in entries.callers {
            if std::ptr::eq(caller, owner)
                || chain
                    .callers
                    .iter()
                    .any(|(seen, _, _)| std::ptr::eq(*seen, caller))
            {
                continue;
            }
            let through = above
                .into_iter()
                .chain(std::iter::once(method.qualified_name.clone()))
                .chain(via.iter().cloned())
                .collect();
            chain.callers.push((caller, crossed, through));
        }
    }
    // Same-module callers first, so the cap drops a cross-module one first.
    chain.callers.sort_by_key(|(_, crossed, _)| *crossed);
    if chain.callers.len() > MAX_HELPER_CALLERS {
        chain.callers.truncate(MAX_HELPER_CALLERS);
        chain.cut = true;
    }
    chain
}

fn class_or_module_helper_candidates<'a>(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    by_class: Option<&DunderOwnerIndex>,
) -> Vec<HelperOwnerCallCandidate<'a>> {
    let found = own_class_or_module_helper_candidates(owner, owners, all_tests, by_class);
    if !found.is_empty() {
        return found;
    }
    let found = subclass_candidates(owner, owners, all_tests);
    if !found.is_empty() {
        return found;
    }
    built_objects::built_object_candidates(owner, owners, all_tests)
}

/// The tests that reach the method `owner` on an instance of a subclass that
/// inherits it (`String(...)` runs `Field.__init__`, which calls the owner).
/// Reach only, by the rules of the same-class relation, asked for the subclass.
fn subclass_candidates<'a>(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
) -> Vec<HelperOwnerCallCandidate<'a>> {
    let mut found: Vec<HelperOwnerCallCandidate<'a>> = Vec::new();
    for (inherited, callers) in same_class_callers::inherited_by_descendants(owner, owners) {
        let entries = callers
            .iter()
            .map(|caller| (caller, false, Vec::new()))
            .collect();
        for candidate in
            helper_candidates_from_callers(&inherited, entries, all_tests, false, owners)
        {
            let test = candidate.candidate.test;
            if !found
                .iter()
                .any(|seen| std::ptr::eq(seen.candidate.test, test))
                && same_class_callers::test_keeps_same_class_reach(
                    test,
                    &candidate.caller,
                    &inherited,
                    owners,
                    &callers,
                )
            {
                found.push(candidate);
            }
        }
    }
    sort_candidates(&mut found);
    found
}

fn own_class_or_module_helper_candidates<'a>(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    by_class: Option<&DunderOwnerIndex>,
) -> Vec<HelperOwnerCallCandidate<'a>> {
    // A function defined inside another, and called by it, runs whenever the
    // outer one does, so the callers of the outer one reach it too (#21240).
    if let Some(outer) = nested_reach_root_owner(owner, owners) {
        let mut found = class_or_module_helper_candidates(outer, owners, all_tests, by_class);
        for helper in &mut found {
            helper.via.push(outer.name.clone());
            // A route handler calls the outer function, not this one.
            if helper.candidate.relation == PythonRelationKind::RouteHelperCall {
                helper.candidate.relation = PythonRelationKind::HelperOwnerCall;
            }
        }
        return found;
    }
    // A method owner relates through the same-class methods that call it
    // (RIPR-SPEC-0201 slice 2), after any protocol dunder that reaches it.
    let same_class = same_class_callers::same_class_method_callers(owner, owners);
    let inherited = same_class_callers::inherited_method_callers(owner, owners);
    let dunders = dunder_entry_callers(owner, owners, by_class);
    let (callers, dunder_module_helper): (Vec<HelperCaller<'_>>, bool) =
        if dunders.is_some() || !same_class.is_empty() || !inherited.is_empty() {
            let mut callers: Vec<&PythonOwner> = dunders.unwrap_or_default();
            for caller in same_class.into_iter().chain(&inherited) {
                if !callers.iter().any(|seen| std::ptr::eq(*seen, caller)) {
                    callers.push(caller);
                }
            }
            (
                callers
                    .into_iter()
                    .map(|caller| (caller, false, Vec::new()))
                    .collect(),
                false,
            )
        } else if !helper_owner_is_unique_top_level_function(owner, owners) {
            return Vec::new();
        } else {
            let callers = module_function_callers_with_dunder_entries(
                owner,
                owners,
                by_class,
                CallScope::Textual,
            );
            (callers, true)
        };
    let method_callers = if dunder_module_helper {
        method_entries::method_entries(owner, owners, &callers)
    } else {
        Vec::new()
    };
    let import_time_callers = if dunder_module_helper {
        import_time_calls::import_time_callers(owner, owners, &callers)
    } else {
        Vec::new()
    };
    let mut found =
        helper_candidates_from_callers(owner, callers, all_tests, dunder_module_helper, owners);
    // Method owners, whether reached from a protocol dunder or a same-class
    // caller (#18332).
    if !dunder_module_helper && !owner.class_path.is_empty() {
        // #18332 review: the test must reach the owner's own class, not a
        // namesake caller on another class or a subclass that overrides the
        // owner, and must not patch the owner away.
        found.retain(|candidate| {
            same_class_callers::test_keeps_same_class_reach(
                candidate.candidate.test,
                &candidate.caller,
                owner,
                owners,
                &inherited,
            )
        });
    }
    if dunder_module_helper {
        let methods = method_entries::candidates(owner, method_callers, all_tests, owners, &found);
        found.extend(methods);
        let routed = route_scope_handler_candidates(owner, owners, all_tests, &found);
        found.extend(routed);
        let imported =
            import_time_candidates(owner, import_time_callers, all_tests, owners, &found);
        found.extend(imported);
        sort_candidates(&mut found);
    }
    found
}

/// The weak relation for the same-module owners whose tests import the
/// module that calls `owner` at import time (#18964), for a test no caller
/// already related. Reach-only like every helper relation; marked
/// `import_time` so the evidence names the module import, not a call.
fn import_time_candidates<'a>(
    owner: &PythonOwner,
    callers: Vec<HelperCaller<'_>>,
    all_tests: &'a [PythonTest],
    owners: &[PythonOwner],
    related: &[HelperOwnerCallCandidate<'a>],
) -> Vec<HelperOwnerCallCandidate<'a>> {
    if callers.is_empty() {
        return Vec::new();
    }
    let mut scan = CallerScan::default();
    scan.seen.extend(related.iter().map(|helper| {
        (
            helper.candidate.test.file.as_path(),
            helper.candidate.test.qualified_name.as_str(),
        )
    }));
    let mut found =
        push_candidates_from_callers(owner, callers, all_tests, false, owners, scan).found;
    for helper in &mut found {
        helper.import_time = true;
    }
    found
}

/// Candidates by test file, then test name.
fn sort_candidates(found: &mut [HelperOwnerCallCandidate<'_>]) {
    found.sort_by(|left, right| {
        left.candidate
            .test
            .file
            .cmp(&right.candidate.test.file)
            .then_with(|| left.candidate.test.name.cmp(&right.candidate.test.name))
    });
}

/// Callers of the owner within [`MAX_HELPER_CALLER_DEPTH`] hops and
/// [`MAX_HELPER_CALLERS`] callers, each visited once, each with
/// whether its path crossed into the owner's module from another module
/// (#12955). Same-module callers come first, at every hop. An edge is read
/// from the caller's textual list of callees, which counts a call anywhere
/// in its span, with one exception: a routed handler is followed only
/// through a call its own scope makes, as the route relation reads it
/// (#14150 review), and a callee defined `async def` only through a call
/// the caller awaits (#15882 review). A helper the handler only mentions
/// inside a nested definition it never invokes is not called by it, for
/// these relations as for the route relation; a test that calls the handler
/// itself keeps its relation where the handler does call the helper.
fn module_function_callers<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
    scope: CallScope,
) -> Vec<HelperCaller<'o>> {
    module_function_caller_chain(owner, owners, scope).callers
}

/// Which calls of a caller's body the walk follows in the caller's own file.
/// A routed handler is read by its own scope under either.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CallScope {
    /// Every bare call in the caller's text, nested scopes included: the
    /// over-approximation the test relations read.
    Textual,
    /// Only the calls the caller's own scope makes. A limit that names the
    /// caller as the route to the owner reads these, so a call inside a nested
    /// `def` that never runs does not support it (#19921).
    Own,
}

/// [`module_function_callers`], then each direct caller's same-class dunder
/// entries that reach it through an intermediate method (#17472, #17855,
/// #19921). Same ordering as [`class_or_module_helper_candidates`].
pub(super) fn module_function_callers_with_dunder_entries<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
    by_class: Option<&DunderOwnerIndex>,
    scope: CallScope,
) -> Vec<HelperCaller<'o>> {
    if !helper_owner_is_unique_top_level_function(owner, owners) {
        return Vec::new();
    }
    let mut callers = module_function_callers(owner, owners, scope);
    let mut dunders: Vec<HelperCaller<'_>> = Vec::new();
    for (caller, crossed, via) in &callers {
        for dunder in dunder_entry_callers(caller, owners, by_class).unwrap_or_default() {
            if !callers
                .iter()
                .any(|(seen, _, _)| std::ptr::eq(*seen, dunder))
                && !dunders
                    .iter()
                    .any(|(seen, _, _)| std::ptr::eq(*seen, dunder))
            {
                let through = std::iter::once(caller.name.clone())
                    .chain(via.iter().cloned())
                    .collect();
                dunders.push((dunder, *crossed, through));
            }
        }
    }
    callers.extend(dunders);
    callers.sort_by_key(|(_, crossed, _)| *crossed);
    callers
}

/// The callers [`module_function_callers`] follows, and whether a bound
/// stopped the walk while a caller it had not followed remained.
struct CallerChain<'o> {
    callers: Vec<HelperCaller<'o>>,
    cut: bool,
    /// A caller the walk did not follow because its name is bound more than
    /// once in its module. Which binding a caller of that name runs is not
    /// read, so a test further up may still reach the owner. Also set for a
    /// method that calls the owner through a typed receiver's attribute,
    /// which that walk does not follow (#19633).
    rebound_unfollowed: bool,
    /// That method, or one that bare-calls a function on the path, when
    /// there is one: the first by qualified name. Unlike a
    /// rebound name, the parse shows this call site, so an owner with no
    /// related test is not read as having no test path.
    method_caller: Option<&'o str>,
}

/// Whether the caller walk for `owner` stopped at [`MAX_HELPER_CALLER_DEPTH`]
/// or [`MAX_HELPER_CALLERS`] with a caller left unfollowed (#18927), or found
/// a method caller it does not follow ([`unfollowed_method_caller`]). A test
/// may reach the owner through that caller, so an owner with no related test
/// is not shown to have no test path.
pub(super) fn helper_caller_chain_cut(owner: &PythonOwner, owners: &[PythonOwner]) -> bool {
    (helper_owner_is_unique_top_level_function(owner, owners)
        && module_function_caller_chain(owner, owners, CallScope::Textual).cut)
        || {
            let chain = receiver_attribute_caller_chain(owner, owners);
            chain.cut || chain.method_caller.is_some()
        }
        || method_entry_caller_chain(owner, owners).cut
}

/// The method on a path to the method `owner` through an attribute of a
/// typed receiver that the caller walk does not follow (#19633), when there
/// is one: it makes that call itself or calls a function that leads to it. [`helper_caller_chain_cut`] is true then.
pub(super) fn unfollowed_method_caller<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> Option<&'o str> {
    receiver_attribute_caller_chain(owner, owners).method_caller
}

/// Whether the caller walk for `owner` left any caller unfollowed: at a bound
/// ([`helper_caller_chain_cut`]) or at a function whose name its module binds
/// more than once. The second is no named limit, since the usual reading is
/// that the replacement runs, but it is not shown either, so a rule that
/// needs every path to the owner enumerated must not treat the walk as
/// complete (review of #19080).
pub(super) fn helper_caller_walk_incomplete(owner: &PythonOwner, owners: &[PythonOwner]) -> bool {
    if !helper_owner_is_unique_top_level_function(owner, owners) {
        let chain = receiver_attribute_caller_chain(owner, owners);
        return chain.cut || chain.rebound_unfollowed;
    }
    let chain = module_function_caller_chain(owner, owners, CallScope::Textual);
    let entries = method_entry_caller_chain(owner, owners);
    chain.cut || chain.rebound_unfollowed || entries.cut || entries.rebound_unfollowed
}

fn module_function_caller_chain<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
    scope: CallScope,
) -> CallerChain<'o> {
    let cross_module_entries: Vec<&PythonOwner> = {
        let entries = cross_module_callers(owner, owners);
        if entries.len() > MAX_CROSS_MODULE_CALLERS {
            Vec::new()
        } else {
            entries
        }
    };
    // Positions of the owners of each file, in owner order: a hop reads only
    // the files its frontier names, so a deep walk does not rescan the
    // workspace once per hop.
    let mut by_file: HashMap<&Path, Vec<usize>> = HashMap::new();
    for (position, caller) in owners.iter().enumerate() {
        if !caller.is_module_owner() && caller.owner_kind.is_some() {
            by_file
                .entry(caller.file.as_path())
                .or_default()
                .push(position);
        }
    }
    let cross_module_positions: HashSet<usize> = owners
        .iter()
        .enumerate()
        .filter(|(_, candidate)| {
            cross_module_entries
                .iter()
                .any(|entry| std::ptr::eq(*entry, *candidate))
        })
        .map(|(position, _)| position)
        .collect();
    // (file the name is bound in, bare name, path crossed a module boundary,
    // the functions between that name and the owner in call order)
    let mut frontier: Vec<(&Path, &str, bool, Vec<String>)> =
        vec![(owner.file.as_path(), &owner.name, false, Vec::new())];
    let mut callers: Vec<HelperCaller<'o>> = Vec::new();
    let mut followed: HashSet<usize> = HashSet::new();
    let mut cut = false;
    let mut rebound_unfollowed = false;
    // One hop past the bound is read only to learn whether the bound cut a
    // caller off; nothing it finds is followed.
    for hop in 0..=MAX_HELPER_CALLER_DEPTH {
        let at_owner = frontier
            .iter()
            .any(|(file, name, _, _)| *file == owner.file.as_path() && *name == owner.name);
        let mut positions: Vec<usize> = frontier
            .iter()
            .filter_map(|(file, _, _, _)| by_file.get(file))
            .flatten()
            .copied()
            .collect();
        if at_owner {
            positions.extend(cross_module_positions.iter().copied());
        }
        positions.sort_unstable();
        positions.dedup();
        let mut same_module: Vec<(usize, HelperCaller<'o>)> = Vec::new();
        let mut crossing: Vec<(usize, HelperCaller<'o>)> = Vec::new();
        for position in positions {
            let Some(caller) = owners.get(position) else {
                continue;
            };
            if std::ptr::eq(caller, owner)
                || (caller.file == owner.file && caller.name == owner.name)
                || followed.contains(&position)
            {
                continue;
            }
            let same_file_edge = frontier
                .iter()
                .filter(|(file, name, _, _)| {
                    caller.file.as_path() == *file
                        && caller.name != *name
                        && ((caller.module_callees.iter().any(|callee| callee == name)
                            && calls_in_own_scope(
                                caller,
                                // A bare name reaches a top-level function of
                                // that file, not a method that spells the same.
                                by_file
                                    .get(file)
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|position| owners.get(*position))
                                    .find(|bound| top_level_function(bound) && bound.name == *name),
                                name,
                                scope,
                            ))
                            || calls_through_local_alias(caller, name))
                })
                // The edge that never crossed a module boundary wins; among
                // equals, the first frontier entry names the path.
                .min_by_key(|(_, _, crossed, _)| *crossed)
                .map(|(file, name, crossed, via)| (*crossed, *file, *name, via));
            if let Some((crossed, callee_file, callee, callee_via)) = same_file_edge {
                // The functions between this caller and the owner: the
                // callee it calls, then that callee's own path. Empty when it
                // calls the owner itself (#17855).
                let calls_owner = callee_file == owner.file.as_path()
                    && callee == owner.name.as_str()
                    && callee_via.is_empty();
                let via: Vec<String> = if calls_owner {
                    Vec::new()
                } else {
                    std::iter::once(callee.to_string())
                        .chain(callee_via.iter().cloned())
                        .collect()
                };
                if crossed {
                    // Past a module boundary only a top-level function is a
                    // caller: a test's bare `name(` call is not shown to reach
                    // a method of another module (Devin review of #13890).
                    if top_level_function(caller) {
                        crossing.push((position, (caller, true, via)));
                    }
                } else {
                    same_module.push((position, (caller, false, via)));
                }
            } else if at_owner
                && cross_module_positions.contains(&position)
                && calls_the_imported_helper_in_own_scope(caller, owner, owners)
            {
                crossing.push((position, (caller, true, Vec::new())));
            }
        }
        let mut next = Vec::new();
        for (position, (caller, crossed, via)) in same_module.into_iter().chain(crossing) {
            if hop == MAX_HELPER_CALLER_DEPTH || callers.len() == MAX_HELPER_CALLERS {
                cut = true;
                break;
            }
            followed.insert(position);
            // Only a top-level function is callable by bare name again, and
            // only while its name still resolves to it: a second `def` of
            // that name or a later module-level binding replaces it, so a
            // caller of the name runs the replacement, which need not reach
            // the owner (Devin review of #19080). The caller itself stays
            // recorded, as on main: a test that calls it by name is still
            // related.
            // A module whose bindings cannot be enumerated (`*`: a star
            // import, say) is no evidence that this name was replaced, so
            // its functions are followed as before.
            let bound_once = !module_shows_rebound(caller, &caller.name)
                && by_file
                    .get(caller.file.as_path())
                    .into_iter()
                    .flatten()
                    .filter_map(|position| owners.get(*position))
                    .filter(|other| top_level_function(other) && other.name == caller.name)
                    .count()
                    == 1;
            if top_level_function(caller) && !bound_once {
                rebound_unfollowed = true;
            }
            if top_level_function(caller) && bound_once {
                next.push((
                    caller.file.as_path(),
                    caller.name.as_str(),
                    crossed,
                    via.clone(),
                ));
            }
            callers.push((caller, crossed, via));
        }
        if cut || next.is_empty() {
            break;
        }
        frontier = next;
    }
    // Every same-module caller, at any hop, is scanned before any caller on a
    // path that crossed a module boundary, so a test both reach keeps the
    // same-module reading (the fold credits the first caller).
    callers.sort_by_key(|(_, crossed, _)| *crossed);
    CallerChain {
        callers,
        cut,
        rebound_unfollowed,
        method_caller: None,
    }
}

/// Whether `caller` calls `name` through a local alias its own scope binds
/// (`parse = parse_basic` then `parse(...)`, #19035), a reach edge like a bare
/// call. A routed handler is not followed this way: the route relation reads
/// its own awaited calls, which an alias does not show.
fn calls_through_local_alias(caller: &PythonOwner, name: &str) -> bool {
    caller.route_paths.is_empty() && caller.alias_callees.iter().any(|callee| callee == name)
}

/// Whether `caller` may be followed through the bare call of `name` that its
/// textual list shows. A routed handler is followed only when its own scope
/// makes that call, and awaits it where the callee is a coroutine function, a
/// reading that can only withhold. Under [`CallScope::Textual`] any other
/// owner keeps the textual list, which over-approximates: a call that owner
/// makes only in a nested scope is followed still.
fn calls_in_own_scope(
    caller: &PythonOwner,
    callee: Option<&PythonOwner>,
    name: &str,
    scope: CallScope,
) -> bool {
    (scope == CallScope::Textual && caller.route_paths.is_empty())
        || calls_in_own_scope_awaited(caller, callee, name)
}

/// Whether a bare `name(` inside `caller` cannot name the module-level function
/// `name`, because a scope that encloses `caller` binds `name` as a parameter,
/// assignment, walrus target, or nested `def`/`class` (#19678). `global` and
/// `nonlocal` leave bindings unknown and name nothing.
pub(super) fn enclosing_function_shadows_bare_name(
    caller: &PythonOwner,
    name: &str,
    owners: &[PythonOwner],
) -> bool {
    let mut scope = caller.qualified_name.as_str();
    loop {
        if let Some(enclosing) = owners.iter().find(|owner| {
            owner.file == caller.file
                && owner.owner_kind == Some(OwnerKind::Function)
                && owner.qualified_name == scope
        }) && enclosing_function_scope_binds_name(enclosing, name, owners)
        {
            return true;
        }
        let Some((parent, _)) = scope.rsplit_once('.') else {
            break;
        };
        scope = parent;
    }
    false
}

fn enclosing_function_scope_binds_name(
    scope: &PythonOwner,
    name: &str,
    owners: &[PythonOwner],
) -> bool {
    if scope
        .parameters
        .iter()
        .any(|parameter| parameter.name == name)
    {
        return true;
    }
    if scope
        .class_facts
        .bound_names
        .as_ref()
        .is_some_and(|names| names.iter().any(|bound| bound == name))
    {
        return true;
    }
    let nested = format!("{}.{}", scope.qualified_name, name);
    owners
        .iter()
        .any(|owner| owner.file == scope.file && owner.qualified_name == nested)
}

/// Whether the routed handler `caller` calls `name` in its own scope, and
/// awaits that call where `callee` is defined `async def`: the body of a
/// coroutine function runs only through an awaited call, and a call the
/// handler does not await only constructs the coroutine (#15882 review).
fn calls_in_own_scope_awaited(
    caller: &PythonOwner,
    callee: Option<&PythonOwner>,
    name: &str,
) -> bool {
    caller
        .route_scope_callees
        .iter()
        .any(|callee_name| callee_name == name)
        && callee.is_none_or(|callee| {
            !is_coroutine_function(callee)
                || caller
                    .route_scope_awaited_callees
                    .iter()
                    .any(|awaited| awaited == name)
        })
}

/// Whether `owner` is defined `async def`, so that a call of it runs its body
/// only once awaited.
fn is_coroutine_function(owner: &PythonOwner) -> bool {
    owner
        .decorators
        .iter()
        .any(|decorator| decorator == "async_def")
}

/// [`calls_in_own_scope`] for a caller in another module, which names the
/// owner by the binding its own module gives it.
fn calls_the_imported_helper_in_own_scope(
    caller: &PythonOwner,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    caller.route_paths.is_empty() || caller_directly_calls_owner(caller, owner, owners)
}

fn helper_candidates_from_callers<'a>(
    owner: &PythonOwner,
    callers: Vec<HelperCaller<'_>>,
    all_tests: &'a [PythonTest],
    dunder_module_helper: bool,
    owners: &[PythonOwner],
) -> Vec<HelperOwnerCallCandidate<'a>> {
    push_candidates_from_callers(
        owner,
        callers,
        all_tests,
        dunder_module_helper,
        owners,
        CallerScan::default(),
    )
    .found
}

/// What one scan of the callers collects: the tests already credited, by
/// file and name, and the candidates found. With `route_requests_only`, a
/// test is related only when it requests one of the caller's routes.
#[derive(Default)]
struct CallerScan<'a> {
    route_requests_only: bool,
    /// The callers are methods, and a test is related only when it calls one
    /// on a receiver of its class ([`method_entries`]).
    bound_methods_only: bool,
    seen: std::collections::HashSet<(&'a Path, &'a str)>,
    found: Vec<HelperOwnerCallCandidate<'a>>,
}

/// The route relation for the routed handlers whose own scope calls the
/// owner, when the textual caller list does not make them callers (#14150
/// review). A decorator of a nested definition is not read as a call by the
/// textual list, and a comprehension target that shares the helper's name
/// hides the helper from it, while the parse shows the handler itself calls
/// the helper. Only a test that requests one of the handler's routes is
/// related, through the route relation alone; a test a caller already
/// related keeps that caller.
fn route_scope_handler_candidates<'a>(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &'a [PythonTest],
    related: &[HelperOwnerCallCandidate<'a>],
) -> Vec<HelperOwnerCallCandidate<'a>> {
    let callers: Vec<HelperCaller<'_>> = owners
        .iter()
        .filter(|caller| {
            !std::ptr::eq(*caller, owner)
                && !caller.route_paths.is_empty()
                && module_bindings_enumerated(owner)
                && module_bindings_enumerated(caller)
                && caller_directly_calls_owner(caller, owner, owners)
        })
        .map(|caller| (caller, false, Vec::new()))
        .collect();
    if callers.is_empty() {
        return Vec::new();
    }
    let scan = CallerScan {
        route_requests_only: true,
        bound_methods_only: false,
        seen: related
            .iter()
            .map(|candidate| {
                (
                    candidate.candidate.test.file.as_path(),
                    candidate.candidate.test.qualified_name.as_str(),
                )
            })
            .collect(),
        found: Vec::new(),
    };
    push_candidates_from_callers(owner, callers, all_tests, true, owners, scan).found
}

/// The candidates of `callers`, each with whether its path crossed a module
/// boundary, added to the scan unless it already holds the test.
fn push_candidates_from_callers<'a>(
    owner: &PythonOwner,
    callers: Vec<HelperCaller<'_>>,
    all_tests: &'a [PythonTest],
    dunder_module_helper: bool,
    owners: &[PythonOwner],
    mut scan: CallerScan<'a>,
) -> CallerScan<'a> {
    let route_requests_only = scan.route_requests_only;
    let bound_methods_only = scan.bound_methods_only;
    let CallerScan { seen, found, .. } = &mut scan;
    let token = crate::analysis::cancellation::current_token();
    for (caller, cross_module, via) in callers {
        // The relation is per-test and pure, so a large workspace scans it
        // on the rayon workers; the first caller to reach a test still wins
        // because the fold below runs in caller and test order (pandas: one
        // changed helper scanned ~23k tests serially per caller).
        // A test an earlier caller already credited keeps that caller, so skip
        // its relation check.
        let related = |test: &'a PythonTest| {
            !seen.contains(&(test.file.as_path(), test.qualified_name.as_str()))
                && ((dunder_module_helper && dunder_protocol_helper_call(test, caller, owners))
                    || related_test_relation(test, caller).is_some_and(|relation| {
                        relation.uses_oracle() || relation == PythonRelationKind::CliRunnerInvoke
                    }))
                && (!bound_methods_only
                    || same_class_callers::test_calls_method_entry(test, caller, owners))
        };
        let reached: Vec<&'a PythonTest> = if all_tests.len() >= PARALLEL_RELATION_MIN_TESTS {
            #[cfg(test)]
            PARALLEL_HELPER_SCANS.with(|scans| scans.set(scans.get() + 1));
            all_tests
                .par_iter()
                .filter(|test| {
                    crate::analysis::cancellation::with_optional_token(token.as_ref(), || {
                        related(test)
                    })
                })
                .collect()
        } else {
            all_tests.iter().filter(|test| related(test)).collect()
        };
        // An identified route request reaches a helper only when the routed
        // handler calls it directly (#14150): one hop, resolved through the
        // handler module's own binding of the owner. A handler further away
        // keeps the generic caller reading. The caller-side facts are
        // loop-invariant, so they are read once per caller.
        let route_caller = !caller.route_paths.is_empty()
            && module_bindings_enumerated(owner)
            && module_bindings_enumerated(caller)
            && caller_directly_calls_owner(caller, owner, owners);
        for test in reached {
            let by_route_request =
                related_test_relation(test, caller) == Some(PythonRelationKind::ApiClientRouteCall);
            // A request that another route of the application answers as well
            // may never reach this caller, so a relation that rests on that
            // request alone is withheld: the route relation and the generic
            // caller relations with it (#14150 review). A test that calls the
            // caller itself keeps its relation.
            if by_route_request && caller.route_dispatch_ambiguous {
                continue;
            }
            if route_requests_only && !by_route_request {
                continue;
            }
            if seen.insert((test.file.as_path(), test.qualified_name.as_str())) {
                let via_route = route_caller && by_route_request;
                found.push(HelperOwnerCallCandidate {
                    candidate: PythonRelatedCandidate {
                        test,
                        relation: if super::test_activation::activation_control(test).is_some() {
                            PythonRelationKind::ActivationLimited
                        } else if via_route {
                            PythonRelationKind::RouteHelperCall
                        } else if cross_module {
                            PythonRelationKind::CrossModuleCallerCall
                        } else {
                            PythonRelationKind::HelperOwnerCall
                        },
                        forwarder: None,
                    },
                    caller: if (cross_module || via_route) && caller.file != owner.file {
                        format!(
                            "{} ({})",
                            caller.qualified_name,
                            normalized_path(&caller.file)
                        )
                    } else {
                        caller.qualified_name.clone()
                    },
                    // A route request reaches only a handler that calls the
                    // owner itself (#14150).
                    via: if via_route { Vec::new() } else { via.clone() },
                    cross_module: cross_module && !via_route,
                    import_time: false,
                });
            }
        }
    }
    sort_candidates(found);
    scan
}

/// Whether `caller` calls `owner` itself, under the name its own module
/// binds the owner to: the bare name in the owner's file, or the exact
/// `from <owner module> import <name>` binding elsewhere (#14150, #12955).
/// Reads the caller's own scope, so a call inside a nested `def` or `lambda`
/// body, which runs only if the caller invokes it, is not a direct call; and
/// an `async def` owner only through a call the caller awaits.
fn caller_directly_calls_owner(
    caller: &PythonOwner,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    let name = if caller.file == owner.file {
        Some(owner.name.as_str())
    } else {
        cross_module_owner_binding(caller, owner, owners)
    };
    name.is_some_and(|name| calls_in_own_scope_awaited(caller, Some(owner), name))
}

fn top_level_function(candidate: &PythonOwner) -> bool {
    candidate.owner_kind == Some(OwnerKind::Function)
        && candidate.class_path.is_empty()
        && candidate.qualified_name == candidate.name
}

/// Whether the function's module shows `name` bound again. A module whose
/// bindings cannot be enumerated (a star import, or any spelling of `setattr`,
/// `__dict__` or `eval`) is no evidence that it replaces this name, so only a
/// rebinding the parse shows counts: enough for a relation that is reach only
/// (#21238). Credit needs [`module_bindings_enumerated`] too.
fn module_shows_rebound(function: &PythonOwner, name: &str) -> bool {
    let facts = &function.class_facts;
    facts
        .module_rebound_names
        .iter()
        .chain(facts.opaque_module_rebound_names.iter())
        .any(|rebound| rebound == name)
}

/// Whether every module-scope binding of the function's file is known.
pub(super) fn module_bindings_enumerated(function: &PythonOwner) -> bool {
    !function
        .class_facts
        .module_rebound_names
        .iter()
        .any(|name| name == "*")
}

/// The owner is a top-level function, the only one of its name in its file,
/// and nothing its module shows binds that name again.
pub(super) fn helper_owner_is_unique_top_level_function(
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    top_level_function(owner)
        // A later module-level binding (`is_adult = lambda ...`) replaces the
        // definition, so a route that calls the name runs the replacement,
        // not this function (#14150).
        && !module_shows_rebound(owner, &owner.name)
        && owners
            .iter()
            .filter(|other| {
                other.file == owner.file && other.name == owner.name && top_level_function(other)
            })
            .count()
            == 1
}

/// The local name a function of another module binds the owner to, when that
/// binding is exact (#12955): a `from M import <owner>` (aliased or not) whose
/// `M` is the owner's module by [`import_source_module_matches_owner`], the
/// only import in scope that binds that local name, and no top-level `def` or
/// `class` of the caller's file of the same name and no module-level binding
/// that may rebind it (`is_adult = lambda ...` after the import, #14150).
/// Anything else, including a plain `import M` read as `M.owner(...)` or a
/// star import, makes no edge.
pub(super) fn cross_module_owner_binding<'o>(
    caller: &'o PythonOwner,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> Option<&'o str> {
    if caller.file == owner.file {
        return None;
    }
    let mut bindings = caller.imports.iter().filter(|import| {
        import.imported == owner.name
            && import_source_module_matches_owner(import, owner, &caller.file)
    });
    let import = bindings.next()?;
    if bindings.next().is_some() {
        return None;
    }
    let local = import.alias.as_str();
    let rebound = caller
        .imports
        .iter()
        .filter(|other| other.alias == local)
        .count()
        != 1
        || module_shows_rebound(caller, local)
        || owners.iter().any(|other| {
            other.file == caller.file
                && other.name == local
                && other.class_path.is_empty()
                && other.qualified_name == other.name
        });
    (!rebound).then_some(local)
}

/// Top-level functions of other modules that bare-call an exact binding of
/// the owner (#12955), in workspace order. The binding is a module-level
/// import ([`cross_module_owner_binding`]) or one in the function's own body
/// ([`calls_owner_through_local_import`], #19926). A method is not an entry
/// here: a test's bare call of its name is not shown to reach it, so methods
/// are read by [`method_entries`]. Empty unless the owner is a unique
/// top-level function of its file.
pub(super) fn cross_module_callers<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> Vec<&'o PythonOwner> {
    if !helper_owner_is_unique_top_level_function(owner, owners) {
        return Vec::new();
    }
    owners
        .iter()
        .filter(|caller| {
            top_level_function(caller) && calls_owner_from_other_module(caller, owner, owners)
        })
        .collect()
}

/// Whether `caller`, in another module, calls the owner through an exact
/// binding of it or of its module.
fn calls_owner_from_other_module(
    caller: &PythonOwner,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    cross_module_owner_binding(caller, owner, owners)
        .is_some_and(|local| caller.module_callees.iter().any(|callee| callee == local))
        || calls_owner_through_local_import(caller, owner)
        || cross_module_attribute_binding(caller, owner, owners)
            .is_some_and(|spelled| caller.module_attribute_callees.contains(&spelled))
}

/// Whether `caller`, in another file, calls the owner through a `from <owner
/// module> import <owner> [as local]` of its own body that nothing else in it
/// binds (`local_import_callees`, #19926): the import's source module must
/// name the owner under [`import_source_module_matches_owner`], as for a
/// module-level import. Such a local shadows any module-level binding of the
/// same name, so the module's own bindings do not matter here.
fn calls_owner_through_local_import(caller: &PythonOwner, owner: &PythonOwner) -> bool {
    caller.file != owner.file
        && caller.local_import_callees.iter().any(|import| {
            import.imported == owner.name
                && import_source_module_matches_owner(import, owner, &caller.file)
        })
}

/// The `module.owner` spelling a function of another module calls the owner
/// by, when its file binds the owner's module to exactly one local name
/// (#17854): `from pkg import matrix`, `import matrix` or `import pkg.matrix
/// as m`, where the whole dotted module is one of the owner's module paths
/// under the provenance rules of [`import_source_module_matches_owner`]. A
/// package re-export is not followed. No edge when another import
/// binds the same local, when a module-level statement may rebind it, or
/// when the caller's file defines a top-level `def` or `class` of that name.
/// A dotted receiver (`pkg.matrix.delta(`) makes no edge.
pub(super) fn cross_module_attribute_binding(
    caller: &PythonOwner,
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> Option<String> {
    if caller.file == owner.file {
        return None;
    }
    let modules = owner_import_modules_for(owner, &caller.file);
    let mut bindings = caller.imports.iter().filter(|import| {
        // The whole dotted module the import binds: `pkg.matrix` for both
        // `from pkg import matrix` and `import pkg.matrix as m`.
        let module = if import.source_module.is_empty() {
            import.imported.clone()
        } else {
            format!("{}.{}", import.source_module, import.imported)
        };
        modules.contains(&module) && module_name_identifies_owner_for(owner, &module, &caller.file)
    });
    let import = bindings.next()?;
    if bindings.next().is_some() {
        return None;
    }
    let local = import.alias.as_str();
    let rebound = local.contains('.')
        || caller
            .imports
            .iter()
            .filter(|other| other.alias == local)
            .count()
            != 1
        || module_shows_rebound(caller, local)
        || owners.iter().any(|other| {
            other.file == caller.file
                && other.name == local
                && other.class_path.is_empty()
                && other.qualified_name == other.name
        });
    (!rebound).then(|| format!("{local}.{}", owner.name))
}

/// More functions of other modules call the owner than
/// [`helper_owner_call_candidates`] follows, so none of them were (#12955).
pub(super) fn cross_module_callers_exceed_cap(owner: &PythonOwner, owners: &[PythonOwner]) -> bool {
    cross_module_callers(owner, owners).len() > MAX_CROSS_MODULE_CALLERS
        || method_entries::other_module_methods(owner, owners).len() > MAX_CROSS_MODULE_CALLERS
}

fn package_init_source_for_module<'a>(
    sources: &'a std::collections::HashMap<PathBuf, String>,
    source_module: &str,
) -> Option<(&'a Path, &'a str)> {
    sources.iter().find_map(|(path, source)| {
        (path.file_name() == Some(std::ffi::OsStr::new("__init__.py"))
            && owner_module_paths(path)
                .iter()
                .any(|module| module == source_module))
        .then_some((path.as_path(), source.as_str()))
    })
}

/// Whether `from <package> import *` names the owner's parent package, not a
/// same-last-segment package elsewhere (#22149).
fn star_import_names_owner_package(
    import: &PythonImport,
    owner: &PythonOwner,
    test_file: &Path,
) -> bool {
    if import.imported != "*" || import.source_module.is_empty() {
        return false;
    }
    let parent_init = owner.file.parent().map(|dir| dir.join("__init__.py"));
    let Some(parent_init) = parent_init else {
        return false;
    };
    owner_module_paths(&parent_init)
        .iter()
        .any(|module| module == &import.source_module)
        && module_name_identifies_owner_for(owner, &import.source_module, test_file)
}

/// Whether a star import of `import.source_module` binds a submodule name that
/// `may_reach` and that the package's `__all__` exports (#22149).
fn star_import_binds_package_submodule(
    import: &PythonImport,
    owner: &PythonOwner,
    test_file: &Path,
) -> bool {
    if !star_import_names_owner_package(import, owner, test_file) {
        return false;
    }
    let Some(stem) = owner.file.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    let Some(scope) = classify_relation_scope() else {
        return false;
    };
    let Some(sources) = scope.workspace_sources.as_deref() else {
        return false;
    };
    let Some(parent_init) = owner.file.parent().map(|dir| dir.join("__init__.py")) else {
        return false;
    };
    let Some((init_path, init_source)) =
        package_init_source_for_module(sources, &import.source_module)
    else {
        return false;
    };
    init_path == parent_init.as_path()
        && reexports::star_declares_name(init_path, init_source, stem)
}

fn star_import_submodule_receiver(
    import: &PythonImport,
    owner: &PythonOwner,
    test_file: &Path,
) -> Option<String> {
    if !star_import_binds_package_submodule(import, owner, test_file) {
        return None;
    }
    owner
        .file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| *stem != "__init__")
        .map(str::to_string)
}

/// Whether a later import or assignment shadows a star-exported submodule name
/// for this owner, so star reach must not credit the owner (#22149).
fn star_exported_owner_submodule_shadowed(
    test: &PythonTest,
    star_import: &PythonImport,
    owner: &PythonOwner,
) -> bool {
    let Some(stem) = owner.file.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    if stem == "__init__" {
        return false;
    }
    star_import_names_owner_package(star_import, owner, &test.file)
        && star_exported_submodule_shadowed(test, star_import, stem)
}

/// Unread reach via package `__all__` star export of the owner's submodule (#22149).
fn star_package_submodule_unread_reach(
    import: &PythonImport,
    owner: &PythonOwner,
    test: &PythonTest,
) -> bool {
    if import.imported != "*" || test.constant_rebinding.assigns_attribute(&owner.name) {
        return false;
    }
    star_import_binds_package_submodule(import, owner, &test.file)
        && !star_exported_owner_submodule_shadowed(test, import, owner)
}

/// Whether a test in a file `is_read_file` does not name may reach the owner
/// unseen (#21846): it binds the owner, a name of its module that `may_reach`
/// it, or the whole module (`getattr(m, "check")`), or imports a module that
/// imports the owner's module, directly or through further modules. A method,
/// a lambda, a table or a constant there may call the owner with an input no
/// direct test call shows (`Service().run(5)` calling `check(0, 5)`). The
/// caller walks above follow functions only.
pub(super) fn unread_test_may_reach_owner(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    all_tests: &[PythonTest],
    may_reach: impl Fn(&str) -> bool,
    is_read_file: impl Fn(&Path) -> bool,
) -> bool {
    let unread: Vec<&PythonTest> = all_tests
        .iter()
        .filter(|test| !is_read_file(&test.file))
        .collect();
    if unread.is_empty() {
        return false;
    }
    // `import m`, `from pkg import m`.
    let binds_module = |import: &PythonImport, modules: &[String]| {
        if import.source_module.is_empty() {
            modules.contains(&import.imported)
        } else {
            modules.contains(&format!("{}.{}", import.source_module, import.imported))
        }
    };
    let imports_from = |imports: &[PythonImport], file: &Path, target: &PythonOwner| {
        let modules = owner_import_modules_for(target, file);
        imports.iter().any(|import| {
            modules.contains(&import.source_module)
                || binds_module(import, &modules)
                || (import.imported == target.name
                    && target.reexport_modules.contains(&import.source_module))
        })
    };
    // `from m import *` binds the owner and all else the module defines (#21863).
    if unread.iter().any(|test| {
        let modules = owner_import_modules_for(owner, &test.file);
        test.imports.iter().any(|import| {
            let source = &import.source_module;
            binds_module(import, &modules)
                || (may_reach(&import.imported) && modules.contains(source))
                || (import.imported == "*"
                    && (modules.contains(source) || owner.reexport_modules.contains(source))
                    && !star_exported_owner_submodule_shadowed(test, import, owner))
                || star_package_submodule_unread_reach(import, owner, test)
        })
    }) {
        return true;
    }
    // One owner of each file stands for its module; every owner of a file
    // carries the file's imports.
    let mut files = HashSet::from([owner.file.as_path()]);
    let mut remaining: Vec<&PythonOwner> = owners
        .iter()
        .filter(|other| files.insert(other.file.as_path()))
        .collect();
    let mut frontier = vec![owner];
    while let Some(target) = frontier.pop() {
        let (importers, others): (Vec<_>, Vec<_>) = remaining
            .into_iter()
            .partition(|other| imports_from(&other.imports, &other.file, target));
        remaining = others;
        if importers.iter().any(|importer| {
            unread
                .iter()
                .any(|test| imports_from(&test.imports, &test.file, importer))
        }) {
            return true;
        }
        frontier.extend(importers);
    }
    false
}

fn same_package_factory_callees_for_dunder(
    test: &PythonTest,
    caller: &PythonOwner,
    owners: &[PythonOwner],
) -> Vec<String> {
    let Some(class) = dunder_method_class(caller) else {
        return Vec::new();
    };
    let top_class = class.split_once('.').map_or(class, |(top, _)| top);
    let factories = owners
        .iter()
        .filter(|factory| {
            caller.ambiguous_src_modules.is_empty()
                && factory.file.parent() == caller.file.parent()
                && factory.class_path.is_empty()
                && factory.owner_kind == Some(OwnerKind::Function)
                && factory.qualified_name == factory.name
                && factory
                    .module_callees
                    .iter()
                    .any(|callee| callee == top_class)
                && factory.class_facts.direct_class_return.as_deref() == Some(top_class)
                && (factory.file == caller.file
                    || factory.imports.iter().any(|import| {
                        import.imported == top_class
                            && module_contains_owner(&import.source_module, caller)
                    }))
                && owners
                    .iter()
                    .filter(|other| {
                        other.file == factory.file
                            && other.owner_kind == Some(OwnerKind::Function)
                            && other.class_path.is_empty()
                            && other.qualified_name == factory.qualified_name
                    })
                    .count()
                    == 1
        })
        .collect::<Vec<_>>();
    factories
        .iter()
        .flat_map(|factory| {
            let mut callees = module_callees_named(test, factory, &factory.name, true);
            if callees.is_empty()
                && factories
                    .iter()
                    .filter(|other| other.name == factory.name)
                    .count()
                    == 1
                && !test_binds_local(test, &factory.name)
                && !test.imports.iter().any(|import| {
                    import.alias == factory.name
                        || (import.alias == "*"
                            && !module_contains_owner(&import.source_module, factory))
                })
            {
                callees.push(factory.name.clone());
            }
            callees
        })
        .collect()
}

/// A test protocol-invocation path to a dunder that calls a module-level
/// helper. The import identifies the caller's module, and an asserted operator
/// operand must be a bound instance of that class or a uniquely named
/// same-package factory whose imports and single direct class return identify
/// it. The resulting `helper_owner_call` relation never carries an oracle:
/// `duration1 + duration2` can reach `Duration.__add__`, and through its bare
/// call graph `fquotmod`, without promoting it to `exposed`.
/// Whether a test assertion runs the dunder through protocol syntax on a
/// receiver the same checks accept as the owner's class or a validated factory
/// (#13776, #19921 module-helper limit).
pub(super) fn dunder_protocol_helper_call(
    test: &PythonTest,
    caller: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    let Some(class) = dunder_method_class(caller) else {
        return false;
    };
    let top_class = class.split_once('.').map_or(class, |(top, _)| top);
    let class_reaches_caller = test_references_owner_class(test, caller, class)
        || test.imports.iter().any(|import| {
            (import.imported == top_class || import.imported == "*")
                && module_contains_owner(&import.source_module, caller)
                && !test_rebinds_import_alias(test, &import.alias)
                && test
                    .imports
                    .iter()
                    .filter(|other| other.alias == import.alias)
                    .count()
                    == 1
        });
    if !class_reaches_caller {
        return false;
    }
    protocol_entry_in_body_with_factories(
        test,
        caller,
        Some(&same_package_factory_callees_for_dunder(
            test, caller, owners,
        )),
    )
}

/// Whether a test would run a reaching dunder for the module-helper
/// `dynamic_dispatch` limit: the strict [`dunder_protocol_helper_call`] path,
/// and for unmodeled binary dunders an asserted operator on a validated factory
/// when the test only imports the owner module (#19921).
pub(super) fn module_helper_dunder_test_gate(
    test: &PythonTest,
    dunder: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    if dunder_protocol_helper_call(test, dunder, owners) {
        return true;
    }
    let Some(class) = dunder_method_class(dunder) else {
        return false;
    };
    if !test_may_reach_owner_class(test, dunder, class)
        || dunder_protocol::dunder_protocol_use(&test.body_text, &dunder.name).is_some()
    {
        return false;
    }
    protocol_entry_in_body_with_factories(
        test,
        dunder,
        Some(&same_package_factory_callees_for_dunder(
            test, dunder, owners,
        )),
    )
}

pub(super) fn strongest_rank(test: &PythonTest) -> u8 {
    select_relevant_assertion(&test.assertions, None)
        .assertion()
        .map_or(0, |assertion| assertion.oracle_strength.rank())
}

/// The public related-test rows for one owner, each projecting the assertion
/// relevant to `focus` (#5572). `focus` is the changed line's family; `None`
/// only for owner-level surfaces that have no changed line.
pub(super) fn find_related_tests(
    owner: &PythonOwner,
    all_tests: &[PythonTest],
    focus: Option<&PythonAssertionFocus>,
) -> Vec<RelatedTest> {
    related_tests_for_candidates(&related_test_candidates(owner, all_tests), focus)
}

/// Project already-matched candidates to public rows, in candidate order.
/// The row's oracle is the assertion [`select_relevant_assertion`] picks for
/// `focus`, the same identity every other consumer of that test judges.
pub(super) fn related_tests_for_candidates(
    candidates: &[PythonRelatedCandidate<'_>],
    focus: Option<&PythonAssertionFocus>,
) -> Vec<RelatedTest> {
    candidates
        .iter()
        .map(|candidate| {
            let selected = candidate
                .relation
                .uses_oracle()
                .then(|| select_relevant_assertion(&candidate.test.assertions, focus).assertion())
                .flatten();
            let (oracle_kind, oracle_strength, oracle) = match selected {
                Some(assertion) => (
                    assertion.oracle_kind.clone(),
                    assertion.oracle_strength.clone(),
                    Some(assertion.text.clone()),
                ),
                // Parameterization is input evidence, never an oracle (#5571);
                // a test whose assertions all observe another family has no
                // oracle for this change either (#5572).
                None => (OracleKind::Unknown, OracleStrength::Unknown, None),
            };
            RelatedTest {
                name: candidate.test.name.clone(),
                file: candidate.test.file.clone(),
                line: candidate.test.line,
                oracle,
                oracle_kind,
                oracle_strength,
                relation_reason: None,
                relation_confidence: None,
                miss: None,
                miss_support: None,
                role: crate::domain::RelatedTestRole::Contributing,
            }
        })
        .collect()
}

pub(super) fn verify_command_for_test(test: &PythonTest) -> Option<String> {
    verify_command_for_test_on(test, cfg!(windows))
}

/// [`verify_command_for_test`] with the host made explicit so both shell
/// grammars are testable anywhere (#4378 pattern).
pub(super) fn verify_command_for_test_on(test: &PythonTest, windows: bool) -> Option<String> {
    // The public pointer is the real prompt. The generated function name is
    // not a pytest node in either a text file or a Python docstring.
    if test.doctest_example {
        return None;
    }
    // The runner selects an inherited test through the module that collects
    // it, not the one its body is written in (#17852).
    let path = normalized_path(test.collected_file());
    match test.framework {
        PythonFramework::Pytest => {
            let node = test.qualified_name.replace('.', "::");
            // #8752: the quoting grammar must match the host's default shell
            // or the suggested command fails for exactly the paths that need
            // quoting. On Windows the node id sits inside the quotes: cmd
            // only strips surrounding quotes when an argument both starts and
            // ends with one, so `pytest "path"::test` would hand pytest the
            // quote bytes as part of the file name. A token with bytes cmd
            // or PowerShell expand inside double quotes gets no command.
            crate::domain::python_pytest_verify_display(&path, &node, windows)
        }
        PythonFramework::Unittest => {
            crate::domain::python_unittest_verify_display(&path, &test.qualified_name, windows)
        }
    }
}

/// Whether `candidate` may start a repair for `method_owner`. A textual
/// method call can relate another class's method of the same name, so a
/// syntactic or import-alias relation counts only when the test calls the
/// method on a receiver bound to the owner's class (#11058, #18811).
/// Protocol and constructor relations have their own identity checks.
fn candidate_runs_method_owner(
    candidate: &PythonRelatedCandidate<'_>,
    method_owner: Option<&PythonOwner>,
) -> bool {
    let Some(owner) = method_owner.filter(|_| {
        matches!(
            candidate.relation,
            PythonRelationKind::SyntacticCall | PythonRelationKind::ImportAliasCall
        )
    }) else {
        return true;
    };
    // A module whose bindings cannot be enumerated (a star import, a
    // `globals()` write) may rebind the owner class out of sight, so it gets
    // no runnable repair target (#18806 review).
    !candidate.test.constant_rebinding.module_opaque
        && owner
            .qualified_name
            .rsplit_once('.')
            .is_some_and(|(class, method)| {
                repair_receiver::test_calls_method_on_repair_bound_receiver(
                    candidate.test,
                    owner,
                    class,
                    method,
                )
            })
}

/// Whether `owner` is a method whose oracle-eligible related tests all fail
/// the bound-receiver filter of the repair placement: each one calls a
/// method of that name on a receiver ripr cannot tie to the owner's class.
/// No such test can be named as the one to strengthen (#19943). Wording
/// only: the relations, the class and the placement are unchanged.
pub(super) fn python_method_owner_has_no_bound_test(
    owner: &PythonOwner,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return false;
    }
    let mut eligible = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .peekable();
    eligible.peek().is_some()
        && eligible.all(|candidate| !candidate_runs_method_owner(candidate, Some(owner)))
}

/// `raised_chain` is the changed raise's builtin class and its ancestors
/// ([`super::exception_variant::raised_builtin_chain`]), when known.
pub(super) fn python_repair_placement(
    class: &ExposureClass,
    owner: Option<&PythonOwner>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    repair_family: &ProbeFamily,
    raised_chain: Option<&[String]>,
) -> Option<PythonRepairPlacement> {
    let method_owner = owner.filter(|owner| {
        matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        )
    });
    // #19942: a test that builds a class whose method or construction is
    // replaced where it is imported may never run the changed code.
    if method_owner.is_some_and(|owner| owner.class_facts.replaced_at_import) {
        return None;
    }
    let error_path = matches!(repair_family, ProbeFamily::ErrorPath);
    repair_placement_from(
        class,
        related_candidates,
        method_owner,
        error_path.then_some(raised_chain),
        cfg!(windows),
    )
}

/// [`python_repair_placement`] for a known owner: a method finding keeps
/// no card when another module of the owner's import closure can replace
/// the method under a run-time name (`repair_blocked_by_runtime_rewrite`,
/// #19982). The finding itself stays `weakly_exposed`. The owner is carried
/// to the final placement so the bound-receiver filter (#11058) still
/// applies on this path.
pub(super) fn python_repair_placement_for_owner(
    class: &ExposureClass,
    owner: Option<&PythonOwner>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    repair_family: &ProbeFamily,
    raised_chain: Option<&[String]>,
) -> Option<PythonRepairPlacement> {
    if owner.is_some_and(|owner| owner.class_facts.repair_blocked_by_runtime_rewrite) {
        return None;
    }
    python_repair_placement(
        class,
        owner,
        related_candidates,
        repair_family,
        raised_chain,
    )
}

/// [`python_repair_placement`] with the host made explicit so both shell
/// grammars are testable anywhere (#4378 pattern).
#[cfg(test)]
pub(super) fn python_repair_placement_on(
    class: &ExposureClass,
    related_candidates: &[PythonRelatedCandidate<'_>],
    method_owner: Option<&PythonOwner>,
    windows: bool,
) -> Option<PythonRepairPlacement> {
    repair_placement_from(class, related_candidates, method_owner, None, windows)
}

/// The placement producer. The target is the first runnable oracle relation,
/// except for an error-path repair (`prefer_exception_test`, #17436). A
/// related test with no exception assertion calls the owner on a path that
/// does not raise, so adding an exception assertion to it cannot observe the
/// changed raise. That repair targets the first runnable test whose exception
/// assertion is still broad, else the first one with any exception assertion,
/// else the first runnable relation. Selection only: it changes no relation,
/// oracle or class.
///
/// `prefer_exception_test` is `Some` for an error-path repair, holding the
/// changed raise's builtin class chain when known. An exception assertion
/// that expects only untouched builtins outside that chain cannot catch the
/// raise, so a `match=` added there can never observe it (#19813); it is
/// not counted. When every exception assertion is of that kind, no existing
/// test can be strengthened to see the change and there is no placement.
///
/// `method_owner` is the changed owner when it is a method or class method:
/// a syntactic or import-alias call relation then yields a runnable repair
/// only when the test calls the method on a receiver bound to the owner's
/// class (#11058, #18811).
fn repair_placement_from(
    class: &ExposureClass,
    related_candidates: &[PythonRelatedCandidate<'_>],
    method_owner: Option<&PythonOwner>,
    prefer_exception_test: Option<Option<&[String]>>,
    windows: bool,
) -> Option<PythonRepairPlacement> {
    if !matches!(class, ExposureClass::WeaklyExposed) {
        return None;
    }
    let runnable: Vec<_> = related_candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        // A textual method call can relate an entirely different receiver to the
        // change. Keep that evidence row, but choose a runnable repair only if
        // the test calls this owner's method. Protocol and constructor relations
        // have their own identity checks. Declared and derived receivers may
        // start a repair here that they could not support as `exposed`
        // evidence (`repair_receiver.rs`, #18811).
        .filter(|candidate| candidate_runs_method_owner(candidate, method_owner))
        .filter_map(|candidate| {
            verify_command_for_test_on(candidate.test, windows).map(|command| (candidate, command))
        })
        .collect();
    // Exception assertions only; `Some(true)` when one already pins its error
    // strongly. That pin did not credit this change, so it observes another
    // raise (a sibling message of the same type); a test whose exception
    // assertion is still broad is the one to strengthen first.
    let raised_chain = prefer_exception_test.flatten();
    let cannot_catch = |test: &PythonTest, assertion_text: &str| {
        let Some(expected) =
            raised_chain.and_then(|chain| expected_builtins_outside(assertion_text, chain))
        else {
            return false;
        };
        let rebinding = &test.constant_rebinding;
        !rebinding.module_opaque
            && expected.iter().all(|class| {
                !rebinding.rebinds(class)
                    && !rebinding.module_bound.contains(class)
                    && test
                        .imports
                        .iter()
                        .all(|import| import.alias != *class && import.imported != "*")
            })
    };
    let exception_assertions = |test: &PythonTest| {
        test.assertions
            .iter()
            .filter(|assertion| assertion.oracle_shape == PythonOracleShape::ExceptionAssertion)
            .count()
    };
    let exception_pin = |test: &PythonTest| {
        let mut exceptions = test
            .assertions
            .iter()
            .filter(|assertion| assertion.oracle_shape == PythonOracleShape::ExceptionAssertion)
            .filter(|assertion| !cannot_catch(test, &assertion.text))
            .peekable();
        exceptions.peek()?;
        Some(exceptions.any(|assertion| assertion.oracle_strength == OracleStrength::Strong))
    };
    let selected = match prefer_exception_test {
        Some(_) => {
            let catching = runnable
                .iter()
                .position(|(candidate, _)| exception_pin(candidate.test) == Some(false))
                .or_else(|| {
                    runnable
                        .iter()
                        .position(|(candidate, _)| exception_pin(candidate.test).is_some())
                });
            let any_exception = runnable
                .iter()
                .any(|(candidate, _)| exception_assertions(candidate.test) > 0);
            match catching {
                Some(index) => index,
                // #19813: every exception assertion expects a class that
                // cannot catch the raise; none of these tests can see it.
                None if any_exception => return None,
                None => 0,
            }
        }
        None => 0,
    };
    let (candidate, verify_command) = runnable.into_iter().nth(selected)?;
    // An inherited test is edited in one module and run through another
    // (#17852); a placement names one file for both, so withhold it rather
    // than send the repair to a later, weaker relation (#6650).
    if candidate.test.collected_from.is_some() {
        return None;
    }
    let path = normalized_path(&candidate.test.file);
    // Public rows use bare names, so two classes/frameworks in one file can
    // share the same file/name identity. Carry the selected source line only
    // where consumers need it to distinguish those rows.
    let suggested_test_line = related_candidates
        .iter()
        .filter(|other| {
            other.test.name == candidate.test.name && normalized_path(&other.test.file) == path
        })
        .nth(1)
        .map(|_| candidate.test.line);
    let suggested_test_early_exit = candidate
        .test
        .taken_exit
        .as_ref()
        .map(|exit| format!("{path}:{} `if {}:`", exit.line, exit.condition));
    match candidate.test.framework {
        PythonFramework::Pytest => {
            let node = candidate.test.qualified_name.replace('.', "::");
            let node_id = format!("{path}::{node}");
            Some(PythonRepairPlacement {
                repair_action: "strengthen_existing_test",
                suggested_test_file: path,
                suggested_test_name: candidate.test.name.clone(),
                suggested_test_line,
                suggested_test_node_id: Some(node_id),
                suggested_test_qualified_name: candidate
                    .test
                    .qualified_name
                    .contains('.')
                    .then(|| candidate.test.qualified_name.clone()),
                verify_command,
                verify_command_confidence: "high",
                location_reason: "strengthen existing weak pytest relation",
                suggested_test_early_exit,
            })
        }
        PythonFramework::Unittest => Some(PythonRepairPlacement {
            repair_action: "strengthen_existing_test",
            suggested_test_file: path,
            suggested_test_name: candidate.test.name.clone(),
            suggested_test_line,
            suggested_test_node_id: None,
            suggested_test_qualified_name: Some(candidate.test.qualified_name.clone()),
            verify_command,
            verify_command_confidence: "high",
            location_reason: "strengthen existing weak unittest relation",
            suggested_test_early_exit,
        }),
    }
}

pub(super) fn related_test_relation(
    test: &PythonTest,
    owner: &PythonOwner,
) -> Option<PythonRelationKind> {
    related_test_relation_with(test, owner, None)
}

/// [`related_test_relation`], reading the name pre-check from the test's
/// prebuilt [`test_mention_text`] when there is one.
fn related_test_relation_with(
    test: &PythonTest,
    owner: &PythonOwner,
    mention_text: Option<&str>,
) -> Option<PythonRelationKind> {
    let mentions = |name: &str| match mention_text {
        Some(text) => text.contains(name),
        None => test_text_mentions(test, name),
    };
    // Most of a large workspace's tests never spell the owner's name; for
    // them the full scan below (route parsing, fixture views, import
    // matching) is pure cost (#10914: pandas scans ~23k tests per changed
    // owner).
    // A click subcommand is reached through its group, so the test spells the
    // group instead (`cli_subcommand.rs`).
    if let Some(name) = name_anchor(owner)
        && !mentions(name)
        && !nested_reach_root(owner).is_some_and(|root| mentions(root.name))
        && !enclosing_factory_return_root(owner).is_some_and(|root| mentions(root.name))
        && !owner
            .cli_subcommand
            .as_ref()
            .is_some_and(|subcommand| mentions(&subcommand.group))
        && !super::decorator_guidance::model_validator_class(owner)
            .is_some_and(|class| mentions(class_top(class)))
        // A request names the view's URL, not the view.
        && !requests_django_view(test, owner)
    {
        debug_assert_eq!(
            related_test_relation_scan(test, owner),
            None,
            "a test that never spells `{name}` related to it"
        );
        return None;
    }
    related_test_relation_scan(test, owner)
}

/// The bare name a test calls or imports to run the enclosing function of a
/// nested owner (`outer` for `outer.inner`). `None` when the nested function
/// sits inside a class: its parent is then a method (`Box.render`) or a def
/// local to one, and a bare `render(...)` or `from m import render` names a
/// module function of the same name, not that parent (#19074). The qualified
/// parent (`Box.render(...)`) is still matched by the callers.
fn nested_parent_bare_name<'a>(owner: &PythonOwner, parent: &'a str) -> Option<&'a str> {
    owner
        .class_path
        .is_empty()
        .then(|| parent.rsplit('.').next().unwrap_or(parent))
}

/// The name every relation of `owner` needs the test to spell, or `None` when
/// a relation can hold without it: a module owner (reached through its module
/// path), a dunder method (reached by operator, builtin or construction) and
/// a routed handler (reached by URL).
fn name_anchor(owner: &PythonOwner) -> Option<&str> {
    (!owner.name.is_empty()
        && !owner.is_module_owner()
        && !is_dunder_name(&owner.name)
        && dunder_method_class(owner).is_none()
        && owner.route_paths.is_empty())
    .then_some(owner.name.as_str())
}

/// Whether `name` occurs anywhere a relation reads source text: the body, the
/// assertions, the imports, and the bodies and imports of resolved fixtures.
fn test_text_mentions(test: &PythonTest, name: &str) -> bool {
    let mentions = |text: &str| text_contains(text, name);
    let import_mentions = |import: &super::PythonImport| {
        mentions(&import.imported) || mentions(&import.alias) || mentions(&import.source_module)
    };
    mentions(&test.body_text)
        || test.assertions.iter().any(|assertion| {
            mentions(&assertion.text)
                || mentions(&assertion.gate_text)
                || assertion.callable_call.as_deref().is_some_and(mentions)
        })
        || test.imports.iter().any(import_mentions)
        || test
            .fixture_defs
            .iter()
            .any(|def| mentions(&def.body_text) || def.imports.iter().any(import_mentions))
        || test
            .value_helpers
            .iter()
            .any(|helper| mentions(&helper.body_text) || helper.imports.iter().any(import_mentions))
}

/// `text.contains(needle)` with the same answer, cheaper for the many short
/// texts (import names, aliases, gate text) the relation pre-check reads per
/// test. `str::contains` builds a two-way searcher for any text shorter than
/// its SIMD window, which dominated the pre-check on pandas (#12515); a
/// first-byte scan over a short text answers the same question directly.
fn text_contains(text: &str, needle: &str) -> bool {
    const SHORT_TEXT: usize = 64;
    if text.len() >= SHORT_TEXT {
        return text.contains(needle);
    }
    let (text, needle) = (text.as_bytes(), needle.as_bytes());
    let Some(&first) = needle.first() else {
        return true;
    };
    if needle.len() > text.len() {
        return false;
    }
    text.windows(needle.len())
        .any(|window| window[0] == first && window == needle)
}

/// Every text [`test_text_mentions`] reads, joined by newlines, so one
/// search per owner replaces dozens over short import and assertion texts.
/// A name that occurs in any one text occurs here; a match across a join
/// would need a newline in the name, and only sends the test on to the full
/// scan, which decides alone.
pub(super) fn test_mention_text(test: &PythonTest) -> String {
    let mut text = String::with_capacity(test.body_text.len() + 128);
    let mut push = |part: &str| {
        text.push_str(part);
        text.push('\n');
    };
    let push_import = |push: &mut dyn FnMut(&str), import: &super::PythonImport| {
        push(&import.imported);
        push(&import.alias);
        push(&import.source_module);
    };
    push(&test.body_text);
    for assertion in &test.assertions {
        push(&assertion.text);
        push(&assertion.gate_text);
        if let Some(call) = assertion.callable_call.as_deref() {
            push(call);
        }
    }
    for import in &test.imports {
        push_import(&mut push, import);
    }
    for def in &test.fixture_defs {
        push(&def.body_text);
        for import in &def.imports {
            push_import(&mut push, import);
        }
    }
    for helper in &test.value_helpers {
        push(&helper.body_text);
        for import in &helper.imports {
            push_import(&mut push, import);
        }
    }
    text
}

fn mention_texts_of(all_tests: &[PythonTest]) -> Vec<String> {
    if all_tests.len() >= PARALLEL_RELATION_MIN_TESTS {
        all_tests.par_iter().map(test_mention_text).collect()
    } else {
        all_tests.iter().map(test_mention_text).collect()
    }
}

fn related_test_relation_scan(
    test: &PythonTest,
    owner: &PythonOwner,
) -> Option<PythonRelationKind> {
    if let Some(class) = dunder_method_class(owner) {
        return dunder_method_relation(test, owner, class);
    }
    if super::module_namesake::test_uses_namesake(test, owner) {
        return None;
    }
    let scanned = related_test_relation_by_name(test, owner);
    // A model validator runs when the test builds its model (#18099). The
    // owner's `decorator_indirection` limit stays, so this is reach evidence
    // for a `static_unknown` finding, never an exposure claim.
    if let Some(class) = super::decorator_guidance::model_validator_class(owner)
        && scanned.is_none_or(|kind| kind.rank() < PythonRelationKind::ConstructorCall.rank())
        && test_builds_validated_model(test, owner, class)
    {
        return Some(PythonRelationKind::ConstructorCall);
    }
    scanned
}

/// The outermost class of a dotted class path (`Outer` for `Outer.Inner`).
fn class_top(class: &str) -> &str {
    class.split_once('.').map_or(class, |(top, _)| top)
}

/// Whether the test builds the owner's `class` through a call that runs its
/// validators: `Model(...)`, or a validating class method such as
/// `Model.model_validate(...)`, spelled through an import of the owner's
/// class or module.
fn test_builds_validated_model(test: &PythonTest, owner: &PythonOwner, class: &str) -> bool {
    test_constructs_class(test, owner, class)
        || test_uses_owner_class(
            test,
            owner,
            class,
            |body, local| {
                super::decorator_guidance::VALIDATING_CLASS_METHODS
                    .iter()
                    .any(|method| contains_call_name(body, &format!("{local}.{method}")))
            },
            |body, alias, class| {
                super::decorator_guidance::VALIDATING_CLASS_METHODS
                    .iter()
                    .any(|method| {
                        contains_attribute_call(body, alias, &format!("{class}.{method}"))
                    })
            },
        )
}

fn related_test_relation_by_name(
    test: &PythonTest,
    owner: &PythonOwner,
) -> Option<PythonRelationKind> {
    // The bare-name relations below key on call text alone; a route literal
    // or a fixture's own call does not depend on the name the test imported.
    if bare_name_bound_to_other_module(test, owner) {
        let route = api_client_route_calls_owner(test, owner);
        if route == Some(ClientRoute::Identified) {
            return Some(PythonRelationKind::ApiClientRouteCall);
        }
        if fixture_owner_call(test, owner) {
            return Some(PythonRelationKind::FixtureOwnerCall);
        }
        if route.is_some() {
            return Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
        }
        if requests_django_view(test, owner) {
            return Some(PythonRelationKind::DjangoViewRequest);
        }
        // A value helper resolves its own module's imports (#15350), so the
        // test's binding of the name to another module does not decide it.
        if value_helper_calls_owner(test, owner) {
            return Some(PythonRelationKind::HelperOwnerCall);
        }
        // The bare name is foreign, but an import alias or qualified spelling
        // can still call the owner (#22256).
        if import_alias_calls_owner(test, owner, true) {
            return Some(PythonRelationKind::ImportAliasCall);
        }
        if construct_call_invokes_owner(test, owner) {
            return Some(PythonRelationKind::ConstructCall);
        }
        if local_binding_calls_owner(test, owner) {
            return Some(PythonRelationKind::LocalBinding);
        }
        return None;
    }
    // A bare `sum(...)` in a test that never binds `sum` is Python's builtin,
    // not a workspace function of that name (#17858).
    let bare_name_is_the_builtin = bare_call_is_unbound_builtin(test, owner);
    if !bare_name_is_the_builtin
        && (body_calls_owner_through_possible_receiver(test, owner)
            || exception_assertion_calls_owner(test, owner))
    {
        return Some(PythonRelationKind::SyntacticCall);
    }
    // The bounded list oracle already owns a parsed direct-call operand.
    // Preserve its identity for valid spacing/grouping that text calls miss.
    if !bare_name_is_the_builtin
        && test.assertions.iter().any(|assertion| {
            assertion.oracle_strength == OracleStrength::Strong
                && super::oracles::unittest_list::calls_owner(&assertion.text, Some(test), owner)
                    == Some(true)
        })
    {
        return Some(PythonRelationKind::SyntacticCall);
    }
    if import_alias_calls_owner(test, owner, false) {
        return Some(PythonRelationKind::ImportAliasCall);
    }
    let route = api_client_route_calls_owner(test, owner);
    if route == Some(ClientRoute::Identified) {
        return Some(PythonRelationKind::ApiClientRouteCall);
    }
    if construct_call_invokes_owner(test, owner) {
        return Some(PythonRelationKind::ConstructCall);
    }
    if local_binding_calls_owner(test, owner) {
        return Some(PythonRelationKind::LocalBinding);
    }
    if inline_factory_return_calls_owner(test, owner) {
        return Some(PythonRelationKind::InlineFactoryReturn);
    }
    if super::property_read::property_read_relation(test, owner) {
        return Some(PythonRelationKind::PropertyRead);
    }
    if fixture_owner_call(test, owner) {
        return Some(PythonRelationKind::FixtureOwnerCall);
    }
    if super::cli_runner::cli_runner_invokes_owner(test, owner) {
        return Some(PythonRelationKind::CliRunnerInvoke);
    }
    if route.is_some() {
        return Some(PythonRelationKind::ApiClientRouteUnidentifiedApp);
    }
    if requests_django_view(test, owner) {
        return Some(PythonRelationKind::DjangoViewRequest);
    }
    if value_helper_calls_owner(test, owner) {
        return Some(PythonRelationKind::HelperOwnerCall);
    }
    // The name-proximity labels below rank a test that references the owner;
    // the builtin's name is not a reference to it.
    if bare_name_is_the_builtin {
        return None;
    }
    // A test is related to an owner only when it references the owner
    // (RIPR-SPEC-0028). File-stem, test-name and fixture-name proximity are
    // ranking labels for a test that already references the owner without a
    // recognized call shape; they never relate a test that only exercises a
    // sibling owner in the same module (flat layout: `loyalty_price` in
    // `pricing.py` was linked to `tests/test_pricing.py` tests that only call
    // `discounted_total`).
    if !test_references_owner(test, owner) || method_named_only_on_other_modules(test, owner) {
        return None;
    }
    if same_stem_related(test, owner) {
        return Some(PythonRelationKind::SameStem);
    }
    if test_name_similar_to_owner(test, owner) {
        return Some(PythonRelationKind::TestNameSimilarity);
    }
    if fixture_name_related_to_owner(test, owner) {
        return Some(PythonRelationKind::FixtureName);
    }
    None
}

/// Whether a request of the test's Django client leads to the owner
/// (`django_routes.rs`, #22527).
fn requests_django_view(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.django_requests.lead_to(owner)
}

/// Whether a same-file value helper the test calls (`value_helpers.rs`,
/// #15350) calls the owner by the direct-call rules, read as a test whose body
/// is the helper's and whose imports are the test's plus the helper's own (a
/// helper-local import replaces the module's import of the same alias). A
/// helper that binds the owner's name as a parameter or local never relates.
/// Reach only: the helper's return is not shown to be the owner's result.
fn value_helper_calls_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.value_helpers.iter().any(|helper| {
        let mut view = test.clone();
        view.body_text.clone_from(&helper.body_text);
        // The helper resolves names in its own module: the module's imports
        // with its own imports over them, never the calling test's local
        // imports.
        view.imports.clone_from(&helper.imports);
        // A parameter or local that rebinds the owner's name (or an alias the
        // view imports it as) is not the owner.
        let rebinds_owner = helper.local_names.iter().any(|local| {
            *local == owner.name
                || view.imports.iter().any(|import| {
                    import.alias == *local && imports_owner_name(&import.imported, &owner.name)
                })
        });
        if rebinds_owner {
            return false;
        }
        view.assertions.clear();
        // The helper's parameters stand where a test's fixtures do, so a
        // parameter that shadows a module alias (`def run(core, n):
        // return core.total(n)`) is read as rebinding it.
        view.fixtures.clone_from(&helper.local_names);
        view.fixture_defs.clear();
        view.value_helpers.clear();
        !bare_name_bound_to_other_module(&view, owner)
            && (body_calls_owner(&view.body_text, owner)
                || import_alias_calls_owner(&view, owner, false))
    })
}

/// Whether a bare call of the free-function owner's name in this test is
/// Python's builtin instead (#17858): the owner is a module-level function
/// named like a builtin (`sum`, `all`, `len`), defined in another file, and
/// nothing binds that name where the test runs. An import that binds the name
/// (from any module, since a re-export is not resolved here), a star import, a
/// rebinding in the test or its module, and a module whose bindings cannot be
/// enumerated all keep the name-based relation. `module.sum(...)` and
/// `from module import sum as s` are read by [`import_alias_calls_owner`],
/// which this does not touch.
fn bare_call_is_unbound_builtin(test: &PythonTest, owner: &PythonOwner) -> bool {
    owner.owner_kind == Some(OwnerKind::Function)
        && owner.qualified_name == owner.name
        && !owner.name.starts_with("__")
        && super::call_failure::builtin(&owner.name)
        && test.file != owner.file
        && !builtin_is_shadowed(test, &owner.name)
        && !test.imports.iter().any(|import| import.imported == "*")
}

/// Whether an imported spelling names `owner_name` itself: the bare name or a
/// dotted path ending in it (`pkg.core.total`), never a longer name that only
/// ends with it (`subtotal`).
fn imports_owner_name(imported: &str, owner_name: &str) -> bool {
    imported == owner_name
        || imported
            .strip_suffix(owner_name)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

/// Whether a bare call spelled with `owner.name` in this test file resolves to
/// the owner (#22256). False when the owner is imported only under an alias and
/// the bare name is bound from another module or rebound in the test body.
pub(super) fn test_binds_bare_owner_name(test: &PythonTest, owner: &PythonOwner) -> bool {
    if owner.owner_kind != Some(OwnerKind::Function) || owner.qualified_name != owner.name {
        return test.file == owner.file;
    }
    if test.file == owner.file {
        return true;
    }
    if test_rebinds_import_alias(test, &owner.name) {
        return false;
    }
    let mut stars = test
        .imports
        .iter()
        .filter(|import| import.imported == "*")
        .peekable();
    if stars.peek().is_some()
        && stars.all(|import| import_source_module_matches_owner(import, owner, &test.file))
    {
        return true;
    }
    test.imports.iter().any(|import| {
        import.imported == owner.name
            && import.alias == owner.name
            && import_source_module_matches_owner(import, owner, &test.file)
    })
}

/// Whether the test imports the free-function owner's name (under any alias)
/// from a workspace module that defines its own function of that name, and no
/// import reaches the owner's module (#8759). In a flat package two modules
/// each define `quote`; a test that does `from pkg.a import quote` exercises
/// `pkg.a`, so a matching call must not relate it to `pkg/b.py::quote`.
///
/// Only affirmative evidence withholds the relation: the import's source must
/// be exactly the module path of another workspace file that defines the same
/// name ([`apply_rival_modules_with_test_files`]), or name such a file from a
/// directory above the test ([`own_directory_binds_rival`]). A facade or package that
/// re-exports the name, an unresolved or third-party source, a source the
/// owner's path could also be spelled as under an unknown import root
/// (`pricing.discounts` for `app/pricing/discounts.py`), an ambiguous src-layout
/// name, a test with no import of the name, a star import, and the owner's own
/// file all keep the name-based relation.
fn bare_name_bound_to_other_module(test: &PythonTest, owner: &PythonOwner) -> bool {
    if owner.owner_kind != Some(OwnerKind::Function)
        || owner.qualified_name != owner.name
        || owner.rival_definition_modules.is_empty()
        || test.file == owner.file
    {
        return false;
    }
    if !test
        .imports
        .iter()
        .any(|import| import.imported == owner.name)
    {
        return false;
    }
    let rivals = rivals_that_count(test, owner);
    if rivals.is_empty() {
        return false;
    }
    let owner_paths = owner_module_paths(&owner.file);
    let may_be_owners_module = |module: &str| {
        owner_paths.iter().any(|path| {
            path == module
                || path.ends_with(&format!(".{module}"))
                || module.ends_with(&format!(".{path}"))
        }) || owner.ambiguous_src_modules.iter().any(|ambiguous| {
            // A src-layout short name is also an owner path; a project-relative
            // name (#13675) is the owner's only for a test under its project.
            ambiguous.module == module
                && (owner_paths.contains(&ambiguous.module)
                    || module_name_identifies_owner_for(owner, module, &test.file))
        })
    };
    let imports_name_from_rival = test.imports.iter().any(|import| {
        import.imported == owner.name
            && (((rivals.contains(&import.source_module.as_str())
                || own_directory_binds_rival(&rivals, &import.source_module, &test.file))
                && !may_be_owners_module(&import.source_module))
                || project_name_binds_rival_definition(
                    owner,
                    &rivals,
                    &import.source_module,
                    &test.file,
                ))
    });
    // An import only counts as reaching the owner when it binds the owner's
    // name (or everything) from its module, or the test calls the owner
    // through the imported module: an unused import of the owner's module, or
    // of another name from it, is no evidence the test exercises the owner.
    let calls_through = |receiver: &str| {
        !receiver.is_empty()
            && !test_binds_local(test, receiver)
            && contains_attribute_call(&test.body_text, receiver, &owner.name)
    };
    imports_name_from_rival
        && !test_binds_bare_owner_name(test, owner)
        && !test.imports.iter().any(|import| {
            ((imported_module_matches_owner(import, owner, &test.file)
                || imports_owner_module(import, owner))
                && (calls_through(&import.alias) || calls_through(&import.imported)))
                || submodule_receivers(import, owner, &test.file)
                    .into_iter()
                    .chain(star_export_submodule_receivers(import, owner, test))
                    .any(|receiver| calls_through(&receiver))
        })
}

/// The module paths of the definitions that share the owner's name and count
/// for `test`. One in a file named like a test counts only when the test can
/// hand it no object of the workspace, for reading an attribute of such an
/// object, adding it or printing it may run the owner (#20405).
fn rivals_that_count<'o>(test: &PythonTest, owner: &'o PythonOwner) -> Vec<&'o str> {
    let mut no_workspace_object = None;
    owner
        .rival_definition_modules
        .iter_with_kind()
        .filter(|(_, named_like_test)| {
            !named_like_test
                || *no_workspace_object.get_or_insert_with(|| {
                    own_definitions::reads_no_workspace_object(test, &owner.name)
                })
        })
        .map(|(path, _)| path)
        .collect()
}

/// Whether `module` names, from a directory above `test_file`, another file
/// that defines a function of the owner's name (#20822): the test
/// `projects/orders/tests/test_charges.py` importing `charges` loads
/// `projects/orders/charges.py` (or `projects/orders/src/charges.py`), never
/// the same-named function of a sibling project.
fn own_directory_binds_rival(rivals: &[&str], module: &str, test_file: &Path) -> bool {
    if module.is_empty() || module.starts_with('.') {
        return false;
    }
    let test_file = normalized_path(test_file);
    rivals.iter().any(|rival| {
        rival
            .strip_suffix(module)
            .and_then(|dir| dir.strip_suffix('.'))
            .map(|dir| dir.strip_suffix(".src").unwrap_or(dir))
            .is_some_and(|dir| path_is_below_dotted_dir(&test_file, dir))
    })
}

/// Whether the normalized `file` lies below the directory whose segments the
/// dotted `dir` spells.
fn path_is_below_dotted_dir(file: &str, dir: &str) -> bool {
    let mut segments = file.split('/');
    dir.split('.')
        .all(|part| segments.next().is_some_and(|segment| segment == part))
        && segments.next().is_some()
}

/// Records on each free-function or method owner the module paths of other
/// workspace files defining a free function of the same name (#8759), the
/// affirmative evidence [`bare_name_bound_to_other_module`] and
/// [`method_named_only_on_other_modules`] need. `test_definitions` are the
/// functions of files named like a test that do their own work
/// ([`own_definitions`]).
pub(super) fn apply_rival_modules_with_test_files(
    owners: &mut [PythonOwner],
    test_definitions: &[PythonOwner],
) {
    let index = RivalDefinitionIndex::from_owners(owners.iter().chain(test_definitions));
    index.apply(owners);
}

/// [`apply_rival_modules_with_test_files`] where no file is named like a test.
#[cfg(test)]
pub(super) fn apply_rival_definition_modules(owners: &mut [PythonOwner]) {
    apply_rival_modules_with_test_files(owners, &[]);
}

/// Free-function definitions by name with their files' module paths, the
/// cross-file input of [`apply_rival_modules_with_test_files`]. Repo mode reads one
/// production file at a time, so it builds this once from the files its tests
/// import names from (#13880 follow-up).
type RivalDefinitionsByName = BTreeMap<String, FrozenRivalDefinitions>;

pub(super) struct RivalDefinitionIndex {
    modules_by_name: BTreeMap<String, Vec<FreeFunctionDefinition>>,
    paths_by_file: BTreeMap<PathBuf, Arc<[String]>>,
    frozen_by_name: Mutex<Option<Arc<RivalDefinitionsByName>>>,
}

struct FreeFunctionDefinition {
    file: PathBuf,
    module_paths: Arc<[String]>,
    /// The file's code reads an attribute of this name, so the function may
    /// wrap the method of that name
    /// (`PythonClassFacts::name_read_as_attribute`).
    may_wrap_method: bool,
}

/// The rivals of one name, shared by every owner that has it.
struct FrozenRivalDefinitions {
    for_functions: Arc<RivalDefinitionsForName>,
    /// Without the files whose function may wrap the method and those named
    /// like a test. The same allocation as `for_functions` when there are none.
    for_methods: Arc<RivalDefinitionsForName>,
}

impl FreeFunctionDefinition {
    /// Whether the file is named like a test (#20405).
    fn is_named_like_test(&self) -> bool {
        super::is_test_file(&self.file)
            || self
                .file
                .file_name()
                .is_some_and(|name| name == "conftest.py")
    }

    /// A file named like a test counts for functions only: the checks that
    /// let it count ([`own_definitions`], `rivals_that_count`) are made for a
    /// function the test imports, not for a method.
    fn counts_for_methods(&self) -> bool {
        !self.may_wrap_method && !self.is_named_like_test()
    }
}

impl FrozenRivalDefinitions {
    fn new(defs: &[FreeFunctionDefinition]) -> Self {
        let shared = |defs: &[&FreeFunctionDefinition]| {
            Arc::new(RivalDefinitionsForName {
                entries: defs
                    .iter()
                    .map(|def| (def.file.clone(), Arc::clone(&def.module_paths)))
                    .collect(),
                named_like_test: defs.iter().map(|def| def.is_named_like_test()).collect(),
            })
        };
        let for_functions = shared(&defs.iter().collect::<Vec<_>>());
        let counted: Vec<_> = defs.iter().filter(|def| def.counts_for_methods()).collect();
        let for_methods = if counted.len() < defs.len() {
            shared(&counted)
        } else {
            Arc::clone(&for_functions)
        };
        Self {
            for_functions,
            for_methods,
        }
    }
}

impl Default for RivalDefinitionIndex {
    fn default() -> Self {
        Self {
            modules_by_name: BTreeMap::new(),
            paths_by_file: BTreeMap::new(),
            frozen_by_name: Mutex::new(None),
        }
    }
}

impl RivalDefinitionIndex {
    #[cfg(test)]
    pub(super) fn rival_paths_for_file(
        &self,
        name: &str,
        file: &Path,
    ) -> Option<std::sync::Arc<[String]>> {
        self.modules_by_name.get(name).and_then(|defs| {
            defs.iter()
                .find(|def| def.file == file)
                .map(|def| std::sync::Arc::clone(&def.module_paths))
        })
    }

    pub(super) fn from_owners<'a>(owners: impl Iterator<Item = &'a PythonOwner>) -> Self {
        let mut index = Self::default();
        index.extend(owners);
        index
    }

    /// Adds the free-function owners of `owners` to the index.
    pub(super) fn extend<'a>(&mut self, owners: impl Iterator<Item = &'a PythonOwner>) {
        for owner in owners {
            if !is_free_function(owner) {
                continue;
            }
            let defs = self.modules_by_name.entry(owner.name.clone()).or_default();
            if !defs.iter().any(|def| def.file == owner.file) {
                let module_paths = self
                    .paths_by_file
                    .entry(owner.file.clone())
                    .or_insert_with(|| {
                        rival_definition_modules::rival_module_paths_for_file(&owner.file)
                    })
                    .clone();
                defs.push(FreeFunctionDefinition {
                    file: owner.file.clone(),
                    module_paths,
                    may_wrap_method: owner.class_facts.name_read_as_attribute,
                });
            }
        }
        *self
            .frozen_by_name
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    fn frozen_by_name(&self) -> Arc<RivalDefinitionsByName> {
        let mut guard = self
            .frozen_by_name
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .get_or_insert_with(|| {
                Arc::new(
                    self.modules_by_name
                        .iter()
                        .map(|(name, defs)| (name.clone(), FrozenRivalDefinitions::new(defs)))
                        .collect(),
                )
            })
            .clone()
    }

    /// Records on each free-function or method owner the module paths of the
    /// other indexed files defining a free function of its name. For a method,
    /// a file whose code reads an attribute of that name is left out: its
    /// function may call the method (`json.dumps`, #22526).
    pub(super) fn apply(&self, owners: &mut [PythonOwner]) {
        let shared_by_name = self.frozen_by_name();
        for owner in owners.iter_mut() {
            let is_method = matches!(
                owner.owner_kind,
                Some(OwnerKind::Method | OwnerKind::ClassMethod)
            );
            let shared = shared_by_name
                .get(&owner.name)
                .filter(|_| is_method || is_free_function(owner));
            let Some(shared) = shared else {
                owner.rival_definition_modules.clear();
                continue;
            };
            let shared = if is_method {
                &shared.for_methods
            } else {
                &shared.for_functions
            };
            owner
                .rival_definition_modules
                .attach(owner.file.clone(), Arc::clone(shared));
        }
    }
}

fn is_free_function(owner: &PythonOwner) -> bool {
    owner.owner_kind == Some(OwnerKind::Function) && owner.qualified_name == owner.name
}

/// Whether a fixture the test names calls the owner by the rules a test body
/// uses (#4563). A test that rebinds the parameter name in its body no longer
/// holds the fixture value. One hop only: a fixture's own fixtures are not
/// followed.
pub(super) fn fixture_owner_call(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.fixture_defs.iter().any(|def| {
        if test_body_binds_local(test, &def.name) {
            return false;
        }
        let mut view = test.clone();
        // A conftest resolves class names in its own module, even when a
        // class of the same name in the test file is an inert double.
        if test.file != def.file {
            view.module_classes = Default::default();
        }
        view.file = def.file.clone();
        view.body_text = def.body_text.clone();
        view.imports = def.imports.clone();
        view.assertions.clear();
        view.fixtures.clear();
        view.fixture_defs.clear();
        // The test module's clients are not the fixture module's names.
        view.constant_rebinding.module_route_clients = Default::default();
        related_test_relation(&view, owner).is_some_and(PythonRelationKind::uses_oracle)
    })
}

/// The class of a dunder method owner (`LowerBound` for
/// `LowerBound.__init__`, `Outer.Inner` for a nested class), or `None` for
/// any other owner.
pub(super) fn dunder_method_class(owner: &PythonOwner) -> Option<&str> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) || !is_dunder_name(&owner.name)
    {
        return None;
    }
    if !owner.class_path.is_empty() {
        return Some(owner.class_path.as_str());
    }
    owner
        .qualified_name
        .rsplit_once('.')
        .map(|(class, _)| class)
        .filter(|class| !class.is_empty())
}

pub(super) fn is_dunder_name(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

/// Builtins through which Python invokes a dunder method on their sole
/// argument: `reversed(x)` runs `type(x).__reversed__`, `len(x)` runs
/// `__len__`. Operator syntax (`x[i]`, `a == b`) is deliberately absent: it
/// cannot be bound to a receiver by call shape.
pub(super) const PROTOCOL_ENTRIES: [(&str, &str); 8] = [
    ("reversed", "__reversed__"),
    ("len", "__len__"),
    ("bool", "__bool__"),
    ("iter", "__iter__"),
    ("next", "__next__"),
    ("hash", "__hash__"),
    ("str", "__str__"),
    ("repr", "__repr__"),
];

/// `(builtin start, builtin's open paren)` of each `builtin(<receiver>)` call
/// in `text` whose sole argument is a receiver statically bound to the owner
/// class known as `local`: an inline construction `Local(...)`, or the one
/// local that `body` binds once to `Local(...)`. Mirrors the bound-receiver
/// shapes of [`body_calls_method_on_owner_bound_receiver`].
fn protocol_entry_calls(text: &str, body: &str, local: &str, builtin: &str) -> Vec<(usize, usize)> {
    let construct = format!("{local}(");
    let constructions: Vec<usize> = body
        .match_indices(&construct)
        .filter(|(idx, _)| {
            python_callee_start_has_boundary(body, *idx) && !python_text_hides_code(body, *idx)
        })
        .map(|(idx, _)| idx)
        .collect();
    let bound = match constructions.as_slice() {
        [only] => binding_target_for_construction(body, *only)
            .filter(|var| assignment_count(body, var) == 1)
            .filter(|var| !keyword_or_operator_binds_text(body, var, true))
            .filter(|var| !binds_in_target_list(body, var))
            .filter(|_| construction_is_whole_value(body, constructions[0], &construct)),
        _ => None,
    };
    let needle = format!("{builtin}(");
    let mut hidden = PythonHiddenCode::new(text);
    text.match_indices(&needle)
        .filter(|(idx, _)| python_callee_start_has_boundary(text, *idx) && !hidden.hides(*idx))
        .filter(|(idx, _)| {
            let argument = text[idx + needle.len()..].trim_start();
            let inline = argument.starts_with(&construct) && {
                let open = text.len() - argument.len() + construct.len() - 1;
                super::no_behavior::matching_call_paren(text, open)
                    .is_some_and(|close| text[close + 1..].trim_start().starts_with(')'))
            };
            inline
                || bound.as_ref().is_some_and(|var| {
                    argument
                        .strip_prefix(var.as_str())
                        .is_some_and(|rest| rest.trim_start().starts_with(')'))
                })
        })
        .map(|(idx, _)| (idx, idx + needle.len() - 1))
        .collect()
}

/// Whether the name at `idx` sits on a `case` pattern line where it may be a
/// capture (`case {"k": r}:`, `case Foo(x=r):`, `case (1 | r):`). Any such
/// mention withholds credit, which also demotes a guard read
/// (`case x if r:`); a dotted value pattern (`case r.A:`) or a class pattern
/// (`case r(1):`) is a read and is not matched.
fn is_case_capture(body: &str, idx: usize, after: &str) -> bool {
    let line_start = body[..idx].rfind('\n').map_or(0, |at| at + 1);
    let is_case_line = body[line_start..idx]
        .trim_start()
        .strip_prefix("case")
        .is_some_and(|tail| tail.starts_with([' ', '\t', '(', '[', '{']));
    is_case_line && !after.starts_with(['.', '('])
}

/// Whether `var` appears in a position that can bind it through a target list
/// or an annotation (`x, r = ...`, `for i, r in ...`, `with a as (b, r)`,
/// `r: list = ...`). Any `var,` / `, var` / `var:` occurrence counts, which
/// also demotes some reads (`f(r, 1)`); that only fails closed.
pub(super) fn binds_in_target_list(body: &str, var: &str) -> bool {
    body.match_indices(var).any(|(idx, _)| {
        let end = idx + var.len();
        python_callee_start_has_boundary(body, idx)
            && !next_char_is_identifier(body, end)
            && !python_text_hides_code(body, idx)
            && {
                let spaced = body[end..].trim_start_matches([' ', '\t']);
                let after = skip_blank_forward(spaced, false);
                // A backslash continuation before the `=` (`r \\\n = [1]`) is a
                // second binding of the name, never the construction line.
                let continued = after.len() != spaced.len();
                let before = skip_blank_backward(&body[..idx], false);
                after.starts_with(',')
                    || (after.starts_with(':') && !after.starts_with(":="))
                    || before.ends_with(',')
                    || before.ends_with('*')
                    || (continued && (plain_assign(after) || augmented_assign_op(after)))
                    || is_case_capture(body, idx, after)
                    || chained_or_bracketed_target(body, idx, before, after)
            }
    }) || parsed_receiver_rebound(body, var)
}

/// The shared scope collector reads complete targets across physical lines and
/// through compound suites. Count bindings beyond the one constructor binding;
/// a tuple RHS, subscript index or call argument never binds the name. Keep the
/// textual guards above for their existing conservative unsupported boundaries.
fn parsed_receiver_rebound(body: &str, var: &str) -> bool {
    super::sink_alignment::parse_test_function_scope(body)
        .is_some_and(|(_, statements)| super::module_constants::body_rebinds_name(&statements, var))
}

/// Whether the `var` occurrence just after `before` and just before `after`
/// binds it through a chained assignment (`x = r = [1]`), or a bracketed target
/// of one or more nested single-element brackets (`[r] = ...`, `( r), x = ...`,
/// `((r), x) = ...`, `for ((r), x) in ...`, `with a as [r]`). A bare call
/// argument `f(r)` is not a binding.
fn chained_or_bracketed_target(body: &str, idx: usize, before: &str, after: &str) -> bool {
    let line_start = body[..idx].rfind('\n').map_or(0, |at| at + 1);
    let not_line_start = !body[line_start..idx].trim().is_empty();
    // `if z: r += [1]`, `a = 1; r += [1]`: an augmented assignment after a
    // header or `;` rebinds like a plain one.
    if not_line_start && (plain_assign(after) || augmented_assign_op(after)) {
        return true;
    }
    // Peel each matching `(` ... `)` / `[` ... `]` pair around the name, so
    // spacing, nesting (`(( r ))`), a split across lines, a backslash
    // continuation and a comment inside the brackets do not change the reading.
    let mut head_end = before.len();
    let mut rest = skip_blank_forward(after, true);
    let mut peeled = false;
    while let Some(closer) = rest.chars().next().filter(|c| matches!(c, ']' | ')')) {
        let opener = if closer == ']' { '[' } else { '(' };
        let Some(open_at) = body
            .get(..head_end)
            .map(|head| skip_blank_backward(head, true))
            .filter(|head| head.ends_with(opener))
            .map(|head| head.len() - 1)
        else {
            break;
        };
        head_end = body
            .get(..open_at)
            .map_or(open_at, |head| head.trim_end_matches([' ', '\t']).len());
        rest = skip_blank_forward(&rest[1..], true);
        peeled = true;
    }
    if !peeled {
        return false;
    }
    let head = body.get(..head_end).unwrap_or("");
    let head_line = head
        .get(head.rfind('\n').map_or(0, |at| at + 1)..)
        .unwrap_or("");
    plain_assign(rest)
        || augmented_assign_op(rest)
        || (rest.starts_with(',') && opener_is_target_position(head_line))
        // An annotated target (`(r): list = [1]`); `if (r):` is not at a target
        // position. `case (r):` / `case [r]:` is a match capture that rebinds
        // `r`, so a `case` line withholds credit too.
        || (rest.starts_with(':')
            && !rest.starts_with(":=")
            && (opener_is_target_position(head_line)
                || head_line
                    .trim_start()
                    .strip_prefix("case")
                    .is_some_and(|tail| !tail.starts_with(is_python_identifier_char))))
        // `in` binds only inside a `for` target list (`for (r) in items`,
        // `for (r)in items`, `for x, (r) in items`); a membership test such as
        // `assert ((r)) in items` rebinds nothing.
        || (rest.strip_prefix("in").is_some_and(|after_in| {
            !after_in.starts_with(is_python_identifier_char) && is_inside_for_target(head)
        }))
        || head.trim_end().strip_suffix("as").is_some_and(|before_as| {
            before_as.ends_with([' ', '\t']) || before_as.ends_with(['(', ','])
        })
}

fn plain_assign(rest: &str) -> bool {
    rest.starts_with('=') && !rest.starts_with("==")
}

/// Whether `rest` starts with an augmented-assignment operator (`+=`, `//=`,
/// `>>=`), which rebinds its target. Comparisons (`<=`, `>=`) are not listed.
fn augmented_assign_op(rest: &str) -> bool {
    [
        "+=", "-=", "*=", "/=", "//=", "%=", "@=", "&=", "|=", "^=", ">>=", "<<=", "**=",
    ]
    .iter()
    .any(|op| rest.starts_with(op))
}

/// `text` without leading blanks: spaces, tabs and backslash-newline
/// continuations, and when `across_lines` also newlines and `#` comments
/// (inside brackets, where a line break is not a statement end).
fn skip_blank_forward(text: &str, across_lines: bool) -> &str {
    let mut rest = text;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        let next = if let Some(after) = trimmed
            .strip_prefix("\\\r\n")
            .or_else(|| trimmed.strip_prefix("\\\n"))
        {
            after
        } else if across_lines && trimmed.starts_with('#') {
            trimmed.find('\n').map_or("", |at| &trimmed[at..])
        } else if across_lines {
            trimmed.trim_start()
        } else {
            trimmed
        };
        if next.len() == rest.len() {
            return rest;
        }
        rest = next;
    }
}

/// `text` without trailing blanks, mirroring [`skip_blank_forward`]: trailing
/// `#` comments are dropped when `across_lines`.
fn skip_blank_backward(text: &str, across_lines: bool) -> &str {
    let mut head = text;
    loop {
        let trimmed = if across_lines {
            head.trim_end()
        } else {
            head.trim_end_matches([' ', '\t'])
        };
        let removed = &head[trimmed.len()..];
        let mut next = trimmed
            .strip_suffix("\\\r\n")
            .or_else(|| trimmed.strip_suffix("\\\n"))
            // Across lines `trim_end` also removed the newline of a trailing
            // backslash continuation (`(\\\n (r))`).
            .or_else(|| {
                trimmed
                    .strip_suffix('\\')
                    .filter(|_| across_lines && removed.contains('\n'))
            })
            .unwrap_or(trimmed);
        if across_lines {
            let line_start = next.rfind('\n').map_or(0, |at| at + 1);
            let line = &next[line_start..];
            if let Some(at) = line
                .match_indices('#')
                .map(|(at, _)| at)
                .find(|at| !python_prefix_hides_code(&line[..*at]))
            {
                next = &next[..line_start + at];
            }
        }
        if next.len() == head.len() {
            return head;
        }
        head = next;
    }
}

/// Whether `head` (the body prefix before a peeled target) sits in the
/// target list of a `for` statement: the last whole code word `for` on the
/// current line has no `in`, `=` or `:` after it. Keep earlier lines available
/// to the string mask, since a triple-quoted string can start on one of them.
fn is_inside_for_target(head: &str) -> bool {
    let line_start = head.rfind('\n').map_or(0, |at| at + 1);
    let mut search = head.len();
    while let Some(offset) = head[line_start..search].rfind("for") {
        let at = line_start + offset;
        let boundary_before = !head[..at].ends_with(is_python_identifier_char);
        let boundary_after = !head[at + 3..].starts_with(is_python_identifier_char);
        // A `for` inside a string or after a comment is text, not a keyword.
        let hidden = python_text_hides_code(head, at);
        if boundary_before && boundary_after && !hidden {
            let targets = &head[at + 3..];
            return !targets.contains(['=', ':'])
                && !targets
                    .split(|ch: char| !is_python_identifier_char(ch))
                    .any(|word| word == "in");
        }
        search = at;
    }
    false
}

/// Whether text before a bracket opener puts it in a binding-target position
/// (line start, or after `for`, `as`, `,`, `*`, `;`, a compound-header `:` or another opener that is itself
/// in target position) rather than a call argument list (`len(r), 0` in
/// `self.assertEqual(len(r), 0)`).
fn opener_is_target_position(head: &str) -> bool {
    let mut head = head.trim_end();
    while let Some(outer) = head.strip_suffix(['(', '[']) {
        head = outer.trim_end();
    }
    head.is_empty()
        || head.ends_with([',', '*', ';'])
        || (head.ends_with(':') && is_compound_header_colon(head))
        || head
            .rsplit(|ch: char| !is_python_identifier_char(ch))
            .next()
            .is_some_and(|word| word == "for" || word == "as")
}

/// Whether the `:` that ends `head` closes a compound-statement header
/// (`if c:`, `else:`, `for x in y:`) rather than a dict value, slice or
/// annotation colon: the line starts with a header keyword and the brackets
/// opened before the colon are balanced.
fn is_compound_header_colon(head: &str) -> bool {
    let first = head
        .trim_start()
        .split(|ch: char| !is_python_identifier_char(ch))
        .next()
        .unwrap_or("");
    let header = matches!(
        first,
        "if" | "elif"
            | "else"
            | "try"
            | "except"
            | "finally"
            | "while"
            | "for"
            | "with"
            | "def"
            | "class"
            | "async"
            | "match"
            | "case"
    );
    header && brackets_balanced_outside_strings(head)
}

/// Whether every bracket opened in `text` is closed by its own kind, ignoring
/// string-literal contents (`")"`, `'}'`, `""" } """`) and a trailing `#`
/// comment. A mismatch, an unmatched closer or an unterminated string is not
/// balanced, so the caller does not treat the head as a compound-statement
/// header and the receiver keeps its credit.
fn brackets_balanced_outside_strings(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut stack: Vec<char> = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        index += 1;
        match ch {
            '(' => stack.push(')'),
            '[' => stack.push(']'),
            '{' => stack.push('}'),
            ')' | ']' | '}' if stack.pop() != Some(ch) => return false,
            '"' | '\'' => {
                // A tripled quote opens a string closed only by the same
                // complete delimiter; otherwise one quote delimits it.
                let width = if chars.get(index..index + 2) == Some(&[ch, ch][..]) {
                    3
                } else {
                    1
                };
                index += width - 1;
                let mut closed = false;
                while index < chars.len() {
                    let inner = chars[index];
                    if inner == '\\' {
                        index += 2;
                    } else if inner == ch
                        && chars[index..].iter().take(width).all(|c| *c == ch)
                        && chars.len() - index >= width
                    {
                        index += width;
                        closed = true;
                        break;
                    } else {
                        index += 1;
                    }
                }
                if !closed {
                    return false;
                }
            }
            '#' => break,
            _ => {}
        }
    }
    stack.is_empty()
}

/// Whether the construction at `idx` is the whole right-hand side of its
/// statement: its matching paren ends the line (or is followed only by a
/// comment), so `Class(0).as_list()`, `Class(0) or [1]` and
/// `Class(0) if c else [1]` do not bind the receiver.
fn construction_is_whole_value(body: &str, idx: usize, construct: &str) -> bool {
    let open = idx + construct.len() - 1;
    super::no_behavior::matching_call_paren(body, open).is_some_and(|close| {
        let rest = body[close + 1..].split('\n').next().unwrap_or("").trim();
        rest.is_empty() || rest.starts_with('#')
    })
}

/// Whether the test rebinds the builtin `name` (an import, an assignment,
/// a `def`/`class`/`for`/`as`/walrus target, or a parameter), so a call spelled
/// `name(...)` is no longer the builtin.
pub(super) fn builtin_is_shadowed(test: &PythonTest, name: &str) -> bool {
    test.imports.iter().any(|import| import.alias == name)
        || test_rebinds_import_alias(test, name)
        || test.constant_rebinding.rebinds(name)
        || test.constant_rebinding.module_opaque
        || test
            .constant_rebinding
            .module_bound
            .iter()
            .any(|bound| bound == name)
}

/// Protocol-entry calls of the owner dunder in `text` on a receiver bound to
/// the owner class, each as `(builtin start, open paren)`; `body` is the
/// test body that fixes the receiver binding.
fn owner_protocol_entry_calls(
    text: &str,
    test: &PythonTest,
    owner: &PythonOwner,
) -> Vec<(usize, usize)> {
    let builtins: Vec<&str> = PROTOCOL_ENTRIES
        .iter()
        .filter(|(_, dunder)| *dunder == owner.name)
        .map(|(builtin, _)| *builtin)
        .filter(|builtin| !builtin_is_shadowed(test, builtin))
        .collect();
    if builtins.is_empty() {
        return Vec::new();
    }
    let Some(class) = dunder_method_class(owner) else {
        return Vec::new();
    };
    let mut calls = Vec::new();
    for local in owner_class_locals(test, owner, class) {
        // The class spelling must still be the imported class: a module-level,
        // tuple, annotated or walrus rebind of its head name replaces it.
        let head = local.split('.').next().unwrap_or(&local);
        if super::sink_alignment::function_scope_stand_in(test, head, owner) {
            continue;
        }
        for builtin in &builtins {
            calls.extend(protocol_entry_calls(text, &test.body_text, &local, builtin));
        }
    }
    calls
}

/// Whether an assertion of the test takes a builtin protocol entry of the owner
/// dunder on a receiver built from the owner class as an asserted operand
/// (`assert list(reversed(Range(0))) == []`). An unasserted entry elsewhere in
/// the body does not relate the test.
fn protocol_entry_in_body(test: &PythonTest, owner: &PythonOwner) -> bool {
    protocol_entry_in_body_with_factories(test, owner, None)
}

fn protocol_entry_in_body_with_factories(
    test: &PythonTest,
    owner: &PythonOwner,
    factories: Option<&[String]>,
) -> bool {
    test.assertions.iter().any(|assertion| {
        oracle_operand_protocol_entry_with_factories(&assertion.gate_text, test, owner, factories)
    })
}

/// Whether an assertion's text takes a protocol entry of the owner dunder on a
/// bound owner-class receiver as an asserted operand (`list(reversed(Range(0)))
/// == []`), not nested in a wrapper that may ignore it.
pub(super) fn oracle_operand_protocol_entry(
    text: &str,
    test: &PythonTest,
    owner: &PythonOwner,
) -> bool {
    oracle_operand_protocol_entry_with_factories(text, test, owner, None)
}

pub(super) fn oracle_operand_protocol_entry_with_factories(
    text: &str,
    test: &PythonTest,
    owner: &PythonOwner,
    factories: Option<&[String]>,
) -> bool {
    if operator_entry_in_text_with_factories(text, test, owner, factories) {
        return true;
    }
    let Some(depth) = oracle_operand_depth(text) else {
        return false;
    };
    if super::test_activation::activation_control(test).is_some() {
        return false;
    }
    let calls = owner_protocol_entry_calls(text, test, owner);
    if calls.is_empty() {
        return false;
    }
    let wrappers: Vec<&str> = ORDER_PRESERVING_WRAPPERS
        .into_iter()
        .filter(|wrapper| !builtin_is_shadowed(test, wrapper))
        .collect();
    calls
        .into_iter()
        .any(|(start, open)| reaches_operand_depth(text, start, open, depth, &wrappers))
}

/// Relation for a dunder method owner (`__init__`, `__setitem__`, ...).
///
/// Every class defines the same dunder names, so the bare name says nothing
/// about which class a test exercises: `super().__init__(...)` or a local
/// `def __init__(self)` in a test-local helper class is not a call of
/// `LowerBound.__init__`. A test relates only when it references the owner
/// class. Python invokes these methods through syntax rather than by name:
///
/// - an explicit `Class.__x__(` or `obj.__x__(` call is a syntactic call;
/// - constructing the class (`Class(...)`, an alias, or `module.Class(...)`)
///   calls its `__init__` / `__new__` / `__post_init__`, so a constructor
///   owner relates like a direct call;
/// - any other dunder (`obj[key] = value` for `__setitem__`, `a == b` for
///   `__eq__`) runs on an instance the test built, but syntax alone cannot
///   bind the protocol use to that instance, so the relation stays uncertain.
fn dunder_method_relation(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
) -> Option<PythonRelationKind> {
    if !test_references_owner_class(test, owner, class) {
        return None;
    }
    let body = &test.body_text;
    if contains_call_name(body, &owner.qualified_name)
        || contains_any_attribute_call(body, &owner.name)
    {
        return Some(PythonRelationKind::SyntacticCall);
    }
    if construct_call_invokes_owner(test, owner) {
        return Some(PythonRelationKind::ConstructCall);
    }
    if local_binding_calls_owner(test, owner) {
        return Some(PythonRelationKind::LocalBinding);
    }
    if protocol_entry_in_body(test, owner) || with_entry(test, owner).is_some() {
        return Some(PythonRelationKind::ProtocolEntryCall);
    }
    if test_constructs_class(test, owner, class) {
        return Some(if CONSTRUCTOR_DUNDERS.contains(&owner.name.as_str()) {
            PythonRelationKind::ConstructorCall
        } else {
            PythonRelationKind::DunderProtocol
        });
    }
    // `Parts.parse("1.2.3")[1]`: a method called on the class may hand back
    // an instance (an alternate constructor), and protocol syntax on that
    // instance runs the dunder. A name heuristic below would grade this as a
    // gap and advise a direct call the test cannot make more direct (#17859),
    // so it takes the same uncertain relation as a direct construction. A
    // body without the dunder's syntax (`assert Parts.sep() == "."` for
    // `__getitem__`) cannot run it and keeps the heuristic gap; a dunder whose
    // syntax is not modelled (`__ior__`) is not settled by the body's text.
    if !CONSTRUCTOR_DUNDERS.contains(&owner.name.as_str())
        && test_calls_owner_class_method(test, owner, class)
        && dunder_protocol::dunder_protocol_use(body, &owner.name) != Some(false)
    {
        return Some(PythonRelationKind::DunderProtocol);
    }
    if same_stem_related(test, owner) {
        return Some(PythonRelationKind::SameStem);
    }
    if test_name_similar_to_owner(test, owner) {
        return Some(PythonRelationKind::TestNameSimilarity);
    }
    if fixture_name_related_to_owner(test, owner) {
        return Some(PythonRelationKind::FixtureName);
    }
    None
}

/// Dunders that run when the class is called, not through protocol syntax on
/// an instance.
const CONSTRUCTOR_DUNDERS: [&str; 3] = ["__init__", "__new__", "__post_init__"];

/// Whether the test calls, on the owner's `class` itself, a non-dunder method
/// that the class body defines (`Parts.parse(...)`, `module.Parts.parse(...)`,
/// an import alias). The class spelling must reach the owner's module exactly
/// as [`test_references_owner_class`] requires. An inherited method, a class
/// attribute that is not a method (`Parts.PATTERN.match(...)`) and a method of
/// a same-named class from another module do not count.
fn test_calls_owner_class_method(test: &PythonTest, owner: &PythonOwner, class: &str) -> bool {
    owner
        .class_facts
        .methods
        .iter()
        .filter(|method| !is_dunder_name(method))
        .any(|method| test_constructs_class(test, owner, &format!("{class}.{method}")))
}

/// Whether the test imports the owner's module, or anything from it or a
/// package above it. Importing the module runs its top-level statements.
pub(super) fn test_imports_owner_module(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.imports.iter().any(|import| {
        imports_owner_module(import, owner) || module_contains_owner(&import.source_module, owner)
    })
}

/// Whether the test references the owner's `class` through an import that
/// reaches the owner's module: the bare name imported from it, a renamed
/// import (`from pkg.cache import Cache as C`), or a member of an imported
/// owner module (`cache.Cache`). A bare `Cache` with no such import, or one
/// imported from another module, is a different class.
pub(super) fn test_references_owner_class(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
) -> bool {
    test_uses_owner_class(
        test,
        owner,
        class,
        contains_name_reference,
        contains_member_reference,
    )
}

/// Whether the test calls the owner's `class` (see
/// [`test_references_owner_class`] for which spellings reach it).
fn test_constructs_class(test: &PythonTest, owner: &PythonOwner, class: &str) -> bool {
    test_uses_owner_class(
        test,
        owner,
        class,
        contains_call_name,
        contains_attribute_call,
    )
}

fn test_uses_owner_class(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    uses_name: fn(&str, &str) -> bool,
    uses_member: fn(&str, &str, &str) -> bool,
) -> bool {
    let body = &test.body_text;
    // A nested class is reached through its outermost class:
    // `from pkg.shapes import Outer` then `Outer.Inner(...)`.
    let (top, nested) = class
        .split_once('.')
        .map_or((class, ""), |(top, _)| (top, &class[top.len()..]));
    test.imports.iter().any(|import| {
        if imports_owner_class(import, owner, top) {
            // `from pkg.cache import *` binds the class under its own name.
            let local = if import.imported == "*" {
                top
            } else {
                import.alias.as_str()
            };
            return !test_binds_local(test, local) && uses_name(body, &format!("{local}{nested}"));
        }
        (imports_owner_module(import, owner)
            || bound_reexporting_module(import, owner, &owner.class_reexport_modules).is_some())
            && !test_binds_local(test, &import.alias)
            && uses_member(body, &import.alias, class)
    })
}

/// `from M import <class>` (or `from M import *`) where `M` is the owner's
/// module or a package that contains it (`from attr import Attribute` for
/// `src/attr/_make.py`: packages re-export their submodules' classes), or a
/// module beside it that imports the class (`class_reexport_modules`).
fn imports_owner_class(import: &PythonImport, owner: &PythonOwner, class: &str) -> bool {
    ((import.imported == class || import.imported == "*")
        && module_contains_owner(&import.source_module, owner))
        || (import.imported == class
            && owner.class_path == class
            && owner.class_reexport_modules.contains(&import.source_module))
}

/// An import that binds the owner's module or a package containing it:
/// `import pkg.cache`, `from pkg import cache`, `import cachetools` for
/// `src/cachetools/__init__.py`, `import attr` for `src/attr/_make.py`. The
/// full dotted path must match: `from other import cache` binds a different
/// `cache` module.
fn imports_owner_module(import: &PythonImport, owner: &PythonOwner) -> bool {
    if import.imported == "*" {
        return false;
    }
    let module = if import.source_module.is_empty() {
        import.imported.clone()
    } else {
        format!("{}.{}", import.source_module, import.imported)
    };
    module_contains_owner(&module, owner)
}

/// Whether dotted `module` names the owner's module or a package above it.
/// Only the owner's own module paths count (repository root, below `src`,
/// or below a root `lib`): a trailing part of one (`collections` for
/// `src/mylib/collections.py`, `util.cache` for `src/pkg/util/cache.py`)
/// can name an unrelated module, such as the standard library's. A bare `src`
/// layout root is not a package. Empty never matches.
fn module_contains_owner(module: &str, owner: &PythonOwner) -> bool {
    !module.is_empty()
        && module != "src"
        && owner_module_paths(&owner.file).iter().any(|path| {
            path == module
                || path
                    .strip_prefix(module)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
}

/// Whether a test may reach the dunder owner's class in a shape this adapter
/// cannot bind: its module imports the class or the owner module
/// (`self.Cache(...)` through a unittest mixin attribute, or a test-local
/// subclass), imports anything from the owner module or a package above it
/// (`from cachetools import cachedmethod` builds a subclass of the private
/// `_DescriptorBase`, whose `__get__` runs on attribute access), or its body
/// names the class through an import this adapter does not read
/// (`try: from pkg.cache import Cache`). Such a test makes the owner a
/// dynamic-dispatch limit rather than `no_static_path`.
pub(super) fn test_may_reach_owner_class(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
) -> bool {
    let top = class.split_once('.').map_or(class, |(top, _)| top);
    contains_name_reference(&test.body_text, class)
        || test.imports.iter().any(|import| {
            imports_owner_module(import, owner)
                || imports_owner_class(import, owner, top)
                || module_contains_owner(&import.source_module, owner)
        })
}

/// RIPR-SPEC-0238 rule 13: an exception assertion passed the owner as its
/// callable (`assertRaisesRegex(KeyError, 'empty', parse, '')`) calls it.
fn exception_assertion_calls_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.assertions.iter().any(|assertion| {
        assertion
            .callable_call
            .as_deref()
            .is_some_and(|call| body_calls_owner(call, owner))
    })
}

/// [`body_calls_owner`] for a test, except that a method owner's bare
/// `.name(` match does not count when every such call runs on an instance of
/// a class the test module defines with its own `name` (#17644), or on an
/// imported module that defines a function of that name (#22526).
fn body_calls_owner_through_possible_receiver(test: &PythonTest, owner: &PythonOwner) -> bool {
    if !body_calls_owner(&test.body_text, owner) {
        return false;
    }
    // Every `.get(` is a Django client request that another relation reads
    // (#22567).
    if test.django_requests.spell_only_requests(owner) {
        return calls_by_bare_name(test, owner);
    }
    let is_method = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    );
    if !is_method
        || !(method_calls_only_on_test_module_classes(test, &owner.name)
            || method_named_only_on_other_modules(test, owner))
    {
        return true;
    }
    calls_by_bare_name(test, owner)
}

/// Whether the test calls the owner's name with no receiver before it.
fn calls_by_bare_name(test: &PythonTest, owner: &PythonOwner) -> bool {
    contains_call_name(&test.body_text, &owner.name)
        || (owner.qualified_name != owner.name
            && contains_call_name(&test.body_text, &owner.qualified_name))
}

/// The enclosing def a test calls to run a nested function's body.
pub(super) struct NestedReachRoot<'a> {
    pub(super) name: &'a str,
    /// The innermost class of a method root; `None` for a module function.
    pub(super) class: Option<&'a str>,
}

/// The outermost enclosing def of a nested function whose every enclosing
/// def calls the next (`nested_called_by_parent` holds along the chain,
/// `owners_tests.rs`), so a test that calls it reaches the nested body: the
/// module function `outer` of `outer.inner`, or the method `render` of
/// `Box.render._name`. `None` when the owner is no nested function, the chain
/// has an uncalled def, or a class path the qualified name does not follow
/// (a def nested under a class nested in a function) leaves the root unknown.
/// The enclosing factory a test calls to reach a nested owner the factory
/// returns (`optional` for `optional.conv`, #21866).
pub(super) fn enclosing_factory_return_root(owner: &PythonOwner) -> Option<NestedReachRoot<'_>> {
    if !owner.nested_returned_by_parent
        || owner.owner_kind != Some(OwnerKind::Function)
        || !owner.class_path.is_empty()
        || owner.qualified_name == owner.name
    {
        return None;
    }
    let (parent_path, _) = owner.qualified_name.rsplit_once('.')?;
    let name = nested_parent_bare_name(owner, parent_path)?;
    Some(NestedReachRoot { name, class: None })
}

pub(super) fn nested_reach_root(owner: &PythonOwner) -> Option<NestedReachRoot<'_>> {
    if owner.owner_kind != Some(OwnerKind::Function)
        || owner.qualified_name == owner.name
        || !owner.nested_called_by_parent
    {
        return None;
    }
    let mut segments = owner.qualified_name.split('.');
    let first = segments.next()?;
    if owner.class_path.is_empty() {
        return Some(NestedReachRoot {
            name: first,
            class: None,
        });
    }
    let class = owner.class_path.rsplit('.').next()?;
    (first == class).then_some(())?;
    let name = segments.next()?;
    // `Class.method.nested` at least.
    segments.next()?;
    Some(NestedReachRoot {
        name,
        class: Some(class),
    })
}

/// The definition [`nested_reach_root`] names, when it is the only one of its
/// qualified name in the file.
fn nested_reach_root_owner<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> Option<&'o PythonOwner> {
    let root = nested_reach_root(owner)?;
    let qualified = match root.class {
        Some(_) => format!("{}.{}", owner.class_path, root.name),
        None => root.name.to_string(),
    };
    let mut matching = owners
        .iter()
        .filter(|other| other.file == owner.file && other.qualified_name == qualified);
    let found = matching.next()?;
    matching.next().is_none().then_some(found)
}

pub(super) fn body_calls_owner(body_text: &str, owner: &PythonOwner) -> bool {
    contains_call_name(body_text, &owner.name)
        || (owner.qualified_name != owner.name
            && contains_call_name(body_text, &owner.qualified_name))
        || nested_reach_root(owner).is_some_and(|root| match root.class {
            // A method root is called through a receiver (`box.render(`) or
            // its class (`Box.render(`), never by the bare name of a
            // same-named module function (#19074, #19075).
            Some(class) => {
                contains_any_attribute_call(body_text, root.name)
                    || contains_call_name(body_text, &format!("{class}.{}", root.name))
            }
            None => contains_call_name(body_text, root.name),
        })
        || (matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        ) && contains_any_attribute_call(body_text, &owner.name))
}

/// Detects an inline construct-call `OwnerClass(...)(...)` that invokes a changed
/// `__call__` owner directly (e.g. `LogfmtRenderer()(None, None, event_dict)`), a
/// cross-file shape the name/attribute and import-alias heuristics miss — the
/// changed sink is the class's `__call__`, but the test never names `__call__`.
/// Strictly gated so it never over-links: the changed owner must be a `__call__`
/// method (Guard A); the test must import the owner's class by name or alias
/// (Guard B), which blocks a same-named class from an unrelated module; and the
/// constructed instance must be *immediately* called (the balanced-paren check),
/// which distinguishes the inline `C()(...)` from a bound local `x = C(); x(...)`
/// (the latter stays uncertain, consistent with the local-callable limitation).
fn construct_call_invokes_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    // Guard A: only callable-class `__call__` owners.
    if owner.name != "__call__"
        || !matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        )
    {
        return false;
    }
    let Some((class_name, _)) = owner.qualified_name.rsplit_once('.') else {
        return false;
    };
    if class_name.is_empty() || !class_name.chars().all(is_python_identifier_char) {
        return false;
    }
    // Guard B: the test must import the owner's class — blocks same-named classes
    // in unrelated modules from cross-linking.
    let imports_class = test
        .imports
        .iter()
        .any(|import| import.imported == class_name || import.alias == class_name);
    if !imports_class {
        return false;
    }
    let needle = format!("{class_name}(");
    test.body_text.match_indices(&needle).any(|(idx, _)| {
        python_callee_start_has_boundary(&test.body_text, idx)
            && !line_prefix_looks_like_comment_or_string(&test.body_text, idx)
            && construct_result_is_called(&test.body_text, idx + needle.len() - 1)
    })
}

/// Given the byte index of the `(` that opens a constructor call, returns whether
/// its matching `)` is immediately followed (skipping spaces/tabs) by another `(`
/// — i.e. the constructed instance is called inline, `C(...)(...)`.
pub(super) fn construct_result_is_called(text: &str, open_paren_idx: usize) -> bool {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = open_paren_idx;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    let mut next = index + 1;
                    while matches!(bytes.get(next), Some(b' ' | b'\t')) {
                        next += 1;
                    }
                    return bytes.get(next) == Some(&b'(');
                }
            }
            _ => {}
        }
        index += 1;
    }
    false
}

/// Detects a single unambiguous local binding `local = OwnerClass(...)` whose
/// bound local is then called `local(...)`, invoking a changed `__call__` owner
/// indirectly — the tenacity `stop = stop_after_attempt(3); assertTrue(stop(3))`
/// shape that the Tier B judging measured as a false-actionable (#1160). The test
/// genuinely reaches the owner, so the relation is *direct*: surfacing it lets the
/// existing oracle on the bound call (here a broad-boolean smoke `assertTrue`) be
/// reported instead of dropped, correcting the misleading "no direct test exists"
/// diagnosis. This NEVER credits `exposed` — a smoke oracle stays below `Strong`,
/// so the classification remains `weakly_exposed` (matching the sibling
/// `python_broad_boolean_assertion` golden), only the relation/oracle/card change.
///
/// Strictly gated so it never over-links and never collides with `ConstructCall`
/// (the inline `C()(...)` shape, which is checked first):
///   A. the owner is a `__call__` method;
///   B. the test imports the owner's class by name or alias (blocks a same-named
///      class in an unrelated module);
///   C. exactly one real `Class(` construction appears (call boundary, not a
///      comment/string) and it is *not* called inline (inline is `ConstructCall`);
///   D. that construction is a direct assignment `local = Class(` on its line —
///      keyword-arg / wrapper shapes like `Retrying(stop=stop_after_attempt(3))`
///      fail here and stay uncertain;
///   E. the bound `local` is itself called `local(`, and it is assigned exactly
///      once (a reassigned / rebound local is ambiguous and is rejected).
pub(super) fn local_binding_calls_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    // Guard A: only callable-class `__call__` owners.
    if owner.name != "__call__"
        || !matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        )
    {
        return false;
    }
    let Some((class_name, _)) = owner.qualified_name.rsplit_once('.') else {
        return false;
    };
    if class_name.is_empty() || !class_name.chars().all(is_python_identifier_char) {
        return false;
    }
    // Guard B: the test must import the owner's class.
    let imports_class = test
        .imports
        .iter()
        .any(|import| import.imported == class_name || import.alias == class_name);
    if !imports_class {
        return false;
    }
    let body = &test.body_text;
    let needle = format!("{class_name}(");
    // Guard C: exactly one real, non-inline `Class(` construction.
    let mut constructions = body.match_indices(&needle).filter(|(idx, _)| {
        python_callee_start_has_boundary(body, *idx)
            && !line_prefix_looks_like_comment_or_string(body, *idx)
    });
    let Some((idx, _)) = constructions.next() else {
        return false;
    };
    if constructions.next().is_some() {
        // More than one construction of the class — ambiguous; stay conservative.
        return false;
    }
    // An inline `Class()(...)` is `ConstructCall` territory, not a bound local.
    if construct_result_is_called(body, idx + needle.len() - 1) {
        return false;
    }
    // Guard D: the construction is a direct assignment `local = Class(` on its line.
    let Some(local_var) = binding_target_for_construction(body, idx) else {
        return false;
    };
    // Guard E: the bound local is called, and assigned exactly once.
    contains_call_name(body, &local_var) && assignment_count(body, &local_var) == 1
}

/// Detects `factory(...)(...)` (or `module.factory(...)(...)`) that invokes a
/// nested function the factory returns by bare name, matching the reach of
/// `conv = factory(...); conv(...)` when the local shares the nested name
/// (#21866). Strictly gated so a bare factory call without a chained call on
/// the result, or a sibling nested function the factory does not return, never
/// links.
pub(super) fn inline_factory_return_calls_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    if !owner.nested_returned_by_parent
        || owner.owner_kind != Some(OwnerKind::Function)
        || !owner.class_path.is_empty()
    {
        return false;
    }
    let Some((parent_path, _)) = owner.qualified_name.rsplit_once('.') else {
        return false;
    };
    let Some(factory) = nested_parent_bare_name(owner, parent_path) else {
        return false;
    };
    let mut callees = module_callees_named(test, owner, factory, true);
    if callees.is_empty() && bare_name_is_the_owner_modules(test, owner, factory) {
        callees.push(factory.to_string());
    }
    callees.into_iter().any(|callee| {
        if let Some((receiver, factory_name)) = callee.rsplit_once('.') {
            factory_name == factory
                && body_has_inline_chained_factory_call(
                    &test.body_text,
                    Some(receiver),
                    factory_name,
                )
        } else {
            body_has_inline_chained_factory_call(&test.body_text, None, &callee)
        }
    })
}

/// Whether the bare `name` in the test is the one the owner's module defines:
/// the test sits in that module, or a star import or an import of the name
/// brings it from that module or a package above it. A `make` from another
/// module, one the test file defines, or one nothing imports is another
/// function (#21866).
fn bare_name_is_the_owner_modules(test: &PythonTest, owner: &PythonOwner, name: &str) -> bool {
    // Not `PythonTestRebinding::rebinds`: a star import alone makes that one
    // answer yes for every name.
    let rebinding = &test.constant_rebinding;
    if test_binds_local(test, name)
        || rebinding.names.iter().any(|bound| bound == name)
        || rebinding.module_rebinds(name)
    {
        return false;
    }
    if test.file == owner.file {
        return true;
    }
    test.imports.iter().any(|import| {
        module_contains_owner(&import.source_module, owner)
            && if import.imported == "*" {
                !test.imports.iter().any(|other| {
                    other.alias == name
                        || (other.imported == "*" && other.source_module != import.source_module)
                }) && !rebinding.module_bound.iter().any(|bound| bound == name)
            } else {
                import.imported == name
                    && import.alias == name
                    && !another_import_binds(test, import)
            }
    })
}

fn body_has_inline_chained_factory_call(body: &str, receiver: Option<&str>, factory: &str) -> bool {
    let needle = match receiver {
        None => format!("{factory}("),
        Some(recv) => format!("{recv}.{factory}("),
    };
    body.match_indices(&needle).any(|(idx, _)| {
        let open_paren = idx + needle.len() - 1;
        (receiver.is_none() && is_bare_call_site(body, idx)
            || receiver.is_some() && python_callee_start_has_boundary(body, idx))
            && !line_prefix_looks_like_comment_or_string(body, idx)
            && construct_result_is_called(body, open_paren)
    })
}

/// Given the byte index of a `Class(` construction, returns the single local
/// variable it is directly assigned to on the same line — `local = Class(` yields
/// `Some("local")`. Returns `None` for keyword-argument (`stop=Class(`), chained
/// (`a = b = Class(`), augmented, attribute-target (`self.x = Class(`), or any
/// non-bare-identifier assignment, so wrapper/dispatch shapes stay uncertain.
pub(super) fn binding_target_for_construction(
    body_text: &str,
    construction_idx: usize,
) -> Option<String> {
    let line_start = body_text[..construction_idx]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let prefix = body_text[line_start..construction_idx].trim();
    // Require the line to be exactly `<identifier> =` immediately before `Class(`.
    let assign = prefix.strip_suffix('=')?;
    // Reject compound/comparison/augmented operators (`==`, `!=`, `<=`, `+=`, ...).
    if assign.ends_with([
        '=', '!', '<', '>', '+', '-', '*', '/', '%', '&', '|', '^', '~', ':',
    ]) {
        return None;
    }
    let name = assign.trim();
    if name.is_empty()
        || name.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        || !name.chars().all(is_python_identifier_char)
    {
        return None;
    }
    Some(name.to_string())
}

/// Whether `var`, bound more than once, holds an instance built by
/// `class_local(...)` after every binding: each binding is a `var =
/// class_local(...)` statement of the test function itself, with that call as
/// the whole value. Such a test rebuilds its receiver (`k = K(); ...; k =
/// K(100)`), so whichever instance a later call sees, it is the class's.
///
/// That is a claim about the class a call on `var` runs on, not about one
/// instance: a reader of state the call left behind must not use it.
///
/// Refuses every other shape it reads: another value (a mock, another class,
/// a factory, a conditional expression), a binding under `if`, `for`, `while`,
/// `with`, `try` or `match`, any other binding form of `var`, `var` as a
/// parameter, a body that binds the class spelling itself, a body that spells
/// the letters `nonlocal` or `global` anywhere, a body with a `;`, a line
/// ending in `\`, or a control character or blank other than a space, a tab
/// and a line feed (with its carriage return) anywhere, strings and comments
/// included, and a construction that does not start its own line as
/// `var = ...`. A binding spelled with a compatibility form of `var` that
/// Python normalises to it (a full-width `v`) is not read, here or by the
/// single-binding rule.
fn rebuilt_only_by(body: &str, var: &str, class_local: &str) -> bool {
    let root = class_local.split('.').next().unwrap_or(class_local);
    // A nested scope reaches this one only through `nonlocal` or `global`,
    // and either may list `var` or the class after other names
    // (`nonlocal other, v`), which the keyword scan below does not read.
    if text_contains(body, "nonlocal") || text_contains(body, "global") {
        return false;
    }
    if keyword_or_operator_binds_text(body, var, true)
        || plain_assignment_lines(body, root) > 0
        || keyword_or_operator_binds_text(body, root, false)
    {
        return false;
    }
    let Some((parameters, statements)) = super::sink_alignment::parse_test_function_scope(body)
    else {
        return false;
    };
    if parameters.iter().any(|parameter| parameter == var) {
        return false;
    }
    // Any other statement that binds the class spelling. The scope walk asks
    // for two bindings, so it reads the statements twice. An unaliased import
    // of the name is the import the class is read from; for a dotted
    // spelling only `import pkg.mod` is, since `from other import pkg` binds
    // the root to another object.
    let dotted = root != class_local;
    let mut twice: Vec<Stmt> = statements
        .iter()
        .filter(|statement| !is_unaliased_import(statement, dotted))
        .cloned()
        .collect();
    twice.extend_from_within(..);
    if super::module_constants::body_rebinds_name(&twice, root) {
        return false;
    }
    let constructs = |statement: &Stmt| {
        let Stmt::Assign(assign) = statement else {
            return false;
        };
        let ([Expr::Name(target)], Expr::Call(call)) =
            (assign.targets.as_slice(), assign.value.as_ref())
        else {
            return false;
        };
        // The statement begins with the name itself: `(v) = Cls()`, on one
        // line or several, binds `v` but is left with the other statements,
        // where the scope walk below counts it as a further binding.
        target.id.as_str() == var
            && target.range().start() == assign.range().start()
            && spelled_as(call.func.as_ref(), class_local)
    };
    let (built, mut rest): (Vec<Stmt>, Vec<Stmt>) = statements.into_iter().partition(constructs);
    // Each construction starts a physical line of its own as `var = ...`.
    // Readers that scan the test's lines for a binding of `var` then see
    // every one of them, as they see a single binding. A construction is a
    // top-level statement that begins with its bare target (`constructs`), so
    // with no `;`, no `\` continuation and no line break or blank other than
    // the ones `str::lines` and the line counter read, it is one counted
    // line; equal counts then leave no look-alike line (in a string, or a
    // keyword argument) for the readers to take as a further binding.
    if text_contains(body, ";")
        || has_unread_line_break_or_blank(body)
        || body.lines().any(|line| line.trim_end().ends_with('\\'))
        || built.len() != plain_assignment_lines(body, var)
    {
        return false;
    }
    // Keeping one construction, any further binding of `var` left in the
    // body makes the shared scope walk see it bound twice.
    let Some(first) = built.into_iter().next() else {
        return false;
    };
    rest.push(first);
    !super::module_constants::body_rebinds_name(&rest, var)
}

/// Whether `body` has a line break `str::lines` does not split on, or a
/// blank other than a space or a tab: a bare carriage return, a form feed,
/// any other control character, or a non-ASCII space. Python (or the parser)
/// may end a line or skip a blank there where the line scans do not.
fn has_unread_line_break_or_blank(body: &str) -> bool {
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        let read = match ch {
            ' ' | '\t' | '\n' => true,
            '\r' => chars.peek() == Some(&'\n'),
            _ => !ch.is_control() && !ch.is_whitespace(),
        };
        if !read {
            return true;
        }
    }
    false
}

fn is_unaliased_import(statement: &Stmt, dotted: bool) -> bool {
    let names = match statement {
        Stmt::Import(import) => &import.names,
        Stmt::ImportFrom(import) if !dotted => &import.names,
        _ => return false,
    };
    names.iter().all(|alias| alias.asname.is_none())
}

/// Whether `callee` is the name or dotted attribute path `spelled`. A call
/// inside the path (`K()()`, `factory().K()`) is another callee.
fn spelled_as(callee: &Expr, spelled: &str) -> bool {
    match callee {
        Expr::Name(name) => name.id.as_str() == spelled,
        Expr::Attribute(attribute) => spelled.rsplit_once('.').is_some_and(|(value, attr)| {
            attribute.attr.as_str() == attr && spelled_as(&attribute.value, value)
        }),
        _ => false,
    }
}

/// Counts the test body's bindings of `name` by assignment, so a reassigned
/// binding is rejected. The count is the plain `name = ...` lines; one such
/// line counts as two when the parsed scope holds another binding of the
/// name. The line reading alone misses a tuple target (`v, old = old, v`), a
/// chained target (`w = v = other`), a starred or bracketed target, an
/// annotated assignment and a second statement after `;`, so a local rebound
/// that way still read as bound once to its first value (#17878). A tuple
/// value, a subscript index and a call argument never bind the name.
pub(super) fn assignment_count(body_text: &str, name: &str) -> usize {
    let lines = plain_assignment_lines(body_text, name);
    if lines == 1 && parsed_receiver_rebound(body_text, name) {
        2
    } else {
        lines
    }
}

/// Counts lines that are a direct assignment `name = ...` (whole-token
/// target, not `==`, not an augmented assignment, not a substring of a longer
/// identifier or an attribute like `self.name`).
fn plain_assignment_lines(body_text: &str, name: &str) -> usize {
    body_text
        .lines()
        .filter(|line| {
            let trimmed = line.trim_start();
            let Some(rest) = trimmed.strip_prefix(name) else {
                return false;
            };
            // Whole-token boundary: the char after `name` ends the identifier.
            if rest.chars().next().is_some_and(is_python_identifier_char) {
                return false;
            }
            let rest = rest.trim_start();
            rest.starts_with('=') && !rest.starts_with("==")
        })
        .count()
}

/// How many lines [`plain_assignment_lines`] counts for each name `body_text`
/// assigns, from one pass over the text.
fn plain_assignment_counts(body_text: &str) -> std::collections::HashMap<&str, usize> {
    let mut counts = std::collections::HashMap::new();
    for line in body_text.lines() {
        let trimmed = line.trim_start();
        let rest = trimmed.trim_start_matches(is_python_identifier_char);
        let name = &trimmed[..trimmed.len() - rest.len()];
        let rest = rest.trim_start();
        if !name.is_empty() && rest.starts_with('=') && !rest.starts_with("==") {
            *counts.entry(name).or_insert(0) += 1;
        }
    }
    counts
}

fn import_alias_calls_owner(
    test: &PythonTest,
    owner: &PythonOwner,
    require_owner_module_for_name_import: bool,
) -> bool {
    // A method/classmethod cannot be imported directly by its bare name, so the
    // `import.imported == owner.name` branch would only ever match a same-named
    // free function in an unrelated module — a false relation that then feeds a
    // false-`exposed`. Restrict that branch to non-method owners.
    let is_method_owner = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    );
    // The call an exception assertion's callable form makes
    // (`assertRaises(E, levels.parse, "")`, RIPR-SPEC-0238 rule 13) is a
    // call of the test like one written in its body.
    let calls = |spelled: &dyn Fn(&str) -> bool| {
        spelled(&test.body_text)
            || test
                .assertions
                .iter()
                .filter_map(|assertion| assertion.callable_call.as_deref())
                .any(spelled)
    };
    test.imports.iter().any(|import| {
        (!is_method_owner
            && import.imported == owner.name
            && import.alias != owner.name
            && (if require_owner_module_for_name_import {
                import_source_module_matches_owner(import, owner, &test.file)
            } else {
                import_module_may_be_owners(import, owner, &test.file)
            })
            && !test_rebinds_import_alias(test, &import.alias)
            && calls(&|text| contains_call_name(text, &import.alias)))
            || (imported_module_matches_owner(import, owner, &test.file)
                // A parameter, fixture or assignment named like the module
                // alias (`def test_one(pkg): pkg.one(...)`) calls a local
                // value, not the imported module.
                && !test_rebinds_import_alias(test, &import.alias)
                && calls(&|text| contains_attribute_call(text, &import.alias, &owner.name)))
            || (!is_method_owner
                && submodule_receivers(import, owner, &test.file)
                    .into_iter()
                    .chain(star_export_submodule_receivers(import, owner, test))
                    .any(|receiver| {
                        calls(&|text| contains_attribute_call(text, &receiver, &owner.name))
                    })
                && !test_rebinds_import_alias(test, &import.alias))
    })
}

/// Callee spellings with which `test` calls a free-function owner with module
/// identity (#4567): the local bound by `from <owner module> import owner [as
/// alias]` (including a package re-export), and `receiver.owner` for every
/// receiver that reaches the owner's module by its dotted path
/// ([`submodule_receivers`]), or a re-exporting package alias. A local that
/// shadows the import is not a spelling. Methods have none.
pub(super) fn owner_module_callees(test: &PythonTest, owner: &PythonOwner) -> Vec<String> {
    module_callees_named(test, owner, &owner.name, true)
}

/// The spellings a test uses for the top-level function `name` of the owner's
/// module, through the same provenance checks as [`owner_module_callees`].
/// `reexported` also accepts the owner's package re-exports, which only hold
/// when `name` is the owner's own name.
pub(super) fn module_callees_named(
    test: &PythonTest,
    owner: &PythonOwner,
    name: &str,
    reexported: bool,
) -> Vec<String> {
    if matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) || owner.is_module_owner()
    {
        return Vec::new();
    }
    let mut callees = Vec::new();
    for import in &test.imports {
        if test_rebinds_import_alias(test, &import.alias) || another_import_binds(test, import) {
            continue;
        }
        if import.imported == name && import_source_module_matches_owner(import, owner, &test.file)
        {
            callees.push(import.alias.clone());
        }
        // The package name must still identify the owner's package for this test:
        // a same-project plain module or a rival root can shadow it (#13745,
        // #13786), exactly as it gates `submodule_receivers` (#13988).
        let reexporting_package = reexported
            && bound_reexporting_module(import, owner, &owner.reexport_modules)
                .is_some_and(|module| module_name_identifies_owner_for(owner, module, &test.file));
        let receivers = submodule_receivers(import, owner, &test.file)
            .into_iter()
            .chain(star_export_submodule_receivers(import, owner, test))
            .chain(reexporting_package.then(|| import.alias.clone()));
        for receiver in receivers {
            callees.push(format!("{receiver}.{name}"));
        }
    }
    callees.sort();
    callees.dedup();
    callees
}

/// Locals the test body binds exactly once to the result of an owner call
/// through one of `callees` (`result = utils.sign(0)`), so an assertion on the
/// local observes the owner's output (#4567). For a coroutine owner
/// (`awaited`), `result = await sign(0)` or `result = asyncio.run(sign(0))`
/// binds the value its body returned too; awaiting any other owner's result reads a different value.
pub(super) fn owner_result_locals(
    test: &PythonTest,
    callees: &[String],
    awaited: bool,
) -> Vec<String> {
    let body = test.body_text.as_str();
    let assigned = plain_assignment_counts(body);
    let mut locals = Vec::new();
    let mut line_start = 0usize;
    for line in body.split_inclusive('\n') {
        let start = line_start;
        line_start += line.len();
        let Some(eq) = line.find('=') else {
            continue;
        };
        let (target, value) = (line[..eq].trim(), &line[eq + 1..]);
        // The checks below read the test up to this line, so a name assigned
        // again (`got = f(1)`, `got = f(2)`, ..) is dropped before them.
        if assigned.get(target) != Some(&1) {
            continue;
        }
        let mut value_start = start + eq + 1 + (value.len() - value.trim_start().len());
        let mut value = value.trim_start();
        let mut run_end = None;
        if awaited {
            if let Some(rest) = value
                .strip_prefix("await")
                .filter(|rest| rest.starts_with([' ', '\t', '(']))
            {
                value_start += value.len() - rest.trim_start().len();
                value = rest.trim_start();
            } else {
                // `got = asyncio.run(load(1))` binds what the body returned
                // too (#23508).
                run_end = super::wrapped_call::coroutine_run_end(body, value_start, test, &|at| {
                    whole_owner_call_end(body, at, callees)
                });
                if run_end.is_none() {
                    continue;
                }
            }
        }
        // The whole assigned value must be the owner call, so the local holds
        // its result on every path (`r = sign(0)`, not `r = sign(0) or 1`).
        // A sole-argument materializer (`r = list(gen(0))`) keeps that result.
        let is_whole_call = run_end
            .or_else(|| whole_owner_call_end(body, value_start, callees))
            .is_some_and(|end| {
                let after = body[end..].split('\n').next().unwrap_or_default();
                let after = after.trim();
                after.is_empty() || after.starts_with('#')
            });
        if super::static_limits::is_simple_python_identifier(target)
            && !value.starts_with('=')
            && is_whole_call
            && !python_text_hides_code(body, start + (line.len() - line.trim_start().len()))
            && bracket_depth_at(body, start) == 0
            && assignment_count(body, target) == 1
            && !binds_other_than_assignment(test, target)
            && !test.fixtures.iter().any(|fixture| fixture == target)
        {
            locals.push(target.to_string());
        }
    }
    locals.sort();
    locals.dedup();
    locals
}

/// Locals a test binds once to the whole result of the owner method called on
/// a receiver bound to the owner's class (#17650): `response =
/// View().patch_cache_headers(r)`, `total = cart.total()` with `cart =
/// Cart(...)` assigned once, a setup-hook receiver, or `Cls.method(...)` on
/// the class itself. The method-owner counterpart of [`owner_result_locals`]:
/// an assertion operand naming such a local observes the method's output as
/// the inline call would.
pub(super) fn owner_method_result_locals(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
) -> Vec<String> {
    let body = test.body_text.as_str();
    let class_locals = owner_class_locals(test, owner, class);
    let mut receivers = owner_method_called_locals(test, owner, class, method);
    receivers.extend(setup_bound_receivers(test, owner, class, method));
    let needle = format!(".{method}(");
    let bound_receiver = |receiver: &str| {
        let receiver = receiver.trim();
        if receivers.iter().any(|bound| bound == receiver)
            || class_locals.iter().any(|local| local == receiver)
        {
            return true;
        }
        // `Cls(...)` exactly: the callee is a class local and its call spans
        // the whole receiver.
        receiver.ends_with(')')
            && inline_construct_callee(receiver).is_some_and(|callee| {
                class_locals.iter().any(|local| local == callee)
                    && receiver.starts_with(callee)
                    && super::no_behavior::matching_call_paren(receiver, callee.len())
                        .is_some_and(|close| close + 1 == receiver.len())
            })
    };
    let assigned = plain_assignment_counts(body);
    let mut locals = Vec::new();
    let mut line_start = 0usize;
    for line in body.split_inclusive('\n') {
        let start = line_start;
        line_start += line.len();
        let Some(eq) = line.find('=') else {
            continue;
        };
        let target = line[..eq].trim();
        let raw_value = &line[eq + 1..];
        let value_start = start + eq + 1 + (raw_value.len() - raw_value.trim_start().len());
        let value = raw_value.trim();
        if value.starts_with('=')
            || assigned.get(target) != Some(&1)
            || !super::static_limits::is_simple_python_identifier(target)
        {
            continue;
        }
        // The whole value is one `<receiver>.method(...)` call.
        let whole_call = value.rmatch_indices(&needle).any(|(dot, _)| {
            let open = value_start + dot + needle.len() - 1;
            super::no_behavior::matching_call_paren(body, open)
                .is_some_and(|close| close + 1 == value_start + value.len())
                && bound_receiver(&value[..dot])
        });
        if whole_call
            && !python_text_hides_code(body, start + (line.len() - line.trim_start().len()))
            && bracket_depth_at(body, start) == 0
            && assignment_count(body, target) == 1
            && !binds_other_than_assignment(test, target)
            && !super::method_result_local::result_local_mutated(body, target, &|name| {
                builtin_is_shadowed(test, name)
            })
            && !test.fixtures.iter().any(|fixture| fixture == target)
            && !locals.iter().any(|local| local == target)
        {
            locals.push(target.to_string());
        }
    }
    locals
}

/// End (exclusive) of the expression at `start` when it is exactly one owner
/// call, optionally wrapped in sole-argument [`MATERIALIZING_WRAPPERS`].
fn whole_owner_call_end(body: &str, start: usize, callees: &[String]) -> Option<usize> {
    let value = &body[start..];
    for callee in callees {
        if let Some(rest) = value.strip_prefix(callee.as_str()) {
            let open = start + callee.len() + (rest.len() - rest.trim_start().len());
            if rest.trim_start().starts_with('(') {
                return super::no_behavior::matching_call_paren(body, open).map(|close| close + 1);
            }
        }
    }
    // An empty prefix is an ordinary parenthesized expression.
    for wrapper in std::iter::once("").chain(MATERIALIZING_WRAPPERS) {
        let Some(rest) = value.strip_prefix(wrapper) else {
            continue;
        };
        let trimmed = rest.trim_start();
        if !trimmed.starts_with('(') {
            continue;
        }
        let open = start + wrapper.len() + (rest.len() - trimmed.len());
        let close = super::no_behavior::matching_call_paren(body, open)?;
        let inner = open + 1 + (body[open + 1..].len() - body[open + 1..].trim_start().len());
        let inner_end = whole_owner_call_end(body, inner, callees)?;
        return body
            .get(inner_end..close)?
            .trim()
            .is_empty()
            .then_some(close + 1);
    }
    None
}

/// Open-bracket depth at byte `idx` of `text`, skipping quoted strings, so a
/// `name=value` line inside a multi-line call reads as a keyword argument,
/// not an assignment.
fn bracket_depth_at(text: &str, idx: usize) -> usize {
    let bytes = &text.as_bytes()[..idx];
    let mut depth = 0usize;
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'#' => {
                cursor += bytes[cursor..]
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .unwrap_or(bytes.len() - cursor);
            }
            quote @ (b'\'' | b'"') => {
                let triple = bytes[cursor..].starts_with(&[quote; 3]);
                let delimiter: &[u8] = if triple { &[quote; 3] } else { &[quote] };
                cursor += delimiter.len();
                while cursor < bytes.len() && !bytes[cursor..].starts_with(delimiter) {
                    cursor += if bytes[cursor] == b'\\' { 2 } else { 1 };
                }
                cursor += delimiter.len();
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                cursor += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                cursor += 1;
            }
            _ => cursor += 1,
        }
    }
    depth
}

/// Bracket depth of an asserted operand in an assertion's text: `0` in an
/// `assert` statement, `1` inside an assertion call's arguments
/// (`self.assertEqual(...)`). `None` when the text is neither shape.
pub(super) fn oracle_operand_depth(text: &str) -> Option<usize> {
    if text
        .strip_prefix("assert")
        .and_then(|rest| rest.chars().next())
        .is_some_and(char::is_whitespace)
    {
        return Some(0);
    }
    let (callee, _) = text.split_once('(')?;
    (!callee.is_empty()
        && callee
            .chars()
            .all(|ch| ch == '.' || is_python_identifier_char(ch))
        && text.trim_end().ends_with(')'))
    .then_some(1)
}

/// Whether an assertion's text calls `callee` (with an identifier boundary:
/// `utils.sign(`, not `myutils.sign(`) as an asserted operand, not nested
/// inside another call (`always_true(utils.sign(0))` asserts the
/// wrapper's result, which may ignore the owner's output).
pub(super) fn oracle_operand_calls(text: &str, callee: &str) -> bool {
    let Some(depth) = oracle_operand_depth(text) else {
        return false;
    };
    let needle = format!("{callee}(");
    text.match_indices(&needle).any(|(idx, _)| {
        python_callee_start_has_boundary(text, idx)
            && !line_prefix_looks_like_comment_or_string(text, idx)
            && reaches_operand_depth(
                text,
                idx,
                idx + needle.len() - 1,
                depth,
                &MATERIALIZING_WRAPPERS,
            )
    })
}

/// Whether an exception assertion calls `callee` in the code it runs: its
/// `with` body, or the rule 13 callable call. `gate_text` is the assertion's
/// gate text and `item_text` its own call, which the gate text starts with.
///
/// An exception assertion compares no operand (RIPR-SPEC-0238 rule 4), so the
/// operand-depth reading of [`oracle_operand_calls`] never finds the call
/// that raises: it is a statement of the body, not an argument of
/// `pytest.raises(...)`. Nesting does not hide it either, since Python
/// evaluates `wrap(utils.parse(""))` arguments before `wrap` runs. A call
/// deferred by a `lambda` or a nested `def`/`class` does not run in the body
/// and is not read, nor is one spelled in a comment or a string, including a
/// triple-quoted string opened on an earlier line.
///
/// A rule 14 comparison joined after the body (`assert str(exc.value) ==
/// ...`) runs after the `with`, when the error was already raised, so an
/// owner call there is not the call that raises and is not read.
pub(super) fn exception_body_calls(
    gate_text: &str,
    item_text: &str,
    body_end: Option<usize>,
    callee: &str,
) -> bool {
    let Some(body) = exception_body(gate_text, item_text, body_end) else {
        return false;
    };
    if exception_body_defers(body) {
        return false;
    }
    let needle = format!("{callee}(");
    body.match_indices(&needle).any(|(idx, _)| {
        python_callee_start_has_boundary(body, idx) && !python_text_hides_code(body, idx)
    })
}

/// Whether `token` appears as a visible whole identifier in the exception
/// body of an assertion (see [`exception_body_calls`]). The item itself
/// (its `match=` pattern), anything before the `with`, and the rule 14
/// comparison appended after the body are not read, nor is a token spelled
/// only inside a string or comment or deferred by a `lambda`/`def`/`class`.
pub(super) fn exception_body_observes_token(
    gate_text: &str,
    item_text: &str,
    body_end: Option<usize>,
    token: &str,
) -> bool {
    if token.is_empty() {
        return false;
    }
    let Some(body) = exception_body(gate_text, item_text, body_end) else {
        return false;
    };
    if exception_body_defers(body) {
        return false;
    }
    body.match_indices(token).any(|(idx, _)| {
        let before = body[..idx].chars().next_back();
        let after = body[idx + token.len()..].chars().next();
        !before.is_some_and(is_python_identifier_char)
            && !after.is_some_and(is_python_identifier_char)
            && !python_text_hides_code(body, idx)
    })
}

/// The exception body of an assertion's gate text: the text after its item,
/// ending at the recorded body boundary, or at the appended rule 14 comparison
/// when the fact predates that boundary (see [`exception_body_text`]).
pub(super) fn exception_body<'a>(
    gate_text: &'a str,
    item_text: &str,
    body_end: Option<usize>,
) -> Option<&'a str> {
    let rest = gate_text
        .strip_prefix(item_text)
        .and_then(|rest| rest.strip_prefix('\n'))?;
    let start = gate_text.len() - rest.len();
    let end = body_end
        .filter(|end| *end >= start && *end <= gate_text.len())
        .unwrap_or_else(|| start + exception_body_text(rest).len());
    Some(&gate_text[start..end])
}

/// Whether a `lambda` or nested `def`/`class` in the body defers its calls,
/// so nothing in it runs as the body runs. A line that only spells `def ` or
/// `class ` inside a string or docstring defines nothing (#14754 review), so
/// it is read only where code is visible.
fn exception_body_defers(body: &str) -> bool {
    let visible = |idx: usize| !python_text_hides_code(body, idx);
    let mut offset = 0usize;
    let defers_by_keyword = body.split_inclusive('\n').any(|line| {
        let line_start = offset;
        offset += line.len();
        let text = line.trim_start();
        let start = line_start + (line.len() - text.len());
        visible(start)
            && ["def ", "async def ", "class "]
                .iter()
                .any(|keyword| text.starts_with(keyword))
    });
    let defers_by_lambda = body.match_indices("lambda").any(|(idx, word)| {
        let before = body[..idx].chars().next_back();
        let after = body[idx + word.len()..].chars().next();
        !before.is_some_and(is_python_identifier_char)
            && !after.is_some_and(is_python_identifier_char)
            && visible(idx)
    });
    defers_by_keyword || defers_by_lambda
}

/// The `with` body (or callable call) of an exception assertion's gate text
/// after its item: the first line, which the gate text holds trimmed, and the
/// lines after it that keep their indentation. The first later line at column
/// 0 is the rule 14 comparison the gate text appends, which is not body.
fn exception_body_text(after_item: &str) -> &str {
    let mut end = 0;
    for (index, line) in after_item.split_inclusive('\n').enumerate() {
        if index > 0 && !line.starts_with(char::is_whitespace) {
            break;
        }
        end += line.len();
    }
    &after_item[..end]
}

/// Builtins that only re-materialize their one argument, so a call wrapped in
/// them (`list(utils.sign(0))`) still asserts the owner's output. Any other
/// wrapper may ignore it (`always_true(utils.sign(0))`).
const MATERIALIZING_WRAPPERS: [&str; 5] = ["list", "tuple", "set", "frozenset", "sorted"];

/// Wrappers that keep the entry's element order. `sorted`/`set`/`frozenset`
/// erase the ordering `__reversed__` determines, so a protocol entry under them
/// asserts nothing about the owner.
const ORDER_PRESERVING_WRAPPERS: [&str; 2] = ["list", "tuple"];

/// Whether the call starting at `start` (its `(` at `open`) sits at the
/// asserted operand `depth`, directly or only inside the given `wrappers`
/// that take it as their sole argument.
fn reaches_operand_depth(
    text: &str,
    start: usize,
    open: usize,
    depth: usize,
    wrappers: &[&str],
) -> bool {
    let (mut start, mut open) = (start, open);
    loop {
        let here = bracket_depth_at(text, start);
        if here == depth {
            return true;
        }
        if here < depth {
            return false;
        }
        let Some(close) = super::no_behavior::matching_call_paren(text, open) else {
            return false;
        };
        if !text[close + 1..].trim_start().starts_with(')') {
            return false;
        }
        let Some(before) = text[..start].trim_end().strip_suffix('(') else {
            return false;
        };
        let name_start = before
            .char_indices()
            .rev()
            .find(|(_, ch)| !is_python_identifier_char(*ch))
            .map_or(0, |(at, ch)| at + ch.len_utf8());
        if !wrappers.contains(&&before[name_start..]) || before[..name_start].ends_with('.') {
            return false;
        }
        (start, open) = (name_start, before.len());
    }
}

/// Whether an assertion's text names the local `name` as an asserted operand
/// (`assert rate == 0.15`), not as an argument of another call or an
/// attribute of something else.
pub(super) fn oracle_operand_names(text: &str, name: &str) -> bool {
    oracle_operand_name_count(text, name) > 0
}

/// How many times [`oracle_operand_names`] finds `name` as an operand.
pub(super) fn oracle_operand_name_count(text: &str, name: &str) -> usize {
    let Some(depth) = oracle_operand_depth(text) else {
        return 0;
    };
    if name.is_empty() {
        return 0;
    }
    text.match_indices(name)
        .filter(|(idx, _)| {
            let idx = *idx;
            let end = idx + name.len();
            !text[..idx]
                .chars()
                .next_back()
                .is_some_and(|prev| prev == '.' || is_python_identifier_char(prev))
                && !next_char_is_identifier(text, end)
                && !python_text_hides_code(text, idx)
                && bracket_depth_at(text, idx) == depth
        })
        .count()
}

/// Receivers that reach the owner's module through an import, by its full
/// dotted module path (#4560). The import binds module path `P`
/// (`import P [as A]`, or `from S import m [as A]` with `P = S.m`). When `P`
/// is the owner's module the receiver is `A`; this covers a package
/// `__init__.py` owner (`from dateutil import zoneinfo` for
/// `src/dateutil/zoneinfo/__init__.py`), whose file stem `__init__` never
/// matches. When the owner's module is `P.<rest>` the receiver is `A.<rest>`:
/// `import click` reaches `click.utils._expand_args(`. Only exact dotted
/// paths match, never a file stem. A module name another workspace project
/// also produces reaches nothing from outside the owner's project (#4566).
/// Receivers for a star import when the package `__all__` exports the owner's
/// submodule stem (#22149). Call only where a test's call is matched to the
/// owner; [`submodule_receivers`] keeps the `main` signature for the rest.
pub(super) fn star_export_submodule_receivers(
    import: &PythonImport,
    owner: &PythonOwner,
    test: &PythonTest,
) -> Vec<String> {
    if import.imported != "*" {
        return Vec::new();
    }
    if let Some(receiver) = star_import_submodule_receiver(import, owner, &test.file)
        && !star_exported_submodule_shadowed(test, import, &receiver)
        && !test.constant_rebinding.assigns_attribute(&owner.name)
    {
        vec![receiver]
    } else {
        Vec::new()
    }
}

pub(super) fn submodule_receivers(
    import: &PythonImport,
    owner: &PythonOwner,
    test_file: &Path,
) -> Vec<String> {
    // Every owner module path joins segments of the owner's file path, so a
    // bound name whose last segment that path never spells reaches none of
    // them; this skips the allocations below for most imports (#10914).
    let last = import.imported.rsplit('.').next().unwrap_or_default();
    if !last.is_empty() && owner.file.to_str().is_some_and(|file| !file.contains(last)) {
        debug_assert!(
            submodule_receivers_scan(import, owner, test_file).is_empty(),
            "`{last}` is absent from {} yet reaches it",
            owner.file.display()
        );
        return Vec::new();
    }
    submodule_receivers_scan(import, owner, test_file)
}

fn star_exported_submodule_shadowed(
    test: &PythonTest,
    star_import: &PythonImport,
    receiver: &str,
) -> bool {
    test_rebinds_import_alias(test, receiver)
        || test.imports.iter().any(|other| {
            other.alias == receiver
                && (other.source_module != star_import.source_module || other.imported != "*")
        })
}

fn submodule_receivers_scan(
    import: &PythonImport,
    owner: &PythonOwner,
    test_file: &Path,
) -> Vec<String> {
    if !import_module_may_be_owners(import, owner, test_file) {
        return Vec::new();
    }
    let bound = if import.source_module.is_empty() {
        import.imported.clone()
    } else {
        format!("{}.{}", import.source_module, import.imported)
    };
    let prefix = format!("{bound}.");
    owner_import_modules_for(owner, test_file)
        .iter()
        .filter_map(|path| {
            if *path == bound {
                Some(import.alias.clone())
            } else {
                path.strip_prefix(&prefix)
                    .filter(|rest| !rest.is_empty())
                    .map(|rest| format!("{}.{rest}", import.alias))
            }
        })
        .collect()
}

/// Whether another import of the test binds the same name to something else
/// (`from app import http` and `from app import fake as http`): the last one
/// to run wins, and ripr does not order them.
fn another_import_binds(test: &PythonTest, import: &PythonImport) -> bool {
    test.imports.iter().any(|other| {
        other.alias == import.alias
            && (other.imported != import.imported || other.source_module != import.source_module)
    })
}

/// The one of `modules`, the owner's re-exporting packages and modules, that
/// the import binds: `import app.http as h`, or `from app import http` when
/// `app/http.py` is a plain module. `reexports.rs` leaves a plain module out
/// when its package may bind the name to something else; it does not check
/// that for a package, so `from parent import package` binds none.
fn bound_reexporting_module<'o>(
    import: &PythonImport,
    owner: &'o PythonOwner,
    modules: &'o [String],
) -> Option<&'o str> {
    if import.source_module.is_empty() {
        return modules
            .iter()
            .find(|module| **module == import.imported)
            .map(String::as_str);
    }
    owner
        .importing_modules
        .iter()
        .find(|module| {
            module
                .strip_suffix(import.imported.as_str())
                .and_then(|rest| rest.strip_suffix('.'))
                == Some(import.source_module.as_str())
                && modules.contains(module)
        })
        .map(String::as_str)
}

pub(super) fn imported_module_matches_owner(
    import: &PythonImport,
    owner: &PythonOwner,
    test_file: &Path,
) -> bool {
    let matches = owner
        .file
        .file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| import.imported.rsplit('.').next() == Some(stem))
        // `import humanize` / `import more_itertools as mi` binds a package
        // whose `__init__.py` re-exports the owner (`reexports.rs`). The full
        // dotted package path must match; the caller still requires the
        // owner's name through the alias (`mi.one(`).
        || bound_reexporting_module(import, owner, &owner.reexport_modules).is_some();
    matches && import_module_may_be_owners(import, owner, test_file)
}

/// Whether every module an import names could be the owner's: false when
/// one of them is a name another workspace project also produces (#4566) and
/// the test is not inside the owner's project. A plain `import X` names `X`;
/// `from M import Y` names `M` and, when `Y` is a submodule, `M.Y` (`from
/// shared import calc`).
pub(super) fn import_module_may_be_owners(
    import: &PythonImport,
    owner: &PythonOwner,
    test_file: &Path,
) -> bool {
    // Without an ambiguous src-layout name every module identifies the owner;
    // answer before formatting the dotted submodule name.
    if owner.ambiguous_src_modules.is_empty() && owner.test_local_shadows.is_empty() {
        return true;
    }
    if import.source_module.is_empty() {
        return module_name_identifies_owner_for(owner, &import.imported, test_file);
    }
    module_name_identifies_owner_for(owner, &import.source_module, test_file)
        && module_name_identifies_owner_for(
            owner,
            &format!("{}.{}", import.source_module, import.imported),
            test_file,
        )
}

/// The dotted module paths under which the owner file can be imported.
///
/// The first entry is the owner file's full repository-relative module path:
/// `src/handler.py` → `src.handler`, `src/pkg/__init__.py` → `src.pkg`.
/// Identity comparisons must use a full dotted path — a bare file stem is the
/// token-coincidence family (`src/tests/test_handler.py` importing `.handler`
/// resolves to `src.tests.handler`, a different module with the same stem).
///
/// A directory named `src` is the PyPA *src layout* import root: with
/// `src/pricing/discounts.py`, tests import `pricing.discounts` (pytest
/// `pythonpath = ["src"]` or an installed package), never `src.pricing...`. So
/// for every `src` directory segment the dotted path *below* it is also an
/// importable name of the same file (`pricing.discounts`, and in a monorepo
/// `packages/foo/src/foo/bar.py` → `foo.bar`). The full path is kept too, so
/// projects that really write `from src.pricing.discounts import ...` still
/// match. Each form is a complete module path compared by exact equality; no
/// stem or suffix matching is introduced.
pub(super) fn owner_module_paths(file: &Path) -> Vec<String> {
    let normalized = normalized_path(file);
    let mut parts = normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    if let Some(last) = parts.last_mut() {
        if let Some(stem) = last.strip_suffix(".py") {
            *last = stem;
        }
        if *last == "__init__" {
            parts.pop();
        }
    }
    let mut paths = vec![parts.join(".")];
    // Only directory segments are import roots: the final segment is the module
    // itself (`src.py` / `src/__init__.py` is a module named `src`).
    let directory_count = parts.len().saturating_sub(1);
    for (idx, part) in parts.iter().enumerate().take(directory_count) {
        // `src/` is a layout root at any depth (`packages/x/src/pkg`); `lib/`
        // only at the repository root, since a nested `lib` is usually a
        // package of its own (`pkg/lib/util.py` is `pkg.lib.util`).
        if *part == "src" || (idx == 0 && *part == "lib") {
            let below = parts.get(idx + 1..).unwrap_or_default().join(".");
            if !below.is_empty() && !paths.contains(&below) {
                paths.push(below);
            }
        }
    }
    paths
}

/// A src-layout short module name of an owner file that another workspace
/// source file also produces (#4566): `a/src/shared/calc.py` and
/// `b/src/shared/calc.py` are both importable as `shared.calc`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct AmbiguousSrcModule {
    /// The shared dotted name.
    module: String,
    /// The directory holding the owner's `src/` that yields `module`.
    owner_root: PathBuf,
    /// The same directory for every other file yielding `module`.
    rival_roots: Vec<PathBuf>,
    /// Another workspace file is importable under `module` from the same
    /// import root as the owner (#13745): a repo-root `core.py` next to
    /// `svc/a/src/core.py`, or `svc/a/core.py` beside `svc/a/src/core.py`.
    /// Which one a `core` import loads depends on `sys.path` order, so the
    /// name identifies neither and no test location resolves it.
    #[serde(default)]
    shadowed: bool,
    /// A project-relative name of an installable project that no other
    /// workspace file produces (#17534): an installed package name such as
    /// `liba.mathx`, which a test of another project imports the same way.
    #[serde(default)]
    installed_package: bool,
}

/// The src-layout short names of `file`, each with its project root (the
/// directory holding that `src` segment). Mirrors the short forms of
/// [`owner_module_paths`]; the full dotted path is never ambiguous.
fn src_layout_module_names(file: &Path) -> Vec<(String, PathBuf)> {
    let paths = owner_module_paths(file);
    let normalized = normalized_path(file);
    let segments = normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    // The dotted name below a `src` segment is the full dotted path with the
    // segments up to and including that `src` removed.
    let Some(full) = paths.first() else {
        return Vec::new();
    };
    let directory_count = segments.len().saturating_sub(1);
    segments
        .iter()
        .enumerate()
        .take(directory_count)
        .filter(|(_, part)| **part == "src")
        .filter_map(|(idx, _)| {
            let module = full.split('.').skip(idx + 1).collect::<Vec<_>>().join(".");
            (!module.is_empty() && paths.iter().skip(1).any(|path| *path == module))
                .then(|| (module, segments.iter().take(idx).collect::<PathBuf>()))
        })
        .collect()
}

/// Records on each owner the src-layout short names that another workspace
/// source file also produces, so module identity through such a name can be
/// decided by where the importing test lives. Covers the owner file's own
/// short names and the re-exporting package names `apply_package_reexports`
/// already recorded (`a/src/shared/__init__.py` and `b/src/shared/__init__.py`
/// both import as `shared`), so it must run after that pass.
pub(super) fn apply_src_module_ambiguity<'a>(
    owners: &mut [PythonOwner],
    source_files: impl Iterator<Item = &'a PathBuf>,
) {
    SrcModuleIndex::build(source_files).apply(owners);
}

/// The workspace's src-layout short names and full dotted module paths, built
/// once from every source file so repo mode, which reads one production file
/// at a time, records the same ambiguity diff mode does (#13880 follow-up).
pub(super) struct SrcModuleIndex {
    roots_by_module: BTreeMap<String, Vec<(PathBuf, PathBuf)>>,
    // Every source file by its full dotted module path, for the plain-module
    // rivals of a src short name (#13745).
    files_by_full_path: BTreeMap<String, Vec<PathBuf>>,
}

impl SrcModuleIndex {
    pub(super) fn build<'a>(source_files: impl Iterator<Item = &'a PathBuf>) -> Self {
        let mut roots_by_module: BTreeMap<String, Vec<(PathBuf, PathBuf)>> = BTreeMap::new();
        let mut files_by_full_path: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        for file in source_files {
            for (module, root) in src_layout_module_names(file) {
                roots_by_module
                    .entry(module)
                    .or_default()
                    .push((file.clone(), root));
            }
            if let Some(full) = owner_module_paths(file).into_iter().next() {
                files_by_full_path
                    .entry(full)
                    .or_default()
                    .push(file.clone());
            }
        }
        Self {
            roots_by_module,
            files_by_full_path,
        }
    }

    /// See [`apply_src_module_ambiguity`]; runs after the re-export pass.
    pub(super) fn apply(&self, owners: &mut [PythonOwner]) {
        let roots_by_module = &self.roots_by_module;
        let files_by_full_path = &self.files_by_full_path;
        for owner in owners.iter_mut() {
            let owner_file = normalized_path(&owner.file);
            let own = src_layout_module_names(&owner.file);
            let mut ambiguous = Vec::new();
            for (module, owner_root) in &own {
                let rival_roots = rival_roots_for(roots_by_module, module, |file, _| {
                    normalized_path(file) == owner_file
                });
                let shadowed = plain_module_shadows(files_by_full_path, module, owner_root);
                if !rival_roots.is_empty() || shadowed {
                    ambiguous.push(AmbiguousSrcModule {
                        module: module.clone(),
                        owner_root: owner_root.clone(),
                        rival_roots,
                        shadowed,
                        installed_package: false,
                    });
                }
            }
            // The owner's own full dotted path is also a bare module name when it
            // sits at the repository root (`core.py` → `core`); another file's
            // src short name equal to it makes the name ambiguous for the owner
            // too, so a `src` module cannot be credited while its plain twin is
            // not (#13745).
            if let Some(full) = owner_module_paths(&owner.file).into_iter().next()
                && !ambiguous.iter().any(|record| record.module == full)
            {
                let rival_roots = rival_roots_for(roots_by_module, &full, |file, _| {
                    normalized_path(file) == owner_file
                });
                // A src rival at the repository root imports under the same name
                // from the same root.
                let shadowed = rival_roots
                    .iter()
                    .any(|root| normalized_path(root).is_empty());
                if !rival_roots.is_empty() {
                    ambiguous.push(AmbiguousSrcModule {
                        module: full,
                        owner_root: PathBuf::new(),
                        rival_roots,
                        shadowed,
                        installed_package: false,
                    });
                }
            }
            // A method's class exporters name its class in an import, so a
            // rival project's package of the same name is as ambiguous for
            // them as for a function's own exporters (#15967).
            for module in owner
                .reexport_modules
                .iter()
                .chain(&owner.class_reexport_modules)
            {
                if own.iter().any(|(own_module, _)| own_module == module)
                    || ambiguous.iter().any(|record| &record.module == module)
                {
                    continue;
                }
                // The re-exporting package is the one whose project root holds the
                // owner file; a deeper such root wins over an enclosing one.
                let Some(owner_root) = roots_by_module
                    .get(module)
                    .into_iter()
                    .flatten()
                    .map(|(_, root)| root)
                    .filter(|root| path_is_under(&owner.file, root))
                    .max_by_key(|root| root.components().count())
                    .cloned()
                else {
                    continue;
                };
                let rival_roots =
                    rival_roots_for(roots_by_module, module, |_, root| *root == owner_root);
                // A plain module of the same project spelled like the re-exporting
                // package loads instead of it on some `sys.path` orders, exactly as
                // for the owner's own short name (#13786).
                let shadowed = plain_module_shadows(files_by_full_path, module, &owner_root);
                if !rival_roots.is_empty() || shadowed {
                    ambiguous.push(AmbiguousSrcModule {
                        module: module.clone(),
                        owner_root,
                        rival_roots,
                        shadowed,
                        installed_package: false,
                    });
                }
            }
            owner.ambiguous_src_modules = ambiguous;
        }
    }
}

/// Whether a non-src workspace file is importable as `module` from the same
/// import root as a src short name of `root` (#13745): a file at the
/// repository root whose full path is `module` (`core.py`), or one directly in
/// the project (`<root>/core.py`, beside `<root>/src/`). Either is a module of
/// the same name on a `sys.path` that also reaches the src layout.
fn plain_module_shadows(
    files_by_full_path: &BTreeMap<String, Vec<PathBuf>>,
    module: &str,
    root: &Path,
) -> bool {
    if files_by_full_path.contains_key(module) {
        return true;
    }
    let root = normalized_path(root);
    if root.is_empty() {
        return false;
    }
    let project_relative = format!("{}.{module}", root.replace('/', "."));
    files_by_full_path.contains_key(&project_relative)
}

/// The project roots of every file producing `module` except the owner's own.
fn rival_roots_for(
    roots_by_module: &BTreeMap<String, Vec<(PathBuf, PathBuf)>>,
    module: &str,
    is_owners: impl Fn(&Path, &PathBuf) -> bool,
) -> Vec<PathBuf> {
    roots_by_module
        .get(module)
        .into_iter()
        .flatten()
        .filter(|(file, root)| !is_owners(file, root))
        .map(|(_, root)| root.clone())
        .collect()
}

/// Whether `file` lies inside directory `root` (an empty root is the
/// repository root and holds everything).
fn path_is_under(file: &Path, root: &Path) -> bool {
    let root = normalized_path(root);
    root.is_empty() || normalized_path(file).starts_with(&format!("{root}/"))
}

/// Whether `test_file` may take `module` as the owner's module. An
/// unambiguous name always may. A name another workspace file also produces
/// identifies the owner only for a test under the owner's project root that
/// is not inside a rival's (deeper) project root; anywhere else the import is
/// as likely to be the rival's module, so it fails closed.
pub(super) fn module_name_identifies_owner_for(
    owner: &PythonOwner,
    module: &str,
    test_file: &Path,
) -> bool {
    // A test-local module of the same name is ahead on `sys.path` (#13706).
    if test_local_module_shadows(owner, module, test_file) {
        return false;
    }
    let Some(ambiguous) = owner
        .ambiguous_src_modules
        .iter()
        .find(|ambiguous| ambiguous.module == module)
    else {
        return true;
    };
    if ambiguous.shadowed {
        return false;
    }
    if ambiguous.installed_package {
        return true;
    }
    let owner_depth = ambiguous.owner_root.components().count();
    path_is_under(test_file, &ambiguous.owner_root)
        && !ambiguous.rival_roots.iter().any(|rival| {
            rival.components().count() > owner_depth && path_is_under(test_file, rival)
        })
}

/// Whether a `from M import Y` statement's source module `M` is the owner's
/// module. `M` must equal one of the owner's full dotted module paths (see
/// [`owner_module_paths`]): `from src.handler import validate`, a resolved
/// `from .handler import validate` in a sibling file, and — for the src layout
/// — `from handler import validate` all match an owner in `src/handler.py`;
/// `from src.checker import validate` or `from other.handler import validate`
/// do not. A plain `import X` has an empty `source_module` and so never
/// matches — fail closed.
pub(super) fn import_source_module_matches_owner(
    import: &PythonImport,
    owner: &PythonOwner,
    test_file: &Path,
) -> bool {
    if import.source_module.is_empty() {
        return false;
    }
    let names_owner_module = owner_import_modules_for(owner, test_file).contains(&import.source_module)
        // `from humanize import naturaldelta`: the package re-exports the
        // owner under its own name, so the package path identifies it too.
        || (import.imported == owner.name && owner.reexport_modules.contains(&import.source_module))
        // `from pluggy import PluginManager` for a method of the class
        // `pluggy/_manager.py` defines: the package re-exports the class.
        || (import.imported == owner.class_path
            && owner.class_reexport_modules.contains(&import.source_module));
    names_owner_module && module_name_identifies_owner_for(owner, &import.source_module, test_file)
}

/// Identity index over the parsed tests: a related test is joined back to its
/// source facts by `(file, name)`. Built once per finding so the join is a hash
/// lookup rather than a scan of every test per related test (which made a
/// finding with N related tests cost O(N^2)). Insertion keeps source order, so
/// `matching` yields the same tests in the same order as a linear filter.
pub(super) struct TestLookup<'a> {
    by_name: HashMap<&'a str, Vec<&'a PythonTest>>,
    by_start: HashMap<(&'a Path, usize), Vec<&'a PythonTest>>,
}

impl<'a> TestLookup<'a> {
    pub(super) fn new(all_tests: &'a [PythonTest]) -> Self {
        let mut by_name: HashMap<&'a str, Vec<&'a PythonTest>> = HashMap::new();
        let mut by_start: HashMap<(&Path, usize), Vec<&PythonTest>> = HashMap::new();
        for test in all_tests {
            by_name.entry(test.name.as_str()).or_default().push(test);
            by_start
                .entry((&test.file, test.line))
                .or_default()
                .push(test);
        }
        Self { by_name, by_start }
    }

    /// The same matches in source order, restricted to the exact start.
    /// Many different classes can each define a method with the same name.
    pub(super) fn matching_at<'b>(
        &'b self,
        related: &'b RelatedTest,
    ) -> impl Iterator<Item = &'a PythonTest> + 'b {
        self.by_start
            .get(&(related.file.as_path(), related.line))
            .into_iter()
            .flatten()
            .copied()
            .filter(move |test| test.name == related.name)
    }

    /// Every test whose file and name equal the related test's.
    pub(super) fn matching<'b>(
        &'b self,
        related: &'b RelatedTest,
    ) -> impl Iterator<Item = &'a PythonTest> + 'b {
        self.by_name
            .get(related.name.as_str())
            .into_iter()
            .flatten()
            .copied()
            .filter(move |test| test.file == related.file)
    }

    /// Number of distinct test names indexed.
    #[cfg(test)]
    pub(super) fn identity_count(&self) -> usize {
        self.by_name.len()
    }
}

/// Free-function module-identity evidence: a strong observing test imports the
/// owner's function *from the owner's module*. This is what distinguishes a
/// genuine `from src.handler import validate` from a same-named function pulled in
/// via `from src.checker import validate` — the bare function-name token alone is
/// not identity-bearing for a free-function owner.
pub(super) fn strong_test_imports_owner_from_module(
    strong_tests: &[&RelatedTest],
    all_tests: &TestLookup<'_>,
    owner: &PythonOwner,
) -> bool {
    strong_tests.iter().any(|related_test| {
        all_tests.matching(related_test).any(|test| {
            super::test_activation::activation_control(test).is_none()
                && test.imports.iter().any(|import| {
                    import_binds_owner_name(import, owner, test)
                        && import_source_module_matches_owner(import, owner, &test.file)
                })
        })
    })
}

/// Whether `import` brings the owner's own name into the test: the named
/// import, or `from module import *` for a public owner the module's
/// `__all__` exports. A leading underscore keeps a name out of a star import,
/// and a module whose `__all__` omits the name (or is unresolved) does not
/// export it, so neither binds this way. A star import also fails closed when
/// the test star-imports another module or binds the name some other way
/// (another module, or a same-module alias of a different symbol), since
/// Python keeps only the last binding and this reader does not order them.
fn import_binds_owner_name(import: &PythonImport, owner: &PythonOwner, test: &PythonTest) -> bool {
    import.imported == owner.name
        || (owner.owner_kind == Some(OwnerKind::Function)
            && owner.qualified_name != owner.name
            && owner.nested_called_by_parent
            && owner
                .qualified_name
                .rsplit_once('.')
                .is_some_and(|(parent, _)| {
                    nested_parent_bare_name(owner, parent)
                        .is_some_and(|parent_name| import.imported == parent_name)
                }))
        || (import.imported == "*"
            && !owner.name.starts_with('_')
            && owner.star_exported
            && !test.imports.iter().any(|other| {
                (other.source_module != import.source_module && other.imported == "*")
                    || (other.alias == owner.name
                        && (other.source_module != import.source_module
                            || other.imported != owner.name))
            }))
}

/// How firmly a test's request client is tied to the owner's route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClientRoute {
    /// The client is built over the application the owner's decorator
    /// registers on.
    Identified,
    /// The client calls the route's path and verb but its application is not
    /// established (a fixture the adapter cannot read, a factory-built app,
    /// an app defined in the test, a decorator on an unrecognised receiver).
    Unidentified,
}

fn api_client_route_calls_owner(test: &PythonTest, owner: &PythonOwner) -> Option<ClientRoute> {
    // Only a routed owner has a route to match; skip parsing the body's
    // client receivers for every other owner (#10914).
    if owner.route_paths.is_empty() {
        return None;
    }
    let receivers = super::route_client::test_client_receivers(test);
    let mut found = None;
    for (index, route) in owner.route_paths.iter().enumerate() {
        // An empty or missing verb list is an unknown verb, which keeps the
        // path-only match; a known list must contain the verb the test called.
        let verbs = owner
            .route_methods
            .get(index)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let owner_receiver = owner.route_receivers.get(index).map(String::as_str);
        for receiver in &receivers {
            let direct = body_calls_api_client_route(&test.body_text, receiver, route, verbs);
            // An application that includes the route's router under a prefix
            // serves it at `prefix + route` (#14145); only that application
            // is identified by a request to the prefixed path.
            let prefixed: Vec<&super::route_apps::RouteAppAlias> = owner
                .route_app_aliases
                .iter()
                .filter(|alias| Some(alias.receiver.as_str()) == owner_receiver)
                .filter(|alias| match &alias.kind {
                    super::route_apps::RouteAppAliasKind::IncludingApplication { prefix } => {
                        !prefix.is_empty()
                            && body_calls_api_client_route(
                                &test.body_text,
                                receiver,
                                &format!("{prefix}{route}"),
                                verbs,
                            )
                    }
                    super::route_apps::RouteAppAliasKind::Factory => false,
                })
                .collect();
            if !direct && prefixed.is_empty() {
                continue;
            }
            match client_app_identity(test, owner, receiver, owner_receiver, direct, &prefixed) {
                ClientApp::Own => return Some(ClientRoute::Identified),
                ClientApp::Unidentified => found = Some(ClientRoute::Unidentified),
                ClientApp::Rival => {}
            }
        }
    }
    found
}
use super::route_client::ClientApplication;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClientApp {
    Own,
    Rival,
    Unidentified,
}

/// The application name a receiver's client is built over, and the imports
/// that name resolves against: the test body, or the fixture the receiver is
/// a parameter of (the test's module or a `conftest.py` up its chain).
fn client_app_source(
    test: &PythonTest,
    receiver: &str,
) -> Option<(ClientApplication, Vec<PythonImport>, std::path::PathBuf)> {
    if let Some(app) = super::route_client::client_app_name(&test.body_text, receiver) {
        // An application or factory name bound in the test body is not the
        // import it spells.
        let name = app.spelled_name();
        if super::route_client::rebinds_name(&test.body_text, name)
            || test.fixtures.iter().any(|fixture| fixture == name)
        {
            return None;
        }
        return Some((app, test.imports.clone(), test.file.clone()));
    }
    // A module-level client (#20397). The module read already refused every
    // shadow and rebinding of its name and application, and every dynamic
    // namespace writer.
    let bindings = &test.constant_rebinding;
    if let Some(client) = bindings
        .module_route_clients
        .iter()
        .find(|client| client.name == receiver)
    {
        let app = client.application.spelled_name();
        // Another workspace file can assign onto this test's module.
        // A file that imports it holds the very client object the test uses.
        if bindings.assigns_attribute(&client.name)
            || bindings.assigns_attribute(app)
            || bindings.imported_by_another_file()
        {
            return None;
        }
        return Some((
            client.application.clone(),
            test.imports.clone(),
            test.file.clone(),
        ));
    }
    // A fixture parameter: the client alias leads back to it, nothing in the
    // body rebinds it, and a class-level fixture override (which is not
    // recorded) cannot apply because the test is a module-level function.
    let root = super::route_client::client_root(&test.body_text, receiver);
    if test.qualified_name != test.name
        || !super::fixtures::injected_parameter(test, &root)
        || !super::route_client::is_unrebound_parameter(&test.body_text, &root)
    {
        return None;
    }
    let def = test.fixture_defs.iter().find(|def| def.name == root)?;
    // Another decorator can replace the value pytest registers, and another
    // fixture that runs in this test can patch the client before the request,
    // so neither body says which application answers (#19385).
    if def.extra_decorators || def.client_patch_possible {
        return None;
    }
    let application = super::route_client::fixture_client_app_name(&def.body_text)?;
    // The fixture's own local bindings are not module imports.
    if super::route_client::rebinds_name(&def.body_text, application.spelled_name()) {
        return None;
    }
    let app = match application {
        // A factory the fixture takes as a parameter is whatever pytest
        // supplies, not the import its name spells.
        ClientApplication::FactoryCall(factory) => {
            if super::route_client::is_unrebound_parameter(&def.body_text, &factory) {
                return None;
            }
            return Some((
                ClientApplication::FactoryCall(factory),
                def.imports.clone(),
                def.file.clone(),
            ));
        }
        ClientApplication::Name(app) => app,
    };
    if !super::route_client::is_unrebound_parameter(&def.body_text, &app) {
        return Some((
            ClientApplication::Name(app),
            def.imports.clone(),
            def.file.clone(),
        ));
    }
    // The client fixture takes its application from another fixture
    // (#14141): follow the attached chain, capped when it was built, to
    // the fixture that returns an imported name. Any link that is
    // missing, rebound, cyclic in effect, or returns a non-name or
    // disagreeing names fails closed.
    let mut parameter = app;
    let mut chain = def.client_fixture_chain.iter();
    for _ in 0..super::route_client::MAX_CLIENT_FIXTURE_CHAIN {
        let next = chain.next()?;
        if next.name != parameter || next.extra_decorators {
            return None;
        }
        let returned = super::route_client::fixture_returned_name(&next.body_text)?;
        if super::route_client::rebinds_name(&next.body_text, &returned) {
            return None;
        }
        if super::route_client::is_unrebound_parameter(&next.body_text, &returned) {
            parameter = returned;
            continue;
        }
        return Some((
            ClientApplication::Name(returned),
            next.imports.clone(),
            next.file.clone(),
        ));
    }
    None
}

/// Which application the client targets, decided only from the pair: a client
/// built over a name imported from the owner's module (or a package above it)
/// under the decorator receiver's symbol is the owner's own application; one
/// built over a different imported symbol, or over the receiver's name from
/// another module, is a rival. Anything else (a fixture or factory the adapter
/// cannot read, an app defined in the test, a router the application includes
/// under another name, a decorator on an unrecognised receiver) is
/// unidentified and does not earn oracle credit.
///
/// Two workspace aliases widen the pair (`route_apps.rs`): a client over a
/// no-argument call of a factory that returns the receiver's application
/// (#14144), and a client over an application that includes the receiver's
/// router (#14145). Each is identified only through an import that names the
/// alias's own module and symbol. `direct` says the request spells the
/// route's own path; `prefixed` holds the including applications whose
/// `prefix + path` the request spells instead.
fn client_app_identity(
    test: &PythonTest,
    owner: &PythonOwner,
    receiver: &str,
    owner_receiver: Option<&str>,
    direct: bool,
    prefixed: &[&super::route_apps::RouteAppAlias],
) -> ClientApp {
    let Some(owner_receiver) = owner_receiver.filter(|name| !name.is_empty()) else {
        return ClientApp::Unidentified;
    };
    // `source_file` is the file the application import lives in (the test
    // file, or the fixture file for a fixture-built client), so ambiguous
    // module names are judged from that file's context (#14141).
    let Some((application, imports, source_file)) = client_app_source(test, receiver) else {
        return ClientApp::Unidentified;
    };
    let aliases = owner
        .route_app_aliases
        .iter()
        .filter(|alias| alias.receiver == owner_receiver);
    let app_name = match application {
        ClientApplication::FactoryCall(factory) => {
            // A factory carries no rival reading of its own: one that returns
            // another application has no alias here and stays unidentified.
            let identified = direct
                && aliases
                    .filter(|alias| alias.kind == super::route_apps::RouteAppAliasKind::Factory)
                    .any(|alias| {
                        imports.iter().any(|import| {
                            import_bound_name(import) == factory && alias.bound_by(import)
                        })
                    });
            return if identified {
                ClientApp::Own
            } else {
                ClientApp::Unidentified
            };
        }
        ClientApplication::Name(app_name) => app_name,
    };
    let included = |alias: &&super::route_apps::RouteAppAlias| {
        let path_matches = match &alias.kind {
            super::route_apps::RouteAppAliasKind::IncludingApplication { prefix } => {
                if prefix.is_empty() {
                    direct
                } else {
                    prefixed.iter().any(|candidate| candidate == alias)
                }
            }
            super::route_apps::RouteAppAliasKind::Factory => false,
        };
        path_matches
            && imports
                .iter()
                .any(|import| import_bound_name(import) == app_name && alias.bound_by(import))
    };
    let pair = if direct {
        pair_identity(owner, owner_receiver, &app_name, &imports, &source_file)
    } else {
        // Only an included application answers a prefixed path.
        ClientApp::Unidentified
    };
    // An inclusion only settles a client the pair leaves unidentified; it
    // never overrides a rival reading.
    if pair == ClientApp::Unidentified && aliases.clone().any(|alias| included(&alias)) {
        return ClientApp::Own;
    }
    pair
}

/// [`client_app_identity`]'s reading of the pair alone: the client's
/// application name and its imports against the owner's decorator receiver.
fn pair_identity(
    owner: &PythonOwner,
    owner_receiver: &str,
    app_name: &str,
    imports: &[PythonImport],
    source_file: &std::path::Path,
) -> ClientApp {
    // Where the owner's file itself got the receiver: a shared application
    // imported from a third module is the same object the test imports from there.
    let owner_origin = owner
        .imports
        .iter()
        .find(|import| import_bound_name(import) == owner_receiver)
        .map(|import| (import.source_module.as_str(), import.imported.as_str()));
    let mut identity = ClientApp::Unidentified;
    for import in imports {
        if import_bound_name(import) != app_name || import.source_module.is_empty() {
            continue;
        }
        let verdict = match owner_origin {
            // Same module, different symbol (`from common import other_app as app`)
            // is a different application under the same bound name.
            Some((origin, symbol)) => {
                if import.source_module == origin {
                    if import.imported == symbol {
                        ClientApp::Own
                    } else {
                        ClientApp::Rival
                    }
                } else if import.imported == owner_receiver || import.imported == symbol {
                    // The owner's own module re-exports the app it imported; a
                    // package above it may define another `app`.
                    if import_source_module_matches_owner(import, owner, source_file) {
                        ClientApp::Own
                    } else if owner_module_paths(&owner.file)
                        .iter()
                        .any(|path| path.starts_with(&format!("{}.", import.source_module)))
                    {
                        ClientApp::Unidentified
                    } else {
                        ClientApp::Rival
                    }
                } else {
                    ClientApp::Unidentified
                }
            }
            // Defined in the owner's own module: the test's import must name that
            // module or a package above it (`from pkg import app` re-exports
            // `pkg/main.py`'s `app`).
            None => {
                let names_owner_module =
                    import_source_module_matches_owner(import, owner, source_file)
                        || owner_module_paths(&owner.file)
                            .iter()
                            .any(|path| path.starts_with(&format!("{}.", import.source_module)));
                if import.imported == owner_receiver {
                    if names_owner_module {
                        ClientApp::Own
                    } else {
                        ClientApp::Rival
                    }
                } else if names_owner_module {
                    ClientApp::Rival
                } else {
                    ClientApp::Unidentified
                }
            }
        };
        match verdict {
            ClientApp::Rival => return ClientApp::Rival,
            ClientApp::Own => identity = ClientApp::Own,
            ClientApp::Unidentified => {}
        }
    }
    identity
}

fn import_bound_name(import: &PythonImport) -> &str {
    if import.alias.is_empty() {
        import.imported.as_str()
    } else {
        import.alias.as_str()
    }
}

fn body_calls_api_client_route(
    body_text: &str,
    receiver: &str,
    route: &str,
    route_verbs: &[String],
) -> bool {
    ["get", "post", "put", "patch", "delete", "options", "head"]
        .into_iter()
        .filter(|verb| {
            route_verbs.is_empty() || route_verbs.iter().any(|accepted| accepted == verb)
        })
        .any(|verb| {
            contains_python_call_with_first_string_argument(
                body_text,
                &format!("{receiver}.{verb}"),
                route,
            )
        })
}

fn contains_python_call_with_first_string_argument(
    text: &str,
    callee: &str,
    expected: &str,
) -> bool {
    text.match_indices(callee).any(|(idx, _)| {
        if !python_callee_start_has_boundary(text, idx)
            || python_prefix_hides_code(line_prefix_before(text, idx))
        {
            return false;
        }
        let Some(argument) = first_parenthesized_string_argument(
            text.get(idx + callee.len()..)
                .unwrap_or_default()
                .trim_start(),
        ) else {
            return false;
        };
        python_route_matches_call_path(expected, &argument)
    })
}

/// Whether a request path written in a test call reaches a decorator route.
/// Equal literals match. A path-parameter segment (`{id}`, `{id:int}`, `<id>`,
/// `<int:id>`) matches one concrete segment the router would accept for its
/// converter: untyped and `str` take any non-empty segment, `int`, `float` and
/// `uuid` validate the value, and any other converter (`path` spans slashes;
/// custom converters are unknown) stays unmatched. A query string is not part
/// of the route, so it is dropped before matching.
fn python_route_matches_call_path(route: &str, call_path: &str) -> bool {
    if route == call_path {
        return true;
    }
    let call_path = call_path.split(['?', '#']).next().unwrap_or(call_path);
    let route_segments: Vec<&str> = route.split('/').collect();
    let call_segments: Vec<&str> = call_path.split('/').collect();
    route_segments.len() == call_segments.len()
        && route_segments
            .iter()
            .zip(&call_segments)
            .all(|(route_segment, call_segment)| {
                route_segment == call_segment
                    || route_parameter_converter(route_segment)
                        .is_some_and(|converter| converter_accepts(converter, call_segment))
            })
}

/// The converter name of a whole-segment route parameter; `""` when untyped.
fn route_parameter_converter(segment: &str) -> Option<&str> {
    let (inner, converter_first) = if let Some(rest) = segment
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        (rest, false)
    } else {
        (
            segment
                .strip_prefix('<')
                .and_then(|rest| rest.strip_suffix('>'))?,
            true,
        )
    };
    if inner.contains(['{', '}', '<', '>', '/']) {
        return None;
    }
    let mut parts = inner.split(':');
    let (first, second) = (parts.next()?, parts.next());
    if parts.next().is_some() || first.is_empty() || second.is_some_and(str::is_empty) {
        return None;
    }
    Some(match (second, converter_first) {
        (None, _) => "",
        (Some(converter), false) => converter,
        (Some(_), true) => first,
    })
}

fn converter_accepts(converter: &str, value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    match converter {
        "" | "str" => true,
        "int" => value.bytes().all(|byte| byte.is_ascii_digit()),
        "float" => {
            let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
            !whole.is_empty()
                && whole.bytes().all(|byte| byte.is_ascii_digit())
                && fraction.bytes().all(|byte| byte.is_ascii_digit())
        }
        "uuid" => {
            let groups: Vec<&str> = value.split('-').collect();
            groups.len() == 5
                && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, len)| {
                    group.len() == len && group.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
        }
        _ => false,
    }
}

pub(super) fn first_parenthesized_string_argument(text: &str) -> Option<String> {
    let body = text.strip_prefix('(')?.trim_start();
    let literal = first_python_string_literal(body)?;
    // The literal must be the whole argument: `"/items" + suffix`, `"/x" % v`,
    // `"/x".format(..)` and adjacent literals name a different path.
    let mut after = body.strip_prefix(&literal)?.trim_start();
    // A comment between the literal and the delimiter does not extend it.
    while after.starts_with('#') {
        after = after
            .split_once('\n')
            .map_or("", |(_, rest)| rest)
            .trim_start();
    }
    let whole_argument = after.starts_with([',', ')']);
    whole_argument
        .then(|| python_string_literal_value(&literal))
        .flatten()
}

pub(super) fn contains_call_name(body_text: &str, call_name: &str) -> bool {
    let needle = format!("{call_name}(");
    body_text
        .match_indices(&needle)
        .any(|(idx, _)| is_bare_call_site(body_text, idx))
}

/// Whether a `name(` at byte `idx` is a bare call: an identifier boundary (no
/// attribute receiver), outside comments, strings and docstrings, and not a
/// `def` / `class` header. The one definition both `contains_call_name`
/// (test-to-owner calls) and `module_callees::bare_callees` (owner-to-helper
/// edges) use, so the two cannot drift (#4568).
/// Incremental reader for [`is_bare_call_site`] over non-decreasing `idx`.
pub(super) struct BareCallSiteReader {
    scan: TripleScan,
}

impl BareCallSiteReader {
    pub(super) fn new() -> Self {
        Self {
            scan: TripleScan::default(),
        }
    }

    pub(super) fn is_bare_call_site(&mut self, text: &str, idx: usize) -> bool {
        // The full scan sees the field and its closing brace. A separate
        // line-prefix check would hide an opening-line field, or mistake a
        // quote used as format fill for a nested string (#9230).
        python_callee_start_has_boundary(text, idx)
            && !self.scan.hides(text, idx)
            && !is_definition_name(text, idx)
    }
}

pub(super) fn is_bare_call_site(text: &str, idx: usize) -> bool {
    BareCallSiteReader::new().is_bare_call_site(text, idx)
}

/// `def name(` / `async def name(` / `class name(` defines `name`; it does not
/// call it.
pub(super) fn is_definition_name(body_text: &str, idx: usize) -> bool {
    matches!(
        line_prefix_before(body_text, idx)
            .split_whitespace()
            .next_back(),
        Some("def" | "class")
    )
}

pub(super) fn contains_attribute_call(body_text: &str, receiver: &str, attr: &str) -> bool {
    let needle = format!("{receiver}.{attr}(");
    body_text.match_indices(&needle).any(|(idx, _)| {
        python_callee_start_has_boundary(body_text, idx)
            && !line_prefix_looks_like_comment_or_string(body_text, idx)
    })
}

pub(super) fn contains_any_attribute_call(body_text: &str, attr: &str) -> bool {
    let needle = format!(".{attr}(");
    body_text
        .match_indices(&needle)
        .any(|(idx, _)| !line_prefix_looks_like_comment_or_string(body_text, idx))
}

/// Given the byte index of the `(` that opens a `Class(` construction, returns
/// whether its matching `)` is immediately followed (skipping spaces/tabs) by
/// `.method(` — i.e. the constructed instance's method is called inline,
/// `Class(...).method(...)`. Companion to [`construct_result_is_called`] (which
/// detects the `Class()()` callable-instance shape).
fn construct_result_calls_method(text: &str, open_paren_idx: usize, method: &str) -> bool {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut index = open_paren_idx;
    while index < bytes.len() {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    let mut next = index + 1;
                    while matches!(bytes.get(next), Some(b' ' | b'\t')) {
                        next += 1;
                    }
                    return text[next..].starts_with(&format!(".{method}("));
                }
            }
            _ => {}
        }
        index += 1;
    }
    false
}

/// Local names the owner class is known by in `test`: its imported name plus any
/// `as` alias. Empty when the class is not imported — conservative by design, so a
/// class defined elsewhere and never imported cannot lend its identity. Only the
/// `imported == class` form is identity-bearing: a different class aliased *to* the
/// owner's name (`from m import Other as OwnerClass`) refers to `Other`, not the
/// owner, so it must not contribute a local.
pub(super) fn owner_class_locals(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
) -> Vec<String> {
    let mut locals = Vec::new();
    // The test's module may rebind the class name after the import
    // (`Stats = Other`, a later `class Stats`, a `global` write, a star
    // import, `mod.Stats = Other`, `globals()["Stats"] = Other`, #19072): the
    // name then constructs something other than the owner class, so no local
    // names it.
    let rebinding = &test.constant_rebinding;
    if rebinding.may_replace_class(class) {
        return locals;
    }
    for import in &test.imports {
        if import.imported == class
            && !import.alias.is_empty()
            && !locals.contains(&import.alias)
            && !rebinding.may_replace_class(&import.alias)
            && !test_rebinds_import_alias(test, &import.alias)
            // A second import of the same name rebinds it at module level.
            && test
                .imports
                .iter()
                .filter(|other| other.alias == import.alias)
                .count()
                == 1
            && import_module_may_be_owners(import, owner, &test.file)
            // The import must name the owner's module or a package that
            // re-exports the class: a same-named class from any other module
            // is a different class.
            && import_source_module_matches_owner(import, owner, &test.file)
        {
            locals.push(import.alias.clone());
        }
        // The class through a module receiver that reaches the owner's module
        // (`from shared import calc`, then `calc.Calculator`), like a
        // module-qualified free-function call (#4567).
        for receiver in submodule_receivers(import, owner, &test.file)
            .into_iter()
            .chain(star_export_submodule_receivers(import, owner, test))
        {
            let qualified = format!("{receiver}.{class}");
            if !test_rebinds_import_alias(test, &import.alias) && !locals.contains(&qualified) {
                locals.push(qualified);
            }
        }
        // The class through a package that re-exports it (`import pluggy`,
        // then `pluggy.PluginManager`).
        if let Some(receiver) = class_reexport_receiver(import, owner, class, &test.file)
            && !another_import_binds(test, import)
        {
            let qualified = format!("{receiver}.{class}");
            if !test_rebinds_import_alias(test, &import.alias) && !locals.contains(&qualified) {
                locals.push(qualified);
            }
        }
    }
    locals
}

/// Local names of `class`, another top-level class of the owner's file, in
/// `test` (#23094): those of [`owner_class_locals`], and the class through a
/// package that re-exports the owner's class (`from click import FileError`,
/// `click.FileError`), which is where it hands on the rest of that file.
pub(super) fn sibling_class_locals(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
) -> Vec<String> {
    let mut locals = owner_class_locals(test, owner, class);
    let rebinding = &test.constant_rebinding;
    if rebinding.may_replace_class(class) {
        return locals;
    }
    for import in &test.imports {
        if another_import_binds(test, import)
            || rebinding.may_replace_class(&import.alias)
            || test_rebinds_import_alias(test, &import.alias)
        {
            continue;
        }
        if import.imported == class
            && !import.alias.is_empty()
            && owner.class_reexport_modules.contains(&import.source_module)
            && module_name_identifies_owner_for(owner, &import.source_module, &test.file)
        {
            locals.push(import.alias.clone());
        }
        if let Some(receiver) =
            class_reexport_receiver(import, owner, &owner.class_path, &test.file)
        {
            locals.push(format!("{receiver}.{class}"));
        }
    }
    locals
}

/// Spellings with which `test` calls the module-level function `name` of the
/// method owner's own file (#18216), by the same module identity as
/// [`owner_class_locals`]: `from <owner module> import name [as alias]`, or
/// `receiver.name` for a receiver that reaches the owner's module. Package
/// re-exports are not followed. A spelling the test or its module rebinds, or
/// whose attribute the file assigns, is not a spelling.
pub(super) fn owner_module_function_locals(
    test: &PythonTest,
    owner: &PythonOwner,
    name: &str,
) -> Vec<String> {
    let rebinding = &test.constant_rebinding;
    if rebinding.opaque || rebinding.assigns_attribute(name) {
        return Vec::new();
    }
    let mut locals: Vec<String> = Vec::new();
    for import in &test.imports {
        if import.alias.is_empty()
            || import.imported == "*"
            || test_rebinds_import_alias(test, &import.alias)
            || rebinding.rebinds(&import.alias)
            // A second import of the same name rebinds it at module level.
            || test
                .imports
                .iter()
                .filter(|other| other.alias == import.alias)
                .count()
                != 1
        {
            continue;
        }
        if import.imported == name
            && !import.source_module.is_empty()
            && import_module_may_be_owners(import, owner, &test.file)
            && import_source_module_matches_owner(import, owner, &test.file)
            && !locals.contains(&import.alias)
        {
            locals.push(import.alias.clone());
        }
        for receiver in submodule_receivers(import, owner, &test.file)
            .into_iter()
            .chain(star_export_submodule_receivers(import, owner, test))
        {
            let qualified = format!("{receiver}.{name}");
            if !locals.contains(&qualified) {
                locals.push(qualified);
            }
        }
    }
    locals
}

/// The name an import binds to a package that re-exports the method owner's
/// top-level `class` (`reexports.rs`): a plain `import` whose dotted path is
/// one of the owner's `class_reexport_modules` and identifies the owner for
/// this test (#4566, #13706).
fn class_reexport_receiver<'i>(
    import: &'i PythonImport,
    owner: &PythonOwner,
    class: &str,
    test_file: &Path,
) -> Option<&'i str> {
    if owner.class_reexport_modules.is_empty()
        || class != owner.class_path
        || import.alias.is_empty()
        || import.imported == "*"
    {
        return None;
    }
    let bound = bound_reexporting_module(import, owner, &owner.class_reexport_modules)?;
    (import_module_may_be_owners(import, owner, test_file)
        && module_name_identifies_owner_for(owner, bound, test_file))
    .then_some(import.alias.as_str())
}

fn arguments_name_parameter(args: &rustpython_parser::ast::Arguments, name: &str) -> bool {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.as_str())
        .chain(args.vararg.iter().map(|arg| arg.arg.as_str()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.as_str()))
        .any(|parameter| parameter == name)
}

/// Whether a nested `def`, `async def` or `lambda` anywhere under `statements`
/// declares a parameter named `name`, so uses of `name` in that nested scope
/// need not be the enclosing local (#19953).
fn nested_parameter_named(statements: &[rustpython_parser::ast::Stmt], name: &str) -> bool {
    use rustpython_parser::ast::{Expr, Stmt};
    let mut found = false;
    super::module_constants::visit_statements(statements, &mut |stmt| {
        let Some(args) = (match stmt {
            Stmt::FunctionDef(function) => Some(&function.args),
            Stmt::AsyncFunctionDef(function) => Some(&function.args),
            _ => None,
        }) else {
            return;
        };
        if arguments_name_parameter(args, name) {
            found = true;
        }
    });
    super::module_constants::visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Lambda(lambda) = expr
            && arguments_name_parameter(&lambda.args, name)
        {
            found = true;
        }
    });
    found
}

fn nested_parameter_named_in_body(body_text: &str, name: &str) -> bool {
    let Some((_, statements)) = super::sink_alignment::parse_test_function_scope(body_text) else {
        return true;
    };
    nested_parameter_named(&statements, name)
}

fn nested_parameter_named_in_test(test: &PythonTest, name: &str) -> bool {
    nested_parameter_named_in_body(test.body_text.as_str(), name)
}

/// Whether `body` calls `method` on a receiver statically bound to the owner class
/// (known locally as `local`). Three bound-receiver shapes, all excluding
/// comment/string occurrences:
///   * `Local.method(...)`         — classmethod / direct call on the class;
///   * `Local(...).method(...)`    — inline construct then method call;
///   * `v = Local(...); v.method(...)` — single local binding then method call.
///
/// A bare `.method(` on an unrelated or unresolved receiver is NOT matched: that
/// is the false-`exposed` guard — importing or merely mentioning the owner class
/// is not evidence the asserted method ran on an instance of it.
pub(super) fn body_calls_method_on_owner_bound_receiver(
    body: &str,
    local: &str,
    method: &str,
) -> bool {
    // Pattern 1: `Local.method(` — classmethod / direct call on the class itself.
    if contains_attribute_call(body, local, method) {
        return true;
    }
    let construct = format!("{local}(");
    let constructions: Vec<usize> = body
        .match_indices(&construct)
        .filter(|(idx, _)| {
            python_callee_start_has_boundary(body, *idx)
                && !line_prefix_looks_like_comment_or_string(body, *idx)
        })
        .map(|(idx, _)| idx)
        .collect();
    // Pattern 2: `Local(...).method(` — inline construct then method call.
    if constructions
        .iter()
        .any(|&idx| construct_result_calls_method(body, idx + construct.len() - 1, method))
    {
        return true;
    }
    // Pattern 3: `v = Local(...); v.method(` — an unambiguous local binding
    // (direct assignment; one assignment of the bound local, or every
    // assignment a construction of the class, #20533) then a method call on
    // that local. Other constructions of the class do not make the binding
    // ambiguous (`expected = Local(...)` or an inline `Local(...)` operand,
    // #17495): the bound local's assignments fix its class.
    constructions.iter().any(|&idx| {
        binding_target_for_construction(body, idx).is_some_and(|var| {
            (assignment_count(body, &var) == 1 || rebuilt_only_by(body, &var, local))
                // `(v := Other())`, `nonlocal v` and the like are not counted
                // above.
                && !keyword_or_operator_binds_text(body, &var, true)
                && !repair_receiver::nested_parameter_named(body, &var)
                && !nested_parameter_named_in_body(body, &var)
                && contains_attribute_call(body, &var, method)
        })
    })
}

/// Locals `v` the test binds once to a construction of the owner's class
/// (`v = Cls(...)`, `Cls` imported from the owner's module) and then calls the
/// owner `method` on (`v.method(...)`): the receiver whose state the owner
/// method writes. Pattern 3 of [`body_calls_method_on_owner_bound_receiver`].
pub(super) fn owner_method_bound_locals(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
) -> Vec<String> {
    bound_locals(test, owner, class, method, false)
}

/// [`owner_method_bound_locals`], plus a local the test rebuilds from the
/// class ([`rebuilt_only_by`], #20533). Such a local names an instance of the
/// class at every call, but not one instance: `v.add(5); v = Cls(); assert
/// v.total == 0` reads a receiver the call never ran on. Only a reader that
/// asks which class a `v.method(...)` call runs on may use this list; a
/// reader of the receiver's state or effects needs the one-binding list.
/// A gate that asks whether the test calls the owner at all must use this
/// one, or it stands down for a call the relation layer credits.
pub(super) fn owner_method_called_locals(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
) -> Vec<String> {
    bound_locals(test, owner, class, method, true)
}

fn bound_locals(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
    rebuilt: bool,
) -> Vec<String> {
    let body = test.body_text.as_str();
    let mut locals = Vec::new();
    for class_local in owner_class_locals(test, owner, class) {
        let construct = format!("{class_local}(");
        let constructions: Vec<usize> = body
            .match_indices(&construct)
            .filter(|(idx, _)| {
                python_callee_start_has_boundary(body, *idx)
                    && !line_prefix_looks_like_comment_or_string(body, *idx)
            })
            .map(|(idx, _)| idx)
            .collect();
        // Every construction is read, not only a lone one: a second
        // construction elsewhere (`expected = Cls(...)`, #17495) leaves this
        // local's single assignment to the class unambiguous.
        for &construction in &constructions {
            if let Some(var) = binding_target_for_construction(body, construction)
                && (assignment_count(body, &var) == 1
                    || (rebuilt && rebuilt_only_by(body, &var, &class_local)))
                && !binds_other_than_assignment(test, &var)
                && !nested_parameter_named_in_test(test, &var)
                && contains_attribute_call(body, &var, method)
                && !locals.contains(&var)
            {
                locals.push(var);
            }
        }
    }
    for path in instance_bound_receivers(test, owner, class, method) {
        if !locals.contains(&path) {
            locals.push(path);
        }
    }
    locals
}

/// Attribute paths (`self.stock`) the test's class binds once, in a setup hook,
/// to a construction of the owner's class, and that the test calls the owner
/// `method` on without rebinding them (#9417). A rebinding in the test body, a
/// second assignment anywhere in the class or a subclassed class reads none.
pub(super) fn setup_bound_receivers(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
) -> Vec<String> {
    if test.setup_receivers.is_empty() {
        return Vec::new();
    }
    let class_locals = owner_class_locals(test, owner, class);
    test.setup_receivers
        .iter()
        .filter(|receiver| class_locals.contains(&receiver.callee))
        .filter(|receiver| !super::setup_receivers::rebinds_path(&test.body_text, &receiver.path))
        .filter(|receiver| contains_attribute_call(&test.body_text, &receiver.path, method))
        .map(|receiver| receiver.path.clone())
        .collect()
}

/// Receivers that already hold an instance of the owner class when the test
/// body starts and that the body calls `method` on: setup-hook paths
/// ([`setup_bound_receivers`]) and fixture parameters whose fixture returns a
/// fresh literal-built instance of the class (#9619).
fn instance_bound_receivers(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
) -> Vec<String> {
    let mut receivers = setup_bound_receivers(test, owner, class, method);
    let owner_class = owner
        .qualified_name
        .rsplit_once('.')
        .map(|(class, _)| class);
    if owner_class == Some(class) {
        for fixture in &test.fixtures {
            if literal_owner_instance_fixture(test, owner, fixture)
                && contains_attribute_call(&test.body_text, fixture, method)
                && !receivers.contains(fixture)
            {
                receivers.push(fixture.clone());
            }
        }
    }
    receivers
}

/// Whether the assertion text calls `.method(` only on receivers that are not
/// statically bound to the owner class (#8247). The relation-level evidence
/// ([`strong_test_calls_owner_method_on_bound_receiver`]) reads the whole test
/// body, so a test that calls the owner on `c = Cart()` and asserts a different
/// object's `.total(...)` borrows the owner's identity. A read of the name as
/// an attribute without a call (`other.total == 3`) is judged the same way
/// (#19180): a property owner is read like that, and so is a same-named
/// attribute of an unrelated object. Only a call on a bound receiver clears
/// the assertion: an uncalled `c.total` beside a foreign `.total(...)` is a
/// method object and observes no result. An assertion that names the method
/// neither way (it reads a result local, say) is not judged here.
pub(super) fn assertion_calls_method_only_on_foreign_receiver(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
    assertion_text: &str,
) -> bool {
    let needle = format!(".{method}");
    let class_locals = owner_class_locals(test, owner, class);
    let bound_locals = owner_method_called_locals(test, owner, class, method);
    let mut saw_call = false;
    for (dot, _) in assertion_text.match_indices(&needle) {
        // `.total` must end the attribute name: `.totals` is another one.
        if assertion_text[dot + needle.len()..]
            .chars()
            .next()
            .is_some_and(is_python_identifier_char)
        {
            continue;
        }
        if line_prefix_looks_like_comment_or_string(assertion_text, dot) {
            continue;
        }
        let called = assertion_text[dot + needle.len()..]
            .trim_start()
            .starts_with('(');
        let before = assertion_text[..dot].trim_end();
        let receiver = if before.ends_with(')') {
            inline_construct_callee(before)
        } else {
            let start = before
                .trim_end_matches(|ch: char| is_python_identifier_char(ch) || ch == '.')
                .len();
            Some(&before[start..])
        };
        let bound = receiver.is_some_and(|receiver| {
            class_locals.iter().any(|local| local == receiver)
                || bound_locals.iter().any(|local| local == receiver)
        });
        if bound {
            // A bound method object that is never called observes nothing of
            // the owner's result, so it cannot clear a foreign call beside it.
            if called {
                return false;
            }
            continue;
        }
        saw_call = true;
    }
    saw_call
}

/// Whether every `.method(` call in the test body runs on an instance of a
/// plain class the test module defines itself with its own `method`
/// (`FakeClient().get("/")`, or `client = FakeClient()` assigned once then
/// `client.get("/")`), and there is at least one such call (#17644). Such a
/// call dispatches to the test class's method, never to a same-named owner
/// method, so it does not relate the test to the owner. Any other receiver,
/// including an unresolved one, keeps the call, as does a class name the test
/// binds itself in any form (a parameter, `FakeClient, _ = ...`, a `match`
/// capture).
pub(super) fn method_calls_only_on_test_module_classes(test: &PythonTest, method: &str) -> bool {
    let classes: Vec<&super::local_receivers::TestModuleClass> = test
        .module_classes
        .iter()
        .filter(|class| class.defines(method))
        .collect();
    if classes.is_empty() {
        return false;
    }
    let body = test.body_text.as_str();
    let needle = format!(".{method}(");
    if !body.contains(&needle) {
        return false;
    }
    let Some((parameters, statements)) = super::sink_alignment::parse_test_function_scope(body)
    else {
        return false;
    };
    let is_test_class = |name: &str| {
        classes.iter().any(|class| class.name == name)
            && !test_binds_local(test, name)
            && !parameters.iter().any(|parameter| parameter == name)
            && !super::module_callees::own_scope_binds(&statements, name)
    };
    let local_instance = |receiver: &str| {
        assignment_count(body, receiver) == 1
            && !binds_other_than_assignment(test, receiver)
            && classes.iter().any(|class| {
                is_test_class(&class.name)
                    && body
                        .match_indices(&format!("{}(", class.name))
                        .filter(|(idx, _)| {
                            python_callee_start_has_boundary(body, *idx)
                                && !line_prefix_looks_like_comment_or_string(body, *idx)
                        })
                        .any(|(idx, construct)| {
                            binding_target_for_construction(body, idx).as_deref() == Some(receiver)
                                && construction_is_whole_value(body, idx, construct)
                        })
            })
    };
    let mut saw_call = false;
    for (dot, _) in body.match_indices(&needle) {
        if line_prefix_looks_like_comment_or_string(body, dot) {
            continue;
        }
        saw_call = true;
        let before = body[..dot].trim_end();
        let foreign = if before.ends_with(')') {
            // A parenthesis inside a string argument
            // (`make_view("FakeClient(")`) opens no call.
            let code = super::route_client::blank_strings_and_comments(before);
            inline_construct_callee(code.trim_end()).is_some_and(is_test_class)
        } else {
            let start = before.trim_end_matches(is_python_identifier_char).len();
            let receiver = &before[start..];
            // `a.b.get(` or a receiver ending in another token is not resolved.
            !receiver.is_empty() && !before[..start].ends_with('.') && local_instance(receiver)
        };
        if !foreign {
            return false;
        }
    }
    saw_call
}

/// Whether the attribute call whose method name starts at `name_start` in
/// `text` runs on a receiver statically bound to a class other than the
/// owner's (#11044), so its arguments are not inputs of the owner method:
///
///   * an inline construction `Other(...).method(...)`;
///   * a test-body local bound once to one (`o = Other(...)`, then `o.method(...)`);
///   * the class itself, imported by the test (`Other.method(...)`).
///
/// "Another class" means a capitalised callee whose first segment the test
/// imports (and does not rebind), whose last segment is not the owner class's
/// name, and that is not one of the owner class's local names
/// ([`owner_class_locals`]) nor reaches through one (`Cart.create().method(...)`
/// stays unjudged). A name the test module or body binds some other way (`E =
/// Cart`, a loop target, a class of the test file) is not judged, so an alias
/// of the owner class never loses its credit. A subclass of the owner counts
/// as another class, as it does for the relation layer
/// ([`body_calls_method_on_owner_bound_receiver`]): its calls are missed
/// credit, never added credit. Any other receiver (`self.x`, a fixture, a
/// factory call, a rebound local) is not judged here.
pub(super) fn method_call_receiver_is_foreign(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    text: &str,
    name_start: usize,
) -> bool {
    let Some(before) = text[..name_start].strip_suffix('.') else {
        return false;
    };
    let before = before.trim_end();
    let class_locals = owner_class_locals(test, owner, class);
    let class_name = class.rsplit('.').next().unwrap_or(class);
    let names_other_class = |callee: &str| {
        let last = callee.rsplit('.').next().unwrap_or(callee);
        let head = callee.split('.').next().unwrap_or(callee);
        !callee.is_empty()
            && last != class_name
            && test.imports.iter().any(|import| import.alias == head)
            && !test_rebinds_import_alias(test, head)
            && callee
                .chars()
                .all(|ch| is_python_identifier_char(ch) || ch == '.')
            && last
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_uppercase())
            // CamelCase names a class; an UPPER_CASE name is a constant or a
            // module-level instance (`DEFAULT_ELIGIBLE = Eligible()`).
            && last.chars().any(|ch| ch.is_ascii_lowercase())
            && !class_locals.iter().any(|local| {
                callee == local
                    || callee
                        .strip_prefix(local.as_str())
                        .is_some_and(|rest| rest.starts_with('.'))
            })
    };
    if before.ends_with(')') {
        // `(Other()).method(...)`: read the parenthesised group's content.
        let mut before = before;
        let mut peeled = false;
        while inline_construct_callee(before) == Some("") {
            let Some(inner) = trailing_group_content(before).map(str::trim) else {
                return false;
            };
            if !inner.ends_with(')') {
                return false;
            }
            before = inner;
            peeled = true;
        }
        // Inside a group the construction must be the whole expression: a
        // conditional or boolean group (`(Eligible() if c else Other())`)
        // may evaluate to the owner.
        return inline_construct_callee(before).is_some_and(|callee| {
            (!peeled || before.starts_with(callee)) && names_other_class(callee)
        });
    }
    let start = before
        .trim_end_matches(|ch: char| is_python_identifier_char(ch) || ch == '.')
        .len();
    let receiver = &before[start..];
    if receiver.is_empty() || receiver.contains('.') {
        return false;
    }
    // The class itself, imported under this name.
    if test.imports.iter().any(|import| import.alias == receiver) {
        return names_other_class(receiver);
    }
    // A local bound once, by plain assignment, to a construction.
    let body = test.body_text.as_str();
    if assignment_count(body, receiver) != 1 || binds_other_than_assignment(test, receiver) {
        return false;
    }
    let assigned = format!("{receiver} =");
    body.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.strip_prefix(&assigned).is_some_and(|value| {
            let value = value.trim();
            !value.starts_with('=')
                && value.ends_with(')')
                && inline_construct_callee(value).is_some_and(|callee| {
                    // The whole value is the one construction.
                    value.starts_with(callee) && names_other_class(callee)
                })
        })
    })
}

/// The text inside the balanced parenthesis group that ends `before`
/// (`x = (Cart())` -> `Cart()`), or None when the parentheses do not balance.
fn trailing_group_content(before: &str) -> Option<&str> {
    let end = before.strip_suffix(')')?.len();
    let mut depth = 0i32;
    for (idx, ch) in before.char_indices().rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&before[idx + 1..end]);
                }
            }
            _ => {}
        }
    }
    None
}

/// The callee name of the trailing call in `before` (`Cart(...)` -> `Cart`,
/// `pkg.Cart(...)` -> `pkg.Cart`), or None when the parentheses do not balance.
fn inline_construct_callee(before: &str) -> Option<&str> {
    let mut depth = 0i32;
    for (idx, ch) in before.char_indices().rev() {
        match ch {
            ')' => depth += 1,
            '(' => {
                depth -= 1;
                if depth == 0 {
                    let head = &before[..idx];
                    let start = head
                        .trim_end_matches(|ch: char| is_python_identifier_char(ch) || ch == '.')
                        .len();
                    return Some(&head[start..]);
                }
            }
            _ => {}
        }
    }
    None
}

fn test_calls_method_on_bound_receiver(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
    method: &str,
) -> bool {
    let locals = owner_class_locals(test, owner, class);
    // A class name the test module binds again (`Stats = Other` after the
    // import, or `mod = ...` for `mod.Stats`) may construct another class at
    // run time. That holds for a local built in the body and for a `setUp` or
    // fixture receiver alike (#18806 review). An opaque module is handled by
    // the repair-placement caller only: `module_opaque` also covers reads
    // such as `vars(obj)`, which must not remove relation-layer credit.
    let rebinding = &test.constant_rebinding;
    let valid: Vec<&String> = locals
        .iter()
        .filter(|local| !rebinding.module_rebinds(local.split('.').next().unwrap_or(local)))
        .collect();
    // A rebound spelling drops only itself: an unused one beside a valid
    // import keeps the valid one's credit. Receivers built by a setup hook
    // read every spelling, so one rebound spelling declines them.
    valid
        .iter()
        .any(|local| body_calls_method_on_owner_bound_receiver(&test.body_text, local, method))
        || (valid.len() == locals.len()
            && !instance_bound_receivers(test, owner, class, method).is_empty())
}

/// Relation-layer receiver-identity evidence for a method/classmethod owner: a
/// strong observing test calls the owner's method on a receiver statically bound
/// to the owner class (see [`body_calls_method_on_owner_bound_receiver`]). This
/// supersedes the weaker "imports + mentions the owner class" gate, which credited
/// `exposed` whenever the class name merely appeared in the test — even as a dead
/// reference or while the asserted `.method(` ran on an unrelated receiver.
pub(super) fn strong_test_calls_owner_method_on_bound_receiver(
    owner: &PythonOwner,
    owner_class_token: Option<&String>,
    method_name: Option<&String>,
    strong_tests: &[&RelatedTest],
    all_tests: &TestLookup<'_>,
) -> bool {
    let (Some(class), Some(method)) = (owner_class_token, method_name) else {
        return false;
    };
    strong_tests.iter().any(|related_test| {
        all_tests.matching(related_test).any(|test| {
            super::test_activation::activation_control(test).is_none()
                && test_calls_method_on_bound_receiver(test, owner, class, method)
        })
    })
}

/// Whether every strong test imports a same-named module of another
/// workspace project (#4566): `from shared.calc import Calculator` or `from
/// shared import calc` in `b/tests` names `b`'s code when `a` and `b` both
/// ship `src/shared/calc.py`. Method-owner identity is otherwise class and
/// method name, so this is the module check for that path.
pub(super) fn strong_tests_import_only_rival_modules(
    owner: &PythonOwner,
    strong_tests: &[&RelatedTest],
    all_tests: &TestLookup<'_>,
) -> bool {
    if (owner.ambiguous_src_modules.is_empty() && owner.test_local_shadows.is_empty())
        || strong_tests.is_empty()
    {
        return false;
    }
    strong_tests.iter().all(|related_test| {
        all_tests.matching(related_test).any(|test| {
            super::test_activation::activation_control(test).is_none()
                && test
                    .imports
                    .iter()
                    .any(|import| !import_module_may_be_owners(import, owner, &test.file))
        })
    })
}

pub(super) fn line_prefix_looks_like_comment_or_string(body_text: &str, idx: usize) -> bool {
    let line_start = body_text[..idx].rfind('\n').map_or(0, |offset| offset + 1);
    let prefix = &body_text[line_start..idx];
    prefix.trim_start().starts_with('#') || has_unclosed_quote(prefix)
}

pub(super) fn has_unclosed_quote(prefix: &str) -> bool {
    let mut escaped = false;
    let mut in_single = false;
    let mut in_double = false;
    for ch in prefix.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        }
    }
    in_single || in_double
}

/// Whether `ch` can be part of a Python identifier. Any non-ASCII character
/// counts (identifiers may hold Unicode letters, digits and combining marks, and
/// outside strings and comments nothing else non-ASCII is valid code), so a
/// boundary check never splits an accented prefix from the ASCII name after it.
pub(super) fn is_python_identifier_char(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric() || !ch.is_ascii()
}

/// Whether the test body references the changed owner, even when the reference
/// is not a recognized call shape. Gates the heuristic relations (same stem,
/// test name, fixture name); the direct relations already imply a reference.
///
/// Counted references, each outside comments and string literals:
///
/// - function or class owner: the bare owner name (`handler = loyalty_price`,
///   `assert callable(loyalty_price)`), unless the test binds a local of the
///   same name (parameter/fixture, assignment, nested `def`/`class`) or the name
///   is a keyword-argument or assignment target (`f(loyalty_price=1)`); a
///   renamed import local (`from pricing import loyalty_price as lp` then `lp`)
///   whose source module is the owner module; or a module-qualified member
///   (`pricing.loyalty_price`, `p.loyalty_price` after `import pricing as p`)
///   through an import of the owner module;
/// - method or class-method owner: an attribute reference `.name` (the direct
///   rule already relates any `.name(` call for these owners), and for a dunder
///   method (`__init__`, `__eq__`, ...) a reference to the owner class, since
///   the class invokes it implicitly;
/// - module owner: a local bound by an import of, or from, the owner module.
///
/// A test that names the owner only in its title, a fixture name, its file
/// stem, a comment or a string does not reference it, and neither does an
/// arbitrary object-member use such as `order.loyalty_price` for a free
/// function owner.
pub(super) fn test_references_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    if owner.is_module_owner() {
        return test_references_owner_module(test, owner);
    }
    if matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        if contains_attribute_read(&test.body_text, &owner.name) {
            return true;
        }
        return is_dunder_name(&owner.name)
            && owner
                .qualified_name
                .rsplit_once('.')
                .is_some_and(|(class, _)| test_references_module_symbol(test, owner, class));
    }
    test_references_module_symbol(test, owner, &owner.name)
}

/// A reference to `symbol`, a top-level name defined in the owner module: the
/// bare name, a renamed import local from the owner module, or a member access
/// through an import of the owner module.
fn test_references_module_symbol(test: &PythonTest, owner: &PythonOwner, symbol: &str) -> bool {
    let body = &test.body_text;
    if !test_binds_local(test, symbol) && contains_name_reference(body, symbol) {
        return true;
    }
    test.imports.iter().any(|import| {
        if import.imported == symbol
            && import.alias != symbol
            && import_source_module_matches_owner(import, owner, &test.file)
        {
            return !test_binds_local(test, &import.alias)
                && contains_name_reference(body, &import.alias);
        }
        // The module match is cheap and almost always false; the binding
        // scan reads the whole body, so it runs only for a matching import.
        ((imported_module_matches_owner(import, owner, &test.file)
            && contains_member_reference(body, &import.alias, symbol))
            || submodule_receivers(import, owner, &test.file)
                .into_iter()
                .chain(star_export_submodule_receivers(import, owner, test))
                .any(|receiver| contains_member_reference(body, &receiver, symbol)))
            && !test_binds_local(test, &import.alias)
    })
}

/// Module-owner reference: the test uses a local bound by `from <owner module>
/// import X` or by an import of the owner module itself.
fn test_references_owner_module(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.imports.iter().any(|import| {
        (import_source_module_matches_owner(import, owner, &test.file)
            || imported_module_matches_owner(import, owner, &test.file))
            && !test_binds_local(test, &import.alias)
            && contains_name_reference(&test.body_text, &import.alias)
    })
}

/// Whether the test binds its own local named `name`: a parameter (pytest
/// fixture), a direct assignment, a walrus (`name :=`), a `for name in` loop
/// target, an `as name` target (`with`, `except`, in-body `import`), or a
/// nested `def`/`class`. Such a local shadows the imported owner, so bare uses
/// of `name` are not owner references.
pub(super) fn test_binds_local(test: &PythonTest, name: &str) -> bool {
    test.fixtures.iter().any(|fixture| fixture == name) || test_body_binds_local(test, name)
}

/// Whether the test BODY binds `name` (every [`test_binds_local`] form except
/// a parameter), so a parameter of that name no longer holds its argument.
pub(super) fn test_body_binds_local(test: &PythonTest, name: &str) -> bool {
    text_binds_name(&test.body_text, name)
}

/// Every binding form of [`test_body_binds_local`] except a plain `name =`
/// assignment, plus an augmented assignment (`name += 1`).
fn binds_other_than_assignment(test: &PythonTest, name: &str) -> bool {
    keyword_or_operator_binds_text(&test.body_text, name, true)
}

/// Whether `text` binds `name` by assignment, `def`/`class`/`for`/`as`/import,
/// augmented assignment or walrus. Shared by test-body and owner-body checks.
pub(super) fn text_binds_name(text: &str, name: &str) -> bool {
    plain_assignment_lines(text, name) > 0 || keyword_or_operator_binds_text(text, name, true)
}

/// [`test_binds_local`] for an imported alias: the test body's own
/// `import pkg.mod as alias` statement is the import being checked (#4567
/// records it among the test's imports), not a rebinding of it.
pub(super) fn test_rebinds_import_alias(test: &PythonTest, alias: &str) -> bool {
    test.fixtures.iter().any(|fixture| fixture == alias)
        || plain_assignment_lines(&test.body_text, alias) > 0
        || keyword_or_operator_binds_text(&test.body_text, alias, false)
}

/// Whether `name` is bound by anything other than a plain `name = ...`
/// assignment: a loop or `with` target, `def`, `class`, walrus, augmented
/// assignment, import, `nonlocal`, `global`, `del` or a `type` statement.
pub(super) fn text_binds_beyond_assignment(text: &str, name: &str) -> bool {
    keyword_or_operator_binds_text(text, name, true)
}

fn keyword_or_operator_binds_text(body: &str, name: &str, import_as_binds: bool) -> bool {
    // Every form below needs `name` spelled in `body`; most statements a
    // module scan asks about (`rebound_outside_definition`) never spell it,
    // and one search answers them before nine keyword scans (#12515).
    if !text_contains(body, name) {
        return false;
    }
    augmented_assignment(body, name)
        || walrus_binds(body, name)
        || keyword_binds::keyword_binds_name(body, name, import_as_binds)
}

/// A line that starts with `name <op>=` (`total += 1`, `x //= 2`).
fn augmented_assignment(body_text: &str, name: &str) -> bool {
    body_text.lines().any(|line| {
        let Some(rest) = line.trim_start().strip_prefix(name) else {
            return false;
        };
        if rest.chars().next().is_some_and(is_python_identifier_char) {
            return false;
        }
        let op_len = rest
            .trim_start()
            .find('=')
            .filter(|len| (1..=3).contains(len));
        op_len.is_some_and(|len| {
            rest.trim_start()[..len]
                .chars()
                .all(|ch| "+-*/%@&|^<>".contains(ch))
        })
    })
}

/// `name :=` with identifier boundaries, outside comments and strings.
fn walrus_binds(body_text: &str, name: &str) -> bool {
    let mut hidden = PythonHiddenCode::new(body_text);
    body_text.match_indices(name).any(|(idx, _)| {
        let end = idx + name.len();
        python_callee_start_has_boundary(body_text, idx)
            && !next_char_is_identifier(body_text, end)
            // `(r\n := [1])`: a line break is legal inside the brackets.
            && skip_blank_forward(&body_text[end..], true).starts_with(":=")
            && !hidden.hides(idx)
    })
}

/// Bare (possibly dotted, for a module alias) name reference: identifier
/// boundaries on both sides, not an attribute of another receiver, not a
/// keyword-argument or assignment target (`name=`, `name = `), and not inside a
/// comment or string literal.
pub(super) fn contains_name_reference(body_text: &str, name: &str) -> bool {
    if !is_dotted_python_identifier(name) {
        return false;
    }
    let mut hidden = PythonHiddenCode::new(body_text);
    body_text.match_indices(name).any(|(idx, _)| {
        let end = idx + name.len();
        python_callee_start_has_boundary(body_text, idx)
            && !next_char_is_identifier(body_text, end)
            && !is_binding_target(body_text, end)
            && !hidden.hides(idx)
    })
}

/// `receiver.member` with identifier boundaries, outside comments and strings.
pub(super) fn contains_member_reference(body_text: &str, receiver: &str, member: &str) -> bool {
    if !is_dotted_python_identifier(receiver) || !is_dotted_python_identifier(member) {
        return false;
    }
    let needle = format!("{receiver}.{member}");
    let mut hidden = PythonHiddenCode::new(body_text);
    body_text.match_indices(&needle).any(|(idx, _)| {
        python_callee_start_has_boundary(body_text, idx)
            && !next_char_is_identifier(body_text, idx + needle.len())
            && !hidden.hides(idx)
    })
}

/// `.attr` on any receiver where the attribute is read, outside comments and
/// strings. A store or delete target (`Version.bump = staticmethod(...)`,
/// `obj.bump += 1`, `del Version.bump`) replaces or removes the attribute
/// without running it, so it is no reference to a method of that name
/// (#19506). The right-hand side of the same statement (`a.bump = b.bump`)
/// still reads.
fn contains_attribute_read(body_text: &str, attr: &str) -> bool {
    if !is_dotted_python_identifier(attr) {
        return false;
    }
    let needle = format!(".{attr}");
    let mut hidden = PythonHiddenCode::new(body_text);
    body_text.match_indices(&needle).any(|(idx, _)| {
        let end = idx + needle.len();
        !next_char_is_identifier(body_text, end)
            && !hidden.hides(idx)
            && !is_attribute_store_or_delete(body_text, idx, end)
    })
}

/// Whether the attribute access spanning `start..end` is the target of an
/// assignment (plain or augmented) or the sole operand chain of a `del`
/// statement. Only the statement's first target is read (`a.x = ...`,
/// `del a.x`); a later target in a tuple or chain keeps counting as a
/// reference, which over-relates in the direction this check had before.
fn is_attribute_store_or_delete(text: &str, start: usize, end: usize) -> bool {
    let rest = text[end..].trim_start_matches([' ', '\t']);
    // A debug f-string field (`{a.bump = }`, `{a.bump =!r}`, `{a.bump =:>8}`)
    // reads the attribute; what follows its `=` is never an expression. The
    // field can sit on its own line of a triple-quoted f-string, where the
    // line prefix looks like a statement start.
    let debug_field = rest.strip_prefix('=').is_some_and(|after| {
        let after = after.trim_start();
        after.is_empty() || after.starts_with(['}', '!', ':'])
    });
    let assigned = (rest.starts_with('=') && !rest.starts_with("==") && !debug_field)
        || [
            "+=", "-=", "*=", "/=", "//=", "%=", "**=", ">>=", "<<=", "|=", "&=", "^=", "@=",
        ]
        .iter()
        .any(|op| rest.starts_with(op));
    let prefix = line_prefix_before(text, start).trim_start();
    // The receiver chain must be the whole statement prefix: `a.b.x = ...`
    // or `del a.b.x`, not `y = f(a.x)` or `if a.x == 1`.
    let receiver_only = |chain: &str| {
        !chain.is_empty()
            && chain
                .chars()
                .all(|ch| is_python_identifier_char(ch) || ch == '.')
    };
    // `del a.bump.c` and `del a.bump[0]` read the attribute; only a target that
    // ends at the attribute deletes it.
    let ends_target = rest.is_empty() || rest.starts_with([',', ';', '#', '\n', '\r']);
    match prefix.strip_prefix("del ") {
        Some(chain) => ends_target && receiver_only(chain.trim_start()),
        None => assigned && receiver_only(prefix),
    }
}

fn next_char_is_identifier(text: &str, idx: usize) -> bool {
    text[idx..]
        .chars()
        .next()
        .is_some_and(is_python_identifier_char)
}

/// `name=` / `name = ` (not `==`): a keyword argument or an assignment target.
fn is_binding_target(text: &str, end: usize) -> bool {
    let rest = text[end..].trim_start_matches([' ', '\t']);
    rest.starts_with('=') && !rest.starts_with("==")
}

fn is_dotted_python_identifier(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|segment| {
            !segment.is_empty()
                && !segment.starts_with(|ch: char| ch.is_ascii_digit())
                && segment.chars().all(is_python_identifier_char)
        })
}

/// Whether `idx` sits in a comment or string: a `#` or an open quote earlier on
/// the same line, or an open triple-quoted string (docstring) from an earlier
/// line. One question about one text; a caller that asks about many offsets of
/// the same text keeps a `PythonHiddenCode` instead, which reads the text once.
pub(super) fn python_text_hides_code(text: &str, idx: usize) -> bool {
    PythonHiddenCode::new(text).hides(idx)
}

/// The `python_text_hides_code` answer for many offsets of one text. Offsets
/// asked in increasing order (the order `match_indices` yields them) resume the
/// two lexers where the previous question left them, so a pass over `k`
/// matches reads the text once instead of `k` times (#14195). An offset before
/// the previous one starts over; every answer equals the single-question
/// function's.
pub(super) struct PythonHiddenCode<'a> {
    text: &'a str,
    /// The previous offset asked about.
    last: usize,
    /// Byte offset where the line that holds `last` starts.
    line_start: usize,
    line: PrefixScan,
    triple: TripleScan,
}

impl<'a> PythonHiddenCode<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            text,
            last: 0,
            line_start: 0,
            line: PrefixScan::default(),
            triple: TripleScan::default(),
        }
    }

    /// Whether byte offset `idx` (a char boundary of the text) sits in a
    /// comment or string.
    pub(super) fn hides(&mut self, idx: usize) -> bool {
        if idx < self.last {
            *self = Self::new(self.text);
        }
        if let Some(newline) = self.text[self.last..idx].rfind('\n') {
            self.line_start = self.last + newline + 1;
            self.line = PrefixScan::default();
        }
        self.last = idx;
        self.line.hides(&self.text[self.line_start..idx]) || self.triple.hides(self.text, idx)
    }

    /// Whether the text holds a place after which this reader hides
    /// everything: a single-line f-string whose quote pairing cannot be
    /// followed, or a field of a triple-quoted f-string it cannot prove
    /// closed. A call or a name after that place is a miss. A reader that
    /// must not miss (#16203's first-mention scan) takes such a text as not
    /// read.
    pub(super) fn hides_unproven_rest(&mut self) -> bool {
        let end = self.text.len();
        if self.last < end {
            self.triple.hides(self.text, end);
            // The lexer now stands at the end: an earlier offset starts over.
            self.last = end;
        }
        self.triple.hides_rest || self.triple.unproven
    }
}

/// Whether `idx` falls inside an open triple-quoted string. A small lexer:
/// triple delimiters inside ordinary single-line strings (`'"""'`) and `#`
/// comments do not open a docstring, and a backslash escapes the next char.
/// The replacement fields of a triple-quoted f-string (`f"""{\n  helper(1)\n}"""`)
/// are code, not string text, so a call inside one stays visible (#8787).
///
/// The lexer's position between questions: the `(cursor, triple)` pair at the
/// top of its loop does not depend on the offset asked about (only the step
/// that holds the offset does), so a later offset continues from it.
#[derive(Default)]
struct TripleScan {
    cursor: usize,
    /// `(delimiter, is_f_string)` of the open triple-quoted string.
    triple: Option<(&'static str, bool)>,
    /// End of the comment or single-line string that starts at `cursor`, once
    /// the step there is read; `0` before that.
    span_end: usize,
    /// That span is an f-string literal, whose replacement fields are code.
    span_formatted: bool,
    /// For a formatted single-line span, whether each byte of that span sits
    /// in a live replacement field. Filled once when the span is measured
    /// so later offsets do not re-walk the literal (#20753).
    span_code_mask: Vec<bool>,
    /// The step at `cursor` is a single-line f-string whose quote pairing
    /// cannot be followed: every later offset is hidden.
    hides_rest: bool,
    /// A field of a triple-quoted f-string at `cursor` cannot be proved
    /// closed: the reader stays on it, so every later offset is hidden.
    unproven: bool,
}

impl TripleScan {
    /// The answer for `idx`. `text` is the same text on every call and `idx`
    /// does not decrease between calls.
    fn hides(&mut self, text: &str, idx: usize) -> bool {
        while self.cursor < idx {
            let cursor = self.cursor;
            let rest = &text[cursor..];
            if let Some((delimiter, formatted)) = self.triple {
                if let Some(escaped) = rest.strip_prefix('\\') {
                    // In an f-string a backslash before a brace is a literal
                    // character on its own; the brace then lexes normally.
                    let brace = formatted && matches!(escaped.chars().next(), Some('{' | '}'));
                    self.cursor += 1 + if brace {
                        0
                    } else {
                        escaped.chars().next().map_or(0, char::len_utf8)
                    };
                } else if rest.starts_with(delimiter) {
                    self.triple = None;
                    self.cursor += delimiter.len();
                } else if formatted && rest.starts_with("{{") {
                    self.cursor += 2;
                } else if formatted && rest.starts_with('{') {
                    // An incomplete or over-depth field hides the rest of
                    // the text, so its literal text cannot become a call.
                    let Some(field) = fstring_field_scan(rest, delimiter, idx - cursor, 0) else {
                        self.unproven = true;
                        return true;
                    };
                    if field.target_hidden {
                        return true;
                    }
                    if idx < cursor + field.len {
                        return false;
                    }
                    self.cursor += field.len;
                } else {
                    self.cursor += rest.chars().next().map_or(1, char::len_utf8);
                }
                continue;
            }
            if self.hides_rest {
                return true;
            }
            if self.span_end > cursor {
                // `idx` inside a comment or a (possibly backslash-continued)
                // string literal is hidden code, not a call. A replacement
                // field of a single-line f-string is code, not string text,
                // so a call there stays visible (#14754 review).
                if idx < self.span_end {
                    if self.span_formatted {
                        let offset = idx - cursor;
                        if let Some(is_code) = self.span_code_mask.get(offset) {
                            return !*is_code;
                        }
                        return !single_line_fstring_offset_is_code(rest, offset);
                    }
                    return true;
                }
                self.cursor = self.span_end;
                continue;
            }
            let delimiter = ["\"\"\"", "'''"]
                .into_iter()
                .find(|delimiter| rest.starts_with(delimiter));
            if let Some(delimiter) = delimiter {
                self.triple = Some((delimiter, string_prefix_is_f_string(text, cursor)));
                self.cursor += 3;
            } else if rest.starts_with('#') || rest.starts_with('"') || rest.starts_with('\'') {
                let formatted = !rest.starts_with('#') && string_prefix_is_f_string(text, cursor);
                let len = if rest.starts_with('#') {
                    rest.find('\n').unwrap_or(rest.len())
                } else if formatted {
                    let Some(len) = single_line_fstring_len(rest) else {
                        self.hides_rest = true;
                        return true;
                    };
                    len
                } else {
                    single_line_string_len(rest)
                };
                self.span_formatted = formatted;
                self.span_end = cursor + len;
                if formatted {
                    self.span_code_mask = single_line_fstring_code_mask(rest, len);
                } else {
                    self.span_code_mask.clear();
                }
            } else {
                self.cursor += rest.chars().next().map_or(1, char::len_utf8);
            }
        }
        self.triple.is_some()
    }
}

/// Whether the string literal whose quote opens at `quote` carries an `f`
/// prefix (`f`, `F`, `rf`, `fR`, ...), so its `{...}` fields are expressions.
fn string_prefix_is_f_string(text: &str, quote: usize) -> bool {
    let prefix_start = text[..quote]
        .char_indices()
        .rev()
        .find(|(_, ch)| !is_python_identifier_char(*ch))
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    let prefix = &text[prefix_start..quote];
    prefix.len() <= 2 && matches!(prefix.to_ascii_lowercase().as_str(), "f" | "rf" | "fr")
}

/// Find the true end of the literal, including multiline field expressions.
/// A `}` in a nested string or comment can fool simple brace counting into
/// exposing the following literal text as a bare call (#9230).
pub(super) fn single_line_fstring_len(literal: &str) -> Option<usize> {
    nested_fstring_scan(literal, literal.get(..1)?, usize::MAX, 0).map(|span| span.len)
}

/// Whether byte `offset` of the single-line literal that starts at the first
/// character of `literal` (its opening quote) sits inside a replacement field.
/// A field is code, so a call spelled there is not string text (#14754 review).
/// `false` for literal text, for the text after the closing quote, and for a
/// literal this reader cannot follow (the ambiguity rule hides those instead).
pub(super) fn single_line_fstring_offset_is_code(literal: &str, offset: usize) -> bool {
    // Use the same field parser as triple-quoted literals. Braces alone
    // cannot tell expression text from a format spec or a nested string.
    let Some(quote @ ("'" | "\"")) = literal.get(..1) else {
        return false;
    };
    nested_fstring_scan(literal, quote, offset, 0)
        .is_some_and(|span| offset < span.len && !span.target_hidden)
}

/// Live-field bytes of a well-formed single-line f-string (`len` from
/// [`single_line_fstring_len`]). One walk of the literal: the same answers as
/// [`single_line_fstring_offset_is_code`] at every offset, without restarting
/// the field parser for each question (#20753).
pub(super) fn single_line_fstring_code_mask(literal: &str, len: usize) -> Vec<bool> {
    let cap = len.min(literal.len());
    let mut code = vec![false; cap];
    let Some(quote @ ("'" | "\"")) = literal.get(..1) else {
        return code;
    };
    let _ = fill_fstring_code_mask(&mut code, literal, 0, quote, 0);
    code
}

/// Mark live-field bytes of the f-string at `start`. `Some(len)` through the
/// closing delimiter; `None` when the pairing cannot be followed.
fn fill_fstring_code_mask(
    mask: &mut [bool],
    text: &str,
    start: usize,
    delimiter: &str,
    depth: usize,
) -> Option<usize> {
    if depth > MAX_NESTED_FSTRING_DEPTH {
        return None;
    }
    let rest = text.get(start..)?;
    let bytes = rest.as_bytes();
    let mut index = delimiter.len();
    while index < bytes.len() {
        if start + index >= mask.len() {
            return None;
        }
        if bytes[index] == b'\\' {
            let step = if matches!(bytes.get(index + 1), Some(b'{' | b'}')) {
                1
            } else if bytes
                .get(index..)
                .is_some_and(|tail| tail.starts_with(b"\\\r\n"))
            {
                3
            } else {
                2
            };
            index += step;
            continue;
        }
        if delimiter.len() == 1 && matches!(bytes[index], b'\n' | b'\r') {
            return None;
        }
        if rest
            .get(index..)
            .is_some_and(|tail| tail.starts_with(delimiter))
        {
            return Some(index + delimiter.len());
        }
        if rest.get(index..).is_some_and(|tail| tail.starts_with("{{")) {
            index += 2;
            continue;
        }
        if bytes[index] == b'{' {
            let field_len = mark_fstring_field_code(mask, text, start + index, delimiter, depth)?;
            index += field_len;
            continue;
        }
        index += 1;
    }
    None
}

/// Mark live-field bytes of the replacement field at `start` (`{`). `Some` is
/// the field length through its matching `}`; `None` when the field cannot be
/// followed. Matches [`fstring_field_scan`] with no target.
fn mark_fstring_field_code(
    mask: &mut [bool],
    text: &str,
    start: usize,
    delimiter: &str,
    depth: usize,
) -> Option<usize> {
    if depth > MAX_NESTED_FSTRING_DEPTH {
        return None;
    }
    let rest = text.get(start..)?;
    let bytes = rest.as_bytes();
    let mut stack: Vec<FieldMode> = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let abs = start + index;
        let Some(mode) = stack.last_mut() else {
            if byte != b'{' {
                return None;
            }
            if let Some(slot) = mask.get_mut(abs) {
                *slot = true;
            }
            stack.push(FieldMode::Code(0));
            index += 1;
            continue;
        };
        match mode {
            FieldMode::Spec => match byte {
                b'{' => {
                    if let Some(slot) = mask.get_mut(abs) {
                        *slot = true;
                    }
                    stack.push(FieldMode::Code(0));
                    index += 1;
                }
                b'}' => {
                    if let Some(slot) = mask.get_mut(abs) {
                        *slot = true;
                    }
                    stack.pop();
                    index += 1;
                    if stack.is_empty() {
                        return Some(index);
                    }
                }
                b'"' | b'\''
                    if rest
                        .get(index..)
                        .is_some_and(|tail| tail.starts_with(delimiter)) =>
                {
                    return None;
                }
                _ => index += 1,
            },
            FieldMode::Code(nest) => match byte {
                b'{' | b'(' | b'[' => {
                    *nest += 1;
                    if let Some(slot) = mask.get_mut(abs) {
                        *slot = true;
                    }
                    index += 1;
                }
                b')' | b']' => {
                    *nest = nest.saturating_sub(1);
                    if let Some(slot) = mask.get_mut(abs) {
                        *slot = true;
                    }
                    index += 1;
                }
                b'}' => {
                    if let Some(slot) = mask.get_mut(abs) {
                        *slot = true;
                    }
                    index += 1;
                    if *nest == 0 {
                        stack.pop();
                        if stack.is_empty() {
                            return Some(index);
                        }
                    } else {
                        *nest -= 1;
                    }
                }
                b'#' => {
                    let newline = rest.get(index..).and_then(|tail| tail.find('\n'))?;
                    let end = index + newline;
                    if let Some(slot) = mask.get_mut(start + end) {
                        *slot = true;
                    }
                    index = end + 1;
                }
                b':' if *nest == 0 => {
                    if let Some(slot) = mask.get_mut(abs) {
                        *slot = true;
                    }
                    *mode = FieldMode::Spec;
                    index += 1;
                }
                b'"' | b'\'' => {
                    let literal = rest.get(index..)?;
                    let quote = match ["\"\"\"", "'''"]
                        .into_iter()
                        .find(|triple| literal.starts_with(triple))
                    {
                        Some(triple) => triple,
                        None => literal.get(..1)?,
                    };
                    if delimiter.len() == 1 && literal.starts_with(delimiter) {
                        return None;
                    }
                    if string_prefix_is_f_string(rest, index) {
                        let nested_len = fill_fstring_code_mask(mask, text, abs, quote, depth + 1)?;
                        index += nested_len;
                    } else {
                        let len = if quote.len() == 3 {
                            triple_literal_len(literal, quote)?
                        } else {
                            let len = single_line_string_len(literal);
                            if len < 2
                                || !literal.get(..len).is_some_and(|span| span.ends_with(quote))
                            {
                                return None;
                            }
                            len
                        };
                        index += len;
                    }
                }
                _ => {
                    if let Some(slot) = mask.get_mut(abs) {
                        *slot = true;
                    }
                    index += 1;
                }
            },
        }
    }
    None
}

/// The extent of one f-string replacement field.
struct FStringField {
    /// Byte length from the opening `{` through its matching `}`.
    len: usize,
    /// The scanned offset sits inside a string literal nested in the field.
    target_hidden: bool,
}

/// Nesting bound for f-string literals inside replacement fields; deeper
/// nesting hides the rest of the text.
const MAX_NESTED_FSTRING_DEPTH: usize = 4;

/// Where the scanner is inside one replacement field.
enum FieldMode {
    /// Expression text; the count is the open `(`, `[` and dict/set `{` depth.
    Code(usize),
    /// Literal format-spec text after the field's top-level `:`.
    Spec,
}

/// Scan the replacement field that begins at `rest` inside an
/// f-string closed by `delimiter`, balancing braces and skipping nested string
/// literals. The text after a field's top-level `:` is literal format-spec text
/// (hidden) except for nested `{...}` replacement fields, which are code again.
/// An incomplete field or unresolvable quote pairing returns `None` and the
/// caller hides the rest of the text. `target` is a byte offset into `rest`.
/// Python 3.12 allows comments and same-delimiter literals in field code.
fn fstring_field_scan(
    rest: &str,
    delimiter: &str,
    target: usize,
    depth: usize,
) -> Option<FStringField> {
    if depth > MAX_NESTED_FSTRING_DEPTH {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut stack: Vec<FieldMode> = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let hidden = |len: usize| {
            Some(FStringField {
                len,
                target_hidden: true,
            })
        };
        let Some(mode) = stack.last_mut() else {
            // Only the opening `{` starts a field.
            if byte != b'{' {
                return None;
            }
            stack.push(FieldMode::Code(0));
            index += 1;
            continue;
        };
        match mode {
            FieldMode::Spec => match byte {
                b'{' => {
                    stack.push(FieldMode::Code(0));
                    index += 1;
                }
                b'}' => {
                    stack.pop();
                    index += 1;
                    if stack.is_empty() {
                        return Some(FStringField {
                            len: index,
                            target_hidden: false,
                        });
                    }
                }
                b'"' | b'\'' if rest[index..].starts_with(delimiter) => return None,
                _ => {
                    if index == target {
                        return hidden(index + 1);
                    }
                    index += 1;
                }
            },
            FieldMode::Code(nest) => match byte {
                b'{' | b'(' | b'[' => {
                    *nest += 1;
                    index += 1;
                }
                b')' | b']' => {
                    *nest = nest.saturating_sub(1);
                    index += 1;
                }
                b'}' => {
                    index += 1;
                    if *nest == 0 {
                        stack.pop();
                        if stack.is_empty() {
                            return Some(FStringField {
                                len: index,
                                target_hidden: false,
                            });
                        }
                    } else {
                        *nest -= 1;
                    }
                }
                // Braces and quotes in a comment have no effect on the
                // expression. The following line resumes in this field.
                b'#' => {
                    let end = index + rest[index..].find('\n')?;
                    if (index..end).contains(&target) {
                        return hidden(end);
                    }
                    index = end + 1;
                }
                b':' if *nest == 0 => {
                    *mode = FieldMode::Spec;
                    index += 1;
                }
                b'"' | b'\'' => {
                    let literal = &rest[index..];
                    let quote = ["\"\"\"", "'''"]
                        .into_iter()
                        .find(|triple| literal.starts_with(triple))
                        .unwrap_or(&literal[..1]);
                    // Keep the ambiguity guard for a single-line f-string
                    // whose own quote appears inside a field (#11327).
                    if delimiter.len() == 1 && literal.starts_with(delimiter) {
                        return None;
                    }
                    if string_prefix_is_f_string(rest, index) {
                        let nested = nested_fstring_scan(
                            literal,
                            quote,
                            target.wrapping_sub(index),
                            depth + 1,
                        )?;
                        if nested.target_hidden {
                            return hidden(index + nested.len);
                        }
                        index += nested.len;
                    } else {
                        let len = if quote.len() == 3 {
                            triple_literal_len(literal, quote)?
                        } else {
                            let len = single_line_string_len(literal);
                            if len < 2 || !literal[..len].ends_with(quote) {
                                return None;
                            }
                            len
                        };
                        if (index..index + len).contains(&target) {
                            return hidden(index + len);
                        }
                        index += len;
                    }
                }
                _ => index += 1,
            },
        }
    }
    None
}

/// Extent of a single- or triple-quoted f-string literal.
struct NestedFString {
    /// Byte length through the closing delimiter.
    len: usize,
    /// The scanned offset sits in the literal's own text or a hidden part of a
    /// field; otherwise it is in a live field or outside the literal.
    target_hidden: bool,
}

/// Scan the f-string literal at the start of `rest` (opened by `delimiter`):
/// literal text and `{{` are hidden, replacement fields use
/// `fstring_field_scan`. `None` when unterminated or a field is unsafe.
fn nested_fstring_scan(
    rest: &str,
    delimiter: &str,
    target: usize,
    depth: usize,
) -> Option<NestedFString> {
    let hidden = |len: usize| {
        Some(NestedFString {
            len,
            target_hidden: true,
        })
    };
    let bytes = rest.as_bytes();
    if target < delimiter.len() {
        return hidden(delimiter.len());
    }
    let mut index = delimiter.len();
    while index < bytes.len() {
        let tail = &bytes[index..];
        if bytes[index] == b'\\' {
            // A backslash before a brace is a literal character on its own.
            let step = if matches!(bytes.get(index + 1), Some(b'{' | b'}')) {
                1
            } else if tail.starts_with(b"\\\r\n") {
                3
            } else {
                2
            };
            if target >= index && target < index + step {
                return hidden(index + step);
            }
            index += step;
        } else if delimiter.len() == 1 && matches!(bytes[index], b'\n' | b'\r') {
            // A physical newline can occur inside a field or after a
            // backslash, but cannot continue the literal text by itself.
            return None;
        } else if tail.starts_with(delimiter.as_bytes()) {
            let len = index + delimiter.len();
            return Some(NestedFString {
                len,
                target_hidden: target >= index && target < len,
            });
        } else if tail.starts_with(b"{{") {
            if target == index || target == index + 1 {
                return hidden(index + 2);
            }
            index += 2;
        } else if bytes[index] == b'{' {
            let field =
                fstring_field_scan(&rest[index..], delimiter, target.wrapping_sub(index), depth)?;
            if field.target_hidden {
                return hidden(index + field.len);
            }
            index += field.len;
        } else {
            if index == target {
                return hidden(index + 1);
            }
            index += 1;
        }
    }
    None
}

/// Byte length of the complete triple-quoted literal at the start of `rest`
/// (opened by `triple`), newlines included; `None` when it is unterminated.
fn triple_literal_len(rest: &str, triple: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut index = triple.len();
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index += 2;
        } else if bytes[index..].starts_with(triple.as_bytes()) {
            return Some(index + triple.len());
        } else {
            index += 1;
        }
    }
    None
}

/// Byte length of the ordinary single-line string literal at the start of
/// `rest` (which begins with its quote): through the closing quote, or to the
/// end of the line when unterminated. A backslash continues the string over the
/// newline that follows it, including a CRLF pair.
fn single_line_string_len(rest: &str) -> usize {
    let quote = rest.as_bytes()[0];
    let bytes = rest.as_bytes();
    let mut index = 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => {
                let crlf = bytes
                    .get(index + 1..)
                    .is_some_and(|tail| tail.starts_with(b"\r\n"));
                index += if crlf { 3 } else { 2 };
            }
            b'\n' => return index,
            byte if byte == quote => return index + 1,
            _ => index += 1,
        }
    }
    rest.len()
}

pub(super) fn same_stem_related(test: &PythonTest, owner: &PythonOwner) -> bool {
    // The file is the prompt's location. Its basename is not evidence that
    // a generated comparison reaches another owner in a same-named module.
    if test.doctest_example {
        return false;
    }
    let Some(owner_stem) = owner.file.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    let Some(test_stem) = test.file.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    normalize_test_stem(test_stem) == owner_stem
}

pub(super) fn normalize_test_stem(stem: &str) -> &str {
    stem.strip_prefix("test_")
        .or_else(|| stem.strip_suffix("_test"))
        .unwrap_or(stem)
}

fn test_name_similar_to_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    let test_key = normalize_similarity_key(&test.name);
    owner_similarity_keys(owner)
        .into_iter()
        .any(|key| similarity_key_contains(&test_key, &key))
}

fn fixture_name_related_to_owner(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.fixtures.iter().any(|fixture| {
        let fixture_key = normalize_similarity_key(fixture);
        owner_similarity_keys(owner)
            .into_iter()
            .any(|key| similarity_key_contains(&fixture_key, &key))
    })
}

pub(super) fn owner_similarity_keys(owner: &PythonOwner) -> Vec<String> {
    let mut keys = Vec::new();
    if !owner.is_module_owner() {
        keys.push(normalize_similarity_key(&owner.name));
        if owner.qualified_name != owner.name {
            keys.push(normalize_similarity_key(
                &owner.qualified_name.replace('.', "_"),
            ));
        }
    }
    if let Some(stem) = owner.file.file_stem().and_then(|stem| stem.to_str()) {
        keys.push(normalize_similarity_key(stem));
    }
    keys.sort();
    keys.dedup();
    keys.into_iter().filter(|key| key.len() >= 4).collect()
}

pub(super) fn normalize_similarity_key(text: &str) -> String {
    let mut out = String::new();
    let mut last_was_separator = true;
    for ch in text.chars().flat_map(char::to_lowercase) {
        if crate::analysis::is_name_letter(ch) {
            out.push(ch);
            last_was_separator = false;
        } else if !last_was_separator {
            out.push('_');
            last_was_separator = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

pub(super) fn similarity_key_contains(haystack: &str, needle: &str) -> bool {
    if haystack.is_empty() || needle.is_empty() {
        return false;
    }
    haystack == needle
        || haystack
            .strip_prefix(needle)
            .is_some_and(|tail| tail.starts_with('_'))
        || haystack
            .strip_suffix(needle)
            .is_some_and(|head| head.ends_with('_'))
        || haystack.contains(&format!("_{needle}_"))
}

#[cfg(test)]
mod oracle_operand_tests;

#[cfg(test)]
mod route_template_tests;

#[cfg(test)]
mod mention_text_tests;
