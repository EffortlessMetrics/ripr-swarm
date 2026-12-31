#[cfg(any(feature = "lang-perl", feature = "lang-python"))]
use super::language::LanguageAdapter;
#[cfg(feature = "lang-perl")]
use super::language::PerlAdapter;
#[cfg(feature = "lang-python")]
use super::language::PythonAdapter;
#[cfg(feature = "lang-typescript")]
use super::language::TypeScriptAdapter;
use super::language::{
    DiffCoverage, LanguageDiffResult, LanguageId, LanguageRepoResult, PartialDiffScope,
    RustAdapter, diff_limit_env, is_script_language, positive_limit_from_env, route,
    unanalyzed_source_language,
};
use super::{
    AnalysisOptions, AnalysisResult, LanguageRun, LanguageRunStatus, PreviewLanguageAdvisory, diff,
    preview_family_names, sort, summary,
};
use crate::analysis::cancellation;
use crate::analysis::committed_source;
use crate::analysis::diff_scope_filter::{DiffIntake, DiffScopeFilter, LetterCaseMisses};

use crate::analysis::diff_intake_disclosure::{
    BINARY_SOURCE_RECOVERY, DELETED_SOURCE_RECOVERY, LFS_POINTER_SOURCE_RECOVERY,
    binary_rendered_source_paths, binary_source_detail, deleted_files_disclosure,
    deleted_path_text, deleted_source_detail, is_deleted_source, is_lfs_pointer_source,
    lfs_pointer_source_detail,
};
use crate::analysis::language_outcome::{
    DiffLanguageAggregate, LanguageAggregate, LanguageAnalysisOutcomeV1, diff_scope_label,
};
use crate::analysis::trybuild_fixtures;
use crate::analysis_outcome::{
    AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcome,
    AnalysisOutcomeCounts, AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::config::OraclePolicy;
use crate::core_error::CoreError;
use crate::domain::Finding;
use crate::terminal_text::terminal_safe;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Whether a language id corresponds to a preview adapter.
///
/// Only Rust is stable. TypeScript/JavaScript and Python are preview per
/// RIPR-SPEC-0026.
fn is_preview_language(language: LanguageId) -> bool {
    matches!(
        language,
        LanguageId::TypeScript | LanguageId::JavaScript | LanguageId::Python | LanguageId::Perl
    )
}

/// Whether a repo-mode run may retain preview-language evidence when Rust
/// fails. Rust-only runs still propagate infra-class failures (#11132).
fn repo_includes_preview_languages(languages: &[LanguageId]) -> bool {
    languages.iter().copied().any(is_preview_language)
}

const REPO_SCOPE_OVERSIZED_PREFIX: &str = "repo_scope_oversized:";
const PARTIAL_BUDGET_INVALID_PREFIX: &str = "partial_budget_invalid:";

/// Hard Rust repo guards stay top-level refusals even when preview languages
/// are selected; they are not degradable adapter failures (#6470, #2109).
fn rust_repo_err_must_propagate(reason: &str) -> bool {
    let reason = reason.trim_start();
    reason.starts_with(REPO_SCOPE_OVERSIZED_PREFIX)
        || reason.starts_with(PARTIAL_BUDGET_INVALID_PREFIX)
}

/// Status for a recoverable Rust repo adapter failure in a mixed run. Rust
/// was invoked, so the run is `Failed`, not preview-style `Unavailable`.
fn rust_repo_run_status_for_err(reason: &str) -> LanguageRunStatus {
    let _ = reason;
    LanguageRunStatus::Failed
}

/// Reason prefix for a language adapter that panicked mid-run (#11132).
///
/// A panic or unwind inside an adapter, or inside an AST consumer it drives
/// (including rayon workers, which re-raise on the calling thread), must not
/// end the process. Native stack exhaustion is a signal, not an unwind, and
/// cannot be caught here: the per-language pre-parse nesting budgets keep
/// that class out of the parsers.
pub(crate) const ADAPTER_PANIC_REASON_PREFIX: &str = "static limit adapter_panicked: ";

/// Run one language adapter call so a panic becomes a typed `Err`.
///
/// The `Err` rides the existing per-language failure channel: a preview
/// language is recorded as a `Failed` `LanguageRun` with the sibling
/// languages' findings intact, and a Rust failure propagates as the typed
/// analysis failure it already was. The adapter's output is discarded
/// whole, never partially merged, so a contained failure can never carry
/// findings, let alone an actionable repair signal. The panic payload is
/// not echoed: it can quote repository text, and the installed panic hook
/// has already reported it on stderr.
fn contain_adapter_panic<T, E: From<String>>(
    options: &AnalysisOptions,
    language: LanguageId,
    run: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let contained = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        #[cfg(test)]
        injected_adapter_panic::fire(&options.root, language);
        run()
    }));
    #[cfg(not(test))]
    let _ = options;
    match contained {
        Ok(result) => result,
        Err(_payload) => Err(E::from(format!(
            "{ADAPTER_PANIC_REASON_PREFIX}the {} adapter stopped on an internal error while analyzing this workspace; its findings are unavailable for this run",
            language.as_str()
        ))),
    }
}

/// Test-only fault injection for [`contain_adapter_panic`] (#11132): raise a
/// panic inside the adapter call for an armed `(root, language)`, so tests
/// drive the production containment through check, pilot, LSP and MCP.
/// Keyed by workspace root so concurrent tests never see each other's arming.
#[cfg(test)]
#[path = "pipeline/injected_adapter_panic_tests.rs"]
pub(crate) mod injected_adapter_panic;

#[cfg(test)]
static DIFF_PIPELINE_ENTRIES: std::sync::Mutex<
    std::collections::BTreeMap<std::path::PathBuf, usize>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Test-only capture of the last internal per-language aggregate for a root,
/// so tests can inspect it without any production field exposing it.
#[cfg(test)]
static DIFF_AGGREGATES: std::sync::Mutex<
    std::collections::BTreeMap<std::path::PathBuf, DiffLanguageAggregate>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Test-only capture of the last repo-mode aggregate for a root.
#[cfg(test)]
static REPO_AGGREGATES: std::sync::Mutex<
    std::collections::BTreeMap<std::path::PathBuf, DiffLanguageAggregate>,
> = std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Changed-file counts per routed language wire label, JavaScript-family
/// files counted apart from TypeScript. Path routing only: it needs no
/// adapter, so it names the languages a diff touched whether or not their
/// adapter ran.
fn routed_changed_file_counts(
    files: &[diff::ChangedFile],
) -> std::collections::BTreeMap<&'static str, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for file in files {
        let Some(language) = route(&file.path) else {
            continue;
        };
        let label = if language == LanguageId::TypeScript && is_javascript_family_path(&file.path) {
            LanguageId::JavaScript.as_str()
        } else {
            language.as_str()
        };
        *counts.entry(label).or_insert(0) += 1;
    }
    counts
}

/// Language labels the changed files route to, with JavaScript-family files
/// kept apart from TypeScript (the one adapter reads both, the outcomes do
/// not fold them).
fn routed_outcome_labels(files: &[diff::ChangedFile]) -> BTreeSet<String> {
    files
        .iter()
        .filter_map(|file| {
            route(&file.path).map(|language| {
                if language == LanguageId::TypeScript && is_javascript_family_path(&file.path) {
                    LanguageId::JavaScript.as_str().to_string()
                } else {
                    language.as_str().to_string()
                }
            })
        })
        .collect()
}

/// Changed-file counts per language label whose preview adapter is not
/// compiled in (JavaScript-family files counted apart from TypeScript).
fn uncompiled_preview_file_counts(
    files: &[diff::ChangedFile],
) -> std::collections::BTreeMap<&'static str, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for file in files {
        let Some(language) = route(&file.path) else {
            continue;
        };
        if !is_preview_language(language) || language == LanguageId::Perl || language.is_available()
        {
            continue;
        }
        let label = if is_javascript_family_path(&file.path) {
            LanguageId::JavaScript.as_str()
        } else {
            language.as_str()
        };
        *counts.entry(label).or_default() += 1;
    }
    counts
}

/// Changed files routed to each language in `configured` (languages this
/// binary lacks that an inherited config lists, or that project detection
/// found under a list-less config), in diff order.
fn uncompiled_configured_paths(
    files: &[diff::ChangedFile],
    configured: &[LanguageId],
) -> Vec<(LanguageId, Vec<String>)> {
    let mut paths: Vec<(LanguageId, Vec<String>)> = Vec::new();
    for file in files {
        let Some(language) = route(&file.path) else {
            continue;
        };
        if !configured.contains(&language) || language.is_available() {
            continue;
        }
        let path = file.path.to_string_lossy().replace('\\', "/");
        match paths.iter_mut().find(|(entry, _)| *entry == language) {
            Some((_, listed)) => listed.push(path),
            None => paths.push((language, vec![path])),
        }
    }
    paths
}

fn uncompiled_configured_limitation(
    language: LanguageId,
    paths: &[String],
) -> Result<AnalysisLimitation, String> {
    let feature = language.required_feature();
    AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageAdapterUnavailable,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::EnableLanguage,
            format!(
                "Rebuild ripr with Cargo feature `{feature}` to analyze these files, as ripr.toml or project detection selects {} for this run, and re-run the analysis.",
                language.as_str()
            ),
        )?,
    )
    .with_affected_items(paths.len() as u64)?
    .with_detail(format!(
        "{} changed {} file(s), but this ripr binary was built without Cargo feature `{feature}`, so they were not analyzed: {}",
        language.as_str(),
        paths.len(),
        bounded_path_listing(paths)
    ))
}

/// Typed limitation kinds as stable wire labels, in adapter order.
fn limitation_kind_labels(limitations: &[AnalysisLimitation]) -> Vec<String> {
    // An advisory disclosure does not scope the language run down, so it must
    // not read as a partial language outcome.
    limitations
        .iter()
        .filter(|limitation| !limitation.kind.is_advisory_disclosure())
        .map(|limitation| limitation.kind.as_str().to_string())
        .collect()
}

#[cfg(test)]
pub(crate) fn diff_pipeline_entry_count(root: &std::path::Path) -> Result<usize, String> {
    let counts = DIFF_PIPELINE_ENTRIES
        .lock()
        .map_err(|_poisoned| "diff pipeline counter lock poisoned")?;
    Ok(counts.get(root).copied().unwrap_or(0))
}

pub(crate) fn run_diff_pipeline_with_oracle_policy(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[LanguageId],
) -> Result<AnalysisResult, CoreError> {
    run_diff_pipeline_with_oracle_policy_and_rust_config(
        options,
        oracle_policy,
        languages,
        &crate::config::RustLanguageConfig::default(),
        &crate::config::LanguagesConfig::default(),
        DiffIntake {
            perl_cache_dir: None,
            scope: &DiffScopeFilter::default(),
            on_rust_workspace_index_ready: None,
        },
    )
}

pub(crate) fn run_diff_pipeline_with_oracle_policy_and_rust_config(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[LanguageId],
    rust_config: &crate::config::RustLanguageConfig,
    language_config: &crate::config::LanguagesConfig,
    // Repository-relative configured `[perl].cache_dir`, when one is set;
    // the intake exclusion also covers that writer base (#8751).
    intake: DiffIntake<'_>,
) -> Result<AnalysisResult, CoreError> {
    #[cfg(test)]
    {
        let mut counts = DIFF_PIPELINE_ENTRIES
            .lock()
            .map_err(|_poisoned| "diff pipeline counter lock poisoned".to_string())?;
        *counts.entry(options.root.clone()).or_default() += 1;
    }
    // Immutable Git candidate subject (#3237 / #3277): resolve the
    // bound identity through object plumbing, derive the exact
    // base→candidate diff, and analyze the materialized candidate root.
    // The worktree, index, `--diff` file, and `base` are never consulted
    // (the binding layer already rejects those combinations).
    if let Some(subject) = options.git_candidate.as_ref() {
        let resolved = super::git_candidate_execution::resolve(subject, options.git_timeout)
            .map_err(|error| error.to_string())?;
        // #10796: the candidate subject is the requested input source; the
        // exact-tree identity below is what a deadline refusal may echo.
        super::publish_input_source_fact(super::InputSource::GitCandidate);
        if crate::stderr_diagnostics() {
            eprintln!(
                "ripr: immutable git candidate resolved: {}",
                super::git_candidate_execution::subject_identity(&resolved)
            );
        }
        let subject_identity_outcome = crate::analysis_outcome::GitCandidateSubjectIdentity {
            subject_kind: "tree_to_tree".to_string(),
            base_tree: resolved.base_tree.clone(),
            candidate_tree: resolved.candidate_tree.clone(),
            diff_identity: format!(
                "sha256:{}",
                Sha256::digest(resolved.diff.as_bytes()).iter().fold(
                    String::new(),
                    |mut acc, byte| {
                        use std::fmt::Write as _;
                        let _ = write!(acc, "{byte:02x}");
                        acc
                    }
                )
            ),
        };
        let candidate_options = AnalysisOptions {
            root: resolved.root.clone(),
            base: None,
            diff_file: None,
            git_candidate: None,
            resolved_subject_identity: Some(subject_identity_outcome),
            ..options.clone()
        };
        cancellation::checkpoint()?;
        let mut result = run_pipeline_for_diff_text_with_language_config(
            &candidate_options,
            oracle_policy,
            languages,
            rust_config,
            language_config,
            intake,
            &resolved.diff,
        )?;
        // #3279 R4: finding locations name the user's repository, not
        // the ephemeral materialization directory — the temp root is
        // machine-local and unreplayable. The relative path inside the
        // candidate tree is unchanged; only the prefix is rebased from
        // the materialized root back to the named repository root at
        // the same seam that set it.
        rebase_finding_paths_to_repository(&mut result, &resolved.root, &options.root);
        return Ok(result);
    }
    let loaded = diff::load_diff_with_effective_base_core(
        &options.root,
        options.base.as_deref(),
        options.diff_file.as_ref(),
        options.git_timeout,
    )?;
    // #10796: publish only what this completed load actually resolved; a
    // supplied diff ignores `base`, so its base facts stay unavailable.
    super::publish_loaded_input_facts(
        if options.diff_file.is_some() {
            super::InputSource::SuppliedDiff
        } else {
            super::InputSource::Committed
        },
        &loaded,
    );
    cancellation::checkpoint()?;
    // A committed-history diff names lines as they exist at HEAD, so the
    // adapters must read HEAD content for tracked files with uncommitted
    // edits. `--diff` input (no effective base) keeps reading the tree.
    let overlay = match loaded.effective_base {
        Some(_) => committed_history_overlay(options)?,
        None => None,
    };
    cancellation::checkpoint()?;
    // #7292: the analyzed-revisions resolution reads the repository without
    // depending on the analysis result. Run it on a worker thread DURING
    // the analysis instead of serially after it, so the probe processes'
    // wall time stops extending every live-repository refresh. The same
    // probe runs with the same inputs; a failed worker reads as the
    // resolver's own absent outcome (best-effort naming, per contract).
    // The worker carries this attempt's cancellation token, and the
    // analysis result is evaluated only after the join, so a worker panic
    // cannot ride the scope destructor through an early error return.
    let probe_base = loaded.effective_base.clone();
    let loaded_base_commit = loaded.resolved_base_commit.clone();
    let loaded_head_commit = loaded.resolved_head_commit.clone();
    let probe_token = cancellation::current_token();
    std::thread::scope(|scope| {
        let probes = probe_base.as_deref().map(|base| {
            scope.spawn(move || {
                cancellation::with_optional_token(probe_token.as_ref(), || {
                    // The loader already resolved the base commit while
                    // verifying it; reuse that id instead of spawning the
                    // identical `rev-parse` again (#7716). A committed-history
                    // diff runs `git diff <base>...HEAD`, so its merge base
                    // was never computed by the loader and the probe keeps
                    // deriving it (passing `None`).
                    diff::resolve_analyzed_revisions(
                        &options.root,
                        base,
                        false,
                        options.git_timeout,
                        loaded_base_commit.as_deref(),
                        None,
                        loaded_head_commit.as_deref(),
                    )
                })
            })
        });
        let from_head = loaded.effective_base.is_some();
        let result = committed_source::with_overlay(overlay.clone(), || {
            super::linguist_attributes::with_attributes_from_head(from_head, || {
                run_pipeline_for_diff_text_with_language_config(
                    options,
                    oracle_policy,
                    languages,
                    rust_config,
                    language_config,
                    intake,
                    &loaded.text,
                )
            })
        });
        let analyzed_revisions = match probes {
            Some(handle) => handle.join().ok(),
            None => None,
        };
        let mut result = result?;
        if let Some(overlay) = overlay {
            result.uncommitted_source_paths = overlay.dirty_source_paths();
            result.untracked_source_paths = overlay.untracked_source_paths();
            result.ignored_source_paths = overlay.ignored_source_paths();
            drop_never_analyzed_untracked_paths(&mut result, language_config);
        }
        result.analyzed_revisions = analyzed_revisions;
        diff::merge_head_commit_naming_limitation(&mut result)?;
        bind_effective_base(&mut result, loaded.effective_base)?;
        Ok(result)
    })
}

/// Build the committed-content overlay for a committed-history diff.
fn committed_history_overlay(
    options: &AnalysisOptions,
) -> Result<Option<std::sync::Arc<committed_source::CommittedSourceOverlay>>, CoreError> {
    let Some(overlay) = committed_source::probe(&options.root, options.git_timeout)? else {
        return Ok(None);
    };
    if crate::stderr_diagnostics()
        && let Some(message) =
            committed_dirty_disclosure(&overlay.dirty_paths().collect::<Vec<_>>())
    {
        eprintln!("{}", terminal_safe(message));
    }
    Ok(Some(std::sync::Arc::new(overlay)))
}

