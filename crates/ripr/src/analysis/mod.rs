pub(crate) use ripr_contract::analysis::cancellation;
mod body_memo;
pub(crate) mod canonical_gap;
#[cfg(test)]
mod classification_properties;
mod classifier;
mod classify;
pub(crate) mod committed_source;
pub(crate) mod confined_path;
pub(crate) mod consumed_source;
pub(crate) mod diagnostic_origin;
mod diff;
mod diff_scope_filter;
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
pub(crate) mod disk_spelling;
mod executable_tests;
mod extract;
mod facts;
pub(crate) use classify::HELPER_VALUE_REACH_ONLY;
pub(crate) use classify::compares_value_with_its_own_copy;
pub(crate) use classify::{MovedLimitValues, moved_limit_values};
#[cfg(all(test, feature = "lang-rust"))]
pub(crate) use facts::index_build_probe;
pub(crate) use facts::{rust_source_raw_offset, rust_source_text};
mod generated_rust_corpus;
mod generator_header;
// Raw `go list` record decoding. Crate-internal: no command reaches it yet,
// and it is not part of the published library surface.
pub(crate) mod go_list;
pub(crate) use generated_rust_corpus::{
    absent_changed_rust_file_limitations, generated_rust_recovery,
};
pub(crate) mod harness_projection;
mod import_redirect;
mod input_facts;
#[cfg(test)]
pub(crate) use input_facts::PublishedInputFacts;
pub(crate) use input_facts::{
    CapturedInputFacts, InputFactsSlot, InputSource,
    publish_input_source as publish_input_source_fact,
    publish_loaded_diff as publish_loaded_input_facts,
    publish_scoped_intake as publish_scoped_intake_facts, published as published_input_facts,
    with_input_facts_capture,
};
// Syntax-first Go package ownership from a selected snapshot. Crate-internal:
// no command reaches it yet, and it is not part of the published library surface.
pub(crate) mod go_package;
pub(crate) mod language;
pub(crate) mod language_outcome;
mod linguist_attributes;
pub(crate) use linguist_attributes::{partition_linguist_marked, with_attributes_from_head};
mod name_letter;
pub(crate) mod new_test_target;
pub(crate) mod owner_opt_out;
pub(crate) use ripr_contract::analysis::path_glob;
mod pipeline;
pub(crate) use name_letter::{folds_to_itself, is_name_byte_at, is_name_letter, starts_value_name};
pub(crate) mod python_env;
pub(crate) use extract::{mask_comments_and_strings, rust_identity_spans};
// Source-role recognition stays with the cfg-predicate authority (#3530/#3534);
// consumers outside `analysis` ask it instead of matching attribute text.
pub(crate) use facts::cfg_predicates::{attribute_is_plain_test_gate, outer_attribute_end};
// #16977: the MCP empty-scope hint names a deletion-only diff through the
// same wording owner as the stderr disclosure.
pub(crate) use diff_intake_disclosure::{
    deleted_files_scope_fact, deleted_non_source_scope_fact, deleted_source_names,
    deletion_only_scope_sentence, deletion_only_scope_sentence_for,
};
// A long-lived server keeps unchanged files' parse facts in memory across
// refreshes; one-shot commands leave this off.
pub(crate) use facts::enable_process_fact_memo;
pub(crate) use pipeline::is_excluded_from_diff_and_workspace_index;
pub(crate) use pipeline::is_rust_excluded_by_config_detail;
pub(crate) use pipeline::{
    DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
    diff_changed_python_line_limit, diff_changed_typescript_line_limit,
};
pub(crate) use pipeline::{
    GitRangeScope, capture_disclosures, emit_disclosure, with_git_range_input,
};
pub(crate) use pipeline::{names_parsed_file_limitation, unsupported_diff_outcomes};
pub(crate) use syntax::enable_process_assertion_readings;
pub(crate) use syntax::rust_source_has_syntax_error;
mod diff_intake_disclosure;
pub(crate) mod evidence_only;
/// Honest seam-count reports for repo-scope inventory progress (#8643).
/// Installed by the app progress owner for the duration of one walk; the
/// evidence pass reports `processed`/`total` here instead of inventing a
/// second stage vocabulary.
pub(crate) mod inventory_progress;
/// Producer-owned `status=` vocabulary for selected latency-trace phases (#17186).
pub(crate) mod latency_phase_status;
mod probe_read_trace;
mod probes;
mod process_text_memo;
pub(crate) use process_text_memo::enable_process_text_memos;
pub(crate) use syntax::run_memo::keep_pure_products_between_runs as keep_pure_run_products_between_runs;
pub(crate) mod repair_route;
/// Process CPU time and peak resident memory observability (#5213). One
/// owner for the whole `RIPR_REPO_EXPOSURE_LATENCY_TRACE` family: the
/// wall-clock phase line and the end-of-run resource-cost receipt both live
/// here, so a new phase cannot invent a parallel spelling.
pub(crate) mod resource_cost;
mod rust_index;
pub(crate) mod rust_snapshot_files;
pub(crate) mod scip;
pub(crate) mod seam_cache;
mod seam_classification;
mod seam_inventory;
pub(crate) mod seams;
mod sort;
#[cfg(test)]
mod source_role_corpus;
/// Diff-scoped Rust workspace discovery/index progress and boundaries (#21570).
pub(crate) mod workspace_prep_progress;
pub(crate) use ripr_contract::analysis::source_text;
pub(crate) mod stale_raised_type_pin;
mod submodule_worktree_note;
pub(crate) mod summary;
mod sync_memo;
mod syntax;
mod test_changes;
mod trybuild_fixtures;
pub(crate) mod verus;
/// Process-wide real-parse counts behind the same opt-in trace (#17484), so a
/// per-change test can budget parse work without judging wall time.
pub(crate) use ripr_contract::analysis::work_counts;
pub(crate) use test_changes::{DiffTestChanges, WeakenedTest, diff_test_changes};
pub(crate) mod test_grip_evidence;
pub(crate) mod test_stub;
mod value_resolution;
pub(crate) mod verification_plan;
mod witness;
mod workspace;

pub(crate) use diff::root_is_outside_git;
pub(crate) use diff::{
    ParsedDiff, is_ripr_artifact_path_under, parse_unified_diff_bounded_with_metadata_core,
    parse_unified_diff_with_metadata,
};
pub(crate) use diff_scope_filter::DiffIntake;
pub use diff_scope_filter::DiffScopeFilter;

