#[cfg(any(feature = "lang-perl", feature = "lang-python"))]
use super::language::LanguageAdapter;
#[cfg(feature = "lang-perl")]
use super::language::PerlAdapter;
#[cfg(feature = "lang-python")]
use super::language::PythonAdapter;
#[cfg(feature = "lang-typescript")]
use super::language::TypeScriptAdapter;
use super::language::{
    LanguageDiffResult, LanguageId, LanguageRepoResult, PartialDiffScope, RustAdapter,
    diff_limit_env, is_script_language, positive_limit_from_env, route, unanalyzed_source_language,
};
use super::{
    AnalysisOptions, AnalysisResult, LanguageRun, LanguageRunStatus, PreviewLanguageAdvisory, diff,
    preview_family_names, sort, summary,
};
use crate::analysis::cancellation;
use crate::analysis::committed_source;
use crate::analysis::diff_scope_filter::{DiffIntake, DiffScopeFilter};

use crate::analysis::diff_intake_disclosure::{
    BINARY_SOURCE_RECOVERY, binary_rendered_source_paths, binary_source_detail,
    deleted_files_disclosure,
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
fn contain_adapter_panic<T>(
    options: &AnalysisOptions,
    language: LanguageId,
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let contained = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        #[cfg(test)]
        injected_adapter_panic::fire(&options.root, language);
        run()
    }));
    #[cfg(not(test))]
    let _ = options;
    match contained {
        Ok(result) => result,
        Err(_payload) => Err(format!(
            "{ADAPTER_PANIC_REASON_PREFIX}the {} adapter stopped on an internal error while analyzing this workspace; its findings are unavailable for this run",
            language.as_str()
        )),
    }
}

/// Test-only fault injection for [`contain_adapter_panic`] (#11132): raise a
/// panic inside the adapter call for an armed `(root, language)`, so tests
/// drive the production containment through check, pilot, LSP and MCP.
/// Keyed by workspace root so concurrent tests never see each other's arming.
#[cfg(test)]
pub(crate) mod injected_adapter_panic {
    use super::LanguageId;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static ARMED: Mutex<BTreeSet<(PathBuf, String)>> = Mutex::new(BTreeSet::new());

    /// Disarms on drop.
    pub(crate) struct Armed(PathBuf, String);

    impl Drop for Armed {
        fn drop(&mut self) {
            if let Ok(mut armed) = ARMED.lock() {
                armed.remove(&(self.0.clone(), self.1.clone()));
            }
        }
    }

    pub(crate) fn arm(root: &Path, language: LanguageId) -> Armed {
        let key = (root.to_path_buf(), language.as_str().to_string());
        if let Ok(mut armed) = ARMED.lock() {
            armed.insert(key.clone());
        }
        Armed(key.0, key.1)
    }

    pub(super) fn fire(root: &Path, language: LanguageId) {
        let due = ARMED
            .lock()
            .map(|armed| armed.contains(&(root.to_path_buf(), language.as_str().to_string())))
            .unwrap_or(false);
        if due {
            std::panic::resume_unwind(Box::new("injected language adapter panic (#11132)"));
        }
    }
}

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

/// Changed files routed to each language in `configured` (languages an
/// inherited config enables that this binary lacks), in diff order.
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
                "Rebuild ripr with Cargo feature `{feature}` to analyze these files, as the inherited ripr.toml enables {}, and re-run the analysis.",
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
                    )
                })
            })
        });
        let result = committed_source::with_overlay(overlay.clone(), || {
            run_pipeline_for_diff_text_with_language_config(
                options,
                oracle_policy,
                languages,
                rust_config,
                language_config,
                intake,
                &loaded.text,
            )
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
        bind_effective_base(&mut result, loaded.effective_base)?;
        Ok(result)
    })
}

/// Build the committed-content overlay for a committed-history diff and
/// disclose the dirty paths it cannot place back into discovery.
fn committed_history_overlay(
    options: &AnalysisOptions,
) -> Result<Option<std::sync::Arc<committed_source::CommittedSourceOverlay>>, CoreError> {
    let Some(overlay) = committed_source::probe(&options.root, options.git_timeout)? else {
        return Ok(None);
    };
    if crate::stderr_diagnostics() {
        let dirty = overlay.dirty_paths().collect::<Vec<_>>();
        eprintln!(
            "{}",
            terminal_safe(format!(
                "ripr: committed-history diff; reading HEAD content for {} tracked file(s) with uncommitted changes: {}",
                dirty.len(),
                dirty.join(", ")
            ))
        );
    }
    if let Some(message) =
        committed_paths_missing_disclosure(&overlay.committed_paths_missing_on_disk())
    {
        eprintln!("{}", terminal_safe(message));
    }
    Ok(Some(std::sync::Arc::new(overlay)))
}

/// Tracked files that exist at HEAD but were deleted from the working tree
/// cannot be discovered by the working-tree walk; name them so the
/// committed-history result is not read as covering them.
fn committed_paths_missing_disclosure(paths: &[String]) -> Option<String> {
    const MAX_NAMED_PATHS: usize = 3;
    if paths.is_empty() {
        return None;
    }
    let mut named = paths
        .iter()
        .take(MAX_NAMED_PATHS)
        .map(|path| crate::terminal_text::prose_path_text(path))
        .collect::<Vec<_>>();
    if paths.len() > MAX_NAMED_PATHS {
        named.push(format!("{} more", paths.len() - MAX_NAMED_PATHS));
    }
    Some(format!(
        "ripr: {} tracked file(s) exist at HEAD but are deleted in the working tree ({}); \
         the committed-history analysis could not discover them. Restore them or commit the \
         deletion, then re-run.",
        paths.len(),
        named.join(", ")
    ))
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
    // first-publish window). The disclosure fields stay empty here, which
    // is honest because this consumer renders neither field; the check
    // output surfaces (CLI, MCP) keep `Run` and their disclosures.
    if disclosure_probes == super::DisclosureProbes::Skip {
        let mut result = run_pipeline_for_diff_text_with_language_config(
            options,
            oracle_policy,
            languages,
            rust_config,
            language_config,
            intake,
            &loaded.text,
        )?;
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
        bind_effective_base(&mut result, loaded.effective_base)?;
        Ok(result)
    })
}