/// An overlay can exist with no dirty path (ignored files, or an unverified
/// superproject), and then there is nothing to name.
fn committed_dirty_disclosure(dirty: &[&str]) -> Option<String> {
    (!dirty.is_empty()).then(|| {
        format!(
            "ripr: committed-history diff; reading HEAD content for {} tracked file(s) with uncommitted changes: {}",
            dirty.len(),
            // Each name stays on this one stderr line.
            dirty
                .iter()
                .map(|path| crate::terminal_text::prose_path_text(path))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

pub(crate) fn run_worktree_pipeline_with_oracle_policy_and_rust_config(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[LanguageId],
    rust_config: &crate::config::RustLanguageConfig,
    language_config: &crate::config::LanguagesConfig,
    // Repository-relative configured `[perl].cache_dir`, when one is set;
    // the intake exclusion also covers that writer base (#8751).
    intake: DiffIntake<'_>,
    disclosure_probes: super::DisclosureProbes,
) -> Result<AnalysisResult, CoreError> {
    if options.diff_file.is_some() {
        return Err("worktree diff mode cannot be combined with --diff"
            .to_string()
            .into());
    }
    // #3237/#3277: the immutable subject's contract is exact-tree diff
    // semantics. Worktree mode analyzes the live tree by definition, so
    // a subject input must fail closed here rather than silently fall
    // back to worktree bytes (review blocker: the bound subject was
    // previously ignored in this mode).
    if options.git_candidate.is_some() {
        return Err(crate::domain::GitCandidateSubjectError::ExecutionFailed {
            detail: "git candidate subjects are diff-semantics inputs; worktree mode cannot execute them"
                .to_string(),
        }
        .to_string()
        .into());
    }
    let loaded = diff::load_worktree_diff_with_effective_base_core(
        &options.root,
        options.base.as_deref(),
        options.git_timeout,
    )?;
    // #10796: the working-tree load completed and holds this diff's base and
    // merge-base origin; publish them for a possible deadline refusal.
    super::publish_loaded_input_facts(super::InputSource::WorkingTree, &loaded);
    cancellation::checkpoint()?;
    // #7716: consumers that render neither the untracked-routed-files
    // naming (RIPR-SPEC-0116) nor the analyzed-revisions naming (#5997) —
    // the LSP diagnostics refresh — run no probe worker at all. The
    // #7292 overlap hides the probes behind the analysis only while the
    // analysis keeps the cores; on a loaded host the worker loses that
    // race and the join extends every refresh by the probes' full wall
    // time (measured: four git children, ~2.2s of the didOpen →
    // first-publish window). The revisions field stays empty here, which
    // is honest because this consumer never renders it; the check output
    // surfaces (CLI, MCP) keep `Run` and their disclosures. The untracked
    // naming is filled inline only for an empty scope (#20388), the one
    // case this consumer renders it.
    if disclosure_probes != super::DisclosureProbes::Run {
        let mut result = run_pipeline_for_diff_text_with_language_config(
            options,
            oracle_policy,
            languages,
            rust_config,
            language_config,
            intake,
            &loaded.text,
        )?;
        if disclosure_probes == super::DisclosureProbes::UntrackedOnEmptyScope {
            name_untracked_paths_of_empty_scope(&mut result, options, language_config);
        }
        bind_effective_base(&mut result, loaded.effective_base)?;
        return Ok(result);
    }
    // #7292: the untracked-routed-files probe and the analyzed-revisions
    // resolution read the repository without depending on the analysis
    // result. Run them on a worker thread DURING the analysis instead of
    // serially after it: a whole-tree analysis takes seconds while the
    // probes are a handful of short git processes, so serializing them
    // after the analysis added their full wall time to every refresh. The
    // same probes run with the same inputs and failure semantics; only
    // their placement moves. The worker carries this attempt's cancellation
    // token so a superseded refresh cancels its git children instead of
    // waiting out their deadline, and the analysis result is evaluated only
    // after the join, so a worker panic cannot ride the scope destructor
    // through an early error return.
    let probe_base = loaded.effective_base.clone();
    let loaded_base_commit = loaded.resolved_base_commit.clone();
    let loaded_head_commit = loaded.resolved_head_commit.clone();
    let loaded_merge_base = loaded.merge_base_origin.clone();
    let probe_token = cancellation::current_token();
    // #7716 review: capture THIS invocation's test observer on the invoking
    // thread, before the worker exists. Ordinary `Run` invocations running
    // in sibling test threads have no observer registered, so their workers
    // can never signal (or be waited on by) this test's seam — the seam is
    // invocation-scoped, not process-global (#7799).
    #[cfg(test)]
    let probe_worker_observer = current_probe_worker_observer();
    #[cfg(test)]
    let observer_for_worker = probe_worker_observer.clone();
    std::thread::scope(|scope| {
        let probes = scope.spawn(move || {
            cancellation::with_optional_token(probe_token.as_ref(), || {
                #[cfg(test)]
                if let Some(observer) = observer_for_worker.as_ref() {
                    observer.observe_worker_started();
                }
                // RIPR-SPEC-0116: the working-tree diff covers tracked files
                // only; name the untracked routed files it cannot contain so
                // the output can say so. #7467: gitignored routed files are
                // excluded from both diffs, so they are named the same way.
                let excluded = committed_source::untracked_and_ignored_routed_paths(
                    &options.root,
                    options.git_timeout,
                );
                let analyzed = probe_base.as_deref().map(|base| {
                    // The loader already resolved the base commit and this
                    // diff's merge-base origin; reuse both instead of
                    // spawning the identical probes again (#7716).
                    diff::resolve_analyzed_revisions(
                        &options.root,
                        base,
                        true,
                        options.git_timeout,
                        loaded_base_commit.as_deref(),
                        loaded_merge_base.as_deref(),
                        loaded_head_commit.as_deref(),
                    )
                });
                (excluded, analyzed)
            })
        });
        #[cfg(test)]
        wait_for_probe_worker_for_test(probe_worker_observer.as_deref());
        let result = run_pipeline_for_diff_text_with_language_config(
            options,
            oracle_policy,
            languages,
            rust_config,
            language_config,
            intake,
            &loaded.text,
        );
        let (excluded, analyzed) = match probes.join() {
            Ok(pair) => pair,
            // A panicked probe worker fails closed exactly like a failed
            // probe: the exclusion disclosure refuses the run and the
            // revision naming stays absent.
            Err(_) => (
                Err("untracked-routed-files probe worker panicked"
                    .to_string()
                    .into()),
                None,
            ),
        };
        let mut result = result?;
        let (untracked, ignored) = excluded?;
        result.untracked_source_paths = untracked;
        result.ignored_source_paths = ignored;
        drop_never_analyzed_untracked_paths(&mut result, language_config);
        result.analyzed_revisions = analyzed;
        diff::merge_head_commit_naming_limitation(&mut result)?;
        bind_effective_base(&mut result, loaded.effective_base)?;
        Ok(result)
    })
}

/// #20388: an empty analysis scope on a working-tree read names the untracked
/// routed files, the input the tracked-only diff cannot contain. Runs inline
/// after the analysis, only for an empty-scope outcome, so a run that did
/// real analysis work pays nothing. A status read that fails leaves the list
/// empty: the consumer then keeps its generic not-all-clear sentence, which
/// makes no claim about untracked files either way.
fn name_untracked_paths_of_empty_scope(
    result: &mut AnalysisResult,
    options: &AnalysisOptions,
    language_config: &crate::config::LanguagesConfig,
) {
    let empty_scope = result
        .analysis_outcome
        .as_ref()
        .is_some_and(|outcome| outcome.kind.is_empty_scope());
    if !empty_scope {
        return;
    }
    if let Ok((untracked, _ignored)) =
        committed_source::untracked_and_ignored_routed_paths(&options.root, options.git_timeout)
    {
        result.untracked_source_paths = untracked;
        drop_never_analyzed_untracked_paths(result, language_config);
    }
}

/// #7292/#7716 test seam, invocation-scoped: the probe-worker observer the
/// driving test installs on its own thread. The worktree pipeline captures
/// the observer from the invoking thread before spawning the worker, so a
/// worker signals only the observer of the invocation that spawned it — an
/// ordinary parallel `Run` test registers nothing, and its worker can never
/// satisfy (or be waited on by) another test's seam. This replaces the
/// earlier process-global flag pair, whose unconditional worker-body store
/// let sibling `Run` invocations flip a no-worker test's "never started"
/// assertion (P1 review on #7757, reproduction in #7799).
#[cfg(test)]
#[derive(Default)]
pub(crate) struct ProbeWorkerObserver {
    /// When set, the pipeline's analysis phase spins (bounded) until the
    /// worker of THIS invocation reports started — the pre-overlap behavior
    /// left it unset for the whole bound and failed the overlap test.
    wait_for_worker: std::sync::atomic::AtomicBool,
    worker_started: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
impl ProbeWorkerObserver {
    /// An observer whose test requires the probes to overlap the analysis.
    pub(crate) fn demanding_overlap() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            wait_for_worker: std::sync::atomic::AtomicBool::new(true),
            worker_started: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// An observer that only records whether this invocation's worker
    /// started; the pipeline never waits on it.
    pub(crate) fn observe_only() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self::default())
    }

    fn observe_worker_started(&self) {
        self.worker_started
            .store(true, std::sync::atomic::Ordering::Release);
    }

    /// Whether the worker of the observed invocation started.
    pub(crate) fn worker_started(&self) -> bool {
        self.worker_started
            .load(std::sync::atomic::Ordering::Acquire)
    }

    fn wait_requested(&self) -> bool {
        self.wait_for_worker
            .load(std::sync::atomic::Ordering::Acquire)
    }
}

thread_local! {
    /// Deferred user-visible disclosures for the current analysis thread. While
    /// a capture is installed, [`disclose!`] buffers instead of printing so a
    /// caller that may discard the run (the last-commit fallback retry) prints
    /// them only if it keeps the result (#15330).
    static DEFERRED_DISCLOSURES: std::cell::RefCell<Option<Vec<String>>> =
        const { std::cell::RefCell::new(None) };
}

/// Which part of the repository the range diff behind a [`GitRangeInput`]
/// covers, so an empty one is described by no more than it showed.
#[derive(Clone, Copy)]
pub(crate) enum GitRangeScope {
    /// `ripr diff`: the diff is `--relative` to the analyzed root.
    AnalyzedRoot,
    /// `ripr pr-evidence`: the diff is not narrowed by `--root`.
    WholeRepository,
}

/// The Git range behind the diff file of a run, when ripr itself wrote that
/// file from Git (`ripr diff`, `ripr pr-evidence`). The caller never passed
/// `--diff`, so disclosures must not name it (#20513).
#[derive(Clone)]
struct GitRangeInput {
    base: String,
    head: String,
    scope: GitRangeScope,
    /// The `--root` the caller typed, carried into suggested commands.
    root: Option<String>,
}

thread_local! {
    static GIT_RANGE_INPUT: std::cell::RefCell<Option<GitRangeInput>> =
        const { std::cell::RefCell::new(None) };
}

/// Restores the previous range on drop, so an unwinding `work` cannot leave
/// this thread describing later runs with a stale range.
struct RestoreGitRangeInput(Option<GitRangeInput>);

impl Drop for RestoreGitRangeInput {
    fn drop(&mut self) {
        GIT_RANGE_INPUT.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

/// Run `work` with its diff file described as the Git range `base...head`.
pub(crate) fn with_git_range_input<T>(
    base: &str,
    head: &str,
    scope: GitRangeScope,
    root: Option<&str>,
    work: impl FnOnce() -> T,
) -> T {
    let input = GitRangeInput {
        base: base.to_string(),
        head: head.to_string(),
        scope,
        root: root.map(str::to_string),
    };
    let _restore =
        RestoreGitRangeInput(GIT_RANGE_INPUT.with(|slot| slot.borrow_mut().replace(input)));
    work()
}

/// Print one analysis disclosure on stderr, or buffer it under
/// [`capture_disclosures`].
pub(crate) fn emit_disclosure(message: String) {
    let unbuffered = DEFERRED_DISCLOSURES.with(|slot| match slot.borrow_mut().as_mut() {
        Some(buffer) => {
            buffer.push(message);
            None
        }
        None => Some(message),
    });
    if let Some(message) = unbuffered {
        eprintln!("{message}");
    }
}

macro_rules! disclose {
    ($($arg:tt)*) => {
        emit_disclosure(format!($($arg)*))
    };
}

/// Run `work`, buffering the disclosures it would print on stderr and
/// returning them beside its result. The caller prints them only when it
/// adopts the result.
pub(crate) fn capture_disclosures<T>(work: impl FnOnce() -> T) -> (T, Vec<String>) {
    let previous = DEFERRED_DISCLOSURES.with(|slot| slot.borrow_mut().replace(Vec::new()));
    let result = work();
    let captured = DEFERRED_DISCLOSURES
        .with(|slot| std::mem::replace(&mut *slot.borrow_mut(), previous))
        .unwrap_or_default();
    (result, captured)
}

#[cfg(test)]
thread_local! {
    static PROBE_WORKER_OBSERVER: std::cell::RefCell<
        Option<std::sync::Arc<ProbeWorkerObserver>>,
    > = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn current_probe_worker_observer() -> Option<std::sync::Arc<ProbeWorkerObserver>> {
    PROBE_WORKER_OBSERVER.with(|slot| slot.borrow().clone())
}

/// Owned registration of an observer for the installing test's thread; the
/// registration is removed on drop, including through `?` early returns, so
/// a failed test cannot leak its observer into later invocations.
#[cfg(test)]
pub(crate) struct ProbeWorkerObserverGuard;

#[cfg(test)]
impl ProbeWorkerObserverGuard {
    pub(crate) fn install(observer: std::sync::Arc<ProbeWorkerObserver>) -> Self {
        PROBE_WORKER_OBSERVER.with(|slot| *slot.borrow_mut() = Some(observer));
        Self
    }
}

#[cfg(test)]
impl Drop for ProbeWorkerObserverGuard {
    fn drop(&mut self) {
        PROBE_WORKER_OBSERVER.with(|slot| *slot.borrow_mut() = None);
    }
}

/// How long the overlap seam waits for this invocation's worker. A
/// pre-overlap regression keeps the worker unstarted for the whole bound and
/// fails decisively; the bound is generous because a saturated host can
/// delay the worker's first scheduling by tens of seconds without any
/// overlap regression (#7799 validation).
#[cfg(test)]
const PROBE_WORKER_WAIT_BOUND: std::time::Duration = std::time::Duration::from_mins(2);

#[cfg(test)]
fn wait_for_probe_worker_for_test(observer: Option<&ProbeWorkerObserver>) {
    use std::time::Instant;
    let Some(observer) = observer.filter(|observer| observer.wait_requested()) else {
        return;
    };
    let deadline = Instant::now() + PROBE_WORKER_WAIT_BOUND;
    while !observer.worker_started() && Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Records the base the diff loader used (#3940) in the envelope field and
/// in the typed outcome identity, so both name one resolved value. A
/// scope-less run's outcome identity is built before the loader's default is
/// known; without this it would keep no base while the envelope names the
/// resolved one, and `read_analysis_outcome_artifact_at` rejects that pair.
/// An explicit base is already the identity's base; diff-file and stdin
/// inputs involve no loader base and are left as they are.
fn bind_effective_base(
    result: &mut AnalysisResult,
    effective_base: Option<String>,
) -> Result<(), String> {
    if let (Some(outcome), Some(base)) = (result.analysis_outcome.as_mut(), &effective_base)
        && outcome.identity.base_revision.is_none()
    {
        let mut identity = outcome.identity.clone();
        identity.base_revision = Some(base.clone());
        *outcome = AnalysisOutcome::new(
            outcome.kind,
            identity,
            outcome.counts,
            outcome.limitations.clone(),
        )?;
    }
    result.effective_base = effective_base;
    Ok(())
}

/// The docs-only disclosure message (#2304): `Some(message)` when the diff
/// changed at least one file but none of them routes to a source adapter.
/// An empty result in that case needs the explicit explanation that ripr
/// saw no analyzable source files — never a silent clean-looking zero
/// (#1888). Pure so the disclosure contract is testable without capturing
/// stderr.
fn non_source_disclosure_message(changed_files: &[diff::ChangedFile]) -> Option<String> {
    if changed_files.is_empty() || changed_files.iter().any(|file| route(&file.path).is_some()) {
        return None;
    }
    // Source in a language no adapter reads is not a non-source file: the
    // empty result is a non-claim, never "correct".
    let unanalyzed = changed_files
        .iter()
        .filter_map(|file| unanalyzed_source_language(&file.path))
        .collect::<std::collections::BTreeSet<_>>();
    if !unanalyzed.is_empty() {
        let languages = unanalyzed.into_iter().collect::<Vec<_>>().join(", ");
        return Some(format!(
            "ripr: diff changed source in languages ripr does not analyze ({languages}); \
             no analyzable Rust, TypeScript/JavaScript or Python files found. Those changes were \
             not analyzed, so this empty result is not a clean pass."
        ));
    }
    const MAX_NAMED_PATHS: usize = 3;
    let non_source_count = changed_files.len();
    let mut extensions = std::collections::BTreeSet::new();
    let mut named_paths = std::collections::BTreeSet::new();
    // #4376(b): a path ending in `.` (for example `src/lib.` from a
    // truncated `+++ b/src/lib.rs` header) has an empty extension. Rendering
    // it as `.` hid the parsed value; name the path instead, and never call
    // the empty result correct for it — it is a malformed header, not a
    // genuinely non-source file.
    let mut truncated_paths = std::collections::BTreeSet::new();
    for file in changed_files {
        // A line break in a name must not split the note (#16455).
        let display =
            crate::terminal_text::prose_path_text(&file.path.to_string_lossy().replace('\\', "/"));
        match file.path.extension().and_then(|ext| ext.to_str()) {
            Some("") => {
                truncated_paths.insert(display.clone());
                named_paths.insert(display);
            }
            Some(ext) => {
                extensions.insert(format!(".{}", crate::terminal_text::prose_path_text(ext)));
            }
            None => {
                named_paths.insert(display);
            }
        }
    }
    let mut summary: Vec<String> = extensions.into_iter().collect();
    let named_count = named_paths.len();
    summary.extend(named_paths.into_iter().take(MAX_NAMED_PATHS));
    if named_count > MAX_NAMED_PATHS {
        summary.push(format!(
            "{} more extensionless path(s)",
            named_count - MAX_NAMED_PATHS
        ));
    }
    let summary = summary.join(", ");
    if truncated_paths.is_empty() {
        // #11396: the stderr note is the only disclosure JSON and explicit-scope
        // runs get, so it keeps the non-claim in plain words; the human headline
        // adds the verdict for the default scope.
        return Some(format!(
            "ripr: diff contained {non_source_count} non-source file(s) ({summary}). Nothing was analyzed, so this says nothing about whether changed behavior is tested."
        ));
    }
    let listed = truncated_paths
        .iter()
        .take(MAX_NAMED_PATHS)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let verdict = format!(
        "Path(s) ending in `.` with no extension ({listed}) usually mean a truncated \
         `+++` header, so this empty result is not a clean pass — verify the diff input."
    );
    Some(format!(
        "ripr: diff contained {non_source_count} non-source file(s) ({summary}); \
         no analyzable Rust, TypeScript/JavaScript or Python files found. {verdict}"
    ))
}

/// #4376(a): the typed limitation for Rust changed files that the effective
/// `[languages].enabled` set excluded. `None` when Rust is enabled or the diff
/// has no Rust-routed file. The detail and recovery name the effective set so
/// the user sees the configuration cause rather than a diff-validity guess.
fn rust_excluded_by_config_limitation(
    languages: &[LanguageId],
    changed_files: &[diff::ChangedFile],
) -> Result<Option<AnalysisLimitation>, String> {
    if languages.contains(&LanguageId::Rust) {
        return Ok(None);
    }
    let excluded = changed_files
        .iter()
        .filter(|file| route(&file.path) == Some(LanguageId::Rust))
        .count();
    if excluded == 0 {
        return Ok(None);
    }
    let enabled = languages
        .iter()
        .map(|language| format!("\"{}\"", language.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Some(
        AnalysisLimitation::new(
            AnalysisLimitationKind::LanguageAdapterUnavailable,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::EnableLanguage,
                format!(
                    "The effective [languages].enabled set is [{enabled}], which excludes rust; add \"rust\" to [languages].enabled in ripr.toml and re-run the analysis."
                ),
            )?,
        )
        .with_affected_items(excluded as u64)?
        .with_detail(format!(
            "{RUST_EXCLUDED_DETAIL_LEAD}{excluded} file(s), {RUST_EXCLUDED_DETAIL_CAUSE} [{enabled}], so these files were not analyzed"
        ))?,
    ))
}

const RUST_EXCLUDED_DETAIL_LEAD: &str = "rust changed ";
const RUST_EXCLUDED_DETAIL_CAUSE: &str = "but rust is not in the effective [languages].enabled set";

/// Whether a limitation detail is the one [`rust_excluded_by_config_limitation`]
/// writes (#14152). Rust is the one language that is never a preview advisory,
/// so this limitation is the `language_adapter_unavailable` case with no
/// preview-language note; a renderer that points at that note asks here first.
pub(crate) fn is_rust_excluded_by_config_detail(detail: &str) -> bool {
    detail.starts_with(RUST_EXCLUDED_DETAIL_LEAD) && detail.contains(RUST_EXCLUDED_DETAIL_CAUSE)
}

/// Changed files in languages no ripr adapter reads, counted per router
/// label with their paths in diff order. Shell and PowerShell scripts count
/// only when the diff changed no analyzable source (see
/// [`is_script_language`]). Shared by the typed limitation and the
/// per-language `unsupported` outcomes so the two cannot drift.
fn unanalyzed_source_files<'a>(
    changed_files: impl Iterator<Item = &'a diff::ChangedFile> + Clone,
) -> (std::collections::BTreeMap<&'static str, usize>, Vec<String>) {
    let mut by_language = std::collections::BTreeMap::<&'static str, usize>::new();
    let mut paths = Vec::new();
    // Scripts do not downgrade a run that analyzed other source; they are
    // named by `unanalyzed_script_disclosure_message` instead. A diff with no
    // analyzable source keeps them as a limitation, so a script-only run is
    // never reported complete.
    let analyzed_other_source = changed_files
        .clone()
        .any(|file| route(&file.path).is_some());
    for file in changed_files {
        if let Some(language) = unanalyzed_source_language(&file.path)
            .filter(|language| !(analyzed_other_source && is_script_language(language)))
        {
            *by_language.entry(language).or_default() += 1;
            paths.push(file.path.to_string_lossy().replace('\\', "/"));
        }
    }
    (by_language, paths)
}

/// Canonical outcomes and their measured file counts for changed languages without an adapter.
pub(crate) fn unsupported_diff_outcomes<'a>(
    files: impl Iterator<Item = &'a diff::ChangedFile> + Clone,
    scope: &str,
) -> impl Iterator<Item = (LanguageAnalysisOutcomeV1, usize)> {
    unanalyzed_source_files(files)
        .0
        .into_iter()
        .map(move |(language, count)| {
            (
                LanguageAnalysisOutcomeV1::unsupported(language, count, scope),
                count,
            )
        })
}

/// The typed limitation for changed source files in languages no ripr adapter
/// reads (Go, Java, C, ...). `None` when the diff has none. Without it
/// a Go-only diff read as `no_behavioral_candidates (analysis complete)` and a
/// Rust + Go diff reported only the Rust half as a complete analysis.
/// Whether an adapter result vouched that its changed files are all test
/// code (#18053).
fn vouches_evidence_only(limitations: &[AnalysisLimitation]) -> bool {
    limitations
        .iter()
        .any(|limitation| limitation.kind == AnalysisLimitationKind::EvidenceOnlyChange)
}

fn unanalyzed_source_language_limitation(
    changed_files: &[diff::ChangedFile],
) -> Result<Option<AnalysisLimitation>, String> {
    const MAX_NAMED_PATHS: usize = 3;
    let (by_language, paths) = unanalyzed_source_files(changed_files.iter());
    if paths.is_empty() {
        return Ok(None);
    }
    const MAX_NAMED_LANGUAGES: usize = 4;
    let mut languages = by_language
        .iter()
        .take(MAX_NAMED_LANGUAGES)
        .map(|(language, count)| format!("{language}: {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    if by_language.len() > MAX_NAMED_LANGUAGES {
        languages.push_str(&format!(
            " and {} more language(s)",
            by_language.len() - MAX_NAMED_LANGUAGES
        ));
    }
    // A line break in a name must not split the limitation line (#16455).
    let mut listed = paths
        .iter()
        .take(MAX_NAMED_PATHS)
        .map(|path| crate::terminal_text::prose_path_text(path))
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() > MAX_NAMED_PATHS {
        listed.push_str(&format!(" and {} more", paths.len() - MAX_NAMED_PATHS));
    }
    // The detail text is bounded; a long path shortens the listing, never
    // fails the analysis.
    if listed.chars().count() > 160 {
        let kept = listed.chars().take(159).collect::<String>();
        listed = format!("{}…", kept.trim_end_matches('\\'));
    }
    Ok(Some(
        AnalysisLimitation::new(
            AnalysisLimitationKind::LanguageScopeUnsupported,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::VerifySeparately,
                format!(
                    "Not analyzed ({languages}): {listed}. ripr analyzes Rust, plus \
                     TypeScript/JavaScript and Python as previews; review these changes with \
                     their own tests."
                ),
            )?,
        )
        .with_affected_items(paths.len() as u64)?
        .with_detail(format!(
            "{} changed file(s) in languages ripr does not analyze ({languages}) were not analyzed: {listed}",
            paths.len()
        ))?,
    ))
}

/// The truncated-stream disclosure message (#4375): `N` file section(s)
/// parsed a textual header but no hunk body, so the producer stream appears
/// to have ended mid-diff. Per-section counts, so a complete hunk in one
/// file cannot mask a later truncated section. Pure so the contract is
/// testable without capturing stderr.
fn truncated_diff_disclosure_message(truncated_file_sections: usize) -> Option<String> {
    (truncated_file_sections > 0).then(|| {
        format!(
            "ripr: {truncated_file_sections} file section(s) parsed a header but no hunk body; \
             the diff appears truncated. The empty result is not a complete analysis — the diff \
             producer may have died mid-stream. Re-run with the full diff."
        )
    })
}

/// The truncated-stream gate (#4375), shared by the stderr disclosure and the
/// typed limitation so the two arms cannot drift: at least one file section
/// opened with a textual header, is not a submodule gitlink or binary
/// sentinel section (both valid without hunks), and closed without a
/// validated hunk body. Per-section evidence, so the exclusion stays scoped
/// to the section that legitimately lacks a hunk instead of suppressing
/// truncation detection for the whole diff. Pure so both arms are testable
/// without capturing stderr.
fn is_truncated_diff_stream(truncated_file_sections: usize) -> bool {
    truncated_file_sections > 0
}

/// #13659: a tracked file that became (or stopped being) a symlink is not
/// source and is never analyzed; say so instead of leaving only the
/// deletion-only line for the regular-file half of a type change.
fn symlink_disclosure_message(symlink_file_count: usize) -> Option<String> {
    (symlink_file_count > 0).then(|| {
        format!(
            "ripr: skipped {symlink_file_count} symlink change(s); a symlink is not source, so \
             the link itself is never analyzed and an empty result does not mean its behavior \
             is covered. A regular-file half of a type change is analyzed normally."
        )
    })
}

fn submodule_disclosure_message(submodule_file_count: usize) -> Option<String> {
    (submodule_file_count > 0).then(|| {
        format!(
            "ripr: skipped {submodule_file_count} submodule pointer change(s); \
             ripr does not analyze submodule contents. To check a submodule's own changes, \
             run `ripr check --base <old-commit>` from inside it, where <old-commit> is the \
             submodule commit recorded before the change (`git diff --submodule=short`)."
        )
    })
}

/// Names changed shell or PowerShell scripts. They were not analyzed; beside
/// analyzed source they do not make the run partial, so this stderr line is
/// where they are listed.
fn unanalyzed_script_disclosure_message(changed_files: &[diff::ChangedFile]) -> Option<String> {
    const MAX_NAMED_PATHS: usize = 3;
    let mut languages = std::collections::BTreeSet::new();
    let mut paths = Vec::new();
    for file in changed_files {
        if let Some(language) =
            unanalyzed_source_language(&file.path).filter(|language| is_script_language(language))
        {
            languages.insert(language);
            paths.push(file.path.to_string_lossy().replace('\\', "/"));
        }
    }
    if paths.is_empty() {
        return None;
    }
    let mut listed = paths[..paths.len().min(MAX_NAMED_PATHS)].join(", ");
    if paths.len() > MAX_NAMED_PATHS {
        listed.push_str(&format!(" and {} more", paths.len() - MAX_NAMED_PATHS));
    }
    let languages = languages.into_iter().collect::<Vec<_>>().join(", ");
    Some(format!(
        "ripr: {} changed script file(s) ({languages}) were not analyzed: {listed}; \
         review them with their own checks.",
        paths.len()
    ))
}

/// The stderr lines that name unanalyzed changes: the non-source disclosure
/// when its guard held, otherwise the script listing. The non-source line
/// already names any changed script, so each script is named exactly once,
/// including when a rename or submodule change suppressed that line.
fn unanalyzed_disclosures(
    non_source: Option<String>,
    changed_files: &[diff::ChangedFile],
) -> Vec<String> {
    match non_source {
        Some(message) => vec![message],
        None => unanalyzed_script_disclosure_message(changed_files)
            .into_iter()
            .collect(),
    }
}

fn emit_submodule_disclosure(submodule_file_count: usize, mut emit: impl FnMut(&str)) {
    if let Some(message) = submodule_disclosure_message(submodule_file_count) {
        emit(&message);
    }
}

fn emit_rename_disclosure(
    renamed_file_count: usize,
    pure_rename_file_count: usize,
    mut emit: impl FnMut(&str),
) {
    if let Some(message) = rename_disclosure_message(renamed_file_count, pure_rename_file_count) {
        emit(&message);
    }
}

fn rename_disclosure_message(
    renamed_file_count: usize,
    pure_rename_file_count: usize,
) -> Option<String> {
    (renamed_file_count > 0).then(|| {
        let edited_count = renamed_file_count.saturating_sub(pure_rename_file_count);
        match (pure_rename_file_count, edited_count) {
            (pure, 0) => format!(
                "ripr: detected {pure} pure rename(s) with no changed lines; rename-only changes produce no probes."
            ),
            (0, edited) => format!(
                "ripr: detected {edited} rename(s); changed lines are analyzed under the new path, but old-path test associations are not carried forward."
            ),
            (pure, edited) => format!(
                "ripr: detected {pure} pure rename(s) with no changed lines and {edited} rename(s) with edits; changed lines are analyzed under new paths, but old-path test associations are not carried forward."
            ),
        }
    })
}

/// Whether a diff-parse limitation touches a file this run analyzes.
///
/// A conflict region or n-way hunk in a file no enabled adapter reads (a
/// workflow `.yml`, a `.md`, or a preview language left disabled) removes
/// nothing from the analysis, so it must not turn the whole run into
/// `unsupported_input`. A diff that resolves conflict markers committed to
/// `.github/workflows/*.yml` did exactly that. Malformed diff input always
/// counts, even when its affected file has no enabled language adapter.
fn diff_limitation_in_scope(limitation: &AnalysisLimitation, languages: &[LanguageId]) -> bool {
    if limitation.kind == AnalysisLimitationKind::MalformedDiff {
        return true;
    }
    let Some(path) = limitation.path.as_deref() else {
        return true;
    };
    route(std::path::Path::new(path)).is_some_and(|language| languages.contains(&language))
}

/// #9331: the files an operator scope removed, as a total plus the first few
/// names. The total is exact; the names are a sample, because the parse drops
/// those sections without retaining them.
struct OutOfScopeFiles {
    count: usize,
    sample: Vec<String>,
}

impl OutOfScopeFiles {
    fn listing(&self) -> String {
        let shown = self
            .sample
            .iter()
            .take(3)
            .map(|path| crate::terminal_text::prose_path_text(path))
            .collect::<Vec<_>>();
        let more = self.count.saturating_sub(shown.len());
        let listed = if more > 0 {
            format!("{} and {more} more", shown.join(", "))
        } else {
            shown.join(", ")
        };
        if listed.chars().count() > 160 {
            format!("{}…", listed.chars().take(159).collect::<String>())
        } else {
            listed
        }
    }
}

/// #9277: a scope that leaves no changed file in play is a usage error, not
/// a clean result. The refusal names the flags and the files they removed so
/// the operator can see which pattern missed.
fn scope_matched_nothing_error(
    scope: &DiffScopeFilter,
    files: &OutOfScopeFiles,
    letter_case_note: Option<&str>,
) -> String {
    // #17936: a pattern in the wrong letter case names the file it missed.
    let letter_case = letter_case_note
        .map(|note| format!(" {note}."))
        .unwrap_or_default();
    format!(
        "scope_filter_matched_nothing: `{}` left none of the {} changed file(s) in scope ({}); \
         analysis was not run and this is not a clean result.{letter_case} Repair route: patterns are \
         repository-relative (`src/lib.rs`, `crates/api`, `src/**/*.rs`); fix the pattern \
         or drop --path/--exclude to analyze the whole diff.",
        scope.flags(),
        files.count,
        files.listing()
    )
}

/// #9277, #13894: the typed scope note for files the operator's own
/// `--path`/`--exclude` removed. The operator asked for that scope, so the
/// requested scope is complete: the note names what was left out but is not a
/// limitation and never makes the outcome partial.
fn out_of_scope_limitation(
    diff_scope: &DiffScopeFilter,
    files: &OutOfScopeFiles,
) -> Result<AnalysisLimitation, String> {
    let listed = files.listing();
    AnalysisLimitation::new(
        AnalysisLimitationKind::RequestedScopeExcluded,
        AnalysisStage::DiffLoad,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            format!(
                "Files left out by `{}` were excluded at your request and have no finding. \
                 Rerun with a wider --path or without --exclude to analyze them: {listed}.",
                diff_scope.flags_bounded()
            ),
        )?,
    )
    .with_affected_items(files.count as u64)?
    .with_detail(format!(
        "{} changed file(s) were outside the requested scope ({}): {listed}",
        files.count,
        diff_scope.flags_bounded()
    ))
}

/// #13894: the scope note for changed files a configured pattern in
/// `ripr.toml` (`generated_file_patterns`, `excluded_file_patterns`) left out.
/// The operator wrote the pattern, so like `--exclude` it is requested scope.
fn configured_exclusion_note(
    setting: &str,
    files: &[String],
) -> Result<AnalysisLimitation, String> {
    let listed = bounded_path_listing(files);
    AnalysisLimitation::new(
        AnalysisLimitationKind::RequestedScopeExcluded,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            format!(
                "Files left out by the configured `{setting}` were excluded at your request \
                 and have no finding. Remove or narrow the pattern in ripr.toml to analyze \
                 them: {listed}."
            ),
        )?,
    )
    .with_affected_items(files.len() as u64)?
    .with_detail(format!(
        "{} changed file(s) were outside the configured `{setting}` scope: {listed}",
        files.len()
    ))
}

/// Default ceiling on the number of added/removed Python diff lines that may
/// enter the Python adapter (#10730). Same rationale as the Rust guard's
/// `DIFF_CHANGED_RUST_LINE_LIMIT`: bounded probes on constrained runners.
/// Python and TypeScript had no equivalent guard, so a 167-file django diff
/// took 212 s and a 221-file diff hit the 600 s timeout with zero findings.
const DIFF_CHANGED_PYTHON_LINE_LIMIT: usize = 2_000;

/// Env override for [`DIFF_CHANGED_PYTHON_LINE_LIMIT`]. Operators can raise
/// it for larger runners or lower it to exercise the guard.
pub(crate) use crate::diff_scope_guard::DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV;

/// Default ceiling on the number of added/removed TypeScript diff lines that
/// may enter the TypeScript adapter (#10730). Counts the whole TS/JS source
/// family the one adapter reads (`.ts`/`.tsx`/`.mts`/`.cts` and
/// `.js`/`.jsx`/`.mjs`/`.cjs`); see [`LanguageId::TypeScript`]'s routing.
const DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT: usize = 2_000;

/// Env override for [`DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT`].
pub(crate) use crate::diff_scope_guard::DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV;

pub(crate) fn diff_changed_python_line_limit() -> Result<usize, String> {
    diff_changed_python_line_limit_from_env(diff_limit_env(DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV))
}

fn diff_changed_python_line_limit_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    positive_limit_from_env(
        DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
        DIFF_CHANGED_PYTHON_LINE_LIMIT,
        value,
    )
}

pub(crate) fn diff_changed_typescript_line_limit() -> Result<usize, String> {
    diff_changed_typescript_line_limit_from_env(diff_limit_env(
        DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
    ))
}

fn diff_changed_typescript_line_limit_from_env(
    value: Result<String, std::env::VarError>,
) -> Result<usize, String> {
    positive_limit_from_env(
        DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
        DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT,
        value,
    )
}

/// Added plus removed changed lines of `language`'s files in the parsed diff
/// that the adapter would actually admit — the same measurement the Rust
/// guard uses (it counts the diff minus its generated sources before probe
/// expansion), per language (#10730). Files the adapter's own authorities
/// refuse before counting — detectable generated names and excluded
/// directories, minus `handwritten_files` declarations — must not consume
/// the budget: analysis would never probe them, so refusing over their
/// lines would claim a scope the run never faced (Devin review, PR #10803).
fn changed_language_line_count(
    changed_files: &[diff::ChangedFile],
    language: LanguageId,
    language_config: &crate::config::LanguagesConfig,
) -> usize {
    changed_files
        .iter()
        .filter(|file| route(&file.path) == Some(language))
        .filter(|file| !is_excluded_from_preview_analysis(language, &file.path, language_config))
        .map(|file| {
            file.added_lines
                .len()
                .saturating_add(file.removed_lines.len())
        })
        .sum()
}

/// Whether `language`'s adapter would count `path` at all: routed to the
/// language and not refused by its generated-name / excluded-directory
/// authorities ahead of counting.
pub(crate) fn language_admits_changed_path(
    path: &std::path::Path,
    language: LanguageId,
    language_config: &crate::config::LanguagesConfig,
) -> bool {
    route(path) == Some(language)
        && !is_excluded_from_preview_analysis(language, path, language_config)
}

/// The `diff_scope_oversized` refusal for one preview language, in the same
/// voice as the Rust guard's message. The typed guard keeps the LSP
/// limited-snapshot conversion and the CLI exit-2 path working unchanged
/// (#10730). The named counts admit only files the adapter would probe.
fn enforce_changed_language_line_limit(
    changed_files: &[diff::ChangedFile],
    language: LanguageId,
    line_limit: usize,
    language_config: &crate::config::LanguagesConfig,
) -> Result<(), CoreError> {
    let changed_line_count = changed_language_line_count(changed_files, language, language_config);
    if changed_line_count <= line_limit {
        return Ok(());
    }
    let changed_file_count = changed_files
        .iter()
        .filter(|file| language_admits_changed_path(&file.path, language, language_config))
        .count();
    Err(CoreError::from(
        crate::diff_scope_guard::DiffScopeOversized::changed_lines(
            language,
            changed_line_count,
            changed_file_count,
            line_limit,
        ),
    ))
}

/// Fail closed before any preview adapter runs when an enabled preview
/// language's diff exceeds its changed-line budget (#10730). Checked at the
/// dispatch level — not inside the adapters — because a preview adapter
/// failure is non-abort (recorded in `language_runs`), while this refusal is
/// infra-class and must propagate exactly like the Rust guard's, so the
/// typed diff-scope handling (LSP conversion, CLI exit 2,
/// `--json` limited artifact) keeps working. Runs after the Rust adapter,
/// over the selected partition when one exists (#13641), so an oversized
/// diff degrades into `limited_partial_scope` and only a diff in which no
/// file fits still refuses.
/// Counts only files each adapter would admit past its generated-name and
/// excluded-directory authorities, so generated bulk cannot refuse a diff
/// whose hand-written surface is small (Devin review, PR #10803).
fn enforce_changed_preview_line_limits(
    languages: &[LanguageId],
    changed_files: &[diff::ChangedFile],
    language_config: &crate::config::LanguagesConfig,
) -> Result<(), CoreError> {
    if languages.contains(&LanguageId::Python) {
        enforce_changed_language_line_limit(
            changed_files,
            LanguageId::Python,
            diff_changed_python_line_limit()?,
            language_config,
        )?;
    }
    // The one TypeScript adapter serves both the `typescript` and
    // `javascript` ids, so either enablement admits the whole TS/JS family.
    if languages.contains(&LanguageId::TypeScript) || languages.contains(&LanguageId::JavaScript) {
        enforce_changed_language_line_limit(
            changed_files,
            LanguageId::TypeScript,
            diff_changed_typescript_line_limit()?,
            language_config,
        )?;
    }
    Ok(())
}

/// Test-only convenience: the ~40 in-module behavioral call sites predate
/// #7386 and run without a parsed `[languages]` config, so they keep this
/// default-config wrapper instead of threading one at every site.
#[cfg(test)]
fn run_pipeline_for_diff_text(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[LanguageId],
    rust_config: &crate::config::RustLanguageConfig,
    diff_text: &str,
) -> Result<AnalysisResult, String> {
    run_pipeline_for_diff_text_with_language_config(
        options,
        oracle_policy,
        languages,
        rust_config,
        &crate::config::LanguagesConfig::default(),
        DiffIntake {
            perl_cache_dir: None,
            scope: &DiffScopeFilter::default(),
            on_rust_workspace_index_ready: None,
        },
        diff_text,
    )
    .map_err(|error| error.to_string())
}

/// [`run_pipeline_for_diff_text`] with the parsed `[languages]` repository
/// configuration: the preview adapters read the `handwritten_files`
/// declarations so exact hand-written paths under built-in excluded
/// directories are analyzed instead of silently dropped (#7386).
fn run_pipeline_for_diff_text_with_language_config(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[LanguageId],
    rust_config: &crate::config::RustLanguageConfig,
    language_config: &crate::config::LanguagesConfig,
    // Repository-relative configured `[perl].cache_dir`, when one is set;
    // the intake exclusion also covers that writer base (#8751).
    intake: DiffIntake<'_>,
    diff_text: &str,
) -> Result<AnalysisResult, CoreError> {
    let diff_scope = intake.scope;
    // #9331: the scope is applied as each section's path registers, so the
    // parse-time file bound measures only what was asked for.
    // #17936: the same pass records patterns that miss a file only by
    // letter case, for the refusal or the stderr note below.
    let letter_case_misses = LetterCaseMisses::default();
    let mut parsed_diff = diff::parse_unified_diff_bounded_scoped_core(diff_text, |path| {
        letter_case_misses.observe(diff_scope, path);
        diff_scope.admits(path)
    })?;
    // A root file can acquire a different integer binding through another
    // target. The reversal proof needs the same contexts on both revisions.
    let single_file_patch = parsed_diff.changed_files.len() == 1
        && parsed_diff.out_of_scope_file_count == 0
        && parsed_diff.deleted_file_count == 0
        && parsed_diff.binary_paths.is_empty()
        && parsed_diff.submodule_file_count == 0
        && parsed_diff.symlink_file_count == 0
        && parsed_diff.renamed_file_count == 0
        && parsed_diff.copy_destination_paths.is_empty()
        && parsed_diff.truncated_file_sections == 0
        && parsed_diff.limitations.is_empty();
    // #15121: a file the diff creates by copy is new code the patch does not
    // carry; read it as an added file before any guard or adapter counts it.
    // A hunkless copy that was read as an added file is a text change, even
    // when its section also carries a file-mode change.
    let copied_lines_read = diff::expand_copy_destinations(
        &mut parsed_diff.changed_files,
        &parsed_diff.copy_destination_paths,
        &options.root,
    )?;
    // #7663: ripr's own reports and caches under `target/ripr` are tool
    // artifacts, not user source. Standard Python `.gitignore` templates do
    // not cover `target/`, so `git add -A` can commit them; once committed,
    // the next analysis would count ripr's own output as changed scope and
    // inflate every downstream count. Partition them out at the intake so
    // counts, adapter dispatch, and disclosures all see the same user
    // scope, and disclose the exclusion by name below. #8751: the roots
    // follow the writers — a relocated `RIPR_CACHE_DIR` or `[perl].cache_dir`
    // moves ripr's own output out of `target/ripr`, and the exclusion must
    // follow it or committed relocated artifacts reopen the same inflation.
    let artifact_roots = diff::ripr_artifact_roots(
        &options.root,
        &crate::analysis::seam_cache::cache_base_dir(&options.root),
        intake.perl_cache_dir,
    );
    let (changed_files, own_artifact_files): (Vec<_>, Vec<_>) = parsed_diff
        .changed_files
        .into_iter()
        .partition(|file| !diff::is_ripr_artifact_path_under(&file.path, &artifact_roots));
    // #9277: the operator's `--path`/`--exclude` scope narrows the changed
    // files before any size guard or adapter sees them, so the guards measure
    // only what was asked for. Out-of-scope files become a typed limitation
    // below; they are never dropped silently and never read as clean.
    // The parse already dropped scoped-out sections; this partition is the
    // backstop for any file that reached here by another route, and its
    // names join the parse-time sample so one disclosure covers both.
    let (changed_files, late_out_of_scope): (Vec<_>, Vec<_>) = changed_files
        .into_iter()
        .partition(|file| diff_scope.admits(&file.path));
    // #17383: a source file stored in Git LFS reaches the diff as pointer
    // lines, never as code. Reading them as source credited a finding on
    // `oid sha256:...`; set the file aside and name it as unread below.
    let (lfs_pointer_files, changed_files): (Vec<_>, Vec<_>) =
        changed_files.into_iter().partition(is_lfs_pointer_source);
    let lfs_pointer_sources = lfs_pointer_files
        .iter()
        .map(|file| file.path.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    let mut out_of_scope = OutOfScopeFiles {
        count: parsed_diff.out_of_scope_file_count,
        sample: parsed_diff
            .out_of_scope_sample
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect(),
    };
    for file in &late_out_of_scope {
        out_of_scope.count = out_of_scope.count.saturating_add(1);
        out_of_scope
            .sample
            .push(file.path.to_string_lossy().replace('\\', "/"));
    }
    // #21609: a deleted file joins the same scope accounting as a modified
    // one: outside `--path`/`--exclude` it is a file the operator left out,
    // never unanalyzed behavior. Inside, it means the scope did match.
    let (deleted_paths, out_of_scope_deleted): (Vec<_>, Vec<_>) = parsed_diff
        .deleted_paths
        .into_iter()
        .inspect(|path| letter_case_misses.observe(diff_scope, path))
        .partition(|path| diff_scope.admits(path));
    for path in &out_of_scope_deleted {
        out_of_scope.count = out_of_scope.count.saturating_add(1);
        out_of_scope.sample.push(deleted_path_text(path));
    }
    // #15268: a scoped path the parser refused (edited in two sections of a
    // patch series) did match the scope; its located limitation, not a
    // "matched nothing" error, is the answer.
    // #15268: the parser read the input as a diff and refused named files
    // (in any language), so an empty result is never the garbage reading.
    let parser_refused_named_files = parsed_diff
        .limitations
        .iter()
        .any(names_parsed_file_limitation);
    let refused_in_scope = parsed_diff.limitations.iter().any(|limitation| {
        names_parsed_file_limitation(limitation)
            && limitation.path.as_deref().is_some_and(|path| {
                let path = std::path::Path::new(path);
                diff_scope.admits(path)
                    && !diff::is_ripr_artifact_path_under(path, &artifact_roots)
                    && diff_limitation_in_scope(limitation, languages)
            })
    });
    if out_of_scope.count > 0
        && changed_files.is_empty()
        && lfs_pointer_sources.is_empty()
        && deleted_paths.is_empty()
        && !refused_in_scope
    {
        return Err(scope_matched_nothing_error(
            diff_scope,
            &out_of_scope,
            letter_case_misses.note().as_deref(),
        )
        .into());
    }
    // #17936: the run goes on, so a pattern that missed by letter case alone
    // (an `--exclude` that removed nothing) would otherwise have no signal.
    if let Some(note) = letter_case_misses.note() {
        disclose!("{}", terminal_safe(format!("ripr: warning: {note}")));
    }
    // Files the repository marks `linguist-generated`/`linguist-vendored`
    // in .gitattributes are requested scope, like `--exclude`: named in a
    // scope note, never analyzed, never counted as skipped coverage.
    let linguist = super::linguist_attributes::partition_linguist_marked(
        &options.root,
        changed_files,
        options.git_timeout,
    )?;
    let changed_files = linguist.kept;
    let marked_files_left_out = !linguist.exclusions.is_empty();
    // #10796: the scoped intake completed — publish the adapter-facing scoped
    // file count and the out-of-scope count. These are intake quantities, not
    // raw Git path counts and not adapter result counts.
    super::publish_scoped_intake_facts(changed_files.len(), out_of_scope.count);
    // #16250: changed files the operator's own configuration left out, with
    // the setting that matched, for the `explain` miss diagnosis.
    let mut configured_exclusions: Vec<(String, String)> = Vec::new();
    let mut limitations = parsed_diff
        .limitations
        .into_iter()
        .filter(|limitation| diff_limitation_in_scope(limitation, languages))
        // A per-file parser limitation (combined hunk, conflict markers) on a
        // file the operator scoped out must not invalidate the files kept,
        // and one on ripr's own artifacts (#7663) is not user scope either.
        .filter(|limitation| {
            limitation.path.as_deref().is_none_or(|path| {
                let path = std::path::Path::new(path);
                diff_scope.admits(path) && !diff::is_ripr_artifact_path_under(path, &artifact_roots)
            })
        })
        .collect::<Vec<_>>();
    if out_of_scope.count > 0 {
        limitations.push(out_of_scope_limitation(diff_scope, &out_of_scope)?);
    }
    if !lfs_pointer_sources.is_empty() {
        limitations.push(
            AnalysisLimitation::new(
                AnalysisLimitationKind::LanguageScopeUnsupported,
                AnalysisStage::DiffParse,
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::EditSource,
                    LFS_POINTER_SOURCE_RECOVERY,
                )?,
            )
            .with_affected_items(lfs_pointer_sources.len() as u64)?
            .with_detail(lfs_pointer_source_detail(&lfs_pointer_sources))?,
        );
    }
    limitations.extend(linguist.note);
    configured_exclusions.extend(linguist.exclusions);
    let mut harness_projections: Vec<crate::analysis::harness_projection::TestHarnessProjection> =
        Vec::new();
    let deleted_file_count = parsed_diff.deleted_file_count;
    // #21609: only deleted source had behavior to lose. Any other deleted file
    // is counted with the modified non-source files below.
    let (deleted_sources, deleted_non_sources): (Vec<_>, Vec<_>) = deleted_paths
        .iter()
        .cloned()
        .partition(|path| is_deleted_source(path));
    let non_deletion_section_count = parsed_diff.non_deletion_section_count;
    let binary_paths = parsed_diff.binary_paths;
    let submodule_file_count = parsed_diff.submodule_file_count;
    let symlink_file_count = parsed_diff.symlink_file_count;
    let renamed_file_count = parsed_diff.renamed_file_count;
    let pure_rename_file_count = parsed_diff.pure_rename_file_count;
    let pure_rename_paths = parsed_diff.pure_rename_paths;
    let renames = parsed_diff.renames;
    let renamed_from = diff::stated_old_paths(&renames);
    // #4959: raw line-1 BOM evidence, for the eol-only churn discrimination.
    let raw_line1_bom_paths = parsed_diff.raw_line1_bom_paths;
    // Truncated-stream evidence (#4375): file sections that parsed a textual
    // header but closed without a validated hunk body.
    let truncated_file_sections = parsed_diff.truncated_file_sections;
    // #17522: TypeScript/JavaScript/Python files whose header says a
    // generator wrote them are skipped, like Rust's header rule (#4746).
    let (changed_files, generator_header_skip) =
        super::generator_header::partition_generator_headers(
            &options.root,
            changed_files,
            languages,
        )?;
    limitations.extend(generator_header_skip);
    // #18826: whether the adapter sees every section of the diff. A section
    // the scope, the artifact or LFS partitions, the generator-header skip or
    // the parser set aside is not in `changed_files`, so the adapter cannot
    // tell that file was edited; a credit that reads an unseen file as
    // unchanged must refuse. Any limitation or non-text section also clears it.
    let every_text_edit_is_seen = limitations.is_empty()
        && submodule_file_count == 0
        && symlink_file_count == 0
        && truncated_file_sections == 0
        && out_of_scope.count == 0
        && own_artifact_files.is_empty()
        && !diff::has_a_rust_binary_patch(diff_text);
    let diff_coverage = DiffCoverage {
        // #22414: a deleted document or non-`.rs` binary does not hide Rust
        // source; a deleted or binary `.rs` file may have held what the
        // before-diff readings need.
        whole: every_text_edit_is_seen
            && !diff::rust_source_hidden_by_deleted_or_binary(
                &deleted_paths,
                &binary_paths,
                diff_text,
            ),
        // #21350: a deleted file is on no path in the new sources, and an
        // image holds no name.
        every_source_edit: every_text_edit_is_seen
            && !binary_paths.iter().any(|path| {
                path.extension()
                    .is_none_or(|extension| extension == "rs" || extension == "toml")
            }),
        renames,
    };
    // #22006: a changed file that is not in `changed_files`, or that the diff
    // names by one of its two sides only. Read here, where every limitation
    // is about such a file.
    let some_files_unread = !limitations.is_empty()
        || !configured_exclusions.is_empty()
        || out_of_scope.count > 0
        || truncated_file_sections > 0
        || symlink_file_count > 0
        || submodule_file_count > 0
        || renamed_file_count > 0;
    let analysis_changed_files = changed_files
        .iter()
        .filter(|file| !pure_rename_paths.contains(&file.path))
        .cloned()
        .collect::<Vec<_>>();

    let mut findings: Vec<Finding> = Vec::new();
    let mut value_origins = crate::value_origins::ValueOrigins::default();
    let mut rust_diagnostic_origins =
        crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default();
    let mut rust_consumed_sources =
        crate::analysis::consumed_source::ConsumedRustSources::default();
    let mut owner_opt_outs = Vec::new();
    // `changed_rust_files` counts Rust adapter files only (#2103); every
    // adapter that ran records its own count in `changed_files_by_language`.
    let mut rust_changed_files: usize = 0;
    let mut changed_files_by_language: Vec<(LanguageId, usize)> = Vec::new();
    // #18053: languages whose adapter vouched that every changed file it
    // counted is test code (`evidence_only_change`).
    let mut evidence_only_languages: Vec<LanguageId> = Vec::new();
    let mut language_runs: Vec<LanguageRun> = Vec::new();
    // Internal per-language accounting (#6468). Recorded at each disposition
    // below without changing control flow; `language_runs` stays the public
    // non-success compatibility projection.
    let mut diff_outcomes: Vec<LanguageAnalysisOutcomeV1> = Vec::new();
    let mut partial_scope: Option<PartialDiffScope> = None;
    let mut rust_not_selected_files: Option<usize> = None;
    let mut candidate_line_count = 0usize;

    // Rust (the stable reference adapter) runs first, ahead of the preview
    // loop, so its partial-diff partition (RIPR-PROP-0019, #1999) governs the
    // changed-file set handed to every preview adapter below: a
    // `limited_partial_scope` run analyzes exactly the selected partition in
    // every language, never a per-language mix. Rust failures still propagate
    // via `?`: a Rust failure is infra-class (e.g. diff_scope_oversized,
    // partial_budget_invalid), not a per-language advisory gap.
    if languages.contains(&LanguageId::Rust) {
        cancellation::checkpoint()?;
        let on_workspace_index_ready = intake.on_rust_workspace_index_ready;
        let mut result = contain_adapter_panic(options, LanguageId::Rust, || {
            RustAdapter.analyze_diff_for_languages_with_rust_config(
                options,
                oracle_policy,
                &analysis_changed_files,
                single_file_patch,
                &diff_coverage,
                &|| diff::every_changed_file(diff_text, &options.root),
                &deleted_paths,
                languages,
                rust_config,
                language_config,
                on_workspace_index_ready,
            )
        })?;
        cancellation::checkpoint()?;
        if result.skipped_files > 0 {
            // Name the files and the rule that matched: most repositories
            // configure nothing, so "the configured predicate" pointed at a
            // setting that did not exist while a hand-written `schema.rs`
            // or `gen/` module went unanalyzed.
            let generated_sources = super::language::GeneratedRustSources::for_diff(
                &options.root,
                rust_config,
                &analysis_changed_files,
            );
            let skipped = analysis_changed_files
                .iter()
                .map(|file| file.path.as_path())
                .filter(|path| route(path) == Some(LanguageId::Rust))
                .filter(|path| generated_sources.contains(path))
                .map(std::path::Path::to_path_buf)
                .collect::<Vec<_>>();
            // #13894: files the operator's own `generated_file_patterns`
            // left out are requested scope. They are named in a scope note
            // and do not count as skipped coverage; every other skip is a
            // built-in heuristic the operator did not ask for and stays a
            // fail-closed limitation.
            let (configured, builtin): (Vec<_>, Vec<_>) = skipped
                .into_iter()
                .partition(|path| generated_sources.is_configured_pattern_exclusion(path));
            let normalized = |paths: &[std::path::PathBuf]| {
                paths
                    .iter()
                    .map(|path| path.to_string_lossy().replace('\\', "/"))
                    .collect::<Vec<_>>()
            };
            if !configured.is_empty() {
                let setting = "[languages.rust] generated_file_patterns";
                limitations.push(configured_exclusion_note(
                    setting,
                    &normalized(&configured),
                )?);
                configured_exclusions.extend(
                    configured
                        .iter()
                        .map(|path| (super::stable_path_text(path), setting.to_string())),
                );
            }
            let builtin_skipped = result.skipped_files.saturating_sub(configured.len());
            // The language outcome and every projection below count only
            // the unrequested skips.
            result.skipped_files = builtin_skipped;
            if builtin_skipped > 0 {
                let listed = bounded_path_listing(&normalized(&builtin));
                let naming_only = builtin
                    .iter()
                    .filter(|path| generated_sources.is_convention_only_exclusion(path))
                    .cloned()
                    .collect::<Vec<_>>();
                limitations.push(
                    AnalysisLimitation::new(
                        AnalysisLimitationKind::LanguageScopeUnsupported,
                        AnalysisStage::LanguageAdapter,
                        AnalysisRecovery::new(
                            AnalysisRecoveryKind::Retry,
                            super::generated_rust_recovery(&builtin, &naming_only),
                        )?,
                    )
                    .with_affected_items(builtin_skipped as u64)?
                    .with_detail(format!(
                        "{builtin_skipped} generated or vendored Rust file(s) were intentionally skipped by the \
                         generated-file conventions, generator headers or `cargo vendor` crates: {listed}"
                    ))?,
                );
            }
        }
        diff_outcomes.extend(LanguageAnalysisOutcomeV1::from_diff_result(
            LanguageId::Rust,
            &result,
            &limitation_kind_labels(&result.limitations),
            &routed_outcome_labels(&analysis_changed_files),
            &diff_scope_label(result.partial_scope.as_ref()),
        ));
        if vouches_evidence_only(&result.limitations) {
            evidence_only_languages.push(LanguageId::Rust);
        }
        limitations.extend(result.limitations);
        partial_scope = result.partial_scope.clone();
        harness_projections.extend(result.harness_projections);
        rust_diagnostic_origins = result.rust_diagnostic_origins;
        rust_consumed_sources = result.rust_consumed_sources;
        owner_opt_outs = result.owner_opt_outs;
        value_origins.extend(result.value_origins);
        findings.extend(result.findings);
        rust_changed_files += result.changed_files;
        candidate_line_count += result.candidate_line_count;
        changed_files_by_language.push((LanguageId::Rust, result.changed_files));
    } else if let Some(limitation) =
        rust_excluded_by_config_limitation(languages, &analysis_changed_files)?
    {
        // #4376(a): a config that leaves `rust` out of `[languages].enabled`
        // must not present a Rust diff as a complete analysis. The preview
        // advisory below covers only preview languages, so the reference
        // adapter's exclusion is recorded here as a typed limitation.
        limitations.push(limitation);
        rust_not_selected_files = Some(
            analysis_changed_files
                .iter()
                .filter(|file| route(&file.path) == Some(LanguageId::Rust))
                .count(),
        );
    }
    // #13641: without the Rust adapter nothing selected a partition, so a
    // preview-only diff over its changed-line guard selects one here through
    // the same selector instead of refusing outright. Below the guard the run
    // keeps its full scope, exactly as before.
    if partial_scope.is_none()
        && !languages.contains(&LanguageId::Rust)
        && enforce_changed_preview_line_limits(languages, &analysis_changed_files, language_config)
            .is_err()
    {
        partial_scope = super::language::select_partial_diff_scope(
            &analysis_changed_files,
            languages,
            language_config,
        )?;
    }
    // #13641: the Rust not-selected outcome is recorded once the run's scope
    // is settled, so a preview-only partial run labels it partial too.
    if let Some(count) = rust_not_selected_files {
        diff_outcomes.push(LanguageAnalysisOutcomeV1::not_selected(
            LanguageId::Rust.as_str(),
            count,
            "rust is not in the effective [languages].enabled set",
            &diff_scope_label(partial_scope.as_ref()),
        ));
    }
    // When a partial partition exists, preview adapters analyze only the
    // selected files; uninspected accounting lives on the scope record.
    let selected_changed_files = partial_scope.as_ref().map(|scope| {
        analysis_changed_files
            .iter()
            .filter(|file| scope.selects(&file.path))
            .cloned()
            .collect::<Vec<_>>()
    });
    // #10730 / #13641: fail closed before any preview adapter runs when an
    // enabled preview language's changed-line count over the files this run
    // analyzes (the selected partition, when one exists) exceeds its budget.
    // A larger diff degrades into `limited_partial_scope` above; this stays a
    // backstop, and refuses the whole diff when no file fits (no partition). The
    // refusal propagates like the Rust guard's, keeping the
    // typed diff-scope handling (LSP conversion, CLI exit 2,
    // --json limited artifact) intact. The count admits only files each
    // adapter's generated-name and excluded-directory authorities would let
    // it probe.
    enforce_changed_preview_line_limits(
        languages,
        selected_changed_files
            .as_deref()
            .unwrap_or(&analysis_changed_files),
        language_config,
    )?;
    let scope_label = diff_scope_label(partial_scope.as_ref());
    if let Some(limitation) = unanalyzed_source_language_limitation(&analysis_changed_files)? {
        limitations.push(limitation);
        diff_outcomes.extend(
            unsupported_diff_outcomes(analysis_changed_files.iter(), &scope_label)
                .map(|(outcome, _)| outcome),
        );
    }
    // Otherwise the full diff is dispatched as before.
    let preview_changed_files: &[diff::ChangedFile] =
        selected_changed_files.as_deref().unwrap_or(&changed_files);

    // Limitations kept only because they describe caller-supplied evidence
    // (#5421). They say nothing about whether the diff parsed, so the
    // malformed-diff check below must not treat them as an explanation.
    let mut supplied_evidence_limitations = 0usize;
    // The TypeScript adapter serves both the `typescript` and `javascript`
    // ids and returns the same result for either (#10013). Its per-label
    // outcomes are recorded on every pass, but findings, limitations and
    // counts are merged once per adapter family so enabling both ids does not
    // retain each finding twice.
    let mut typescript_family_merged = false;
    // #10725: per-language persistent fact-cache admissions, rendered into
    // the verbose reuse line by `app::check`.
    let mut preview_fact_caches: Vec<(
        LanguageId,
        crate::analysis::language::PreviewFactCacheStats,
    )> = Vec::new();
    for language in languages {
        cancellation::checkpoint()?;
        // Non-abort contract (Campaign 31 PR 10, #1403): a preview-language
        // adapter failure must not abort the report — the failed language is
        // recorded in `language_runs` and the other languages' findings still
        // emit. Rust ran above and already propagated any failure.
        if matches!(language, LanguageId::Rust) {
            continue;
        }
        let attempted = match language {
            LanguageId::TypeScript | LanguageId::JavaScript => {
                contain_adapter_panic(options, *language, || {
                    analyze_typescript_diff(
                        options,
                        oracle_policy,
                        preview_changed_files,
                        &language_config.typescript,
                    )
                })
            }
            // A diff that touches no Python path gives the adapter nothing to
            // classify: its findings come only from changed Python files, and
            // the arm below drops its limitations for a language the diff does
            // not touch. Indexing the whole Python workspace for that result
            // was most of a warm Rust check in a repository that bundles Python
            // tooling (servo's 200k-file `tests/wpt`: 3.5 s of 3.6 s).
            // Without the adapter compiled in, the unavailable-language error
            // below is the recorded outcome, so only skip a real adapter.
            #[cfg(feature = "lang-python")]
            LanguageId::Python
                if !preview_changed_files
                    .iter()
                    .any(|file| route(&file.path) == Some(LanguageId::Python)) =>
            {
                Ok(untouched_preview_result())
            }
            LanguageId::Python => contain_adapter_panic(options, *language, || {
                analyze_python_diff(
                    options,
                    oracle_policy,
                    preview_changed_files,
                    &language_config.python,
                )
            }),
            LanguageId::Perl => contain_adapter_panic(options, *language, || {
                analyze_perl_diff(options, oracle_policy, preview_changed_files)
            }),
            LanguageId::Rust => {
                continue;
            }
        };
        match attempted {
            Ok(result) => {
                cancellation::checkpoint()?;
                let repeat_typescript_pass =
                    matches!(language, LanguageId::TypeScript | LanguageId::JavaScript)
                        && std::mem::replace(&mut typescript_family_merged, true);
                if !repeat_typescript_pass {
                    candidate_line_count += result
                        .candidate_line_count
                        .max(candidate_lines_from_findings(&result.findings));
                }
                let produced_findings = !result.findings.is_empty();
                // A preview adapter indexes its whole language across the
                // workspace even when the diff touches none of it. Its
                // refusals (parse budget, read caps, walk cap) then concern
                // files this diff cannot depend on, and must not downgrade a
                // diff in another language to a partial result. The Rust
                // adapter ran above and is unaffected. An adapter that did
                // produce findings consumed its workspace index (a Bun bridge
                // profile reports Rust-line findings from TypeScript tests),
                // so its limitations still qualify those findings. The Perl
                // adapter never scans the workspace: it only reads the fact
                // packet the caller supplied, so a limitation it reports (a
                // packet declared partial) concerns that explicit evidence
                // and is always kept (#5421). It is counted as supplied
                // evidence whichever branch keeps it, so a Perl finding cannot
                // hide a malformed diff (#6703).
                let reads_only_supplied_evidence = matches!(language, LanguageId::Perl);
                let adapter_language = match language {
                    LanguageId::JavaScript => LanguageId::TypeScript,
                    other => *other,
                };
                let diff_touches_language = preview_changed_files
                    .iter()
                    .any(|file| route(&file.path) == Some(adapter_language));
                let keeps_limitations =
                    reads_only_supplied_evidence || diff_touches_language || produced_findings;
                // Unreadable (for example non-UTF-8) unchanged sources are
                // counted in `skipped_files`, never in `result.limitations`.
                // The language child turns that count into a partial
                // denominator, so a diff that depends on this language must
                // carry the matching top-level limitation; a diff that
                // cannot depend on it keeps the child out of scope.
                let unread_sources = result.skipped_files > 0;
                let outcomes = LanguageAnalysisOutcomeV1::from_diff_result(
                    *language,
                    &result,
                    &if keeps_limitations {
                        limitation_kind_labels(&result.limitations)
                    } else {
                        Vec::new()
                    },
                    &routed_outcome_labels(preview_changed_files),
                    &scope_label,
                );
                diff_outcomes.extend(if unread_sources && !keeps_limitations {
                    outcomes
                        .iter()
                        .map(LanguageAnalysisOutcomeV1::without_scope)
                        .collect()
                } else {
                    outcomes
                });
                // A changed file that cannot be read already reports its own
                // path-bearing `language_scope_unsupported`; do not stack a
                // pathless duplicate in front of it.
                let already_disclosed = result.limitations.iter().any(|limitation| {
                    limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
                });
                if unread_sources && keeps_limitations && !already_disclosed {
                    limitations.push(unread_sources_limitation(*language, result.skipped_files)?);
                }
                if repeat_typescript_pass {
                    continue;
                }
                // #10725: the typescript/javascript family merges above, so
                // only the first pass's admissions are recorded — the repeat
                // pass served everything from the caches the first pass
                // seeded and would double-count.
                if result.preview_fact_cache.did_work() {
                    preview_fact_caches.push((adapter_language, result.preview_fact_cache.clone()));
                }
                value_origins.extend(result.value_origins);
                rust_consumed_sources.absorb(result.rust_consumed_sources);
                findings.extend(result.findings);
                if vouches_evidence_only(&result.limitations) {
                    evidence_only_languages.push(*language);
                    evidence_only_languages.extend(
                        result
                            .changed_files_by_language
                            .iter()
                            .map(|(language, _)| *language),
                    );
                }
                if reads_only_supplied_evidence {
                    supplied_evidence_limitations += result.limitations.len();
                    limitations.extend(result.limitations);
                } else if diff_touches_language || produced_findings {
                    limitations.extend(result.limitations);
                }
                if result.changed_files_by_language.is_empty() {
                    changed_files_by_language.push((*language, result.changed_files));
                } else {
                    // An adapter covering several output languages (the
                    // TypeScript adapter handles .js/.jsx as javascript)
                    // reports its own split (#2103 review).
                    changed_files_by_language.extend(result.changed_files_by_language);
                }
            }
            Err(reason) => {
                let status = adapter_run_status_for_err(&reason);
                let outcome = LanguageAnalysisOutcomeV1::from_diff_err(
                    *language,
                    reason,
                    status,
                    &scope_label,
                );
                language_runs.extend(outcome.compat_run());
                // An optional adapter that errors on a diff holding none of
                // its language has no denominator to claim over, so its
                // failure stays visible (public `language_runs`, outcome
                // limitation) but must not block the aggregate. Perl reads
                // only the caller-supplied packet, so its failure always
                // concerns explicit evidence and always counts (mirrors the
                // `reads_only_supplied_evidence` rule on the Ok path).
                let adapter_language = match language {
                    LanguageId::JavaScript => LanguageId::TypeScript,
                    other => *other,
                };
                let out_of_scope = !matches!(language, LanguageId::Perl)
                    && !preview_changed_files
                        .iter()
                        .any(|file| route(&file.path) == Some(adapter_language));
                diff_outcomes.push(if out_of_scope {
                    outcome.without_scope()
                } else {
                    outcome
                });
            }
        }
    }

    // Detect preview-language files in the diff regardless of whether the
    // adapter is enabled, so an empty result is never silently presented as a
    // clean Rust-grade result for a TypeScript/JavaScript/Python change
    // (RIPR-SPEC-0082, #1111). Detection is pure path routing — it does not
    // require the adapter to be enabled.
    // Adapter admission has already withheld missing changed source. Use its
    // typed result for the analyzed-file disclosure too, without another
    // filesystem check in the pipeline or any renderer (#5110).
    let absent_changed_paths = limitations
        .iter()
        .filter(|limitation| {
            limitation.kind == AnalysisLimitationKind::ChangedFileAbsentFromWorktree
        })
        .filter_map(|limitation| limitation.path.as_deref())
        .collect::<BTreeSet<_>>();
    let preview_paths: Vec<&diff::ChangedFile> = analysis_changed_files
        .iter()
        .filter(|changed| {
            // Source-adapter advisories describe the selected partition
            // (#8210). Disabled languages retain enablement guidance; Perl
            // keeps its caller-supplied packet scope (#5421).
            if let Some(scope) = &partial_scope
                && route(&changed.path).is_some_and(|language| {
                    language != LanguageId::Perl && languages.contains(&language)
                })
                && !scope.selects(&changed.path)
            {
                return false;
            }
            !absent_changed_paths.contains(super::workspace::normalize_path(&changed.path).as_str())
        })
        .collect();
    let mut preview_advisories =
        detect_preview_advisories(languages, preview_paths.into_iter(), language_config);
    attach_nested_python_packages(&mut preview_advisories, &options.root);
    for advisory in &preview_advisories {
        if !advisory.enabled {
            // An adapter that is not compiled in cannot be enabled through
            // `ripr.toml`; the shared owner names the real prerequisites.
            // A TypeScript-family advisory that routed JavaScript files says
            // so: the same adapter analyzes both halves (#4908). TypeScript-
            // only and other-language wording is unchanged.
            let javascript_present =
                advisory.language == "typescript" && advisory.javascript_file_count > 0;
            // The same disposition as a per-language outcome. JavaScript
            // files keep their own label even though the TypeScript adapter
            // would have read them. Not projected into `language_runs`: the
            // typed limitation below already carries it.
            let not_selected_reason = if advisory.unavailable_adapter_recovery().is_some() {
                "adapter not compiled into this ripr binary"
            } else {
                "language not in the effective [languages].enabled set"
            };
            let typescript_files = advisory
                .file_count
                .saturating_sub(advisory.javascript_file_count);
            if typescript_files > 0 || !javascript_present {
                diff_outcomes.push(LanguageAnalysisOutcomeV1::not_selected(
                    &advisory.language,
                    typescript_files,
                    not_selected_reason,
                    &scope_label,
                ));
            }
            if javascript_present {
                diff_outcomes.push(LanguageAnalysisOutcomeV1::not_selected(
                    LanguageId::JavaScript.as_str(),
                    advisory.javascript_file_count,
                    not_selected_reason,
                    &scope_label,
                ));
            }
            let (adapter_name, _) = advisory.prose_names();
            let recovery = match advisory.unavailable_adapter_recovery() {
                Some(recovery) => recovery,
                None if javascript_present => format!(
                    "Enable the {} preview adapter (the `typescript` entry in `[languages] enabled`) and re-run the analysis.",
                    adapter_name
                ),
                None => format!(
                    "Enable the {} preview adapter and re-run the analysis.",
                    advisory.language
                ),
            };
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageAdapterUnavailable,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(AnalysisRecoveryKind::EnableLanguage, recovery)?,
                )
                .with_affected_items(advisory.file_count as u64)?
                .with_detail(advisory.unavailable_adapter_detail())?,
            );
        }
    }

    // A preview language whose adapter is not compiled into this binary has
    // no advisory above (its files are never analyzable here), yet its
    // changed files are still part of the diff: the aggregate must not read
    // as whole-diff complete over them. Perl is exempt, it always advises.
    // Aggregate-only: the public limitation set is unchanged.
    for (label, count) in uncompiled_preview_file_counts(&analysis_changed_files) {
        diff_outcomes.push(LanguageAnalysisOutcomeV1::not_selected(
            label,
            count,
            "adapter not compiled into this ripr binary",
            &scope_label,
        ));
    }
    // #16130/#17502: an inherited `ripr.toml` asked for these languages, or
    // a `ripr.toml` without a language list kept detected Python, and this
    // binary lacks their adapters. Unlike the silent no-config case above,
    // the run was configured to read these files, so it names them in a
    // public limitation and does not read as complete over them.
    for (language, paths) in uncompiled_configured_paths(
        &analysis_changed_files,
        &language_config.uncompiled_configured,
    ) {
        limitations.push(uncompiled_configured_limitation(language, &paths)?);
    }

    // An enabled preview adapter skips generated and excluded-path files
    // before counting (#3743, #3672), so the advisory above no longer counts
    // them as analyzed (#4372). They are still changed files in scope: record
    // a typed skipped-scope limitation, as the Rust adapter does for generated
    // Rust files, so an excluded-only diff is never a silently complete result
    // (RIPR-SPEC-0082). The recovery names the `[languages.<lang>]
    // handwritten_files` escape hatch for directory-excluded hand-written
    // files, mirroring the Rust generated-corpus wording, instead of a bare
    // "retry" that cannot change the outcome (#7386). Skips whose file NAME
    // marks them generated get their own recovery: that skip has no
    // configuration override, so sending those users to `handwritten_files`
    // would be a wrong actionable signal (#7386 review).
    for (language, skip_class, skipped) in
        detect_preview_skipped_paths(languages, analysis_changed_files.iter(), language_config)
    {
        let listed = bounded_path_listing(&skipped);
        let javascript_skipped = skipped
            .iter()
            .filter(|path| is_javascript_family_path(std::path::Path::new(path)))
            .count();
        let (name, files_name) =
            preview_family_names(language.as_str(), skipped.len(), javascript_skipped);
        let config_section = match language {
            LanguageId::Python => "languages.python",
            _ => "languages.typescript",
        };
        // #13894: paths the operator's own `excluded_file_patterns` left out
        // are requested scope: a scope note, not an incomplete limitation.
        if skip_class == PreviewSkipClass::ConfiguredPattern {
            let setting = format!("[{config_section}] excluded_file_patterns");
            limitations.push(configured_exclusion_note(&setting, &skipped)?);
            configured_exclusions.extend(skipped.iter().map(|path| {
                (
                    super::stable_path_text(std::path::Path::new(path)),
                    setting.clone(),
                )
            }));
            continue;
        }
        let (recovery_kind, recovery) = match skip_class {
            PreviewSkipClass::ExcludedDirectory => (
                AnalysisRecoveryKind::DeclareHandwrittenFiles,
                limitation_text_with_listing(&skipped, |listed| {
                    format!(
                        "Not analyzed by the {name} preview adapter: {listed}. It skips \
                         {skipped_kinds}; if one of these is hand-written, declare its exact \
                         repository-relative path in `[{config_section}] handwritten_files` \
                         and re-run the analysis.",
                        skipped_kinds = excluded_path_skip_kinds(language),
                    )
                }),
            ),
            PreviewSkipClass::GeneratedName => (
                AnalysisRecoveryKind::RenameGeneratedMarkedSource,
                limitation_text_with_listing(&skipped, |listed| {
                    format!(
                        "Not analyzed by the {name} preview adapter: {listed}. Its file name \
                         marks it as generated, and generated-name skips have no configuration \
                         override — declaring the path in `[{config_section}] handwritten_files` \
                         cannot admit it; if it is actually hand-written, rename it so the name \
                         no longer marks it generated and re-run the analysis."
                    )
                }),
            ),
            PreviewSkipClass::ConfiguredPattern => (
                AnalysisRecoveryKind::DeclarePreviewExcludedPatterns,
                format!(
                    "Not analyzed by the {name} preview adapter: {listed}. These paths match \
                     `[{config_section}] excluded_file_patterns`; remove or narrow a pattern if \
                     that skip is inaccurate, or keep the pattern to omit fixture or data files \
                     from preview-language indexing."
                ),
            ),
        };
        limitations.push(
            AnalysisLimitation::new(
                AnalysisLimitationKind::LanguageScopeUnsupported,
                AnalysisStage::LanguageAdapter,
                AnalysisRecovery::new(recovery_kind, recovery)?,
            )
            .with_affected_items(skipped.len() as u64)?
            .with_detail(format!(
                "{} changed {files_name} file(s) were skipped by the preview adapter's generated \
                 or excluded-path rules: {listed}",
                skipped.len()
            ))?,
        );
    }

    // Disclose when the diff contains only non-source files (docs/config-only
    // PRs): an empty result with zero probes is not a "clean" result in that
    // case — the user needs to know ripr saw no analyzable source files
    // (#1888, #2304).
    let non_source_message = (findings.is_empty()
        && rust_changed_files == 0
        && submodule_file_count == 0
        && renamed_file_count == 0
        && changed_files_by_language
            .iter()
            .all(|(_, count)| *count == 0))
    .then(|| {
        // #21609: a deleted README counts like a modified one.
        let mut files = changed_files.clone();
        files.extend(deleted_non_sources.iter().map(|path| diff::ChangedFile {
            path: path.clone(),
            added_lines: Vec::new(),
            removed_lines: Vec::new(),
        }));
        non_source_disclosure_message(&files)
    })
    .flatten();
    // Emit as stderr disclosures — these are not Findings (no probe was
    // generated), but the user needs to know what was not analyzed.
    for message in unanalyzed_disclosures(non_source_message, &changed_files) {
        disclose!("{message}");
    }
    // RIPR-SPEC-0347 (#8999): changed trybuild `tests/ui` fixtures are compile-time
    // expectations ripr does not read as oracles. Advisory stderr text only; no
    // finding, limitation or outcome field changes.
    if let Some(message) =
        trybuild_fixtures::trybuild_fixture_disclosure_message(&options.root, &changed_files)
    {
        disclose!("{message}");
    }

    emit_submodule_disclosure(submodule_file_count, |message| disclose!("{message}"));
    // #17816: ripr never examines a submodule's working tree (#15101), so an
    // edit made inside one leaves a Git-backed run with nothing to analyze.
    // Only that empty case pays for the index read that names them.
    if findings.is_empty()
        && options.diff_file.is_none()
        && submodule_file_count == 0
        && rust_changed_files == 0
        && changed_files_by_language
            .iter()
            .all(|(_, count)| *count == 0)
        && let Some(message) = crate::analysis::submodule_worktree_note::unread_submodule_note(
            &options.root,
            options.git_timeout,
        )
    {
        disclose!("{message}");
    }
    if let Some(message) = symlink_disclosure_message(symlink_file_count) {
        disclose!("{message}");
    }

    emit_rename_disclosure(renamed_file_count, pure_rename_file_count, |message| {
        disclose!("{message}");
    });

    // #7663: name every ripr-artifact file the intake dropped, so the counts
    // below never silently disagree with the commit the diff came from.
    if !own_artifact_files.is_empty() {
        disclose!(
            "{}",
            ripr_artifact_disclosure(&options.root, &artifact_roots, &own_artifact_files)
        );
    }

    // #15324: name the deleted files whatever else changed.
    let other_changes = rust_changed_files > 0
        || changed_files_by_language
            .iter()
            .any(|(_, count)| *count > 0);
    if findings.is_empty()
        && let Some(message) = deleted_files_disclosure(&deleted_sources, other_changes)
    {
        disclose!("{message}");
    }

    // Disclose when the diff parsed to zero changed files (#2425): the input
    // may be a non-diff file (a log, a source file, random text) or a
    // malformed diff with no parseable hunks. Without this disclosure, the
    // "0 probe(s)" output looks like a clean bill of health when the input
    // was garbage. This is the honesty complement to #2304: #2304 handles
    // "diff had files but no source"; this handles "diff had no files at all."
    // A diff whose only files were ripr's own artifacts is not garbage: the
    // artifact disclosure above already named it, so the garbage reading
    // stays off (#7663).
    if findings.is_empty()
        && rust_changed_files == 0
        && changed_files.is_empty()
        && own_artifact_files.is_empty()
        && deleted_file_count == 0
        && submodule_file_count == 0
        && renamed_file_count == 0
        && changed_files_by_language
            .iter()
            .all(|(_, count)| *count == 0)
        && !diff_text.trim().is_empty()
        // A parser limitation that names a file (#15268: a path edited in
        // two sections of a patch series) already says why nothing was read;
        // the generic "verify the diff is valid" guess would contradict it.
        && !parser_refused_named_files
        // #17383: the LFS pointer limitation already names the unread files.
        && lfs_pointer_sources.is_empty()
        // #20768: so does the scope note for files .gitattributes marks.
        && !marked_files_left_out
    {
        disclose!(
            "{}",
            zero_file_diff_disclosure(
                diff_text,
                options.diff_file.as_deref() == Some(std::path::Path::new("-"))
            )
        );
    }

    // An empty `--diff` input parses to nothing and needs no limitation, but
    // a zero-item result must still say nothing was read: the input may come
    // from a producer that wrote nothing (#17359).
    if findings.is_empty()
        && diff_text.trim().is_empty()
        && let Some(diff_file) = options.diff_file.as_deref()
    {
        let from_stdin = diff_file == std::path::Path::new("-");
        match GIT_RANGE_INPUT.with(|slot| slot.borrow().clone()) {
            Some(input) => disclose!("{}", empty_git_range_disclosure(&input)),
            None => disclose!("{}", empty_diff_input_disclosure(from_stdin)),
        }
    }

    // Disclose a truncated diff stream (#4375): at least one file section
    // parsed a textual header but no hunk body, so the producer stream ended
    // mid-diff (a CI `git diff` producer that died after the header block).
    // The parsed file header makes the result look like a complete
    // "no changed lines" analysis, so name the truncation on its own terms.
    // The disclosure stays scoped to the empty-result case; the typed
    // limitation below carries the evidence regardless of findings.
    if findings.is_empty()
        && !diff_text.trim().is_empty()
        && is_truncated_diff_stream(truncated_file_sections)
        && let Some(message) = truncated_diff_disclosure_message(truncated_file_sections)
    {
        disclose!("{message}");
    }

    // Rename metadata can register a binary file without any text hunks.
    // That path must retain the same non-text refusal as an unrenamed blob
    // (#8831): a binary section carries changed bytes ripr did not read.
    // A diff whose only sections are file-mode changes carries no changed
    // byte at all, so it is an empty analysis scope, not unsupported input:
    // refusing it made the pre-commit hook block a `chmod +x src/lib.rs`
    // commit with exit 2 (#17359). The stderr disclosure above still says
    // nothing was analyzed.
    let non_text_shape = if copied_lines_read {
        None
    } else {
        non_text_only_shape(diff_text)
    };
    let binary_only = non_text_shape == Some(NonTextShape::CarriesBinary);
    let mode_only = non_text_shape == Some(NonTextShape::ModeOnly);
    if !diff_text.trim().is_empty()
        && ((changed_files.is_empty() && renamed_file_count == 0 && !mode_only) || binary_only)
        && own_artifact_files.is_empty()
        && deleted_file_count == 0
        && submodule_file_count == 0
        && limitations.len() == supplied_evidence_limitations
        && !parser_refused_named_files
    {
        // The schema token stays `malformed_diff` (a new limitation kind is a
        // schema change); a well-formed binary diff gets its own wording so
        // the recovery does not tell the reader to fix a valid diff.
        let (recovery, detail) = if binary_only {
            (
                "Run the analysis on a diff that includes the source changes; binary and file-mode changes are not analyzed.",
                NON_TEXT_ONLY_DETAIL,
            )
        } else {
            (
                "Provide a valid unified diff and re-run the analysis.",
                "The non-empty diff input contained no parseable file changes or hunks.",
            )
        };
        limitations.push(
            AnalysisLimitation::new(
                AnalysisLimitationKind::MalformedDiff,
                AnalysisStage::DiffParse,
                AnalysisRecovery::new(AnalysisRecoveryKind::Retry, recovery)?,
            )
            .with_detail(detail)?,
        );
    }

    // #4375: a stream truncated after a valid file header is incomplete, not
    // complete. A textual header parsed but the section closed without a
    // validated hunk body, so those changed lines cannot have been missed by
    // the adapters — they were never read. The typed contract forbids a
    // complete outcome from carrying limitations, so this must route the
    // outcome kind itself to `unsupported_input` via MalformedDiff (as the
    // zero-file arm above does), not decorate a `no_changed_lines` result.
    // A truncated stream is also not garbage: the disclosure above names the
    // truncation when the result is empty, and this detail pins the exact
    // evidence. The gate's exclusions (gitlink and binary sections) are
    // per-section, so a valid hunkless section elsewhere in the diff cannot
    // suppress this evidence. There is deliberately no `limitations.is_empty()`
    // guard: a truncation observed beside an adapter or generated-file
    // limitation is independent evidence and must survive into the typed
    // outcome (a Rust-disabled or generated-skip diff with a truncated
    // section still names the truncation), while diffs whose only refused
    // content is deliberately quarantined (combined hunks, conflict markers)
    // and diffs whose only malformed arm is the zero-file arm produce zero
    // truncated sections and never stack a second MalformedDiff.
    if !diff_text.trim().is_empty() && is_truncated_diff_stream(truncated_file_sections) {
        limitations.push(
            AnalysisLimitation::new(
                AnalysisLimitationKind::MalformedDiff,
                AnalysisStage::DiffParse,
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::Retry,
                    "Re-run the analysis with the complete diff stream.",
                )?,
            )
            .with_detail(format!(
                "{truncated_file_sections} file section(s) parsed a header but no hunk body; \
                 the diff appears truncated."
            ))?,
        );
    }

    // #4952: a whole-file CRLF↔LF rewrite churns every line to the diff
    // loader while the parsed text is identical modulo line endings, so the
    // probes — including the static_unknown family — run on text-unchanged
    // lines and look unexplained. Disclose the churn as a typed limitation.
    // It is a disclosure, not an incomplete analysis: the changed scope was
    // fully analyzed, so it may ride on a complete outcome and must not
    // route the kind to partial_with_limitations by itself.
    let eol_only_churn_files = analysis_changed_files
        .iter()
        .filter(|file| file_is_eol_only_churn(file, &raw_line1_bom_paths))
        .map(|file| file.path.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    if !eol_only_churn_files.is_empty() {
        let listed = bounded_path_listing(&eol_only_churn_files);
        limitations.push(
            AnalysisLimitation::new(
                AnalysisLimitationKind::EolOnlyChurn,
                AnalysisStage::DiffParse,
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::Retry,
                    "Normalize line endings (for example with .gitattributes or an editor \
                     EOL setting) and re-run the analysis to remove the churn.",
                )?,
            )
            .with_affected_items(eol_only_churn_files.len() as u64)?
            .with_detail(format!(
                "{} file(s) changed only in line endings; probes treat text as unchanged: {listed}",
                eol_only_churn_files.len()
            ))?,
        );
    }

    // #15324: a source file git printed as binary (a `-diff` or `binary`
    // attribute, or a NUL byte) carried no hunk, so its change was not
    // analyzed. The result must not read as complete over it. The parser
    // already dropped paths outside the requested scope; ripr's own artifacts
    // and a copy destination read whole as added source are not unread.
    let binary_sources = binary_rendered_source_paths(&binary_paths, |path| {
        diff::is_ripr_artifact_path_under(path, &artifact_roots)
            || changed_files
                .iter()
                .any(|file| file.path == path && !file.added_lines.is_empty())
    });
    if !binary_sources.is_empty() {
        limitations.push(
            AnalysisLimitation::new(
                AnalysisLimitationKind::LanguageScopeUnsupported,
                AnalysisStage::DiffParse,
                AnalysisRecovery::new(AnalysisRecoveryKind::EditSource, BINARY_SOURCE_RECOVERY)?,
            )
            .with_affected_items(binary_sources.len() as u64)?
            .with_detail(binary_source_detail(&binary_sources))?,
        );
    }

    super::import_redirect::withhold_class_pins(
        &mut findings,
        &changed_files,
        &[deleted_paths.as_slice(), binary_paths.as_slice()].concat(),
        some_files_unread,
    );
    name_old_paths(&mut findings, &renamed_from, &options.root);
    sort::sort_findings(&mut findings);
    cancellation::checkpoint()?;
    let mut summary_result = summary::summarize_findings(rust_changed_files, &findings);
    for (language, files) in &changed_files_by_language {
        summary_result.record_changed_files_by_language(language.as_str(), *files);
    }
    // #10719: a routed language whose adapter produced no count (not enabled,
    // not compiled in, or it errored) still changed files. The summary must
    // list them, so a consumer reading `summary` alone never sees "no files
    // changed" for a diff that `analysis_outcome` reports as skipped or
    // failed. An adapter that returned a result keeps its own count
    // (including an honest zero and its own generated/excluded-path
    // denominator), so only labels outside every recorded adapter family are
    // added here.
    let family = |label: &str| match LanguageId::from_wire(label) {
        Some(LanguageId::JavaScript) => Some(LanguageId::TypeScript),
        other => other,
    };
    let recorded: Vec<LanguageId> = summary_result
        .changed_files_by_language
        .iter()
        .filter_map(|count| family(&count.language))
        .collect();
    for (label, files) in routed_changed_file_counts(&analysis_changed_files) {
        if !family(label).is_some_and(|family| recorded.contains(&family)) {
            summary_result.record_changed_files_by_language(label, files);
        }
    }

    limitations.extend(limitations_from_language_runs(&language_runs)?);
    if let Some(scope) = &partial_scope {
        limitations.push(partial_scope_limitation(scope)?);
    }

    let changed_line_count = changed_files
        .iter()
        .map(|file| {
            file.added_lines
                .len()
                .saturating_add(file.removed_lines.len())
        })
        .sum::<usize>();
    let mut changed_line_index = crate::analysis_outcome::ChangedLineIndex::default();
    for file in changed_files.iter() {
        changed_line_index.record(
            super::stable_path_text(&file.path),
            file.added_lines.iter().map(|line| line.new_side_line),
        );
        // Only the Rust stub route reads these (#21814).
        if file.path.extension().is_some_and(|ext| ext == "rs") {
            changed_line_index.record_removed_lines(
                super::stable_path_text(&file.path),
                file.removed_lines
                    .iter()
                    .map(|line| (line.new_side_line, line.text.clone())),
            );
        }
    }
    for (path, setting) in configured_exclusions {
        changed_line_index.record_configured_exclusion(path, setting);
    }
    // #16977: the deletion fact the stderr disclosure above names, kept on the
    // run-local index so a structured consumer (the MCP empty-scope hint)
    // can say a deletion-only diff is why nothing was analyzed.
    for path in &deleted_paths {
        changed_line_index.record_deleted(deleted_path_text(path));
    }
    if non_deletion_section_count > 0 {
        changed_line_index.record_other_file_sections();
    }
    // #18053: "only test code changed" holds for the run only when every
    // language with changed files vouched for it and nothing went unseen; a
    // deleted source file is a change no adapter read.
    // Routed counts cover a language whose adapter did not run (not built
    // in, not selected) and so reported no count of its own.
    let changed_language_counts = changed_files_by_language
        .iter()
        .map(|(language, count)| (language.as_str(), *count))
        .chain(routed_changed_file_counts(&analysis_changed_files))
        .collect::<Vec<_>>();
    crate::analysis::evidence_only::retain_only_when_every_language_vouches(
        &mut limitations,
        &changed_language_counts,
        &evidence_only_languages,
        !deleted_sources.is_empty(),
    );
    let kind = if limitations.iter().any(|limitation| {
        matches!(
            limitation.kind,
            AnalysisLimitationKind::CombinedHunkUnsupported
                | AnalysisLimitationKind::UnresolvedConflictMarkers
                | AnalysisLimitationKind::MalformedDiff
        )
    }) {
        AnalysisOutcomeKind::UnsupportedInput
    } else if limitations
        .iter()
        .any(|limitation| !limitation.kind.is_advisory_disclosure())
    {
        // #4952: the EOL-only disclosure alone does not make the analysis
        // partial; see the limitation push above.
        AnalysisOutcomeKind::PartialWithLimitations
    } else if changed_files.is_empty() {
        // #6606: a supplied Perl (or other supplied-evidence) finding can
        // survive an empty Rust diff. NoScope requires zero counts; findings
        // must not be dropped behind that validation failure.
        if findings.is_empty() {
            AnalysisOutcomeKind::NoScope
        } else {
            AnalysisOutcomeKind::CompleteWithFindings
        }
    } else if changed_line_count == 0 {
        AnalysisOutcomeKind::NoChangedLines
    } else if findings.is_empty() && candidate_line_count == 0 {
        AnalysisOutcomeKind::NoBehavioralCandidates
    } else if findings.is_empty() {
        AnalysisOutcomeKind::CompleteNoFindings
    } else {
        AnalysisOutcomeKind::CompleteWithFindings
    };
    // #21609: deleted source beside other changes is carried by the typed
    // outcome, so JSON, SARIF and `--format agent` name it too. It never
    // changes `kind`, computed above. A deletion-only diff (`no_scope`) is
    // already named by the scope disclosures.
    if !deleted_sources.is_empty() && kind != AnalysisOutcomeKind::NoScope {
        limitations.push(
            AnalysisLimitation::new(
                AnalysisLimitationKind::DeletedSourceFiles,
                AnalysisStage::DiffParse,
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::VerifySeparately,
                    DELETED_SOURCE_RECOVERY,
                )?,
            )
            .with_affected_items(deleted_sources.len() as u64)?
            .with_detail(deleted_source_detail(&deleted_sources))?,
        );
    }
    let mut input_digest = Sha256::new();
    input_digest.update(diff_text.as_bytes());
    // The same diff under a different scope is a different analysis subject.
    if let Some(suffix) = diff_scope.identity_suffix() {
        input_digest.update(suffix.as_bytes());
    }
    let input_digest = input_digest.finalize();
    let input_identity = format!(
        "sha256:{}",
        input_digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let analysis_outcome = Some(AnalysisOutcome::new(
        kind,
        AnalysisIdentity {
            base_revision: options.base.clone(),
            input_identity: Some(input_identity),
            git_candidate_subject: options.resolved_subject_identity.clone(),
            ..AnalysisIdentity::default()
        },
        AnalysisOutcomeCounts {
            changed_file_count: changed_files.len() as u64,
            changed_line_count: changed_line_count as u64,
            candidate_line_count: candidate_line_count as u64,
            probe_count: findings.len() as u64,
            finding_count: findings.len() as u64,
        },
        limitations,
    )?);

    // Seal and self-check the internal per-language accounting. It is derived
    // from the same dispositions as the public projection above but is not
    // read by `AnalysisOutcome.kind` or any output in this slice; a
    // contradiction here is an internal accounting bug, not an input failure.
    let mut diff_language_aggregate = DiffLanguageAggregate::new(scope_label);
    for outcome in diff_outcomes {
        diff_language_aggregate.record(outcome);
    }
    let diff_language_aggregate = diff_language_aggregate.finish();
    // An invariant check that cannot change what a release build reports:
    // a contradiction is an accounting bug for tests and debug builds to
    // surface, never an analysis failure.
    debug_assert!(
        super::language_outcome::reconcile(
            &diff_language_aggregate,
            languages,
            &findings,
            analysis_outcome.as_ref()
        )
        .is_ok(),
        "{:?}",
        super::language_outcome::reconcile(
            &diff_language_aggregate,
            languages,
            &findings,
            analysis_outcome.as_ref()
        )
    );
    let language_view =
        super::language_outcome::LanguageCompletenessView::from_aggregate(&diff_language_aggregate);
    debug_assert!(
        language_view.reconcile_public_runs(&language_runs).is_ok(),
        "{:?}",
        language_view.reconcile_public_runs(&language_runs)
    );
    #[cfg(test)]
    if let Ok(mut aggregates) = DIFF_AGGREGATES.lock() {
        aggregates.insert(options.root.clone(), diff_language_aggregate);
    }

    Ok(AnalysisResult {
        value_origins,
        harness_projections,
        analysis_outcome,
        summary: summary_result,
        findings,
        preview_language_advisories: preview_advisories,
        language_runs,
        partial_scope,
        // The diff/worktree entry points overwrite this with the loader's
        // effective base (#3940); every other path involves no base.
        effective_base: None,
        uncommitted_source_paths: Vec::new(),
        analyzed_revisions: None,
        untracked_source_paths: Vec::new(),
        ignored_source_paths: Vec::new(),
        rust_diagnostic_origins,
        rust_consumed_sources,
        owner_opt_outs,
        language_view: Some(language_view),
        changed_lines: Some(changed_line_index),
        preview_fact_caches,
    })
}