pub(crate) use diff::LoadedDiff;
pub(crate) use diff::WORKING_TREE_PROBE_DEADLINE;
#[cfg(test)]
pub(crate) use diff::bare_repository_message;
/// Shared pinned PR-evidence diff assembly (#3930, #4004): the one named
/// owner for packet diff presentation, consumed by the product route and the
/// xtask route alike. Neither route may rebuild its argv inline.
pub use diff::load_pr_evidence_diff_range;
pub(crate) use diff::no_work_tree_message;
// The `ci-packet` capture through the same assembly (#9365).
pub(crate) use diff::editor_root_remedies;
pub(crate) use diff::load_ci_packet_diff_bytes;
#[cfg(test)]
pub(crate) use diff::not_a_work_tree_message;
/// Shared NUL-delimited Git path-record authority (#4006), consumed by the
/// product and xtask routes alike.
pub use diff::records::{
    PathRecordError, StatusRecord, parse_git_path_records, parse_git_status_records,
};
pub(crate) use diff::rust_gap_qualified_owner_still_in_file_source;
pub(crate) use diff::{
    AnalyzedRevisions, ChangedFile, HeadRefState, NoDefaultBaseStep, WorktreeCommitMatch,
    another_base_candidate, artifact_root_gitignore_entry, artifact_root_pathspec,
    base_is_checked_out_head, base_is_checked_out_head_with_parent,
    default_base_unresolved_message, doctor_base_history, git_operation_advisory,
    git_operation_step, is_shallow_repository, load_diff, load_diff_core,
    load_diff_range_with_deadline_and_git_stdout_limit_core, load_diff_with_effective_base_core,
    load_worktree_diff, load_worktree_diff_with_effective_base_core, names_shallow_no_merge_base,
    no_default_base_step, no_merge_base_diagnosis, origin_lacks_head_pointer, parse_unified_diff,
    probe_head_ref_state, probe_working_tree_tracked_changes_within, resolve_base_commit,
    resolve_effective_base, resolve_effective_base_core, ripr_artifact_roots,
    untrack_artifacts_command, working_tree_has_tracked_changes,
    working_tree_has_uncommitted_changes, worktree_tracked_content_matches_commit,
};
pub(crate) use diff::{editor_next_step_for_unresolved_base, editor_next_step_outside_git};
/// Shared RIPR-SPEC-0084 default-base authority and pinned analysis-range
/// diff assembly (#4003): the one named owner for badge input base/diff,
/// consumed by the analysis route and the xtask badge route alike. Neither
/// route may hardcode a base ref or rebuild the diff argv inline.
pub use diff::{load_diff_range, resolve_default_base_commit};
pub(crate) use facts::attributes_define_test;
pub(crate) use facts::cfg_predicates;
pub(crate) use facts::validated_file_wide_harness_targets;
pub(crate) use generated_rust_corpus::{CorpusPayloadSize, analyzable_corpus_payload_size};
#[cfg(all(test, feature = "lang-perl"))]
pub(crate) use language::{
    EXACT_RETURN_PACKET, only_finding, perl_direct_and_advisory_finding, perl_miss_matrix_findings,
    with_concrete_discriminator,
};
pub(crate) use language::{
    JAVASCRIPT_SOURCE_EXTENSIONS, TYPESCRIPT_SOURCE_EXTENSIONS, TsJsSourceKind,
    is_generated_rust_file_with_patterns, is_ts_js_source_extension, route, ts_js_source_kind,
};
pub use language::{
    OverLimitFile, PARTIAL_DIFF_LANGUAGE_TIER_VERSION, PARTIAL_DIFF_SELECTION_VERSION,
    PartialDiffScope, PartialDiffStopReason,
};
#[cfg(all(test, feature = "lang-python"))]
pub(crate) use language::{
    python_direct_and_advisory_finding, python_miss_matrix_findings,
    python_module_fstring_reader_finding, python_module_reader_assertion_parses,
    python_module_string_reader_finding, python_module_value_without_import_identity,
};
#[cfg(any(feature = "lang-python", feature = "lang-perl"))]
pub(crate) use probes::escape_id_path;
#[cfg(feature = "lang-typescript")]
pub(crate) use probes::normalize_expression;
pub(crate) use probes::{before_is_whole_line_over_condition, old_condition_of_whole_line};
pub(crate) use probes::{
    escape_id_controls, fingerprint_probe_id, legacy_whole_line_diff_probe_id,
    normalize_rust_expression, sanitize_path,
};
pub(crate) use rust_index::{DeclinedRustFile, IndexDisclosureRun, RustIndex};
#[cfg(test)]
pub(crate) use rust_index::{FileFacts, RaRustSyntaxAdapter, RustSyntaxAdapter};
/// Parser-backed related-test retention fixture for consumer tests (#9175);
/// a narrow cfg(test) entry so output tests need no analysis internals.
#[cfg(test)]
pub(crate) fn retention_fixture_finding(
    docs: usize,
    demoted_call: &str,
    demoted_asserts: usize,
) -> crate::domain::Finding {
    classifier::tests::retention_finding(docs, demoted_call, demoted_asserts)
}
pub(crate) use probes::function_tail::realigned_in_tree as realign_function_ends_in_tree;
pub(crate) use rust_index::SecondaryPassGuard;
pub use seam_cache::cache_layer_names;
pub(crate) use seam_classification::ClassifiedSeam;
#[cfg(test)]
pub(crate) use seam_classification::SeamGripClassCounts;
#[cfg(test)]
pub(crate) use seam_classification::classify_seam;
#[cfg(test)]
pub(crate) use seam_inventory::apply_pilot_seam_budget_inner;
#[cfg(test)]
pub(crate) use seam_inventory::evaluation_probe;
pub(crate) use seam_inventory::file_fact_store_failure_rows;
#[cfg(test)]
pub(crate) use seam_inventory::hold_seam_limit_mutators;
#[cfg(test)]
pub(crate) use seam_inventory::inventory_seams_from_index;
pub(crate) use seam_inventory::layout_role_context;
pub(crate) use seam_inventory::{
    ClassifiedChangeReport, ClassifiedSeamsReport, DEFAULT_REPO_EXPOSURE_SEAM_LIMIT,
    DiffScopedCacheStatsAttribution, FileSeamIndex, PilotCanonicalSnapshotSeamLimits,
    PilotInventoryDefault, PreparedDiffScopedClassifiedWorkspace,
    PreparedDiffScopedEvaluationInput, REPAIR_SEAM_CEILING, REPO_EXPOSURE_SEAM_LIMIT_ENV,
    ScopedClassifiedSeamInventory, ScopedEvidenceConsumer, SeamLimitInfo, SeamLimitSource,
    SecondStageScope, TargetedTestInventoryError, announce_seam_facts_cache_misses,
    apply_pilot_seam_budget, classify_seams_in_file_with_shared_index_where,
    classify_seams_in_files_at_with_config, diff_only_rust_files,
    evaluate_diff_scoped_classified_seams_from_prepared,
    inventory_changed_test_classified_seams_at_with_config_node,
    inventory_classified_seams_at_with_config, inventory_classified_seams_report_at_with_config,
    inventory_diff_scoped_bound_seams_at_with_config,
    inventory_diff_scoped_classified_seams_at_with_config,
    inventory_diff_scoped_seam_at_with_config, inventory_diff_scoped_streamed_seams_at_with_config,
    inventory_diff_scoped_streamed_seams_with_optional_prepared,
    inventory_file_guidance_at_with_config, inventory_pilot_seams_report_at_with_config,
    inventory_repair_scoped_seams_report, inventory_repair_seams_report,
    inventory_seams_at_with_config, inventory_stub_choices, locate_seam_file_at_with_config,
    prepare_diff_scoped_classified_workspace, probe_family_for_seam_kind, repair_widens_cut,
    repo_exposure_seam_limit, scoped_file_seams, seam_kind_for_probe_family,
    untracked_diff_only_rust_files, with_shared_complete_preparation,
    workspace_cache_key_and_production_files_at_with_config, workspace_cache_key_at_with_config,
};
pub(crate) use seam_inventory::{PILOT_PACKET_BUDGET_ENV, pilot_packet_budget};
#[cfg(test)]
pub(crate) use seam_inventory::{
    SEAM_FILE_LOCATIONS, WORKSPACE_CLASSIFIED_INVENTORIES, WORKSPACE_SEAMS_CLASSIFIED,
};
pub(crate) use seam_inventory::{file_fact_cache_receipt, file_fact_store_failure_summary};
pub(crate) use seams::{RepoSeam, RequiredDiscriminator, match_arm_seam_result};
pub(crate) use syntax::fn_signature::{
    owner_call_shape_at_line, owner_fn_line_span, rust_source_parses_cleanly,
    syntax_node_texts_near_line,
};
pub(crate) use syntax::governed_cfg_test_modules;
pub(crate) use syntax::{line_is_help_text, parse_clean_source_file, share_parses};
#[cfg(test)]
pub(crate) use test_grip_evidence::EVIDENCE_SEAMS_EVALUATED;

pub(crate) use executable_tests::{
    executable_test_function_bodies, executable_test_function_names,
};
pub(crate) use test_grip_evidence::ChangedLineReading;
pub(crate) use workspace::DiffOnlySource;
pub(crate) use workspace::PathDependencyAdjacency;
pub(crate) use workspace::SourceRoleContext;
pub(crate) use workspace::apply_module_graph_evidence;
pub(crate) use workspace::changed_source_files_absent_from_worktree;
pub(crate) use workspace::classify_with;
pub(crate) use workspace::context_for_files;
pub(crate) use workspace::declared_crate_root_paths_from_manifest;
pub(crate) use workspace::enclosing_workspace;
pub(crate) use workspace::is_declared_cargo_test_surface;
pub(crate) use workspace::is_regular_source_below_root;
pub(crate) use workspace::is_test_surface;
pub(crate) use workspace::is_test_surface_path;
pub(crate) use workspace::path_enters_ignored_dir;
#[cfg(test)]
pub(crate) use workspace::resolve_workspace_root;
pub(crate) use workspace::seeds_diff_probes;
pub(crate) use workspace::seeds_repo_seams;
pub(crate) use workspace::{ImplicitRootReason, resolve_project_root};
pub(crate) use workspace::{UnlinkedPythonTests, discover_python_test_files};
pub(crate) use workspace::{enclosing_cargo_package_above, owning_manifest_dir};
pub(crate) use workspace::{normalize_path, package_root, reverse_dependent_scope_expansion};

/// Re-export workspace discovery helpers for the output layer so it can
/// detect TS-predominant workspaces without importing through analysis::workspace
/// directly. These are thin shims that forward to the inner workspace module.
pub(crate) fn workspace_preview_language_files(
    root: &Path,
) -> Vec<(language::LanguageId, PathBuf)> {
    workspace::discover_preview_language_files(root)
}

/// Whether `path` is Python, TypeScript or JavaScript code, not a test, in an
/// enabled language.
pub(crate) fn is_enabled_preview_code(
    path: &Path,
    languages: &crate::config::LanguagesConfig,
) -> bool {
    languages.enabled.iter().any(|&language| {
        !matches!(
            language,
            language::LanguageId::Rust | language::LanguageId::Perl
        ) && language.is_available()
            && pipeline::language_admits_changed_path(path, language, languages)
            && !language::is_test_support_path(path, language)
    })
}

/// Budgeted [`workspace_preview_language_files`] that also skips hidden,
/// dependency and build-output directories.
pub(crate) fn workspace_preview_language_files_bounded(
    root: &Path,
    max_entries: usize,
) -> Vec<(language::LanguageId, PathBuf)> {
    workspace::discover_preview_language_files_bounded(root, max_entries)
}

/// Source files in languages no ripr adapter reads, counted per language
/// name in stable name order; see `workspace::discover_unanalyzed_source_files_bounded`.
pub(crate) fn workspace_unanalyzed_source_languages(root: &Path) -> Vec<(&'static str, usize)> {
    workspace_unanalyzed_source_languages_bounded(root, usize::MAX).0
}

