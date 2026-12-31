//! Native Python repo-mode evidence producer (#3554 PR B) and its public
//! Finding projection (#3554 PR C).
//!
//! [`build_repo_evidence`] builds facts ONCE over the selected working set
//! (`PythonRepoInput`, PR A) and produces native Python behavior items with
//! related-test/oracle evidence and typed limitations. It reuses the same
//! producer-owned authorities as diff mode and never re-derives Python
//! semantics:
//!
//! - `extract_source_facts`: the single read+parse per file, yielding
//!   owners, tests, and per-statement source facts;
//! - `owner_for_changed_line`: the shared line-to-owner mapping;
//! - `classify_probe_shape`: the native `ProbeFamily`/`DeltaKind`;
//! - `canonical_python_gap_for`: the same canonical gap identity rules as
//!   diff mode;
//! - `related_test_candidates` / `find_related_tests`: the shared matcher
//!   (exact/import/call/helper evidence, uncertain name-similarity links);
//! - `classify_sink_alignment_with_old`: the sink-alignment read-out;
//! - `static_limit_for_focused_change`: typed dynamic-resolution and
//!   unsupported-syntax limits.
//!
//! Boundaries held by this producer:
//!
//! - no Rust projection and no `SeamKind` bridge (#3039/#1937): items carry
//!   the native `ProbeFamily`, exact owner identity, discriminator,
//!   relation, oracle kind/strength, and limitations separately;
//! - production behavior items come only from `production_files`; test and
//!   helper files enter the evidence (test) pool only and never seed
//!   production findings (#3554);
//! - conservative vocabulary only: statuses and limits describe what the
//!   run covered; the mutation-outcome vocabulary is never used here (see
//!   the workspace language rules);
//! - deterministic: iteration follows the sorted selected inputs and parse
//!   order, with no timestamps, so identical input yields identical
//!   evidence (pinned by a byte/digest test below).
//!
//! PR C projection: the same pass also emits the public `Finding`s
//! ([`PythonRepoEvidence::findings`]) by running the diff-mode classifier
//! (`classify_change_with_value_origins`) over each representative behavior line,
//! so repo-mode findings are indistinguishable in shape from diff-mode
//! findings and retain native Python identity. [`partial_disclosure`]
//! renders the typed partial/capped run state for the pipeline's shared
//! `LanguageRun` channel; `analyze_repo` (PR C) is the production caller.
//!
//! Parse timeouts are NOT typed here: the parser substrate
//! (`rustpython_parser::parse`) exposes no per-file timeout mechanism, and
//! a fabricated timeout row would be invented evidence. The deferral is
//! recorded in this doc comment until a real producer condition exists
//! (#3554 PR B); read and parse failures are typed as
//! [`PythonRepoLimitation::ParseFailure`] rows today.

use super::super::assertion_selection::PythonAssertionFocus;
use super::super::classify::{PythonNoBehaviorContext, classify_change_with_value_origins};
use super::super::probe_shape::{canonical_python_gap_for, classify_probe_shape};
use super::super::reexports::apply_package_reexports_from;
use super::super::related_tests::own_definitions::FileDefinitions;
use super::super::related_tests::{
    ProjectNameIndex, PythonRelatedCandidate, RivalDefinitionIndex, SrcModuleIndex,
    TestLocalShadowIndex, apply_class_facts, apply_project_module_names_with, find_related_tests,
    owner_module_paths, related_test_candidates, related_tests_for_candidates,
};
use super::super::sink_alignment::classify_sink_alignment_with_old;
use super::super::source_facts::{
    PythonSourceFact, PythonSourceFactKind, PythonSourceFacts, extract_source_facts,
    source_fact_snapshot_observation, source_facts_parse_error,
};
use super::super::source_utils::normalized_path;
use super::super::static_limits::{
    implicit_dunder_dispatch_limit, module_object_rebind_limit, static_limit_for_focused_change,
};
use super::super::workspace::owner_for_changed_line;
use super::super::{PythonFramework, PythonOwner, PythonTest};
use super::roles::PythonFileRole;
use super::run_status::{PartialRunReason, PythonRepoRunStatus};
use super::{CapRecoveryRoute, DiscoveryCounts, PythonRepoInput, RepoWorkingSetLimit};
use crate::domain::{
    DeltaKind, Finding, FindingCanonicalGap, OracleKind, OracleStrength, ProbeFamily, RelatedTest,
    StaticLimitKind,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Native Python repo-mode evidence for one bounded run (#3554).
///
/// The producer-level shape and the public projection in one deterministic
/// pass: [`Self::findings`] carries the `LanguageRepoResult` payload that
/// `analyze_repo` (PR C) publishes, built by the same diff-mode classifier
/// over the same representative behavior lines, so the two views can never
/// disagree about what the run analyzed.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::analysis::language::python) struct PythonRepoEvidence {
    pub(in crate::analysis::language::python) value_origins: crate::value_origins::ValueOrigins,
    /// Post-analysis run status. Only [`PythonRepoRunStatus::Complete`] can
    /// back a full-denominator claim.
    pub(in crate::analysis::language::python) status: PythonRepoRunStatus,
    /// Working-set counts with the producer-owned `failed`/`analyzed`
    /// population over the selected files.
    pub(in crate::analysis::language::python) counts: DiscoveryCounts,
    /// The effective working-set limit and its cap source (#2109).
    pub(in crate::analysis::language::python) working_set_limit: RepoWorkingSetLimit,
    /// Operator recovery routes retained for capped runs (#2109).
    pub(in crate::analysis::language::python) recovery_routes: &'static [CapRecoveryRoute],
    /// Test framework detected by the shared producer at the workspace root.
    pub(in crate::analysis::language::python) test_framework: Option<PythonFramework>,
    /// Per-file input identity for every selected file, sorted by path.
    pub(in crate::analysis::language::python) files: Vec<PythonRepoFileRecord>,
    /// Production-owner evidence (behavior items + related-test evidence),
    /// in production-file order and parse order within each file.
    pub(in crate::analysis::language::python) owners: Vec<PythonRepoOwnerEvidence>,
    /// Typed limitations, in deterministic construction order.
    pub(in crate::analysis::language::python) limitations: Vec<PythonRepoLimitation>,
    /// Public `Finding` projection over the production behavior items,
    /// in production-file order and ascending line order within each file.
    /// Built by `classify_change_with_value_origins` — the same classifier diff
    /// mode uses — so findings are shape-identical to diff-mode findings
    /// with native Python identity (`language: python`, preview status,
    /// `gap:python:` canonical gaps); no Rust `SeamKind` bridge (#3039).
    pub(in crate::analysis::language::python) findings: Vec<Finding>,
}

/// Per-file input identity for one selected file (#3554).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct PythonRepoFileRecord {
    /// Workspace-relative normalized path (forward slashes).
    pub(in crate::analysis::language::python) path: String,
    /// Shared role label (`PythonFileRole::as_str`).
    pub(in crate::analysis::language::python) role: &'static str,
    /// Whether the file was read and parsed successfully. `false` for
    /// read/parse failures and for ambiguous-role files, which are counted
    /// but never read.
    pub(in crate::analysis::language::python) analyzed: bool,
    /// Owners harvested (production files only).
    pub(in crate::analysis::language::python) owner_count: usize,
    /// Tests contributed to the evidence pool (evidence files only).
    pub(in crate::analysis::language::python) test_count: usize,
    /// Behavior items produced (production files only).
    pub(in crate::analysis::language::python) behavior_item_count: usize,
}