/// #18014: a finding that names an old-file line in a file the diff renamed
/// also names the old path that line counts in. Every adapter's findings pass
/// here, and a finding with no old line or no stated rename is left alone.
fn name_old_paths(
    findings: &mut [Finding],
    renamed_from: &std::collections::BTreeMap<PathBuf, PathBuf>,
    root: &std::path::Path,
) {
    if renamed_from.is_empty() {
        return;
    }
    for finding in findings {
        if finding.base_line.is_none() {
            continue;
        }
        let file = &finding.probe.location.file;
        let relative = file.strip_prefix(root).unwrap_or(file);
        finding.base_file = renamed_from.get(relative).cloned();
    }
}

/// Distinct finding lines on the candidate side. A base-side record (a
/// deleted or moved line, #7587) sits at a projected coordinate, not a changed
/// candidate line, so it is left out. Only preview adapters reach this count;
/// the Rust adapter reports its own `candidate_line_count`.
fn candidate_lines_from_findings(findings: &[Finding]) -> usize {
    findings
        .iter()
        .filter(|finding| !finding.source_currentness.is_base_side())
        .map(|finding| {
            (
                finding.probe.location.file.clone(),
                finding.probe.location.line,
            )
        })
        .collect::<BTreeSet<_>>()
        .len()
}