/// Bounded form of [`workspace_unanalyzed_source_languages`]: the second
/// value reports whether the walk stopped at `max_entries`, so a caller
/// (doctor) can disclose lower-bound counts (#16387).
pub(crate) fn workspace_unanalyzed_source_languages_bounded(
    root: &Path,
    max_entries: usize,
) -> (Vec<(&'static str, usize)>, bool) {
    let mut counts = std::collections::BTreeMap::<&'static str, usize>::new();
    let (files, partial) = workspace::discover_unanalyzed_source_files_bounded(root, max_entries);
    for (language, _) in files {
        *counts.entry(language).or_default() += 1;
    }
    (counts.into_iter().collect(), partial)
}

/// Whether the root holds any regular source file ripr reads, routes to a
/// preview adapter or names as an unanalyzed language, in one short-circuiting
/// walk; see `workspace::has_inspectable_source_file`.
pub(crate) fn workspace_has_inspectable_source(root: &Path) -> bool {
    workspace::has_inspectable_source_file(root)
}

/// Whether the root is not a workspace ripr can inspect: no `Cargo.toml` and
/// no source file in any language ripr reads. The single owner of this verdict
/// (#11395): `ripr pilot` refuses on it and `ripr status` withholds the pilot
/// command on it, so the two cannot disagree.
pub(crate) fn root_has_no_inspectable_workspace(root: &Path) -> bool {
    !(root.join("Cargo.toml").is_file() || workspace_has_inspectable_source(root))
}

/// Re-export workspace Rust file discovery for the output layer so it can
/// check whether a workspace has any Rust source.
///
/// An unreadable subdirectory or file is skipped, not turned into an empty
/// set: use [`workspace_has_rust_source`] for a "no Rust here" verdict.
pub(crate) fn workspace_rust_files(root: &Path) -> Vec<PathBuf> {
    workspace::discover_readable_rust_files(root, &Default::default())
        .map(|(files, _)| files)
        .unwrap_or_default()
}

/// Whether the root holds any Rust source, counting a path the walk could not
/// read: an unreadable directory may hold Rust, so it never reads as "no Rust
/// files" (an unreadable root still does, as before).
pub(crate) fn workspace_has_rust_source(root: &Path) -> bool {
    workspace::discover_readable_rust_files(root, &Default::default())
        .is_ok_and(|(files, unreadable)| !files.is_empty() || !unreadable.is_empty())
}

/// The Cargo project to name instead of `root` when `root` holds Rust sources
/// inside a package but declares no manifest (#20825). Python and
/// TypeScript subdirectories are analyzable where they are.
pub(crate) fn rust_subdirectory_of_cargo_package(
    root: &Path,
) -> Option<workspace::EnclosingCargoPackage> {
    workspace::enclosing_cargo_package(root).filter(|_| workspace_has_rust_source(root))
}

/// Why a ledger-supplied rerun anchor is not strictly root-relative, or `None`
/// when it is safe to join onto the workspace root.
///
/// This exists as a named predicate rather than an inline condition so each
/// rejection branch can be asserted independently. That matters here because
/// `is_absolute()` is platform-dependent: on Windows a path needs a drive or UNC
/// prefix to be absolute, so a Unix-style `/etc/hostname` reports
/// `is_absolute() == false` and would otherwise be joined to the root as
/// `<drive-of-root>/etc/hostname` — outside the workspace.
///
/// Component checks run *before* `is_absolute()` deliberately. A leading
/// separator yields a `RootDir` component on both Windows and Unix, so ordering
/// it first gives the same attributed reason on every platform. Were
/// `is_absolute()` checked first, a Linux-only CI run would attribute
/// `/etc/hostname` to the absolute-path branch and never exercise the `RootDir`
/// branch at all — the guard would be green without being tested.
#[cfg(feature = "lang-typescript")]
fn scope_anchor_escape_reason(file: &Path) -> Option<&'static str> {
    use std::path::Component;

    if file.as_os_str().is_empty() {
        return Some("empty anchor");
    }
    for component in file.components() {
        match component {
            Component::ParentDir => return Some("parent traversal"),
            Component::RootDir => return Some("rooted path"),
            Component::Prefix(_) => return Some("drive or UNC prefix"),
            Component::CurDir | Component::Normal(_) => {}
        }
    }
    // Retained as a backstop: any future platform where a path is absolute
    // without producing a `RootDir` or `Prefix` component still fails closed.
    file.is_absolute().then_some("absolute path")
}

#[cfg(feature = "lang-typescript")]
pub(crate) fn targeted_typescript_findings_for_scope(
    root: &Path,
    config: &crate::config::RiprConfig,
    file: &Path,
    line: Option<u64>,
) -> Result<Vec<Finding>, String> {
    use diff::{ChangedFile, ChangedLine};
    use language::{LanguageAdapter, TypeScriptAdapter};

    // Ledger-supplied anchors are untrusted input: reject anything that is not
    // strictly root-relative so a crafted rerun scope cannot read outside
    // `root`.
    if let Some(reason) = scope_anchor_escape_reason(file) {
        return Err(format!(
            "TypeScript rerun scope {} escapes the workspace root ({reason})",
            file.display()
        ));
    }
    let absolute = root.join(file);
    let source = crate::bounded_input::read_repository_artifact(&absolute).map_err(|err| {
        format!(
            "read TypeScript rerun scope {} failed: {err}",
            absolute.display()
        )
    })?;
    // A UTF-8 BOM is encoding metadata, not line-1 text (#18315).
    let source = if let Some(rest) = source.strip_prefix('\u{feff}') {
        rest.to_owned()
    } else {
        source
    };
    let mut added_lines = Vec::new();
    match line {
        Some(line) if line > 0 => {
            let line_usize = usize::try_from(line)
                .map_err(|err| format!("TypeScript rerun scope line {line} is too large: {err}"))?;
            let text = source
                .lines()
                .nth(line_usize.saturating_sub(1))
                .ok_or_else(|| {
                    format!(
                        "TypeScript rerun scope {} no longer has line {line}",
                        file.display()
                    )
                })?
                .to_string();
            added_lines.push(ChangedLine {
                line: line_usize,
                text,
                new_side_line: line_usize,
            });
        }
        Some(line) => {
            return Err(format!(
                "TypeScript rerun scope line must be 1-based; got {line}"
            ));
        }
        None => {
            for (index, text) in source.lines().enumerate() {
                let line = index + 1;
                added_lines.push(ChangedLine {
                    line,
                    text: text.to_string(),
                    new_side_line: line,
                });
            }
        }
    }

    let options = AnalysisOptions {
        root: root.to_path_buf(),
        base: None,
        diff_file: None,
        mode: AnalysisMode::Draft,
        resolved_subject_identity: None,
        open_rust_index_paths: Default::default(),
        include_unchanged_tests: config.analysis().include_unchanged_tests().unwrap_or(true),
        resolve_tsconfig_paths: config.typescript().resolve_tsconfig_paths(),
        perl_facts_path: None,
        perl_producer_failure: None,
        scip_index_path: None,
        scip_manifest_path: None,
        git_timeout: None,
        git_candidate: None,
        production_like_targets: Default::default(),
        test_harnesses: Vec::new(),
    };
    let result = TypeScriptAdapter.analyze_diff(
        &options,
        config.oracles(),
        &[ChangedFile {
            path: file.to_path_buf(),
            added_lines,
            removed_lines: Vec::new(),
        }],
    )?;
    Ok(result.findings)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptRepoReadiness {
    pub(crate) source_file_count: usize,
    pub(crate) test_file_count: usize,
    pub(crate) package_root_count: usize,
    pub(crate) package_confidence: String,
    pub(crate) runner_status: String,
    pub(crate) verify_command_count: usize,
    pub(crate) top_blocker: Option<String>,
}

/// Detect the TypeScript/JavaScript test framework for a workspace root
/// (#2106): one detector shared by doctor and the adapter's package
/// discovery. Fail-closed: `None` when no evidence marker matches.
#[cfg(feature = "lang-typescript")]
pub(crate) fn detect_typescript_test_framework(root: &Path) -> Option<&'static str> {
    language::detect_framework_for_root(root).map(|framework| framework.as_str())
}

/// Detect Python test frameworks for a workspace root (#2106 / #7664): one
/// detector shared by doctor and any adapter-side repo-level check.
/// Fail-closed: empty when no evidence marker matches. Pytest is listed
/// before unittest when both are present. Primary-of-set consumers use
/// `language::detect_python_test_framework`.
#[cfg(feature = "lang-python")]
pub(crate) fn detect_python_test_frameworks(root: &Path) -> Vec<&'static str> {
    language::detect_python_test_frameworks(root)
        .into_iter()
        .map(|framework| framework.as_str())
        .collect()
}

/// Whether the root is a `src/`-layout Python project that the printed pytest
/// command can import only once it is installed (#17341). Static: reads
/// project files and the project virtualenv's listing, never runs Python.
#[cfg(feature = "lang-python")]
pub(crate) fn python_src_layout_needs_install(root: &Path) -> bool {
    language::src_layout_import_unestablished(root)
}