/// Evidence for one production owner: exact identity, native behavior
/// items, and related-test/oracle evidence (#3554).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct PythonRepoOwnerEvidence {
    /// Workspace-relative normalized path of the owner's file.
    pub(in crate::analysis::language::python) file: String,
    /// Qualified owner name (`Class.method`, function name, or `<module>`).
    pub(in crate::analysis::language::python) owner: String,
    /// Stable owner-kind label from the shared owner authority.
    pub(in crate::analysis::language::python) owner_kind: &'static str,
    /// Exact owner symbol identity (`python:<file>::<qualified>`).
    pub(in crate::analysis::language::python) symbol: String,
    /// Native behavior items, sorted by line.
    pub(in crate::analysis::language::python) behavior_items: Vec<PythonRepoBehaviorItem>,
    /// Related-test evidence via the shared matcher. An empty list means no
    /// related test was established — distinct from related-but-unaligned
    /// or related-but-weak below (#3554 evidence semantics).
    pub(in crate::analysis::language::python) related_tests: Vec<PythonRepoRelatedTestEvidence>,
}

/// One native Python behavior item: the repo-mode analog of a diff-mode
/// probe subject (#3554).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct PythonRepoBehaviorItem {
    /// 1-indexed source line of the behavior statement.
    pub(in crate::analysis::language::python) line: usize,
    /// Native Python probe family — never bridged to a Rust `SeamKind`
    /// (#3039/#1937).
    pub(in crate::analysis::language::python) family: ProbeFamily,
    /// The delta kind from the shared probe-shape authority.
    pub(in crate::analysis::language::python) delta: DeltaKind,
    /// The behavior statement text: the discriminator a test must observe
    /// (the repo-mode analog of the diff-mode changed line).
    pub(in crate::analysis::language::python) discriminator: String,
    /// Canonical gap identity under the same rules as diff mode. `None`
    /// when a static limit applies, mirroring the diff-mode classifier.
    pub(in crate::analysis::language::python) canonical_gap: Option<FindingCanonicalGap>,
    /// Strongest related-oracle kind (`Unknown` when no related test was
    /// established).
    pub(in crate::analysis::language::python) strongest_oracle_kind: OracleKind,
    /// Strongest related-oracle strength (`Unknown` when no related test
    /// was established).
    pub(in crate::analysis::language::python) strongest_oracle_strength: OracleStrength,
    /// Whether any related test reaches the owner through oracle-eligible
    /// evidence (exact/import/call/helper), not just name similarity.
    pub(in crate::analysis::language::python) has_oracle_eligible_relation: bool,
    /// Sink-alignment read-out: `direct | alias | changed_sink_token |
    /// orthogonal | unknown`. `orthogonal` is the sibling-observer case: a
    /// strong oracle that observes a different value never discriminates
    /// the changed behavior (no reach-plus-oracle over-credit).
    pub(in crate::analysis::language::python) oracle_alignment: String,
    /// Why the alignment read-out holds, verbatim from the shared authority.
    pub(in crate::analysis::language::python) alignment_reason: String,
    /// The changed-sink token the item's behavior statement touches.
    pub(in crate::analysis::language::python) changed_sink: Option<String>,
    /// The sink token the strongest related oracle actually observes.
    pub(in crate::analysis::language::python) observed_sink: Option<String>,
    /// Typed static limit for this item (dynamic import/dispatch,
    /// metaprogramming, mocks, decorator indirection, unsupported syntax).
    pub(in crate::analysis::language::python) static_limit: Option<StaticLimitKind>,
}

/// Related-test evidence for one owner relation, retained separately from
/// the oracle and the alignment (#3554 evidence semantics).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct PythonRepoRelatedTestEvidence {
    pub(in crate::analysis::language::python) test_name: String,
    pub(in crate::analysis::language::python) test_file: String,
    pub(in crate::analysis::language::python) test_line: usize,
    /// Shared matcher relation (`syntactic_call`, `import_alias_call`, ...).
    pub(in crate::analysis::language::python) relation: &'static str,
    /// Whether the relation is oracle-eligible (exact/import/call/helper
    /// evidence rather than name similarity).
    pub(in crate::analysis::language::python) relation_uses_oracle: bool,
    /// Whether the relation is uncertain (`same_stem`, test-name
    /// similarity, fixture name) — the matcher's wrong-owner guard surface:
    /// an uncertain relation may belong to a different, similarly named
    /// owner and must never be read as a discriminating reach.
    pub(in crate::analysis::language::python) relation_uncertain: bool,
    pub(in crate::analysis::language::python) oracle_kind: OracleKind,
    pub(in crate::analysis::language::python) oracle_strength: OracleStrength,
    /// The strongest assertion text when the relation is oracle-eligible.
    pub(in crate::analysis::language::python) oracle_text: Option<String>,
    pub(in crate::analysis::language::python) parametrized: bool,
}