/// #7292/#7716 test seam, invocation-scoped: the probe-worker observer the
/// driving test installs on its own thread. The worktree pipeline captures
/// the observer from the invoking thread before spawning the worker, so a
/// worker signals only the observer of the invocation that spawned it — an
/// ordinary parallel `Run` test registers nothing, and its worker can never
/// satisfy (or be waited on by) another test's seam. This replaces the
/// earlier process-global flag pair, whose unconditional worker-body store
/// let sibling `Run` invocations flip a `Skip` test's "never started"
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
        let rust_match_arm_scope = outcome.rust_match_arm_scope.take();
        let mut identity = outcome.identity.clone();
        identity.base_revision = Some(base.clone());
        *outcome = AnalysisOutcome::new(
            outcome.kind,
            identity,
            outcome.counts,
            outcome.limitations.clone(),
        )?;
        // The loader resolves an omitted base without changing the analyzed bytes.
        outcome.rust_match_arm_scope = rust_match_arm_scope;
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
             no analyzable Rust, TypeScript, Python, or Perl files found. Those changes were \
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
         no analyzable Rust, TypeScript, Python, or Perl files found. {verdict}"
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
fn unanalyzed_source_files(
    changed_files: &[diff::ChangedFile],
) -> (std::collections::BTreeMap<&'static str, usize>, Vec<String>) {
    let mut by_language = std::collections::BTreeMap::<&'static str, usize>::new();
    let mut paths = Vec::new();
    // Scripts do not downgrade a run that analyzed other source; they are
    // named by `unanalyzed_script_disclosure_message` instead. A diff with no
    // analyzable source keeps them as a limitation, so a script-only run is
    // never reported complete.
    let analyzed_other_source = changed_files.iter().any(|file| route(&file.path).is_some());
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

/// The typed limitation for changed source files in languages no ripr adapter
/// reads (Go, Java, C, ...). `None` when the diff has none. Without it
/// a Go-only diff read as `no_behavioral_candidates (analysis complete)` and a
/// Rust + Go diff reported only the Rust half as a complete analysis.
fn unanalyzed_source_language_limitation(
    changed_files: &[diff::ChangedFile],
) -> Result<Option<AnalysisLimitation>, String> {
    const MAX_NAMED_PATHS: usize = 3;
    let (by_language, paths) = unanalyzed_source_files(changed_files);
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
                AnalysisRecoveryKind::InspectFailure,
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
fn scope_matched_nothing_error(scope: &DiffScopeFilter, files: &OutOfScopeFiles) -> String {
    format!(
        "scope_filter_matched_nothing: `{}` left none of the {} changed file(s) in scope ({}); \
         analysis was not run and this is not a clean result. Repair route: patterns are \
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
pub(crate) const DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV: &str = "RIPR_MAX_DIFF_CHANGED_PYTHON_LINES";

/// Default ceiling on the number of added/removed TypeScript diff lines that
/// may enter the TypeScript adapter (#10730). Counts the whole TS/JS source
/// family the one adapter reads (`.ts`/`.tsx`/`.mts`/`.cts` and
/// `.js`/`.jsx`/`.mjs`/`.cjs`); see [`LanguageId::TypeScript`]'s routing.
const DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT: usize = 2_000;

/// Env override for [`DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT`].
pub(crate) const DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV: &str =
    "RIPR_MAX_DIFF_CHANGED_TYPESCRIPT_LINES";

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
/// voice as the Rust guard's message. The exact `diff_scope_oversized:`
/// prefix keeps `is_diff_scope_oversized`, the LSP limited-snapshot
/// conversion and the CLI exit-2 path working unchanged (#10730). The named
/// counts admit only files the adapter would probe.
fn enforce_changed_language_line_limit(
    changed_files: &[diff::ChangedFile],
    language: LanguageId,
    language_label: &str,
    limit_env: &str,
    line_limit: usize,
    language_config: &crate::config::LanguagesConfig,
) -> Result<(), String> {
    let changed_line_count = changed_language_line_count(changed_files, language, language_config);
    if changed_line_count <= line_limit {
        return Ok(());
    }
    let changed_file_count = changed_files
        .iter()
        .filter(|file| language_admits_changed_path(&file.path, language, language_config))
        .count();
    Err(format!(
        "diff_scope_oversized: {changed_line_count} changed {language_label} lines across \
         {changed_file_count} {language_label} files exceed the {limit_env} limit ({line_limit}); \
         analysis was not run to protect runner memory before probe expansion. Repair route: \
         reduce the diff scope, split the extraction PR, run a narrower diff, or raise the \
         limit via {limit_env}=<number>. To analyze a subset, pass `--path <glob>` and/or \
         `--exclude <glob>` to `ripr check` (repeatable, repository-relative; files left out \
         are reported as not analyzed). From a pre-commit hook, set those flags in the \
         hook's `args:`, or skip this hook for one commit with `SKIP=ripr git commit ...`."
    ))
}

/// Fail closed before any preview adapter runs when an enabled preview
/// language's diff exceeds its changed-line budget (#10730). Checked at the
/// dispatch level — not inside the adapters — because a preview adapter
/// failure is non-abort (recorded in `language_runs`), while this refusal is
/// infra-class and must propagate exactly like the Rust guard's, so the
/// `diff_scope_oversized` prefix handling (LSP conversion, CLI exit 2,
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
) -> Result<(), String> {
    if languages.contains(&LanguageId::Python) {
        enforce_changed_language_line_limit(
            changed_files,
            LanguageId::Python,
            "Python",
            DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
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
            "TypeScript",
            DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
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
        },
        diff_text,
    )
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
) -> Result<AnalysisResult, String> {
    let diff_scope = intake.scope;
    // #9331: the scope is applied as each section's path registers, so the
    // parse-time file bound measures only what was asked for.
    let mut parsed_diff =
        diff::parse_unified_diff_bounded_scoped(diff_text, |path| diff_scope.admits(path))?;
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
    if out_of_scope.count > 0 && changed_files.is_empty() && !refused_in_scope {
        return Err(scope_matched_nothing_error(diff_scope, &out_of_scope));
    }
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
    let mut harness_projections: Vec<crate::analysis::harness_projection::TestHarnessProjection> =
        Vec::new();
    let deleted_file_count = parsed_diff.deleted_file_count;
    let deleted_paths = parsed_diff.deleted_paths;
    let binary_paths = parsed_diff.binary_paths;
    let submodule_file_count = parsed_diff.submodule_file_count;
    let symlink_file_count = parsed_diff.symlink_file_count;
    let renamed_file_count = parsed_diff.renamed_file_count;
    let pure_rename_file_count = parsed_diff.pure_rename_file_count;
    let pure_rename_paths = parsed_diff.pure_rename_paths;
    // #4959: raw line-1 BOM evidence, for the eol-only churn discrimination.
    let raw_line1_bom_paths = parsed_diff.raw_line1_bom_paths;
    // Truncated-stream evidence (#4375): file sections that parsed a textual
    // header but closed without a validated hunk body.
    let truncated_file_sections = parsed_diff.truncated_file_sections;
    let analysis_changed_files = changed_files
        .iter()
        .filter(|file| !pure_rename_paths.contains(&file.path))
        .cloned()
        .collect::<Vec<_>>();

    let mut rust_match_arm_scope = None;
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
        let mut result = contain_adapter_panic(options, LanguageId::Rust, || {
            RustAdapter.analyze_diff_for_languages_with_rust_config(
                options,
                oracle_policy,
                &analysis_changed_files,
                languages,
                rust_config,
                language_config,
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
        limitations.extend(result.limitations);
        partial_scope = result.partial_scope.clone();
        harness_projections.extend(result.harness_projections);
        rust_diagnostic_origins = result.rust_diagnostic_origins;
        rust_match_arm_scope = result.rust_match_arm_scope;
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
    // diff_scope_oversized prefix handling (LSP conversion, CLI exit 2,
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
        for (label, count) in unanalyzed_source_files(&analysis_changed_files).0 {
            diff_outcomes.push(LanguageAnalysisOutcomeV1::unsupported(
                label,
                count,
                &scope_label,
            ));
        }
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
                findings.extend(result.findings);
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
            let (adapter_name, files_name) = advisory.prose_names();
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
            let detail = if javascript_present {
                format!(
                    "{} changed {files_name} file(s), but the {adapter_name} preview adapter was not enabled or available",
                    advisory.file_count
                )
            } else {
                format!(
                    "{} changed {} file(s), but the preview adapter was not enabled or available",
                    advisory.language, advisory.file_count
                )
            };
            limitations.push(
                AnalysisLimitation::new(
                    AnalysisLimitationKind::LanguageAdapterUnavailable,
                    AnalysisStage::LanguageAdapter,
                    AnalysisRecovery::new(AnalysisRecoveryKind::EnableLanguage, recovery)?,
                )
                .with_affected_items(advisory.file_count as u64)?
                .with_detail(detail)?,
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
    // #16130: an inherited `ripr.toml` asked for these languages, and this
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
                format!(
                    "Not analyzed by the {name} preview adapter: {listed}. It skips \
                     {skipped_kinds}; if one of these is hand-written, declare its exact \
                     repository-relative path in `[{config_section}] handwritten_files` \
                     and re-run the analysis.",
                    skipped_kinds = excluded_path_skip_kinds(language),
                ),
            ),
            PreviewSkipClass::GeneratedName => (
                AnalysisRecoveryKind::RenameGeneratedMarkedSource,
                format!(
                    "Not analyzed by the {name} preview adapter: {listed}. Its file name \
                     marks it as generated, and generated-name skips have no configuration \
                     override — declaring the path in `[{config_section}] handwritten_files` \
                     cannot admit it; if it is actually hand-written, rename it so the name \
                     no longer marks it generated and re-run the analysis."
                ),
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
    .then(|| non_source_disclosure_message(&changed_files))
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
        && let Some(message) = deleted_files_disclosure(&deleted_paths, other_changes)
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
    {
        disclose!(
            "{}",
            zero_file_diff_disclosure(
                diff_text,
                options.diff_file.as_deref() == Some(std::path::Path::new("-"))
            )
        );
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
    // That path must retain the same non-text refusal as an unrenamed blob.
    let non_text_only = !copied_lines_read && has_only_non_text_changes(diff_text);
    if !diff_text.trim().is_empty()
        && ((changed_files.is_empty() && renamed_file_count == 0) || non_text_only)
        && own_artifact_files.is_empty()
        && deleted_file_count == 0
        && submodule_file_count == 0
        && limitations.len() == supplied_evidence_limitations
        && !parser_refused_named_files
    {
        // The schema token stays `malformed_diff` (a new limitation kind is a
        // schema change); a well-formed diff with only binary or mode changes
        // gets its own wording so the recovery does not tell the reader to
        // fix a valid diff.
        let (recovery, detail) = if non_text_only {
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
                AnalysisRecovery::new(
                    AnalysisRecoveryKind::InspectFailure,
                    BINARY_SOURCE_RECOVERY,
                )?,
            )
            .with_affected_items(binary_sources.len() as u64)?
            .with_detail(binary_source_detail(&binary_sources))?,
        );
    }

    sort::sort_findings(&mut findings);
    cancellation::checkpoint()?;
    let mut summary_result = summary::summarize_findings(rust_changed_files, &findings);
    for (language, files) in changed_files_by_language {
        summary_result.record_changed_files_by_language(language.as_str(), files);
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
    }
    for (path, setting) in configured_exclusions {
        changed_line_index.record_configured_exclusion(path, setting);
    }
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
    let mut analysis_outcome = Some(AnalysisOutcome::new(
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
    if let Some(outcome) = &mut analysis_outcome {
        outcome.rust_match_arm_scope = rust_match_arm_scope.and_then(|scope| {
            scope.bind_input(
                outcome.identity.input_identity.as_deref(),
                &rust_consumed_sources,
            )
        });
    }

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
            let recovery_detail = match run.status {
                LanguageRunStatus::Failed => {
                    "Fix the failing Perl facts exporter named in the detail (exit status, \
                     timeout, or spawn error) and re-run the analysis."
                }
                _ => "Inspect the adapter result and re-run the analysis.",
            };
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
                    value_origins.extend(result.value_origins);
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
        &crate::config::LanguagesConfig::default(),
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
        let sample_paths: Vec<String> = files.into_iter().take(3).collect();
        advisories.push(PreviewLanguageAdvisory {
            language: language.as_str().to_string(),
            file_count,
            sample_paths,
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
    // `(language, file count, JavaScript-family count, sample paths)`.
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
            Some((_, count, javascript_count, samples)) => {
                *count += 1;
                *javascript_count += javascript;
                if samples.len() < 3 {
                    samples.push(normalized);
                }
            }
            None => counts.push((language, 1, javascript, vec![normalized])),
        }
    }

    let mut advisories: Vec<PreviewLanguageAdvisory> = Vec::new();
    for language in PREVIEW_LANGUAGE_ORDER {
        if let Some((_, file_count, javascript_file_count, sample_paths)) =
            counts.iter().find(|(lang, _, _, _)| lang == language)
        {
            advisories.push(PreviewLanguageAdvisory {
                language: language.as_str().to_string(),
                file_count: *file_count,
                sample_paths: sample_paths.clone(),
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
    if listed.chars().count() > 160 {
        let kept = listed.chars().take(159).collect::<String>();
        // A cut must not leave half of a `\n` escape behind.
        format!("{}…", kept.trim_end_matches('\\'))
    } else {
        listed
    }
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
                || (crate::config::is_detectable_excluded_python_path(path)
                    && !crate::config::is_declared_handwritten_python_path(
                        &language_config.python.handwritten_files,
                        path,
                    ))
        }
        LanguageId::Rust | LanguageId::Perl => false,
    }
}

/// What the excluded-path limitation says an adapter skips. The TypeScript/JS
/// adapter also refuses docs sites and tool configuration scripts (#13088,
/// #15947); the Python adapter applies neither rule, so its sentence must not
/// name them.
fn excluded_path_skip_kinds(language: LanguageId) -> &'static str {
    match language {
        LanguageId::TypeScript => {
            "generated files, vendored, dependency, build-output and cache directories, \
             docs sites and tool configuration scripts"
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
        rust_match_arm_scope: None,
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
    let mut sections = 0usize;
    let mut section: Option<NonTextSection> = None;
    let mut all_ok = true;
    for line in diff_text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with("@@") {
            return false;
        }
        if line.starts_with("diff --git ") {
            all_ok &= section.is_none_or(|section| section.is_complete());
            section = Some(NonTextSection::default());
            sections += 1;
            continue;
        }
        if let Some(section) = section.as_mut() {
            section.read(line);
        }
    }
    all_ok &= section.is_none_or(|section| section.is_complete());
    sections > 0 && all_ok
}

/// What one `diff --git` section has shown of a non-text change (#15862).
#[derive(Clone, Copy, Default)]
struct NonTextSection {
    sentinel: bool,
    old_mode: bool,
    new_mode: bool,
    patch: BinaryPatchState,
}

impl NonTextSection {
    fn read(&mut self, line: &str) {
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
mod tests {
    use super::*;
    use crate::analysis::language_outcome::{DiffCompleteness, LanguageOutcomeStatus};
    use std::env::VarError;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::super::AnalysisMode;
    use super::super::language::{is_diff_scope_oversized, with_forced_diff_limit_env};
    use crate::config::OraclePolicy;

    fn temp_root(name: &str) -> Result<PathBuf, String> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("ripr-pipeline-{name}-{stamp}"));
        fs::create_dir_all(&root).map_err(|err| format!("create temp root failed: {err}"))?;
        Ok(root)
    }

    fn write(path: &std::path::Path, text: &str) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| format!("create parent failed: {err}"))?;
        }
        fs::write(path, text).map_err(|err| format!("write {} failed: {err}", path.display()))
    }

    /// A root path that is guaranteed to fail file-system traversal on both
    /// Linux and Windows: a path that points at a *file* (not a directory),
    /// so any attempt to walk it as a repository root surfaces an error.
    ///
    /// The earlier form used `/nonexistent`, which on Windows is coerced to a
    /// drive-relative path that the walker treats as an empty-but-valid root,
    /// turning the expected error into an empty `Ok` result. Using a real file
    /// as the root makes the failure mode identical across platforms.
    fn invalid_root_path() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let file_path = std::env::temp_dir().join(format!("ripr-pipeline-not-a-dir-{stamp}.txt"));
        // Create the file (not a directory). A subsequent directory walk of
        // this path fails with ENOTDIR / "not a directory" on both platforms.
        let _ = fs::write(&file_path, b"this is a file, not a directory");
        file_path
    }

    fn changed_file(path: &str) -> diff::ChangedFile {
        diff::ChangedFile {
            path: PathBuf::from(path),
            added_lines: Vec::new(),
            removed_lines: Vec::new(),
        }
    }

    /// Draft-mode diff-text options over a temp root, the shape every
    /// `run_pipeline_for_diff_text` behavioral test below uses.
    fn draft_diff_options(root: PathBuf) -> AnalysisOptions {
        AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        }
    }

    #[test]
    fn non_source_disclosure_message_names_count_and_extensions() -> Result<(), String> {
        // #2304: a docs/config-only diff yields the disclosure naming the
        // changed-file count and the observed extensions, so an empty result
        // is explained instead of reading as a clean zero.
        let files = vec![
            changed_file("docs/ROADMAP.md"),
            changed_file("docs/CHANGELOG.md"),
            changed_file("policy/ci-budget.toml"),
        ];
        let message = non_source_disclosure_message(&files)
            .ok_or_else(|| "docs-only diff must produce the disclosure".to_string())?;
        if !message.contains("3 non-source file(s)") {
            return Err(format!("disclosure must name the file count: {message}"));
        }
        if !message.contains(".md") || !message.contains(".toml") {
            return Err(format!("disclosure must list extensions: {message}"));
        }
        if message.contains(".md, .md") {
            return Err(format!("extensions must be deduplicated: {message}"));
        }
        if !message.contains("Nothing was analyzed") {
            return Err(format!("disclosure must carry the non-claim: {message}"));
        }
        Ok(())
    }

    #[test]
    fn non_source_disclosure_message_silent_for_source_or_empty_diffs() -> Result<(), String> {
        // #2304: the disclosure is scoped to the docs-only case — any
        // source-routed file, or an empty diff, suppresses it.
        let mixed = vec![
            changed_file("docs/ROADMAP.md"),
            changed_file("crates/ripr/src/lib.rs"),
        ];
        if non_source_disclosure_message(&mixed).is_some() {
            return Err("a diff containing a source file must not disclose".to_string());
        }
        let empty: Vec<diff::ChangedFile> = Vec::new();
        if non_source_disclosure_message(&empty).is_some() {
            return Err("an empty diff must not disclose".to_string());
        }
        Ok(())
    }

    #[test]
    fn non_source_disclosure_names_truncated_path_and_drops_correct_claim() -> Result<(), String> {
        // #4376(b): `+++ b/src/lib.` parses to `src/lib.`, whose extension is
        // empty. The disclosure must name the parsed path (not a bare `.`)
        // and must not call the empty result correct.
        let parsed = diff::parse_unified_diff(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.\n",
        );
        assert_eq!(
            parsed
                .iter()
                .map(|file| file.path.clone())
                .collect::<Vec<_>>(),
            vec![PathBuf::from("src/lib.")],
            "fixture precondition: the truncated header parses to `src/lib.`"
        );
        let message = non_source_disclosure_message(&parsed)
            .ok_or_else(|| "a non-routed truncated path must still disclose".to_string())?;
        if !message.contains("(src/lib.)") {
            return Err(format!("disclosure must name the parsed path: {message}"));
        }
        if message.contains("(.)") {
            return Err(format!("disclosure must not render a bare `.`: {message}"));
        }
        if message.contains("Nothing was analyzed") {
            return Err(format!(
                "a truncated source header must not be called correct: {message}"
            ));
        }
        if !message.contains("truncated") {
            return Err(format!("disclosure must name the likely cause: {message}"));
        }
        Ok(())
    }

    #[test]
    fn non_source_disclosure_names_extensionless_paths_and_keeps_correct_claim()
    -> Result<(), String> {
        // #4376(b) boundary: genuinely extensionless non-source files
        // (LICENSE, Makefile) are named and keep the #2304 non-claim.
        let files = vec![changed_file("LICENSE"), changed_file("docs/README.md")];
        let message = non_source_disclosure_message(&files)
            .ok_or_else(|| "a docs-only diff must disclose".to_string())?;
        if !message.contains("LICENSE") || !message.contains(".md") {
            return Err(format!(
                "disclosure must name path and extension: {message}"
            ));
        }
        if !message.contains("Nothing was analyzed") {
            return Err(format!("genuine non-source keeps the non-claim: {message}"));
        }
        Ok(())
    }

    fn sample_rust_diff_options(root: PathBuf) -> AnalysisOptions {
        AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        }
    }

    const SAMPLE_RUST_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,1 +1,1 @@\n-pub fn f(x: i32) -> bool { x > 1 }\n+pub fn f(x: i32) -> bool { x >= 1 }\n";

    #[test]
    fn config_excluded_rust_projects_a_typed_language_limitation() -> Result<(), String> {
        // #4376(a): a valid Rust diff under `[languages] enabled = [...]`
        // without rust must not project a complete analysis.
        for (label, languages) in [
            ("outcome-rust-excluded-ts", vec![LanguageId::TypeScript]),
            ("outcome-rust-excluded-empty", Vec::new()),
        ] {
            let root = temp_root(label)?;
            let result = run_pipeline_for_diff_text(
                &sample_rust_diff_options(root),
                &OraclePolicy::default(),
                &languages,
                &crate::config::RustLanguageConfig::default(),
                SAMPLE_RUST_DIFF,
            )?;
            let outcome = result
                .analysis_outcome
                .ok_or_else(|| format!("{label}: outcome must be projected"))?;
            assert_eq!(
                outcome.counts.changed_file_count, 1,
                "{label}: diff must parse"
            );
            assert_eq!(
                outcome.kind,
                AnalysisOutcomeKind::PartialWithLimitations,
                "{label}"
            );
            let limitation = outcome
                .limitations
                .iter()
                // A build without the typescript feature also reports that
                // adapter as unavailable; select the rust exclusion itself.
                .find(|limitation| {
                    limitation.kind == AnalysisLimitationKind::LanguageAdapterUnavailable
                        && limitation
                            .bounded_detail
                            .as_deref()
                            .is_some_and(|detail| detail.starts_with("rust changed"))
                })
                .ok_or_else(|| format!("{label}: exclusion limitation missing"))?;
            assert_eq!(limitation.affected_items, Some(1), "{label}");
            let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
            assert!(
                detail.contains("rust is not in the effective [languages].enabled set"),
                "{label}: {detail}"
            );
            assert!(
                limitation
                    .recovery
                    .detail
                    .contains("add \"rust\" to [languages].enabled"),
                "{label}: {}",
                limitation.recovery.detail
            );
        }
        Ok(())
    }

    // #4952: a whole-file CRLF→LF rewrite. The parser strips line endings
    // into ChangedLine.text, so every removed line pairs an identical added
    // text at the same new-file position — the EOL-only signal this file's
    // disclosure is built on. The removed lines carry literal CRLF endings,
    // mirroring the patch bytes git emits for the CRLF side.
    const EOL_ONLY_RUST_DIFF: &str = concat!(
        "diff --git a/src/lib.rs b/src/lib.rs\n",
        "--- a/src/lib.rs\n",
        "+++ b/src/lib.rs\n",
        "@@ -1,3 +1,3 @@\n",
        "-pub fn f(x: i32) -> bool { x > 1 }\r\n",
        "-pub fn g() -> u8 { 2 }\r\n",
        "-pub fn h() -> u8 { 3 }\r\n",
        "+pub fn f(x: i32) -> bool { x > 1 }\n",
        "+pub fn g() -> u8 { 2 }\n",
        "+pub fn h() -> u8 { 3 }\n",
    );

    #[test]
    fn eol_only_signal_is_visible_in_parsed_changed_lines() -> Result<(), String> {
        // The enabling parser property: EOL-carrying removed lines and their
        // LF-side additions pair with equal text, and the removed lines'
        // old-file coordinates equal the added lines' new-file coordinates
        // elementwise — exactly what file_is_eol_only_churn reads.
        let parsed = diff::parse_unified_diff_bounded_with_metadata(EOL_ONLY_RUST_DIFF)?;
        assert_eq!(parsed.changed_files.len(), 1);
        let file = &parsed.changed_files[0];
        assert_eq!(file.added_lines.len(), 3);
        assert_eq!(file.removed_lines.len(), 3);
        for (added, removed) in file.added_lines.iter().zip(&file.removed_lines) {
            assert_eq!(added.text, removed.text, "{added:?} vs {removed:?}");
            assert_eq!(added.line, removed.line, "{added:?} vs {removed:?}");
        }
        assert!(file_is_eol_only_churn(file, &parsed.raw_line1_bom_paths));
        Ok(())
    }

    #[test]
    fn ripr_artifact_disclosure_escapes_gitignore_metacharacters() {
        let files = [changed_file("build/cache*/nested/a.json")];
        let roots = vec![PathBuf::from("build/cache*")];
        let message = ripr_artifact_disclosure(
            std::path::Path::new("no-such-workspace-root"),
            &roots,
            &files,
        );
        assert!(message.contains(r"Add /build/cache\*/ to"), "{message}");
    }

    #[test]
    fn bom_only_rewrite_is_excluded_from_the_eol_pairing() -> Result<(), String> {
        // #4959: the parser strips a line-1 UTF-8 BOM from both sides before
        // storage, so a BOM-only rewrite parses to an elementwise-equal pair
        // — exactly the shape file_is_eol_only_churn reads. The parser saw
        // the raw BOM, so the recorded path must keep the pairing off: the
        // delta is an encoding marker, not line endings.
        let bom_removed = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n",
            "+++ b/src/lib.rs\n",
            "@@ -1,1 +1,1 @@\n",
            "-\u{feff}pub fn f(x: i32) -> bool { x > 1 }\n",
            "+pub fn f(x: i32) -> bool { x > 1 }\n",
        );
        let bom_added = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n",
            "+++ b/src/lib.rs\n",
            "@@ -1,1 +1,1 @@\n",
            "-pub fn f(x: i32) -> bool { x > 1 }\n",
            "+\u{feff}pub fn f(x: i32) -> bool { x > 1 }\n",
        );
        for (label, text) in [("bom removed", bom_removed), ("bom added", bom_added)] {
            let parsed = diff::parse_unified_diff_bounded_with_metadata(text)?;
            assert_eq!(parsed.changed_files.len(), 1, "{label}");
            let file = &parsed.changed_files[0];
            // Enabling property: the stored pair IS equal elementwise, so
            // only the recorded raw BOM can keep the disclosure honest.
            assert_eq!(file.added_lines.len(), 1, "{label}");
            assert_eq!(
                file.added_lines[0].text, file.removed_lines[0].text,
                "{label}"
            );
            assert_eq!(
                file.added_lines[0].line, file.removed_lines[0].line,
                "{label}"
            );
            assert!(
                parsed.raw_line1_bom_paths.contains(&file.path),
                "{label}: raw BOM not recorded"
            );
            assert!(
                !file_is_eol_only_churn(file, &parsed.raw_line1_bom_paths),
                "{label}"
            );
        }
        // Control: the same rewrite without a BOM on either side is genuine
        // EOL-only-shaped pairing and stays eligible (a text-identical pair
        // here would disclose; this diff shape is the pairing's input).
        let plain = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n",
            "+++ b/src/lib.rs\n",
            "@@ -1,1 +1,1 @@\n",
            "-pub fn f(x: i32) -> bool { x > 1 }\n",
            "+pub fn f(x: i32) -> bool { x > 1 }\n",
        );
        let parsed = diff::parse_unified_diff_bounded_with_metadata(plain)?;
        assert!(parsed.raw_line1_bom_paths.is_empty());
        assert!(file_is_eol_only_churn(
            &parsed.changed_files[0],
            &parsed.raw_line1_bom_paths
        ));
        Ok(())
    }

    #[test]
    fn eol_only_churn_discloses_a_typed_limitation_on_a_complete_outcome() -> Result<(), String> {
        let root = temp_root("outcome-eol-only")?;
        // The changed file is present: an absent file routes the #4586
        // absence disclosure instead of this #4952 EOL-churn control.
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn f(x: i32) -> bool { x > 1 }\npub fn g() -> u8 { 2 }\npub fn h() -> u8 { 3 }\n",
        )?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            EOL_ONLY_RUST_DIFF,
        )?;
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        // The churn is a disclosure, not an incomplete analysis: the full
        // changed scope was analyzed, so the outcome stays complete even
        // though the typed contract now carries the limitation. That is the
        // relaxed complete-outcome validation in action — a malformed
        // limitation set would have failed the run above.
        assert!(outcome.kind.is_complete(), "{outcome:?}");
        assert_eq!(outcome.counts.changed_file_count, 1);
        assert_eq!(outcome.counts.changed_line_count, 6);
        let limitation = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::EolOnlyChurn)
            .ok_or_else(|| format!("eol_only_churn limitation missing: {outcome:?}"))?;
        assert_eq!(limitation.producer_stage, AnalysisStage::DiffParse);
        assert_eq!(limitation.affected_items, Some(1));
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        assert!(
            detail
                .contains("1 file(s) changed only in line endings; probes treat text as unchanged"),
            "{detail}"
        );
        assert!(detail.contains("src/lib.rs"), "{detail}");
        Ok(())
    }

    #[test]
    fn real_content_change_does_not_disclose_eol_churn() -> Result<(), String> {
        let root = temp_root("outcome-real-change-control")?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            SAMPLE_RUST_DIFF,
        )?;
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        assert!(
            !outcome
                .limitations
                .iter()
                .any(|limitation| limitation.kind == AnalysisLimitationKind::EolOnlyChurn),
            "{outcome:?}"
        );
        Ok(())
    }

    #[test]
    fn ripr_artifact_files_are_not_counted_as_changed_scope() -> Result<(), String> {
        // #7663: a commit that swept ripr's own reports under target/ripr
        // into history (Python .gitignore templates do not cover target/)
        // must not inflate the changed-scope counts of the next analysis.
        let root = temp_root("outcome-own-artifacts")?;
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn f(x: i32) -> bool { x >= 1 }\n",
        )?;
        write(
            root.join("target/ripr/pilot/pilot-summary.md").as_path(),
            "# pilot summary\nprevious run output\n",
        )?;
        write(
            root.join("target/ripr/cache/repo-seam-facts/1.61/abc.json")
                .as_path(),
            "{}\n",
        )?;
        let diff = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n",
            "+++ b/src/lib.rs\n",
            "@@ -1,1 +1,1 @@\n",
            "-pub fn f(x: i32) -> bool { x > 1 }\n",
            "+pub fn f(x: i32) -> bool { x >= 1 }\n",
            "diff --git a/target/ripr/pilot/pilot-summary.md b/target/ripr/pilot/pilot-summary.md\n",
            "--- a/target/ripr/pilot/pilot-summary.md\n",
            "+++ b/target/ripr/pilot/pilot-summary.md\n",
            "@@ -1,2 +1,2 @@\n",
            "-# pilot summary\n",
            "-previous run output\n",
            "+# pilot summary\n",
            "+new run output\n",
            "diff --git a/target/ripr/cache/repo-seam-facts/1.61/abc.json b/target/ripr/cache/repo-seam-facts/1.61/abc.json\n",
            "--- a/target/ripr/cache/repo-seam-facts/1.61/abc.json\n",
            "+++ b/target/ripr/cache/repo-seam-facts/1.61/abc.json\n",
            "@@ -1,1 +1,1 @@\n",
            "-{}\n",
            "+{\"cached\": true}\n",
        );
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            diff,
        )?;
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        assert_eq!(
            outcome.counts.changed_file_count, 1,
            "only src/lib.rs is user changed scope: {outcome:?}"
        );
        assert_eq!(
            outcome.counts.changed_line_count, 2,
            "artifact lines must not count: {outcome:?}"
        );
        Ok(())
    }

    #[test]
    fn ripr_artifact_only_diff_stays_a_no_scope_run_not_garbage() -> Result<(), String> {
        // #7663: when the whole diff is ripr's own artifacts, the run is an
        // honest no-scope result; the garbage/malformed-diff readings must
        // stay off, and the artifact disclosure names the files.
        let root = temp_root("outcome-artifacts-only")?;
        write(
            root.join("target/ripr/pilot/pilot-summary.md").as_path(),
            "# pilot summary\nnew run output\n",
        )?;
        let diff = concat!(
            "diff --git a/target/ripr/pilot/pilot-summary.md b/target/ripr/pilot/pilot-summary.md\n",
            "--- a/target/ripr/pilot/pilot-summary.md\n",
            "+++ b/target/ripr/pilot/pilot-summary.md\n",
            "@@ -1,2 +1,2 @@\n",
            "-# pilot summary\n",
            "-previous run output\n",
            "+# pilot summary\n",
            "+new run output\n",
        );
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            diff,
        )?;
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        assert_eq!(outcome.counts.changed_file_count, 0, "{outcome:?}");
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::NoScope,
            "artifact-only diff is no scope, not malformed: {outcome:?}"
        );
        assert!(
            !outcome
                .limitations
                .iter()
                .any(|limitation| limitation.kind == AnalysisLimitationKind::MalformedDiff),
            "artifact-only diff must not read as garbage: {outcome:?}"
        );
        Ok(())
    }

    #[test]
    fn ripr_artifact_disclosure_names_files_and_gitignore_entry() {
        let files = [
            changed_file("target/ripr/pilot/pilot-summary.md"),
            changed_file("target/ripr/cache/repo-seam-facts/1.61/abc.json"),
        ];
        let message = ripr_artifact_disclosure(
            std::path::Path::new("no-such-workspace-root"),
            &[PathBuf::from("target").join("ripr")],
            &files,
        );
        assert!(message.contains("2 ripr artifact file(s)"), "{message}");
        assert!(
            message.contains("target/ripr/pilot/pilot-summary.md"),
            "{message}"
        );
        assert!(message.contains("/target/ripr/"), "{message}");
    }

    #[test]
    fn ripr_artifact_disclosure_advises_the_whole_target_dir_for_a_cargo_project()
    -> Result<(), String> {
        let dir =
            std::env::temp_dir().join(format!("ripr-disclosure-cargo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n")
            .map_err(|error| error.to_string())?;
        let files = [changed_file("target/ripr/pilot/pilot-summary.md")];
        let roots = [PathBuf::from("target").join("ripr")];
        let cargo = ripr_artifact_disclosure(&dir, &roots, &files);
        assert!(cargo.contains("Add /target/ to"), "{cargo}");
        assert!(!cargo.contains("/target/ripr/ to"), "{cargo}");
        // Without a Cargo.toml the literal root is still advised.
        let plain = dir.join("plain");
        std::fs::create_dir_all(&plain).map_err(|error| error.to_string())?;
        let other = ripr_artifact_disclosure(&plain, &roots, &files);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(other.contains("Add /target/ripr/ to"), "{other}");
        Ok(())
    }

    #[test]
    fn ripr_artifact_disclosure_advice_follows_relocated_roots() {
        // PR #8901 review (devin #7): when the intake excluded a relocated
        // cache, the recovery must name the relocated layer entries, not the
        // stale `/target/ripr/` rule that covers none of them.
        let files = [changed_file(".ripr-cache/repo-seam-facts/1.61/abc.json")];
        let roots = vec![PathBuf::from(".ripr-cache").join("repo-seam-facts")];
        let message = ripr_artifact_disclosure(
            std::path::Path::new("no-such-workspace-root"),
            &roots,
            &files,
        );
        assert!(
            message.contains("/.ripr-cache/repo-seam-facts/"),
            "{message}"
        );
        assert!(!message.contains("/target/ripr/"), "{message}");
    }

    #[test]
    fn bom_only_rewrite_does_not_disclose_eol_churn() -> Result<(), String> {
        // #4959 negative control: a diff whose only delta is a leading UTF-8
        // BOM parses to an elementwise-equal pair (the parser strips the BOM
        // from both sides), but the parser records the raw BOM, so the run
        // must keep the line-endings churn disclosure — and its
        // normalize-line-endings recovery hint — off entirely.
        let bom_only = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n",
            "+++ b/src/lib.rs\n",
            "@@ -1,1 +1,1 @@\n",
            "-\u{feff}pub fn f(x: i32) -> bool { x > 1 }\n",
            "+pub fn f(x: i32) -> bool { x > 1 }\n",
        );
        let root = temp_root("outcome-bom-only")?;
        // The changed file is present on disk: an absent file would route the
        // #4586 absence disclosure, not the #4959 EOL-churn negative control.
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn f(x: i32) -> bool { x > 1 }\n",
        )?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            bom_only,
        )?;
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        assert!(outcome.kind.is_complete(), "{outcome:?}");
        assert_eq!(outcome.counts.changed_file_count, 1);
        assert!(
            !outcome
                .limitations
                .iter()
                .any(|limitation| limitation.kind == AnalysisLimitationKind::EolOnlyChurn),
            "{outcome:?}"
        );
        Ok(())
    }

    #[test]
    fn moved_line_with_identical_text_is_not_disclosed_as_eol_only() -> Result<(), String> {
        // The line's text is identical on both sides, but its position moved:
        // parsed content changed, so the position check must keep the
        // EOL-only disclosure off.
        let moved = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n",
            "+++ b/src/lib.rs\n",
            "@@ -1,3 +1,3 @@\n",
            "-pub fn m() -> u8 { 9 }\n",
            " pub fn a() -> u8 { 1 }\n",
            " pub fn b() -> u8 { 2 }\n",
            "+pub fn m() -> u8 { 9 }\n",
        );
        let root = temp_root("outcome-moved-line-control")?;
        // The changed file is present: an absent file routes the #4586
        // absence disclosure instead of this EOL-pairing negative control.
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn a() -> u8 { 1 }\npub fn b() -> u8 { 2 }\npub fn m() -> u8 { 9 }\n",
        )?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            moved,
        )?;
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        assert!(outcome.kind.is_complete(), "{outcome:?}");
        assert!(
            !outcome
                .limitations
                .iter()
                .any(|limitation| limitation.kind == AnalysisLimitationKind::EolOnlyChurn),
            "{outcome:?}"
        );
        Ok(())
    }

    #[test]
    fn eol_only_disclosure_counts_only_the_eol_only_files() -> Result<(), String> {
        let mixed = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n",
            "+++ b/src/lib.rs\n",
            "@@ -1,1 +1,1 @@\n",
            "-pub fn f(x: i32) -> bool { x > 1 }\r\n",
            "+pub fn f(x: i32) -> bool { x > 1 }\n",
            "diff --git a/src/other.rs b/src/other.rs\n",
            "--- a/src/other.rs\n",
            "+++ b/src/other.rs\n",
            "@@ -1,1 +1,1 @@\n",
            "-pub fn g(x: i32) -> bool { x > 1 }\n",
            "+pub fn g(x: i32) -> bool { x >= 1 }\n",
        );
        let root = temp_root("outcome-eol-mixed")?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            mixed,
        )?;
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        let limitation = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::EolOnlyChurn)
            .ok_or_else(|| format!("eol_only_churn limitation missing: {outcome:?}"))?;
        assert_eq!(limitation.affected_items, Some(1));
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        assert!(detail.contains("src/lib.rs"), "{detail}");
        assert!(!detail.contains("src/other.rs"), "{detail}");
        Ok(())
    }

    const SAMPLE_GO_DIFF: &str = "diff --git a/pkg/calc.go b/pkg/calc.go\n--- a/pkg/calc.go\n+++ b/pkg/calc.go\n@@ -1,1 +1,1 @@\n-func f(x int) bool { return x > 1 }\n+func f(x int) bool { return x >= 1 }\n";

    fn unanalyzed_language_limitation(outcome: &AnalysisOutcome) -> Option<&AnalysisLimitation> {
        outcome.limitations.iter().find(|limitation| {
            limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
                && limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("languages ripr does not analyze"))
        })
    }

    #[test]
    fn unsupported_language_diff_is_a_non_claim_not_a_complete_analysis() -> Result<(), String> {
        // A Go-only diff read as `no_behavioral_candidates (analysis
        // complete)`; the changed Go behavior was never analyzed.
        let root = temp_root("outcome-go-only")?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            SAMPLE_GO_DIFF,
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert_eq!(
            outcome.counts.changed_file_count, 1,
            "fixture parses one Go file"
        );
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        assert!(!outcome.kind.is_complete());
        let limitation = unanalyzed_language_limitation(&outcome)
            .ok_or_else(|| format!("Go change must be a typed limitation: {outcome:?}"))?;
        assert_eq!(limitation.affected_items, Some(1));
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        assert!(
            detail.contains("Go: 1") && detail.contains("pkg/calc.go"),
            "{detail}"
        );
        Ok(())
    }

    #[test]
    fn mixed_rust_and_go_diff_names_the_unanalyzed_go_half() -> Result<(), String> {
        // Rust + Go: the Rust half is analyzed; the Go half must not vanish
        // behind a complete outcome.
        let root = temp_root("outcome-rust-and-go")?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &format!("{SAMPLE_RUST_DIFF}{SAMPLE_GO_DIFF}"),
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert_eq!(
            outcome.counts.changed_file_count, 2,
            "fixture parses Rust and Go"
        );
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        assert!(unanalyzed_language_limitation(&outcome).is_some());
        Ok(())
    }

    #[test]
    fn many_unanalyzed_languages_with_long_paths_stay_within_text_bounds() -> Result<(), String> {
        // Review finding: 28 languages under a deep path overflowed the
        // 512-character recovery bound and failed the whole analysis.
        let files = super::super::language::UNANALYZED_SOURCE_LANGUAGES_FOR_TESTS
            .iter()
            .map(|(extension, _)| {
                changed_file(&format!(
                    "services/payments/internal/processor/very/deep/tree/handler.{extension}"
                ))
            })
            .collect::<Vec<_>>();
        let limitation = unanalyzed_source_language_limitation(&files)?
            .ok_or_else(|| "every file is unanalyzed source".to_string())?;
        // No analyzable source beside them, so scripts count too.
        assert_eq!(limitation.affected_items, Some(files.len() as u64));
        assert!(limitation.recovery.detail.contains("more language(s)"));
        Ok(())
    }

    const SAMPLE_SHELL_DIFF: &str = "diff --git a/scripts/ci.sh b/scripts/ci.sh\n--- a/scripts/ci.sh\n+++ b/scripts/ci.sh\n@@ -1,1 +1,1 @@\n-cargo test\n+cargo test --locked\n";

    #[test]
    fn rust_and_shell_script_diff_stays_complete_and_names_the_script() -> Result<(), String> {
        // A CI script beside Rust is listed as not analyzed but does not
        // downgrade an otherwise complete analysis.
        let root = temp_root("outcome-rust-and-shell")?;
        // The changed Rust file is present: an absent file routes the #4586
        // absence disclosure instead of this script-disclosure control.
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn f(x: i32) -> bool { x >= 1 }\n",
        )?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &format!("{SAMPLE_RUST_DIFF}{SAMPLE_SHELL_DIFF}"),
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert_eq!(
            outcome.counts.changed_file_count, 2,
            "fixture parses Rust and shell"
        );
        assert!(outcome.kind.is_complete(), "{outcome:?}");
        assert!(
            unanalyzed_language_limitation(&outcome).is_none(),
            "{outcome:?}"
        );
        let files = vec![changed_file("src/lib.rs"), changed_file("scripts/ci.sh")];
        let message = unanalyzed_script_disclosure_message(&files)
            .ok_or_else(|| "the script must be named".to_string())?;
        assert!(
            message.contains("(Shell)") && message.contains("scripts/ci.sh"),
            "{message}"
        );
        Ok(())
    }

    #[test]
    fn go_beside_a_script_is_still_partial_and_counts_only_go() -> Result<(), String> {
        let files = vec![
            changed_file("src/lib.rs"),
            changed_file("pkg/calc.go"),
            changed_file("scripts/ci.sh"),
            changed_file("tools/Build.PS1"),
        ];
        let limitation = unanalyzed_source_language_limitation(&files)?
            .ok_or_else(|| "Go must still be a limitation".to_string())?;
        assert_eq!(limitation.affected_items, Some(1));
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        assert!(detail.contains("Go: 1"), "{detail}");
        assert!(
            !detail.contains("ci.sh") && !detail.contains("Shell"),
            "{detail}"
        );
        let message = unanalyzed_script_disclosure_message(&files).unwrap_or_default();
        assert!(message.contains("2 changed script file(s)"), "{message}");
        // Scripts with no analyzable source beside them stay a limitation.
        let scripts = vec![changed_file("scripts/ci.sh")];
        let limitation = unanalyzed_source_language_limitation(&scripts)?
            .ok_or_else(|| "a script-only diff must stay a limitation".to_string())?;
        assert_eq!(limitation.affected_items, Some(1));
        Ok(())
    }

    #[test]
    fn script_only_diff_stays_incomplete_and_is_disclosed_once() -> Result<(), String> {
        // Review finding: with nothing else analyzed, a script-only diff
        // must not read as a complete analysis.
        let root = temp_root("outcome-shell-only")?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            SAMPLE_SHELL_DIFF,
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert_eq!(
            outcome.counts.changed_file_count, 1,
            "fixture parses one script"
        );
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        assert!(unanalyzed_language_limitation(&outcome).is_some());
        let files = vec![changed_file("scripts/ci.sh")];
        let message = non_source_disclosure_message(&files)
            .ok_or_else(|| "a script-only diff must disclose".to_string())?;
        assert!(
            message.contains("(Shell)") && message.contains("not a clean pass"),
            "{message}"
        );
        // The non-source line already names the script, so it is named once.
        let lines = unanalyzed_disclosures(Some(message.clone()), &files);
        assert_eq!(lines, vec![message]);
        Ok(())
    }

    #[test]
    fn script_beside_a_rename_or_submodule_is_still_named() -> Result<(), String> {
        // Review finding: an edited script rename (or a script beside a
        // submodule bump) suppresses the non-source line; the script must
        // still be named instead of reading as analyzed.
        let files = vec![changed_file("scripts/test.sh")];
        let lines = unanalyzed_disclosures(None, &files);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("scripts/test.sh"), "{lines:?}");
        // Nothing to name: no line.
        assert!(unanalyzed_disclosures(None, &[changed_file("README.md")]).is_empty());
        Ok(())
    }

    #[test]
    fn rust_and_docs_diff_records_no_unanalyzed_language() -> Result<(), String> {
        // Negative control: documentation next to Rust is not source.
        let root = temp_root("outcome-rust-and-docs")?;
        let docs = "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1,1 +1,1 @@\n-old\n+new\n";
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &format!("{SAMPLE_RUST_DIFF}{docs}"),
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert_eq!(outcome.counts.changed_file_count, 2);
        assert!(
            unanalyzed_language_limitation(&outcome).is_none(),
            "{outcome:?}"
        );
        Ok(())
    }

    #[test]
    fn unsupported_language_disclosure_never_calls_the_empty_result_correct() -> Result<(), String>
    {
        let files = vec![changed_file("pkg/calc.go"), changed_file("README.md")];
        let message = non_source_disclosure_message(&files)
            .ok_or_else(|| "a Go-only diff must disclose".to_string())?;
        assert!(!message.contains("Nothing was analyzed"), "{message}");
        assert!(
            message.contains("(Go)") && message.contains("not a clean pass"),
            "{message}"
        );
        Ok(())
    }

    #[test]
    fn changed_rust_file_read_by_lexical_fallback_is_a_partial_outcome() -> Result<(), String> {
        // #4722: a changed file the Rust parser refuses loses its probe
        // shapes and its own tests. The run must disclose a typed producer
        // limitation naming the file, so downstream gates fail closed, and
        // the parsing control must stay complete.
        // #13660: a file over the nesting budget was declined by a static
        // limit, so its recovery must not tell the user to fix a syntax
        // error nor certify the file as valid (the scan runs before parsing,
        // so a real syntax error can coexist with the excess nesting).
        let deep = format!(
            "pub fn f(x: i32) -> bool {{ {}x >= 1{} }}\n",
            "(".repeat(5_000),
            ")".repeat(5_000)
        );
        let deep_and_broken = format!("{deep}pub fn broken( {{\n");
        for (label, source, degraded, recovery) in [
            (
                "lexical-fallback-changed",
                &b"pub fn f(x: i32) -> bool { x >= 1 }\npub fn broken( {\n"[..],
                true,
                "parses as Rust",
            ),
            (
                "lexical-fallback-nesting-budget",
                deep.as_bytes(),
                true,
                "nesting budget",
            ),
            (
                "lexical-fallback-nesting-budget-and-syntax-error",
                deep_and_broken.as_bytes(),
                true,
                "nesting budget",
            ),
            (
                // Parses cleanly but is Latin-1: the recovery is re-encoding.
                "lexical-fallback-not-utf8",
                &b"// caf\xe9\npub fn f(x: i32) -> bool { x >= 1 }\n"[..],
                true,
                "UTF-8",
            ),
            (
                "lexical-fallback-control",
                &b"pub fn f(x: i32) -> bool { x >= 1 }\n"[..],
                false,
                "",
            ),
        ] {
            let root = temp_root(label)?;
            write(
                &root.join("Cargo.toml"),
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            )?;
            fs::create_dir_all(root.join("src"))
                .map_err(|err| format!("{label}: create src: {err}"))?;
            fs::write(root.join("src/lib.rs"), source)
                .map_err(|err| format!("{label}: write src/lib.rs: {err}"))?;
            let result = run_pipeline_for_diff_text(
                &sample_rust_diff_options(root),
                &OraclePolicy::default(),
                &[LanguageId::Rust],
                &crate::config::RustLanguageConfig::default(),
                SAMPLE_RUST_DIFF,
            )?;
            let outcome = result
                .analysis_outcome
                .ok_or_else(|| format!("{label}: outcome must be projected"))?;
            assert_eq!(
                outcome.counts.changed_file_count, 1,
                "{label}: diff must parse"
            );
            let fallback = outcome.limitations.iter().find(|limitation| {
                limitation.kind == AnalysisLimitationKind::ProducerFailure
                    && limitation.path.as_deref() == Some("src/lib.rs")
            });
            if degraded {
                assert_eq!(
                    outcome.kind,
                    AnalysisOutcomeKind::PartialWithLimitations,
                    "{label}"
                );
                let limitation =
                    fallback.ok_or_else(|| format!("{label}: fallback limitation missing"))?;
                let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
                assert!(detail.contains("lexical fallback"), "{label}: {detail}");
                let action = &limitation.recovery.detail;
                assert!(action.contains(recovery), "{label}: {action}");
                assert!(!action.contains("valid"), "{label}: {action}");
                assert_eq!(
                    action == crate::analysis_outcome::RUST_PARSE_FAILURE_RECOVERY,
                    recovery == "parses as Rust",
                    "{label}: only a real parse failure carries the parse-failure text: {action}"
                );
            } else {
                assert!(fallback.is_none(), "{label}: {:?}", outcome.limitations);
                assert!(outcome.kind.is_complete(), "{label}: {:?}", outcome.kind);
            }
        }
        Ok(())
    }

    #[test]
    fn enabled_rust_does_not_project_a_config_exclusion() -> Result<(), String> {
        // #4376(a) negative control: with rust enabled, no exclusion.
        let root = temp_root("outcome-rust-enabled")?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            SAMPLE_RUST_DIFF,
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert!(
            !outcome
                .limitations
                .iter()
                .any(|limitation| limitation.kind
                    == AnalysisLimitationKind::LanguageAdapterUnavailable),
            "rust enabled must not record an adapter exclusion"
        );
        Ok(())
    }

    /// #4586: a changed Rust file that is not on disk turns the outcome
    /// partial. The probe is withheld, so the run is not a complete
    /// `no_static_path` result.
    #[test]
    fn changed_file_absent_from_worktree_is_a_partial_limitation() -> Result<(), String> {
        let root = temp_root("absent-worktree-outcome")?;
        write(
            root.join("Cargo.toml").as_path(),
            "[package]\nname='pricing'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            root.join("tests/t.rs").as_path(),
            "#[test]\nfn high_total_gets_discount() {\n    assert_eq!(pricing::discount(200), 20);\n}\n",
        )?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- a/src/lib.rs\n\
             +++ b/src/lib.rs\n\
             @@ -1,3 +1,3 @@\n\
             \u{20}pub fn discount(total: i32) -> i32 {\n\
             -    if total > 100 { total / 10 } else { 0 }\n\
             +    if total >= 100 { total / 10 } else { 0 }\n\
             \u{20}}\n",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "absent worktree file must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        assert!(
            !result
                .findings
                .iter()
                .any(|finding| finding.class == crate::domain::ExposureClass::NoStaticPath),
            "absent owner must not be classified no_static_path: {:?}",
            result.findings
        );
        let limitation = outcome
            .limitations
            .iter()
            .find(|limitation| {
                limitation.kind == AnalysisLimitationKind::ChangedFileAbsentFromWorktree
            })
            .ok_or_else(|| {
                format!(
                    "expected changed_file_absent_from_worktree, got {:?}",
                    outcome.limitations
                )
            })?;
        assert_eq!(limitation.path.as_deref(), Some("src/lib.rs"));
        assert!(
            limitation.recovery.detail.contains("sparse checkout")
                && limitation.recovery.detail.contains("Check out"),
            "recovery must name checkout / sparse checkout: {}",
            limitation.recovery.detail
        );
        Ok(())
    }

    #[test]
    fn malformed_diff_yields_zero_changed_files() {
        // #2425: a non-diff text file must parse to zero changed files. The
        // pipeline's empty-diff disclosure depends on this: if the parser
        // accidentally extracted file entries from non-diff text, the
        // disclosure would not fire and the user would see a silent "0 probes"
        // that looks like a clean result.
        let non_diff = "this is not a diff\njust some random text\n";
        let changed = diff::parse_unified_diff(non_diff);
        assert!(
            changed.is_empty(),
            "non-diff text must parse to zero changed files, got {}",
            changed.len()
        );
    }

    #[test]
    fn nonempty_unparseable_diff_projects_unsupported_outcome() -> Result<(), String> {
        let root = temp_root("analysis-outcome-malformed-diff")?;
        let result = run_pipeline_for_diff_text(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "this is not a unified diff\n",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "malformed diff must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::UnsupportedInput);
        assert!(outcome.limitations.iter().any(|limitation| {
            limitation.kind == AnalysisLimitationKind::MalformedDiff
                && limitation.producer_stage == AnalysisStage::DiffParse
        }));
        Ok(())
    }

    #[test]
    fn truncated_diff_after_file_header_projects_incomplete_outcome() -> Result<(), String> {
        // #4375: the issue repro — a CI diff producer died mid-stream after a
        // valid file header block and a valid `@@` hunk header, with zero
        // hunk body lines. This must be a typed incomplete outcome carrying
        // the truncation evidence, never a complete `no_changed_lines`.
        let root = temp_root("analysis-outcome-truncated-diff")?;
        let result = run_pipeline_for_diff_text(
            &draft_diff_options(root.clone()),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,7 +1,7 @@\n",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "truncated diff must carry an analysis outcome".to_string())?;
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::UnsupportedInput,
            "a header-parsed zero-hunk stream is incomplete, not no_changed_lines"
        );
        assert!(
            !outcome.kind.is_complete(),
            "the outcome kind must not classify as complete"
        );
        let truncated = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::MalformedDiff)
            .ok_or_else(|| "truncated stream must carry a MalformedDiff limitation".to_string())?;
        assert_eq!(truncated.producer_stage, AnalysisStage::DiffParse);
        let detail = truncated
            .bounded_detail
            .as_deref()
            .ok_or_else(|| "the truncation limitation must name its evidence".to_string())?;
        assert!(
            detail.contains("1 file section(s) parsed a header but no hunk body"),
            "the detail must name the exact evidence, got: {detail}"
        );
        assert!(
            detail.contains("the diff appears truncated"),
            "the detail must name the truncation, got: {detail}"
        );
        assert!(result.findings.is_empty());
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn genuinely_empty_diff_stays_complete_no_scope() -> Result<(), String> {
        // #4375 control: a zero-byte diff is a legitimately empty scope and
        // must stay complete; the truncation gate must not fire on it.
        let root = temp_root("analysis-outcome-empty-diff")?;
        let result = run_pipeline_for_diff_text(
            &draft_diff_options(root.clone()),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "empty diff must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::NoScope);
        assert!(outcome.kind.is_complete());
        assert!(outcome.limitations.is_empty());
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn binary_or_mode_only_diff_is_named_not_called_malformed_advice() -> Result<(), String> {
        for diff in [
            "diff --git a/x.bin b/x.bin\nBinary files a/x.bin and b/x.bin differ\n",
            "diff --git a/src/lib.rs b/src/lib.rs\nold mode 100644\nnew mode 100755\n",
        ] {
            let root = temp_root("analysis-outcome-non-text-diff")?;
            let result = run_pipeline_for_diff_text(
                &draft_diff_options(root.clone()),
                &OraclePolicy::default(),
                &[LanguageId::Rust],
                &crate::config::RustLanguageConfig::default(),
                diff,
            )?;
            let outcome = result
                .analysis_outcome
                .ok_or_else(|| "non-text diff must carry an analysis outcome".to_string())?;
            // Still incomplete: nothing was analyzed, so this is never a clean result.
            assert_eq!(outcome.kind, AnalysisOutcomeKind::UnsupportedInput);
            let detail = outcome
                .limitations
                .iter()
                .find(|l| l.kind == AnalysisLimitationKind::MalformedDiff)
                .and_then(|l| l.bounded_detail.as_deref())
                .unwrap_or_default();
            assert!(detail.contains("well formed"), "got: {detail}");
            let _ = fs::remove_dir_all(root);
        }
        Ok(())
    }

    #[test]
    fn non_text_detector_rejects_garbage_and_hunked_diffs() {
        assert!(!has_only_non_text_changes("this is not a unified diff\n"));
        assert!(!has_only_non_text_changes(
            "diff --git a/x b/x\nold mode 100644\nnew mode 100755\n@@ -1 +1 @@\n-a\n+b\n"
        ));
        assert!(!has_only_non_text_changes("Binary files a and b differ\n"));
        // Real git output the strict a/ b/ check would have rejected.
        for sentinel in [
            "Binary files \"a/caf\\303\\251.bin\" and \"b/caf\\303\\251.bin\" differ",
            "Binary files a/x and y.bin and b/x and y.bin differ",
            "Binary files x and y differ",
            "Binary files i/x.bin and w/x.bin differ",
        ] {
            assert!(
                has_only_non_text_changes(&format!("diff --git a/x b/x\n{sentinel}\n")),
                "{sentinel}"
            );
        }
        // Real `git diff --binary` output is recognized (#15862) ...
        // A mode change carried with a complete binary patch.
        assert!(has_only_non_text_changes(
            "diff --git a/x b/x\nold mode 100644\nnew mode 100755\nindex 8352675..1592e5c\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n\nliteral 3\nKcmZQzWC8#H2LJ>B\n\n"
        ));
        // A new one-byte file: the forward `literal 1` and reverse `literal 0`
        // data lines are both base85 lines git emitted.
        assert!(has_only_non_text_changes(
            "diff --git a/e b/e\nnew file mode 100644\nindex 0000000..f76dd23\nGIT binary patch\nliteral 1\nIcmZPo000310RR91\n\nliteral 0\nHcmV?d00001\n\n"
        ));
        assert!(has_only_non_text_changes(
            "diff --git a/logo.png b/logo.png\nindex 8352675..1592e5c 100644\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n\nliteral 3\nKcmZQzWC8#H2LJ>B\n\n"
        ));
        assert!(has_only_non_text_changes(
            "diff --git a/x b/x\r\nold mode 100644\r\nnew mode 100755\r\n"
        ));
        // ... but a bare marker, a payload-less size line and non-octal modes
        // are not a complete non-text section.
        for lookalike in [
            "diff --git a/x b/x\nGIT binary patch\n",
            "diff --git a/x b/x\nGIT binary patch\nliteral 0\n",
            "diff --git a/x b/x\nGIT binary patch\nliteral 0\n\n",
            "diff --git a/x b/x\nGIT binary patch\nKcmZQzWCj2L2ml2D\n",
            "diff --git a/x b/x\nGIT binary patch\nliteral 0\nnot payload\n",
            // A started patch must complete even beside a valid mode pair.
            "diff --git a/x b/x\nold mode 100644\nnew mode 100755\nGIT binary patch\n",
            // A malformed reverse block, or a forward block never closed.
            "diff --git a/logo.png b/logo.png\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n\nliteral 3\nnot payload\n\n",
            "diff --git a/logo.png b/logo.png\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2D\n",
            "diff --git a/x b/x\nGIT binary patch\nliteral 3\nKcmZQzWCj2L2ml2\n",
            "diff --git a/x b/x\nGIT binary patch\nliteral 3\nKcmZQ WCj2L2ml2D\n",
            "diff --git a/x b/x\nold mode invalid\nnew mode invalid\n",
            "diff --git a/x b/x\nold mode 100644\nnew mode 10075\n",
            "diff --git a/x b/x\nold mode 100648\nnew mode 100755\n",
        ] {
            assert!(!has_only_non_text_changes(lookalike), "{lookalike}");
        }
        // Incomplete or mixed sections keep the generic wording.
        assert!(!has_only_non_text_changes(
            "diff --git a/x b/x\nold mode 100644\n"
        ));
        assert!(!has_only_non_text_changes(
            "diff --git a/x b/x\nBinary files nonsense\n"
        ));
        assert!(!has_only_non_text_changes(
            "diff --git a/x.bin b/x.bin\nBinary files nonsense differ\n"
        ));
        assert!(has_only_non_text_changes(
            "diff --git a/x.bin b/x.bin\nBinary files /dev/null and b/x.bin differ\n"
        ));
        assert!(!has_only_non_text_changes(
            "diff --git a/x.bin b/x.bin\nBinary files a/x.bin and b/x.bin differ\ndiff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n"
        ));
        assert!(has_only_non_text_changes(
            "diff --git a/x.bin b/x.bin\nBinary files a/x.bin and b/x.bin differ\ndiff --git a/y b/y\nold mode 100644\nnew mode 100755\n"
        ));
    }

    #[test]
    fn zero_file_disclosure_names_non_text_diffs_and_keeps_generic_wording() {
        let binary = "diff --git a/x.bin b/x.bin\nBinary files a/x.bin and b/x.bin differ\n";
        assert!(zero_file_diff_disclosure(binary, false).contains("no text hunks to analyze"));
        let garbage = zero_file_diff_disclosure("not a diff\n", false);
        assert!(garbage.contains("verify the --diff path points to a valid unified diff"));
        assert!(!garbage.contains("no text hunks"));
        let piped = zero_file_diff_disclosure("not a diff\n", true);
        assert!(piped.contains("verify the diff piped on stdin is a valid unified diff"));
        assert!(!piped.contains("--diff path"));
    }

    #[test]
    fn garbage_diff_keeps_single_malformed_limitation_without_truncation_claim()
    -> Result<(), String> {
        // #4375 control: unparseable garbage keeps the existing malformed_diff
        // contract, and the truncation arm must not stack a second
        // MalformedDiff on top of it.
        let root = temp_root("analysis-outcome-garbage-diff")?;
        let result = run_pipeline_for_diff_text(
            &draft_diff_options(root.clone()),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "this is not a unified diff\n",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "garbage diff must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::UnsupportedInput);
        let malformed: Vec<_> = outcome
            .limitations
            .iter()
            .filter(|limitation| limitation.kind == AnalysisLimitationKind::MalformedDiff)
            .collect();
        assert_eq!(
            malformed.len(),
            1,
            "the zero-file arm alone must fire for garbage"
        );
        let detail = malformed[0].bounded_detail.as_deref().unwrap_or_default();
        assert!(
            !detail.contains("truncated"),
            "garbage must keep its own evidence, not the truncation claim, got: {detail}"
        );
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn hunkless_gitlink_addition_stays_complete_after_truncation_gate() -> Result<(), String> {
        // #4375 control: a submodule gitlink addition registers a changed
        // file through a `+++ ` marker without any hunk on valid git input.
        // The gate's submodule exclusion must keep it complete.
        let root = temp_root("analysis-outcome-gitlink-addition")?;
        let result = run_pipeline_for_diff_text(
            &draft_diff_options(root.clone()),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/vendor/new b/vendor/new\nnew file mode 160000\nindex 0000000..2222222\n--- /dev/null\n+++ b/vendor/new\n",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "gitlink addition must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::NoChangedLines);
        assert!(outcome.kind.is_complete());
        assert!(outcome.limitations.is_empty());
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn pure_rename_diff_stays_complete_after_truncation_gate() -> Result<(), String> {
        // #4375 control: a hunkless but valid git section (pure rename) has
        // no textual header evidence, so the truncation gate must not
        // reclassify it.
        let root = temp_root("analysis-outcome-pure-rename")?;
        let result = run_pipeline_for_diff_text(
            &draft_diff_options(root.clone()),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/src/old.rs b/src/new.rs\nsimilarity index 100%\nrename from src/old.rs\nrename to src/new.rs\n",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "pure rename must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::NoChangedLines);
        assert!(outcome.kind.is_complete());
        assert!(outcome.limitations.is_empty());
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn truncated_diff_disclosure_names_truncated_sections_and_truncation() -> Result<(), String> {
        // #4375: the stderr disclosure names the exact evidence and never
        // claims that nothing was analyzed. Per-section counts, so the
        // message stays truthful for mixed diffs.
        let message = truncated_diff_disclosure_message(2).ok_or_else(|| {
            "a positive truncated-section count must produce the disclosure".to_string()
        })?;
        assert!(
            message.contains("2 file section(s) parsed a header but no hunk body"),
            "the disclosure must name the evidence, got: {message}"
        );
        assert!(
            message.contains("the diff appears truncated"),
            "the disclosure must name the truncation, got: {message}"
        );
        assert!(
            !message.contains("Nothing was analyzed"),
            "a truncated stream must never claim that nothing was analyzed, got: {message}"
        );
        assert!(
            truncated_diff_disclosure_message(0).is_none(),
            "a zero truncated-section count must not disclose"
        );
        Ok(())
    }

    #[test]
    fn truncated_stream_gate_fires_only_on_truncated_sections() -> Result<(), String> {
        // #4375: the shared gate — one owner for the stderr disclosure and
        // the typed limitation, so the two arms cannot drift. The evidence
        // is per-section, computed by the parser; the gate only decides.
        assert!(is_truncated_diff_stream(1), "the issue repro fires");
        assert!(
            is_truncated_diff_stream(3),
            "multi-section truncation fires"
        );
        assert!(
            !is_truncated_diff_stream(0),
            "garbage, empty, complete, and hunkless-valid inputs carry no truncated section"
        );
        Ok(())
    }

    #[test]
    fn truncated_section_after_complete_hunk_projects_incomplete_outcome() -> Result<(), String> {
        // #4375 review finding: per-section accounting. A complete hunk in
        // one file must not mask a later section whose stream ends right
        // after its header; global header/hunk counts would project the
        // mixed diff as complete even though `src/b.rs` supplied no body.
        let root = temp_root("analysis-outcome-mixed-complete-then-truncated")?;
        let result = run_pipeline_for_diff_text(
            &draft_diff_options(root.clone()),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,1 +1,1 @@\n-old\n+new\ndiff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "mixed truncated diff must carry an analysis outcome".to_string())?;
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::UnsupportedInput,
            "a truncated section after a complete hunk is incomplete, not no_changed_lines"
        );
        assert!(
            outcome.limitations.iter().any(|limitation| {
                limitation.kind == AnalysisLimitationKind::MalformedDiff
                    && limitation
                        .bounded_detail
                        .as_deref()
                        .is_some_and(|detail| detail.contains("1 file section(s)"))
            }),
            "the truncation limitation must name the per-section evidence: {:?}",
            outcome.limitations
        );
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn truncated_source_section_after_gitlink_section_projects_incomplete_outcome()
    -> Result<(), String> {
        // #4375 review finding: the hunkless-gitlink exemption must stay
        // scoped to the gitlink section. A valid gitlink section followed by
        // a truncated source header must project incomplete; a global
        // submodule exclusion would suppress truncation detection.
        let root = temp_root("analysis-outcome-gitlink-then-truncated")?;
        let result = run_pipeline_for_diff_text(
            &draft_diff_options(root.clone()),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/vendor/new b/vendor/new\nnew file mode 160000\nindex 0000000..2222222\n--- /dev/null\n+++ b/vendor/new\ndiff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,7 +1,7 @@\n",
        )?;
        let outcome = result.analysis_outcome.ok_or_else(|| {
            "gitlink-plus-truncated diff must carry an analysis outcome".to_string()
        })?;
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::UnsupportedInput,
            "a truncated source section after a valid gitlink is incomplete"
        );
        assert!(
            outcome.limitations.iter().any(|limitation| {
                limitation.kind == AnalysisLimitationKind::MalformedDiff
                    && limitation
                        .bounded_detail
                        .as_deref()
                        .is_some_and(|detail| detail.contains("truncated"))
            }),
            "the truncation evidence must survive beside the gitlink section: {:?}",
            outcome.limitations
        );
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn malformed_line_after_hunk_header_projects_incomplete_outcome() -> Result<(), String> {
        // #4375 review finding: only validated body forms count as parsed
        // hunk evidence. An `@@` header followed by an unprefixed malformed
        // line records no changed lines, so counting it as a parsed hunk
        // would recreate the false-complete outcome this change prevents.
        let root = temp_root("analysis-outcome-malformed-body-line")?;
        let result = run_pipeline_for_diff_text(
            &draft_diff_options(root.clone()),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\nnot-a-hunk-line\n",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "malformed-body diff must carry an analysis outcome".to_string())?;
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::UnsupportedInput,
            "a header plus a malformed body line is incomplete, not no_changed_lines"
        );
        assert!(result.findings.is_empty());
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn truncated_section_survives_beside_adapter_limitations() -> Result<(), String> {
        // #4375 review finding: an adapter limitation (here: Rust disabled
        // for a Rust diff) must not conceal the independently observed
        // truncation. The typed outcome keeps both limitations, and the
        // MalformedDiff routes the kind to unsupported_input.
        let root = temp_root("analysis-outcome-truncated-with-adapter-limitation")?;
        let result = run_pipeline_for_diff_text(
            &draft_diff_options(root.clone()),
            &OraclePolicy::default(),
            &[],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,7 +1,7 @@\n",
        )?;
        let outcome = result.analysis_outcome.ok_or_else(|| {
            "truncated diff with adapter limitation must carry an outcome".to_string()
        })?;
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::UnsupportedInput,
            "the truncation limitation dominates the kind derivation"
        );
        assert!(
            outcome.limitations.iter().any(|limitation| {
                limitation.kind == AnalysisLimitationKind::MalformedDiff
                    && limitation.producer_stage == AnalysisStage::DiffParse
                    && limitation
                        .bounded_detail
                        .as_deref()
                        .is_some_and(|detail| detail.contains("truncated"))
            }),
            "the truncation evidence must survive beside adapter limitations: {:?}",
            outcome.limitations
        );
        assert!(
            outcome
                .limitations
                .iter()
                .any(|limitation| limitation.kind != AnalysisLimitationKind::MalformedDiff),
            "the adapter limitation must still be present: {:?}",
            outcome.limitations
        );
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn malformed_declared_spans_survive_unsupported_language_filtering() -> Result<(), String> {
        for path in ["README.md", ".github/workflows/test.yml", "src/disabled.py"] {
            let input = format!("--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,2 @@\n+retained\n");
            let parsed = diff::parse_unified_diff_bounded_with_metadata(&input)?;
            if parsed.changed_files.len() != 1 {
                return Err("scope control did not parse exactly one changed file".into());
            }
            let limitation = parsed
                .limitations
                .iter()
                .find(|item| {
                    item.kind == AnalysisLimitationKind::MalformedDiff
                        && item.producer_stage == AnalysisStage::DiffParse
                })
                .ok_or_else(|| {
                    "scope control did not reach real declared-span parsing".to_string()
                })?;
            if !diff_limitation_in_scope(limitation, &[LanguageId::Rust]) {
                return Err(format!(
                    "malformed input vanished behind language filtering for {path}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn adapter_limitation_details_are_bounded_without_aborting_projection() -> Result<(), String> {
        let limitations = limitations_from_language_runs(&[LanguageRun {
            language: "typescript".to_string(),
            status: LanguageRunStatus::Partial,
            reason: Some("x".repeat(2_000)),
        }])?;
        let detail = limitations[0]
            .bounded_detail
            .as_deref()
            .ok_or_else(|| "bounded adapter limitation must retain a detail".to_string())?;
        assert!(detail.starts_with("typescript: "));
        assert!(
            detail.chars().count() <= crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS
        );
        Ok(())
    }

    #[test]
    fn conflict_markers_in_unanalyzed_files_do_not_mark_the_run_unsupported() -> Result<(), String>
    {
        // clap's history resolves conflict markers committed to a workflow
        // file. No adapter reads `.yml`, so the Rust change beside it must
        // still analyze as a complete run; the same region in a `.rs` file
        // keeps the fail-closed `unsupported_input` outcome.
        let run = |path: &str| -> Result<AnalysisOutcomeKind, String> {
            let root = temp_root("analysis-outcome-conflict-scope")?;
            write(
                root.join("src/lib.rs").as_path(),
                "pub fn value() -> u32 { 1 }\n",
            )?;
            let diff = format!(
                "diff --git a/{path} b/{path}\n\
                 --- a/{path}\n\
                 +++ b/{path}\n\
                 @@ -1,5 +1,1 @@\n\
                 -<<<<<<< ours\n\
                 -on: push\n\
                 -=======\n\
                 -on: pull_request\n\
                 ->>>>>>> theirs\n\
                 +on: push\n\
                 diff --git a/src/lib.rs b/src/lib.rs\n\
                 --- /dev/null\n\
                 +++ b/src/lib.rs\n\
                 @@ -0,0 +1 @@\n\
                 +pub fn value() -> u32 {{ 1 }}\n"
            );
            let result = run_pipeline_for_diff_text(
                &AnalysisOptions {
                    root,
                    base: None,
                    diff_file: None,
                    mode: AnalysisMode::Draft,
                    resolved_subject_identity: None,
                    open_rust_index_paths: Default::default(),
                    include_unchanged_tests: false,
                    resolve_tsconfig_paths: false,
                    perl_facts_path: None,
                    perl_producer_failure: None,
                    git_timeout: None,
                    git_candidate: None,
                    production_like_targets: Default::default(),
                    test_harnesses: Vec::new(),
                },
                &OraclePolicy::default(),
                &[LanguageId::Rust],
                &crate::config::RustLanguageConfig::default(),
                &diff,
            )?;
            result
                .analysis_outcome
                .map(|outcome| outcome.kind)
                .ok_or_else(|| "every run carries an analysis outcome".to_string())
        };

        let yaml = run(".github/workflows/pre-commit.yml")?;
        assert!(
            !matches!(
                yaml,
                AnalysisOutcomeKind::UnsupportedInput | AnalysisOutcomeKind::PartialWithLimitations
            ),
            "a conflict in an unanalyzed file must not limit the run, got {yaml:?}"
        );
        assert_eq!(
            run("src/merge.rs")?,
            AnalysisOutcomeKind::UnsupportedInput,
            "a conflict in an analyzed Rust file stays fail-closed"
        );
        Ok(())
    }

    #[test]
    fn long_generated_paths_shorten_the_listing_instead_of_failing() -> Result<(), String> {
        // Recovery text is bounded; a deep generated path must not turn the
        // disclosure into an analysis failure.
        let root = temp_root("analysis-outcome-generated-long")?;
        let deep = format!("src/{}/generated/values.rs", "nested".repeat(120));
        let result = run_pipeline_for_diff_text(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &format!(
                "diff --git a/{deep} b/{deep}\n--- /dev/null\n+++ b/{deep}\n@@ -0,0 +1 @@\n+pub fn v() -> u32 {{ 1 }}\n"
            ),
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "generated skip must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        Ok(())
    }

    fn generated_skip_options(root: PathBuf) -> AnalysisOptions {
        AnalysisOptions {
            root,
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        }
    }

    fn skip_added_file_diff(path: &str) -> String {
        format!(
            "diff --git a/{path} b/{path}\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n\
             +pub fn generated_value() -> u32 {{ 1 }}\n"
        )
    }

    /// #13894: a file the operator's own `generated_file_patterns` left out
    /// is requested scope. It is a scope note on a complete outcome, never a
    /// `language_scope_unsupported` limitation.
    #[test]
    fn configured_generated_pattern_is_a_scope_note_not_a_limitation() -> Result<(), String> {
        let root = temp_root("analysis-outcome-generated-skip")?;
        let result = run_pipeline_for_diff_text(
            &generated_skip_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig {
                generated_file_patterns: vec!["src/generated_*.rs".to_string()],
                ..Default::default()
            },
            &skip_added_file_diff("src/generated_values.rs"),
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "generated skip must carry an analysis outcome".to_string())?;
        assert!(outcome.kind.is_complete(), "{:?}", outcome.kind);
        assert!(!outcome.has_advisory_limitations());
        assert!(!outcome.limitations.iter().any(|limitation| {
            limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
        }));
        let note = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded)
            .ok_or("the configured exclusion must be disclosed as a scope note")?;
        assert_eq!(note.affected_items, Some(1));
        let detail = note.bounded_detail.as_deref().unwrap_or_default();
        assert!(
            detail.contains("generated_file_patterns")
                && detail.contains("src/generated_values.rs"),
            "{detail}"
        );
        assert!(
            !result
                .language_runs
                .iter()
                .any(|run| run.status == LanguageRunStatus::Partial)
        );
        Ok(())
    }

    /// #13894 negative control: the same file excluded only by the built-in
    /// naming convention (no configured pattern) is not requested scope and
    /// stays a fail-closed limitation.
    #[test]
    fn built_in_generated_name_skip_stays_a_scope_limitation() -> Result<(), String> {
        let root = temp_root("analysis-outcome-builtin-generated-skip")?;
        let result = run_pipeline_for_diff_text(
            &generated_skip_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &skip_added_file_diff("src/generated_values.rs"),
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "generated skip must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        assert!(outcome.has_advisory_limitations());
        assert!(outcome.limitations.iter().any(|limitation| {
            limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
                && limitation.bounded_detail.as_deref().is_some_and(|detail| {
                    detail.contains("intentionally skipped")
                        && detail.contains("src/generated_values.rs")
                })
        }));
        assert!(
            !outcome
                .limitations
                .iter()
                .any(|limitation| limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded)
        );
        Ok(())
    }

    /// #13894: both kinds in one diff. The configured file is a note; the
    /// built-in skip keeps the outcome partial and is the only limitation.
    #[test]
    fn mixed_configured_and_built_in_skips_split_note_from_limitation() -> Result<(), String> {
        let root = temp_root("analysis-outcome-mixed-generated-skip")?;
        let diff = format!(
            "{}{}",
            skip_added_file_diff("src/generated_values.rs"),
            skip_added_file_diff("src/ffi.rs")
        );
        let result = run_pipeline_for_diff_text(
            &generated_skip_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig {
                generated_file_patterns: vec!["src/ffi.rs".to_string()],
                ..Default::default()
            },
            &diff,
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "generated skip must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        let limitation = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported)
            .ok_or("the built-in skip must stay a limitation")?;
        assert_eq!(limitation.affected_items, Some(1));
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        assert!(detail.contains("src/generated_values.rs"), "{detail}");
        assert!(!detail.contains("src/ffi.rs"), "{detail}");
        let note = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded)
            .ok_or("the configured file must be a scope note")?;
        assert!(
            note.bounded_detail
                .as_deref()
                .unwrap_or_default()
                .contains("src/ffi.rs")
        );
        Ok(())
    }

    /// #13894 N1: every changed Rust file matches a configured pattern. The
    /// run read all the scope the operator asked for, so it is complete with
    /// the note and no limitation; the intended behavior is pinned in
    /// RIPR-SPEC-0309.
    #[test]
    fn diff_whose_every_rust_file_matches_a_configured_pattern_is_complete_with_note()
    -> Result<(), String> {
        let root = temp_root("analysis-outcome-all-configured")?;
        let diff = format!(
            "{}{}",
            skip_added_file_diff("src/generated_a.rs"),
            skip_added_file_diff("src/generated_b.rs")
        );
        let result = run_pipeline_for_diff_text(
            &generated_skip_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig {
                generated_file_patterns: vec!["src/generated_*.rs".to_string()],
                ..Default::default()
            },
            &diff,
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert!(outcome.kind.is_complete(), "{:?}", outcome.kind);
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::NoBehavioralCandidates,
            "no analyzed file and no finding"
        );
        assert_eq!(outcome.limitations.len(), 1, "{:?}", outcome.limitations);
        let note = &outcome.limitations[0];
        assert_eq!(note.kind, AnalysisLimitationKind::RequestedScopeExcluded);
        assert_eq!(note.affected_items, Some(2));
        Ok(())
    }

    /// #13894 N2: a file matching both a built-in generated rule (`gen/`) and
    /// a configured pattern is requested scope: a note, no limitation.
    #[test]
    fn file_matching_built_in_and_configured_rules_is_a_note_only() -> Result<(), String> {
        let root = temp_root("analysis-outcome-both-rules")?;
        let result = run_pipeline_for_diff_text(
            &generated_skip_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig {
                generated_file_patterns: vec!["src/gen/**".to_string()],
                ..Default::default()
            },
            &skip_added_file_diff("src/gen/x.rs"),
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert!(outcome.kind.is_complete(), "{:?}", outcome.kind);
        assert!(outcome.limitations.iter().all(|limitation| {
            limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded
        }));
        assert_eq!(outcome.limitations.len(), 1, "{:?}", outcome.limitations);
        Ok(())
    }

    /// #13894 N3: a preview-language file matching the operator's
    /// `excluded_file_patterns` is a scope note on a complete outcome. The
    /// Python adapter must be compiled in; the rust-only counterpart is
    /// `uncompiled_preview_adapter_with_configured_exclusion_stays_partial`.
    #[cfg(feature = "lang-python")]
    #[test]
    fn preview_excluded_file_pattern_is_a_scope_note_on_a_complete_outcome() -> Result<(), String> {
        let root = temp_root("analysis-outcome-preview-excluded")?;
        let diff = "diff --git a/fixtures/data.py b/fixtures/data.py\n--- /dev/null\n+++ b/fixtures/data.py\n@@ -0,0 +1 @@\n+VALUE = 1\n";
        let language_config = crate::config::LanguagesConfig {
            enabled: vec![LanguageId::Rust, LanguageId::Python],
            python: crate::config::PythonLanguageConfig {
                excluded_file_patterns: vec!["fixtures/**".to_string()],
                ..Default::default()
            },
            ..Default::default()
        };
        let result = run_pipeline_for_diff_text_with_language_config(
            &generated_skip_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Python],
            &crate::config::RustLanguageConfig::default(),
            &language_config,
            DiffIntake {
                perl_cache_dir: None,
                scope: &DiffScopeFilter::default(),
            },
            diff,
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert!(outcome.kind.is_complete(), "{:?}", outcome.kind);
        let note = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded)
            .ok_or("the configured preview exclusion must be a scope note")?;
        assert!(
            note.bounded_detail
                .as_deref()
                .unwrap_or_default()
                .contains("fixtures/data.py")
        );
        assert!(!outcome.limitations.iter().any(|limitation| {
            limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
        }));
        Ok(())
    }

    /// #13894 review: run one added preview-language file through the pipeline
    /// with the given language config and return the projected outcome.
    fn preview_skip_outcome(
        label: &str,
        path: &str,
        enabled: &[LanguageId],
        language_config: &crate::config::LanguagesConfig,
    ) -> Result<crate::analysis_outcome::AnalysisOutcome, String> {
        let root = temp_root(label)?;
        let diff = format!(
            "diff --git a/{path} b/{path}\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+VALUE = 1\n"
        );
        let result = run_pipeline_for_diff_text_with_language_config(
            &generated_skip_options(root),
            &OraclePolicy::default(),
            enabled,
            &crate::config::RustLanguageConfig::default(),
            language_config,
            DiffIntake {
                perl_cache_dir: None,
                scope: &DiffScopeFilter::default(),
            },
            &diff,
        )?;
        result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())
    }

    #[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
    fn assert_configured_scope_note(
        outcome: &crate::analysis_outcome::AnalysisOutcome,
        path: &str,
    ) -> Result<(), String> {
        assert!(outcome.kind.is_complete(), "{:?}", outcome.kind);
        let note = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded)
            .ok_or("a configured pattern must yield a scope note")?;
        assert!(
            note.bounded_detail
                .as_deref()
                .unwrap_or_default()
                .contains(path)
        );
        assert!(!outcome.limitations.iter().any(|limitation| {
            limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
        }));
        Ok(())
    }

    #[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
    fn assert_generated_name_stays_partial(outcome: &crate::analysis_outcome::AnalysisOutcome) {
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::PartialWithLimitations,
            "{:?}",
            outcome.kind
        );
        assert!(outcome.limitations.iter().any(|limitation| {
            limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
        }));
        assert!(!outcome.limitations.iter().any(|limitation| {
            limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded
        }));
    }

    /// #13894 review: a configured `excluded_file_patterns` match wins over the
    /// built-in generated NAME convention (Python), like the Rust branch.
    #[cfg(feature = "lang-python")]
    #[test]
    fn configured_pattern_wins_over_generated_name_for_python() -> Result<(), String> {
        let enabled = [LanguageId::Rust, LanguageId::Python];
        let configured = crate::config::LanguagesConfig {
            enabled: enabled.to_vec(),
            python: crate::config::PythonLanguageConfig {
                excluded_file_patterns: vec!["src/generated_*.py".to_string()],
                ..Default::default()
            },
            ..Default::default()
        };
        let outcome = preview_skip_outcome(
            "preview-overlap-py",
            "src/generated_api.py",
            &enabled,
            &configured,
        )?;
        assert_configured_scope_note(&outcome, "src/generated_api.py")?;

        // Negative control: the same generated name with no matching pattern
        // is not something the operator asked for and stays incomplete.
        let unconfigured = crate::config::LanguagesConfig {
            enabled: enabled.to_vec(),
            ..Default::default()
        };
        let outcome = preview_skip_outcome(
            "preview-generated-py",
            "src/generated_api.py",
            &enabled,
            &unconfigured,
        )?;
        assert_generated_name_stays_partial(&outcome);
        Ok(())
    }

    /// #15601 C3: in a binary without the Python adapter, an enabled Python
    /// language cannot run at all, so a changed Python file is never judged
    /// by the preview skip rules. Even when the operator's
    /// `excluded_file_patterns` match it, the outcome stays partial on the
    /// typed adapter-unavailable limitation; it must not read as a complete
    /// outcome with a configured scope note, nor as a preview-adapter skip.
    #[cfg(not(feature = "lang-python"))]
    #[test]
    fn uncompiled_preview_adapter_with_configured_exclusion_stays_partial() -> Result<(), String> {
        let enabled = [LanguageId::Rust, LanguageId::Python];
        let configured = crate::config::LanguagesConfig {
            enabled: enabled.to_vec(),
            python: crate::config::PythonLanguageConfig {
                excluded_file_patterns: vec!["fixtures/**".to_string()],
                ..Default::default()
            },
            ..Default::default()
        };
        let outcome = preview_skip_outcome(
            "preview-excluded-uncompiled",
            "fixtures/data.py",
            &enabled,
            &configured,
        )?;
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::PartialWithLimitations,
            "{:?}",
            outcome.limitations
        );
        let unavailable = outcome
            .limitations
            .iter()
            .find(|limitation| {
                limitation.kind == AnalysisLimitationKind::LanguageAdapterUnavailable
            })
            .ok_or_else(|| format!("python must be unavailable: {:?}", outcome.limitations))?;
        assert!(
            unavailable
                .bounded_detail
                .as_deref()
                .unwrap_or_default()
                .contains("python"),
            "{unavailable:?}"
        );
        assert!(
            !outcome.limitations.iter().any(|limitation| matches!(
                limitation.kind,
                AnalysisLimitationKind::RequestedScopeExcluded
                    | AnalysisLimitationKind::LanguageScopeUnsupported
            )),
            "{:?}",
            outcome.limitations
        );
        Ok(())
    }

    #[cfg(feature = "lang-typescript")]
    #[test]
    fn configured_pattern_wins_over_generated_name_for_typescript() -> Result<(), String> {
        let enabled = [LanguageId::Rust, LanguageId::TypeScript];
        let configured = crate::config::LanguagesConfig {
            enabled: enabled.to_vec(),
            typescript: crate::config::TypescriptLanguageConfig {
                excluded_file_patterns: vec!["src/**/*.generated.ts".to_string()],
                ..Default::default()
            },
            ..Default::default()
        };
        let outcome = preview_skip_outcome(
            "preview-overlap-ts",
            "src/api.generated.ts",
            &enabled,
            &configured,
        )?;
        assert_configured_scope_note(&outcome, "src/api.generated.ts")?;

        let unconfigured = crate::config::LanguagesConfig {
            enabled: enabled.to_vec(),
            ..Default::default()
        };
        let outcome = preview_skip_outcome(
            "preview-generated-ts",
            "src/api.generated.ts",
            &enabled,
            &unconfigured,
        )?;
        assert_generated_name_stays_partial(&outcome);
        Ok(())
    }

    #[test]
    fn cargo_vendor_and_generator_header_changes_are_skipped_before_the_line_limit()
    -> Result<(), String> {
        let root = temp_root("analysis-outcome-vendored-skip")?;
        let vendored = root.join("vendor/fakedep");
        std::fs::create_dir_all(vendored.join("src")).map_err(|err| err.to_string())?;
        std::fs::write(vendored.join(".cargo-checksum.json"), "{}")
            .map_err(|err| err.to_string())?;
        std::fs::create_dir_all(root.join("src/pb")).map_err(|err| err.to_string())?;
        std::fs::write(
            root.join("src/pb/shop.v1.rs"),
            "// This file is @generated by prost-build.\npub fn big() -> bool { true }\n",
        )
        .map_err(|err| err.to_string())?;
        // A `cargo vendor` bump larger than the changed-Rust-line guard.
        let mut diff = String::from(
            "diff --git a/vendor/fakedep/src/lib.rs b/vendor/fakedep/src/lib.rs\n\
             --- /dev/null\n\
             +++ b/vendor/fakedep/src/lib.rs\n\
             @@ -0,0 +1,2500 @@\n",
        );
        for index in 0..2500 {
            diff.push_str(&format!(
                "+pub fn f{index}(x: u32) -> u32 {{ x + {index} }}\n"
            ));
        }
        diff.push_str(
            "diff --git a/src/pb/shop.v1.rs b/src/pb/shop.v1.rs\n\
             --- /dev/null\n\
             +++ b/src/pb/shop.v1.rs\n\
             @@ -0,0 +1,2 @@\n\
             +// This file is @generated by prost-build.\n\
             +pub fn big() -> bool { true }\n",
        );
        let result = run_pipeline_for_diff_text(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &diff,
        )?;
        assert!(
            result.findings.is_empty(),
            "skipped sources yield no findings"
        );
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "vendored skip must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        assert!(outcome.limitations.iter().any(|limitation| {
            limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
                && limitation
                    .recovery
                    .detail
                    .contains("vendor/fakedep/src/lib.rs")
                && limitation.recovery.detail.contains("src/pb/shop.v1.rs")
        }));
        Ok(())
    }

    #[cfg(feature = "lang-typescript")]
    #[test]
    fn repo_pipeline_threads_typescript_handwritten_files_to_repo_mode() -> Result<(), String> {
        let root = temp_root("repo-ts-handwritten")?;
        write(
            &root.join("dist/handwritten.ts"),
            "export function f(a: number): number {\n  if (a > 0) {\n    return 1;\n  }\n  return 0;\n}\n",
        )?;
        let options = AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        };
        let mut declared = crate::config::LanguagesConfig::default();
        declared.typescript.handwritten_files = vec!["dist/handwritten.ts".to_string()];
        let run = |config: &crate::config::LanguagesConfig| {
            run_repo_pipeline_with_oracle_policy_and_rust_config(
                &options,
                &OraclePolicy::default(),
                &[LanguageId::TypeScript],
                &crate::config::RustLanguageConfig::default(),
                config,
            )
        };
        let with_decl = run(&declared);
        let without_decl = run(&crate::config::LanguagesConfig::default());
        let _ = std::fs::remove_dir_all(&root);
        assert!(!with_decl?.findings.is_empty());
        assert!(without_decl?.findings.is_empty());
        Ok(())
    }

    #[test]
    fn repo_mode_counts_cargo_vendor_crates_as_a_partial_rust_run() -> Result<(), String> {
        let root = temp_root("repo-vendored-skip")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        write(&root.join("src/lib.rs"), "pub fn a() -> u32 { 1 }\n")?;
        write(&root.join("vendor/dep/.cargo-checksum.json"), "{}")?;
        write(
            &root.join("vendor/dep/src/lib.rs"),
            "pub fn b() -> u32 { 2 }\n",
        )?;
        let result = run_repo_pipeline_with_oracle_policy_and_rust_config(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &crate::config::LanguagesConfig::default(),
        )?;
        let rust_run = result
            .language_runs
            .iter()
            .find(|run| run.language == "rust")
            .ok_or_else(|| "a vendored skip must record the Rust run".to_string())?;
        assert_eq!(rust_run.status, LanguageRunStatus::Partial);
        assert_eq!(
            rust_run.reason.as_deref(),
            Some(
                "1 generated or vendored Rust file(s) skipped from static analysis by the generated-file conventions, generator headers, `cargo vendor` crates or configured patterns"
            )
        );
        Ok(())
    }

    #[test]
    fn symlink_disclosure_names_type_changes_and_non_claim() -> Result<(), String> {
        let message = symlink_disclosure_message(1)
            .ok_or_else(|| "a symlink change must produce a disclosure".to_string())?;
        assert!(
            message.starts_with("ripr: skipped 1 symlink change(s);"),
            "{message}"
        );
        assert!(message.contains("does not mean"), "{message}");
        assert!(message.contains("analyzed normally"), "{message}");
        assert_eq!(symlink_disclosure_message(0), None);
        Ok(())
    }

    #[test]
    fn rename_disclosure_names_pure_and_edited_renames_and_non_claim() -> Result<(), String> {
        let pure = rename_disclosure_message(2, 2)
            .ok_or_else(|| "pure renames must produce a disclosure".to_string())?;
        if !pure.contains("detected 2 pure rename(s)") || !pure.contains("no changed lines") {
            return Err(format!("pure rename disclosure is incomplete: {pure}"));
        }
        if !pure.contains("produce no probes") {
            return Err(format!(
                "pure rename disclosure must state the no-probe limit: {pure}"
            ));
        }

        let edited = rename_disclosure_message(1, 0)
            .ok_or_else(|| "edited renames must produce a disclosure".to_string())?;
        if !edited.contains("analyzed under the new path") {
            return Err(format!(
                "edited rename disclosure must name the new path: {edited}"
            ));
        }
        if !edited.contains("not carried forward") {
            return Err(format!(
                "edited rename disclosure must state the association limit: {edited}"
            ));
        }
        let mixed = rename_disclosure_message(2, 1)
            .ok_or_else(|| "mixed renames must produce a disclosure".to_string())?;
        if !mixed.contains("not carried forward") {
            return Err(format!(
                "mixed rename disclosure must state the association limit: {mixed}"
            ));
        }
        let mut emitted = None;
        emit_rename_disclosure(1, 1, |message| emitted = Some(message.to_string()));
        if emitted.as_deref()
            != Some(
                "ripr: detected 1 pure rename(s) with no changed lines; rename-only changes produce no probes.",
            )
        {
            return Err(format!(
                "pipeline emitted the wrong rename disclosure: {emitted:?}"
            ));
        }
        if rename_disclosure_message(0, 0).is_some() {
            return Err("zero renames must not produce a disclosure".to_string());
        }
        Ok(())
    }

    #[test]
    fn diff_pipeline_discloses_pure_rename_scope() -> Result<(), String> {
        let root = temp_root("pure-rename")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname = \"rename-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )?;
        let diff_file = root.join("rename.diff");
        write(
            &diff_file,
            "diff --git a/src/old.rs b/src/new.rs\n\
             similarity index 100%\n\
             rename from src/old.rs\n\
             rename to src/new.rs\n",
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )?;

        assert!(result.findings.is_empty());
        let mut disclosures = Vec::new();
        emit_rename_disclosure(1, 1, |message| disclosures.push(message.to_string()));
        assert_eq!(
            disclosures,
            vec![
                "ripr: detected 1 pure rename(s) with no changed lines; rename-only changes produce no probes."
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn submodule_disclosure_names_skipped_pointer_changes_and_non_claim() -> Result<(), String> {
        let message = submodule_disclosure_message(2)
            .ok_or_else(|| "submodule changes must produce a disclosure".to_string())?;
        if !message.contains("skipped 2 submodule pointer change(s)") {
            return Err(format!("disclosure must name the count: {message}"));
        }
        if !message.contains("does not analyze submodule contents") {
            return Err(format!("disclosure must carry the non-claim: {message}"));
        }
        if submodule_disclosure_message(0).is_some() {
            return Err("zero submodule changes must not produce a disclosure".to_string());
        }
        Ok(())
    }

    #[test]
    fn submodule_pipeline_emits_exact_disclosure_message() {
        let mut emitted = None;
        emit_submodule_disclosure(1, |message| emitted = Some(message.to_string()));
        assert_eq!(
            emitted.as_deref(),
            Some(
                "ripr: skipped 1 submodule pointer change(s); ripr does not analyze submodule \
                 contents. To check a submodule's own changes, run `ripr check --base \
                 <old-commit>` from inside it, where <old-commit> is the submodule commit \
                 recorded before the change (`git diff --submodule=short`)."
            )
        );
    }

    #[test]
    fn diff_pipeline_discloses_submodule_only_scope() -> Result<(), String> {
        let root = temp_root("submodule-only")?;
        write(
            &root.join("Cargo.toml"),
            "[package]\nname = \"submodule-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )?;
        let diff_file = root.join("submodule.diff");
        write(
            &diff_file,
            "diff --git a/vendor/lib b/vendor/lib\n\
             index 1111111..2222222 160000\n\
             --- a/vendor/lib\n\
             +++ b/vendor/lib\n\
             @@ -1 +1 @@\n\
             -Subproject commit 1111111\n\
             +Subproject commit 2222222\n\
             diff --git a/vendor/new b/vendor/new\n\
             new file mode 160000\n\
             index 0000000..3333333\n\
             --- /dev/null\n\
             +++ b/vendor/new\n\
             diff --git a/vendor/old b/vendor/old\n\
             deleted file mode 160000\n\
             index 4444444..0000000\n\
             --- a/vendor/old\n\
             +++ /dev/null\n",
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )?;

        assert!(result.findings.is_empty());
        assert_eq!(result.summary.changed_rust_files, 0);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn diff_pipeline_is_callable() {
        // Seam test: verify the function signature and basic error handling.
        // Integration tests in analysis::tests verify actual pipeline output behavior.
        // Rust (stable) failures still propagate via `?` — only preview-language
        // failures are non-abort (Campaign 31 PR 10, #1403).
        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: invalid_root_path(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        );
        // Rust failure on an invalid root propagates as a top-level Err.
        result.expect_err("expected Rust adapter failure to propagate");
    }

    #[test]
    fn diff_pipeline_projects_parser_limitation_and_distinguishes_complete_zero()
    -> Result<(), String> {
        let root = temp_root("analysis-outcome-projection")?;
        write(root.join("src/lib.rs").as_path(), "pub fn existing() {}\n")?;
        let options = AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        };
        let combined = "diff --cc src/lib.rs\n\
             index 1111111,2222222..3333333\n\
             --- a/src/lib.rs\n\
             +++ b/src/lib.rs\n\
             @@@ -1,1 -1,1 +1,1 @@@\n\
             -old\n\
             +new\n";
        let incomplete = run_pipeline_for_diff_text(
            &options,
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            combined,
        )?;
        let outcome = incomplete
            .analysis_outcome
            .ok_or_else(|| "combined diff must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::UnsupportedInput);
        assert!(incomplete.findings.is_empty());
        assert_eq!(outcome.limitations.len(), 1);
        assert_eq!(
            outcome.limitations[0].kind,
            AnalysisLimitationKind::CombinedHunkUnsupported
        );

        let complete_zero = run_pipeline_for_diff_text(
            &options,
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/docs/readme.md b/docs/readme.md\n\
             --- a/docs/readme.md\n\
             +++ b/docs/readme.md\n\
             @@ -1,1 +1,1 @@\n\
             -old\n\
             +new\n",
        )?;
        let outcome = complete_zero
            .analysis_outcome
            .ok_or_else(|| "ordinary zero result must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::NoBehavioralCandidates);
        assert!(outcome.limitations.is_empty());
        assert!(complete_zero.findings.is_empty());

        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    /// #4775: an unchanged test file that the reference parser refuses is
    /// indexed lexically; compact `#[test] fn` registrations drop out, so the
    /// changed owner's discriminating test vanishes. The pipeline must project
    /// `partial_with_limitations` instead of a complete `no_static_path` run.
    #[test]
    fn unchanged_lexical_test_file_projects_a_partial_outcome() -> Result<(), String> {
        let root = temp_root("unchanged-lexical-test-grip")?;
        write(
            root.join("Cargo.toml").as_path(),
            "[package]\nname='demo'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn price(total: u32, d: u32) -> u32 {\n    if total >= 100 { total - d } else { total }\n}\n",
        )?;
        write(
            root.join("tests/price.rs").as_path(),
            "use demo::price;\n#[test] fn p() { assert_eq!(price(200, 10), 190); }\nfn refuse_reference_parser(\n",
        )?;
        let options = AnalysisOptions {
            root: root.clone(),
            base: None,
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        };
        let result = run_pipeline_for_diff_text(
            &options,
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             new file mode 100644\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1,3 @@\n\
             +pub fn price(total: u32, d: u32) -> u32 {\n\
             +    if total >= 100 { total - d } else { total }\n\
             +}\n",
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "diff analysis must project an outcome".to_string())?;
        assert_eq!(
            outcome.kind,
            AnalysisOutcomeKind::PartialWithLimitations,
            "silently complete no_static_path is the #4775 defect"
        );
        assert!(
            outcome.limitations.iter().any(|limitation| {
                limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
                    && limitation
                        .bounded_detail
                        .as_deref()
                        .is_some_and(|detail| detail.contains("rust_lexical_test_index_partial"))
            }),
            "expected rust_lexical_test_index_partial, got {:?}",
            outcome.limitations
        );
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    /// #4216 row 5 review (F1): a diff whose only changed line is a lone
    /// `} else {` splits (added) or joins (removed) a block, so it changes
    /// behavior. Structural-line suppression must not turn that into
    /// `no_behavioral_candidates`; the change stays an honest finding.
    #[test]
    fn lone_else_split_hunk_is_not_no_behavioral_candidates() -> Result<(), String> {
        let split = "pub fn f(c: bool) {\n    if c {\n        a();\n    } else {\n        b();\n    }\n}\nfn a() {}\nfn b() {}\n";
        let joined = "pub fn f(c: bool) {\n    if c {\n        a();\n        b();\n    }\n}\nfn a() {}\nfn b() {}\n";
        let cases = [
            (
                "added",
                split,
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,4 +2,5 @@ pub fn f(c: bool) {\n     if c {\n         a();\n+    } else {\n         b();\n     }\n",
            ),
            (
                "removed",
                joined,
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,5 +2,4 @@ pub fn f(c: bool) {\n     if c {\n         a();\n-    } else {\n         b();\n     }\n",
            ),
        ];
        for (side, source, diff) in cases {
            let root = temp_root(&format!("lone-else-{side}"))?;
            write(root.join("src/lib.rs").as_path(), source)?;
            let options = AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            };
            let result = run_pipeline_for_diff_text(
                &options,
                &OraclePolicy::default(),
                &[LanguageId::Rust],
                &crate::config::RustLanguageConfig::default(),
                diff,
            )?;
            let outcome = result
                .analysis_outcome
                .ok_or_else(|| format!("{side}: missing analysis outcome"))?;
            assert_ne!(
                outcome.kind,
                AnalysisOutcomeKind::NoBehavioralCandidates,
                "{side}"
            );
            assert!(!result.findings.is_empty(), "{side}: expected a finding");
            let _ = fs::remove_dir_all(root);
        }
        Ok(())
    }

    /// #3940 follow-up: the envelope base and the typed outcome identity name
    /// one resolved value. A scope-less run (no explicit base) takes the
    /// loader's resolved default into the identity; an explicit base and a
    /// base-less (diff-file) run keep the identity they were built with.
    #[test]
    fn effective_base_binds_the_outcome_identity_to_the_loader_base() -> Result<(), String> {
        let root = temp_root("effective-base-identity")?;
        let options = |base: Option<&str>| AnalysisOptions {
            root: root.clone(),
            base: base.map(str::to_string),
            diff_file: None,
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        };
        let diff = "diff --git a/docs/readme.md b/docs/readme.md\n\
             --- a/docs/readme.md\n\
             +++ b/docs/readme.md\n\
             @@ -1,1 +1,1 @@\n\
             -old\n\
             +new\n";
        let identity_base = |result: &AnalysisResult| {
            result
                .analysis_outcome
                .as_ref()
                .map(|outcome| outcome.identity.base_revision.clone())
        };
        for (case, explicit, loader, expected) in [
            ("scope-less", None, Some("main"), Some("main")),
            (
                "explicit",
                Some("origin/main"),
                Some("origin/main"),
                Some("origin/main"),
            ),
            ("diff file", None, None, None),
        ] {
            let mut result = run_pipeline_for_diff_text(
                &options(explicit),
                &OraclePolicy::default(),
                &[LanguageId::Rust],
                &crate::config::RustLanguageConfig::default(),
                diff,
            )?;
            // Precondition: the identity is built from the caller's base alone.
            if identity_base(&result) != Some(explicit.map(str::to_string)) {
                return Err(format!("{case}: unexpected pre-binding identity base"));
            }
            bind_effective_base(&mut result, loader.map(str::to_string))?;
            assert_eq!(
                identity_base(&result),
                Some(expected.map(str::to_string)),
                "{case}: identity base"
            );
            assert_eq!(
                result.effective_base.as_deref(),
                loader,
                "{case}: effective base"
            );
        }
        let _ = fs::remove_dir_all(root);
        Ok(())
    }

    #[test]
    fn repo_pipeline_is_callable() {
        // Seam test: verify the function signature and basic error handling.
        // Integration tests in analysis::tests verify actual pipeline output behavior.
        // Rust (stable) failures still propagate via `?` — only preview-language
        // failures are non-abort (Campaign 31 PR 10, #1403).
        let result = run_repo_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: invalid_root_path(),
                base: None,
                diff_file: None,
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        );
        // Rust failure on an invalid root propagates as a top-level Err.
        result.expect_err("expected Rust adapter failure to propagate");
    }

    /// Non-abort contract (Campaign 31 PR 10, #1403): a single language's
    /// failure must not abort the whole report. Perl always returns `Err`
    /// today (scaffold-only stub at `analyze_perl_diff`), so a Rust+Perl
    /// mixed run must still produce Rust findings AND record a Perl
    /// `unavailable` entry in `language_runs` — not propagate the `Err`.
    #[test]
    fn diff_pipeline_does_not_abort_when_one_language_fails() -> Result<(), String> {
        let root = temp_root("perl-non-abort")?;
        let src = root.join("src/lib.rs");
        write(&src, "pub fn discount(price: u32) -> u32 { price / 2 }\n")?;
        let diff_file = root.join("mixed.diff");
        write(
            &diff_file,
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1 @@\n\
             +pub fn discount(price: u32) -> u32 { price / 2 }\n",
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Perl],
        );

        // The run must NOT abort — the top-level Ok must succeed.
        let analysis = match result {
            Ok(a) => a,
            Err(reason) => {
                return Err(format!(
                    "pipeline aborted on Perl failure, expected non-abort: {reason}"
                ));
            }
        };

        // Rust findings must survive (the Rust adapter ran to completion).
        assert!(
            analysis.summary.changed_rust_files >= 1,
            "Rust findings must survive a sibling Perl failure"
        );

        // A Perl `unavailable` entry must appear in language_runs.
        let perl_run = analysis.language_runs.iter().find(|r| r.language == "perl");
        assert!(
            perl_run.is_some(),
            "Perl failure must be recorded in language_runs, got: {:?}",
            analysis.language_runs
        );
        let perl_run = match perl_run {
            Some(r) => r,
            None => return Ok(()),
        };
        assert_eq!(
            perl_run.status,
            super::LanguageRunStatus::Unavailable,
            "Perl run status must be Unavailable"
        );
        assert!(
            perl_run.reason.is_some(),
            "Perl run must carry a reason string"
        );

        // Rust must NOT appear in language_runs (it ran to completion, so it's
        // omitted by design — the field is conditional on non-success).
        assert!(
            !analysis.language_runs.iter().any(|r| r.language == "rust"),
            "Rust (successful) must not appear in language_runs"
        );

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// Workspace for the #11132 containment tests: a Rust file and a Python
    /// file both changed by one diff.
    fn mixed_panic_workspace(
        name: &str,
    ) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
        let root = temp_root(name)?;
        write(
            &root.join("src/lib.rs"),
            "pub fn discount(price: u32) -> u32 { price / 2 }\n",
        )?;
        write(&root.join("calc.py"), "def double(x):\n    return x * 2\n")?;
        let diff_file = root.join("mixed.diff");
        write(
            &diff_file,
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1 @@\n\
             +pub fn discount(price: u32) -> u32 { price / 2 }\n\
             diff --git a/calc.py b/calc.py\n\
             --- /dev/null\n\
             +++ b/calc.py\n\
             @@ -0,0 +1,2 @@\n\
             +def double(x):\n\
             +    return x * 2\n",
        )?;
        Ok((root, diff_file))
    }

    /// #11132 (diff scope, shared by `check`, `pilot`, the LSP sidecar and the
    /// MCP refresh): a panic inside a preview adapter is a typed `Failed`
    /// language run. The process survives, the sibling language's findings are
    /// intact, and the failed adapter contributes nothing, so nothing from it
    /// can be an actionable repair signal.
    #[cfg(feature = "lang-python")]
    #[test]
    fn diff_pipeline_contains_a_preview_adapter_panic() -> Result<(), String> {
        let (root, diff_file) = mixed_panic_workspace("adapter-panic-preview-diff")?;
        let options = aggregate_options(root.clone(), diff_file);
        let languages = [LanguageId::Rust, LanguageId::Python];
        let policy = OraclePolicy::default();

        // Control: without the injected panic the Python adapter produces its
        // own findings, so the absence below is the containment, not a
        // fixture that never reached Python.
        let control = run_diff_pipeline_with_oracle_policy(&options, &policy, &languages)?;
        assert!(
            control
                .findings
                .iter()
                .any(|finding| finding.language == Some(crate::domain::LanguageId::Python)),
            "control run must reach the Python adapter: {:?}",
            control.findings
        );
        assert!(
            !control
                .language_runs
                .iter()
                .any(|run| run.language == "python"),
            "control run records no failed Python run"
        );

        let _armed = super::injected_adapter_panic::arm(&root, LanguageId::Python);
        let analysis = run_diff_pipeline_with_oracle_policy(&options, &policy, &languages)?;
        let python_run = analysis
            .language_runs
            .iter()
            .find(|run| run.language == "python")
            .ok_or_else(|| format!("no python run in {:?}", analysis.language_runs))?;
        assert_eq!(python_run.status, super::LanguageRunStatus::Failed);
        let reason = python_run.reason.as_deref().unwrap_or_default();
        assert!(
            reason.starts_with(super::ADAPTER_PANIC_REASON_PREFIX),
            "typed adapter_panicked reason, got {reason:?}"
        );
        assert!(
            !analysis
                .findings
                .iter()
                .any(|finding| finding.language == Some(crate::domain::LanguageId::Python)),
            "a contained adapter yields no findings, actionable or otherwise"
        );
        assert!(
            analysis.summary.changed_rust_files >= 1,
            "the sibling Rust language still completes"
        );
        assert!(
            !analysis
                .language_runs
                .iter()
                .any(|run| run.language == "rust"),
            "Rust ran to completion"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #11132: the Rust adapter panics are the typed analysis failure Rust
    /// failures already are (`diff_scope_oversized`, a bad root), never an
    /// unwind through the caller and never a result without Rust evidence.
    #[test]
    fn diff_pipeline_turns_a_rust_adapter_panic_into_a_typed_failure() -> Result<(), String> {
        let (root, diff_file) = mixed_panic_workspace("adapter-panic-rust-diff")?;
        let options = aggregate_options(root.clone(), diff_file);
        let _armed = super::injected_adapter_panic::arm(&root, LanguageId::Rust);
        let result = run_diff_pipeline_with_oracle_policy(
            &options,
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Python],
        );
        let Err(error) = result else {
            return Err("a Rust adapter panic must be an Err, not a result".to_string());
        };
        let message = error.to_string();
        assert!(
            message.starts_with(super::ADAPTER_PANIC_REASON_PREFIX)
                && message.contains("the rust adapter"),
            "typed adapter_panicked failure, got {message:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #11132 (repo scope, `ripr pilot` and repo-mode checks): the same
    /// containment for the whole-workspace producers.
    #[test]
    fn repo_pipeline_contains_adapter_panics() -> Result<(), String> {
        let root = temp_root("adapter-panic-repo")?;
        write(
            &root.join("src/lib.rs"),
            "pub fn discount(price: u32) -> u32 { price / 2 }\n",
        )?;
        write(&root.join("calc.py"), "def double(x):\n    return x * 2\n")?;
        let mut options = aggregate_options(root.clone(), root.join("unused.diff"));
        options.diff_file = None;
        options.mode = AnalysisMode::Deep;
        let languages = [LanguageId::Rust, LanguageId::Python];
        let policy = OraclePolicy::default();

        {
            let _armed = super::injected_adapter_panic::arm(&root, LanguageId::Python);
            let analysis = run_repo_pipeline_with_oracle_policy(&options, &policy, &languages)?;
            let python_run = analysis
                .language_runs
                .iter()
                .find(|run| run.language == "python")
                .ok_or_else(|| format!("no python run in {:?}", analysis.language_runs))?;
            assert_eq!(python_run.status, super::LanguageRunStatus::Failed);
            assert!(
                python_run
                    .reason
                    .as_deref()
                    .unwrap_or_default()
                    .starts_with(super::ADAPTER_PANIC_REASON_PREFIX)
            );
            assert!(
                !analysis
                    .findings
                    .iter()
                    .any(|finding| finding.language == Some(crate::domain::LanguageId::Python)),
                "a contained adapter yields no findings"
            );
        }

        let _armed = super::injected_adapter_panic::arm(&root, LanguageId::Rust);
        let analysis = run_repo_pipeline_with_oracle_policy(&options, &policy, &languages)?;
        let rust_run = analysis
            .language_runs
            .iter()
            .find(|run| run.language == "rust")
            .ok_or_else(|| format!("no rust run in {:?}", analysis.language_runs))?;
        assert_eq!(rust_run.status, super::LanguageRunStatus::Failed);
        assert!(
            rust_run
                .reason
                .as_deref()
                .unwrap_or_default()
                .starts_with(super::ADAPTER_PANIC_REASON_PREFIX)
        );
        assert!(
            analysis.summary.changed_rust_files == 0,
            "a contained Rust adapter yields no Rust findings"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    fn run_repo_aggregate(
        name: &str,
        files: &[(&str, &str)],
        languages: &[LanguageId],
    ) -> Result<(AnalysisResult, DiffLanguageAggregate), String> {
        let root = temp_root(name)?;
        for (path, body) in files {
            write(&root.join(path), body)?;
        }
        let mut options = aggregate_options(root.clone(), root.join("unused.diff"));
        options.diff_file = None;
        options.mode = AnalysisMode::Deep;
        let analysis =
            run_repo_pipeline_with_oracle_policy(&options, &OraclePolicy::default(), languages)?;
        let aggregate = super::REPO_AGGREGATES
            .lock()
            .map_err(|error| error.to_string())?
            .remove(&root)
            .ok_or_else(|| "no repo aggregate captured".to_string())?;
        let _ = std::fs::remove_dir_all(&root);
        Ok((analysis, aggregate))
    }

    /// #6470: preview-language files that the language set did not select are
    /// recorded as `not_selected` children, the aggregate is incomplete, and
    /// the public `language_runs` stays silent (the advisory carries it).
    #[test]
    fn repo_pipeline_aggregate_records_unselected_languages_without_public_rows()
    -> Result<(), String> {
        let (analysis, aggregate) = run_repo_aggregate(
            "repo-aggregate-unselected",
            &[
                (
                    "src/lib.rs",
                    "pub fn discount(price: u32) -> u32 { price / 2 }\n",
                ),
                ("app.py", "def run():\n    return 1\n"),
                ("lib/App.pm", "sub value { return 1 }\n"),
                ("web/a.js", "export const a = 1;\n"),
            ],
            &[LanguageId::Rust],
        )?;
        assert!(aggregate.validate().is_ok(), "{:?}", aggregate.validate());
        for label in ["python", "perl", "javascript"] {
            assert_eq!(
                aggregate.outcomes.get(label).map(|outcome| outcome.status),
                Some(LanguageOutcomeStatus::NotSelected),
                "{label}"
            );
        }
        assert!(!aggregate.outcomes.contains_key("typescript"));
        assert_eq!(aggregate.completeness(), DiffCompleteness::Incomplete);
        assert!(
            analysis.language_runs.is_empty(),
            "{:?}",
            analysis.language_runs
        );
        Ok(())
    }

    /// #10546: one compat row per selected label is intentional. Both ids
    /// share one partial adapter result, so each publishes the same Partial
    /// row (typescript, then javascript) in either id order, and a
    /// label-matching consumer (the preview advisory's `analyzed` check)
    /// reports a degraded run for either label.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn repo_pipeline_both_typescript_ids_publish_a_compat_row_per_label() -> Result<(), String> {
        let files = [
            (
                "src/price.ts",
                "export function price(amount: number): number {\n  return amount > 10 ? 1 : 2;\n}\n",
            ),
            (
                "src/price.test.ts",
                "import { price } from './price';\ntest('p', () => { expect(price(20)).toBe(1); });\n",
            ),
            (
                "src/tax.js",
                "export function tax(amount) {\n  return amount > 5 ? 1 : 2;\n}\n",
            ),
            (
                "src/tax.test.js",
                "import { tax } from './tax';\ntest('t', () => { expect(tax(9)).toBe(1); });\n",
            ),
            ("src/broken.ts", "export function (((( {\n"),
        ];
        let (single, _) =
            run_repo_aggregate("repo-label-single", &files, &[LanguageId::TypeScript])?;
        // Fixture construction: the single-id run is one Partial row.
        assert_eq!(single.language_runs.len(), 1, "{:?}", single.language_runs);
        let typescript = single.language_runs[0].clone();
        assert_eq!(typescript.language, "typescript");
        assert_eq!(typescript.status, super::LanguageRunStatus::Partial);
        assert!(
            typescript
                .reason
                .as_deref()
                .is_some_and(|reason| reason.contains("parser error(s)")),
            "{typescript:?}"
        );
        let javascript = LanguageRun {
            language: "javascript".to_string(),
            ..typescript.clone()
        };
        for (label, order) in [
            ("both", [LanguageId::TypeScript, LanguageId::JavaScript]),
            ("reversed", [LanguageId::JavaScript, LanguageId::TypeScript]),
        ] {
            let (run, _) = run_repo_aggregate(&format!("repo-label-{label}"), &files, &order)?;
            // Rows follow the selected id order; the vector is exact.
            let expected = if label == "both" {
                vec![typescript.clone(), javascript.clone()]
            } else {
                vec![javascript.clone(), typescript.clone()]
            };
            assert_eq!(run.language_runs, expected, "{label}");
            // The advisory check matches rows by label, so the degraded run
            // is never read as analyzed for either label.
            let advisory = run
                .preview_language_advisories
                .iter()
                .find(|advisory| advisory.language == "typescript")
                .ok_or_else(|| format!("{label}: expected a typescript advisory"))?;
            assert!(advisory.enabled, "{label}");
            assert!(!advisory.analyzed(&run.language_runs), "{label}");
            let mut js_advisory = advisory.clone();
            js_advisory.language = "javascript".to_string();
            assert!(!js_advisory.analyzed(&run.language_runs), "{label}: js");
        }
        Ok(())
    }

    /// #10013: both TypeScript-family ids run the shared repo adapter, but its
    /// findings and file counts are retained once, as in a single-id run, and
    /// do not depend on which id is listed first.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn repo_pipeline_both_typescript_ids_retain_findings_once() -> Result<(), String> {
        let files = [
            (
                "src/price.ts",
                "export function price(amount: number): number {\n  return amount > 10 ? 1 : 2;\n}\n",
            ),
            (
                "src/price.test.ts",
                "import { price } from './price';\ntest('p', () => { expect(price(20)).toBe(1); });\n",
            ),
            (
                "src/tax.js",
                "export function tax(amount) {\n  return amount > 5 ? 1 : 2;\n}\n",
            ),
            (
                "src/tax.test.js",
                "import { tax } from './tax';\ntest('t', () => { expect(tax(9)).toBe(1); });\n",
            ),
        ];
        let ts = [LanguageId::TypeScript];
        let js = [LanguageId::JavaScript];
        let (single, _) = run_repo_aggregate("repo-ts-single", &files, &ts)?;
        let (single_js, _) = run_repo_aggregate("repo-js-single", &files, &js)?;
        let (both, both_aggregate) = run_repo_aggregate(
            "repo-ts-both",
            &files,
            &[LanguageId::TypeScript, LanguageId::JavaScript],
        )?;
        let (reversed, reversed_aggregate) = run_repo_aggregate(
            "repo-ts-reversed",
            &files,
            &[LanguageId::JavaScript, LanguageId::TypeScript],
        )?;
        assert!(!single.findings.is_empty(), "fixture must yield findings");
        let files_in = |run: &AnalysisResult| run.summary.changed_files_by_language.clone();
        // Fixture construction: the family really spans a .ts and a .js file.
        assert_eq!(single.findings, single_js.findings);
        assert!(
            single.findings.iter().any(|finding| finding
                .probe
                .location
                .file
                .to_string_lossy()
                .ends_with(".js")),
            "fixture must yield a JavaScript-file finding"
        );
        // Single-id runs keep their own label.
        assert_eq!(files_in(&single)[0].language, "typescript");
        assert_eq!(files_in(&single_js)[0].language, "javascript");
        // Both id orders retain the single run's findings once and attribute
        // the family total to one canonical label, identically.
        assert_eq!(both.findings, single.findings, "both: finding vector");
        assert_eq!(reversed.findings, both.findings, "cross-order findings");
        assert_eq!(files_in(&reversed), files_in(&both), "cross-order files");
        assert_eq!(files_in(&both)[0].language, "typescript");
        assert_eq!(
            files_in(&both)[0].files,
            files_in(&single)[0].files,
            "family total"
        );
        for (label, run, aggregate) in [
            ("both", &both, &both_aggregate),
            ("reversed", &reversed, &reversed_aggregate),
        ] {
            assert_eq!(run.summary.findings, single.summary.findings, "{label}");
            assert!(aggregate.outcomes.contains_key("typescript"), "{label}");
            assert!(aggregate.outcomes.contains_key("javascript"), "{label}");
        }
        Ok(())
    }

    /// #6470: a Rust tree the language set did not select is one `not_selected`
    /// child, so the aggregate cannot claim Complete from the Python child
    /// alone. The public `language_runs` gains no row for it.
    #[test]
    fn repo_pipeline_aggregate_records_unselected_rust() -> Result<(), String> {
        let (analysis, aggregate) = run_repo_aggregate(
            "repo-aggregate-unselected-rust",
            &[
                (
                    "Cargo.toml",
                    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
                ),
                (
                    "src/lib.rs",
                    "pub fn discount(price: u32) -> u32 { price / 2 }\n",
                ),
                ("app.py", "def discount(price):\n    return price / 2\n"),
            ],
            &[LanguageId::Python],
        )?;
        assert!(aggregate.validate().is_ok(), "{:?}", aggregate.validate());
        let python = aggregate
            .outcomes
            .get("python")
            .ok_or_else(|| "no python child".to_string())?;
        if cfg!(feature = "lang-python") {
            assert_eq!(python.status, LanguageOutcomeStatus::Complete);
            assert!(python.finding_count() > 0, "python child is empty");
        }
        let rust = aggregate
            .outcomes
            .get("rust")
            .ok_or_else(|| "no rust child".to_string())?;
        assert_eq!(rust.status, LanguageOutcomeStatus::NotSelected);
        assert_eq!(aggregate.completeness(), DiffCompleteness::Incomplete);
        assert!(
            aggregate
                .blockers()
                .iter()
                .any(|(language, _)| *language == "rust"),
            "{:?}",
            aggregate.blockers()
        );
        assert!(
            analysis.language_runs.is_empty()
                || (!cfg!(feature = "lang-python")
                    && analysis
                        .language_runs
                        .iter()
                        .all(|run| run.language == "python")),
            "{:?}",
            analysis.language_runs
        );
        Ok(())
    }

    /// #6470: an enabled Perl adapter that errors (no packet, or feature off)
    /// is one blocked child; the Rust sibling keeps its own evidence and
    /// the public projection is exactly the old bare `LanguageRun`.
    #[test]
    fn repo_pipeline_aggregate_keeps_rust_evidence_when_perl_errors() -> Result<(), String> {
        let (analysis, aggregate) = run_repo_aggregate(
            "repo-aggregate-perl-err",
            &[
                (
                    "src/lib.rs",
                    "pub fn discount(price: u32) -> u32 { price / 2 }\n",
                ),
                ("lib/App.pm", "sub value { return 1 }\n"),
            ],
            &[LanguageId::Rust, LanguageId::Perl],
        )?;
        assert!(aggregate.validate().is_ok(), "{:?}", aggregate.validate());
        assert_eq!(
            aggregate.outcomes.get("rust").map(|outcome| outcome.status),
            Some(LanguageOutcomeStatus::Complete)
        );
        assert!(
            aggregate
                .outcomes
                .get("rust")
                .is_some_and(|rust| rust.finding_count() > 0)
        );
        assert_eq!(
            aggregate.outcomes.get("perl").map(|outcome| outcome.status),
            Some(LanguageOutcomeStatus::Unavailable)
        );
        assert_eq!(aggregate.completeness(), DiffCompleteness::Incomplete);
        assert_eq!(
            analysis
                .language_runs
                .iter()
                .map(|run| (run.language.as_str(), run.status))
                .collect::<Vec<_>>(),
            vec![("perl", LanguageRunStatus::Unavailable)]
        );
        Ok(())
    }

    /// #6470: a Rust adapter failure in a mixed repo run is one blocked child;
    /// preview-language siblings keep their evidence and the aggregate stays
    /// incomplete instead of aborting the report.
    #[test]
    fn repo_pipeline_aggregate_keeps_python_evidence_when_rust_errors() -> Result<(), String> {
        let root = temp_root("repo-aggregate-rust-err")?;
        write(
            &root.join("src/lib.rs"),
            "pub fn discount(price: u32) -> u32 { price / 2 }\n",
        )?;
        write(&root.join("calc.py"), "def double(x):\n    return x * 2\n")?;
        let mut options = aggregate_options(root.clone(), root.join("unused.diff"));
        options.diff_file = None;
        options.mode = AnalysisMode::Deep;
        let languages = [LanguageId::Rust, LanguageId::Python];
        let policy = OraclePolicy::default();

        let _armed = super::injected_adapter_panic::arm(&root, LanguageId::Rust);
        let analysis = run_repo_pipeline_with_oracle_policy(&options, &policy, &languages)?;
        let aggregate = super::REPO_AGGREGATES
            .lock()
            .map_err(|error| error.to_string())?
            .remove(&root)
            .ok_or_else(|| "no repo aggregate captured".to_string())?;
        assert!(aggregate.validate().is_ok(), "{:?}", aggregate.validate());
        assert_eq!(
            aggregate.outcomes.get("rust").map(|outcome| outcome.status),
            Some(LanguageOutcomeStatus::Failed)
        );
        if cfg!(feature = "lang-python") {
            assert_eq!(
                aggregate
                    .outcomes
                    .get("python")
                    .map(|outcome| outcome.status),
                Some(LanguageOutcomeStatus::Complete)
            );
            assert!(
                aggregate
                    .outcomes
                    .get("python")
                    .is_some_and(|python| python.finding_count() > 0)
            );
        }
        assert_eq!(aggregate.completeness(), DiffCompleteness::Incomplete);
        let rust_run = analysis
            .language_runs
            .iter()
            .find(|run| run.language == "rust")
            .ok_or_else(|| format!("no rust run in {:?}", analysis.language_runs))?;
        assert_eq!(rust_run.status, LanguageRunStatus::Failed);
        if cfg!(feature = "lang-python") {
            assert_eq!(
                analysis
                    .language_runs
                    .iter()
                    .map(|run| (run.language.as_str(), run.status))
                    .collect::<Vec<_>>(),
                vec![("rust", LanguageRunStatus::Failed)]
            );
        } else {
            assert_eq!(
                analysis
                    .language_runs
                    .iter()
                    .find(|run| run.language == "python")
                    .map(|run| run.status),
                Some(LanguageRunStatus::Unavailable)
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// Hard Rust repo refusals stay top-level errors even when preview
    /// languages are selected (#6470, #2109).
    #[test]
    fn rust_repo_hard_refusals_stay_non_recoverable() {
        assert!(super::rust_repo_err_must_propagate(
            "repo_scope_oversized: 900 indexed Rust files exceed the RIPR_MAX_REPO_INDEX_FILES limit (800); analysis was not run"
        ));
        assert!(super::rust_repo_err_must_propagate(
            "partial_budget_invalid: RIPR_PARTIAL_DIFF_MAX_FILES must be a positive integer"
        ));
        assert!(!super::rust_repo_err_must_propagate(&format!(
            "{}{}",
            super::ADAPTER_PANIC_REASON_PREFIX,
            "the rust adapter stopped"
        )));
    }

    fn aggregate_options(root: PathBuf, diff_file: PathBuf) -> AnalysisOptions {
        AnalysisOptions {
            root,
            base: None,
            diff_file: Some(diff_file),
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: false,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        }
    }

    fn captured_aggregate(root: &std::path::Path) -> Result<DiffLanguageAggregate, String> {
        super::DIFF_AGGREGATES
            .lock()
            .map_err(|_poisoned| "aggregate capture lock poisoned".to_string())?
            .get(root)
            .cloned()
            .ok_or_else(|| "the diff pipeline recorded no aggregate".to_string())
    }

    /// #6468: Rust plus changed Go source. The Go change is a typed
    /// `unsupported` child, so the aggregate cannot read as whole-diff
    /// complete, while Rust keeps its own findings and the public
    /// `language_runs` projection stays silent about Go.
    #[test]
    fn diff_pipeline_aggregate_rust_with_unsupported_go_is_incomplete() -> Result<(), String> {
        let root = temp_root("aggregate-go")?;
        write(
            &root.join("src/lib.rs"),
            "pub fn discount(price: u32) -> u32 { price / 2 }\n",
        )?;
        let diff_file = root.join("mixed.diff");
        write(
            &diff_file,
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1 @@\n\
             +pub fn discount(price: u32) -> u32 { price / 2 }\n\
             diff --git a/cmd/main.go b/cmd/main.go\n\
             --- /dev/null\n\
             +++ b/cmd/main.go\n\
             @@ -0,0 +1 @@\n\
             +package main\n",
        )?;
        let analysis = run_diff_pipeline_with_oracle_policy(
            &aggregate_options(root.clone(), diff_file),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )
        .map_err(|error| error.to_string())?;
        let aggregate = captured_aggregate(&root)?;
        assert_eq!(aggregate.validate(), Ok(()));
        assert_eq!(aggregate.blockers(), vec![("go", "unsupported")]);
        let rust = aggregate.outcomes.get("rust").ok_or("rust child missing")?;
        assert_eq!(rust.finding_count(), analysis.findings.len());
        assert!(
            analysis.language_runs.is_empty(),
            "unsupported must not project into language_runs: {:?}",
            analysis.language_runs
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #6468: a Rust-only diff with Rust enabled is whole-diff complete, and a
    /// Rust change under a language set that excludes Rust is `not_selected`,
    /// distinct from both.
    #[test]
    fn diff_pipeline_aggregate_distinguishes_complete_from_not_selected() -> Result<(), String> {
        let root = temp_root("aggregate-not-selected")?;
        write(
            &root.join("src/lib.rs"),
            "pub fn discount(price: u32) -> u32 { price / 2 }\n",
        )?;
        let diff_file = root.join("rust.diff");
        write(
            &diff_file,
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1 @@\n\
             +pub fn discount(price: u32) -> u32 { price / 2 }\n",
        )?;
        run_diff_pipeline_with_oracle_policy(
            &aggregate_options(root.clone(), diff_file.clone()),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )
        .map_err(|error| error.to_string())?;
        let enabled = captured_aggregate(&root)?;
        assert_eq!(enabled.validate(), Ok(()));
        assert!(enabled.blockers().is_empty(), "{:?}", enabled.blockers());
        let rust = enabled.outcomes.get("rust").ok_or("rust child missing")?;
        assert_eq!(rust.status, LanguageOutcomeStatus::Complete);
        assert_eq!(enabled.completeness(), DiffCompleteness::Complete);

        run_diff_pipeline_with_oracle_policy(
            &aggregate_options(root.clone(), diff_file),
            &OraclePolicy::default(),
            &[LanguageId::Python],
        )
        .map_err(|error| error.to_string())?;
        let excluded = captured_aggregate(&root)?;
        assert_eq!(excluded.validate(), Ok(()));
        assert_eq!(excluded.blockers(), vec![("rust", "not_selected")]);
        assert_ne!(enabled.semantic_digest, excluded.semantic_digest);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    fn ts_diff(files: &[&str]) -> String {
        files
            .iter()
            .map(|file| {
                format!(
                    "diff --git a/{file} b/{file}\n--- /dev/null\n+++ b/{file}\n@@ -0,0 +1,3 @@\n\
                     +export function price(amount) {{\n\
                     +  return amount > 10 ? 1 : 2;\n\
                     +}}\n"
                )
            })
            .collect()
    }

    /// Runs the real diff pipeline over `files` (written to disk) and returns
    /// the result with its captured aggregate.
    fn run_aggregate(
        name: &str,
        files: &[&str],
        diff: &str,
        languages: &[LanguageId],
    ) -> Result<(AnalysisResult, DiffLanguageAggregate), String> {
        let root = temp_root(name)?;
        for file in files {
            write(
                &root.join(file),
                "export function price(amount) {\n  return amount > 10 ? 1 : 2;\n}\n",
            )?;
        }
        let diff_file = root.join("change.diff");
        write(&diff_file, diff)?;
        let analysis = run_diff_pipeline_with_oracle_policy(
            &aggregate_options(root.clone(), diff_file),
            &OraclePolicy::default(),
            languages,
        )
        .map_err(|error| error.to_string())?;
        let aggregate = captured_aggregate(&root)?;
        assert_eq!(aggregate.validate(), Ok(()));
        let _ = std::fs::remove_dir_all(&root);
        Ok((analysis, aggregate))
    }

    fn child_status(
        aggregate: &DiffLanguageAggregate,
        label: &str,
    ) -> Option<LanguageOutcomeStatus> {
        aggregate.outcomes.get(label).map(|child| child.status)
    }

    fn summed(aggregate: &DiffLanguageAggregate) -> usize {
        aggregate.outcomes.values().map(|c| c.finding_count()).sum()
    }

    /// #6468: a JavaScript-only diff under a TypeScript-only language set
    /// stays a JavaScript outcome and the TypeScript child has no scope.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn diff_pipeline_aggregate_javascript_only_diff_stays_javascript() -> Result<(), String> {
        let (analysis, aggregate) = run_aggregate(
            "aggregate-js-only",
            &["src/price.js"],
            &ts_diff(&["src/price.js"]),
            &[LanguageId::TypeScript],
        )?;
        assert!(
            child_status(&aggregate, "javascript").is_some(),
            "{aggregate:?}"
        );
        assert_eq!(
            child_status(&aggregate, "typescript"),
            Some(LanguageOutcomeStatus::NoCurrentScope)
        );
        assert!(!analysis.findings.is_empty(), "fixture must yield findings");
        assert_eq!(summed(&aggregate), analysis.findings.len());
        assert_eq!(
            aggregate
                .outcomes
                .get("javascript")
                .map(|c| c.finding_count()),
            Some(analysis.findings.len())
        );
        assert!(!aggregate.outcomes.contains_key("rust"));
        Ok(())
    }

    /// #6468: both TypeScript-family ids enabled run the adapter twice; the
    /// aggregate keeps one child per label and its summed count is the real
    /// adapter output, not doubled.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn diff_pipeline_aggregate_both_typescript_ids_do_not_double_count() -> Result<(), String> {
        let files = ["src/price.js", "src/cost.ts"];
        let diff = ts_diff(&files);
        let (single, single_aggregate) = run_aggregate(
            "aggregate-ts-single",
            &files,
            &diff,
            &[LanguageId::TypeScript],
        )?;
        let (both, both_aggregate) = run_aggregate(
            "aggregate-ts-both",
            &files,
            &diff,
            &[LanguageId::TypeScript, LanguageId::JavaScript],
        )?;
        assert_eq!(
            both_aggregate.outcomes.keys().collect::<Vec<_>>(),
            vec!["javascript", "typescript"]
        );
        assert_eq!(summed(&single_aggregate), single.findings.len());
        // One adapter result per label: the aggregate equals the single run's
        // output even though the loop ran the adapter for each id.
        assert_eq!(summed(&both_aggregate), summed(&single_aggregate));
        assert_eq!(
            single_aggregate.semantic_digest,
            both_aggregate.semantic_digest
        );
        // #10013: the retained findings, limitations and file counts are the
        // single run's, not the adapter output appended once per id.
        assert!(!single.findings.is_empty(), "fixture must yield findings");
        assert_eq!(both.findings.len(), single.findings.len());
        assert_eq!(both.findings.len(), summed(&both_aggregate));
        assert_eq!(both.summary.findings, single.summary.findings);
        assert_eq!(
            both.summary.changed_files_by_language,
            single.summary.changed_files_by_language
        );
        Ok(())
    }

    /// #6468: an enabled adapter whose language the diff does not touch is
    /// `no_current_scope`, which alone does not make the diff complete.
    #[cfg(feature = "lang-python")]
    #[test]
    fn diff_pipeline_aggregate_untouched_enabled_language_is_no_current_scope() -> Result<(), String>
    {
        let root = temp_root("aggregate-no-scope")?;
        write(&root.join("src/lib.rs"), "pub fn a() -> u32 { 1 }\n")?;
        let diff_file = root.join("rust.diff");
        write(
            &diff_file,
            "diff --git a/src/lib.rs b/src/lib.rs\n--- /dev/null\n+++ b/src/lib.rs\n\
             @@ -0,0 +1 @@\n+pub fn a() -> u32 { 1 }\n",
        )?;
        run_diff_pipeline_with_oracle_policy(
            &aggregate_options(root.clone(), diff_file),
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Python],
        )
        .map_err(|error| error.to_string())?;
        let aggregate = captured_aggregate(&root)?;
        assert_eq!(
            child_status(&aggregate, "python"),
            Some(LanguageOutcomeStatus::NoCurrentScope)
        );
        assert_eq!(aggregate.completeness(), DiffCompleteness::Complete);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #6468: preview files whose adapter is not in the language set are
    /// `not_selected` per label (JavaScript apart from TypeScript), block the
    /// aggregate, and do not project into `language_runs`.
    #[test]
    fn diff_pipeline_aggregate_not_enabled_preview_files_are_not_selected() -> Result<(), String> {
        let (analysis, aggregate) = run_aggregate(
            "aggregate-not-selected-preview",
            &["src/price.js", "src/cost.ts"],
            &ts_diff(&["src/price.js", "src/cost.ts"]),
            &[LanguageId::Rust],
        )?;
        assert_eq!(
            child_status(&aggregate, "javascript"),
            Some(LanguageOutcomeStatus::NotSelected)
        );
        assert_eq!(
            child_status(&aggregate, "typescript"),
            Some(LanguageOutcomeStatus::NotSelected)
        );
        assert_eq!(aggregate.completeness(), DiffCompleteness::Incomplete);
        assert!(analysis.language_runs.is_empty());
        Ok(())
    }

    /// #6468: a generated Rust file the adapter skips makes the Rust child
    /// `partial`, never `complete`.
    #[test]
    fn diff_pipeline_aggregate_generated_rust_skip_is_partial() -> Result<(), String> {
        let root = temp_root("aggregate-generated-skip")?;
        write(
            &root.join("src/pb.rs"),
            "// This file is @generated by prost-build.\npub fn big() -> bool { true }\n",
        )?;
        let diff_file = root.join("gen.diff");
        write(
            &diff_file,
            "diff --git a/src/pb.rs b/src/pb.rs\n--- /dev/null\n+++ b/src/pb.rs\n\
             @@ -0,0 +1,2 @@\n+// This file is @generated by prost-build.\n\
             +pub fn big() -> bool { true }\n",
        )?;
        run_diff_pipeline_with_oracle_policy(
            &aggregate_options(root.clone(), diff_file),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )
        .map_err(|error| error.to_string())?;
        let aggregate = captured_aggregate(&root)?;
        assert_eq!(
            child_status(&aggregate, "rust"),
            Some(LanguageOutcomeStatus::Partial)
        );
        assert_eq!(aggregate.completeness(), DiffCompleteness::Incomplete);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #6468: the Perl adapter errors when no packet exists (feature off or
    /// no packet path). Perl reads only supplied evidence, so even a diff
    /// with no Perl file records it as `unavailable`, and the public
    /// projection is unchanged.
    #[test]
    fn diff_pipeline_aggregate_perl_error_is_unavailable_and_projected() -> Result<(), String> {
        let (analysis, aggregate) = run_aggregate(
            "aggregate-perl-unavailable",
            &["src/cost.ts"],
            &ts_diff(&["src/cost.ts"]),
            // Only Perl is enabled so the run list is the same in every
            // feature combination (an enabled-but-uncompiled TypeScript
            // adapter would add its own unavailable run).
            &[LanguageId::Perl],
        )?;
        assert_eq!(
            child_status(&aggregate, "perl"),
            Some(LanguageOutcomeStatus::Unavailable)
        );
        assert_eq!(
            analysis
                .language_runs
                .iter()
                .map(|run| (run.language.as_str(), run.status))
                .collect::<Vec<_>>(),
            vec![("perl", LanguageRunStatus::Unavailable)]
        );
        Ok(())
    }

    /// #6468: a failing optional adapter on a diff holding none of its
    /// language stays in the public projection but does not block.
    #[cfg(not(feature = "lang-python"))]
    #[test]
    fn diff_pipeline_aggregate_out_of_scope_python_error_does_not_block() -> Result<(), String> {
        let root = temp_root("aggregate-python-off")?;
        write(&root.join("src/lib.rs"), "pub fn a() -> u32 { 1 }\n")?;
        let diff_file = root.join("rust.diff");
        write(
            &diff_file,
            "diff --git a/src/lib.rs b/src/lib.rs\n--- /dev/null\n+++ b/src/lib.rs\n\
             @@ -0,0 +1 @@\n+pub fn a() -> u32 { 1 }\n",
        )?;
        let analysis = run_diff_pipeline_with_oracle_policy(
            &aggregate_options(root.clone(), diff_file),
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Python],
        )
        .map_err(|error| error.to_string())?;
        let aggregate = captured_aggregate(&root)?;
        assert_eq!(analysis.language_runs.len(), 1);
        assert_eq!(aggregate.completeness(), DiffCompleteness::Complete);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn diff_scope_label_binds_the_partial_partition_identity() {
        use super::super::language::PartialDiffStopReason;
        assert_eq!(diff_scope_label(None), "full");
        assert_eq!(
            diff_scope_label(Some(&partial_scope(PartialDiffStopReason::LineBudget, 9))),
            "partial:sha256:diff"
        );
    }

    /// #6468: Rust complete plus a Perl packet that fails its integrity check.
    /// The aggregate names Perl as `invalid`, keeps Rust's evidence, and the
    /// public projection carries exactly the Perl `invalid` run.
    #[cfg(feature = "lang-perl")]
    #[test]
    fn diff_pipeline_aggregate_names_invalid_perl_and_keeps_rust() -> Result<(), String> {
        let root = temp_root("aggregate-perl-invalid")?;
        write(
            &root.join("src/lib.rs"),
            "pub fn discount(price: u32) -> u32 { price / 2 }\n",
        )?;
        let facts = root.join("bad-facts.json");
        write(
            &facts,
            r#"{
  "schema_version": "ripr-perl-facts-v1",
  "packet_id": "perl-facts:repo:bad",
  "packet_status": "complete",
  "packet_fingerprint": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
  "producer": {"name": "perl-lsp", "version": "0.0.0", "capabilities": ["syntax"]},
  "root": {"repo_relative": ".", "vcs_head": "abc", "path_style": "repo_relative"},
  "input": {"base": "origin/main", "head": "HEAD", "diff_id": null, "requested_fact_classes": []},
  "files": [], "owners": [], "changes": [], "tests": [], "oracles": [],
  "relations": [], "dynamic_boundaries": [], "verify_commands": [],
  "limitations": [], "provenance": []
}"#,
        )?;
        let diff_file = root.join("mixed.diff");
        write(
            &diff_file,
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- /dev/null\n\
             +++ b/src/lib.rs\n\
             @@ -0,0 +1 @@\n\
             +pub fn discount(price: u32) -> u32 { price / 2 }\n\
             diff --git a/lib/App.pm b/lib/App.pm\n\
             --- /dev/null\n\
             +++ b/lib/App.pm\n\
             @@ -0,0 +1 @@\n\
             +sub discount { return 0 }\n",
        )?;
        let mut options = aggregate_options(root.clone(), diff_file);
        options.perl_facts_path = Some(facts);
        let analysis = run_diff_pipeline_with_oracle_policy(
            &options,
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Perl],
        )
        .map_err(|error| error.to_string())?;
        let aggregate = captured_aggregate(&root)?;
        assert_eq!(aggregate.validate(), Ok(()));
        assert_eq!(aggregate.blockers(), vec![("perl", "invalid")]);
        let rust = aggregate.outcomes.get("rust").ok_or("rust child missing")?;
        assert_eq!(rust.finding_count(), analysis.findings.len());
        assert!(rust.finding_count() > 0, "Rust evidence must survive");
        assert_eq!(analysis.language_runs.len(), 1);
        assert_eq!(analysis.language_runs[0].language, "perl");
        assert_eq!(analysis.language_runs[0].status, LanguageRunStatus::Invalid);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// Integrity-failure vs availability-failure status split (Campaign 31
    /// item 2). A packet that is SUPPLIED but fails an ingestion integrity
    /// check must surface as `LanguageRunStatus::Invalid` — distinct from the
    /// no-packet / feature-off path that stays `Unavailable`. The non-abort
    /// contract holds either way: the run is recorded, never propagated.
    #[cfg(feature = "lang-perl")]
    #[test]
    fn diff_pipeline_marks_integrity_failure_as_invalid() -> Result<(), String> {
        let root = temp_root("perl-integrity-invalid")?;
        // A packet with a fingerprint that does not match its recomputed value
        // — a tampered/stale packet that parses but fails validate_ingestion.
        let facts = root.join("bad-facts.json");
        write(
            &facts,
            r#"{
  "schema_version": "ripr-perl-facts-v1",
  "packet_id": "perl-facts:repo:bad",
  "packet_status": "complete",
  "packet_fingerprint": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
  "producer": {"name": "perl-lsp", "version": "0.0.0", "capabilities": ["syntax"]},
  "root": {"repo_relative": ".", "vcs_head": "abc", "path_style": "repo_relative"},
  "input": {"base": "origin/main", "head": "HEAD", "diff_id": null, "requested_fact_classes": []},
  "files": [], "owners": [], "changes": [], "tests": [], "oracles": [],
  "relations": [], "dynamic_boundaries": [], "verify_commands": [],
  "limitations": [], "provenance": []
}"#,
        )?;
        // A Perl file in the diff so the adapter is dispatched.
        let diff_file = root.join("perl.diff");
        write(
            &diff_file,
            "diff --git a/lib/App.pm b/lib/App.pm\n\
             --- /dev/null\n\
             +++ b/lib/App.pm\n\
             @@ -0,0 +1 @@\n\
             +sub discount { return 0 }\n",
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: Some(facts),
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Perl],
        );
        let analysis = match result {
            Ok(a) => a,
            Err(reason) => {
                return Err(format!(
                    "pipeline aborted on Perl integrity failure, expected non-abort: {reason}"
                ));
            }
        };
        let perl_run = analysis
            .language_runs
            .iter()
            .find(|run| run.language == "perl")
            .ok_or_else(|| "expected a perl language_run entry".to_string())?;
        assert_eq!(
            perl_run.status,
            super::LanguageRunStatus::Invalid,
            "an integrity-check failure must be `invalid`, not `unavailable`"
        );
        assert!(
            perl_run
                .reason
                .as_deref()
                .unwrap_or("")
                .starts_with("ingestion:"),
            "the reason must be the ingestion-check message, got: {:?}",
            perl_run.reason
        );
        let advisory = analysis
            .preview_language_advisories
            .iter()
            .find(|advisory| advisory.language == "perl")
            .ok_or_else(|| "expected an enabled Perl preview advisory".to_string())?;
        assert!(advisory.enabled, "the Perl adapter remains enabled");
        assert_eq!(advisory.file_count, 1);
        assert!(
            !advisory.analyzed(&analysis.language_runs),
            "an invalid adapter run must not claim the routed file was analyzed"
        );

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #6828: a threaded producer failure (`AnalysisOptions::
    /// perl_producer_failure`) must surface as a `failed` language run whose
    /// reason carries the real exporter failure verbatim — not the generic
    /// missing-packet advice — and as a `producer_failure` typed limitation
    /// with `inspect_failure` recovery. The run stays fail-closed: no Perl
    /// findings, non-abort.
    #[cfg(feature = "lang-perl")]
    #[test]
    fn diff_pipeline_types_threaded_producer_failure_as_failed_run() -> Result<(), String> {
        use super::limitations_from_language_runs;
        let root = temp_root("perl-producer-failed")?;
        let diff_file = root.join("perl.diff");
        write(
            &diff_file,
            "diff --git a/lib/App.pm b/lib/App.pm\n\
             --- /dev/null\n\
             +++ b/lib/App.pm\n\
             @@ -0,0 +1 @@\n\
             +sub discount { return 0 }\n",
        )?;
        let exporter_failure = "Perl facts exporter exited with status exit code: 1 (non-zero); \
             packet rejected even if a partial file exists";

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: Some(exporter_failure.to_string()),
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Perl],
        );
        let analysis = match result {
            Ok(a) => a,
            Err(reason) => {
                return Err(format!(
                    "pipeline aborted on Perl producer failure, expected non-abort: {reason}"
                ));
            }
        };

        let perl_run = analysis
            .language_runs
            .iter()
            .find(|run| run.language == "perl")
            .ok_or_else(|| "expected a perl language_run entry".to_string())?;
        assert_eq!(
            perl_run.status,
            super::LanguageRunStatus::Failed,
            "a configured producer that was invoked and failed must be `failed`"
        );
        let reason = perl_run
            .reason
            .as_deref()
            .ok_or_else(|| "failed run must carry a reason".to_string())?;
        assert!(
            reason.contains(exporter_failure),
            "the run reason must carry the exporter failure verbatim, got: {reason}"
        );
        assert!(
            !reason.contains("requires a fact packet"),
            "the run reason must not re-advise the configuration the user already made: {reason}"
        );
        assert!(
            analysis.findings.is_empty(),
            "a failed producer must stay fail-closed: no findings"
        );

        // The shared run→limitation authority types the failed run as
        // producer_failure + inspect_failure with a cause-carrying detail.
        let limitations = limitations_from_language_runs(&analysis.language_runs)?;
        let limitation = limitations
            .iter()
            .find(|limitation| {
                limitation.kind == crate::analysis_outcome::AnalysisLimitationKind::ProducerFailure
            })
            .ok_or_else(|| "expected a producer_failure limitation".to_string())?;
        assert_eq!(
            limitation.recovery.kind,
            crate::analysis_outcome::AnalysisRecoveryKind::InspectFailure,
            "producer_failure recovery must be inspect_failure"
        );
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        assert!(
            detail.contains(exporter_failure),
            "limitation detail must carry the exporter failure, got: {detail}"
        );

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[cfg(all(feature = "lang-typescript", feature = "lang-python"))]
    #[test]
    fn diff_pipeline_dispatches_enabled_preview_feature_adapters() -> Result<(), String> {
        let root = temp_root("preview-diff")?;
        // An analyzed-file count requires a real admitted Python subject.
        write(&root.join("app/main.py"), "# Python dispatch control\n")?;
        let diff_file = root.join("preview.diff");
        write(
            &diff_file,
            r#"diff --git a/src/lib.ts b/src/lib.ts
index 0000000..1111111 100644
--- a/src/lib.ts
+++ b/src/lib.ts
@@ -1,0 +1,1 @@
+export function price() { return 1; }
diff --git a/app/main.py b/app/main.py
index 0000000..1111111 100644
--- a/app/main.py
+++ b/app/main.py
@@ -1,0 +1,1 @@
+# Python dispatch control
"#,
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::TypeScript, LanguageId::Python],
        )?;

        assert!(result.findings.is_empty());
        // #2103: preview-language file counts must not inflate the Rust count.
        assert_eq!(result.summary.changed_rust_files, 0);
        let per_language: Vec<(&str, usize)> = result
            .summary
            .changed_files_by_language
            .iter()
            .map(|count| (count.language.as_str(), count.files))
            .collect();
        assert_eq!(per_language, vec![("python", 1), ("typescript", 1)]);
        Ok(())
    }

    /// #2103: a mixed Rust+Python diff must attribute `changed_rust_files` to
    /// the Rust adapter only; every adapter that ran records its own count in
    /// `changed_files_by_language`.
    #[cfg(feature = "lang-python")]
    #[test]
    fn diff_pipeline_attributes_changed_files_per_language() -> Result<(), String> {
        let root = temp_root("mixed-rust-python")?;
        write(&root.join("app/main.py"), "def price(): return 1\n")?;
        let src = root.join("src/lib.rs");
        write(&src, "pub fn discount(price: u32) -> u32 { price / 2 }\n")?;
        let diff_file = root.join("mixed.diff");
        write(
            &diff_file,
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- a/src/lib.rs\n\
             +++ b/src/lib.rs\n\
             @@ -1 +1 @@\n\
             -pub fn discount(price: u32) -> u32 { price / 2 }\n\
             +pub fn discount(price: u32) -> u32 { price / 4 }\n\
             diff --git a/app/main.py b/app/main.py\n\
             --- /dev/null\n\
             +++ b/app/main.py\n\
             @@ -0,0 +1 @@\n\
             +def price(): return 1\n",
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Python],
        )?;

        assert_eq!(
            result.summary.changed_rust_files, 1,
            "changed_rust_files must count Rust adapter files only (#2103)"
        );
        let per_language: Vec<(&str, usize)> = result
            .summary
            .changed_files_by_language
            .iter()
            .map(|count| (count.language.as_str(), count.files))
            .collect();
        assert_eq!(
            per_language,
            vec![("python", 1), ("rust", 1)],
            "every adapter that ran must record its own changed-file count"
        );

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    // RIPR-SPEC-0082: preview-language advisory detection tests
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn diff_pipeline_emits_preview_advisory_when_ts_files_present() -> Result<(), String> {
        let root = temp_root("spec-0082-ts-advisory")?;
        let diff_file = root.join("ts.diff");
        write(
            &diff_file,
            r#"diff --git a/src/discount.ts b/src/discount.ts
index 0000000..1111111 100644
--- a/src/discount.ts
+++ b/src/discount.ts
@@ -1,0 +1,3 @@
+export function discount(amount: number, threshold: number): number {
+  return amount >= threshold ? amount - 10 : amount;
+}
"#,
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::TypeScript],
        )?;

        // The advisory must be present with correct language and non-zero count.
        if result.preview_language_advisories.is_empty() {
            return Err(
                "expected preview_language_advisories to be non-empty for TS diff".to_string(),
            );
        }
        let advisory = &result.preview_language_advisories[0];
        if advisory.language != "typescript" {
            return Err(format!(
                "expected language=typescript, got {}",
                advisory.language
            ));
        }
        if advisory.file_count == 0 {
            return Err("expected file_count > 0 in preview advisory".to_string());
        }
        if !advisory.enabled {
            return Err("expected enabled=true when TypeScript is in the enabled list".to_string());
        }
        Ok(())
    }

    /// #10719: an adapter that errored on the diff produced no count, so its
    /// language is still listed from the routed files instead of being
    /// omitted from the summary.
    #[cfg(feature = "lang-perl")]
    #[test]
    fn diff_pipeline_summary_lists_changed_files_of_a_language_whose_adapter_errored()
    -> Result<(), String> {
        let root = temp_root("summary-errored-adapter")?;
        let diff_file = root.join("perl.diff");
        write(
            &diff_file,
            "diff --git a/lib/App.pm b/lib/App.pm\n\
             --- /dev/null\n\
             +++ b/lib/App.pm\n\
             @@ -0,0 +1 @@\n\
             +sub discount { return 0 }\n",
        )?;
        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: Some("Perl facts exporter exited non-zero".to_string()),
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Perl],
        )?;
        assert!(
            result
                .language_runs
                .iter()
                .any(|run| run.language == "perl"
                    && run.status == super::LanguageRunStatus::Failed),
            "precondition: the Perl adapter failed: {:?}",
            result.language_runs
        );
        let per_language: Vec<(&str, usize)> = result
            .summary
            .changed_files_by_language
            .iter()
            .map(|count| (count.language.as_str(), count.files))
            .collect();
        assert_eq!(per_language, vec![("perl", 1), ("rust", 0)]);
        Ok(())
    }

    /// #10719: a diff touching languages whose adapters are not enabled must
    /// still list them in `summary.changed_files_by_language`, so the summary
    /// agrees with the routed `analysis_outcome` file counts. An adapter that
    /// ran keeps its own count (here the Rust adapter's honest zero).
    #[test]
    fn diff_pipeline_summary_lists_changed_files_of_languages_without_an_adapter()
    -> Result<(), String> {
        let root = temp_root("summary-disabled-languages")?;
        let diff_file = root.join("mixed.diff");
        write(
            &diff_file,
            r#"diff --git a/src/a.ts b/src/a.ts
index 0000000..1111111 100644
--- a/src/a.ts
+++ b/src/a.ts
@@ -1,0 +1,1 @@
+export const a = 1;
diff --git a/src/b.tsx b/src/b.tsx
index 0000000..1111111 100644
--- a/src/b.tsx
+++ b/src/b.tsx
@@ -1,0 +1,1 @@
+export const b = 1;
diff --git a/src/c.js b/src/c.js
index 0000000..1111111 100644
--- a/src/c.js
+++ b/src/c.js
@@ -1,0 +1,1 @@
+exports.c = 1;
diff --git a/app/main.py b/app/main.py
index 0000000..1111111 100644
--- a/app/main.py
+++ b/app/main.py
@@ -1,0 +1,1 @@
+VALUE = 1
"#,
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )?;

        let per_language: Vec<(&str, usize)> = result
            .summary
            .changed_files_by_language
            .iter()
            .map(|count| (count.language.as_str(), count.files))
            .collect();
        assert_eq!(
            per_language,
            vec![
                ("javascript", 1),
                ("python", 1),
                ("rust", 0),
                ("typescript", 2)
            ],
            "every routed language must be listed even when its adapter did not run"
        );
        assert_eq!(result.summary.changed_rust_files, 0);
        Ok(())
    }

    #[cfg(any(feature = "lang-typescript", feature = "lang-python"))]
    fn excluded_path_advisory_options(
        root: &std::path::Path,
        diff_file: PathBuf,
    ) -> AnalysisOptions {
        AnalysisOptions {
            root: root.to_path_buf(),
            base: None,
            diff_file: Some(diff_file),
            mode: AnalysisMode::Draft,
            resolved_subject_identity: None,
            open_rust_index_paths: Default::default(),
            include_unchanged_tests: true,
            resolve_tsconfig_paths: false,
            perl_facts_path: None,
            perl_producer_failure: None,
            git_timeout: None,
            git_candidate: None,
            production_like_targets: Default::default(),
            test_harnesses: Vec::new(),
        }
    }

    #[cfg(feature = "lang-typescript")]
    fn added_file_diff(paths: &[&str]) -> String {
        paths
            .iter()
            .map(|path| {
                format!(
                    "diff --git a/{path} b/{path}\nindex 0000000..1111111 100644\n--- a/{path}\n\
                     +++ b/{path}\n@@ -1,0 +1,1 @@\n+export const limit = 1;\n"
                )
            })
            .collect()
    }

    /// #15902: an untracked file inside a tree the adapter never analyzes
    /// (an unignored `node_modules/`) is not unanalyzed working-tree source.
    /// The controls keep the disclosure honest: an untracked hand-written
    /// source file, a path the repository declared hand-written, a test under
    /// `docs/` (skipped as changed scope but still indexed as test evidence),
    /// and a Rust file (Rust has no excluded-path authority) all stay
    /// disclosed.
    #[test]
    fn untracked_paths_the_adapter_never_analyzes_are_not_disclosed_as_source() {
        let untracked = [
            "docs/pricing.test.ts",
            "node_modules/dep/index.ts",
            "node_modules/dep/lib/util.js",
            "node_modules/kept/handwritten.ts",
            "node_modules/tool/build.rs",
            "src/extra.ts",
        ]
        .map(str::to_string);
        let mut config = crate::config::LanguagesConfig::default();
        config
            .typescript
            .handwritten_files
            .push("node_modules/kept/handwritten.ts".to_string());
        let dropped: Vec<String> = never_analyzed_untracked_paths(&untracked, &config)
            .into_iter()
            .collect();
        assert_eq!(
            dropped,
            ["node_modules/dep/index.ts", "node_modules/dep/lib/util.js"]
        );
    }

    /// #4372: the enabled preview advisory ("N TypeScript files analyzed under
    /// preview support") counts only changed files that survive the adapter's
    /// own #3743 excluded-path and generated-name authority. A vendored,
    /// `node_modules`, or `*.generated.*` file is never analyzed, so it must
    /// not appear in the analyzed count or its sample paths. The regular
    /// `src/discount.ts` is the control and still counts.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn enabled_typescript_advisory_excludes_detectable_excluded_paths() -> Result<(), String> {
        let root = temp_root("issue-4372-ts-excluded-advisory")?;
        let diff_file = root.join("ts.diff");
        write(
            &diff_file,
            &added_file_diff(&[
                "src/discount.ts",
                "vendor/lib.ts",
                "node_modules/pkg/index.js",
                "src/cart.generated.ts",
            ]),
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &excluded_path_advisory_options(&root, diff_file),
            &OraclePolicy::default(),
            &[LanguageId::TypeScript],
        )?;

        let advisories: Vec<(&str, usize, Vec<&str>, bool)> = result
            .preview_language_advisories
            .iter()
            .map(|advisory| {
                (
                    advisory.language.as_str(),
                    advisory.file_count,
                    advisory.sample_paths.iter().map(String::as_str).collect(),
                    advisory.enabled,
                )
            })
            .collect();
        assert_eq!(
            advisories,
            vec![("typescript", 1, vec!["src/discount.ts"], true)],
            "excluded changed files must not be counted as analyzed under preview support"
        );
        // Parity with the adapter's own denominator (#3743).
        let per_language: Vec<(&str, usize)> = result
            .summary
            .changed_files_by_language
            .iter()
            .map(|count| (count.language.as_str(), count.files))
            .collect();
        assert_eq!(per_language, vec![("typescript", 1)]);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #4908: the skipped-scope limitation names the files it skipped. A
    /// JavaScript-only skip says JavaScript under the TypeScript/JavaScript
    /// adapter, a mixed skip says TypeScript/JavaScript, and a TypeScript-only
    /// skip keeps the exact existing wording.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn skipped_scope_limitation_names_javascript_only_when_javascript_files_are_skipped()
    -> Result<(), String> {
        let cases = [
            (
                "js-only",
                vec!["vendor/a.js"],
                "1 changed JavaScript file(s) were skipped",
                "Not analyzed by the TypeScript/JavaScript preview adapter",
            ),
            (
                "mixed",
                vec!["vendor/a.js", "vendor/b.ts"],
                "2 changed TypeScript/JavaScript file(s) were skipped",
                "Not analyzed by the TypeScript/JavaScript preview adapter",
            ),
            (
                "ts-only",
                vec!["vendor/b.ts"],
                "1 changed TypeScript file(s) were skipped",
                "Not analyzed by the TypeScript preview adapter",
            ),
        ];
        for (label, paths, expected_detail, expected_recovery) in cases {
            let root = temp_root(&format!("issue-4908-skipped-{label}"))?;
            let diff_file = root.join("change.diff");
            write(&diff_file, &added_file_diff(&paths))?;
            let result = run_diff_pipeline_with_oracle_policy(
                &excluded_path_advisory_options(&root, diff_file),
                &OraclePolicy::default(),
                &[LanguageId::TypeScript],
            )?;
            let outcome = result
                .analysis_outcome
                .ok_or_else(|| format!("{label}: expected an analysis outcome"))?;
            let limitation = outcome
                .limitations
                .iter()
                .find(|limitation| {
                    limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
                })
                .ok_or_else(|| format!("{label}: expected the skipped-scope limitation"))?;
            let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
            assert!(detail.starts_with(expected_detail), "{label}: {detail}");
            assert!(
                limitation.recovery.detail.starts_with(expected_recovery),
                "{label}: {}",
                limitation.recovery.detail
            );
            let _ = std::fs::remove_dir_all(&root);
        }
        Ok(())
    }

    /// #4372 (repo scope): the workspace-walk advisory applies the same
    /// authority. With TypeScript enabled, a vendored or `*.generated.*`
    /// file is not counted as analyzed; with it not enabled, the advisory
    /// still discloses every routed file.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn repo_typescript_advisory_excludes_detectable_excluded_paths_when_enabled()
    -> Result<(), String> {
        let root = temp_root("issue-4372-ts-repo-advisory")?;
        for path in ["src/discount.ts", "vendor/lib.ts", "src/cart.generated.ts"] {
            write(&root.join(path), "export const limit = 1;\n")?;
        }
        let counts = |enabled: &[LanguageId]| -> Vec<(String, usize, Vec<String>, bool)> {
            detect_repo_preview_advisories(&root, enabled, &Default::default())
                .into_iter()
                .map(|advisory| {
                    (
                        advisory.language,
                        advisory.file_count,
                        advisory.sample_paths,
                        advisory.enabled,
                    )
                })
                .collect()
        };
        assert_eq!(
            counts(&[LanguageId::TypeScript]),
            vec![(
                "typescript".to_string(),
                1,
                vec!["src/discount.ts".to_string()],
                true
            )]
        );
        let not_enabled = counts(&[LanguageId::Rust]);
        assert_eq!(
            not_enabled
                .iter()
                .map(|(language, count, _, enabled)| (language.as_str(), *count, *enabled))
                .collect::<Vec<_>>(),
            vec![("typescript", 3, false)]
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #4555 (repo scope): the workspace-walk advisory counts JavaScript
    /// files after the #4372 exclusion filter, so an excluded `dist/` bundle
    /// is in neither count when enabled and in both when not enabled.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn repo_typescript_advisory_counts_javascript_after_exclusion() -> Result<(), String> {
        let root = temp_root("issue-4555-ts-repo-javascript-count")?;
        for path in ["src/a.js", "src/b.mts", "dist/x.js"] {
            write(&root.join(path), "export const limit = 1;\n")?;
        }
        let counts = |enabled: &[LanguageId]| -> Vec<(usize, usize)> {
            detect_repo_preview_advisories(&root, enabled, &Default::default())
                .into_iter()
                .map(|advisory| (advisory.file_count, advisory.javascript_file_count))
                .collect()
        };
        assert_eq!(counts(&[LanguageId::TypeScript]), vec![(2, 1)]);
        assert_eq!(counts(&[LanguageId::Rust]), vec![(3, 2)]);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #4372 negative control: with TypeScript NOT enabled, the not-enabled
    /// disclosure still reports every routed TypeScript file, excluded or
    /// not — it discloses presence, not analysis.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn not_enabled_typescript_advisory_keeps_raw_routed_count() -> Result<(), String> {
        let root = temp_root("issue-4372-ts-not-enabled-advisory")?;
        let diff_file = root.join("ts.diff");
        write(
            &diff_file,
            &added_file_diff(&["src/discount.ts", "vendor/lib.ts"]),
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &excluded_path_advisory_options(&root, diff_file),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )?;

        let advisory = result
            .preview_language_advisories
            .iter()
            .find(|advisory| advisory.language == "typescript")
            .ok_or_else(|| "expected a not-enabled TypeScript advisory".to_string())?;
        assert!(!advisory.enabled);
        assert_eq!(advisory.file_count, 2);
        // The skip limitation belongs to enabled adapters only; the
        // not-enabled advisory already discloses every routed file.
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "expected an analysis outcome".to_string())?;
        assert!(
            !outcome
                .limitations
                .iter()
                .any(|limitation| limitation.kind
                    == AnalysisLimitationKind::LanguageScopeUnsupported),
            "a not-enabled adapter must not emit a preview skip limitation"
        );
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #4555: the advisory counts the JavaScript half of the TS/JS family so
    /// prose can call a JavaScript-only diff JavaScript; `.mts` and `.d.ts`
    /// stay TypeScript, `.mjs`/`.cjs`/`.jsx` count as JavaScript.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn typescript_advisory_counts_javascript_family_files() -> Result<(), String> {
        let root = temp_root("issue-4555-ts-advisory-javascript-count")?;
        let diff_file = root.join("ts.diff");
        write(
            &diff_file,
            &added_file_diff(&[
                "src/a.js",
                "src/b.mjs",
                "src/c.cjs",
                "src/d.jsx",
                "src/e.mts",
                "src/f.ts",
                "src/g.d.ts",
            ]),
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &excluded_path_advisory_options(&root, diff_file),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )?;

        let advisory = result
            .preview_language_advisories
            .iter()
            .find(|advisory| advisory.language == "typescript")
            .ok_or_else(|| "expected a TypeScript advisory".to_string())?;
        assert_eq!(advisory.file_count, 7);
        assert_eq!(advisory.javascript_file_count, 4);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// #4372 (Python arm): the Python adapter applies the same pre-count
    /// excluded-path authority (#3672), so the enabled Python advisory must
    /// not count a changed file under `.venv/` or `site-packages/`.
    #[cfg(feature = "lang-python")]
    #[test]
    fn enabled_python_advisory_excludes_detectable_excluded_paths() -> Result<(), String> {
        let root = temp_root("issue-4372-py-excluded-advisory")?;
        write(&root.join("src/pricing.py"), "LIMIT = 1\n")?;
        let diff_file = root.join("py.diff");
        let diff = [
            "src/pricing.py",
            ".venv/lib/site-packages/dep/mod.py",
            "build/lib/pricing.py",
        ]
        .iter()
        .map(|path| {
            format!(
                "diff --git a/{path} b/{path}\nindex 0000000..1111111 100644\n--- a/{path}\n\
                 +++ b/{path}\n@@ -1,0 +1,1 @@\n+LIMIT = 1\n"
            )
        })
        .collect::<String>();
        write(&diff_file, &diff)?;

        let result = run_diff_pipeline_with_oracle_policy(
            &excluded_path_advisory_options(&root, diff_file),
            &OraclePolicy::default(),
            &[LanguageId::Python],
        )?;

        let advisory = result
            .preview_language_advisories
            .iter()
            .find(|advisory| advisory.language == "python")
            .ok_or_else(|| "expected an enabled Python advisory".to_string())?;
        assert!(advisory.enabled);
        assert_eq!(advisory.file_count, 1);
        assert_eq!(advisory.sample_paths, vec!["src/pricing.py".to_string()]);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    /// A parser failure owned by a preview adapter must remain a typed
    /// limitation in the shared outcome; a finding-side warning alone is not
    /// enough to make the completeness contract machine-consumable.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn diff_pipeline_projects_typescript_adapter_limitation() -> Result<(), String> {
        let root = temp_root("analysis-outcome-typescript-limitation")?;
        write(root.join("src/broken.ts").as_path(), "const = ;\n")?;
        let diff_file = root.join("broken.diff");
        write(
            &diff_file,
            r#"diff --git a/src/broken.ts b/src/broken.ts
index 0000000..1111111 100644
--- /dev/null
+++ b/src/broken.ts
@@ -0,0 +1 @@
+const = ;
"#,
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::TypeScript],
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "TypeScript diff must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        let limitation = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported)
            .ok_or_else(|| "missing typed TypeScript adapter limitation".to_string())?;
        assert_eq!(limitation.producer_stage, AnalysisStage::LanguageAdapter);
        assert_eq!(limitation.path.as_deref(), Some("src/broken.ts"));
        assert_eq!(limitation.recovery.kind, AnalysisRecoveryKind::Retry);

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    // RIPR-SPEC-0082 / #1111 default case: a TypeScript diff with NO ripr.toml
    // (only Rust enabled) must STILL produce a preview advisory, marked
    // `enabled == false`, so the silent empty-result honesty gap is closed.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn diff_pipeline_emits_not_enabled_advisory_for_ts_diff_with_rust_only_config()
    -> Result<(), String> {
        let root = temp_root("spec-0082-ts-not-enabled")?;
        let diff_file = root.join("ts.diff");
        write(
            &diff_file,
            r#"diff --git a/src/utils.ts b/src/utils.ts
index 0000000..1111111 100644
--- a/src/utils.ts
+++ b/src/utils.ts
@@ -1,0 +1,3 @@
+export function add(a: number, b: number): number {
+  return a === 0 ? b : a + b;
+}
"#,
        )?;

        // ONLY Rust enabled — the default config. TypeScript is NOT enabled.
        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )?;

        if result.preview_language_advisories.is_empty() {
            return Err(
                "expected a preview advisory for a TS diff even when only Rust is enabled (#1111)"
                    .to_string(),
            );
        }
        let advisory = &result.preview_language_advisories[0];
        if advisory.language != "typescript" {
            return Err(format!(
                "expected language=typescript, got {}",
                advisory.language
            ));
        }
        if advisory.file_count != 1 {
            return Err(format!(
                "expected file_count=1, got {}",
                advisory.file_count
            ));
        }
        if advisory.enabled {
            return Err(
                "expected enabled=false when TypeScript is NOT in the enabled list".to_string(),
            );
        }
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "disabled preview diff must carry an analysis outcome".to_string())?;
        assert_eq!(outcome.kind, AnalysisOutcomeKind::PartialWithLimitations);
        assert!(outcome.limitations.iter().any(|limitation| {
            limitation.kind == AnalysisLimitationKind::LanguageAdapterUnavailable
                && limitation
                    .bounded_detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("not enabled or available"))
        }));
        Ok(())
    }

    /// #4908: the not-enabled limitation names JavaScript when the routed
    /// files are JavaScript, and keeps its exact TypeScript wording otherwise.
    #[cfg(feature = "lang-typescript")]
    #[test]
    fn not_enabled_limitation_names_javascript_only_when_javascript_files_are_present()
    -> Result<(), String> {
        let hunk = "@@ -1,0 +1,1 @@\n+export const value = 1;\n";
        let file_diff = |path: &str| {
            format!("diff --git a/{path} b/{path}\n--- /dev/null\n+++ b/{path}\n{hunk}")
        };
        let cases = [
            ("js-only", vec!["src/a.js"], "1 changed JavaScript file(s)"),
            (
                "mixed",
                vec!["src/a.js", "src/b.ts"],
                "2 changed TypeScript/JavaScript file(s)",
            ),
            ("ts-only", vec!["src/b.ts"], "typescript changed 1 file(s)"),
        ];
        for (label, paths, expected_detail) in cases {
            let root = temp_root(&format!("issue-4908-not-enabled-{label}"))?;
            let diff_file = root.join("change.diff");
            write(
                &diff_file,
                &paths.iter().map(|path| file_diff(path)).collect::<String>(),
            )?;
            let result = run_diff_pipeline_with_oracle_policy(
                &AnalysisOptions {
                    root,
                    base: None,
                    diff_file: Some(diff_file),
                    mode: AnalysisMode::Draft,
                    resolved_subject_identity: None,
                    open_rust_index_paths: Default::default(),
                    include_unchanged_tests: true,
                    resolve_tsconfig_paths: false,
                    perl_facts_path: None,
                    perl_producer_failure: None,
                    git_timeout: None,
                    git_candidate: None,
                    production_like_targets: Default::default(),
                    test_harnesses: Vec::new(),
                },
                &OraclePolicy::default(),
                &[LanguageId::Rust],
            )?;
            let outcome = result
                .analysis_outcome
                .ok_or_else(|| format!("{label}: expected an analysis outcome"))?;
            let limitation = outcome
                .limitations
                .iter()
                .find(|limitation| {
                    limitation.kind == AnalysisLimitationKind::LanguageAdapterUnavailable
                })
                .ok_or_else(|| format!("{label}: expected the adapter limitation"))?;
            let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
            assert!(detail.starts_with(expected_detail), "{label}: {detail}");
            let recovery = &limitation.recovery.detail;
            if label == "ts-only" {
                assert_eq!(
                    recovery, "Enable the typescript preview adapter and re-run the analysis.",
                    "TypeScript-only wording must stay byte-identical"
                );
                assert!(
                    detail.ends_with("but the preview adapter was not enabled or available"),
                    "{label}: {detail}"
                );
            } else {
                assert!(
                    recovery.contains("TypeScript/JavaScript preview adapter"),
                    "{label}: {recovery}"
                );
                assert!(
                    detail.contains("TypeScript/JavaScript preview adapter was not enabled"),
                    "{label}: {detail}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn preview_family_names_split_javascript_from_typescript() {
        assert_eq!(
            preview_family_names("typescript", 2, 0),
            ("TypeScript".to_string(), "TypeScript".to_string())
        );
        assert_eq!(
            preview_family_names("typescript", 2, 2),
            (
                "TypeScript/JavaScript".to_string(),
                "JavaScript".to_string()
            )
        );
        assert_eq!(
            preview_family_names("typescript", 3, 1),
            (
                "TypeScript/JavaScript".to_string(),
                "TypeScript/JavaScript".to_string()
            )
        );
        assert_eq!(
            preview_family_names("python", 2, 2),
            ("Python".to_string(), "Python".to_string()),
            "only the TypeScript family has a JavaScript half"
        );
    }

    #[cfg(not(feature = "lang-perl"))]
    #[test]
    fn diff_pipeline_emits_not_enabled_advisory_for_perl_without_adapter() -> Result<(), String> {
        let root = temp_root("spec-0082-perl-not-enabled")?;
        let diff_file = root.join("perl.diff");
        write(
            &diff_file,
            r#"diff --git a/lib/My/App.pm b/lib/My/App.pm
--- /dev/null
+++ b/lib/My/App.pm
@@ -0,0 +1 @@
+sub value { return 1 }
"#,
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )?;

        let advisory = result
            .preview_language_advisories
            .iter()
            .find(|advisory| advisory.language == "perl")
            .ok_or_else(|| "expected a Perl preview advisory".to_string())?;
        assert_eq!(advisory.file_count, 1);
        assert!(!advisory.enabled);
        assert_eq!(advisory.sample_paths, vec!["lib/My/App.pm"]);

        // The typed outcome recovery and the machine `why` must not point at
        // a `ripr.toml` edit this binary rejects; both name the real
        // prerequisites through the shared text owner.
        let outcome = result
            .analysis_outcome
            .as_ref()
            .ok_or_else(|| "expected a typed analysis outcome".to_string())?;
        let outcome_json = serde_json::to_string(outcome)
            .map_err(|error| format!("serialize outcome: {error}"))?;
        let why = advisory.not_enabled_why();
        for (surface, text) in [("outcome", outcome_json.as_str()), ("why", why.as_str())] {
            assert!(
                !text.contains("Enable the perl preview adapter")
                    && !text.contains("to enable add to ripr.toml"),
                "{surface} must not advise enabling an uncompiled adapter: {text}"
            );
            for required in [
                "cargo install ripr --features lang-perl",
                "`perl-ripr-facts`",
                "not yet published",
            ] {
                assert!(
                    text.contains(required),
                    "{surface} must name `{required}`: {text}"
                );
            }
        }
        Ok(())
    }

    #[cfg(not(feature = "lang-perl"))]
    #[test]
    fn diff_pipeline_keeps_configured_unavailable_perl_disabled() -> Result<(), String> {
        let root = temp_root("spec-0082-perl-configured-unavailable")?;
        let diff_file = root.join("perl.diff");
        write(
            &diff_file,
            r#"diff --git a/lib/My/App.pm b/lib/My/App.pm
--- /dev/null
+++ b/lib/My/App.pm
@@ -0,0 +1 @@
+sub value { return 1 }
"#,
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: false,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Perl],
        )?;

        let advisory = result
            .preview_language_advisories
            .iter()
            .find(|advisory| advisory.language == "perl")
            .ok_or_else(|| "expected a Perl preview advisory".to_string())?;
        assert!(!advisory.enabled);
        Ok(())
    }

    #[test]
    fn diff_pipeline_no_preview_advisory_for_rust_only_diff() -> Result<(), String> {
        let root = temp_root("spec-0082-rust-only")?;
        fs::create_dir_all(root.join("src"))
            .map_err(|err| format!("create src dir failed: {err}"))?;
        let diff_file = root.join("rust.diff");
        write(
            &diff_file,
            r#"diff --git a/src/lib.rs b/src/lib.rs
index 0000000..1111111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,0 +1,3 @@
+pub fn price(amount: i32, threshold: i32) -> i32 {
+    if amount >= threshold { amount - 10 } else { amount }
+}
"#,
        )?;

        let result = run_diff_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root: root.clone(),
                base: None,
                diff_file: Some(diff_file),
                mode: AnalysisMode::Draft,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust],
        )?;

        if !result.preview_language_advisories.is_empty() {
            return Err(format!(
                "expected no preview advisories for Rust-only diff, got: {:?}",
                result.preview_language_advisories
            ));
        }
        // #2103: a Rust-only run records a single `rust` entry.
        let languages: Vec<&str> = result
            .summary
            .changed_files_by_language
            .iter()
            .map(|count| count.language.as_str())
            .collect();
        assert_eq!(
            languages,
            vec!["rust"],
            "Rust-only run must record only a rust per-language entry"
        );
        Ok(())
    }

    /// A diff that touches no Python path must not index the Python workspace:
    /// the adapter's per-file fact store is the observable of that work. The
    /// same workspace with a Python file in the diff is the control that the
    /// store is written when the adapter does run.
    #[cfg(feature = "lang-python")]
    #[test]
    fn diff_pipeline_skips_python_workspace_index_for_rust_only_diff() -> Result<(), String> {
        let store_has_entries = |root: &std::path::Path| {
            let base = crate::analysis::seam_cache::cache_base_dir(root);
            fs::read_dir(base)
                .map(|entries| {
                    entries.flatten().any(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .contains("python-file-facts")
                    })
                })
                .unwrap_or(false)
        };
        let run = |name: &str, diff: &str| -> Result<(PathBuf, usize), String> {
            let root = temp_root(name)?;
            fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
            write(
                &root.join("tools.py"),
                "def helper(value):\n    return value + 1\n",
            )?;
            write(
                &root.join("src/lib.rs"),
                "pub fn price(a: i32) -> i32 { a }\n",
            )?;
            let diff_file = root.join("change.diff");
            write(&diff_file, diff)?;
            let result = run_diff_pipeline_with_oracle_policy(
                &AnalysisOptions {
                    root: root.clone(),
                    base: None,
                    diff_file: Some(diff_file),
                    mode: AnalysisMode::Draft,
                    resolved_subject_identity: None,
                    open_rust_index_paths: Default::default(),
                    include_unchanged_tests: true,
                    resolve_tsconfig_paths: false,
                    perl_facts_path: None,
                    perl_producer_failure: None,
                    git_timeout: None,
                    git_candidate: None,
                    production_like_targets: Default::default(),
                    test_harnesses: Vec::new(),
                },
                &OraclePolicy::default(),
                &[LanguageId::Rust, LanguageId::Python],
            )?;
            Ok((root, result.findings.len()))
        };
        let (rust_root, _) = run(
            "python-skip-rust-only",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub fn price(a: i32) -> i32 { a }\n+pub fn price(a: i32) -> i32 { a + 1 }\n",
        )?;
        assert!(
            !store_has_entries(&rust_root),
            "a Rust-only diff must not fact-extract the Python workspace"
        );
        let (python_root, _) = run(
            "python-skip-control",
            "diff --git a/tools.py b/tools.py\n--- a/tools.py\n+++ b/tools.py\n@@ -1,2 +1,2 @@\n def helper(value):\n-    return value\n+    return value + 1\n",
        )?;
        assert!(
            store_has_entries(&python_root),
            "control: a Python diff must populate the Python fact store"
        );
        Ok(())
    }

    #[cfg(all(feature = "lang-typescript", feature = "lang-python"))]
    #[test]
    fn repo_pipeline_dispatches_enabled_preview_feature_adapters() -> Result<(), String> {
        let root = temp_root("preview-repo")?;

        let result = run_repo_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Deep,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::TypeScript, LanguageId::Python],
        )?;

        assert!(result.findings.is_empty());
        assert_eq!(result.summary.changed_rust_files, 0);
        Ok(())
    }

    /// Mixed Rust/Python repo reconciliation (#3554 PR C, #2103): each
    /// language keeps its own production-file count, Python evidence adds no
    /// weight to `changed_rust_files`, and Python findings keep their native
    /// identity.
    #[cfg(feature = "lang-python")]
    #[test]
    fn repo_pipeline_mixed_rust_python_keeps_per_language_counts() -> Result<(), String> {
        use crate::domain::LanguageId as DomainLanguageId;
        let root = temp_root("mixed-repo")?;
        write(
            &root.join("src").join("lib.rs"),
            "pub fn discount(price: u32) -> u32 { price / 2 }\n",
        )?;
        write(&root.join("app.py"), "def run():\n    return 1\n")?;
        write(
            &root.join("test_app.py"),
            "from app import run\n\n\ndef test_run():\n    assert run() == 1\n",
        )?;

        let result = run_repo_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Deep,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::Python],
        )?;

        // Both languages produced evidence.
        assert!(
            result
                .findings
                .iter()
                .any(|finding| finding.language == Some(DomainLanguageId::Rust)),
            "expected at least one Rust finding"
        );
        assert!(
            result
                .findings
                .iter()
                .any(|finding| finding.language == Some(DomainLanguageId::Python)),
            "expected at least one Python finding"
        );
        // #2103: `changed_rust_files` counts the Rust adapter only.
        assert_eq!(
            result.summary.changed_rust_files, 1,
            "Python production files must never inflate changed_rust_files"
        );
        let counts: Vec<(&str, usize)> = result
            .summary
            .changed_files_by_language
            .iter()
            .map(|count| (count.language.as_str(), count.files))
            .collect();
        assert_eq!(
            counts,
            vec![("python", 1), ("rust", 1)],
            "per-language counts stay separate and sorted"
        );
        // Both runs completed: no partial-run disclosure.
        assert!(
            result.language_runs.is_empty(),
            "unexpected language runs: {:?}",
            result.language_runs
        );
        Ok(())
    }

    /// A partial Python repo run (a parse failure leaves the analyzed
    /// denominator) records a `Partial` language run on the shared channel —
    /// the same disclosure the Rust repo path uses for generated-file skips
    /// (#3554, #2109) — while the analyzed files' findings still emit.
    #[cfg(feature = "lang-python")]
    #[test]
    fn repo_pipeline_records_partial_disclosure_for_python_parse_failures() -> Result<(), String> {
        let root = temp_root("py-repo-partial")?;
        write(&root.join("good.py"), "def good():\n    return 1\n")?;
        write(&root.join("broken.py"), "def broken(:\n    pass\n")?;

        let result = run_repo_pipeline_with_oracle_policy(
            &AnalysisOptions {
                root,
                base: None,
                diff_file: None,
                mode: AnalysisMode::Deep,
                resolved_subject_identity: None,
                open_rust_index_paths: Default::default(),
                include_unchanged_tests: true,
                resolve_tsconfig_paths: false,
                perl_facts_path: None,
                perl_producer_failure: None,
                git_timeout: None,
                git_candidate: None,
                production_like_targets: Default::default(),
                test_harnesses: Vec::new(),
            },
            &OraclePolicy::default(),
            &[LanguageId::Python],
        )?;

        let run = result
            .language_runs
            .iter()
            .find(|run| run.language == "python")
            .ok_or("expected a python language run disclosure")?;
        assert_eq!(run.status, LanguageRunStatus::Partial);
        let reason = run
            .reason
            .as_deref()
            .ok_or("partial run must carry a reason")?;
        assert!(reason.contains("partial"), "{reason}");
        assert!(reason.contains("failed to read or parse"), "{reason}");
        // The analyzed file's findings still emit.
        assert!(
            result
                .findings
                .iter()
                .any(|finding| finding.language == Some(crate::domain::LanguageId::Python)),
            "findings from the analyzed files must survive the partial disclosure"
        );
        Ok(())
    }

    fn partial_scope(
        stop_reason: super::super::language::PartialDiffStopReason,
        uninspected_lines: usize,
    ) -> PartialDiffScope {
        PartialDiffScope {
            run_status: PartialDiffScope::RUN_STATUS.to_string(),
            diff_identity: "sha256:diff".to_string(),
            file_budget: 3,
            line_budget: 50,
            budget_disclosures: Vec::new(),
            selected_files: vec!["src/lib.rs".to_string()],
            unselected_files: vec!["src/other.rs".to_string()],
            selected_changed_lines: 70,
            uninspected_files_lower_bound: usize::from(uninspected_lines > 0),
            uninspected_changed_lines_lower_bound: uninspected_lines,
            stop_reason,
            next_file_changed_lines: (uninspected_lines > 0).then_some(uninspected_lines),
            whole_diff_budgets: None,
            over_limit_files: Vec::new(),
            line_budget_limits: Vec::new(),
            partition_identity: "sha256:partition".to_string(),
        }
    }

    #[test]
    fn partial_scope_limitation_names_the_stopping_budget_first() -> Result<(), String> {
        use super::super::language::PartialDiffStopReason;

        let limitation =
            partial_scope_limitation(&partial_scope(PartialDiffStopReason::LineBudget, 9))?;
        assert_eq!(limitation.kind, AnalysisLimitationKind::DiffScopeOversized);
        assert_eq!(
            limitation.recovery.detail,
            "To widen the analyzed partition, raise RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 79, then \
             re-run."
        );
        assert_eq!(
            limitation.bounded_detail.as_deref(),
            Some(
                "The run analyzed 70 changed line(s) and left at least 9 changed line(s) outside \
                 the selected partition."
            )
        );

        let first_file = partial_scope_limitation(&partial_scope(
            PartialDiffStopReason::LineBudgetExceededOnFirstFile,
            0,
        ))?;
        let detail = first_file.bounded_detail.as_deref().unwrap_or_default();
        assert!(!detail.contains("at least 0"), "{detail}");
        assert!(
            detail.contains("every changed file ripr's language adapters read was selected"),
            "{detail}"
        );
        Ok(())
    }

    /// Run one fixture git command and return its full output, for tests
    /// that must read what git printed (for example pinning a resolved
    /// commit id). The file's single process spawn lives here, so both
    /// setup and read-back go through this one policy-accounted helper.
    fn fixture_git_output(
        root: &std::path::Path,
        args: &[&str],
    ) -> Result<std::process::Output, String> {
        let output = std::process::Command::new("git")
            .current_dir(root)
            // A hook or caller carrying GIT_DIR/GIT_WORK_TREE would redirect
            // the fixture setup at that repository instead of the temp
            // fixture, so the routing family is stripped.
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .output()
            .map_err(|err| format!("run git {args:?}: {err}"))?;
        Ok(output)
    }

    fn fixture_git(root: &std::path::Path, args: &[&str]) -> Result<(), String> {
        let output = fixture_git_output(root, args)?;
        if !output.status.success() {
            return Err(format!(
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(())
    }

    /// #7292 discriminating test: the disclosure probes (untracked-routed
    /// files, analyzed revisions) must overlap the analysis instead of
    /// serializing after it. The test seam makes the analysis phase wait
    /// for the probe worker to start, so the probe worker demonstrably runs
    /// DURING the analysis. Before the overlap the probes ran only after
    /// `run_pipeline_for_diff_text` returned, the worker-start flag never
    /// got set, the wait spun to its 30s bound, and both assertions below
    /// failed.
    #[test]
    fn worktree_pipeline_probes_overlap_the_analysis() -> Result<(), String> {
        use crate::config::RustLanguageConfig;
        use std::sync::Arc;
        use std::time::Instant;

        // Invocation-scoped seam (#7799): this observer belongs to THIS
        // invocation only. Sibling tests running ordinary `Run` pipelines
        // register no observer and cannot satisfy or wait on this one.
        let observer = ProbeWorkerObserver::demanding_overlap();
        let _seam_guard = ProbeWorkerObserverGuard::install(Arc::clone(&observer));

        let root = temp_root("probe-overlap")?;
        let result = (|| -> Result<(), String> {
            fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
            write(
                &root.join("Cargo.toml"),
                "[package]\nname = \"probe-overlap-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n",
            )?;
            write(
                &root.join("src/lib.rs"),
                "pub fn price(a: i32) -> i32 {\n    a - 1\n}\n",
            )?;
            fixture_git(&root, &["init", "--initial-branch", "main"])
                .or_else(|_| fixture_git(&root, &["init"]))?;
            fixture_git(&root, &["config", "user.email", "test@example.com"])?;
            fixture_git(&root, &["config", "user.name", "Test"])?;
            fixture_git(&root, &["config", "commit.gpgsign", "false"])?;
            fixture_git(&root, &["add", "."])?;
            fixture_git(&root, &["commit", "-m", "base"])?;
            // A second commit makes `HEAD~1` resolvable as the worktree
            // base, and a dirty tracked edit gives the live diff content.
            write(
                &root.join("src/lib.rs"),
                "pub fn price(a: i32) -> i32 {\n    a - 2\n}\n",
            )?;
            fixture_git(&root, &["add", "."])?;
            fixture_git(&root, &["commit", "-m", "second"])?;
            write(
                &root.join("src/lib.rs"),
                "pub fn price(a: i32) -> i32 {\n    a - 3\n}\n",
            )?;

            let mut options = draft_diff_options(root.clone());
            options.base = Some("HEAD~1".to_string());
            let started = Instant::now();
            let analysis = run_worktree_pipeline_with_oracle_policy_and_rust_config(
                &options,
                &OraclePolicy::default(),
                &[LanguageId::Rust],
                &RustLanguageConfig::default(),
                &crate::config::LanguagesConfig::default(),
                DiffIntake {
                    perl_cache_dir: None,
                    scope: &DiffScopeFilter::default(),
                },
                crate::analysis::DisclosureProbes::Run,
            );
            let elapsed = started.elapsed();

            let worker_started = observer.worker_started();
            if !worker_started {
                return Err(
                    "the probe worker never started during the analysis: the disclosure probes \
                     ran only after the analysis returned"
                        .to_string(),
                );
            }
            // Elapsed past the seam's wait bound only when the wait provably
            // expired without this invocation's worker starting — the
            // pre-fix behavior this test pins against. Under a loaded host
            // the wait can legitimately absorb tens of seconds before the
            // worker is scheduled, so the threshold is the wait bound
            // itself, not a smaller timing guess (#7799 validation).
            if elapsed >= PROBE_WORKER_WAIT_BOUND {
                return Err(format!(
                    "the analysis waited {:.1}s for the probe worker: the probes did not overlap \
                     the analysis",
                    elapsed.as_secs_f32()
                ));
            }
            let analysis = analysis.map_err(|err| format!("worktree pipeline failed: {err}"))?;
            // The overlap must not change the resolved values: the live
            // base was analyzed with its revisions named.
            let revisions = analysis
                .analyzed_revisions
                .ok_or_else(|| "analyzed revisions must be named".to_string())?;
            if revisions.base_ref != "HEAD~1" || !revisions.working_tree {
                return Err(format!(
                    "unexpected analyzed revisions: base_ref={} working_tree={}",
                    revisions.base_ref, revisions.working_tree
                ));
            }
            if revisions.head_commit.is_none() || revisions.base_commit.is_none() {
                return Err("resolved commits must be named".to_string());
            }
            // #7716 de-dup pin: the named ids must be the repository's real
            // commits. The base commit now comes from the loader's own
            // verification probe and the merge base from the loader's diff
            // origin, so a regression that names a different (or absent)
            // commit fails here.
            // Read through the file's one policy-accounted spawn helper
            // (`fixture_git_output`) instead of spawning a second process.
            let git_commit = |spec: &str| -> Result<String, String> {
                let output =
                    fixture_git_output(&root, &["rev-parse", "--verify", "--quiet", spec])?;
                if !output.status.success() {
                    return Err(format!("rev-parse {spec} did not resolve"));
                }
                String::from_utf8(output.stdout)
                    .map_err(|error| format!("non-utf8 rev-parse output: {error}"))
                    .map(|commit| commit.trim().to_string())
            };
            let expected_base = git_commit("HEAD~1^{commit}")?;
            if revisions.base_commit.as_deref() != Some(expected_base.as_str()) {
                return Err(format!(
                    "base_commit must be the loader-verified commit {expected_base}, got {:?}",
                    revisions.base_commit
                ));
            }
            let expected_head = git_commit("HEAD^{commit}")?;
            if revisions.head_commit.as_deref() != Some(expected_head.as_str()) {
                return Err(format!(
                    "head_commit must be the current HEAD {expected_head}, got {:?}",
                    revisions.head_commit
                ));
            }
            // Linear history with base `HEAD~1`: the merge base IS the base
            // tip, and the naming contract keeps the field absent rather
            // than repeating the base commit.
            if revisions.merge_base_commit.is_some() {
                return Err(format!(
                    "merge_base_commit must stay absent when it equals the base commit, got {:?}",
                    revisions.merge_base_commit
                ));
            }
            Ok(())
        })();
        let _ = fs::remove_dir_all(&root);
        result
    }

    /// #7716 discriminating test: a consumer that renders neither disclosure
    /// field (the LSP diagnostics refresh) runs no probe worker at all.
    /// Before the skip existed, the #7292 worker spawned even for such
    /// consumers and its four git children could lose the overlap race on a
    /// loaded host, extending every refresh by the probes' full wall time.
    /// With the skip THIS invocation's observer stays unsignaled while the
    /// analysis completes, and the unrendered fields stay empty. The
    /// observer is invocation-scoped (#7799), so an ordinary parallel `Run`
    /// test starting its own worker cannot flip it.
    #[test]
    fn worktree_pipeline_skip_disclosure_probes_spawns_no_probe_worker() -> Result<(), String> {
        use crate::config::RustLanguageConfig;
        use std::sync::Arc;

        // This observer would flip if, and only if, THIS invocation's
        // pipeline started a probe worker (a regression of the Skip branch
        // to the Run path), regardless of what sibling tests run.
        let observer = ProbeWorkerObserver::observe_only();
        let _seam_guard = ProbeWorkerObserverGuard::install(Arc::clone(&observer));

        let root = temp_root("probe-skip")?;
        let result = (|| -> Result<(), String> {
            fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
            write(
                &root.join("Cargo.toml"),
                "[package]\nname = \"probe-skip-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"src/lib.rs\"\n",
            )?;
            write(
                &root.join("src/lib.rs"),
                "pub fn price(a: i32) -> i32 {\n    a - 1\n}\n",
            )?;
            fixture_git(&root, &["init", "--initial-branch", "main"])
                .or_else(|_| fixture_git(&root, &["init"]))?;
            fixture_git(&root, &["config", "user.email", "test@example.com"])?;
            fixture_git(&root, &["config", "user.name", "Test"])?;
            fixture_git(&root, &["config", "commit.gpgsign", "false"])?;
            fixture_git(&root, &["add", "."])?;
            fixture_git(&root, &["commit", "-m", "base"])?;
            write(
                &root.join("src/lib.rs"),
                "pub fn price(a: i32) -> i32 {\n    a - 2\n}\n",
            )?;
            fixture_git(&root, &["add", "."])?;
            fixture_git(&root, &["commit", "-m", "second"])?;
            write(
                &root.join("src/lib.rs"),
                "pub fn price(a: i32) -> i32 {\n    a - 3\n}\n",
            )?;

            let mut options = draft_diff_options(root.clone());
            options.base = Some("HEAD~1".to_string());
            let analysis = run_worktree_pipeline_with_oracle_policy_and_rust_config(
                &options,
                &OraclePolicy::default(),
                &[LanguageId::Rust],
                &RustLanguageConfig::default(),
                &crate::config::LanguagesConfig::default(),
                DiffIntake {
                    perl_cache_dir: None,
                    scope: &DiffScopeFilter::default(),
                },
                crate::analysis::DisclosureProbes::Skip,
            )
            .map_err(|err| format!("worktree pipeline failed: {err}"))?;

            if observer.worker_started() {
                return Err(
                    "the disclosure-probe worker started under Skip: a consumer that renders \
                     neither disclosure field must run no probe worker"
                        .to_string(),
                );
            }
            if analysis.analyzed_revisions.is_some() {
                return Err(
                    "Skip must leave the analyzed-revisions naming absent; the consumer renders \
                     it never"
                        .to_string(),
                );
            }
            if !analysis.untracked_source_paths.is_empty() {
                return Err(
                    "Skip must leave the untracked-routed-files naming empty; the consumer \
                     renders it never"
                        .to_string(),
                );
            }
            // The analysis itself is unchanged: the live diff is still read
            // and analyzed to a complete outcome.
            let outcome = analysis
                .analysis_outcome
                .ok_or("the skipped-probe run must still carry its typed outcome")?;
            if !matches!(
                outcome.kind,
                crate::analysis_outcome::AnalysisOutcomeKind::CompleteWithFindings
                    | crate::analysis_outcome::AnalysisOutcomeKind::CompleteNoFindings
                    | crate::analysis_outcome::AnalysisOutcomeKind::NoBehavioralCandidates
            ) {
                return Err(format!(
                    "the skipped-probe run must stay a complete analysis, got {:?}",
                    outcome.kind
                ));
            }
            Ok(())
        })();
        let _ = fs::remove_dir_all(&root);
        result
    }
    /// #9277 fixture: one real one-line edit in `src/lib.rs` plus a
    /// `src/big.rs` that alone exceeds the default 2000-line cap.
    fn scoped_oversized_diff() -> String {
        let mut diff = String::from(SAMPLE_RUST_DIFF);
        let added = 2_100;
        diff.push_str(&format!(
            "diff --git a/src/big.rs b/src/big.rs\n--- a/src/big.rs\n+++ b/src/big.rs\n@@ -0,0 +1,{added} @@\n"
        ));
        for index in 0..added {
            diff.push_str(&format!("+pub fn big_{index}() -> u32 {{ {index} }}\n"));
        }
        diff
    }

    fn run_scoped(
        label: &str,
        include: &[&str],
        exclude: &[&str],
        diff_text: &str,
    ) -> Result<Result<AnalysisResult, String>, String> {
        let root = temp_root(label)?;
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn f(x: i32) -> bool { x >= 1 }\n",
        )?;
        write(
            root.join("src/big.rs").as_path(),
            "pub fn big_0() -> u32 { 0 }\n",
        )?;
        let scope = DiffScopeFilter::new(
            include.iter().map(|pattern| pattern.to_string()),
            exclude.iter().map(|pattern| pattern.to_string()),
        )?;
        Ok(run_pipeline_for_diff_text_with_language_config(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &crate::config::LanguagesConfig::default(),
            DiffIntake {
                perl_cache_dir: None,
                scope: &scope,
            },
            diff_text,
        ))
    }

    /// #9331 fixture: one real edit plus more vendored sections than the
    /// default parse-time file bound allows.
    const FLOODED_VENDOR_FILES: usize = 10_050;

    fn vendored_flood_diff() -> String {
        let mut diff = String::from(SAMPLE_RUST_DIFF);
        for index in 0..FLOODED_VENDOR_FILES {
            diff.push_str(&format!(
                "diff --git a/vendor/dep{index}/lib.rs b/vendor/dep{index}/lib.rs\n--- a/vendor/dep{index}/lib.rs\n+++ b/vendor/dep{index}/lib.rs\n@@ -1 +1 @@\n-a\n+b\n"
            ));
        }
        diff
    }

    #[test]
    fn scope_rescues_a_diff_that_trips_the_parse_time_file_bound() -> Result<(), String> {
        let diff = vendored_flood_diff();
        let refusal = run_scoped("flood-none", &[], &[], &diff)?
            .err()
            .ok_or("control: an unscoped flood must trip the file bound")?;
        assert!(refusal.starts_with("diff_scope_oversized:"), "{refusal}");
        assert!(refusal.contains("changed files"), "{refusal}");

        let result = run_scoped("flood-exclude", &[], &["vendor"], &diff)?
            .map_err(|error| format!("scoped flood must succeed: {error}"))?;
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        assert_eq!(outcome.counts.changed_file_count, 1);
        // #13894: the operator-requested scope is complete.
        assert!(outcome.kind.is_complete(), "{:?}", outcome.kind);
        let limitation = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded)
            .ok_or("scope note missing")?;
        // The total is exact even though only a few names are kept.
        assert_eq!(limitation.affected_items, Some(FLOODED_VENDOR_FILES as u64));
        let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
        assert!(detail.contains("vendor/dep0/lib.rs"), "{detail}");
        assert!(
            detail.contains(&format!("and {} more", FLOODED_VENDOR_FILES - 3)),
            "{detail}"
        );
        Ok(())
    }

    /// #15268: `src/lib.rs` edited in two sections of a series, `src/big.rs` once.
    fn repeated_lib_series() -> String {
        let edit = |hunk: &str| {
            format!(
                "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{hunk}"
            )
        };
        // `git log -p` output: a commit header separates the two edits.
        format!(
            "{}commit 0123456789abcdef0123456789abcdef01234567\n\n{}diff --git a/src/big.rs b/src/big.rs\n--- a/src/big.rs\n+++ b/src/big.rs\n@@ -1 +1 @@\n-pub fn big_0() -> u32 {{ 1 }}\n+pub fn big_0() -> u32 {{ 0 }}\n",
            edit(
                "@@ -1 +1 @@\n-pub fn f(x: i32) -> bool { x > 1 }\n+pub fn f(x: i32) -> bool { x >= 1 }\n"
            ),
            edit("@@ -0,0 +1 @@\n+// added later\n"),
        )
    }

    #[test]
    fn a_scope_keeping_only_a_refused_series_file_reports_its_limitation() -> Result<(), String> {
        let result = run_scoped("series-scope", &["src/lib.rs"], &[], &repeated_lib_series())?
            .map_err(|error| {
                format!("a matched but refused path must not read as no match: {error}")
            })?;
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        assert!(!outcome.kind.is_complete(), "{outcome:?}");
        let refused = outcome
            .limitations
            .iter()
            .find(|limitation| {
                limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
                    && limitation.recovery.kind == AnalysisRecoveryKind::UseTwoWayDiff
            })
            .ok_or("the refused series file must be named")?;
        assert_eq!(refused.path.as_deref(), Some("src/lib.rs"));
        // Control: a scope that truly matches nothing is still refused.
        let refusal = run_scoped(
            "series-scope-miss",
            &["nowhere"],
            &[],
            &repeated_lib_series(),
        )?
        .err()
        .ok_or("a scope matching nothing must be refused")?;
        assert!(
            refusal.starts_with("scope_filter_matched_nothing:"),
            "{refusal}"
        );
        Ok(())
    }

    #[test]
    fn a_series_editing_artifacts_or_docs_twice_is_not_a_limitation() -> Result<(), String> {
        // #15268 review: only an analyzed-language path is refused. ripr's own
        // reports (#7663) and a README edited in two commits stay out of scope.
        for path in ["target/ripr/pilot/pilot-summary.md", "README.md"] {
            let section = |hunk: &str| {
                format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{hunk}")
            };
            let diff = format!(
                "{}commit 0123456789abcdef0123456789abcdef01234567\n\n{}",
                section("@@ -1 +1 @@\n-old\n+new\n"),
                section("@@ -0,0 +1 @@\n+added\n")
            );
            let result = run_scoped("series-nonsource", &[], &[], &diff)?
                .map_err(|error| format!("{path}: {error}"))?;
            let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
            assert!(outcome.kind.is_complete(), "{path}: {outcome:?}");
            assert!(
                !outcome
                    .limitations
                    .iter()
                    .any(|limitation| limitation.recovery.kind
                        == AnalysisRecoveryKind::UseTwoWayDiff),
                "{path}: {outcome:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn scope_that_misses_a_flooded_diff_reports_the_exact_count() -> Result<(), String> {
        let refusal = run_scoped("flood-miss", &["nowhere"], &[], &vendored_flood_diff())?
            .err()
            .ok_or("a scope matching nothing must be refused")?;
        assert!(
            refusal.starts_with("scope_filter_matched_nothing:"),
            "{refusal}"
        );
        assert!(
            refusal.contains(&format!(
                "none of the {} changed file(s)",
                FLOODED_VENDOR_FILES + 1
            )),
            "{refusal}"
        );
        Ok(())
    }

    #[test]
    fn oversized_file_sorting_first_is_left_out_of_a_partial_scope() -> Result<(), String> {
        // #13641: `src/big.rs` sorts first and alone carries 2,100 changed
        // Rust lines, over the 2,000-line guard. It used to refuse the whole
        // diff; it is now left out and named, and `src/lib.rs` is analyzed.
        let result =
            run_scoped("scope-none", &[], &[], &scoped_oversized_diff())?.map_err(|error| {
                format!("an over-limit file beside a fitting one must not refuse: {error}")
            })?;
        let scope = result
            .partial_scope
            .as_ref()
            .ok_or("the run must be limited_partial_scope")?;
        assert_eq!(scope.selected_files, vec!["src/lib.rs".to_string()]);
        assert_eq!(
            over_limit_summary(scope),
            vec![("src/big.rs", 2_100, "RIPR_MAX_DIFF_CHANGED_RUST_LINES")]
        );
        assert_eq!(
            scope.stop_reason,
            super::super::language::PartialDiffStopReason::FileExceedsAnalysisLimit
        );
        assert_eq!(scope.uninspected_files_lower_bound, 1);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 2_100);
        assert!(
            result.findings.iter().all(|finding| finding
                .probe
                .location
                .file
                .ends_with("src/lib.rs")),
            "no finding may come from the over-limit file"
        );
        assert!(!result.findings.is_empty(), "the lib.rs finding stays");
        let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
        assert!(!outcome.kind.is_complete(), "{:?}", outcome.kind);
        Ok(())
    }

    #[test]
    fn scope_narrows_the_diff_before_the_size_guard_and_notes_what_it_left_out()
    -> Result<(), String> {
        for (label, include, exclude) in [
            ("scope-path", vec!["src/lib.rs"], vec![]),
            ("scope-exclude", vec![], vec!["src/big.rs"]),
        ] {
            let result = run_scoped(label, &include, &exclude, &scoped_oversized_diff())?
                .map_err(|error| format!("{label}: scoped run must succeed: {error}"))?;
            let outcome = result.analysis_outcome.ok_or("outcome must be projected")?;
            assert_eq!(outcome.counts.changed_file_count, 1, "{label}");
            assert!(
                !result.findings.is_empty(),
                "{label}: lib.rs finding expected"
            );
            assert!(
                result.findings.iter().all(|finding| finding
                    .probe
                    .location
                    .file
                    .ends_with("src/lib.rs")),
                "{label}: no finding may come from the skipped file"
            );
            // #13894: the operator asked for this scope, so the requested
            // scope is complete; the left-out file is an informational scope
            // note, never a `language_scope_unsupported` limitation.
            assert_eq!(
                outcome.kind,
                AnalysisOutcomeKind::CompleteWithFindings,
                "{label}"
            );
            assert!(outcome.kind.is_complete(), "{label}");
            assert!(
                !outcome.limitations.iter().any(|limitation| {
                    limitation.kind == AnalysisLimitationKind::LanguageScopeUnsupported
                }),
                "{label}: a user exclusion must never be language_scope_unsupported"
            );
            assert!(!outcome.has_advisory_limitations(), "{label}");
            let limitation = outcome
                .limitations
                .iter()
                .find(|limitation| {
                    limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded
                })
                .ok_or_else(|| format!("{label}: scope note missing"))?;
            assert_eq!(limitation.affected_items, Some(1), "{label}");
            let detail = limitation.bounded_detail.as_deref().unwrap_or_default();
            assert!(detail.contains("src/big.rs"), "{label}: {detail}");
            assert!(
                limitation.recovery.detail.contains("src/big.rs"),
                "{label}: {}",
                limitation.recovery.detail
            );
        }
        Ok(())
    }

    #[test]
    fn scope_that_keeps_only_the_oversized_files_still_hits_the_guard() -> Result<(), String> {
        let refusal = run_scoped(
            "scope-oversized",
            &["src/big.rs"],
            &[],
            &scoped_oversized_diff(),
        )?
        .err()
        .ok_or("an oversized in-scope diff must be refused")?;
        assert!(refusal.starts_with("diff_scope_oversized:"), "{refusal}");
        assert!(
            refusal.contains("src/big.rs") || refusal.contains("2100"),
            "{refusal}"
        );
        Ok(())
    }

    #[test]
    fn scope_that_matches_no_changed_file_is_an_error_not_a_clean_result() -> Result<(), String> {
        let refusal = run_scoped("scope-empty", &["nope/**"], &[], &scoped_oversized_diff())?
            .err()
            .ok_or("a scope that matches nothing must be refused")?;
        assert!(
            refusal.starts_with("scope_filter_matched_nothing:"),
            "{refusal}"
        );
        assert!(refusal.contains("--path nope/**"), "{refusal}");
        assert!(refusal.contains("src/lib.rs"), "{refusal}");
        Ok(())
    }

    #[test]
    fn excluding_every_changed_file_is_also_an_error() -> Result<(), String> {
        let refusal = run_scoped("scope-exclude-all", &[], &["src"], &scoped_oversized_diff())?
            .err()
            .ok_or("excluding every file must be refused")?;
        assert!(
            refusal.starts_with("scope_filter_matched_nothing:"),
            "{refusal}"
        );
        Ok(())
    }

    // --- Preview-language changed-line guards (#10730) ---

    /// A changed file with `added`/`removed` dummy lines, the shape the
    /// per-language line-count guards measure.
    fn changed_line_file(path: &str, added: usize, removed: usize) -> diff::ChangedFile {
        let added_lines = (0..added)
            .map(|index| diff::ChangedLine {
                line: index + 1,
                text: format!("added {index}"),
                new_side_line: index + 1,
            })
            .collect();
        let removed_lines = (0..removed)
            .map(|index| diff::ChangedLine {
                line: index + 1,
                text: format!("removed {index}"),
                new_side_line: index + 1,
            })
            .collect();
        diff::ChangedFile {
            path: PathBuf::from(path),
            added_lines,
            removed_lines,
        }
    }

    /// A one-file Python/TypeScript diff whose single file carries
    /// `changed_lines` added lines — over the default 2000-line guard by
    /// default, like `scoped_oversized_diff` on the Rust side.
    fn oversized_preview_diff(path: &str, line_prefix: &str, changed_lines: usize) -> String {
        let mut diff = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,{changed_lines} @@\n"
        );
        for index in 0..changed_lines {
            diff.push_str(&format!("+{line_prefix} generated_{index}\n"));
        }
        diff
    }

    #[test]
    fn diff_changed_python_line_limit_defaults_when_unset() -> Result<(), String> {
        let parsed = diff_changed_python_line_limit_from_env(Err(VarError::NotPresent))?;
        if parsed != DIFF_CHANGED_PYTHON_LINE_LIMIT {
            return Err(format!(
                "expected default {DIFF_CHANGED_PYTHON_LINE_LIMIT}, got {parsed}"
            ));
        }
        Ok(())
    }

    #[test]
    fn diff_changed_python_line_limit_parses_positive_override() -> Result<(), String> {
        let parsed = diff_changed_python_line_limit_from_env(Ok("  1500 ".to_string()))?;
        if parsed != 1500 {
            return Err(format!("expected parsed limit 1500, got {parsed}"));
        }
        Ok(())
    }

    #[test]
    fn diff_changed_python_line_limit_rejects_invalid_values() {
        for value in ["0", "invalid", "-1", "", "  "] {
            let result = diff_changed_python_line_limit_from_env(Ok(value.to_string()));
            assert!(
                matches!(&result, Err(err) if err.contains(DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV)),
                "{value:?}: {result:?}"
            );
        }
        let non_unicode =
            diff_changed_python_line_limit_from_env(Err(VarError::NotUnicode("x".into())));
        assert!(
            matches!(&non_unicode, Err(err) if err.contains("valid UTF-8")),
            "{non_unicode:?}"
        );
    }

    #[test]
    fn diff_changed_typescript_line_limit_defaults_when_unset() -> Result<(), String> {
        let parsed = diff_changed_typescript_line_limit_from_env(Err(VarError::NotPresent))?;
        if parsed != DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT {
            return Err(format!(
                "expected default {DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT}, got {parsed}"
            ));
        }
        Ok(())
    }

    #[test]
    fn diff_changed_typescript_line_limit_parses_positive_override() -> Result<(), String> {
        let parsed = diff_changed_typescript_line_limit_from_env(Ok("  1500 ".to_string()))?;
        if parsed != 1500 {
            return Err(format!("expected parsed limit 1500, got {parsed}"));
        }
        Ok(())
    }

    #[test]
    fn diff_changed_typescript_line_limit_rejects_invalid_values() {
        for value in ["0", "invalid", "-1", "", "  "] {
            let result = diff_changed_typescript_line_limit_from_env(Ok(value.to_string()));
            assert!(
                matches!(&result, Err(err) if err.contains(DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV)),
                "{value:?}: {result:?}"
            );
        }
        let non_unicode =
            diff_changed_typescript_line_limit_from_env(Err(VarError::NotUnicode("x".into())));
        assert!(
            matches!(&non_unicode, Err(err) if err.contains("valid UTF-8")),
            "{non_unicode:?}"
        );
    }

    #[test]
    fn preview_line_limits_resolve_forced_env_without_process_mutation() -> Result<(), String> {
        // The thread-local forcing pattern the Rust file guard uses: tests
        // drive the real lookups without touching the process environment.
        let resolved = with_forced_diff_limit_env(
            &[
                (DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "17"),
                (DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV, "23"),
            ],
            || {
                Ok::<(usize, usize), String>((
                    diff_changed_python_line_limit()?,
                    diff_changed_typescript_line_limit()?,
                ))
            },
        )?;
        if resolved != (17, 23) {
            return Err(format!("expected forced limits (17, 23), got {resolved:?}"));
        }
        Ok(())
    }

    #[test]
    fn changed_python_line_count_ignores_non_python_paths() -> Result<(), String> {
        let files = vec![
            changed_line_file("pkg/mod.py", 2, 1),
            changed_line_file("tests/example.test.ts", 30, 30),
            changed_line_file("src/lib.rs", 5, 5),
        ];

        let count = changed_language_line_count(
            &files,
            LanguageId::Python,
            &crate::config::LanguagesConfig::default(),
        );
        if count != 3 {
            return Err(format!(
                "expected only Python changed lines to count, got {count}"
            ));
        }
        Ok(())
    }

    #[test]
    fn changed_python_line_count_ignores_generated_and_excluded_paths() -> Result<(), String> {
        // Devin review (PR #10803): generated names and excluded directories
        // are refused by the adapter before counting, so their lines must not
        // consume the guard budget. A `handwritten_files` declaration admits
        // an excluded-directory path past the convention; a generated NAME
        // stays excluded even when declared.
        let files = vec![
            changed_line_file("pkg/mod.py", 2, 1),
            changed_line_file("pkg/generated_models.py", 2_001, 0),
            changed_line_file(".venv/lib/site/dep.py", 2_001, 0),
            changed_line_file("node_modules/handwritten.py", 2, 0),
            changed_line_file("pkg/generated_declared.py", 2, 0),
        ];
        let mut declared = crate::config::LanguagesConfig::default();
        declared.python.handwritten_files = vec![
            "node_modules/handwritten.py".to_string(),
            "pkg/generated_declared.py".to_string(),
        ];

        // Admitted: pkg/mod.py (3 lines) + node_modules/handwritten.py (2,
        // declared past the excluded directory). Refused: both 2001-line
        // files, and pkg/generated_declared.py (a generated NAME stays
        // excluded even when declared, #7386 review).
        let count = changed_language_line_count(&files, LanguageId::Python, &declared);
        if count != 5 {
            return Err(format!(
                "expected only admitted Python lines to count, got {count}"
            ));
        }
        let plain = changed_language_line_count(&files, LanguageId::Python, &Default::default());
        if plain != 3 {
            return Err(format!(
                "without declarations only pkg/mod.py may count, got {plain}"
            ));
        }
        Ok(())
    }

    #[test]
    fn changed_typescript_line_count_ignores_generated_and_excluded_paths() -> Result<(), String> {
        // Same admission rule for the TS/JS family: `.generated.`/minified
        // names and excluded directories (`node_modules`, `dist`, ...) do not
        // count; a declared handwritten path under an excluded directory does.
        let files = vec![
            changed_line_file("web/app.ts", 2, 1),
            changed_line_file("web/app.generated.ts", 2_001, 0),
            changed_line_file("web/app.min.js", 2_001, 0),
            changed_line_file("dist/bundle.ts", 2_001, 0),
            changed_line_file("node_modules/dep/index.ts", 2_001, 0),
        ];

        let count = changed_language_line_count(
            &files,
            LanguageId::TypeScript,
            &crate::config::LanguagesConfig::default(),
        );
        if count != 3 {
            return Err(format!(
                "expected only admitted TypeScript lines to count, got {count}"
            ));
        }
        Ok(())
    }

    #[test]
    fn changed_typescript_line_count_excludes_docs_site_unless_declared_handwritten()
    -> Result<(), String> {
        // The pipeline exclusion site (not just the adapter predicate) must
        // refuse docs-site components, and a declared handwritten path under
        // `docs/` must be admitted again; a near-miss name stays source.
        let files = vec![
            changed_line_file("web/app.ts", 2, 1),
            changed_line_file("packages/docs/components/ecosystem.tsx", 2_001, 0),
            changed_line_file("packages/docsify/index.ts", 4, 0),
        ];

        let default_count = changed_language_line_count(
            &files,
            LanguageId::TypeScript,
            &crate::config::LanguagesConfig::default(),
        );
        if default_count != 7 {
            return Err(format!(
                "expected docs-site lines excluded and the near miss counted, got {default_count}"
            ));
        }

        let mut declared = crate::config::LanguagesConfig::default();
        declared.typescript.handwritten_files =
            vec!["packages/docs/components/ecosystem.tsx".to_string()];
        let declared_count = changed_language_line_count(&files, LanguageId::TypeScript, &declared);
        if declared_count != 2_008 {
            return Err(format!(
                "expected the declared handwritten docs path to count again, got {declared_count}"
            ));
        }
        Ok(())
    }

    #[test]
    fn changed_typescript_line_count_excludes_tool_configs_unless_declared_handwritten()
    -> Result<(), String> {
        // #15947: the pipeline's admitted-diff measure refuses a runner
        // config like the adapter does; `app.config.ts` is a near miss.
        let files = vec![
            changed_line_file("web/app.ts", 2, 1),
            changed_line_file("jest.config.ts", 2_001, 0),
            changed_line_file("web/app.config.ts", 4, 0),
        ];

        let default_count = changed_language_line_count(
            &files,
            LanguageId::TypeScript,
            &crate::config::LanguagesConfig::default(),
        );
        if default_count != 7 {
            return Err(format!(
                "expected tool-config lines excluded and the near miss counted, got {default_count}"
            ));
        }

        let mut declared = crate::config::LanguagesConfig::default();
        declared.typescript.handwritten_files = vec!["jest.config.ts".to_string()];
        let declared_count = changed_language_line_count(&files, LanguageId::TypeScript, &declared);
        if declared_count != 2_008 {
            return Err(format!(
                "expected the declared handwritten config to count again, got {declared_count}"
            ));
        }
        Ok(())
    }

    #[test]
    fn excluded_path_skip_kinds_name_typescript_only_rules_for_typescript_only() {
        let typescript = excluded_path_skip_kinds(LanguageId::TypeScript);
        assert!(typescript.contains("docs sites"));
        assert!(typescript.contains("tool configuration scripts"));
        let python = excluded_path_skip_kinds(LanguageId::Python);
        assert!(!python.contains("docs sites"));
        assert!(!python.contains("tool configuration"));
        assert!(python.contains("build-output and cache directories"));
    }

    #[test]
    fn changed_typescript_line_count_counts_the_whole_ts_js_family() -> Result<(), String> {
        // The one TypeScript adapter reads the whole routed family; the
        // guard must measure exactly what the adapter would receive.
        let files = vec![
            changed_line_file("web/app.ts", 1, 0),
            changed_line_file("web/app.tsx", 1, 0),
            changed_line_file("web/app.mts", 1, 0),
            changed_line_file("web/app.cts", 1, 0),
            changed_line_file("web/app.js", 1, 0),
            changed_line_file("web/app.jsx", 1, 0),
            changed_line_file("web/app.mjs", 1, 0),
            changed_line_file("web/app.cjs", 1, 0),
            changed_line_file("pkg/mod.py", 5, 5),
            changed_line_file("src/lib.rs", 5, 5),
        ];

        let count = changed_language_line_count(
            &files,
            LanguageId::TypeScript,
            &crate::config::LanguagesConfig::default(),
        );
        if count != 8 {
            return Err(format!(
                "expected the 8 routed TS/JS extensions to count, got {count}"
            ));
        }
        Ok(())
    }

    #[test]
    fn changed_python_line_limit_rejects_oversized_diff_before_probe_expansion()
    -> Result<(), String> {
        let files = vec![changed_line_file("pkg/mod.py", 2, 1)];

        let message = match enforce_changed_language_line_limit(
            &files,
            LanguageId::Python,
            "Python",
            DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
            2,
            &crate::config::LanguagesConfig::default(),
        ) {
            Ok(()) => return Err("three changed Python lines should exceed limit two".to_string()),
            Err(message) => message,
        };

        for needle in [
            "diff_scope_oversized",
            "3 changed Python lines across 1 Python files",
            "RIPR_MAX_DIFF_CHANGED_PYTHON_LINES",
            "split the extraction PR",
            "--path <glob>",
            "--exclude <glob>",
        ] {
            if !message.contains(needle) {
                return Err(format!("missing `{needle}` in message: {message}"));
            }
        }
        if !is_diff_scope_oversized(&message) {
            return Err(format!(
                "refusal must match is_diff_scope_oversized: {message}"
            ));
        }
        Ok(())
    }

    #[test]
    fn changed_python_line_limit_accepts_at_limit() -> Result<(), String> {
        let files = vec![changed_line_file("pkg/mod.py", 1, 1)];
        enforce_changed_language_line_limit(
            &files,
            LanguageId::Python,
            "Python",
            DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
            2,
            &crate::config::LanguagesConfig::default(),
        )
    }

    #[test]
    fn changed_typescript_line_limit_rejects_oversized_diff_before_probe_expansion()
    -> Result<(), String> {
        let files = vec![changed_line_file("web/app.ts", 2, 1)];

        let message = match enforce_changed_language_line_limit(
            &files,
            LanguageId::TypeScript,
            "TypeScript",
            DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
            2,
            &crate::config::LanguagesConfig::default(),
        ) {
            Ok(()) => {
                return Err("three changed TypeScript lines should exceed limit two".to_string());
            }
            Err(message) => message,
        };

        for needle in [
            "diff_scope_oversized",
            "3 changed TypeScript lines across 1 TypeScript files",
            "RIPR_MAX_DIFF_CHANGED_TYPESCRIPT_LINES",
            "split the extraction PR",
            "--path <glob>",
            "--exclude <glob>",
        ] {
            if !message.contains(needle) {
                return Err(format!("missing `{needle}` in message: {message}"));
            }
        }
        if !is_diff_scope_oversized(&message) {
            return Err(format!(
                "refusal must match is_diff_scope_oversized: {message}"
            ));
        }
        Ok(())
    }

    #[test]
    fn changed_typescript_line_limit_accepts_at_limit() -> Result<(), String> {
        let files = vec![changed_line_file("web/app.ts", 1, 1)];
        enforce_changed_language_line_limit(
            &files,
            LanguageId::TypeScript,
            "TypeScript",
            DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV,
            2,
            &crate::config::LanguagesConfig::default(),
        )
    }

    #[test]
    fn preview_line_limits_pass_an_at_limit_diff() -> Result<(), String> {
        // An at-limit diff with every guard evaluated: no refusal, so the
        // dispatch-level check stays silent on ordinary diffs.
        let files = vec![changed_line_file("pkg/mod.py", 1, 1)];
        enforce_changed_preview_line_limits(
            &[LanguageId::Rust, LanguageId::Python],
            &files,
            &crate::config::LanguagesConfig::default(),
        )
    }

    #[test]
    fn generated_bulk_does_not_refuse_a_small_admitted_python_diff() -> Result<(), String> {
        // Devin review (PR #10803): 2,001 generated lines + 1 admitted line
        // must pass — the adapter would probe only the admitted line.
        let root = temp_root("py-guard-generated")?;
        write(
            root.join("pkg/mod.py").as_path(),
            "def f() -> int: return 1\n",
        )?;
        let mut diff = oversized_preview_diff("pkg/generated_models.py", "def", 2_001);
        diff.push_str(
            "diff --git a/pkg/mod.py b/pkg/mod.py\n--- a/pkg/mod.py\n+++ b/pkg/mod.py\n@@ -1,1 +1,1 @@\n-def f() -> int: return 0\n+def f() -> int: return 1\n",
        );
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Python],
            &crate::config::RustLanguageConfig::default(),
            &diff,
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert_eq!(outcome.counts.changed_file_count, 2);
        Ok(())
    }

    #[test]
    fn generated_bulk_does_not_refuse_a_small_admitted_typescript_diff() -> Result<(), String> {
        // Same admission rule for the TS/JS family: 2,001 generated lines +
        // 1 admitted line pass.
        let root = temp_root("ts-guard-generated")?;
        write(
            root.join("web/app.ts").as_path(),
            "export const admitted = 1;\n",
        )?;
        let mut diff = oversized_preview_diff("web/app.generated.ts", "const", 2_001);
        diff.push_str(
            "diff --git a/web/app.ts b/web/app.ts\n--- a/web/app.ts\n+++ b/web/app.ts\n@@ -1,1 +1,1 @@\n-export const f = 0;\n+export const f = 1;\n",
        );
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::TypeScript],
            &crate::config::RustLanguageConfig::default(),
            &diff,
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert_eq!(outcome.counts.changed_file_count, 2);
        Ok(())
    }

    /// #13641: a diff whose `files` each stay under the changed-line guards
    /// but whose total exceeds them. Every file carries `lines_per_file`
    /// added lines built by `line`.
    fn multi_file_diff(files: &[&str], lines_per_file: usize, line: fn(usize) -> String) -> String {
        let mut diff = String::new();
        for path in files {
            diff.push_str(&format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,{lines_per_file} @@\n"
            ));
            for index in 0..lines_per_file {
                diff.push_str(&format!("+{}\n", line(index)));
            }
        }
        diff
    }

    /// The partition every #13641 degrade test expects from three 800-line
    /// files under the default budgets: the first file only (a second would
    /// cross the 1,000-line budget), the other two counted as uninspected.
    fn assert_degraded_to_first_of_three(
        result: &AnalysisResult,
        first: &str,
    ) -> Result<(), String> {
        let scope = result
            .partial_scope
            .as_ref()
            .ok_or("an over-guard diff must degrade into limited_partial_scope, not full scope")?;
        assert_eq!(scope.run_status, PartialDiffScope::RUN_STATUS);
        assert_eq!(scope.selected_files, vec![first.to_string()]);
        assert_eq!(scope.selected_changed_lines, 800);
        assert_eq!(scope.uninspected_files_lower_bound, 2);
        assert_eq!(scope.uninspected_changed_lines_lower_bound, 1_600);
        assert_eq!(scope.unselected_files.len(), 2);
        assert_eq!(
            scope.stop_reason,
            super::super::language::PartialDiffStopReason::LineBudget
        );
        let outcome = result
            .analysis_outcome
            .as_ref()
            .ok_or("outcome must be projected")?;
        assert!(!outcome.kind.is_complete(), "{:?}", outcome.kind);
        assert!(
            outcome.limitations.iter().any(|limitation| limitation.kind
                == AnalysisLimitationKind::DiffScopeOversized
                && limitation
                    .recovery
                    .detail
                    .contains("widen the analyzed partition")),
            "the partial scope must be disclosed as a limitation"
        );
        Ok(())
    }

    #[test]
    fn rust_diff_over_the_changed_line_guard_degrades_into_partial_scope() -> Result<(), String> {
        // 3 x 800 = 2,400 changed Rust lines exceed the 2,000-line guard,
        // which refused this diff before #13641. No single file exceeds it,
        // so the bounded partition analyzes the first file instead.
        let root = temp_root("rust-guard-degrade")?;
        let files = ["src/a.rs", "src/b.rs", "src/c.rs"];
        for path in files {
            write(root.join(path).as_path(), "pub fn seed() -> u32 { 0 }\n")?;
        }
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &multi_file_diff(&files, 800, |index| {
                format!("pub fn f_{index}(x: u32) -> bool {{ x > {index} }}")
            }),
        )?;
        assert_degraded_to_first_of_three(&result, "src/a.rs")
    }

    #[test]
    fn python_diff_over_the_changed_line_guard_degrades_into_partial_scope() -> Result<(), String> {
        // Python-only enablement: no Rust adapter selects a partition, so the
        // pipeline selects one through the same selector (#13641).
        let root = temp_root("py-guard-degrade")?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Python],
            &crate::config::RustLanguageConfig::default(),
            &multi_file_diff(&["pkg/a.py", "pkg/b.py", "pkg/c.py"], 800, |index| {
                format!("v_{index} = {index}")
            }),
        )?;
        assert_degraded_to_first_of_three(&result, "pkg/a.py")
    }

    #[test]
    fn typescript_diff_over_the_changed_line_guard_degrades_into_partial_scope()
    -> Result<(), String> {
        // Rust enabled alongside: the Rust adapter's partition governs the
        // preview guard, which now measures only the selected files.
        let root = temp_root("ts-guard-degrade")?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust, LanguageId::TypeScript],
            &crate::config::RustLanguageConfig::default(),
            &multi_file_diff(&["web/a.ts", "web/b.ts", "web/c.ts"], 800, |index| {
                format!("export const v_{index} = {index};")
            }),
        )?;
        assert_degraded_to_first_of_three(&result, "web/a.ts")
    }

    #[test]
    fn over_limit_python_file_sorting_first_is_left_out_of_a_partial_scope() -> Result<(), String> {
        // #13641: the over-limit `pkg/a.py` sorts first; it is left out and
        // the fitting `pkg/b.py` is still analyzed, instead of refusing.
        let root = temp_root("py-guard-over-limit-first")?;
        let mut diff = oversized_preview_diff("pkg/a.py", "x =", 2_100);
        diff.push_str(&multi_file_diff(&["pkg/b.py"], 10, |index| {
            format!("v_{index} = {index}")
        }));
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Python],
            &crate::config::RustLanguageConfig::default(),
            &diff,
        )?;
        let scope = result
            .partial_scope
            .as_ref()
            .ok_or("the run must be limited_partial_scope")?;
        assert_eq!(scope.selected_files, vec!["pkg/b.py".to_string()]);
        assert_eq!(
            over_limit_summary(scope),
            vec![("pkg/a.py", 2_100, DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV)]
        );
        assert_eq!(
            scope.stop_reason,
            super::super::language::PartialDiffStopReason::FileExceedsAnalysisLimit
        );
        Ok(())
    }

    /// `(path, changed lines, limit env)` of each over-limit file (#13641).
    fn over_limit_summary(scope: &PartialDiffScope) -> Vec<(&str, usize, &'static str)> {
        scope
            .over_limit_files
            .iter()
            .map(|file| (file.path.as_str(), file.changed_lines, file.limit_env))
            .collect()
    }

    #[test]
    fn lowered_python_limit_leaves_a_rust_only_diff_at_full_scope() -> Result<(), String> {
        // #14172: with Rust and Python enabled and the Python limit lowered
        // to 500, an 800-line Rust-only diff is within every limit that
        // applies to it. The Rust adapter's partition must not clamp it to
        // the Python limit, so the run stays at full scope.
        let root = temp_root("py-lowered-limit-rust-only")?;
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn seed() -> u32 { 0 }\n",
        )?;
        let diff = multi_file_diff(&["src/lib.rs"], 800, |index| {
            format!("pub fn f_{index}(x: u32) -> bool {{ x > {index} }}")
        });
        let result =
            with_forced_diff_limit_env(&[(DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "500")], || {
                run_pipeline_for_diff_text(
                    &sample_rust_diff_options(root.clone()),
                    &OraclePolicy::default(),
                    &[LanguageId::Rust, LanguageId::Python],
                    &crate::config::RustLanguageConfig::default(),
                    &diff,
                )
            })?;
        assert!(
            result.partial_scope.is_none(),
            "a Rust-only diff must not be partitioned by the Python limit: {:?}",
            result.partial_scope
        );
        Ok(())
    }

    #[test]
    fn lowered_python_limit_leaves_an_over_limit_py_out_beside_rust() -> Result<(), String> {
        // #13641 review: each file is judged against its own language limit.
        // With `RIPR_MAX_DIFF_CHANGED_PYTHON_LINES=500`, an 800-line `.py`
        // beside small Rust files is left out (it is within the Rust limit),
        // and the Rust files are analyzed. Python-only, the same rule holds.
        for (label, languages) in [
            ("with-rust", vec![LanguageId::Rust, LanguageId::Python]),
            ("python-only", vec![LanguageId::Python]),
        ] {
            let root = temp_root(&format!("py-lowered-limit-{label}"))?;
            write(
                root.join("src/lib.rs").as_path(),
                "pub fn seed() -> u32 { 0 }\n",
            )?;
            let mut diff = multi_file_diff(&["src/lib.rs"], 10, |index| {
                format!("pub fn f_{index}(x: u32) -> bool {{ x > {index} }}")
            });
            diff.push_str(&multi_file_diff(&["pkg/big.py"], 800, |index| {
                format!("v_{index} = {index}")
            }));
            diff.push_str(&multi_file_diff(&["pkg/small.py"], 10, |index| {
                format!("w_{index} = {index}")
            }));
            let result =
                with_forced_diff_limit_env(&[(DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV, "500")], || {
                    run_pipeline_for_diff_text(
                        &sample_rust_diff_options(root.clone()),
                        &OraclePolicy::default(),
                        &languages,
                        &crate::config::RustLanguageConfig::default(),
                        &diff,
                    )
                })
                .map_err(|error| format!("{label}: must degrade, not refuse: {error}"))?;
            let scope = result
                .partial_scope
                .as_ref()
                .ok_or_else(|| format!("{label}: the run must be limited_partial_scope"))?;
            assert_eq!(
                over_limit_summary(scope),
                vec![("pkg/big.py", 800, DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV)],
                "{label}"
            );
            assert!(
                scope.selected_files.contains(&"pkg/small.py".to_string()),
                "{label}: {:?}",
                scope.selected_files
            );
            assert_eq!(
                scope.selected_files.contains(&"src/lib.rs".to_string()),
                languages.contains(&LanguageId::Rust),
                "{label}: {:?}",
                scope.selected_files
            );
            // #13641 review: the advice keeps every selected file and adds
            // `pkg/big.py` (10-line `pkg/small.py`, plus the 10-line
            // `src/lib.rs` when Rust is enabled), not only its own 800 lines.
            let reach = if languages.contains(&LanguageId::Rust) {
                820
            } else {
                810
            };
            assert!(
                scope.widen_instruction().contains(&format!(
                    "RIPR_MAX_DIFF_CHANGED_PYTHON_LINES to at least {reach}"
                )),
                "{label}: {}",
                scope.widen_instruction()
            );
            if !languages.contains(&LanguageId::Rust) {
                // F5: the Rust not-selected child carries the partial label.
                let aggregate = captured_aggregate(&root)?;
                let rust = aggregate
                    .outcomes
                    .get("rust")
                    .ok_or("rust not-selected child missing")?;
                assert!(
                    rust.scope
                        .as_deref()
                        .is_some_and(|scope| scope.starts_with("partial:")),
                    "{:?}",
                    rust.scope
                );
            }
        }
        Ok(())
    }

    #[test]
    fn raised_typescript_limit_never_runs_over_limit_files_as_full_scope() -> Result<(), String> {
        // #13641 review (F2): two 2,100-line `.ts` files are each over the
        // Rust limit. Judged by a raised TS limit they fit, so the run is a
        // bounded partition; under the default TS limit nothing fits and the
        // run refuses. Neither combination may run as full scope.
        let diff = multi_file_diff(&["web/a.ts", "web/b.ts"], 2_100, |index| {
            format!("export const v_{index} = {index};")
        });
        let languages = [LanguageId::Rust, LanguageId::TypeScript];
        let root = temp_root("ts-raised-limit")?;
        let raised = with_forced_diff_limit_env(
            &[(DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV, "5000")],
            || {
                run_pipeline_for_diff_text(
                    &sample_rust_diff_options(root),
                    &OraclePolicy::default(),
                    &languages,
                    &crate::config::RustLanguageConfig::default(),
                    &diff,
                )
            },
        )?;
        let scope = raised
            .partial_scope
            .as_ref()
            .ok_or("a raised-limit over-budget diff must be partial, never full scope")?;
        assert_eq!(scope.selected_files, vec!["web/a.ts".to_string()]);
        assert!(scope.over_limit_files.is_empty());

        let root = temp_root("ts-default-limit")?;
        let refusal = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &languages,
            &crate::config::RustLanguageConfig::default(),
            &diff,
        )
        .err()
        .ok_or("every file over its limit must refuse, never run as full scope")?;
        assert!(is_diff_scope_oversized(&refusal), "{refusal}");
        assert!(
            refusal.contains(DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV),
            "{refusal}"
        );
        Ok(())
    }

    #[test]
    fn generated_python_bulk_beside_rust_proceeds_and_is_never_over_limit() -> Result<(), String> {
        // #13641 review (N1): with Rust and Python enabled, a 2,001-line
        // generated `.py` is no partition candidate — the Python adapter
        // never counts it — so the run proceeds instead of refusing, and the
        // file is never named over its limit.
        let root = temp_root("py-generated-beside-rust")?;
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn seed() -> u32 { 0 }\n",
        )?;
        let generated_only = oversized_preview_diff("pkg/generated_models.py", "def", 2_001);
        let mut with_admitted_bulk = generated_only.clone();
        with_admitted_bulk.push_str(&multi_file_diff(
            &["pkg/a.py", "pkg/b.py", "pkg/c.py"],
            800,
            |index| format!("v_{index} = {index}"),
        ));
        for (label, diff) in [
            ("generated-only", generated_only),
            ("with-admitted-bulk", with_admitted_bulk),
        ] {
            let result = run_pipeline_for_diff_text(
                &sample_rust_diff_options(root.clone()),
                &OraclePolicy::default(),
                &[LanguageId::Rust, LanguageId::Python],
                &crate::config::RustLanguageConfig::default(),
                &diff,
            )
            .map_err(|error| format!("{label}: must proceed, not refuse: {error}"))?;
            if let Some(scope) = result.partial_scope.as_ref() {
                assert!(scope.over_limit_files.is_empty(), "{label}: {scope:?}");
                assert!(
                    !scope
                        .unselected_files
                        .contains(&"pkg/generated_models.py".to_string()),
                    "{label}: {scope:?}"
                );
            }
            assert_eq!(
                result.partial_scope.is_some(),
                label == "with-admitted-bulk",
                "{label}"
            );
        }
        Ok(())
    }

    #[test]
    fn configured_python_exclusion_keeps_the_file_out_of_partial_selection() -> Result<(), String> {
        // #13641 review: partial selection must use the run's parsed
        // `[languages]` configuration, not the default. `schema_dump.py` is
        // admitted by default (2,100 lines, over the Python limit) but the
        // repository excludes it via `excluded_file_patterns`, so the Python
        // adapter never counts it and the partition must not name it over
        // its limit. Both selection sites: the Rust adapter (Rust enabled)
        // and the preview-only path (Python only, where the admitted bulk
        // trips the guard).
        let mut language_config = crate::config::LanguagesConfig::default();
        language_config.python.excluded_file_patterns = vec!["schema_dump.py".to_string()];
        let mut diff = oversized_preview_diff("pkg/schema_dump.py", "x =", 2_100);
        diff.push_str(&multi_file_diff(
            &["pkg/a.py", "pkg/b.py", "pkg/c.py"],
            800,
            |index| format!("v_{index} = {index}"),
        ));
        for (label, languages) in [
            ("with-rust", vec![LanguageId::Rust, LanguageId::Python]),
            ("python-only", vec![LanguageId::Python]),
        ] {
            let root = temp_root(&format!("py-configured-exclusion-{label}"))?;
            let result = run_pipeline_for_diff_text_with_language_config(
                &sample_rust_diff_options(root),
                &OraclePolicy::default(),
                &languages,
                &crate::config::RustLanguageConfig::default(),
                &language_config,
                DiffIntake {
                    perl_cache_dir: None,
                    scope: &DiffScopeFilter::default(),
                },
                &diff,
            )
            .map_err(|error| format!("{label}: must degrade, not refuse: {error}"))?;
            let scope = result
                .partial_scope
                .as_ref()
                .ok_or_else(|| format!("{label}: the admitted bulk must be partial"))?;
            assert_eq!(scope.selected_files, vec!["pkg/a.py"], "{label}");
            assert!(scope.over_limit_files.is_empty(), "{label}: {scope:?}");
            assert!(
                !scope
                    .unselected_files
                    .contains(&"pkg/schema_dump.py".to_string()),
                "{label}: {scope:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn javascript_diff_over_the_changed_line_guard_degrades_into_partial_scope()
    -> Result<(), String> {
        // #13641 review (N2): JavaScript-only enablement. `route` maps `.js`
        // to the TypeScript adapter's id; the selector must treat it as
        // enabled, or nothing is selected and the guard refuses.
        let root = temp_root("js-guard-degrade")?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::JavaScript],
            &crate::config::RustLanguageConfig::default(),
            &multi_file_diff(&["web/a.js", "web/b.js", "web/c.js"], 800, |index| {
                format!("export const v_{index} = {index};")
            }),
        )?;
        assert_degraded_to_first_of_three(&result, "web/a.js")
    }

    #[test]
    fn oversized_python_diff_is_refused_before_python_analysis() -> Result<(), String> {
        // #13641: one file alone over the guard means nothing fits — a
        // partition never splits a file — so it still refuses.
        let root = temp_root("py-guard-oversized")?;
        let refusal = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Python],
            &crate::config::RustLanguageConfig::default(),
            &oversized_preview_diff("pkg/mod.py", "def", 2_100),
        )
        .err()
        .ok_or("an oversized Python diff must be refused")?;
        assert!(is_diff_scope_oversized(&refusal), "{refusal}");
        // #13641: no file fits, so the explicit nothing-fits refusal names
        // the Python limit (the `--json` basis follows it).
        assert!(
            refusal.contains("2100 changed lines over the RIPR_MAX_DIFF_CHANGED_PYTHON_LINES"),
            "{refusal}"
        );
        assert!(
            refusal.contains(DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV),
            "{refusal}"
        );
        assert!(
            refusal.contains("--path <glob>") && refusal.contains("--exclude <glob>"),
            "{refusal}"
        );
        Ok(())
    }

    #[test]
    fn oversized_typescript_diff_is_refused_before_typescript_analysis() -> Result<(), String> {
        let root = temp_root("ts-guard-oversized")?;
        let refusal = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::TypeScript],
            &crate::config::RustLanguageConfig::default(),
            &oversized_preview_diff("web/app.ts", "const", 2_100),
        )
        .err()
        .ok_or("an oversized TypeScript diff must be refused")?;
        assert!(is_diff_scope_oversized(&refusal), "{refusal}");
        assert!(
            refusal.contains("2100 changed lines over the RIPR_MAX_DIFF_CHANGED_TYPESCRIPT_LINES"),
            "{refusal}"
        );
        assert!(
            refusal.contains(DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV),
            "{refusal}"
        );
        assert!(
            refusal.contains("--path <glob>") && refusal.contains("--exclude <glob>"),
            "{refusal}"
        );
        Ok(())
    }

    #[test]
    fn oversized_python_diff_passes_when_python_is_not_enabled() -> Result<(), String> {
        // The guard measures only enabled adapters' languages: with the
        // default Rust-only set a Python-heavy diff must not be refused by a
        // guard for an adapter that will never run.
        let root = temp_root("py-guard-disabled")?;
        write(
            root.join("src/lib.rs").as_path(),
            "pub fn f(x: i32) -> bool { x >= 1 }\n",
        )?;
        let result = run_pipeline_for_diff_text(
            &sample_rust_diff_options(root),
            &OraclePolicy::default(),
            &[LanguageId::Rust],
            &crate::config::RustLanguageConfig::default(),
            &oversized_preview_diff("pkg/mod.py", "def", 2_100),
        )?;
        let outcome = result
            .analysis_outcome
            .ok_or_else(|| "outcome must be projected".to_string())?;
        assert_eq!(outcome.counts.changed_file_count, 1);
        Ok(())
    }

    #[test]
    fn scope_binds_into_the_input_identity() -> Result<(), String> {
        let identity =
            |label: &str, include: &[&str], exclude: &[&str]| -> Result<String, String> {
                let result = run_scoped(label, include, exclude, SAMPLE_RUST_DIFF)?
                    .map_err(|error| format!("{label}: {error}"))?;
                result
                    .analysis_outcome
                    .and_then(|outcome| outcome.identity.input_identity)
                    .ok_or_else(|| format!("{label}: input identity missing"))
            };
        let unscoped = identity("identity-open", &[], &[])?;
        let scoped = identity("identity-scoped", &["src/lib.rs"], &[])?;
        let again = identity("identity-scoped-again", &["src/lib.rs"], &[])?;
        assert_ne!(unscoped, scoped);
        assert_eq!(scoped, again);
        Ok(())
    }
    #[test]
    fn a_conflict_in_a_scoped_out_file_does_not_make_the_kept_files_unsupported()
    -> Result<(), String> {
        let diff = "diff --git a/src/merge.rs b/src/merge.rs\n\
                    --- a/src/merge.rs\n\
                    +++ b/src/merge.rs\n\
                    @@ -1,5 +1,1 @@\n\
                    -<<<<<<< ours\n\
                    -a\n\
                    -=======\n\
                    -b\n\
                    ->>>>>>> theirs\n\
                    +a\n\
                    diff --git a/src/lib.rs b/src/lib.rs\n\
                    --- a/src/lib.rs\n\
                    +++ b/src/lib.rs\n\
                    @@ -1 +1 @@\n\
                    -pub fn f(x: i32) -> bool { x > 1 }\n\
                    +pub fn f(x: i32) -> bool { x >= 1 }\n";
        let kind = |exclude: &[&str], label: &str| -> Result<AnalysisOutcomeKind, String> {
            run_scoped(label, &[], exclude, diff)?
                .map_err(|error| format!("{label}: {error}"))?
                .analysis_outcome
                .map(|outcome| outcome.kind)
                .ok_or_else(|| "outcome missing".to_string())
        };
        assert_eq!(
            kind(&[], "scope-conflict-open")?,
            AnalysisOutcomeKind::UnsupportedInput
        );
        assert_eq!(
            kind(&["src/merge.rs"], "scope-conflict-excluded")?,
            AnalysisOutcomeKind::CompleteWithFindings
        );
        Ok(())
    }

    #[test]
    fn a_long_pattern_list_is_bounded_in_the_limitation_instead_of_aborting() -> Result<(), String>
    {
        let many: Vec<String> = (0..40)
            .map(|index| format!("generated/dir{index}"))
            .collect();
        let exclude: Vec<&str> = many.iter().map(String::as_str).collect();
        let result = run_scoped("scope-long-list", &[], &exclude, SAMPLE_RUST_DIFF)?;
        // Every changed file survives these excludes, so the run is complete;
        // add a removed file to exercise the limitation text bound.
        result.map_err(|error| format!("unrelated excludes must not fail: {error}"))?;
        let mut with_removed = exclude.clone();
        with_removed.push("src/big.rs");
        let result = run_scoped(
            "scope-long-list-removed",
            &[],
            &with_removed,
            &scoped_oversized_diff(),
        )?
        .map_err(|error| format!("a long pattern list must not abort: {error}"))?;
        let outcome = result.analysis_outcome.ok_or("outcome missing")?;
        assert!(outcome.kind.is_complete(), "{:?}", outcome.kind);
        // The 41 patterns would exceed the bound unabridged; the limitation
        // text must stay inside the typed contract's limit.
        let scope_limitation = outcome
            .limitations
            .iter()
            .find(|limitation| limitation.kind == AnalysisLimitationKind::RequestedScopeExcluded)
            .ok_or("the out-of-scope scope note is missing")?;
        let bound = crate::analysis_outcome::MAX_ANALYSIS_LIMITATION_DETAIL_CHARS;
        let recovery = &scope_limitation.recovery.detail;
        assert!(recovery.chars().count() <= bound, "{recovery}");
        let bounded = scope_limitation
            .bounded_detail
            .as_deref()
            .unwrap_or_default();
        assert!(bounded.chars().count() <= bound, "{bounded}");
        assert!(
            format!("{recovery} {bounded}").contains("pattern(s) in total"),
            "{recovery} / {bounded}"
        );
        Ok(())
    }
}