#[cfg(feature = "lang-typescript")]
pub(crate) fn workspace_typescript_repo_readiness(root: &Path) -> Option<TypeScriptRepoReadiness> {
    use language::{
        PnpmRootVitest, TestRunnerImport, TsPackageConfidence, WorkspaceVitest,
        file_has_direct_vitest, file_has_node_test_registration, file_names_node_test,
        is_test_file, resolve_package_discovery, verify_command_for_test_file,
    };

    let files = workspace_preview_language_files(root)
        .into_iter()
        .filter_map(|(language, path)| {
            matches!(
                language,
                language::LanguageId::TypeScript | language::LanguageId::JavaScript
            )
            .then_some(path)
        })
        .collect::<Vec<_>>();
    if files.is_empty() {
        return None;
    }

    let mut test_file_count = 0usize;
    let mut source_file_count = 0usize;
    let mut package_roots = BTreeSet::<String>::new();
    let mut best_confidence = TsPackageConfidence::None;
    let mut verify_command_count = 0usize;
    let mut package_root_missing = 0usize;
    let mut framework_missing = 0usize;
    let mut runner_missing = 0usize;
    let mut package_manager_missing = 0usize;
    let mut discovery_cache = HashMap::new();
    let workspace_vitest = WorkspaceVitest::discover(root);
    let pnpm_root_vitest = PnpmRootVitest::discover(root);

    for file in &files {
        let file_is_test = is_test_file(file);
        if file_is_test {
            test_file_count += 1;
        } else {
            source_file_count += 1;
        }

        let parent = file.parent().map(Path::to_path_buf).unwrap_or_default();
        let discovery = discovery_cache
            .entry(parent)
            .or_insert_with(|| resolve_package_discovery(file, root));
        if let Some(package_root) = discovery.package_root.as_ref() {
            package_roots.insert(display_readiness_path(package_root));
        }
        let workspace_route =
            workspace_vitest
                .as_ref()
                .filter(|_| file_is_test)
                .and_then(|workspace| {
                    workspace.route(discovery, file, root, || {
                        file_has_direct_vitest(root, &root.join(file))
                    })
                });
        let workspace_route = workspace_route.or_else(|| {
            pnpm_root_vitest
                .as_ref()
                .filter(|_| file_is_test)?
                .route(discovery, file, root, || {
                    TestRunnerImport::of_file(root, &root.join(file))
                })
        });
        let discovery = workspace_route.unwrap_or(discovery);
        best_confidence = max_ts_package_confidence(best_confidence, discovery.confidence);
        if file_is_test {
            // The same per-file reading as diff verification: `@types/node`
            // alone names no runner for a file without `node:test` (#20823).
            let names_node_test = !discovery.node_test_from_typings_only
                || file_names_node_test(root, &root.join(file));
            let mut discovery = discovery.clone().for_test_file(names_node_test);
            if discovery.framework_from_named_script && file_names_node_test(root, &root.join(file))
            {
                discovery = discovery.for_node_test_file();
            }
            if verify_command_for_test_file(&discovery, file, || {
                file_has_node_test_registration(root, &root.join(file))
            })
            .is_some()
            {
                verify_command_count += 1;
            }
        }
        for limitation in &discovery.limitations {
            match limitation.as_str() {
                "typescript_package_root_unresolved" => package_root_missing += 1,
                "typescript_framework_hint_unresolved" => framework_missing += 1,
                "typescript_test_runner_unresolved" => runner_missing += 1,
                "typescript_package_manager_unresolved" => package_manager_missing += 1,
                _ => {}
            }
        }
    }

    let runner_status = if test_file_count == 0 {
        "no_tests_detected"
    } else if verify_command_count == test_file_count {
        "resolved"
    } else if verify_command_count > 0 {
        "partial"
    } else {
        "unresolved"
    };
    let top_blocker = top_typescript_readiness_blocker(
        test_file_count,
        package_root_missing,
        framework_missing,
        runner_missing,
        package_manager_missing,
    );

    Some(TypeScriptRepoReadiness {
        source_file_count,
        test_file_count,
        package_root_count: package_roots.len(),
        package_confidence: best_confidence.as_str().to_string(),
        runner_status: runner_status.to_string(),
        verify_command_count,
        top_blocker,
    })
}

#[cfg(not(feature = "lang-typescript"))]
pub(crate) fn workspace_typescript_repo_readiness(_root: &Path) -> Option<TypeScriptRepoReadiness> {
    None
}

#[cfg(feature = "lang-typescript")]
fn max_ts_package_confidence(
    left: language::TsPackageConfidence,
    right: language::TsPackageConfidence,
) -> language::TsPackageConfidence {
    if ts_package_confidence_rank(right) > ts_package_confidence_rank(left) {
        right
    } else {
        left
    }
}

#[cfg(feature = "lang-typescript")]
fn ts_package_confidence_rank(confidence: language::TsPackageConfidence) -> usize {
    use language::TsPackageConfidence;
    match confidence {
        TsPackageConfidence::None => 0,
        TsPackageConfidence::Low => 1,
        TsPackageConfidence::Medium => 2,
        TsPackageConfidence::High => 3,
    }
}

#[cfg(feature = "lang-typescript")]
fn display_readiness_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(feature = "lang-typescript")]
fn top_typescript_readiness_blocker(
    test_file_count: usize,
    package_root_missing: usize,
    framework_missing: usize,
    runner_missing: usize,
    package_manager_missing: usize,
) -> Option<String> {
    if test_file_count == 0 {
        return Some("typescript_tests_not_detected".to_string());
    }

    [
        (
            "typescript_package_root_unresolved",
            package_root_missing,
            "package roots",
        ),
        (
            "typescript_framework_hint_unresolved",
            framework_missing,
            "framework hints",
        ),
        (
            "typescript_test_runner_unresolved",
            runner_missing,
            "test runners",
        ),
        (
            "typescript_package_manager_unresolved",
            package_manager_missing,
            "package managers",
        ),
    ]
    .into_iter()
    .max_by(|(name_a, count_a, _), (name_b, count_b, _)| {
        count_a.cmp(count_b).then_with(|| name_b.cmp(name_a))
    })
    .and_then(|(name, count, label)| {
        (count > 0).then(|| format!("{name} ({count} {label} unresolved)"))
    })
}

use crate::config::OraclePolicy;
use crate::core_error::CoreError;
use crate::domain::{Finding, Summary};
use std::collections::BTreeSet;
#[cfg(feature = "lang-typescript")]
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

/// #11398: whether `seam` is a field write in a method (`self.count += 1`)
/// rather than a field of a struct literal. Surfaces that word guidance for
/// field seams read this so they do not describe a returned struct.
pub(crate) fn is_field_write_seam(seam: &seams::RepoSeam) -> bool {
    seam.kind() == seams::SeamKind::FieldConstruction
        && classify::field_assignment_target(seam.expression()).is_some()
}

/// Where a field write is read back (#12061).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FieldWriteRead {
    /// The owner borrows its receiver: read the field on the value the
    /// method was called on.
    Receiver,
    /// The owner takes `self` by value and writes a moved copy: the caller's
    /// binding never sees the write, so read the field on the value the call
    /// returns.
    CallResult,
    /// The receiver mode is not recorded (a cache entry from before the
    /// fact): word the read without naming a value.
    Unspecified,
}

/// How `seam`'s field write is read back, or `None` when it is not a field
/// write. The one place the receiver mode becomes wording, so the hover, the
/// agent packet and the human step agree.
pub(crate) fn field_write_read(seam: &seams::RepoSeam) -> Option<FieldWriteRead> {
    is_field_write_seam(seam).then(|| match seam.owner_borrows_receiver() {
        Some(true) => FieldWriteRead::Receiver,
        Some(false) => FieldWriteRead::CallResult,
        None => FieldWriteRead::Unspecified,
    })
}

/// Render a path for textual identity without collapsing distinct Unix byte
/// paths through U+FFFD. Valid paths retain their usual spelling except that
/// `%` is escaped, reserving `%XX` for bytes that are not valid UTF-8, and
/// that a literal Unix backslash is spelled `%5C` (#15908): it is a file-name
/// byte there, so folding it to `/` gave `src/a\b.rs` the path and gap id of
/// `src/a/b.rs`. On Windows a backslash is a separator and renders as `/`.
pub(crate) fn stable_path_text(path: &Path) -> String {
    stable_source_path_text(path)
}

/// Reader-facing slash spelling of a path: [`stable_path_text`] with every
/// backslash shown as `/` on every host, so prose and reports about a path
/// that was recorded with Windows separators read the same everywhere. It is
/// for prose only and never an identity or a path in a machine artifact: on
/// Unix it shows `src/a\b.rs` and `src/a/b.rs` alike.
pub(crate) fn stable_display_path_text(path: &Path) -> String {
    stable_native_path_text(path).replace('\\', "/")
}

/// [`stable_path_text`] with the separator rule taken from `windows` instead
/// of the host, for renderers whose platform flag makes Windows behavior
/// testable on every host. With `windows` set a backslash is a separator and
/// renders as `/`; otherwise this is the host encoder (on Unix a literal
/// backslash stays `%5C`, #15908).
pub(crate) fn stable_path_text_on(path: &Path, windows: bool) -> String {
    if windows {
        stable_display_path_text(path)
    } else {
        stable_path_text(path)
    }
}

/// Retain native source identity before display normalization. On Unix a
/// backslash is a literal filename byte, so reserve `%5C` for it; a literal
/// percent spelling has already been escaped by the shared native encoder.
/// On Windows backslashes remain native separators and render as slashes.
pub(crate) fn stable_source_path_text(path: &Path) -> String {
    let encoded = stable_native_path_text(path);
    #[cfg(unix)]
    {
        encoded.replace('\\', "%5C")
    }
    #[cfg(not(unix))]
    {
        encoded.replace('\\', "/")
    }
}

fn stable_native_path_text(path: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut output = String::new();
        let mut remaining = path.as_os_str().as_bytes();
        while !remaining.is_empty() {
            match std::str::from_utf8(remaining) {
                Ok(valid) => {
                    push_stable_path_text(&mut output, valid);
                    break;
                }
                Err(error) => {
                    let valid_prefix = &remaining[..error.valid_up_to()];
                    if let Ok(valid) = std::str::from_utf8(valid_prefix) {
                        push_stable_path_text(&mut output, valid);
                    }
                    let invalid = error
                        .error_len()
                        .unwrap_or(remaining.len() - error.valid_up_to());
                    for byte in &remaining[error.valid_up_to()..error.valid_up_to() + invalid] {
                        output.push_str(&format!("%{byte:02X}"));
                    }
                    remaining = &remaining[error.valid_up_to() + invalid..];
                }
            }
        }
        output
    }

    #[cfg(not(unix))]
    {
        let mut output = String::new();
        push_stable_path_text(&mut output, &path.to_string_lossy());
        output
    }
}

fn push_stable_path_text(output: &mut String, text: &str) {
    for character in text.chars() {
        if character == '%' {
            output.push_str("%25");
        } else {
            output.push(character);
        }
    }
}