/// Typed limitations retained by the evidence producer (#3554).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) enum PythonRepoLimitation {
    /// A selected file could not be read or parsed: it leaves the analyzed
    /// denominator (`counts.failed`) and the run is partial. Parse
    /// timeouts will land here as typed rows once the parser substrate
    /// supports a per-file timeout; the current substrate has none
    /// (deferred — see the module docs).
    ParseFailure {
        /// Workspace-relative normalized path of the failed file.
        file: String,
        /// Producer-owned failure reason (`read_error: ...` or the
        /// snapshot's `source_fact_parse_error: ...` evidence).
        reason: String,
    },
    /// A behavior item hit a typed static limit: dynamic resolution
    /// (dynamic import/dispatch, metaprogramming, mocked modules) or an
    /// unsupported syntax shape. The item stays in the inventory with the
    /// limit attached; this row keeps the per-site identity so limitations
    /// can be enumerated without re-deriving them from items.
    StaticLimit {
        /// Workspace-relative normalized path of the site's file.
        file: String,
        /// Qualified owner name of the site.
        owner: String,
        /// 1-indexed source line of the site.
        line: usize,
        /// The shared typed static-limit kind.
        kind: StaticLimitKind,
    },
}

/// Build the native Python repo evidence for one selected input (#3554).
///
/// Deterministic: `build_repo_evidence` over identical workspace content
/// and identical inputs returns identical evidence and identical findings.
pub(in crate::analysis::language::python) fn build_repo_evidence(
    input: &PythonRepoInput,
    root: &Path,
) -> PythonRepoEvidence {
    let mut counts = input.counts;
    let mut files = Vec::new();
    let mut limitations = Vec::new();
    let mut owners = Vec::new();
    let mut findings = Vec::new();
    let mut value_origins = crate::value_origins::ValueOrigins::default();

    // No-subject and disabled runs analyze nothing: an honest zero with the
    // status reason, never fabricated limitations (#3554).
    if matches!(
        input.status,
        PythonRepoRunStatus::NoPythonSource | PythonRepoRunStatus::Disabled
    ) {
        return PythonRepoEvidence {
            value_origins,
            status: input.status.clone(),
            counts,
            working_set_limit: input.working_set_limit,
            recovery_routes: input.recovery_routes,
            test_framework: input.test_framework,
            files,
            owners,
            limitations,
            findings,
        };
    }

    let mut failed = 0usize;
    let mut analyzed = 0usize;
    let mut all_tests: Vec<PythonTest> = Vec::new();
    let mut oracle_sources = BTreeSet::new();
    let mut derived_bindings = BTreeMap::new();
    let mut test_sources = std::collections::HashMap::new();
    // Conftests with implicit setup, and every conftest actually read
    // (#6657): a chain conftest that was not read cannot be ruled out.
    let mut implicit_conftests: BTreeSet<PathBuf> = BTreeSet::new();
    let mut reach_conftests: BTreeSet<PathBuf> = BTreeSet::new();
    let mut read_conftests: BTreeSet<PathBuf> = BTreeSet::new();
    let mut substitution_by_file: std::collections::BTreeMap<
        PathBuf,
        super::super::fixture_substitution::SubstitutionScope,
    > = std::collections::BTreeMap::new();
    let mut module_attribute_writes: Vec<(
        PathBuf,
        Vec<super::super::module_constants::PythonModuleAttributeWrite>,
    )> = Vec::new();

    // Evidence sources first, so production items can relate against the
    // full test pool. Owners are intentionally NOT harvested from
    // test/helper files: they enter the evidence pool only, so a
    // production-looking `def` in a test file can never seed production
    // findings (#3554).
    for (role, selected) in [
        (PythonFileRole::PhysicalTest, &input.test_files),
        (PythonFileRole::InlineHelper, &input.helper_files),
    ] {
        for relative in selected {
            match load_facts_with_source(root, relative) {
                Ok((mut facts, source)) => {
                    if facts.tests.iter().any(|test| {
                        test.assertions.iter().any(|a| {
                            a.bare_bool_call.is_some() || a.known_equality_helper.is_some()
                        }) || super::super::derived_expectation::needs_owner_check(test)
                    }) {
                        oracle_sources.insert(relative.as_path());
                        if let Some(bindings) = facts.derived_bindings.take() {
                            derived_bindings.insert(relative.as_path(), bindings);
                        }
                    }
                    test_sources.insert(relative.clone(), source);
                    analyzed += 1;
                    if relative.file_name().and_then(|name| name.to_str()) == Some("conftest.py") {
                        read_conftests.insert(relative.clone());
                        if facts.conftest_implicit_setup {
                            implicit_conftests.insert(relative.clone());
                        }
                        if facts.conftest_declares_fixture_or_hook {
                            reach_conftests.insert(relative.clone());
                        }
                    }
                    substitution_by_file.insert(relative.clone(), facts.substitution_scope.clone());
                    files.push(PythonRepoFileRecord {
                        path: normalized_path(relative),
                        role: role.as_str(),
                        analyzed: true,
                        owner_count: 0,
                        test_count: facts.tests.len(),
                        behavior_item_count: 0,
                    });
                    module_attribute_writes
                        .push((relative.clone(), facts.module_attribute_writes.clone()));
                    all_tests.extend(facts.tests);
                }
                Err(reason) => {
                    failed += 1;
                    limitations.push(PythonRepoLimitation::ParseFailure {
                        file: normalized_path(relative),
                        reason,
                    });
                    files.push(PythonRepoFileRecord {
                        path: normalized_path(relative),
                        role: role.as_str(),
                        analyzed: false,
                        owner_count: 0,
                        test_count: 0,
                        behavior_item_count: 0,
                    });
                }
            }
        }
    }

    let unread_conftest = |conftest: &Path| {
        !read_conftests.contains(conftest)
            && crate::analysis::committed_source::is_file_at(&root.join(conftest))
    };
    super::super::fixture_substitution::apply_fixture_substitution(
        &mut all_tests,
        &substitution_by_file,
        unread_conftest,
    );
    super::super::fixtures::taint_admission_by_conftest(
        &mut all_tests,
        &implicit_conftests,
        unread_conftest,
    );
    super::super::fixtures::mark_implicit_reach_by_conftest(
        &mut all_tests,
        &reach_conftests,
        unread_conftest,
    );
    super::super::fixtures::taint_admission_by_conftest_declarations(
        &mut all_tests,
        &reach_conftests,
        unread_conftest,
    );
    super::super::fixtures::record_bare_sibling_imports(&mut all_tests, |path| {
        crate::analysis::disk_spelling::exists_exactly(&root.join(path))
    });
    // #20397 review: a module-level route client is kept only after the
    // fixture pass rules out a fixture that patches it. This pipeline attaches
    // no fixture definitions, so it reads no module-level client.
    for test in &mut all_tests {
        if !test.constant_rebinding.module_route_clients.is_empty() {
            test.constant_rebinding.module_route_clients = Default::default();
        }
    }
    super::super::module_constants::apply_foreign_module_attribute_writes(
        &mut all_tests,
        &module_attribute_writes,
    );
    super::super::collection_config::apply_collection_config(&mut all_tests, &test_sources, root);

    // Every selected non-test source file, for project-relative module names
    // (#13737). A capped or incompletely discovered run cannot rule out a
    // same-named module of another project, so it records none.
    let discovery_complete = input.counts.capped == 0
        && !matches!(
            &input.status,
            PythonRepoRunStatus::Capped
                | PythonRepoRunStatus::Partial {
                    reason: PartialRunReason::DiscoveryIncomplete { .. }
                }
        );
    let mut project_names = discovery_complete.then(|| {
        ProjectNameIndex::build(
            input.production_files.iter().chain(&input.ambiguous_files),
            |path| crate::analysis::committed_source::exists_at(&root.join(path)),
        )
    });

    // Production subjects: owners + behavior items, related against the
    // evidence pool built above. The public Finding projection is built in
    // the same pass so both views share one read+parse per file (PR C).
    // Package `__init__.py` module owners and sources, so owners re-exported
    // by their package (`import humanize` + `humanize.naturaldelta(`) relate
    // the same way diff mode relates them. Unreadable files are simply not
    // exporters here; the loop below still types their read failure.
    let package_inits: Vec<(PythonOwner, String)> = input
        .production_files
        .iter()
        .filter(|relative| {
            relative.file_name().and_then(|name| name.to_str()) == Some("__init__.py")
        })
        .filter_map(|relative| {
            let (facts, source) = load_facts_with_source(root, relative).ok()?;
            let module = facts
                .owners
                .into_iter()
                .find(PythonOwner::is_module_owner)?;
            Some((module, source))
        })
        .collect();
    let init_owners: Vec<PythonOwner> = package_inits
        .iter()
        .map(|(owner, _)| owner.clone())
        .collect();
    // The modules those initializers star-import, loaded for their top-level
    // definitions, so a name that two star sources both define fails closed
    // here as it does in diff mode (which reads the whole workspace).
    let star_sources: Vec<&str> = init_owners
        .iter()
        .flat_map(|owner| owner.imports.iter())
        .filter(|import| import.imported == "*")
        .map(|import| import.source_module.as_str())
        .collect();
    let star_source_paths: Vec<PathBuf> = input
        .production_files
        .iter()
        .filter(|relative| {
            // A nested project's initializer may name a star source by its
            // project-relative name (`from pkg.core import *`, #13737).
            let project_relative = project_names
                .as_ref()
                .map_or(&[][..], |index| index.project_names_of(relative));
            owner_module_paths(relative)
                .iter()
                .chain(project_relative)
                .any(|path| star_sources.contains(&path.as_str()))
        })
        .cloned()
        .collect();
    // A star source that fails to read or parse stays named (`known_files`
    // below), so its unknown bindings withhold a re-export it might replace.
    let star_sources_read = star_source_paths
        .iter()
        .filter_map(|relative| {
            load_facts_with_source(root, relative)
                .ok()
                .map(|(facts, source)| (relative.clone(), facts, source))
        })
        .collect::<Vec<_>>();
    // Their sources too: a star source that binds a re-exported name by an
    // import or assignment of its own is read from its body.
    let star_source_texts: Vec<(PathBuf, String)> = star_sources_read
        .iter()
        .map(|(relative, _, source)| (relative.clone(), source.clone()))
        .collect();
    let star_source_owners: Vec<PythonOwner> = star_sources_read
        .into_iter()
        .flat_map(|(_, facts, _)| facts.owners)
        .collect();

    // Every selected file, test and helper files included, for test-local
    // module shadows (#13706): `svc/a/tests/core.py` ahead on `sys.path`
    // shadows `from core import limit`. Unselected files cannot shadow what
    // they cannot be seen to, which only matters for a capped run, and that
    // run already records no project-relative names.
    let all_selected_files: Vec<PathBuf> = input
        .production_files
        .iter()
        .chain(&input.test_files)
        .chain(&input.helper_files)
        .chain(&input.ambiguous_files)
        .cloned()
        .collect();
    let shadow_index = TestLocalShadowIndex::build(all_selected_files.iter());
    // The two cross-file module-identity passes diff mode runs over the whole
    // workspace, built once here so a per-file read records the same facts:
    // src short names another source file also produces (#13745), and
    // same-named free functions in the modules tests import from (#8759).
    let src_module_index = SrcModuleIndex::build(
        input
            .production_files
            .iter()
            .chain(&input.ambiguous_files)
            .chain(&input.capped_source_paths),
    );
    let rival_index = rival_definition_index(
        root,
        &input.production_files,
        input.test_files.iter().chain(&input.helper_files),
        &all_tests,
    );

    let mut production = input.production_files.iter().map(|relative| {
        let prepared = load_facts_with_source(root, relative).and_then(|(mut facts, source)| {
            let context = super::super::PythonIdentityContext::new(&source)
                .ok_or_else(|| {
                    "Python source identity context could not be lexed; fix its syntax and re-run `ripr check`"
                        .to_string()
                })?;
            if representative_behavior_lines(&facts.facts)
                .iter()
                .any(|(line, text)| context.normalize(*line, text).is_none())
            {
                return Err(
                    "Python source identity context did not match a behavior fact".to_string(),
                );
            }
            apply_package_reexports_from(
                &mut facts.owners,
                &init_owners,
                &star_source_owners,
                |file| {
                    if file == relative.as_path() {
                        return Some(source.as_str());
                    }
                    package_inits
                        .iter()
                        .find(|(owner, _)| owner.file == file)
                        .map(|(_, init_source)| init_source.as_str())
                        .or_else(|| {
                            star_source_texts
                                .iter()
                                .find(|(star_file, _)| star_file == file)
                                .map(|(_, star_source)| star_source.as_str())
                        })
                },
                project_names.as_ref(),
                &star_source_paths,
            );
            src_module_index.apply(&mut facts.owners);
            // Project-relative names follow the re-export pass, as in diff
            // mode, so a nested project's package gets its own name too.
            if let Some(index) = project_names.as_mut() {
                apply_project_module_names_with(&mut facts.owners, index, |path| {
                    crate::analysis::committed_source::exists_at(&root.join(path))
                });
            }
            shadow_index.apply(&mut facts.owners);
            rival_index.apply(&mut facts.owners);
            // Class facts are file-local, so the single shared owner of
            // them runs here, before the owner inventory and finding
            // projection read them, exactly as diff mode orders it
            // (#13880).
            apply_class_facts(&mut facts.owners);
            Ok(ProductionFile { owners: facts.owners, behavior: facts.facts, source })
        });
        (relative, prepared)
    });

    // A call can have competing owners in different files. Settle it once against
    // the complete inventory and the same source bytes used to project the findings.
    // Without a candidate or with a known discovery gap, keep streaming per file.
    let mut staged = Vec::new();
    if !oracle_sources.is_empty()
        && discovery_complete
        && failed == 0
        && input.ambiguous_files.is_empty()
    {
        staged.extend(production.by_ref());
        if staged.iter().all(|(_, file)| file.is_ok()) {
            let files = staged
                .iter()
                .filter_map(|(path, file)| Some((path.as_path(), file.as_ref().ok()?)));
            let sources: BTreeMap<_, _> = files
                .clone()
                .map(|(path, file)| (path, file.source.as_str()))
                .collect();
            super::super::credit_extracted_oracles(
                root,
                &mut all_tests,
                files.flat_map(|(_, file)| &file.owners),
                |path| {
                    oracle_sources
                        .get(path)
                        .and_then(|path| test_sources.get(*path))
                        .map(String::as_str)
                        .or_else(|| sources.get(path).copied())
                },
                |path| derived_bindings.get(path),
            );
        }
    }

    for (relative, prepared) in staged.into_iter().chain(production) {
        match prepared {
            Ok(file) => {
                analyzed += 1;
                let owner_evidence = build_production_file_evidence(
                    relative,
                    &file,
                    &all_tests,
                    &mut limitations,
                    &mut findings,
                    &mut value_origins,
                );
                let behavior_item_count = owner_evidence
                    .iter()
                    .map(|owner| owner.behavior_items.len())
                    .sum();
                let owner_count = owner_evidence.len();
                files.push(PythonRepoFileRecord {
                    path: normalized_path(relative),
                    role: PythonFileRole::Production.as_str(),
                    analyzed: true,
                    owner_count,
                    test_count: 0,
                    behavior_item_count,
                });
                owners.extend(owner_evidence);
            }
            Err(reason) => {
                failed += 1;
                limitations.push(PythonRepoLimitation::ParseFailure {
                    file: normalized_path(relative),
                    reason,
                });
                files.push(PythonRepoFileRecord {
                    path: normalized_path(relative),
                    role: PythonFileRole::Production.as_str(),
                    analyzed: false,
                    owner_count: 0,
                    test_count: 0,
                    behavior_item_count: 0,
                });
            }
        }
    }

    // Ambiguous-role files are counted, never read: they stay visible as
    // unanalyzed input identity (#3554 PR A role contract).
    for relative in &input.ambiguous_files {
        files.push(PythonRepoFileRecord {
            path: normalized_path(relative),
            role: PythonFileRole::Unknown.as_str(),
            analyzed: false,
            owner_count: 0,
            test_count: 0,
            behavior_item_count: 0,
        });
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));

    counts.failed = failed;
    counts.analyzed = analyzed;

    // Post-analysis status. Discovery incompleteness dominates (the corpus
    // was never fully enumerated), and an existing cap stays the reported
    // structural fact — parse failures remain typed in `counts.failed` and
    // the limitation rows either way.
    let status = if matches!(
        &input.status,
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::DiscoveryIncomplete { .. }
        }
    ) || input.status == PythonRepoRunStatus::Capped
    {
        input.status.clone()
    } else if failed > 0 {
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::ParseFailures { failed },
        }
    } else if !input.ambiguous_files.is_empty() {
        PythonRepoRunStatus::Partial {
            reason: PartialRunReason::UnanalyzedAmbiguous {
                count: input.ambiguous_files.len(),
            },
        }
    } else {
        PythonRepoRunStatus::Complete
    };

    super::super::verify_interpreter::apply_at(root, &mut findings, &all_tests);
    PythonRepoEvidence {
        value_origins,
        status,
        counts,
        working_set_limit: input.working_set_limit,
        recovery_routes: input.recovery_routes,
        test_framework: input.test_framework,
        files,
        owners,
        limitations,
        findings,
    }
}