fn limitations_from_language_runs(
    language_runs: &[LanguageRun],
) -> Result<Vec<AnalysisLimitation>, String> {
    language_runs
        .iter()
        .map(|run| {
            let (kind, recovery) = match run.status {
                LanguageRunStatus::Unavailable | LanguageRunStatus::Invalid => (
                    AnalysisLimitationKind::LanguageAdapterUnavailable,
                    AnalysisRecoveryKind::EnableLanguage,
                ),
                // #6828: a configured managed producer was invoked and
                // failed. `producer_failure` + `inspect_failure` names the
                // real exporter failure; `enable_language` would re-advise a
                // configuration the user already made.
                LanguageRunStatus::Failed => (
                    AnalysisLimitationKind::ProducerFailure,
                    AnalysisRecoveryKind::InspectFailure,
                ),
                LanguageRunStatus::Partial => (
                    AnalysisLimitationKind::ProducerFailure,
                    AnalysisRecoveryKind::InspectFailure,
                ),
                LanguageRunStatus::Ok => return Ok(None),
            };
            let detail = run
                .reason
                .clone()
                .unwrap_or_else(|| format!("{} adapter did not complete.", run.language));
            let recovery_detail = failed_run_recovery_detail(run, &detail);
            Ok(Some(
                AnalysisLimitation::new(
                    kind,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(recovery, recovery_detail.to_string())?,
                )
                .with_detail(bounded_language_run_detail(&run.language, &detail))?,
            ))
        })
        .collect::<Result<Vec<_>, String>>()
        .map(|items| items.into_iter().flatten().collect())
}