/// The inverse of [`stable_path_text`]'s `%` layer: `%XX` with uppercase hex
/// — the only spelling the encoder emits — decodes to its byte, so `%25`
/// recovers a literal `%` and `%FF` a non-UTF-8 `0xFF` byte. Anything else
/// (lowercase hex, a stray `%`, plain text) stays literal, so input the
/// encoder never emitted cannot manufacture a separator or merge two
/// distinct names (#6874). This is not URI decoding: the stable scheme is
/// its own, and only its own spellings decode.
pub(crate) fn decode_stable_path_text(text: &str) -> PathBuf {
    let bytes = text.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let rest = &bytes[index..];
        if rest[0] == b'%'
            && rest.len() >= 3
            && let Some(high) = uppercase_hex_value(rest[1])
            && let Some(low) = uppercase_hex_value(rest[2])
        {
            decoded.push(high * 16 + low);
            index += 3;
        } else {
            decoded.push(rest[0]);
            index += 1;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(std::ffi::OsString::from_vec(decoded))
    }
    #[cfg(not(unix))]
    {
        // The same-host encoder output is always valid UTF-8 (a lossy
        // source plus ASCII escapes), so honest input always decodes;
        // foreign text keeps its literal spelling and matches only itself.
        String::from_utf8(decoded).map_or_else(|_| PathBuf::from(text), PathBuf::from)
    }
}

fn uppercase_hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// The shared renderer for a finding's file location (#5996):
/// workspace-relative with the CLI `./` prefix when the location
/// lives inside the analyzed root, its plain spelling otherwise — never the
/// Windows verbatim `//?/` drive form, which external consumers cannot join
/// against a workspace. A remainder containing `..` resolves outside the
/// root, so it keeps the plain spelling too. A relative location passes
/// through with stable separators, so a producer that already names the
/// workspace (the CLI's `./src/main.rs`) keeps its exact rendering.
pub(crate) fn finding_location_text(root: &Path, file: &Path) -> String {
    finding_location_text_with_platform(root, file, cfg!(windows))
}

/// The MCP gap spelling for matched locations, with the shared fallback.
pub(crate) fn finding_location_text_bare(root: &Path, file: &Path) -> String {
    render_finding_location_text(root, file, cfg!(windows), "")
}

/// The platform flag makes verbatim-prefix behavior testable on every host.
pub(crate) fn finding_location_text_with_platform(
    root: &Path,
    file: &Path,
    windows: bool,
) -> String {
    render_finding_location_text(root, file, windows, "./")
}

fn render_finding_location_text(
    root: &Path,
    file: &Path,
    windows: bool,
    relative_prefix: &str,
) -> String {
    let file = plain_drive_verbatim_path(file, windows);
    let root = plain_drive_verbatim_path(root, windows);
    let relative = file
        .strip_prefix(&root)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        // `strip_prefix` is lexical: `/repo/../outside.rs` strips to
        // `../outside.rs`, which resolves outside the root. Any parent
        // component escapes, so only a clean remainder strips (#6877).
        .filter(|relative| {
            !relative
                .components()
                .any(|component| matches!(component, Component::ParentDir))
        });
    match relative {
        Some(relative) => format!(
            "{relative_prefix}{}",
            stable_path_text_on(relative, windows)
        ),
        None => stable_path_text_on(&file, windows),
    }
}

/// Strip the Windows verbatim prefix from a drive-letter path: the verbatim
/// spelling and the plain drive spelling name the same file, and every other
/// surface renders the plain one. Other verbatim forms (`\\?\UNC\..`,
/// `\\?\Volume{..}`) have no plain spelling, so they stay.
pub(crate) fn plain_drive_verbatim_path(path: &Path, windows: bool) -> PathBuf {
    if !windows {
        return path.to_path_buf();
    }
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisMode {
    Instant,
    Draft,
    Fast,
    Deep,
    Ready,
}

/// Whether a worktree analysis runs the post-analysis disclosure probes
/// (#7716): the untracked-routed-files naming (RIPR-SPEC-0116) and the
/// analyzed-revisions naming (#5997).
///
/// The probes spawn a handful of git child processes whose result only the
/// check OUTPUT renders (GitHub annotations, JSON envelope, MCP workspace
/// status). Consumers that never render those fields — the LSP diagnostics
/// refresh, whose `publishDiagnostics` latency is the product — skip them:
/// on a loaded host the probe worker loses the #7292 overlap race against
/// the analysis thread pool and the join extends every refresh by the full
/// probe wall time. The CLI and MCP check output keep [`DisclosureProbes::Run`],
/// so no rendered surface loses a disclosure. Crate-internal: no library
/// consumer selects a disclosure policy, so this is not a public contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DisclosureProbes {
    /// Run the probes and populate the disclosure fields (CLI, MCP, tests).
    Run,
    /// Run no probe worker (#7716). The analyzed-revisions field stays empty,
    /// and the untracked routed files are named only when the analysis scope
    /// came back empty (#20388): an empty scope did no analysis work, so the
    /// one `git status` call is not on a latency path that matters, and it is
    /// the case where a consumer otherwise tells the user to change the base
    /// while the unread input is an untracked file. Only honest for a
    /// consumer that renders no revisions and renders the untracked naming
    /// for an empty scope only.
    UntrackedOnEmptyScope,
}

#[derive(Clone, Debug)]
pub struct AnalysisOptions {
    pub root: PathBuf,
    /// LSP-only, index-only paths admitted from open saved Rust documents.
    /// These never seed changed-file probes or public analysis input.
    pub(crate) open_rust_index_paths: std::collections::BTreeSet<PathBuf>,
    pub base: Option<String>,
    pub diff_file: Option<PathBuf>,
    pub mode: AnalysisMode,
    pub include_unchanged_tests: bool,
    /// When `true`, the TypeScript adapter reads `compilerOptions.paths` from
    /// `tsconfig.json` / `jsconfig.json` and uses alias maps to resolve
    /// non-relative import specifiers during owner↔test discovery.
    ///
    /// Default: `true` (opt-out via `[typescript] resolve_tsconfig_paths = false`;
    /// fail-closed per RIPR-SPEC-0099).
    pub resolve_tsconfig_paths: bool,
    /// Path to a `ripr-perl-facts-v1` packet file for the Perl adapter
    /// (Campaign 31, #1429). When `None`, the Perl adapter returns a named
    /// limitation (no analysis). When `Some`, the adapter reads the packet
    /// and produces Findings + limitations from it.
    pub perl_facts_path: Option<PathBuf>,
    /// Verbatim failure reason from a *configured, managed* Perl facts
    /// exporter that was invoked and failed (spawn error, timeout, or
    /// non-zero exit). Set only by the managed-producer funnel in
    /// `app::check` (#6828). When `Some`, the Perl adapter fails closed with
    /// this reason instead of the generic missing-packet reason, so the
    /// `language_runs` record and the typed outcome limitation name the real
    /// cause instead of re-advising a configuration the user already made.
    /// A config that names a producer but has a broken exporter is a
    /// materially different state from "no packet configured".
    pub(crate) perl_producer_failure: Option<String>,
    /// Cooperative per-invocation git deadline for the diff-load path
    /// (#2303). `None` keeps every git invocation unbounded — the CLI
    /// behavior, byte-identical to the pre-#2303 path. Only the LSP refresh
    /// path sets this (from the `gitTimeoutMs` session option).
    pub git_timeout: Option<std::time::Duration>,
    /// Explicit production-like test-infrastructure opt-in (#3283):
    /// workspace-relative targets this repository wants analyzed as
    /// production behavior even though their layout or Cargo target
    /// declares evidence role. Empty by default.
    pub production_like_targets: std::collections::BTreeSet<std::path::PathBuf>,
    /// Repository-governed test-harness registrations (#3532): exact
    /// configured custom-harness targets and registered test-producing
    /// attributes. Empty by default — nothing is inferred.
    pub test_harnesses: Vec<crate::config::TestHarnessRegistration>,
    /// Immutable Git candidate subject (#3237 / #3276 R1). Threaded from
    /// `CheckInput` so the object producer (#3277) can consume it here;
    /// no current analysis path executes it, and `run_check` rejects
    /// subject inputs before analysis begins.
    pub git_candidate: Option<crate::domain::GitCandidateSubject>,
    /// Internal (#3278 R3): the R2 producer's resolved subject identity,
    /// set only on the materialized-candidate options clone so the
    /// outcome identity block projects machine-visible base/candidate/
    /// diff identities. Never caller-settable.
    pub(crate) resolved_subject_identity:
        Option<crate::analysis_outcome::GitCandidateSubjectIdentity>,
    /// Optional admitted SCIP index and companion manifest for semantic
    /// reference edges (#8116). Both must be set together.
    pub scip_index_path: Option<PathBuf>,
    pub scip_manifest_path: Option<PathBuf>,
}

/// Advisory record for one compiled preview-language adapter whose files are
/// present in the analyzed scope.
///
/// Produced by the pipeline when TypeScript, JavaScript, or Python files are
/// present in the diff or repo — regardless of whether the adapter is
/// `enabled` in `ripr.toml` and regardless of whether any findings were
/// emitted. The count and sample paths come from real path routing
/// (`analysis::language::route`); they are never fabricated.
///
/// The `enabled` flag distinguishes the two honesty cases per
/// RIPR-SPEC-0082:
///
/// - `enabled == true` — the adapter was configured and available. Whether it
///   completed successfully is derived from the matching `language_runs`
///   failure record; an empty result is advisory and may be incomplete, not a
///   Rust-grade clean result.
/// - `enabled == false` — the adapter is preview and NOT enabled, so these
///   files were not analyzed at all; the empty result must not be read as
///   clean.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewLanguageAdvisory {
    /// Stable language wire string (e.g. `"typescript"`, `"python"`).
    pub language: String,
    /// Number of files routed to this preview adapter.
    pub file_count: usize,
    /// Up to three sample file paths (normalized, forward-slash).
    pub sample_paths: Vec<String>,
    /// Every routed changed path for this advisory (normalized, forward-slash).
    /// Nested-package disclosure uses the full list; `sample_paths` stays capped
    /// at three for display (#13761).
    pub changed_paths: Vec<String>,
    /// How many of the `file_count` files are JavaScript-family sources
    /// (`.js`, `.jsx`, `.mjs`, `.cjs`). The TypeScript adapter analyzes both
    /// halves of the family under the `typescript` wire name, so this lets
    /// prose call a JavaScript-only diff JavaScript (#4555). Always `0` for
    /// other languages.
    pub javascript_file_count: usize,
    /// Whether this preview adapter was configured and available for this
    /// analysis.
    ///
    /// `false` means the preview-language files were detected in scope but not
    /// analyzed because the adapter is not enabled in `ripr.toml`.
    pub enabled: bool,
    /// Root-relative (forward-slash) Python package roots below an analysis
    /// root that has no Python markers of its own, so a not-enabled Python
    /// note can suggest `--root <package>` (#13618). Empty for every other
    /// language and when the root is already a Python, Rust or TS/JS project.
    pub nested_packages: Vec<String>,
}