/// Typed partial-run disclosure for the pipeline's shared `LanguageRun`
/// channel (#3554, #2109).
///
/// `Some` exactly when the post-analysis status is capped or partial — the
/// same condition that refuses a full-denominator claim — so the pipeline
/// records a `Partial` language run that human/JSON output renders and
/// gates fail closed on. A `Complete` run and an honest zero
/// (`NoPythonSource`) disclose nothing: neither is a partial denominator.
pub(in crate::analysis::language::python) fn partial_disclosure(
    evidence: &PythonRepoEvidence,
) -> Option<String> {
    match &evidence.status {
        PythonRepoRunStatus::Complete
        | PythonRepoRunStatus::Selected
        | PythonRepoRunStatus::NoPythonSource
        | PythonRepoRunStatus::Disabled => None,
        PythonRepoRunStatus::Capped => {
            let routes = evidence
                .recovery_routes
                .iter()
                .map(|route| route.describe())
                .collect::<Vec<_>>()
                .join("; ");
            let recovery_suffix = if routes.is_empty() {
                String::new()
            } else {
                format!(" Recovery: {routes}")
            };
            Some(format!(
                "repo run capped: {} Python file(s) beyond the working-set limit of {}; findings cover the selected files only.{}",
                evidence.counts.capped, evidence.working_set_limit.limit, recovery_suffix
            ))
        }
        PythonRepoRunStatus::Partial { reason } => Some(match reason {
            PartialRunReason::ParseFailures { failed } => format!(
                "repo run partial: {failed} selected Python file(s) failed to read or parse and left the analyzed denominator"
            ),
            PartialRunReason::DiscoveryIncomplete { unreadable } => format!(
                "repo run partial: {unreadable} workspace subtree(s) could not be read, so discovery may have missed Python source"
            ),
            PartialRunReason::UnanalyzedAmbiguous { count } => format!(
                "repo run partial: {count} selected Python file(s) had an ambiguous role and were counted but never analyzed"
            ),
        }),
    }
}