/// Recovery text for a language run that did not complete (#17960).
///
/// The exporter wording belongs to a failed `perl` run only (#6828): it is the
/// one language whose facts come from a configured external producer. An
/// adapter that stopped on an internal error (#11132) is a ripr defect, not
/// something in the user's project, and any other failed run gets neutral
/// wording instead of advice about a language the project may not contain.
fn failed_run_recovery_detail(run: &LanguageRun, reason: &str) -> &'static str {
    if run.status != LanguageRunStatus::Failed {
        return "Inspect the adapter result and re-run the analysis.";
    }
    if reason.starts_with(ADAPTER_PANIC_REASON_PREFIX) {
        return "This is an internal ripr error, not a problem in your project. Re-run the \
                analysis; if it repeats, report the `ripr: internal error` text printed on \
                stderr. Findings for other languages are unaffected.";
    }
    if run.language == "perl" {
        return "Fix the failing Perl facts exporter named in the detail (exit status, \
                timeout, or spawn error) and re-run the analysis.";
    }
    "Inspect the failure named in the detail and re-run the analysis."
}

fn bounded_language_run_detail(language: &str, reason: &str) -> String {
    let detail = format!("{language}: {reason}");
    detail
        .chars()
        .take(crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
        .collect()
}

pub(crate) fn run_repo_pipeline_with_oracle_policy(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[LanguageId],
) -> Result<AnalysisResult, String> {
    // #3237/#3277: repo mode seeds probes from the live tree; a subject
    // input is a diff-semantics contract and fails closed here.
    if let Some(subject) = options.git_candidate.as_ref() {
        return Err(crate::domain::GitCandidateSubjectError::ExecutionFailed {
            detail: format!(
                "git candidate subjects are diff-semantics inputs; repo mode cannot execute subject `{}`",
                subject.candidate_tree.as_str()
            ),
        }
        .to_string());
    }

    run_repo_pipeline_with_oracle_policy_and_rust_config(
        options,
        oracle_policy,
        languages,
        &crate::config::RustLanguageConfig::default(),
        &crate::config::LanguagesConfig::default(),
    )
}

pub(crate) fn run_repo_pipeline_with_oracle_policy_and_rust_config(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    languages: &[LanguageId],
    rust_config: &crate::config::RustLanguageConfig,
    language_config: &crate::config::LanguagesConfig,
) -> Result<AnalysisResult, String> {
    let mut findings: Vec<Finding> = Vec::new();
    let mut value_origins = crate::value_origins::ValueOrigins::default();
    let mut rust_diagnostic_origins =
        crate::analysis::diagnostic_origin::RustDiagnosticOrigins::default();
    let mut rust_consumed_sources =
        crate::analysis::consumed_source::ConsumedRustSources::default();
    // Same accounting as the diff loop (#2103): `changed_rust_files` carries
    // the Rust adapter's count only; every adapter records its own count.
    let mut rust_production_files: usize = 0;
    let mut files_by_language: Vec<(LanguageId, usize)> = Vec::new();
    let mut language_runs: Vec<LanguageRun> = Vec::new();
    let mut rust_harness_projections: Vec<
        crate::analysis::harness_projection::TestHarnessProjection,
    > = Vec::new();
    // Internal per-language accounting (#6470). Derived from the same
    // outcomes as the public `language_runs`, which stays the
    // non-success-only projection.
    let mut repo_language_aggregate = LanguageAggregate::new_repo();
    // The shared TypeScript adapter serves both ids; merge its result once
    // per family while recording an outcome per label (#10013).
    let mut typescript_family_merged = false;
    let mut typescript_repo_scope_excluded_files = None;
    for language in languages {
        cancellation::checkpoint()?;
        // Non-abort contract (see the diff loop above): preview-language
        // failures are recorded. In a mixed-language repo run, Rust failures
        // are one child outcome and sibling evidence is retained (#6470).
        if !is_preview_language(*language) {
            let attempted = contain_adapter_panic(options, LanguageId::Rust, || {
                RustAdapter.analyze_repo_with_rust_config(options, oracle_policy, rust_config)
            });
            match attempted {
                Ok(result) => {
                    cancellation::checkpoint()?;
                    let skipped_reason = (result.skipped_files > 0).then(|| {
                        format!(
                            "{} generated or vendored Rust file(s) skipped from static analysis by the generated-file conventions, generator headers, `cargo vendor` crates or configured patterns",
                            result.skipped_files
                        )
                    });
                    let outcome = LanguageAnalysisOutcomeV1::from_repo_result(
                        LanguageId::Rust,
                        &result,
                        skipped_reason,
                    );
                    language_runs.extend(outcome.compat_run());
                    repo_language_aggregate.record(outcome);
                    rust_harness_projections = result.harness_projections;
                    rust_diagnostic_origins = result.rust_diagnostic_origins;
                    rust_consumed_sources = result.rust_consumed_sources;
                    value_origins.extend(result.value_origins);
                    findings.extend(result.findings);
                    rust_production_files += result.production_files;
                    files_by_language.push((LanguageId::Rust, result.production_files));
                }
                Err(reason) => {
                    if !repo_includes_preview_languages(languages)
                        || rust_repo_err_must_propagate(&reason)
                    {
                        return Err(reason);
                    }
                    let status = rust_repo_run_status_for_err(&reason);
                    repo_language_aggregate.record(LanguageAnalysisOutcomeV1::from_repo_err(
                        LanguageId::Rust,
                        reason.clone(),
                        status,
                    ));
                    language_runs.push(LanguageRun {
                        language: LanguageId::Rust.as_str().to_string(),
                        status,
                        reason: Some(reason),
                    });
                }
            }
            continue;
        }
        let attempted = match language {
            LanguageId::TypeScript | LanguageId::JavaScript => {
                contain_adapter_panic(options, *language, || {
                    analyze_typescript_repo(options, oracle_policy, &language_config.typescript)
                })
            }
            LanguageId::Python => contain_adapter_panic(options, *language, || {
                analyze_python_repo(options, oracle_policy)
            }),
            LanguageId::Perl => contain_adapter_panic(options, *language, || {
                analyze_perl_repo(options, oracle_policy)
            }),
            LanguageId::Rust => {
                continue;
            }
        };
        match attempted {
            Ok(result) => {
                cancellation::checkpoint()?;
                // Mirror the Rust repo path's generated-file skip
                // disclosure: a capped/partial preview run records a
                // `Partial` language run on the shared channel, so human
                // and JSON output render the limitation and gates fail
                // closed on the partial denominator (#3554, #2109).
                let outcome = LanguageAnalysisOutcomeV1::from_repo_result(*language, &result, None);
                language_runs.extend(outcome.compat_run());
                repo_language_aggregate.record(outcome);
                let repeat_typescript_pass =
                    matches!(language, LanguageId::TypeScript | LanguageId::JavaScript)
                        && std::mem::replace(&mut typescript_family_merged, true);
                if !repeat_typescript_pass {
                    if matches!(language, LanguageId::TypeScript | LanguageId::JavaScript) {
                        typescript_repo_scope_excluded_files = result.file_accounting.skipped;
                    }
                    value_origins.extend(result.value_origins);
                    rust_consumed_sources.absorb(result.rust_consumed_sources);
                    findings.extend(result.findings);
                    // The shared adapter's file total covers the whole
                    // TS/JS family. With both ids selected it is attributed
                    // to `typescript` whatever the id order, so the summary
                    // does not depend on which id ran first; a single-id run
                    // keeps its own label (#10013).
                    let both_typescript_ids = languages.contains(&LanguageId::TypeScript)
                        && languages.contains(&LanguageId::JavaScript);
                    let family_label = if both_typescript_ids {
                        LanguageId::TypeScript
                    } else {
                        *language
                    };
                    files_by_language.push((family_label, result.production_files));
                }
            }
            Err(reason) => {
                let status = adapter_run_status_for_err(&reason);
                // The failed language is one child; its siblings' evidence
                // is already recorded and untouched.
                repo_language_aggregate.record(LanguageAnalysisOutcomeV1::from_repo_err(
                    *language,
                    reason.clone(),
                    status,
                ));
                language_runs.push(LanguageRun {
                    language: language.as_str().to_string(),
                    status,
                    reason: Some(reason),
                });
            }
        }
    }

    // Detect preview-language files anywhere in the workspace regardless of
    // adapter enablement, so a repo-scope clean result is never silently
    // presented as Rust-grade clean when TypeScript/JavaScript/Python files
    // exist but are not analyzed (RIPR-SPEC-0082, #1111).
    let discovered_preview_files = super::workspace::discover_routed_language_files(&options.root);
    let mut preview_advisories = preview_advisories_from_discovered(
        &discovered_preview_files,
        languages,
        // The TypeScript repo adapter receives these path rules. Other repo
        // adapters above still select their inputs with default path rules.
        &crate::config::LanguagesConfig {
            typescript: language_config.typescript.clone(),
            ..Default::default()
        },
    );
    attach_nested_python_packages(&mut preview_advisories, &options.root);
    for outcome in repo_not_selected_outcomes(&discovered_preview_files, languages) {
        repo_language_aggregate.record(outcome);
    }
    let repo_language_aggregate = repo_language_aggregate.finish();
    // Internal invariant check; never changes what a release build reports.
    debug_assert!(
        super::language_outcome::reconcile(&repo_language_aggregate, languages, &findings, None)
            .is_ok(),
        "{:?}",
        super::language_outcome::reconcile(&repo_language_aggregate, languages, &findings, None)
    );
    let language_view =
        super::language_outcome::LanguageCompletenessView::from_aggregate(&repo_language_aggregate);
    debug_assert!(
        language_view.reconcile_public_runs(&language_runs).is_ok(),
        "{:?}",
        language_view.reconcile_public_runs(&language_runs)
    );
    #[cfg(test)]
    if let Ok(mut aggregates) = REPO_AGGREGATES.lock() {
        aggregates.insert(options.root.clone(), repo_language_aggregate);
    }

    sort::sort_findings(&mut findings);
    cancellation::checkpoint()?;
    let mut summary_result = summary::summarize_findings(rust_production_files, &findings);
    summary_result.typescript_repo_scope_excluded_files = typescript_repo_scope_excluded_files;
    for (language, files) in files_by_language {
        summary_result.record_changed_files_by_language(language.as_str(), files);
    }

    Ok(AnalysisResult {
        value_origins,
        harness_projections: rust_harness_projections,
        analysis_outcome: None,
        summary: summary_result,
        findings,
        preview_language_advisories: preview_advisories,
        language_runs,
        // Repo-scope analysis indexes the whole workspace; the partial
        // diff-selection budget (RIPR-PROP-0019) does not apply here.
        partial_scope: None,
        effective_base: None,
        uncommitted_source_paths: Vec::new(),
        analyzed_revisions: None,
        untracked_source_paths: Vec::new(),
        ignored_source_paths: Vec::new(),
        rust_diagnostic_origins,
        rust_consumed_sources,
        // Owner opt-outs are a diff-scope disclosure (#13819); repo scope
        // reports every owner.
        owner_opt_outs: Vec::new(),
        language_view: Some(language_view),
        changed_lines: None,
        preview_fact_caches: Vec::new(),
    })
}

/// Build repo-scope preview advisories by walking the workspace for
/// preview-language files, grouped by language, regardless of enablement.
#[cfg(all(test, feature = "lang-typescript"))]
fn detect_repo_preview_advisories(
    root: &std::path::Path,
    enabled: &[LanguageId],
    language_config: &crate::config::LanguagesConfig,
) -> Vec<PreviewLanguageAdvisory> {
    let discovered = super::workspace::discover_preview_language_files(root);
    preview_advisories_from_discovered(&discovered, enabled, language_config)
}

/// Repo-mode `not_selected` outcomes for preview-language files discovered in
/// the workspace whose adapter the language set did not select. Counts keep
/// JavaScript apart from TypeScript. Perl is included even when its adapter is
/// not compiled in, matching the advisory.
fn repo_not_selected_outcomes(
    discovered: &[(LanguageId, std::path::PathBuf)],
    languages: &[LanguageId],
) -> Vec<LanguageAnalysisOutcomeV1> {
    let mut counts: std::collections::BTreeMap<&'static str, (LanguageId, usize)> =
        std::collections::BTreeMap::new();
    for (language, path) in discovered {
        let selected = match language {
            LanguageId::TypeScript | LanguageId::JavaScript => {
                languages.contains(&LanguageId::TypeScript)
                    || languages.contains(&LanguageId::JavaScript)
            }
            other => languages.contains(other),
        };
        if selected {
            continue;
        }
        let (resolved, label) = if is_javascript_family_path(path) {
            (LanguageId::JavaScript, LanguageId::JavaScript.as_str())
        } else {
            (*language, language.as_str())
        };
        counts.entry(label).or_insert((resolved, 0)).1 += 1;
    }
    counts
        .into_iter()
        .map(|(label, (language, count))| {
            let reason = if language.is_available() {
                "language not in the effective [languages].enabled set"
            } else {
                "adapter not compiled into this ripr binary"
            };
            LanguageAnalysisOutcomeV1::repo_not_selected(label, count, reason)
        })
        .collect()
}

/// Name the nested Python packages on a not-enabled Python advisory, so the
/// renderers can suggest `--root <package>` without touching the filesystem
/// (#13618). Computed only for the disclosure that needs it.
fn attach_nested_python_packages(
    advisories: &mut [PreviewLanguageAdvisory],
    root: &std::path::Path,
) {
    for advisory in advisories {
        if advisory.language == LanguageId::Python.as_str() && !advisory.enabled {
            advisory.nested_packages =
                crate::config::language_detection::nested_python_packages_unclaimed(root)
                    .iter()
                    .map(|package| package.to_string_lossy().replace('\\', "/"))
                    .collect();
        }
    }
}

fn preview_advisories_from_discovered(
    discovered: &[(LanguageId, std::path::PathBuf)],
    enabled: &[LanguageId],
    language_config: &crate::config::LanguagesConfig,
) -> Vec<PreviewLanguageAdvisory> {
    let mut advisories: Vec<PreviewLanguageAdvisory> = Vec::new();
    for language in PREVIEW_LANGUAGE_ORDER {
        if !language.is_available() && *language != LanguageId::Perl {
            continue;
        }
        // An enabled advisory reports files "analyzed under preview support",
        // so it drops what the adapter's own authority refuses, as the diff
        // advisory does (#4372). A not-enabled advisory discloses presence.
        let analyzed_only = enabled.contains(language) && language.is_available();
        let files: Vec<String> = discovered
            .iter()
            .filter(|(lang, path)| {
                lang == language
                    && !(analyzed_only
                        && is_excluded_from_preview_analysis(*lang, path, language_config))
            })
            .map(|(_, path)| path.to_string_lossy().replace('\\', "/"))
            .collect();
        if files.is_empty() {
            continue;
        }
        let file_count = files.len();
        let javascript_file_count = files
            .iter()
            .filter(|path| is_javascript_family_path(std::path::Path::new(path)))
            .count();
        let sample_paths: Vec<String> = files.iter().take(3).cloned().collect();
        advisories.push(PreviewLanguageAdvisory {
            language: language.as_str().to_string(),
            file_count,
            sample_paths,
            changed_paths: files,
            javascript_file_count,
            enabled: analyzed_only,
            nested_packages: Vec::new(),
        });
    }
    advisories
}

/// Whether a routed path is a JavaScript-family source (`.js`, `.jsx`,
/// `.mjs`, `.cjs`), using the router's own exact extension lists.
fn is_javascript_family_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .and_then(super::language::ts_js_source_kind)
        == Some(super::language::TsJsSourceKind::JavaScript)
}