/// Prose names `(adapter, files)` for a preview language (#4908). The
/// TypeScript adapter analyzes the whole TS/JS family, so a JavaScript-only
/// set of files is "JavaScript files" under the "TypeScript/JavaScript"
/// adapter and a mixed one is "TypeScript/JavaScript files". Any other set,
/// including TypeScript-only, keeps the plain display name for both.
pub(crate) fn preview_family_names(
    wire: &str,
    file_count: usize,
    javascript_file_count: usize,
) -> (String, String) {
    let language = crate::domain::LanguageId::display_name_for_wire(wire)
        .map(str::to_string)
        .unwrap_or_else(|| {
            let mut chars = wire.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().collect::<String>() + chars.as_str()
            })
        });
    if wire != "typescript" || javascript_file_count == 0 {
        return (language.clone(), language);
    }
    let family = "TypeScript/JavaScript".to_string();
    if javascript_file_count >= file_count {
        (family, "JavaScript".to_string())
    } else {
        (family.clone(), family)
    }
}

impl PreviewLanguageAdvisory {
    /// Paths that name which preview files changed for nested-Python disclosure.
    pub(crate) fn nested_python_disclosure_paths(&self) -> &[String] {
        if self.changed_paths.is_empty() {
            &self.sample_paths
        } else {
            &self.changed_paths
        }
    }

    /// `(adapter, files)` prose names; see [`preview_family_names`].
    pub(crate) fn prose_names(&self) -> (String, String) {
        preview_family_names(&self.language, self.file_count, self.javascript_file_count)
    }

    /// The detail of the `language_adapter_unavailable` limitation for this
    /// advisory. The review comment reads the language back out of it, so its
    /// tests take the text from here, and the badge tells this limitation
    /// apart from other `language_adapter_unavailable` causes by it.
    pub(crate) fn unavailable_adapter_detail(&self) -> String {
        if self.language == "typescript" && self.javascript_file_count > 0 {
            let (adapter, files) = self.prose_names();
            format!(
                "{} changed {files} file(s), but the {adapter} preview adapter was not enabled or available",
                self.file_count
            )
        } else {
            format!(
                "{} changed {} file(s), but the preview adapter was not enabled or available",
                self.language, self.file_count
            )
        }
    }

    /// Returns the producer-owned non-success record for this advisory, when
    /// the adapter did not complete successfully.
    pub(crate) fn non_success_run<'a>(
        &self,
        language_runs: &'a [LanguageRun],
    ) -> Option<&'a LanguageRun> {
        language_runs
            .iter()
            .find(|run| run.language == self.language && run.status != LanguageRunStatus::Ok)
    }

    /// Whether the routed files were analyzed by a dispatched adapter.
    ///
    /// Positive dispatch evidence: the sealed completeness view must carry
    /// this advisory's language with an outcome a successful adapter run
    /// produces (`complete`, `complete_zero`, or `partial` — a partial run
    /// still analyzed the routed files and disclosed its limitations). The
    /// absence of a non-success run alone never reads `analyzed`: a
    /// never-dispatched adapter leaves no run row either. A partial row is
    /// evidence the adapter ran, not a boundary-complete claim; the advisory's
    /// own caveat keeps the result below a Rust-grade clean. The TypeScript
    /// adapter analyzes JavaScript-family files under the `typescript`
    /// advisory, so a JavaScript-labeled dispatch row covers that half.
    pub(crate) fn analyzed(
        &self,
        language_runs: &[LanguageRun],
        dispatched_preview_languages: &[String],
    ) -> bool {
        if !(self.enabled && self.file_count > 0) {
            return false;
        }
        if self.non_success_run(language_runs).is_some() {
            return false;
        }
        if dispatched_preview_languages.contains(&self.language) {
            return true;
        }
        self.language == "typescript"
            && self.javascript_file_count > 0
            && dispatched_preview_languages
                .iter()
                .any(|label| label == "javascript")
    }

    /// The `why` line machine reports carry for this advisory, analyzed or not:
    /// one owner for the check JSON and the MCP answers (#20438).
    pub(crate) fn report_why(
        &self,
        language_runs: &[LanguageRun],
        dispatched_preview_languages: &[String],
    ) -> String {
        if self.analyzed(language_runs, dispatched_preview_languages) {
            "preview adapter; advisory; may be incomplete; empty result is not Rust-grade clean"
                .to_string()
        } else {
            self.unaudited_why(language_runs)
        }
    }

    /// Recovery text for a not-enabled advisory whose adapter is not compiled
    /// into this ripr binary, or `None` when the adapter is compiled in (the
    /// `ripr.toml` enablement hint then applies). Text is owned by
    /// [`crate::domain::LanguageId::unavailable_adapter_recovery`] so every
    /// renderer tells the same story.
    pub(crate) fn unavailable_adapter_recovery(&self) -> Option<String> {
        use crate::domain::language_availability::{
            LanguageAvailabilityInput, resolve_language_availability, unavailable_recovery,
        };
        let language = crate::domain::LanguageId::from_wire(&self.language)?;
        if self.enabled {
            return None;
        }
        let report = resolve_language_availability(&LanguageAvailabilityInput {
            project_detected: true,
            file_count: self.file_count,
            ..LanguageAvailabilityInput::for_language(language)
        });
        unavailable_recovery(&report).map(str::to_owned)
    }

    /// Single-line `why` for a not-enabled advisory, shared by the JSON check
    /// report and the diff report so the two machine surfaces cannot drift.
    pub(crate) fn not_enabled_why(&self) -> String {
        if let Some(recovery) = self.unavailable_adapter_recovery() {
            return format!(
                "preview adapter not compiled into this ripr binary; files detected but not analyzed; empty result is not Rust-grade clean; {recovery}"
            );
        }
        let mut why = format!(
            "preview adapter not enabled; files detected but not analyzed; empty result is not Rust-grade clean; to enable add to ripr.toml: [languages] enabled = [\"rust\", \"{}\"]",
            self.language
        );
        if let Some(prerequisite) = crate::domain::LanguageId::from_wire(&self.language)
            .and_then(crate::domain::LanguageId::enable_prerequisite)
        {
            why.push_str("; ");
            why.push_str(&prerequisite);
        }
        why
    }

    /// Single-line `why` for a detected-but-not-analyzed advisory: not
    /// enabled (or not compiled into this binary), adapter run failed, or
    /// enabled but nothing routed. Shared by the JSON check report and the
    /// GitHub annotation stream so the machine surfaces cannot drift; the
    /// analyzed arm stays owned by each renderer's own caveat.
    pub(crate) fn unaudited_why(&self, language_runs: &[LanguageRun]) -> String {
        if !self.enabled {
            return self.not_enabled_why();
        }
        if let Some(run) = self.non_success_run(language_runs) {
            return format!(
                "preview adapter did not complete successfully ({}); files detected but not analyzed; empty result is not Rust-grade clean",
                run.status.as_str()
            );
        }
        "preview adapter enabled but no completion evidence recorded that the routed files were analyzed; empty result is not Rust-grade clean"
            .to_string()
    }
}

/// Labels the sealed completeness view records as dispatched for this run:
/// rows carrying an outcome a successful adapter run produces
/// (`complete`, `complete_zero`, or `partial`). A `partial` row means the
/// adapter ran and disclosed limitations — dispatch evidence, not a
/// boundary-complete claim. `NoCurrentScope` is not dispatch evidence for a
/// routed advisory, and the remaining statuses carry their own run row or
/// typed limitation. Empty when there is no view.
pub(crate) fn dispatched_preview_languages(
    view: &Option<language_outcome::LanguageCompletenessView>,
) -> Vec<String> {
    use ripr_contract::analysis::language_outcome::LanguageOutcomeStatus;
    view.as_ref()
        .map(|view| {
            view.rows
                .iter()
                .filter(|row| {
                    matches!(
                        row.status,
                        LanguageOutcomeStatus::Complete
                            | LanguageOutcomeStatus::CompleteZero
                            | LanguageOutcomeStatus::Partial
                    )
                })
                .map(|row| row.label.clone())
                .collect()
        })
        .unwrap_or_default()
}

pub use ripr_contract::analysis::language_run::{LanguageRun, LanguageRunStatus};