/// The free-function definitions of every file a test imports a name from
/// (`from M import name`), for [`RivalDefinitionIndex::apply`]. A file named
/// like a test counts with the functions that do their own work (#20405).
/// Only such an import can bind a name to a rival module, so other files are
/// not needed. A file whose text never spells an imported name defines none
/// of them and is not parsed. An unreadable or unparsable file contributes no
/// rival, which can only withhold less credit, never add any.
fn rival_definition_index<'a>(
    root: &Path,
    production_files: &[PathBuf],
    test_files: impl Iterator<Item = &'a PathBuf>,
    tests: &[PythonTest],
) -> RivalDefinitionIndex {
    let mut names_by_module: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let imports = tests.iter().flat_map(|test| {
        test.imports
            .iter()
            .chain(test.fixture_defs.iter().flat_map(|def| def.imports.iter()))
    });
    for import in imports {
        if !import.source_module.is_empty() && import.imported != "*" {
            names_by_module
                .entry(import.source_module.as_str())
                .or_default()
                .insert(import.imported.as_str());
        }
    }
    // Every directory above a test, dotted: a test also imports a module by
    // the name it has below one of these (`charges` for
    // `projects/orders/charges.py`, #20822).
    let mut test_dirs: BTreeSet<String> = BTreeSet::new();
    for test in tests {
        let mut dir = test.file.parent();
        while let Some(current) = dir.filter(|dir| !dir.as_os_str().is_empty()) {
            if !test_dirs.insert(normalized_path(current).replace('/', ".")) {
                break;
            }
            dir = current.parent();
        }
    }
    let mut index = RivalDefinitionIndex::default();
    let files = production_files
        .iter()
        .map(|relative| (relative, false))
        .chain(test_files.map(|relative| (relative, true)));
    for (relative, named_like_test) in files {
        let paths = owner_module_paths(relative);
        let below_a_test_dir = paths.first().into_iter().flat_map(|full| {
            full.match_indices('.').filter_map(|(dot, _)| {
                let (dir, module) = (full.get(..dot)?, full.get(dot + 1..)?);
                test_dirs
                    .contains(dir.strip_suffix(".src").unwrap_or(dir))
                    .then_some(module)
            })
        });
        let names: BTreeSet<&str> = paths
            .iter()
            .map(String::as_str)
            .chain(below_a_test_dir)
            .filter_map(|path| names_by_module.get(path))
            .flatten()
            .copied()
            .collect();
        if names.is_empty() {
            continue;
        }
        let Ok(source) = crate::analysis::source_text::read_lf(&root.join(relative)) else {
            continue;
        };
        // A file that never spells an imported name cannot define it; any
        // spacing between `def` and the name is legal, so match the name alone.
        if !names.iter().any(|name| source.contains(name)) {
            continue;
        }
        let facts = extract_source_facts(relative, &source);
        if source_facts_parse_error(&facts).is_none() {
            if !named_like_test {
                index.extend(facts.owners.iter());
            } else if let Some(file) = FileDefinitions::read(relative, &source) {
                index.extend(facts.owners.iter().filter(|owner| {
                    names.contains(owner.name.as_str()) && file.stands_alone(&owner.name)
                }));
            }
        }
    }
    index
}