/// Languages that route through a compiled preview adapter, in stable order.
const PREVIEW_LANGUAGE_ORDER: &[LanguageId] = &[
    LanguageId::TypeScript,
    LanguageId::JavaScript,
    LanguageId::Python,
    LanguageId::Perl,
];

/// Build preview-language advisories by routing a stream of paths, regardless
/// of whether the adapter is enabled.
///
/// Each path is routed via `analysis::language::route`. Files that route to a
/// compiled preview language (TypeScript/JavaScript, Python, or Perl) are
/// grouped by language. For each preview language with at least one file, one
/// advisory is emitted. Perl is disclosed even when its optional adapter is
/// not compiled in, because routing Perl files is required for the honesty
/// guard. `enabled` is `true` only when the language is present in `enabled`
/// (the active `[languages]` list) and its adapter is available;
/// analyzed under the default Rust-only config still breaks the silent
/// empty-result honesty gap (RIPR-SPEC-0082, #1111).
///
/// TypeScript/JavaScript/Python remain restricted to compiled-in adapters;
/// Perl is the exception because its file presence must remain visible even
/// when the optional adapter is unavailable.
fn detect_preview_advisories<'a, I>(
    enabled: &[LanguageId],
    paths: I,
    language_config: &crate::config::LanguagesConfig,
) -> Vec<PreviewLanguageAdvisory>
where
    I: Iterator<Item = &'a diff::ChangedFile>,
{
    // `(language, file count, JavaScript-family count, changed paths)`.
    let mut counts: Vec<(LanguageId, usize, usize, Vec<String>)> = Vec::new();
    for changed in paths {
        let Some(language) = super::language::route(&changed.path) else {
            continue;
        };
        if !is_preview_language(language)
            || (!language.is_available() && language != LanguageId::Perl)
        {
            continue;
        }
        // An enabled advisory reports files "analyzed under preview support",
        // so it counts only what the adapter's own authority lets it analyze
        // (#4372). A not-enabled advisory discloses routed presence and keeps
        // the raw count.
        if enabled.contains(&language)
            && language.is_available()
            && is_excluded_from_preview_analysis(language, &changed.path, language_config)
        {
            continue;
        }
        let normalized = changed.path.to_string_lossy().replace('\\', "/");
        let javascript = usize::from(is_javascript_family_path(&changed.path));
        match counts.iter_mut().find(|(lang, _, _, _)| *lang == language) {
            Some((_, count, javascript_count, paths)) => {
                *count += 1;
                *javascript_count += javascript;
                paths.push(normalized);
            }
            None => counts.push((language, 1, javascript, vec![normalized])),
        }
    }

    let mut advisories: Vec<PreviewLanguageAdvisory> = Vec::new();
    for language in PREVIEW_LANGUAGE_ORDER {
        if let Some((_, file_count, javascript_file_count, changed_paths)) =
            counts.iter().find(|(lang, _, _, _)| lang == language)
        {
            let sample_paths: Vec<String> = changed_paths.iter().take(3).cloned().collect();
            advisories.push(PreviewLanguageAdvisory {
                language: language.as_str().to_string(),
                file_count: *file_count,
                sample_paths,
                changed_paths: changed_paths.clone(),
                javascript_file_count: *javascript_file_count,
                enabled: enabled.contains(language) && language.is_available(),
                nested_packages: Vec::new(),
            });
        }
    }
    advisories
}