#[derive(Clone, Debug)]
pub struct AnalysisResult {
    pub(crate) value_origins: crate::value_origins::ValueOrigins,
    /// Test-harness registry projections (#3532): what each exact
    /// registration established for this run — harness kind, provenance,
    /// subject identity, selector capability, and typed limitations.
    /// Empty when the repository has no registrations.
    pub harness_projections: Vec<harness_projection::TestHarnessProjection>,
    /// Producer-owned completeness and limitation facts. Diff/worktree
    /// pipelines populate this; repo-scope analysis has no diff denominator.
    pub(crate) analysis_outcome: Option<crate::analysis_outcome::AnalysisOutcome>,
    pub summary: Summary,
    pub findings: Vec<Finding>,
    /// Advisory records for preview-language files in the analyzed scope.
    ///
    /// Empty when only Rust (stable) files are in scope. Non-empty only when
    /// at least one file routed to a preview adapter (TypeScript/JS or Python).
    pub preview_language_advisories: Vec<PreviewLanguageAdvisory>,
    /// Per-language run-status records for languages that did NOT complete
    /// successfully. Empty when every enabled language ran to completion
    /// (the common single-language-success case). Non-abort contract: a
    /// failure here does not abort the report (Campaign 31 PR 10, #1403).
    pub language_runs: Vec<LanguageRun>,
    /// Partial diff-scope run state (RIPR-PROP-0019, #1999). `Some` only when
    /// the diff exceeded the partial-selection budget and the run analyzed a
    /// deterministic bounded partition instead of the full diff
    /// (`limited_partial_scope`). A partial result is advisory only — never a
    /// gate, baseline, badge, or RIPR Zero input — and the uninspected
    /// accounting on the record is a lower bound, not an estimate.
    pub partial_scope: Option<PartialDiffScope>,
    /// The base ref the diff loader actually used for this run (#3940):
    /// the explicit base when one was given, the resolved default base
    /// otherwise, and `None` when no base was involved (diff-file/stdin
    /// inputs, repo-scope runs, subject-materialized runs).
    pub effective_base: Option<String>,
    /// Tracked source and test files with uncommitted edits in a
    /// committed-history run. The run read their `HEAD` content (or left a
    /// staged addition out), so these are the edits a `--worktree` run would
    /// add; they decide the uncommitted-edits note. Empty for every other
    /// mode.
    pub(crate) uncommitted_source_paths: Vec<String>,
    /// The base and head commits a live-repository diff analyzed, for the
    /// check header. `None` for diff-file/stdin inputs, repo-scope runs and
    /// subject-materialized runs, whose revisions are not live refs.
    pub(crate) analyzed_revisions: Option<diff::AnalyzedRevisions>,
    /// Untracked routed files (#5258): on a committed-history run, the
    /// untracked subset of [`AnalysisResult::uncommitted_source_paths`]; on
    /// a working-tree run (RIPR-SPEC-0116), every untracked routed file,
    /// because the working-tree diff covers tracked files only. Neither diff
    /// analyzes them, so the note names the real repair (intent-to-add or
    /// staging) instead of offering `--worktree`. Empty when no untracked
    /// routed file exists.
    pub(crate) untracked_source_paths: Vec<String>,
    /// Gitignored routed files (#7467): ignored-file records plus routed
    /// files under ignored directories, on both committed-history and
    /// working-tree runs, because neither diff analyzes them. The output
    /// layer names them instead of letting a result read as covering them;
    /// the exclusion itself is unchanged. Empty when no gitignored routed
    /// file exists.
    pub(crate) ignored_source_paths: Vec<String>,
    /// Crate-private numeric diagnostic origins for Rust findings (#4464).
    pub(crate) rust_diagnostic_origins: crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
    /// Raw per-path Rust producer observations, separate from decoded geometry.
    pub(crate) rust_consumed_sources: crate::analysis::consumed_source::ConsumedRustSources,
    /// Findings whose changed owner opted out (#13819). The app layer
    /// withholds them from actionable output and discloses the withholding;
    /// empty when no owner opted out.
    pub(crate) owner_opt_outs: Vec<owner_opt_out::OwnerOptOut>,
    /// Crate-private mixed-language completeness view of this run's sealed
    /// aggregate (#6475). A sidecar for in-process consumers (the editor);
    /// never serialized and not part of the public output contract.
    pub(crate) language_view: Option<language_outcome::LanguageCompletenessView>,
    /// The diff's changed new-side lines per file (#15039), for the
    /// location-miss diagnosis. `None` for repo-scope runs, which have no
    /// diff. Never serialized.
    pub(crate) changed_lines: Option<crate::analysis_outcome::ChangedLineIndex>,
    /// Per-language persistent fact-cache admissions for this run (#10725),
    /// collected from each adapter's `LanguageDiffResult`. Rendered into the
    /// verbose disclosure line by `app::check`; empty when no adapter did
    /// cache work.
    pub(crate) preview_fact_caches:
        Vec<(crate::domain::LanguageId, language::PreviewFactCacheStats)>,
}

/// Default language list when callers do not pass `[languages]` config.
///
/// Keeps existing public entry points (`run_analysis`, `run_repo_analysis`)
/// behaviorally identical to the pre-Campaign-27 Rust-only pipeline.
const DEFAULT_LANGUAGES: &[language::LanguageId] = &[language::LanguageId::Rust];

/// Rejects immutable Git candidate subjects at the direct analysis entry
/// points (#3276): executing a subject here would silently fall back to
/// worktree/diff semantics. Subject inputs are bound, validated, and —
/// once the object producer lands (#3277) — consumed through the
/// `check_workspace*` entries only.
fn reject_git_candidate_subject(options: &AnalysisOptions) -> Result<(), String> {
    if options.git_candidate.is_some() {
        return Err(crate::domain::GitCandidateSubjectError::ExecutionUnsupported.to_string());
    }
    Ok(())
}

pub fn run_analysis(options: &AnalysisOptions) -> Result<AnalysisResult, String> {
    reject_git_candidate_subject(options)?;
    run_analysis_with_oracle_policy(options, &OraclePolicy::default(), DEFAULT_LANGUAGES)
        .map_err(Into::into)
}

pub(crate) fn run_analysis_with_oracle_policy(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[language::LanguageId],
) -> Result<AnalysisResult, CoreError> {
    pipeline::run_diff_pipeline_with_oracle_policy(options, oracle_policy, languages)
}

pub(crate) fn run_analysis_with_oracle_policy_and_rust_config(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[language::LanguageId],
    rust_config: &crate::config::RustLanguageConfig,
    language_config: &crate::config::LanguagesConfig,
    intake: DiffIntake<'_>,
) -> Result<AnalysisResult, CoreError> {
    pipeline::run_diff_pipeline_with_oracle_policy_and_rust_config(
        options,
        oracle_policy,
        languages,
        rust_config,
        language_config,
        intake,
    )
}

pub(crate) fn run_worktree_analysis_with_oracle_policy_and_rust_config(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[language::LanguageId],
    rust_config: &crate::config::RustLanguageConfig,
    language_config: &crate::config::LanguagesConfig,
    intake: DiffIntake<'_>,
    disclosure_probes: DisclosureProbes,
) -> Result<AnalysisResult, CoreError> {
    pipeline::run_worktree_pipeline_with_oracle_policy_and_rust_config(
        options,
        oracle_policy,
        languages,
        rust_config,
        language_config,
        intake,
        disclosure_probes,
    )
}

pub fn run_repo_analysis(options: &AnalysisOptions) -> Result<AnalysisResult, String> {
    reject_git_candidate_subject(options)?;
    run_repo_analysis_with_oracle_policy(options, &OraclePolicy::default(), DEFAULT_LANGUAGES)
}

pub(crate) fn run_repo_analysis_with_oracle_policy(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[language::LanguageId],
) -> Result<AnalysisResult, String> {
    pipeline::run_repo_pipeline_with_oracle_policy(options, oracle_policy, languages)
}