/// Read a selected file once and parse it once via the shared facts
/// producer. A read or parse failure becomes the typed limitation reason.
fn load_facts_with_source(
    root: &Path,
    relative: &Path,
) -> Result<(PythonSourceFacts, String), String> {
    let absolute = root.join(relative);
    let source = crate::analysis::source_text::read_lf(&absolute)
        .map_err(|err| format!("read_error: {err}"))?;
    let facts = extract_source_facts(relative, &source);
    debug_assert!(source_fact_snapshot_observation(&facts) > 0);
    match source_facts_parse_error(&facts) {
        Some(limitation) => Err(limitation.evidence.clone()),
        None => Ok((facts, source)),
    }
}

/// The source snapshot and extracted facts used by both the oracle and the finding projection.
struct ProductionFile {
    owners: Vec<PythonOwner>,
    behavior: Vec<PythonSourceFact>,
    source: String,
}

/// Build owner evidence for one successfully parsed production file:
/// behavior items grouped per owner via the shared line-to-owner mapping,
/// with relations matched once per owner against the evidence pool.
///
/// The public `Finding`s are built in the same pass by
/// [`classify_change_with_value_origins`] — the same classifier diff mode runs on
/// a changed line — so repo-mode findings are shape-identical to diff-mode
/// findings (#3554 PR C). `old_line_text` is `None` (repo mode has no diff
/// side); the classifier's currentness derivation then records
/// `CandidateCurrent`, matching repo mode's live-tree seeding (#3280).
fn build_production_file_evidence(
    relative: &Path,
    file: &ProductionFile,
    all_tests: &[PythonTest],
    limitations: &mut Vec<PythonRepoLimitation>,
    findings: &mut Vec<Finding>,
    value_origins: &mut crate::value_origins::ValueOrigins,
) -> Vec<PythonRepoOwnerEvidence> {
    let file_owners = &file.owners;
    let source = file.source.as_str();
    let identity_context = super::super::PythonIdentityContext::new(source);
    let mut items_per_owner: Vec<Vec<PythonRepoBehaviorItem>> = vec![Vec::new(); file_owners.len()];
    // Relations are matched once per owner (facts built once), then reused
    // by every behavior item of that owner.
    let owner_relations: Vec<(
        Vec<PythonRelatedCandidate<'_>>,
        Vec<RelatedTest>,
        Vec<String>,
    )> = file_owners
        .iter()
        .map(|owner| {
            (
                related_test_candidates(owner, all_tests),
                // The owner inventory has no changed line, so its rows keep
                // the strongest assertion overall; each behavior item below
                // re-projects the rows for its own line's family (#5572).
                // An owner's `related_tests` can therefore name a different
                // assertion than one of its behavior items: the inventory is
                // one row per test for every line of the owner, and no single
                // family describes them all.
                find_related_tests(owner, all_tests, None),
                super::super::sink_alignment::owner_global_names(source, owner),
            )
        })
        .collect();

    let file_start = findings.len();
    for (line, text) in representative_behavior_lines(&file.behavior) {
        let Some(owner) = owner_for_changed_line(relative, line, file_owners) else {
            continue;
        };
        let Some(index) = file_owners
            .iter()
            .position(|candidate| std::ptr::eq(candidate, owner))
        else {
            continue;
        };
        let behavior_ctx = BehaviorItemContext {
            owner_source: source,
            owner_bundle: &owner_relations[index],
            owners: file_owners,
        };
        let item = build_behavior_item(relative, owner, line, &text, all_tests, &behavior_ctx);
        if let Some(kind) = item.static_limit {
            limitations.push(PythonRepoLimitation::StaticLimit {
                file: normalized_path(relative),
                owner: owner.qualified_name.clone(),
                line,
                kind,
            });
        }
        items_per_owner[index].push(item);
        let mut finding_origins = crate::value_origins::ValueOrigins::default();
        if let Some(mut finding) = classify_change_with_value_origins(
            relative,
            line,
            &text,
            None,
            file_owners,
            all_tests,
            PythonNoBehaviorContext::default(),
            // Repo mode discards the file source after parsing; without it
            // the guarded-arm gate (#7392) stays off, matching diff mode
            // before this fix and keeping repo verdicts unchanged.
            None,
            &mut finding_origins,
            None,
        ) {
            let original_probe = finding.probe.clone();
            if let Some(normalized) = identity_context
                .as_ref()
                .and_then(|context| context.normalize(line, &text))
            {
                super::super::reidentify_python_finding(&mut finding, &normalized);
            }
            finding_origins.rebind_probe(&original_probe, &finding.probe);
            value_origins.extend(finding_origins);
            // Scope stamp (#5531): consumers holding only a `Finding` look the
            // capability cell up from this, so repo-mode evidence can never
            // borrow the diff-mode repair-routing cell.
            finding.mark_repo_scoped();
            super::super::publish_production_finding(findings, finding);
        }
    }

    super::super::classify::number_colliding_candidates(
        &mut findings[file_start..],
        value_origins,
        identity_context.as_ref(),
    );
    file_owners
        .iter()
        .enumerate()
        .map(|(index, owner)| {
            let (candidates, related, _) = &owner_relations[index];
            let mut behavior_items = std::mem::take(&mut items_per_owner[index]);
            behavior_items.sort_by_key(|item| item.line);
            let related_tests = candidates
                .iter()
                .zip(related.iter())
                .map(|(candidate, related)| PythonRepoRelatedTestEvidence {
                    test_name: candidate.test.name.clone(),
                    test_file: normalized_path(&candidate.test.file),
                    test_line: candidate.test.line,
                    relation: candidate.relation.as_str(),
                    relation_uses_oracle: candidate.relation.uses_oracle(),
                    relation_uncertain: candidate.relation.is_uncertain(),
                    oracle_kind: related.oracle_kind.clone(),
                    oracle_strength: related.oracle_strength.clone(),
                    oracle_text: related.oracle.clone(),
                    parametrized: candidate.test.parametrized,
                })
                .collect();
            PythonRepoOwnerEvidence {
                file: normalized_path(relative),
                owner: owner.qualified_name.clone(),
                owner_kind: owner.kind_label(),
                symbol: owner.symbol_id().0,
                behavior_items,
                related_tests,
            }
        })
        .collect()
}