/// Changed files of each enabled, available preview language that the
/// adapter refuses before counting, in stable language order.
/// Why the preview adapter skipped a changed path. The two classes take
/// different recoveries: a directory-excluded hand-written file can be
/// admitted through `handwritten_files`, while a generated NAME stays
/// excluded even when its exact path is declared (#7386 review).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PreviewSkipClass {
    GeneratedName,
    ExcludedDirectory,
    ConfiguredPattern,
}

fn detect_preview_skipped_paths<'a, I>(
    enabled: &[LanguageId],
    paths: I,
    language_config: &crate::config::LanguagesConfig,
) -> Vec<(LanguageId, PreviewSkipClass, Vec<String>)>
where
    I: Iterator<Item = &'a diff::ChangedFile>,
{
    let mut skipped: Vec<(LanguageId, PreviewSkipClass, Vec<String>)> = Vec::new();
    for changed in paths {
        let Some(language) = super::language::route(&changed.path) else {
            continue;
        };
        if !is_preview_language(language)
            || !language.is_available()
            || !enabled.contains(&language)
            || !is_excluded_from_preview_analysis(language, &changed.path, language_config)
        {
            continue;
        }
        // #13894: an operator-written pattern wins over the built-in generated
        // NAME convention, matching the Rust branch. A generated-name file no
        // pattern matches stays `GeneratedName` and incomplete.
        let skip_class =
            if preview_skip_configured_pattern(language, &changed.path, language_config) {
                PreviewSkipClass::ConfiguredPattern
            } else if preview_skip_generated_name(language, &changed.path) {
                PreviewSkipClass::GeneratedName
            } else {
                PreviewSkipClass::ExcludedDirectory
            };
        let normalized = changed.path.to_string_lossy().replace('\\', "/");
        match skipped
            .iter_mut()
            .find(|(lang, class, _)| *lang == language && *class == skip_class)
        {
            Some((_, _, paths)) => paths.push(normalized),
            None => skipped.push((language, skip_class, vec![normalized])),
        }
    }
    skipped.sort_by_key(|(language, _, _)| {
        PREVIEW_LANGUAGE_ORDER
            .iter()
            .position(|ordered| ordered == language)
    });
    skipped
}

/// Whether a skipped preview path was excluded because its file NAME marks
/// it generated (versus an excluded-directory convention the
/// `handwritten_files` list can admit). The TypeScript predicate is gated
/// behind `lang-typescript`; without that feature the TypeScript adapter
/// never runs, so no TypeScript path can be a generated-name skip.
#[cfg(feature = "lang-typescript")]
fn preview_skip_generated_name(language: LanguageId, path: &std::path::Path) -> bool {
    match language {
        LanguageId::TypeScript | LanguageId::JavaScript => {
            crate::config::is_detectable_generated_typescript_path(path)
        }
        LanguageId::Python => crate::config::is_detectable_generated_python_path(path),
        LanguageId::Rust | LanguageId::Perl => false,
    }
}

#[cfg(not(feature = "lang-typescript"))]
fn preview_skip_generated_name(language: LanguageId, path: &std::path::Path) -> bool {
    match language {
        LanguageId::Python => crate::config::is_detectable_generated_python_path(path),
        LanguageId::Rust | LanguageId::Perl | LanguageId::TypeScript | LanguageId::JavaScript => {
            false
        }
    }
}

fn preview_skip_configured_pattern(
    language: LanguageId,
    path: &std::path::Path,
    language_config: &crate::config::LanguagesConfig,
) -> bool {
    match language {
        LanguageId::Python => crate::config::path_matches_preview_excluded_patterns(
            &language_config.python.excluded_file_patterns,
            path,
        ),
        LanguageId::TypeScript | LanguageId::JavaScript => {
            crate::config::path_matches_preview_excluded_patterns(
                &language_config.typescript.excluded_file_patterns,
                path,
            )
        }
        LanguageId::Rust | LanguageId::Perl => false,
    }
}

/// Up to three paths, then "and N more", capped at 160 characters. Recovery
/// and detail texts are bounded; a long path must shorten the listing, never
/// fail the analysis.
/// #4952: a file whose every changed line pairs an identical before/after
/// text at the same coordinate changed only in line endings. The diff
/// parser strips line endings into `ChangedLine.text` (`str::lines` drops
/// the trailing `\r`), so the pairing compares EOL-normalized text. The
/// coordinate match pairs the removed line's OLD-file number
/// (`removed.line`) with the added line's NEW-file number (`added.line`):
/// for an EOL-only diff every deletion block has net-zero delta above it,
/// so the sequences coincide elementwise, while a moved line — identical
/// text at a different position — misaligns and keeps the disclosure off.
/// One unequal or misaligned pair means real content changed somewhere in
/// the file, so a missed disclosure is honest and a false one impossible
/// by construction.
/// #4959: a file whose raw line-1 diff text carried a UTF-8 BOM is excluded
/// outright. The parser strips that BOM from both sides before storage
/// (`source_line_text`), so a BOM-only rewrite pairs equal below and would
/// otherwise disclose `eol_only_churn` for what is an encoding-marker
/// change, with a recovery hint that cannot remove it. The parser can
/// distinguish the two — it recorded the raw BOM — so the pairing excludes
/// the file rather than widening the claim to "encoding marker or line
/// endings"; keeping the disclosure off is an honest miss.
fn file_is_eol_only_churn(file: &diff::ChangedFile, raw_line1_bom_paths: &[PathBuf]) -> bool {
    !raw_line1_bom_paths.contains(&file.path)
        && !file.added_lines.is_empty()
        && file.added_lines.len() == file.removed_lines.len()
        && file
            .added_lines
            .iter()
            .zip(&file.removed_lines)
            .all(|(added, removed)| added.text == removed.text && added.line == removed.line)
}

pub(crate) fn bounded_path_listing(paths: &[String]) -> String {
    // A line break in a name must not split the limitation line (#16455).
    let shown = paths
        .iter()
        .take(3)
        .map(|path| crate::terminal_text::prose_path_text(path))
        .collect::<Vec<_>>()
        .join(", ");
    let more = paths.len().saturating_sub(3);
    let listed = if more > 0 {
        format!("{shown} and {more} more")
    } else {
        shown
    };
    shortened_listing(listed, 160)
}

/// `listed` cut to at most `max` characters, ending in `…` when cut.
fn shortened_listing(listed: String, max: usize) -> String {
    if listed.chars().count() <= max {
        return listed;
    }
    let kept = listed
        .chars()
        .take(max.saturating_sub(1))
        .collect::<String>();
    // A cut must not leave half of a `\n` escape behind.
    format!("{}…", kept.trim_end_matches('\\'))
}

/// A limitation text around the listing of `paths`, never longer than a
/// limitation accepts (#20741). Long names shorten the listing, so the
/// instruction around it stays whole and the run keeps its findings.
fn limitation_text_with_listing(paths: &[String], text: impl Fn(&str) -> String) -> String {
    const MAX: usize = crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS;
    let listed = bounded_path_listing(paths);
    let whole = text(&listed);
    let excess = whole.chars().count().saturating_sub(MAX);
    if excess == 0 {
        return whole;
    }
    let room = listed.chars().count().saturating_sub(excess);
    text(&shortened_listing(listed, room))
        .chars()
        .take(MAX)
        .collect()
}