pub(crate) fn run_repo_analysis_with_oracle_policy_and_rust_config(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[language::LanguageId],
    rust_config: &crate::config::RustLanguageConfig,
    language_config: &crate::config::LanguagesConfig,
) -> Result<AnalysisResult, String> {
    pipeline::run_repo_pipeline_with_oracle_policy_and_rust_config(
        options,
        oracle_policy,
        languages,
        rust_config,
        language_config,
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangedLineOwner {
    pub(crate) file: PathBuf,
    pub(crate) line: usize,
    pub(crate) owner: String,
    /// First and last line of the owner function's span.
    pub(crate) owner_lines: (usize, usize),
}

pub(crate) fn owner_symbols_for_lines(
    root: &Path,
    lines: &[(PathBuf, usize)],
) -> Result<Vec<ChangedLineOwner>, String> {
    changed_line_ownership_for_lines(root, lines).map(|ownership| ownership.owners)
}

/// Owner attribution for changed lines from one Rust index build.
///
/// `owners` holds the innermost owner function of each changed line (the
/// historical `owner_symbols_for_lines` projection). `enclosing_owners` holds
/// every function whose span contains a changed line, so a consumer can tell
/// whether an outer owner's span overlaps the diff even when attribution named
/// a nested function. A line outside every function span has no entry in
/// either list. `edited_function_headers` holds the `(file, start_line)` of
/// each of those enclosing functions and of each indexed test (including a
/// macro-generated one, pinned to its invocation) whose span contains a
/// changed line, sorted and deduplicated, so a consumer can tell whether a
/// test, identified by its header line, was edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChangedLineOwnership {
    pub(crate) owners: Vec<ChangedLineOwner>,
    pub(crate) enclosing_owners: Vec<ChangedLineOwner>,
    pub(crate) edited_function_headers: Vec<(PathBuf, usize)>,
}

pub(crate) fn changed_line_ownership_for_lines(
    root: &Path,
    lines: &[(PathBuf, usize)],
) -> Result<ChangedLineOwnership, String> {
    let files = lines
        .iter()
        .map(|(file, _)| file.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();

    let index = rust_index::build_index(root, &files)?;
    let owners = lines
        .iter()
        .filter_map(|(file, line)| {
            rust_index::find_owner_function(&index, file, *line).map(|function| ChangedLineOwner {
                file: file.clone(),
                line: *line,
                owner: function.id.to_string(),
                owner_lines: (function.start_line, function.end_line),
            })
        })
        .collect::<Vec<_>>();
    let enclosing_owners = lines
        .iter()
        .flat_map(|(file, line)| {
            rust_index::find_enclosing_functions(&index, file, *line).map(|function| {
                ChangedLineOwner {
                    file: file.clone(),
                    line: *line,
                    owner: function.id.to_string(),
                    owner_lines: (function.start_line, function.end_line),
                }
            })
        })
        .collect::<Vec<_>>();
    // A test produced by a `macro_rules!` expansion is pinned to its
    // invocation span and has no function fact, so read test spans too.
    let edited_function_headers = lines
        .iter()
        .flat_map(|(file, line)| {
            let functions = rust_index::find_enclosing_functions(&index, file, *line)
                .map(|function| (file.clone(), function.start_line));
            let tests = index
                .tests()
                .iter()
                .filter(|test| {
                    test.file == *file && test.start_line <= *line && *line <= test.end_line
                })
                .map(|test| (file.clone(), test.start_line))
                .collect::<Vec<_>>();
            functions
                .chain(tests)
                .chain(attribute_edited_headers(&index, file, *line))
                .collect::<Vec<_>>()
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(ChangedLineOwnership {
        owners: sorted_owners(owners),
        enclosing_owners: sorted_owners(enclosing_owners),
        edited_function_headers,
    })
}

/// Longest attribute/comment prefix above a `fn` token that is walked before
/// the edit is treated as unattributable.
const MAX_ATTRIBUTE_PREFIX_LINES: usize = 256;

/// Headers of functions and tests whose attribute prefix holds `line`: an
/// indexed start line is the `fn` token, so editing `#[test]` (or any
/// attribute, including an argument line of a multi-line attribute) above an
/// existing function edits that test without touching its span (#12940
/// review). The prefix is walked upward from the next item's `fn` line,
/// tracking `[`/`]` depth, across blank lines, comments, and attributes.
///
/// When the walk cannot decide (unbalanced brackets, a raw string, or a prefix longer
/// than [`MAX_ATTRIBUTE_PREFIX_LINES`]), or the edit is an inner attribute
/// or an attribute of a `mod` item, every test header in the file is
/// returned, so an unattributable edit reads as "possibly edited" rather
/// than "not edited" and second-stage pruning stays conservative.
fn attribute_edited_headers(index: &RustIndex, file: &Path, line: usize) -> Vec<(PathBuf, usize)> {
    let Some(facts) = rust_index::find_file_facts(index, file) else {
        return Vec::new();
    };
    let starts = facts
        .functions
        .iter()
        .map(|function| function.start_line)
        .chain(facts.tests.iter().map(|test| test.start_line))
        .collect::<BTreeSet<_>>();
    let Some(next_start) = starts.range(line + 1..).next().copied() else {
        return Vec::new();
    };
    let source_lines = facts.source.lines().collect::<Vec<_>>();
    let every_test_header = || {
        facts
            .tests
            .iter()
            .map(|test| (file.to_path_buf(), test.start_line))
            .collect::<Vec<_>>()
    };
    if gates_a_module(&source_lines, line) {
        return every_test_header();
    }
    if next_start - line > MAX_ATTRIBUTE_PREFIX_LINES {
        // Walk only the bounded prefix; still inside it at the cap means the
        // edit cannot be placed, so stay conservative.
        let mut depth: i64 = 0;
        for number in (next_start - MAX_ATTRIBUTE_PREFIX_LINES..next_start).rev() {
            let trimmed = source_lines.get(number - 1).map_or("", |text| text.trim());
            if depth == 0 && !attribute_prefix_line(trimmed) {
                return Vec::new();
            }
            let Some(balance) = bracket_balance(trimmed) else {
                return every_test_header();
            };
            depth += balance;
        }
        return every_test_header();
    }
    let mut depth: i64 = 0;
    for number in (line..next_start).rev() {
        let Some(text) = number
            .checked_sub(1)
            .and_then(|position| source_lines.get(position))
        else {
            return every_test_header();
        };
        let trimmed = text.trim();
        if depth == 0 && !attribute_prefix_line(trimmed) {
            // `line` sits above the item's attribute prefix.
            return Vec::new();
        }
        let Some(balance) = bracket_balance(trimmed) else {
            return every_test_header();
        };
        depth += balance;
        if depth < 0 {
            return every_test_header();
        }
    }
    if depth != 0 {
        // `line` is inside an attribute whose opening line lies above it.
        let mut probe_depth = depth;
        for number in (1..line).rev().take(MAX_ATTRIBUTE_PREFIX_LINES) {
            let Some(text) = source_lines.get(number - 1) else {
                break;
            };
            let trimmed = text.trim();
            let Some(balance) = bracket_balance(trimmed) else {
                break;
            };
            probe_depth += balance;
            if probe_depth == 0 && trimmed.starts_with("#[") {
                return vec![(file.to_path_buf(), next_start)];
            }
            if probe_depth < 0 {
                break;
            }
        }
        return every_test_header();
    }
    vec![(file.to_path_buf(), next_start)]
}

/// A line that can sit, at bracket depth zero, in an item's attribute
/// prefix: blank, a line or block comment, an attribute opener, or a line
/// closing a bracket (an attribute closer, possibly with a trailing comment).
/// Reading a non-attribute line with `]` as prefix only over-credits a test
/// as edited, which keeps pruning conservative.
fn attribute_prefix_line(trimmed: &str) -> bool {
    trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
        || trimmed.ends_with("*/")
        || trimmed.starts_with("#[")
        || trimmed.contains(']')
}

/// `]` minus `[` on one line, read upward. Brackets inside a string literal
/// or after a `//` comment marker do not count, so `doc = "see [docs"` or a
/// trailing `// see [1` cannot close an attribute early. `None` when the line
/// opens a raw string (`r"`, `r#"`), whose end this line scan cannot find.
fn bracket_balance(trimmed: &str) -> Option<i64> {
    let mut balance: i64 = 0;
    let mut in_string = false;
    let mut escaped = false;
    let mut previous = ' ';
    for character in trimmed.chars() {
        if in_string {
            match (escaped, character) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match character {
            '/' if previous == '/' => break,
            '"' if previous == 'r' || previous == '#' => return None,
            '"' => in_string = true,
            ']' => balance += 1,
            '[' => balance -= 1,
            _ => {}
        }
        previous = character;
    }
    Some(balance)
}

/// True when `line` is an inner attribute (`#![...]`) or an attribute of a
/// `mod` item: such an edit can gate every test in the file (for example
/// `#[cfg(test)]` above `mod tests {`), so it is not placed on one test.
fn gates_a_module(source_lines: &[&str], line: usize) -> bool {
    let text_at = |number: usize| {
        number
            .checked_sub(1)
            .and_then(|position| source_lines.get(position))
            .map_or("", |text| text.trim())
    };
    let changed = text_at(line);
    if changed.starts_with("#![") {
        return true;
    }
    if !changed.starts_with("#[") {
        return false;
    }
    (line + 1..=line + MAX_ATTRIBUTE_PREFIX_LINES)
        .map(text_at)
        .find(|text| !text.is_empty() && !text.starts_with("#[") && !text.starts_with("//"))
        .is_some_and(|text| {
            text.trim_start_matches("pub(crate) ")
                .trim_start_matches("pub(super) ")
                .trim_start_matches("pub ")
                .starts_with("mod ")
        })
}

/// #11400: the returned expressions a changed `const` reaches, as
/// `(file, line)`. Read from the diff probe pipeline `ripr check` runs (the
/// probes `retarget_changed_const_readers` marks), so `ripr repair` counts
/// exactly the code `ripr check` names as the change. Only Rust files whose
/// added lines declare a constant are indexed; an index that does not build
/// reads as none.
pub(crate) fn changed_const_reader_return_lines(
    root: &Path,
    files: &[ChangedFile],
    test_harnesses: &[crate::config::TestHarnessRegistration],
) -> Vec<(PathBuf, usize, String)> {
    let declaring = files
        .iter()
        .filter(|file| file.path.extension().is_some_and(|ext| ext == "rs"))
        .filter(|file| {
            file.added_lines
                .iter()
                .any(|line| crate::domain::declared_const_name(&line.text).is_some())
        })
        .collect::<Vec<_>>();
    if declaring.is_empty() {
        return Vec::new();
    }
    // Only the declaring files. Each retarget guard reads the declaring
    // file's own facts, which check's index always holds, and the
    // workspace-wide rules (`name_confined`) read the raw files from disk in
    // both commands, never an index. A function's composed test-only role
    // does come from the other indexed files, so this narrower index can
    // emit a return line that check would not (a reader check sees as
    // test-only). That is harmless: the repair inventory drops test-only
    // owners, so neither command starts there.
    let paths = declaring
        .iter()
        .map(|file| file.path.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let Ok(index) = rust_index::build_index(root, &paths) else {
        return Vec::new();
    };
    declaring
        .into_iter()
        .flat_map(|file| {
            // The same reading of the diff as `check` (#21997).
            let realigned = probes::realign_function_ends(file, &index);
            probes::probes_for_file_with_relations(root, &realigned, &index, test_harnesses)
                .into_iter()
                .filter(|seeded| seeded.const_reader)
                .map(|seeded| {
                    (
                        file.path.clone(),
                        seeded.probe.location.line,
                        seeded.probe.expression.clone(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn sorted_owners(mut owners: Vec<ChangedLineOwner>) -> Vec<ChangedLineOwner> {
    owners.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then_with(|| left.line.cmp(&right.line))
            .then_with(|| left.owner.cmp(&right.owner))
    });
    owners.dedup();
    owners
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "Test fixture builders use unwrap on fs operations against fresh temp dirs; receipted via policy/no-panic-allowlist.toml entries for crates/ripr/src/analysis/mod.rs."
)]
mod tests;

pub(crate) mod git_candidate_execution;

#[cfg(test)]
mod git_candidate_entry_tests;

#[cfg(test)]
pub(crate) use pipeline::diff_pipeline_entry_count;
#[cfg(test)]
pub(crate) use pipeline::injected_adapter_panic;
pub(crate) use ripr_contract::analysis::input_boundary;

pub(crate) use workspace::cargo_input_identity;