/// Per-owner inputs shared by every behavior item on one production file.
struct BehaviorItemContext<'a> {
    owner_source: &'a str,
    owner_bundle: &'a (
        Vec<PythonRelatedCandidate<'a>>,
        Vec<RelatedTest>,
        Vec<String>,
    ),
    owners: &'a [PythonOwner],
}

/// Build one behavior item from the shared authorities: probe shape, gap
/// identity, sink alignment, static limit, and strongest related oracle.
fn build_behavior_item(
    relative: &Path,
    owner: &PythonOwner,
    line: usize,
    text: &str,
    all_tests: &[PythonTest],
    ctx: &BehaviorItemContext<'_>,
) -> PythonRepoBehaviorItem {
    let (candidates, _, module_globals) = ctx.owner_bundle;
    let (family, delta) = classify_probe_shape(text);
    // Same family-selected assertion identity the classifier uses for this
    // line (#5572); repo mode has no old line.
    let focus = PythonAssertionFocus::for_change(family.clone(), text, None);
    let related = related_tests_for_candidates(candidates, Some(&focus));
    let related = related.as_slice();
    let result_selectors = super::super::method_result_local::changed_result_selectors(
        Some(ctx.owner_source),
        owner,
        line,
        text,
        None,
    );
    let feeds_return = matches!(
        owner.owner_kind,
        Some(crate::domain::OwnerKind::Method | crate::domain::OwnerKind::ClassMethod)
    ) && matches!(family, crate::domain::ProbeFamily::Predicate)
        && super::super::owner_method_result::changed_line_feeds_return(
            ctx.owner_source,
            owner,
            line,
        );
    let alignment = classify_sink_alignment_with_old(
        owner,
        text,
        None,
        related,
        all_tests,
        Default::default(),
        super::super::sink_alignment::AlignmentSite {
            literal_pair: None,
            result_selectors: result_selectors.as_deref(),
            other_member: None,
            // Repo mode has no old line, so no `is None` pin can be shown to
            // discriminate an edit; fail closed (#18100 J2).
            none_pins: None,
            module_globals: module_globals.as_slice(),
            feeds_return,
            unreturned_field_store: false,
            self_returned_fields: &[],
            owner_source: Some(ctx.owner_source),
            fields_apart: None,
            owner_call: None,
            unread_store: false,
            unread_members: &[],
        },
    );
    // The same credited test the finding classifier sees, so a live reader
    // beside a rebinding test is not limited here while its finding is
    // exposed (#10354).
    let static_limit = static_limit_for_focused_change(
        text,
        None,
        None,
        &focus,
        owner,
        super::super::approx_band::PythonBandSource::default(),
        candidates,
    )
    .or_else(|| {
        module_object_rebind_limit(
            text,
            None,
            owner,
            candidates,
            alignment.credited.as_ref().filter(|_| alignment.observes()),
        )
    })
    .or_else(|| implicit_dunder_dispatch_limit(owner, all_tests, candidates))
    .or_else(|| {
        super::super::static_limits::module_helper_dunder_caller_dispatch_limit(
            owner, ctx.owners, all_tests, candidates,
        )
    })
    .map(|limit| limit.kind);
    let canonical_gap = static_limit
        .is_none()
        .then(|| canonical_python_gap_for(relative, owner, &family, text));
    let strongest = related
        .iter()
        .max_by_key(|test| test.oracle_strength.rank())
        .cloned();
    let (strongest_oracle_kind, strongest_oracle_strength) = strongest
        .map(|test| (test.oracle_kind, test.oracle_strength))
        .unwrap_or((OracleKind::Unknown, OracleStrength::Unknown));
    PythonRepoBehaviorItem {
        line,
        family,
        delta,
        discriminator: text.to_string(),
        canonical_gap,
        strongest_oracle_kind,
        strongest_oracle_strength,
        has_oracle_eligible_relation: candidates
            .iter()
            .any(|candidate| candidate.relation.uses_oracle()),
        oracle_alignment: alignment.oracle_alignment,
        alignment_reason: alignment.alignment_reason,
        changed_sink: alignment.changed_sink,
        observed_sink: alignment.observed_sink,
        static_limit,
    }
}