/// The stderr line naming the ripr-artifact files the intake dropped from
/// changed-scope accounting (#7663). Pure so the disclosure contract is
/// testable without capturing stderr. The recovery names the exact
/// `.gitignore` entries for the artifact roots that actually excluded the
/// files — the default `/target/ripr/`, or the writer-layer directories a
/// relocated `RIPR_CACHE_DIR` / `[perl].cache_dir` produced (#8751; PR #8901
/// review: stale `/target/ripr/` advice covers nothing when the relocated
/// cache was what the intake excluded) — because the common trigger is a
/// Python repo whose template `.gitignore` does not cover Rust-conventional
/// `target/`.
fn ripr_artifact_disclosure(
    workspace_root: &std::path::Path,
    artifact_roots: &[PathBuf],
    own_artifact_files: &[diff::ChangedFile],
) -> String {
    let listed = bounded_path_listing(
        &own_artifact_files
            .iter()
            .map(|file| file.path.to_string_lossy().replace('\\', "/"))
            .collect::<Vec<_>>(),
    );
    // Advise only for the roots that actually excluded these files: the
    // configured root set always contains `target/ripr`, and naming it for
    // a relocated-cache exclusion sends the user to a stale rule that
    // covers nothing (PR #8901 review, graphite finding).
    let normalized_files = own_artifact_files
        .iter()
        .map(|file| file.path.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    let matched_roots: Vec<&PathBuf> = artifact_roots
        .iter()
        .filter(|root| {
            let root = diff::artifact_root_pathspec(root);
            normalized_files
                .iter()
                .any(|file| file.as_str() == root || file.starts_with(&format!("{root}/")))
        })
        .collect();
    let all_roots: Vec<&PathBuf> = artifact_roots.iter().collect();
    let advice_roots: &[&PathBuf] = if matched_roots.is_empty() {
        // The intake identified these files through the roots, so an empty
        // match means only shape drift; fall back to the full set rather
        // than printing no recovery at all.
        &all_roots
    } else {
        &matched_roots
    };
    // A Cargo project's repair preflight needs the whole build directory
    // `target/` ignored (a child-only rule is insufficient), so the default
    // `target/ripr` root is advised as `/target/` there (#9006).
    let cargo_project = workspace_root.join("Cargo.toml").is_file();
    let entries = advice_roots
        .iter()
        .map(|root| {
            if cargo_project && diff::artifact_root_pathspec(root) == "target/ripr" {
                "/target/".to_string()
            } else {
                diff::artifact_root_gitignore_entry(root)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "ripr: {count} ripr artifact file(s) are tool output, not user source, \
         and were not counted as changed scope: {listed}. Add {entries} to \
         `.gitignore` to keep ripr's reports and caches out of commits.",
        count = own_artifact_files.len()
    )
}

/// Drop untracked paths no adapter would analyze from the working-tree
/// disclosures (#15902).
///
/// An installed `node_modules/` tree that `.gitignore` does not cover shows up
/// as hundreds of untracked routed files. The adapter's own excluded-path
/// authority never analyzes them, tracked or not, so naming them as
/// unanalyzed working-tree source is wrong twice: `git add -N` cannot make
/// them analyzable, and the "unanalyzed working tree" state it sets withholds
/// the repair start without a reason. The decision is
/// [`is_excluded_from_diff_and_workspace_index`]: only a path that neither
/// the diff loop nor the workspace walk reads is dropped, so a path declared
/// in `handwritten_files` stays disclosed, and so does an untracked file
/// under a TypeScript `docs/` directory, which the walk still indexes as
/// test evidence. Rust has no such authority and keeps every untracked path.
/// Tracked dirty files are never dropped: `--worktree` does read those.
fn drop_never_analyzed_untracked_paths(
    result: &mut AnalysisResult,
    language_config: &crate::config::LanguagesConfig,
) {
    let never_analyzed =
        never_analyzed_untracked_paths(&result.untracked_source_paths, language_config);
    if never_analyzed.is_empty() {
        return;
    }
    result
        .untracked_source_paths
        .retain(|path| !never_analyzed.contains(path));
    result
        .uncommitted_source_paths
        .retain(|path| !never_analyzed.contains(path));
}

/// The untracked routed paths their own language adapter refuses to analyze.
fn never_analyzed_untracked_paths(
    untracked: &[String],
    language_config: &crate::config::LanguagesConfig,
) -> std::collections::BTreeSet<String> {
    untracked
        .iter()
        .filter(|path| {
            let path = std::path::Path::new(path.as_str());
            route(path).is_some_and(|language| {
                is_excluded_from_diff_and_workspace_index(language, path, language_config)
            })
        })
        .cloned()
        .collect()
}

/// Whether a changed preview-language path is refused by its adapter's own
/// excluded-path or generated-name authority before counting.
///
/// This consults the same predicates the adapters apply ahead of
/// `changed_count += 1` (TypeScript/JavaScript #3743, Python #3672), so the
/// enabled advisory cannot present a file the adapter never analyzed. A path
/// declared in that language's `[languages.<lang>] handwritten_files` is not
/// refused: the adapter admits it past the excluded-directory conventions
/// (#7386). Perl has no excluded-path authority and is never filtered.
fn is_excluded_from_preview_analysis(
    language: LanguageId,
    path: &std::path::Path,
    language_config: &crate::config::LanguagesConfig,
) -> bool {
    match language {
        LanguageId::TypeScript | LanguageId::JavaScript => {
            is_excluded_from_typescript_preview_analysis(path, language_config)
        }
        LanguageId::Python => {
            crate::config::is_detectable_generated_python_path(path)
                || crate::config::path_matches_preview_excluded_patterns(
                    &language_config.python.excluded_file_patterns,
                    path,
                )
                || ((crate::config::is_detectable_excluded_python_path(path)
                    || crate::config::is_python_non_product_path(path))
                    && !crate::config::is_declared_handwritten_python_path(
                        &language_config.python.handwritten_files,
                        path,
                    ))
        }
        LanguageId::Rust | LanguageId::Perl => false,
    }
}

/// What the excluded-path limitation says an adapter skips. The TypeScript/JS
/// adapter also refuses docs sites, tool configuration scripts and the root
/// `scripts/` directory (#13088, #15947, #17404); the Python adapter refuses its own non-product files (#17404),
/// so each sentence names only what that adapter skips.
fn excluded_path_skip_kinds(language: LanguageId) -> &'static str {
    match language {
        LanguageId::TypeScript => {
            "generated files, vendored, dependency, build-output and cache directories, \
             docs sites, tool configuration scripts and the root `scripts/` directory"
        }
        LanguageId::Python => {
            "generated files, vendored, dependency, build-output and cache directories, \
             Sphinx `docs/conf.py`, type-check examples (`typing_tests/`) and root build scripts \
             (`setup.py`, `noxfile.py`)"
        }
        _ => "generated files and vendored, dependency, build-output and cache directories",
    }
}

/// Whether the TypeScript/JS adapter's generated-name and excluded-directory
/// authorities refuse `path`. The authorities are real in every feature lane
/// (like the Python ones), so the diff-scope guard measures the same admitted
/// diff in a rust-only build as in a full build (#10730).
fn is_excluded_from_typescript_preview_analysis(
    path: &std::path::Path,
    language_config: &crate::config::LanguagesConfig,
) -> bool {
    is_excluded_from_typescript_workspace_index(path, language_config)
        || (crate::config::is_typescript_non_product_path(path)
            && !crate::config::is_declared_handwritten_typescript_path(
                &language_config.typescript.handwritten_files,
                path,
            ))
}

/// Whether the TypeScript/JS workspace walk also refuses `path`, so it can
/// supply neither a changed owner nor test evidence. This is the diff-loop
/// authority without the `docs/` and tool-config rules, which are diff-only
/// (#13088, #15947): the walk keeps indexing `docs/` because libraries keep
/// tests there, and keeps reading tool configs for alias and runner detection.
fn is_excluded_from_typescript_workspace_index(
    path: &std::path::Path,
    language_config: &crate::config::LanguagesConfig,
) -> bool {
    crate::config::is_detectable_generated_typescript_path(path)
        || crate::config::path_matches_preview_excluded_patterns(
            &language_config.typescript.excluded_file_patterns,
            path,
        )
        || (crate::config::is_detectable_excluded_typescript_path(path)
            && !crate::config::is_declared_handwritten_typescript_path(
                &language_config.typescript.handwritten_files,
                path,
            ))
}

/// Whether `path` is read by neither the diff loop nor the workspace walk of
/// its language adapter (#15902). Narrower than
/// [`is_excluded_from_preview_analysis`] for TypeScript/JS, where `docs/` is
/// skipped as changed scope but still indexed. The Python walk applies the
/// same three authorities as its diff loop, so the two agree there.
pub(crate) fn is_excluded_from_diff_and_workspace_index(
    language: LanguageId,
    path: &std::path::Path,
    language_config: &crate::config::LanguagesConfig,
) -> bool {
    match language {
        LanguageId::TypeScript | LanguageId::JavaScript => {
            is_excluded_from_typescript_workspace_index(path, language_config)
        }
        LanguageId::Python | LanguageId::Rust | LanguageId::Perl => {
            is_excluded_from_preview_analysis(language, path, language_config)
        }
    }
}

#[cfg(feature = "lang-typescript")]
fn analyze_typescript_diff(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    changed_files: &[diff::ChangedFile],
    typescript_config: &crate::config::TypescriptLanguageConfig,
) -> Result<LanguageDiffResult, String> {
    let _ = oracle_policy;
    TypeScriptAdapter::analyze_diff_with_handwritten_env(options, changed_files, typescript_config)
}

#[cfg(not(feature = "lang-typescript"))]
fn analyze_typescript_diff(
    _options: &AnalysisOptions,
    _oracle_policy: &OraclePolicy,
    _changed_files: &[diff::ChangedFile],
    _typescript_config: &crate::config::TypescriptLanguageConfig,
) -> Result<LanguageDiffResult, String> {
    unavailable_language(LanguageId::TypeScript)
}

/// What a preview adapter reports for a diff that touches none of its
/// language, without indexing the workspace: no findings, no limitations, no
/// changed files and no cache work.
#[cfg(feature = "lang-python")]
fn untouched_preview_result() -> LanguageDiffResult {
    LanguageDiffResult {
        value_origins: Default::default(),
        findings: Vec::new(),
        harness_projections: Vec::new(),
        changed_files: 0,
        candidate_line_count: 0,
        changed_files_by_language: Vec::new(),
        partial_scope: None,
        skipped_files: 0,
        limitations: Vec::new(),
        rust_diagnostic_origins: Default::default(),
        rust_consumed_sources: Default::default(),
        preview_fact_cache: crate::analysis::language::PreviewFactCacheStats::zero_work(),
        owner_opt_outs: Vec::new(),
    }
}

#[cfg(feature = "lang-python")]
fn analyze_python_diff(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    changed_files: &[diff::ChangedFile],
    python_config: &crate::config::PythonLanguageConfig,
) -> Result<LanguageDiffResult, String> {
    let _ = oracle_policy;
    PythonAdapter::analyze_diff_with_handwritten_env(options, changed_files, python_config)
}

#[cfg(not(feature = "lang-python"))]
fn analyze_python_diff(
    _options: &AnalysisOptions,
    _oracle_policy: &OraclePolicy,
    _changed_files: &[diff::ChangedFile],
    _python_config: &crate::config::PythonLanguageConfig,
) -> Result<LanguageDiffResult, String> {
    unavailable_language(LanguageId::Python)
}

#[cfg(feature = "lang-typescript")]
fn analyze_typescript_repo(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    typescript_config: &crate::config::TypescriptLanguageConfig,
) -> Result<LanguageRepoResult, String> {
    let _ = oracle_policy;
    TypeScriptAdapter::analyze_repo_with_handwritten_env(options, typescript_config)
}

#[cfg(not(feature = "lang-typescript"))]
fn analyze_typescript_repo(
    _options: &AnalysisOptions,
    _oracle_policy: &OraclePolicy,
    _typescript_config: &crate::config::TypescriptLanguageConfig,
) -> Result<LanguageRepoResult, String> {
    unavailable_language(LanguageId::TypeScript)
}

#[cfg(feature = "lang-python")]
fn analyze_python_repo(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
) -> Result<LanguageRepoResult, String> {
    PythonAdapter.analyze_repo(options, oracle_policy)
}

#[cfg(not(feature = "lang-python"))]
fn analyze_python_repo(
    _options: &AnalysisOptions,
    _oracle_policy: &OraclePolicy,
) -> Result<LanguageRepoResult, String> {
    unavailable_language(LanguageId::Python)
}

/// Classify a Perl adapter `Err` into a `LanguageRunStatus` (Campaign 31
/// item 2). A packet that was supplied but failed an ingestion integrity check
/// (fingerprint/coherence/capability/path/id/digest) surfaces as `Invalid` —
/// the producer emitted something untrustworthy, and that is distinct from the
/// adapter simply being unavailable (no packet path, feature off, read error,
/// parse error, or schema mismatch). A *configured* managed producer that was
/// invoked and failed (#6828) surfaces as `Failed` via the adapter's
/// `PERL_PRODUCER_FAILURE_REASON_PREFIX` marker, so the typed limitation can
/// name the real exporter failure instead of the generic missing-packet
/// advice. The non-abort contract is preserved either way: the run is
/// recorded, never propagated.
fn adapter_run_status_for_err(reason: &str) -> LanguageRunStatus {
    // Integrity-check failures all carry the `ingestion:` prefix emitted by
    // `PerlFactPacket::validate_ingestion`. A threaded producer failure
    // carries the adapter's `producer failure: ` marker. Everything else is
    // an availability/config failure.
    #[cfg(feature = "lang-perl")]
    if reason.starts_with(super::language::PERL_PRODUCER_FAILURE_REASON_PREFIX) {
        return LanguageRunStatus::Failed;
    }
    // #11132: a contained adapter panic is a failed run, not an absent one.
    if reason.starts_with(ADAPTER_PANIC_REASON_PREFIX) {
        return LanguageRunStatus::Failed;
    }
    if reason.starts_with("ingestion:") {
        LanguageRunStatus::Invalid
    } else {
        LanguageRunStatus::Unavailable
    }
}

#[cfg(feature = "lang-perl")]
fn analyze_perl_diff(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
    changed_files: &[diff::ChangedFile],
) -> Result<LanguageDiffResult, String> {
    PerlAdapter.analyze_diff(options, oracle_policy, changed_files)
}

#[cfg(not(feature = "lang-perl"))]
fn analyze_perl_diff(
    _options: &AnalysisOptions,
    _oracle_policy: &OraclePolicy,
    _changed_files: &[diff::ChangedFile],
) -> Result<LanguageDiffResult, String> {
    unavailable_language(LanguageId::Perl)
}

#[cfg(feature = "lang-perl")]
fn analyze_perl_repo(
    options: &AnalysisOptions,
    oracle_policy: &OraclePolicy,
) -> Result<LanguageRepoResult, String> {
    PerlAdapter.analyze_repo(options, oracle_policy)
}

#[cfg(not(feature = "lang-perl"))]
fn analyze_perl_repo(
    _options: &AnalysisOptions,
    _oracle_policy: &OraclePolicy,
) -> Result<LanguageRepoResult, String> {
    unavailable_language(LanguageId::Perl)
}

#[cfg(any(
    not(feature = "lang-typescript"),
    not(feature = "lang-python"),
    not(feature = "lang-perl")
))]
fn unavailable_language<T>(language: LanguageId) -> Result<T, String> {
    Err(format!(
        "language `{}` is not available in this ripr binary; {}",
        language.as_str(),
        language.unavailable_adapter_recovery()
    ))
}

/// Rebase every finding/probe location prefix from the materialized
/// candidate root onto the named repository root (#3279 R4). The
/// relative path is preserved exactly; a path outside the materialized
/// root is left untouched (fail-open on the rewrite is honest — the
/// analyzer produced it from candidate bytes).
fn rebase_finding_paths_to_repository(
    result: &mut AnalysisResult,
    materialized_root: &std::path::Path,
    repository_root: &std::path::Path,
) {
    let rebase = |path: &std::path::Path| -> std::path::PathBuf {
        path.strip_prefix(materialized_root).map_or_else(
            |_| path.to_path_buf(),
            |relative| repository_root.join(relative),
        )
    };
    result.value_origins.rebase(rebase);
    for finding in &mut result.findings {
        finding.probe.location.file = rebase(&finding.probe.location.file);
    }
}

/// The analysis-outcome limitation for unchanged source files a preview
/// adapter could not read (non-UTF-8, permissions): tests living in them are
/// not part of the evidence, so the result cannot claim a complete denominator.
fn unread_sources_limitation(
    language: LanguageId,
    unread: usize,
) -> Result<AnalysisLimitation, String> {
    AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::Retry,
            "Restore read access to the files or re-encode them as UTF-8, then re-run the analysis.",
        )?,
    )
    .with_affected_items(unread as u64)?
    .with_detail(format!(
        "{unread} {} source file(s) could not be read (permissions or non-UTF-8 encoding) and are not part of the evidence; a test in them is not considered.",
        language.as_str()
    ))
}

/// The analysis-outcome limitation for a `limited_partial_scope` run. Its
/// recovery shares the widen wording of the human, JSON and LSP surfaces, and
/// its detail never claims "at least 0" uninspected lines when every changed
/// file was selected.
fn partial_scope_limitation(scope: &PartialDiffScope) -> Result<AnalysisLimitation, String> {
    AnalysisLimitation::new(
        AnalysisLimitationKind::DiffScopeOversized,
        AnalysisStage::AnalysisPipeline,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::IncreaseConfiguredLimit,
            format!("To widen the analyzed partition, {}.", scope.widen_instruction()),
        )?,
    )
    .with_affected_items(scope.uninspected_changed_lines_lower_bound.max(1) as u64)?
    .with_detail(if scope.has_known_uninspected_scope() {
        format!(
            "The run analyzed {} changed line(s) and left at least {} changed line(s) outside the selected partition.",
            scope.selected_changed_lines, scope.uninspected_changed_lines_lower_bound
        )
    } else {
        format!(
            "The run analyzed {} changed line(s); every changed file ripr's language adapters read was selected, but the budget was exceeded, so the result stays partial.",
            scope.selected_changed_lines
        )
    })
}

// The well-formed binary- or mode-only detail; its owner is
// `AnalysisLimitation::is_non_text_only` (#15862).
use crate::analysis_outcome::NON_TEXT_ONLY_DETAIL;

/// True when every git file section is a complete binary or mode-change
/// section and no `@@` hunk exists: a valid diff that carries nothing ripr
/// analyzes. Any other section (a bare or truncated header, a lone mode line,
/// a malformed binary sentinel) keeps the generic malformed-diff wording.
fn has_only_non_text_changes(diff_text: &str) -> bool {
    non_text_only_shape(diff_text).is_some()
}

/// What a diff of only complete binary or mode-change sections carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NonTextShape {
    /// At least one section changes binary bytes of a path a language
    /// adapter routes, or of a path the header does not name unambiguously.
    CarriesBinary,
    /// No section changes a source byte: every section only changes a file
    /// mode (#17359) or the bytes of an asset no adapter routes, such as
    /// `logo.png` (#17362), exactly as a `.md` edit beside it would be.
    ModeOnly,
}

/// The shape of a diff whose every git file section is a complete binary or
/// mode-change section with no `@@` hunk, or `None` for any other diff.
fn non_text_only_shape(diff_text: &str) -> Option<NonTextShape> {
    let mut sections = 0usize;
    let mut section: Option<NonTextSection> = None;
    let mut all_ok = true;
    let mut binary = false;
    for line in diff_text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with("@@") {
            return None;
        }
        if line.starts_with("diff --git ") {
            if let Some(done) = section {
                all_ok &= done.is_complete();
                binary |= done.carries_source_binary();
            }
            section = Some(NonTextSection {
                asset: crate::analysis::diff_intake_disclosure::git_header_names_unrouted_path(
                    line.trim_start_matches("diff --git "),
                ),
                ..NonTextSection::default()
            });
            sections += 1;
            continue;
        }
        if let Some(section) = section.as_mut() {
            section.read(line);
        }
    }
    if let Some(done) = section {
        all_ok &= done.is_complete();
        binary |= done.carries_source_binary();
    }
    (sections > 0 && all_ok).then_some(if binary {
        NonTextShape::CarriesBinary
    } else {
        NonTextShape::ModeOnly
    })
}

/// What one `diff --git` section has shown of a non-text change (#15862).
#[derive(Clone, Copy, Default)]
struct NonTextSection {
    /// #17362: the header names one path no language adapter routes, and no
    /// rename or copy line names a routed one.
    asset: bool,
    sentinel: bool,
    old_mode: bool,
    new_mode: bool,
    patch: BinaryPatchState,
}

impl NonTextSection {
    fn read(&mut self, line: &str) {
        if crate::analysis::diff_intake_disclosure::metadata_line_names_routed_path(line) {
            self.asset = false;
        }
        if self.patch == BinaryPatchState::Absent {
            if line == "GIT binary patch" {
                self.patch = BinaryPatchState::Header;
                return;
            }
            self.sentinel |= is_binary_sentinel(line);
            self.old_mode |= is_git_mode_line(line, "old mode ");
            self.new_mode |= is_git_mode_line(line, "new mode ");
            return;
        }
        self.patch = self.patch.after(line);
    }

    /// A binary sentinel or a started binary patch: the section changes bytes.
    fn carries_binary(self) -> bool {
        self.sentinel || self.patch != BinaryPatchState::Absent
    }

    /// Binary bytes of a path that is not an unrouted asset (#17362).
    fn carries_source_binary(self) -> bool {
        self.carries_binary() && !self.asset
    }

    /// A started binary patch must be complete, whatever mode lines precede
    /// it; otherwise a sentinel or a full mode pair is required.
    fn is_complete(self) -> bool {
        match self.patch {
            BinaryPatchState::Absent => self.sentinel || (self.old_mode && self.new_mode),
            state => state == BinaryPatchState::BlockEnd,
        }
    }
}

/// A `git diff --binary` patch: the `GIT binary patch` marker, then one or
/// more blocks of a `literal <n>` or `delta <n>` line, base85 data lines and a
/// blank line (#15862). Every data line is checked for shape; any other line
/// inside the patch makes it invalid, and only a closed block completes it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum BinaryPatchState {
    #[default]
    Absent,
    Header,
    Size,
    Data,
    BlockEnd,
    Invalid,
}

impl BinaryPatchState {
    fn after(self, line: &str) -> Self {
        match self {
            Self::Header | Self::BlockEnd if is_binary_patch_size(line) => Self::Size,
            Self::Size | Self::Data if is_base85_data_line(line) => Self::Data,
            Self::Data if line.is_empty() => Self::BlockEnd,
            _ => Self::Invalid,
        }
    }
}

/// `old mode <m>` / `new mode <m>` with a six-digit octal Git mode (#15862);
/// `old mode invalid` is not a mode change.
fn is_git_mode_line(line: &str, prefix: &str) -> bool {
    line.strip_prefix(prefix)
        .is_some_and(|mode| mode.len() == 6 && mode.bytes().all(|b| matches!(b, b'0'..=b'7')))
}

/// One line of Git's base85 binary payload: a length character (`A`-`Z` for
/// 1-26 bytes, `a`-`z` for 27-52) then exactly `ceil(len / 4) * 5` characters
/// of Git's base85 alphabet (#15862). The payload is not decoded.
fn is_base85_data_line(line: &str) -> bool {
    let Some((&first, encoded)) = line.as_bytes().split_first() else {
        return false;
    };
    let decoded = match first {
        b'A'..=b'Z' => usize::from(first - b'A') + 1,
        b'a'..=b'z' => usize::from(first - b'a') + 27,
        _ => return false,
    };
    encoded.len() == decoded.div_ceil(4) * 5
        && encoded
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&()*+-;<=>?@^_`{|}~".contains(b))
}

fn is_binary_patch_size(line: &str) -> bool {
    ["literal ", "delta "].iter().any(|prefix| {
        line.strip_prefix(prefix)
            .is_some_and(|size| !size.is_empty() && size.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// `Binary files <old> and <new> differ` with a non-empty path on each side.
/// Paths may be quoted, carry a custom prefix (`--no-prefix`, mnemonic
/// prefixes) or contain ` and `, so any split point that leaves both sides
/// non-empty qualifies; `Binary files nonsense differ` has none.
fn is_binary_sentinel(line: &str) -> bool {
    let Some(rest) = line
        .strip_prefix("Binary files ")
        .and_then(|rest| rest.strip_suffix(" differ"))
    else {
        return false;
    };
    rest.match_indices(" and ")
        .any(|(at, sep)| at > 0 && at + sep.len() < rest.len())
}

/// A diff-parse limitation located at a file: the parser read the input as
/// a diff and refused named content, so the input is not garbage.
pub(crate) fn names_parsed_file_limitation(limitation: &AnalysisLimitation) -> bool {
    limitation.producer_stage == AnalysisStage::DiffParse && limitation.path.is_some()
}

/// Stderr note for an empty `--diff` input (#17359).
fn empty_diff_input_disclosure(from_stdin: bool) -> &'static str {
    if from_stdin {
        "ripr: the diff piped on stdin is empty, so nothing was analyzed. \
         This empty result says nothing about whether changed behavior is tested; \
         check that the command producing the diff wrote one."
    } else {
        "ripr: the --diff file is empty, so nothing was analyzed. \
         This empty result says nothing about whether changed behavior is tested; \
         check that the --diff path points to the diff you meant."
    }
}

/// Stderr note for an empty Git range that ripr loaded itself (#20513).
///
/// The claim is no wider than the diff that was read, and only a root-scoped
/// diff can be widened by `--root`. The next step must be able to change the
/// result: committing does not when the base moves with `HEAD`, or when
/// `--head` names another ref. It names no example revision, because a root
/// commit or a depth-1 clone has no parent to resolve.
fn empty_git_range_disclosure(input: &GitRangeInput) -> String {
    use crate::agent::loop_commands::shell_arg;
    let GitRangeInput {
        base,
        head,
        scope,
        root,
    } = input;
    let (under_root, outside_root) = match scope {
        GitRangeScope::AnalyzedRoot => (
            " under the analyzed root",
            root.as_ref().map(
                |_| " If the changes are outside that root, pass `--root` naming their directory.",
            ),
        ),
        GitRangeScope::WholeRepository => ("", None),
    };
    let outside_root = outside_root.unwrap_or_default();
    let next_step = if head == "HEAD" {
        let root_arg = root
            .as_deref()
            .map(|root| format!(" --root {}", shell_arg(root)))
            .unwrap_or_default();
        format!(
            "this command does not read uncommitted edits, so run `ripr check{root_arg}`, \
             which reads edits to tracked files, or pass `--base <rev>` naming an earlier \
             commit to analyze committed changes."
        )
    } else {
        format!(
            "this command analyzes only commits, so pass `--base <rev>` naming a commit \
             before `{head}`, or `--head <rev>` naming the commits you meant."
        )
    };
    format!(
        "ripr: the {base}...{head} range has no changes{under_root}, so nothing was \
         analyzed.{outside_root} This empty result says nothing about whether changed \
         behavior is tested; {next_step}"
    )
}

/// Stderr note for a non-empty diff that parsed to zero changed files.
fn zero_file_diff_disclosure(diff_text: &str, from_stdin: bool) -> &'static str {
    if has_only_non_text_changes(diff_text) {
        "ripr: the diff changes only binary files or file modes; there are no text hunks to analyze. \
         This empty result reflects an empty analysis scope, not sufficient tests. \
         Run ripr on a diff that includes the source changes."
    } else if from_stdin {
        "ripr: the diff input contained no parseable file changes (0 hunks, 0 files). \
         If this is unexpected, verify the diff piped on stdin is a valid unified diff. \
         The empty result may not reflect sufficient tests \u{2014} it reflects an empty analysis scope."
    } else {
        "ripr: the diff input contained no parseable file changes (0 hunks, 0 files). \
         If this is unexpected, verify the --diff path points to a valid unified diff. \
         The empty result may not reflect sufficient tests \u{2014} it reflects an empty analysis scope."
    }
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "Tests assert an expected file-system error via `.expect_err(\"why\")`; the closure-style helper makes the expected failure mode part of the assertion message."
)]
mod tests;