/// Reduce one file's source facts to one representative behavior fact per
/// source line, in ascending line order.
///
/// Only behavior-bearing fact kinds are eligible — structural kinds
/// (module/class/function/method/decorator/parameter) and string literals
/// (docstrings) classify no runtime behavior. Per line the representative
/// is the largest-span fact (the outermost statement), with the derived
/// fact-kind order and then the start byte as deterministic tie-breakers.
fn representative_behavior_lines(facts: &[PythonSourceFact]) -> Vec<(usize, String)> {
    let mut per_line: BTreeMap<usize, &PythonSourceFact> = BTreeMap::new();
    for fact in facts {
        if !is_behavior_fact_kind(fact.kind) {
            continue;
        }
        let candidate_key = representative_key(fact);
        match per_line.get(&fact.start_line) {
            Some(current) if representative_key(current) >= candidate_key => {}
            _ => {
                per_line.insert(fact.start_line, fact);
            }
        }
    }
    per_line
        .into_values()
        .map(|fact| (fact.start_line, fact.text.clone()))
        .collect()
}

/// Statement kinds that carry runtime behavior for probe-shape
/// classification.
fn is_behavior_fact_kind(kind: PythonSourceFactKind) -> bool {
    matches!(
        kind,
        PythonSourceFactKind::Return
            | PythonSourceFactKind::Raise
            | PythonSourceFactKind::Predicate
            | PythonSourceFactKind::Comparison
            | PythonSourceFactKind::BooleanExpression
            | PythonSourceFactKind::Call
            | PythonSourceFactKind::Assignment
            | PythonSourceFactKind::AttributeWrite
            | PythonSourceFactKind::DictLiteral
            | PythonSourceFactKind::ListLiteral
            | PythonSourceFactKind::SetLiteral
            | PythonSourceFactKind::PrintCall
            | PythonSourceFactKind::LogCall
    )
}

/// Deterministic representative ranking: largest span first (outermost
/// statement wins), then the smallest fact-kind ordinal (statement kinds
/// before their nested expression kinds), then the largest start byte.
fn representative_key(
    fact: &PythonSourceFact,
) -> (usize, std::cmp::Reverse<PythonSourceFactKind>, usize) {
    (
        fact.end_byte.saturating_sub(fact.start_byte),
        std::cmp::Reverse(fact.kind),
        fact.start_byte,
    )
}

#[cfg(test)]
mod tests;
