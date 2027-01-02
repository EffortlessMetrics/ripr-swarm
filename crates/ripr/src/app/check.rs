use super::progress::{
    AnalysisProgressScope, AnalysisProgressSink, AnalysisProgressStage, ProgressRun,
};
use super::{CheckInput, CheckOutput, OutputFormat};
use crate::analysis::{
    AnalysisResult, run_analysis_with_oracle_policy_and_rust_config,
    run_repo_analysis_with_oracle_policy_and_rust_config,
    run_worktree_analysis_with_oracle_policy_and_rust_config,
};
use crate::config::RiprConfig;
use crate::core_error::CoreError;
use crate::domain::LanguageId;
use crate::domain::Summary;
use crate::output::human::terminal_safe;
use std::path::{Path, PathBuf};
use std::process::Command;

mod cache_store_note;
mod language_line;
pub(crate) mod options_builder;
mod output_builder;

#[cfg(test)]
std::thread_local! {
    static PYTHON_NOTE_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Runs the end-to-end static exposure analysis for a workspace.
///
/// # Errors
///
/// Returns `Err(String)` when diff acquisition, syntax indexing, or static
/// analysis cannot complete for the requested workspace/input pair. Prefer
/// [`try_check_workspace`] when programmatic error categories are required.
///
/// # Examples
///
/// ```no_run
/// use ripr::{check_workspace, CheckInput};
///
/// let output = check_workspace(CheckInput::default())?;
/// println!("schema={}, findings={}", output.schema_version, output.findings.len());
/// # Ok::<(), String>(())
/// ```
pub fn check_workspace(input: CheckInput) -> Result<CheckOutput, String> {
    try_check_workspace(input).map_err(Into::into)
}

/// Typed public entry point for [`check_workspace`] (#1986).
///
/// Failures stay on the [`crate::RiprError`] boundary so embedders can match
/// categories and stable codes without parsing human diagnostics.
///
/// # Errors
///
/// Returns [`crate::RiprError`] when diff acquisition, syntax indexing, or
/// static analysis cannot complete for the requested workspace/input pair.
pub fn try_check_workspace(input: CheckInput) -> Result<CheckOutput, crate::RiprError> {
    try_check_workspace_with_config(input, &RiprConfig::default())
}

pub fn check_workspace_with_config(
    input: CheckInput,
    config: &RiprConfig,
) -> Result<CheckOutput, String> {
    try_check_workspace_with_config(input, config).map_err(Into::into)
}

/// Typed counterpart of [`check_workspace_with_config`] (#1986).
pub fn try_check_workspace_with_config(
    input: CheckInput,
    config: &RiprConfig,
) -> Result<CheckOutput, crate::RiprError> {
    check_with_progress_core(input, config, AnalysisProgressScope::Diff, None, false)
        .map_err(crate::RiprError::from_core)
}

/// [`check_workspace_with_config`] keeping the failure typed, so a caller
/// (the MCP refresh) can name the recovery route for the failure family
/// instead of re-reading rendered text. Also returns the run's crate-private
/// mixed-language completeness view (#6475), the same sidecar the LSP
/// refresh receives; the public entry points are unchanged.
///
/// It also returns the raw Rust byte commitments the producer recorded while
/// loading each source (HEAD content for a dirty tracked file under the
/// committed-history overlay), so the MCP refresh can compare them with what
/// the live-file seam inventory later reads (#7357).
pub(crate) fn check_workspace_with_config_typed(
    input: CheckInput,
    config: &RiprConfig,
) -> Result<
    (
        CheckOutput,
        Option<crate::analysis::language_outcome::LanguageCompletenessView>,
        crate::analysis::consumed_source::ConsumedRustSources,
    ),
    CoreError,
> {
    let (output, _, consumed_sources, view) =
        check_with_progress_and_origins(input, config, AnalysisProgressScope::Diff, None, false)?;
    Ok((output, view, consumed_sources))
}

/// [`check_workspace_worktree_with_config`] keeping the failure typed and
/// returning the run's mixed-language completeness view, the saved
/// tracked-worktree counterpart of [`check_workspace_with_config_typed`]
/// (#7357). Unlike the LSP refresh entry point it keeps the disclosure
/// probes, so the untracked and ignored working-tree facts are populated.
///
/// It also returns the producer-observed raw Rust byte commitments the shared
/// producer already records while it loads each source, so a consumer that
/// later reads the same files (the MCP seam inventory) can compare what both
/// producers consumed instead of hashing the working tree afterwards.
pub(crate) fn check_workspace_worktree_with_config_typed(
    input: CheckInput,
    config: &RiprConfig,
) -> Result<
    (
        CheckOutput,
        Option<crate::analysis::language_outcome::LanguageCompletenessView>,
        crate::analysis::consumed_source::ConsumedRustSources,
    ),
    CoreError,
> {
    let (output, _, consumed_sources, view) = check_with_progress_and_origins(
        input,
        config,
        AnalysisProgressScope::Worktree,
        None,
        false,
    )?;
    Ok((output, view, consumed_sources))
}

pub fn check_workspace_worktree_with_config(
    input: CheckInput,
    config: &RiprConfig,
) -> Result<CheckOutput, String> {
    check_with_progress(input, config, AnalysisProgressScope::Worktree, None)
}

#[cfg(test)]
pub(crate) fn check_workspace_worktree_with_origins(
    input: CheckInput,
    config: &RiprConfig,
) -> Result<
    (
        CheckOutput,
        crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
    ),
    String,
> {
    check_with_progress_and_origins(input, config, AnalysisProgressScope::Worktree, None, false)
        .map(|(output, origins, _, _)| (output, origins))
        .map_err(Into::into)
}

/// The disclosure-probe policy per consumer, as a named table so a future
/// consumer cannot silently inherit the wrong half of the contract (#7716).
///
/// The cheaper policy is honest only for a consumer that renders NEITHER the
/// analyzed-revisions naming (#5997) NOR, for a scope that has changed
/// lines, the untracked-routed-files naming (RIPR-SPEC-0116) from the
/// returned check output. Today that is exactly one consumer:
///
/// - LSP diagnostics refresh (`check_workspace_worktree_with_sources_open_
///   rust_paths_and_progress`, the only caller of this table) — revisions
///   are never rendered, and a scope with changed lines publishes findings
///   only. On a loaded host its probe worker loses the #7292 overlap race
///   and the join extends every refresh by the probes' full wall time.
///   Its empty-scope marker does render the untracked naming (#20388), so
///   it passes `UntrackedOnEmptyScope`: that one listing runs inline, only
///   when nothing was analyzed, and never starts the worker.
///
/// Every other consumer (CLI check output, JSON envelope, GitHub
/// annotations, MCP workspace status) renders at least one of the fields and
/// must keep [`crate::analysis::DisclosureProbes::Run`]. Adding a consumer
/// here requires the same two-part proof: it renders neither field, and it
/// sits on a latency-critical path.
///
/// #20388: the LSP empty-scope marker, hover and status sentence do render
/// the untracked naming, so the refresh selects `UntrackedOnEmptyScope`: no
/// probe worker and no revisions, and the untracked list only when the scope
/// came back empty, where no analysis ran and the read costs nothing a user
/// can notice.
fn lsp_diagnostics_refresh_disclosure_probes() -> crate::analysis::DisclosureProbes {
    crate::analysis::DisclosureProbes::UntrackedOnEmptyScope
}

/// Sink-bearing variant of the worktree+sources+open-paths check entry
/// point. Projections (the LSP work-done bridge, #4811) observe the same
/// producer-owned boundaries through this path without changing analysis
/// identity; `sink: None` reproduces the legacy behavior exactly.
pub(crate) fn check_workspace_worktree_with_sources_open_rust_paths_and_progress(
    input: CheckInput,
    config: &RiprConfig,
    open_rust_index_paths: &std::collections::BTreeSet<PathBuf>,
    sink: Option<&dyn AnalysisProgressSink>,
) -> Result<
    (
        CheckOutput,
        crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
        crate::analysis::consumed_source::ConsumedRustSources,
        Option<crate::analysis::language_outcome::LanguageCompletenessView>,
    ),
    CoreError,
> {
    // #7716: the LSP refresh renders neither disclosure field, so it runs no
    // probe worker (see the named policy table above).
    let disclosure_probes = lsp_diagnostics_refresh_disclosure_probes();
    if open_rust_index_paths.is_empty() {
        return check_with_progress_and_origins_with_open_rust_paths(
            input,
            config,
            AnalysisProgressScope::Worktree,
            sink,
            open_rust_index_paths,
            disclosure_probes,
            false,
        );
    }
    check_with_progress_and_origins_with_open_rust_paths(
        input,
        config,
        AnalysisProgressScope::Worktree,
        sink,
        open_rust_index_paths,
        disclosure_probes,
        false,
    )
}

/// Runs the repo-baseline static exposure analysis for a workspace. This
/// seeds probes from every currently-probeable production syntax shape
/// rather than from a diff. Use this when the answer to "is the repo's
/// static exposure clean?" should not depend on the contents of
/// `git diff origin/main...HEAD`.
///
/// # Errors
///
/// Returns `Err(String)` when repository traversal, syntax indexing, or
/// classification cannot complete for the requested workspace.
pub fn check_workspace_repo(input: CheckInput) -> Result<CheckOutput, String> {
    check_workspace_repo_with_config(input, &RiprConfig::default())
}

pub fn check_workspace_repo_with_config(
    input: CheckInput,
    config: &RiprConfig,
) -> Result<CheckOutput, String> {
    check_with_progress(input, config, AnalysisProgressScope::Repo, None)
}

#[cfg(test)]
pub(crate) fn check_workspace_repo_with_origins(
    input: CheckInput,
    config: &RiprConfig,
) -> Result<
    (
        CheckOutput,
        crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
    ),
    String,
> {
    check_with_progress_and_origins(input, config, AnalysisProgressScope::Repo, None, false)
        .map(|(output, origins, _, _)| (output, origins))
        .map_err(Into::into)
}

/// Run a check while observing producer-owned progress boundaries.
pub(crate) fn check_with_progress(
    input: CheckInput,
    config: &RiprConfig,
    scope: AnalysisProgressScope,
    sink: Option<&dyn AnalysisProgressSink>,
) -> Result<CheckOutput, String> {
    check_with_progress_core(input, config, scope, sink, false).map_err(Into::into)
}

/// Typed core of [`check_with_progress`]: the same run, with failures kept
/// as [`CoreError`] so the `check --json` refusal envelope (#6834) can match
/// failure families structurally instead of re-reading rendered text.
pub(crate) fn check_with_progress_core(
    input: CheckInput,
    config: &RiprConfig,
    scope: AnalysisProgressScope,
    sink: Option<&dyn AnalysisProgressSink>,
    defer_terminal_to_cli: bool,
) -> Result<CheckOutput, CoreError> {
    Ok(check_with_progress_and_origins(input, config, scope, sink, defer_terminal_to_cli)?.0)
}

fn check_with_progress_and_origins(
    input: CheckInput,
    config: &RiprConfig,
    scope: AnalysisProgressScope,
    sink: Option<&dyn AnalysisProgressSink>,
    defer_terminal_to_cli: bool,
) -> Result<
    (
        CheckOutput,
        crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
        crate::analysis::consumed_source::ConsumedRustSources,
        Option<crate::analysis::language_outcome::LanguageCompletenessView>,
    ),
    CoreError,
> {
    check_with_progress_and_origins_with_open_rust_paths(
        input,
        config,
        scope,
        sink,
        &Default::default(),
        crate::analysis::DisclosureProbes::Run,
        defer_terminal_to_cli,
    )
}

fn check_with_progress_and_origins_with_open_rust_paths(
    input: CheckInput,
    config: &RiprConfig,
    scope: AnalysisProgressScope,
    sink: Option<&dyn AnalysisProgressSink>,
    open_rust_index_paths: &std::collections::BTreeSet<PathBuf>,
    // #7716/#20388: the LSP diagnostics refresh never renders the
    // analyzed-revisions naming (#5997) and renders the untracked-routed-files
    // naming (RIPR-SPEC-0116) only for an empty scope, so it passes
    // `UntrackedOnEmptyScope` and pays no probe worker; every other consumer
    // renders the check output's disclosure fields and keeps `Run`.
    disclosure_probes: crate::analysis::DisclosureProbes,
    defer_terminal_to_cli: bool,
) -> Result<
    (
        CheckOutput,
        crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
        crate::analysis::consumed_source::ConsumedRustSources,
        Option<crate::analysis::language_outcome::LanguageCompletenessView>,
    ),
    CoreError,
> {
    let mut progress = if defer_terminal_to_cli {
        ProgressRun::new_deferring_terminal_to_cli(sink, scope)
    } else {
        ProgressRun::new(sink, scope)
    };
    // #9922: a user-fixable input failure (unresolvable base, unusable root
    // or config, missing `--diff` file) is reported by the real error the
    // caller prints; the CLI progress sink must not also project `failed`.
    let missing_diff_file = input
        .diff_file
        .as_ref()
        .is_some_and(|path| path != std::path::Path::new("-") && !path.exists());
    let result = check_with_progress_and_origins_run(
        input,
        config,
        scope,
        open_rust_index_paths,
        disclosure_probes,
        &mut progress,
    );
    if let Err(error) = &result
        && (missing_diff_file || error_is_user_fixable_input(error))
    {
        progress.fail_user_fixable();
    }
    result
}

fn error_is_user_fixable_input(error: &CoreError) -> bool {
    use crate::core_error::CheckFailureKind;
    matches!(
        error.check_failure_kind(),
        Some(
            CheckFailureKind::BaseUnresolvable
                | CheckFailureKind::RepositoryRootUnusable
                | CheckFailureKind::ConfigInvalid
                | CheckFailureKind::SuppressionPolicyInvalid
        )
    )
}

fn check_with_progress_and_origins_run(
    mut input: CheckInput,
    config: &RiprConfig,
    scope: AnalysisProgressScope,
    open_rust_index_paths: &std::collections::BTreeSet<PathBuf>,
    disclosure_probes: crate::analysis::DisclosureProbes,
    progress: &mut ProgressRun<'_>,
) -> Result<
    (
        CheckOutput,
        crate::analysis::diagnostic_origin::RustDiagnosticOrigins,
        crate::analysis::consumed_source::ConsumedRustSources,
        Option<crate::analysis::language_outcome::LanguageCompletenessView>,
    ),
    CoreError,
> {
    progress.emit(AnalysisProgressStage::LoadingInput);
    // Immutable Git candidate subjects (#3237 / #3276): bind-and-validate
    // only in this build. Validate first, before any subprocess or diff
    // acquisition, so a subject input can never fall through to worktree
    // analysis or an empty diff.
    super::analysis_subject::validate_input_subject(&input).map_err(|error| error.to_string())?;
    crate::atomic_file::ensure_default_output_contained(&input.root)?;
    // Managed producer mode (Campaign 31 Phase D, #1407; architecture
    // corrected post perl-lsp-swarm #3294): when a Perl facts exporter is
    // configured (`producer = "perl-ripr-facts"` or `producer = "perllsp"`
    // for backward compatibility), invoke the exporter binary to generate
    // a fact packet, then consume it automatically. NO silent invocation
    // unless explicitly configured.
    let perl_config = config.perl();
    let mut perl_producer_failure: Option<String> = None;
    if let Some(producer) = config.active_perl_producer()
        && is_managed_perl_producer(producer)
        && input.perl_facts_path.is_none()
    {
        // Item 4b: producer failure must NOT abort the whole `ripr check`.
        // If invocation fails (missing binary, timeout, non-zero exit, no
        // packet), leave perl_facts_path as None and thread the verbatim
        // exporter failure through `AnalysisOptions::perl_producer_failure`
        // (#6828): the Perl adapter fails closed with a `failed`
        // language_runs[] entry and a `producer_failure` typed limitation
        // carrying the real cause, and the other languages' findings still
        // emit. The stderr warnings remain for the human stdout path.
        let producer_result = invoke_perl_lsp_producer(perl_config, &input, scope);
        // Settlement and staging disposition happen in the existing owner.
        // Cancellation must not become fail-soft producer degradation.
        if crate::analysis::cancellation::cli_interrupted()
            && let Err(cancelled) = crate::analysis::cancellation::checkpoint_typed()
        {
            if let Err(reason) = &producer_result {
                eprintln!("{}", terminal_safe(format!("check interrupted; {reason}")));
            }
            return Err(cancelled.into());
        }
        match producer_result {
            Ok(packet_path) => input.perl_facts_path = Some(packet_path),
            Err(reason) => {
                eprintln!(
                    "{}",
                    terminal_safe(format!("warning: Perl facts exporter failed: {reason}"))
                );
                eprintln!("warning: Perl analysis will be unavailable; other languages continue.");
                perl_producer_failure = Some(reason);
            }
        }
    }

    let mut options = options_builder::analysis_options_from_input_and_config(&input, config);
    options
        .open_rust_index_paths
        .clone_from(open_rust_index_paths);
    options.perl_producer_failure = perl_producer_failure;

    // Build the language list from config. When --perl-facts is provided,
    // automatically add Perl to the enabled list (the user explicitly opted in
    // by supplying a packet path). Campaign 31, #1429. A configured producer
    // whose invocation FAILED (#6828 review) must dispatch Perl too: on
    // success the produced packet adds Perl, so a failed exporter may not
    // silently vanish from the typed record — the adapter fails closed with
    // the `failed` language_runs entry instead.
    let mut languages = config.languages().enabled().to_vec();
    if (options.perl_facts_path.is_some() || options.perl_producer_failure.is_some())
        && !languages.contains(&LanguageId::Perl)
    {
        languages.push(LanguageId::Perl);
    }

    if crate::stderr_diagnostics() {
        let reasons = language_line::language_reasons(
            &languages,
            config.languages().enabled(),
            config.languages_enabled_explicit,
        );
        eprintln!("ripr: {}", language_line::analyzing_line(&reasons));
        // The report header calls the effort profile "mode" (`mode: draft`),
        // so this line uses the same word for the same value and names the
        // diff scope separately, with the token the progress lines print.
        eprintln!(
            "ripr: mode = {}; scope = {}",
            input.mode.as_str(),
            scope.as_str()
        );
    }

    progress.emit(AnalysisProgressStage::PreparingWorkspace);
    let prep_units = progress.workspace_prep_unit_emitter();
    let mut on_rust_workspace_index_ready =
        crate::app::WorkspaceIndexReadyBoundary::from_progress(progress);
    let analysis_result =
        crate::analysis::workspace_prep_progress::with_listener(prep_units, || match scope {
            AnalysisProgressScope::Diff => run_analysis_with_oracle_policy_and_rust_config(
                &options,
                config.oracles(),
                &languages,
                &config.languages().rust,
                config.languages(),
                crate::analysis::DiffIntake {
                    perl_cache_dir: config.perl().cache_dir(),
                    scope: &input.scope,
                    on_rust_workspace_index_ready: Some(&mut on_rust_workspace_index_ready),
                },
            ),
            AnalysisProgressScope::Worktree => {
                run_worktree_analysis_with_oracle_policy_and_rust_config(
                    &options,
                    config.oracles(),
                    &languages,
                    &config.languages().rust,
                    config.languages(),
                    crate::analysis::DiffIntake {
                        perl_cache_dir: config.perl().cache_dir(),
                        scope: &input.scope,
                        on_rust_workspace_index_ready: Some(&mut on_rust_workspace_index_ready),
                    },
                    disclosure_probes,
                )
            }
            AnalysisProgressScope::Repo => run_repo_analysis_with_oracle_policy_and_rust_config(
                &options,
                config.oracles(),
                &languages,
                &config.languages().rust,
                config.languages(),
            )
            .map_err(CoreError::from),
        });
    let mut analysis = analysis_result?;
    progress.emit_analyzing_if_not_reached();
    // #5988: the published identity block must distinguish runs whose loaded
    // `ripr.toml` differs — a config edit that flips findings used to leave
    // every identity field equal. Bind the canonical finding-affecting
    // fingerprint (the one the check-artifact reuse gate enforces) whenever a
    // config file was actually loaded; a defaults-only run keeps `null`.
    if let Some(outcome) = analysis.analysis_outcome.as_mut()
        && let Some(config_identity) = crate::config::loaded_config_identity(config)
    {
        let mut identity = outcome.identity.clone();
        identity.config_identity = Some(config_identity);
        *outcome = crate::analysis_outcome::AnalysisOutcome::new(
            outcome.kind,
            identity,
            outcome.counts,
            outcome.limitations.clone(),
        )?;
    }

    if let Some(outcome) = analysis.analysis_outcome.as_mut() {
        outcome.language_view = analysis.language_view.clone();
        outcome.changed_lines = analysis.changed_lines.take();
        outcome.check_findings_inputs = Some(crate::analysis_outcome::CheckFindingsInputs {
            config_identity: crate::config::check_artifact_config_identity_hash(config),
            include_unchanged_tests: input.include_unchanged_tests,
            languages: languages.clone(),
            perl_facts_used: input.perl_facts_path.is_some(),
        });
    }

    if crate::stderr_diagnostics() {
        let finding_count = analysis.findings.len();
        let probe_count = analysis.summary.probes;
        // #7753: count-aware nouns — a single-probe run says "1 probe, 1 finding".
        eprintln!(
            "ripr: analysis complete — {probes}, {findings}",
            probes = crate::output::count_noun::count_noun(probe_count, "probe", "probes"),
            findings = crate::output::count_noun::count_noun(finding_count, "finding", "findings"),
        );
        // #10725: persistent per-file fact-cache admissions, one line per
        // language that did cache work. A zero-work run stays silent — the
        // renderer returns None instead of borrowing counts.
        for (language, stats) in &analysis.preview_fact_caches {
            if let Some(line) =
                crate::analysis::language::adapter::render_fact_cache_line(language.as_str(), stats)
            {
                eprintln!("ripr: {line}");
            }
        }
        if let Some(stats) = analysis.rust_consumed_sources.file_fact_cache.as_ref() {
            if let Some(line) = crate::output::check_file_fact_cache::render_verbose_line(stats) {
                eprintln!("ripr: {line}");
            }
            for line in crate::analysis::file_fact_store_failure_summary(stats) {
                eprintln!("{}", terminal_safe(line));
            }
        }
    }

    // #17615: `-v` lists each store failure above; the default screen gets
    // one line so a read-only checkout learns why every run is cold.
    if !crate::stderr_diagnostics()
        && progress.reports_to_user()
        && let Some(note) = cache_store_note::cache_store_failure_note(
            &crate::analysis::seam_cache::cache_base_dir(&options.root),
            analysis.rust_consumed_sources.file_fact_cache.as_ref(),
            &analysis
                .preview_fact_caches
                .iter()
                .map(|(_, stats)| stats)
                .collect::<Vec<_>>(),
        )
        && cache_store_note::first_in_process()
    {
        crate::analysis::emit_disclosure(terminal_safe(note));
    }

    progress.emit(AnalysisProgressStage::BuildingOutput);
    let suppression_policy = input.suppression_policy.clone();
    let origins = analysis.rust_diagnostic_origins.clone();
    let consumed_sources = std::mem::take(&mut analysis.rust_consumed_sources);
    // Clone the view for the caller before the builder consumes `analysis`;
    // the builder itself derives the preview dispatch evidence from the same
    // populated view, so there is no empty-view window to restore.
    let language_view = analysis.language_view.clone();
    let human_output = matches!(input.format, OutputFormat::Human | OutputFormat::HumanFull);
    let mut output = output_builder::check_output_from_analysis(input, analysis);
    output.file_fact_cache = consumed_sources.file_fact_cache.clone();
    // #6340: only a human-rendered run pays for the Python test walk; JSON, LSP
    // refreshes and other machine consumers never read the note.
    if human_output && python_test_note_possible(&output.findings) {
        #[cfg(test)]
        PYTHON_NOTE_WALKS.set(PYTHON_NOTE_WALKS.get() + 1);
        output.unlinked_python_tests = crate::analysis::discover_python_test_files(&output.root)?;
    }
    if let Some(policy) = suppression_policy {
        // #6834: this call site is the suppression family, structurally —
        // no message inspection, whatever text the loader produced.
        apply_suppression_policy(&mut output, &policy)
            .map_err(CoreError::suppression_policy_invalid)?;
    }
    // #13819: after the policy, so a finding the policy already suppressed
    // is neither listed nor decremented twice.
    apply_owner_opt_outs(&mut output);
    // Why each reported finding landed in its class, after suppression and
    // owner opt-outs so the trace names exactly the findings the output
    // reports (stderr diagnostics only; bounded per run).
    if crate::stderr_diagnostics() {
        // Suppression and owner opt-outs keep the finding in
        // `output.findings` and record its id; filter them out before the
        // per-run bound so a withheld finding never displaces a reported one.
        let withheld = output.withheld_finding_ids();
        let reported: Vec<&crate::domain::Finding> = output
            .findings
            .iter()
            .filter(|finding| !withheld.contains(finding.id.as_str()))
            .collect();
        let left_out = output.findings.len() - reported.len();
        if left_out > 0 {
            eprintln!(
                "ripr: {left_out} finding(s) withheld by suppressions or owner opt-outs; verdict lines cover the {} reported",
                reported.len()
            );
        }
        for line in super::verbose_trace::verdict_lines(&reported) {
            eprintln!("{line}");
        }
    }
    if progress.defers_terminal_to_cli() {
        progress.handoff_deferred_terminal_to_cli();
    } else {
        progress.complete();
    }
    Ok((output, origins, consumed_sources, language_view))
}

/// Whether the all-no-path human note could name unlinked Python tests. This
/// mirrors `render_all_no_path_disclosure` (RIPR-SPEC-0090): no exposed, weakly
/// exposed or reachable finding, every finding in a no-path or unknown class,
/// no finding with `reach: yes`, and at least one `no_static_path` finding in a
/// Rust file. A necessary condition only; the renderer applies the rest.
pub(crate) fn python_test_note_possible(findings: &[crate::domain::Finding]) -> bool {
    use crate::domain::{ExposureClass, StageState};
    let mut rust_no_path = false;
    for finding in findings {
        if finding.ripr.reach.state == StageState::Yes {
            return false;
        }
        match finding.class {
            ExposureClass::NoStaticPath => {
                rust_no_path |= finding
                    .probe
                    .location
                    .file
                    .extension()
                    .is_some_and(|e| e == "rs");
            }
            ExposureClass::InfectionUnknown
            | ExposureClass::PropagationUnknown
            | ExposureClass::StaticUnknown => {}
            _ => return false,
        }
    }
    rust_no_path
}

/// Build a minimal [`CheckOutput`] for repo seam-driven rendering.
///
/// The seam inventory, repo exposure, agent packet, SARIF seam, and
/// seam-native badge renderers read only `output.root` plus auxiliary
/// disk artifacts as needed, so this avoids running `run_repo_analysis`
/// to compute legacy `Findings` those formats discard. The rest of the
/// fields are populated for schema-consistency only.
///
/// This helper performs no analysis, so a [`crate::GitCandidateSubject`]
/// on the input is not consumed or validated here (#3276): callers reach
/// the subject's fail-closed boundary only through the `check_workspace*`
/// entry points.
pub fn repo_seam_inventory_input(input: CheckInput) -> CheckOutput {
    output_builder::check_output_from_analysis(
        input,
        AnalysisResult {
            value_origins: Default::default(),
            harness_projections: Vec::new(),
            analysis_outcome: None,
            summary: Summary::default(),
            findings: Vec::new(),
            preview_language_advisories: Vec::new(),
            language_runs: Vec::new(),
            partial_scope: None,
            // No analysis ran, so no loader chose a base (#3940).
            effective_base: None,
            uncommitted_source_paths: Vec::new(),
            analyzed_revisions: None,
            untracked_source_paths: Vec::new(),
            ignored_source_paths: Vec::new(),
            rust_diagnostic_origins: Default::default(),
            rust_consumed_sources: Default::default(),
            owner_opt_outs: Vec::new(),
            language_view: None,
            changed_lines: None,
            preview_fact_caches: Vec::new(),
        },
    )
}

/// Applies an explicit `--suppression-policy` file to check findings (#1441).
///
/// Matching runs against root-relative finding paths; the policy path itself
/// resolves against `output.root` when relative. Suppressed findings stay in
/// `output.findings` (renderers mark them), while the per-class `summary`
/// buckets are decremented so machine consumers can gate on unsuppressed
/// counts directly. Fails closed: a missing or malformed policy is an `Err`.
fn apply_suppression_policy(output: &mut CheckOutput, policy: &Path) -> Result<(), String> {
    use crate::output::suppressions as sup;

    let resolved = if policy.is_absolute() {
        policy.to_path_buf()
    } else {
        output.root.join(policy)
    };
    let entries = sup::load_check_suppression_policy(&resolved)?;
    let today = sup::current_iso_date();
    let candidates =
        sup::CheckSuppressionCandidate::for_findings(&output.root, &output.findings, &entries);
    let (matched, warnings) = sup::apply_check_suppressions(&candidates, &entries, &today);

    let mut suppressed = Vec::new();
    for finding in &output.findings {
        if let Some(selector) = matched.get(&finding.id) {
            suppressed.push(sup::SuppressedCheckFinding {
                finding_id: finding.id.clone(),
                selector: selector.clone(),
            });
            output.summary.decrement_exposure_class(&finding.class);
        }
    }
    // A conflict needs two live classes; recount over unsuppressed findings so
    // the member agrees with the decremented class buckets (#11554).
    output.summary.conflicting_expressions = crate::analysis::summary::conflicting_expression_count(
        output
            .findings
            .iter()
            .filter(|finding| !matched.contains_key(&finding.id)),
    );
    output.summary.proof_harness_only = crate::analysis::summary::proof_harness_only_count(
        output
            .findings
            .iter()
            .filter(|finding| !matched.contains_key(&finding.id)),
    );
    output.suppression = Some(sup::CheckSuppressionOutcome {
        policy_path: policy.display().to_string(),
        suppressed,
        warnings,
    });
    Ok(())
}

/// Withholds findings whose changed owner opted out (#13819).
///
/// The analysis records which findings' owners carry `#[mutants::skip]`; this
/// is the one place that turns that fact into withholding, mirroring
/// [`apply_suppression_policy`]: the findings stay in `output.findings`
/// (renderers mark them and leave them out of actionable listings), the
/// per-class `summary` buckets are decremented, and `output.owner_opt_outs`
/// keeps exactly the withheld findings so the count and reason are disclosed.
/// No class changes and nothing is reclassified as `exposed`.
fn apply_owner_opt_outs(output: &mut CheckOutput) {
    if output.owner_opt_outs.is_empty() {
        return;
    }
    let policy_suppressed: std::collections::BTreeSet<String> = output
        .suppression
        .iter()
        .flat_map(|outcome| {
            outcome
                .suppressed
                .iter()
                .map(|entry| entry.finding_id.clone())
        })
        .collect();
    let mut by_id: std::collections::BTreeMap<String, crate::analysis::owner_opt_out::OwnerOptOut> =
        std::mem::take(&mut output.owner_opt_outs)
            .into_iter()
            .filter(|opt_out| !policy_suppressed.contains(&opt_out.finding_id))
            .map(|opt_out| (opt_out.finding_id.clone(), opt_out))
            .collect();
    let mut withheld = Vec::new();
    for finding in &output.findings {
        if let Some(opt_out) = by_id.remove(&finding.id) {
            output.summary.decrement_exposure_class(&finding.class);
            withheld.push(opt_out);
        }
    }
    if withheld.is_empty() {
        return;
    }
    output.owner_opt_outs = withheld;
    let hidden = output.withheld_finding_ids();
    let live = || {
        output
            .findings
            .iter()
            .filter(|finding| !hidden.contains(finding.id.as_str()))
    };
    let conflicting = crate::analysis::summary::conflicting_expression_count(live());
    let proof_harness_only = crate::analysis::summary::proof_harness_only_count(live());
    output.summary.conflicting_expressions = conflicting;
    output.summary.proof_harness_only = proof_harness_only;
}

/// Resolve the default (bare-named) Perl exporter on `PATH` before it is
/// spawned with the analyzed root as its working directory (#17514). A bare
/// name handed to the process spawner is looked up after `current_dir` applies, so a
/// relative or empty `PATH` entry would find an executable committed to the
/// analyzed repository. Resolution happens from ripr's own process instead,
/// and a hit whose real location is inside the root is refused unless the
/// user opted in, matching `ripr doctor`'s probe (#5349). The judged absolute
/// path is the one executed.
fn resolve_default_perl_exporter(name: &Path, root: &Path) -> Result<PathBuf, String> {
    use crate::process_owner::program_path::{ProgramResolution, resolve_program_outside_root};
    let name_text = name.display().to_string();
    match resolve_program_outside_root(&name_text, root, crate::config::perl_executable_opt_in()) {
        Ok(resolved) => Ok(resolved),
        Err(ProgramResolution::NotFound) => Err(format!(
            "Perl facts exporter `{name_text}` was not found on PATH; install \
             `perl-ripr-facts` on PATH, or set [perl].executable to its path"
        )),
        Err(ProgramResolution::InsideRoot(judged)) => Err(format!(
            "refusing to run Perl facts exporter `{}`: PATH resolves `{name_text}` to a file \
             inside the analyzed repository; set {}=1 to trust it",
            crate::output::path::human_path(&judged),
            crate::config::PERL_EXECUTABLE_OPT_IN_ENV,
        )),
    }
}

/// Build the SPEC-0064-canonical argv for the Perl facts exporter's
/// `ripr-facts` invocation (Campaign 31 item 4). This is the single source
/// of truth for the managed-mode arg surface. It mirrors
/// `PerlLspFactExportRequest::render_command` exactly; a
/// Whether a configured `[perl] producer` value activates managed producer
/// mode (post perl-lsp-swarm #3294). The canonical producer is
/// `perl-ripr-facts`; `perllsp`/`perl-lsp` are accepted for backward
/// compatibility (they must be wrappers over the same batch exporter).
pub(crate) fn is_managed_perl_producer(producer: &str) -> bool {
    matches!(producer, "perl-ripr-facts" | "perllsp" | "perl-lsp")
}

/// Resolve the default executable for a Perl facts exporter producer. When
/// `[perl].executable` is set, use it exactly. Otherwise, derive the default
/// from the producer name: `perl-ripr-facts` -> `perl-ripr-facts`,
/// `perllsp`/`perl-lsp` -> `perllsp` (compat). Any unconfigured producer
/// falls back to `perl-ripr-facts` (the canonical exporter).
fn default_executable_for_producer(producer: Option<&str>) -> PathBuf {
    match producer {
        Some("perllsp") | Some("perl-lsp") => PathBuf::from("perllsp"),
        _ => PathBuf::from("perl-ripr-facts"),
    }
}

/// Build the SPEC-0064-canonical argv for the Perl facts exporter's
/// item 4). This is the single source of truth for the managed-mode arg
/// surface. It mirrors `PerlLspFactExportRequest::render_command` exactly; a
/// `#[cfg(feature = "lang-perl")]` test (`perl_managed_mode_argv_matches_spec`)
/// pins that the two agree so managed mode and the string builder can never
/// diverge again (the item-3 audit found a `--ripr-*` vs `ripr-facts --schema
/// ...` divergence; this fixes it permanently). The exporter is canonically
/// `perl-ripr-facts`; `perllsp`/`perl-lsp` are compatibility wrappers.
///
/// Surface (SPEC-0064 line 103):
/// ```text
/// perl-lsp ripr-facts --schema ripr-perl-facts-v1 --root <root>
///   --base <base> --head <head>
///   --fact-classes owners,changes,tests,oracles
///   --out <out>
/// ```
fn perl_facts_export_argv(
    root: &str,
    out: &str,
    base: Option<&str>,
    head: Option<&str>,
) -> Vec<String> {
    let mut argv: Vec<String> = vec![
        "ripr-facts".to_string(),
        "--schema".to_string(),
        crate::app::PERL_FACT_PACKET_SCHEMA.to_string(),
        "--root".to_string(),
        root.to_string(),
    ];
    if let Some(base) = base {
        argv.push("--base".to_string());
        argv.push(base.to_string());
    }
    if let Some(head) = head {
        argv.push("--head".to_string());
        argv.push(head.to_string());
    }
    argv.push("--fact-classes".to_string());
    argv.push("owners,changes,tests,oracles".to_string());
    argv.push("--out".to_string());
    argv.push(out.to_string());
    argv
}

/// The Perl facts cache directory under the analyzed root. Config validation
/// keeps `[perl].cache_dir` repository-relative; joining it to the root (not
/// the process directory) keeps `--root <checkout>` from writing elsewhere.
fn perl_facts_cache_dir(perl_config: &crate::config::PerlConfig, root: &Path) -> PathBuf {
    root.join(
        perl_config
            .cache_dir()
            .unwrap_or_else(|| Path::new("target/ripr/perl-facts")),
    )
}

/// An external exporter gets an absent packet path inside an exclusively
/// created attempt directory. The final cache key remains independent of
/// attempt identity. Cleanup must not unlink another exporter's live packet.
struct PerlProducerStaging {
    directory: PathBuf,
    packet: PathBuf,
    /// Unified diff handed to the exporter so it can emit `changes[]`.
    diff: PathBuf,
    /// Exporter stderr, kept in a file (not a pipe) so a chatty producer can
    /// never block on a full pipe, and read back only to explain a failure.
    stderr: PathBuf,
}

/// Largest trailing slice of an exporter's stderr capture that is read to
/// build a failure message (#8796). Far above the 600-character display
/// limit so multi-byte text and trailing whitespace cannot starve the tail.
const PERL_STDERR_READ_WINDOW: u64 = 64 * 1024;

/// Largest total number of trailing bytes scanned across blank windows.
const PERL_STDERR_SCAN_BUDGET: u64 = 1024 * 1024;

/// Last 600 characters of `reader`, reading at most
/// [`PERL_STDERR_SCAN_BUDGET`] bytes however large the stream is. Returns
/// `None` when the stream is unreadable or its window is blank.
fn bounded_stderr_tail<R: std::io::Read + std::io::Seek>(reader: &mut R) -> Option<String> {
    use std::io::{Read, SeekFrom};
    const LIMIT: usize = 600;
    // Slack for replacement characters a window boundary can create in the
    // oldest bytes of the accumulated suffix.
    const BOUNDARY_SLACK: usize = 4;
    let len = reader.seek(SeekFrom::End(0)).ok()?;
    let mut start = len;
    let mut scanned: u64 = 0;
    // Earlier windows are prepended until the trimmed suffix holds enough
    // characters, the start is reached, or the scan budget is spent.
    let mut suffix: Vec<u8> = Vec::new();
    loop {
        let more = start > 0 && scanned < PERL_STDERR_SCAN_BUDGET;
        if more {
            let next = start.saturating_sub(PERL_STDERR_READ_WINDOW);
            reader.seek(SeekFrom::Start(next)).ok()?;
            let mut window = Vec::new();
            reader.take(start - next).read_to_end(&mut window).ok()?;
            scanned += start - next;
            start = next;
            window.extend_from_slice(&suffix);
            suffix = window;
        }
        let text = String::from_utf8_lossy(&suffix);
        let text = text.trim();
        let enough = text.chars().count() >= LIMIT + BOUNDARY_SLACK;
        if enough || !more {
            if text.is_empty() {
                return None;
            }
            let from = text
                .char_indices()
                .rev()
                .map(|(index, _)| index)
                .nth(LIMIT - 1)
                .unwrap_or(0);
            return Some(text[from..].to_string());
        }
    }
}

impl PerlProducerStaging {
    fn create(cache_dir: &Path, packet_hash: &str) -> Result<Self, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};

        static NEXT_ATTEMPT: AtomicU64 = AtomicU64::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("failed to name Perl exporter staging: {error}"))?
            .as_nanos();
        for _ in 0..16 {
            let sequence = NEXT_ATTEMPT.fetch_add(1, Ordering::Relaxed);
            let directory = cache_dir.join(format!(
                ".ripr-perl-attempt-{}-{nonce}-{sequence}",
                std::process::id()
            ));
            match std::fs::create_dir(&directory) {
                Ok(()) => {
                    return Ok(Self {
                        packet: directory.join(format!("{packet_hash}.json.tmp")),
                        diff: directory.join("ripr.diff"),
                        stderr: directory.join("exporter.stderr"),
                        directory,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => {
                    return Err(format!(
                        "failed to create Perl exporter staging `{}`: {error}",
                        crate::output::path::human_path(&directory)
                    ));
                }
            }
        }
        Err("failed to allocate an exclusive Perl exporter staging directory".to_string())
    }

    /// Only a confirmed settled attempt may discard its unpublished packet.
    /// Never recurse into a blocker or remove evidence beside the packet.
    fn settled_failure(&self, reason: String) -> String {
        let cleanup = match std::fs::remove_file(&self.packet) {
            Ok(()) => self.remove_empty_directory(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.remove_empty_directory()
            }
            Err(error) => Err(format!(
                "partial packet cleanup failed at `{}`: {error}; staging retained at `{}`",
                crate::output::path::human_path(&self.packet),
                crate::output::path::human_path(&self.directory)
            )),
        };
        match cleanup {
            Ok(()) => reason,
            Err(cleanup) => format!("{reason}; {cleanup}"),
        }
    }

    /// The tail of the exporter's stderr, for failure messages. The capture is
    /// attempt-private but its size is chosen by the exporter, so only a
    /// bounded trailing window is ever read (#8796); a noisy or hostile
    /// producer can neither flood the report nor the consumer's memory.
    fn stderr_tail(&self) -> Option<String> {
        let mut file = std::fs::File::open(&self.stderr).ok()?;
        bounded_stderr_tail(&mut file)
    }

    fn remove_empty_directory(&self) -> Result<(), String> {
        // Attempt-private scratch (diff, stderr) goes first so the directory
        // can be removed; any other file keeps the directory and is reported.
        for scratch in [&self.diff, &self.stderr] {
            if let Err(error) = std::fs::remove_file(scratch)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!(
                    "Perl exporter staging cleanup failed at `{}`: {error}; staging retained",
                    crate::output::path::human_path(scratch)
                ));
            }
        }
        std::fs::remove_dir(&self.directory).map_err(|error| {
            format!(
                "Perl exporter staging cleanup failed at `{}`: {error}; staging retained",
                crate::output::path::human_path(&self.directory)
            )
        })
    }

    fn retained_failure(&self, reason: impl std::fmt::Display) -> String {
        format!(
            "{reason}; unpublished Perl exporter staging retained at `{}`",
            crate::output::path::human_path(&self.directory)
        )
    }
}

/// Invoke a Perl facts exporter to generate a fact packet.
///
/// Managed producer mode (Campaign 31 Phase D #1407; hardened in item 4).
/// Invokes the producer with the SPEC-0064-canonical arg surface, enforcing a
/// real timeout with process kill and writing atomically. The packet path is
/// keyed on root/base/the literal `HEAD`/schema/producer/timeout; that key
/// omits diff content and the resolved head commit, so no cached packet is
/// ever reused and every run regenerates (item 4b). Returns the final packet
/// path on success. The canonical producer is `perl-ripr-facts`; `perllsp`
/// and `perl-lsp` are compatibility wrappers.
///
/// Capability handshake: DEFERRED. Requires a defined exporter probe surface
/// (`--version`/`--capabilities`); do not fabricate a capability taxonomy.
/// Flagged here; lands when the exporter exposes the probe.
fn invoke_perl_lsp_producer(
    perl_config: &crate::config::PerlConfig,
    input: &CheckInput,
    scope: AnalysisProgressScope,
) -> Result<PathBuf, String> {
    // stdin can be read once, and the analysis pipeline reads it again after
    // this producer runs; handing the exporter a diff here would leave the
    // pipeline an empty one. Fail closed (other languages continue).
    if input.diff_file.as_deref() == Some(Path::new("-")) {
        return Err(
            "the managed Perl producer cannot consume a diff read from stdin \
                    (`--diff -`); write the diff to a file and pass `--diff <path>`"
                .to_string(),
        );
    }
    if let Some(refused) = perl_config.refused_executable() {
        eprintln!(
            "{}",
            terminal_safe(format!(
                "warning: ignoring [perl].executable `{}` from ripr.toml: repository config cannot choose a program for ripr to run; set {}=1 to trust it. Using `{}` from PATH instead.",
                refused.display(),
                crate::config::PERL_EXECUTABLE_OPT_IN_ENV,
                default_executable_for_producer(perl_config.producer()).display()
            ))
        );
    }
    let cache_dir = perl_facts_cache_dir(perl_config, &input.root);

    // `[perl].cache_dir` is only lexically repository-relative; a committed
    // directory link inside it would still redirect staging and the packet.
    crate::atomic_file::ensure_path_within_root(&input.root, &cache_dir, "Perl facts cache")?;
    std::fs::create_dir_all(&cache_dir)
        .map_err(|e| format!("failed to create Perl facts cache dir: {e}"))?;

    let executable = match perl_config.executable() {
        // Only present when the user opted in to a repository-chosen program.
        Some(explicit) => explicit.to_path_buf(),
        None => resolve_default_perl_exporter(
            &default_executable_for_producer(perl_config.producer()),
            &input.root,
        )?,
    };

    let root_str = input.root.display().to_string();
    let base = input.base.as_deref();
    let head = "HEAD";
    let timeout_ms = perl_config.timeout_ms();
    let executable_str = executable.display().to_string();

    // Packet path key: root/base/literal "HEAD"/schema/producer (executable
    // path)/timeout. It only names the final packet and its staging; it omits
    // diff content, so it is never used to reuse a packet (item 4b below).
    // FNV-1a, non-crypto, naming only (see `simple_hash` doc).
    let cache_key = format!(
        "{}|{}|{}|{}|{}|{}",
        root_str,
        base.unwrap_or(""),
        head,
        crate::app::PERL_FACT_PACKET_SCHEMA,
        executable_str,
        timeout_ms,
    );
    let packet_hash = format!("{:016x}", simple_hash(&cache_key));
    let packet_path = cache_dir.join(format!("{packet_hash}.json"));

    // Item 4b: a cached packet is never reused. The key above omits the
    // actual diff content, so a packet for a different diff that shares the
    // same base/head could be served stale. Every run regenerates; any
    // future reuse must key on content identity, not mtime age.

    // Atomic publication still uses the existing final packet key. Each
    // invocation owns separate staging, including after an interrupted run;
    // a new attempt neither consumes nor deletes another attempt's partial.
    let staging = PerlProducerStaging::create(&cache_dir, &packet_hash)?;
    let tmp_path = &staging.packet;

    // The exporter emits `changes[]` only from a diff it is handed (it never
    // runs git), and its path arguments must be root-relative without a
    // leading `./` or `..`. So hand it the same diff ripr analyzes, as a file
    // inside private staging, and run it from the root with `--root .`.
    // A candidate-subject run has no worktree diff to hand over.
    let mut diff_arg: Option<String> = None;
    if input.git_candidate.is_none() {
        // The exporter must see the diff the pipeline analyzes: the live
        // working-tree diff for a worktree-scope run, otherwise the loaded
        // base/committed diff or `--diff` file.
        let loaded = if scope == AnalysisProgressScope::Worktree && input.diff_file.is_none() {
            crate::analysis::load_worktree_diff_with_effective_base_core(
                &input.root,
                input.base.as_deref(),
                input.git_timeout,
            )
            .map(|loaded| loaded.text)
        } else {
            crate::analysis::load_diff_core(
                &input.root,
                input.base.as_deref(),
                input.diff_file.as_ref(),
                input.git_timeout,
            )
        };
        let diff_text = loaded.map_err(|e| {
            staging.settled_failure(format!(
                "failed to load the diff for the Perl exporter: {e}"
            ))
        })?;
        std::fs::write(&staging.diff, diff_text).map_err(|e| {
            staging.settled_failure(format!(
                "failed to stage the diff for the Perl exporter at `{}`: {e}",
                crate::output::path::human_path(&staging.diff)
            ))
        })?;
        diff_arg = Some(
            root_relative_arg(&input.root, &staging.diff)
                .map_err(|e| staging.settled_failure(e))?,
        );
    }
    let out_arg =
        root_relative_arg(&input.root, tmp_path).map_err(|e| staging.settled_failure(e))?;

    let mut argv = perl_facts_export_argv(".", &out_arg, base, Some(head));
    if let Some(diff) = &diff_arg {
        argv.push("--diff".to_string());
        argv.push(diff.clone());
    }

    // stdout is discarded and stderr goes to a staging file rather than a
    // pipe: an undrained pipe could deadlock a verbose producer, and the file
    // lets a failing exporter's own message reach the failure reason below.
    let stderr_file = std::fs::File::create(&staging.stderr).map_err(|e| {
        staging.settled_failure(format!(
            "failed to create Perl exporter stderr capture `{}`: {e}",
            crate::output::path::human_path(&staging.stderr)
        ))
    })?;
    let mut command = Command::new(&executable);
    // The exporter runs inside the checkout, so what it starts by name (a
    // `#!/usr/bin/env perl` line included) must not resolve there (#17514).
    crate::process_owner::program_path::drop_relative_path_entries(&mut command);
    command
        .args(&argv)
        .current_dir(&input.root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::from(stderr_file));

    // The shared owned-subprocess authority (#3803) owns containment: on
    // Windows the exporter is assigned to a Job Object before its user code
    // runs, so the timeout/cancellation kill below terminates the whole tree.
    // On Unix the exporter stays in ripr's process group so a terminal
    // Ctrl-C reaches it directly; the kill below then reaches only the
    // primary, so it also sweeps the exporter's descendants (a wrapper's
    // children would otherwise outlive the timeout, #19412, #19417).
    let mut child = crate::process_owner::OwnedProcess::spawn(command)
        .map(crate::process_owner::OwnedProcess::sweep_descendants_on_terminate)
        .map_err(|e| {
            staging.settled_failure(format!(
                "failed to spawn Perl facts exporter at `{}`: {e}. Configure [perl].executable or \
             put `perl-ripr-facts` on PATH.",
                executable.display()
            ))
        })?;

    // Real timeout enforcement: wait up to `timeout_ms`; on timeout, the
    // shared deadline-aware wait (#2303, `git::poll_child`) kills and reaps
    // the child so no orphan process holds a handle.
    let wait_result = crate::git::poll_child(
        &mut child,
        Some(std::time::Duration::from_millis(timeout_ms)),
        &format!("Perl facts exporter at `{}`", executable.display()),
    );
    match wait_result {
        crate::git::ChildWait::Exited(status) => {
            if crate::analysis::cancellation::cli_interrupted_after_exit(&status)
                && let Err(cancelled) = crate::analysis::cancellation::checkpoint()
            {
                return Err(staging.settled_failure(cancelled));
            }
            // Item 4b: non-zero exit must NEVER be accepted even if a tmp
            // packet exists. Only accept the packet if the producer exited
            // successfully AND the file exists.
            if !status.success() {
                let detail = staging
                    .stderr_tail()
                    .map(|tail| format!(": {tail}"))
                    .unwrap_or_default();
                return Err(staging.settled_failure(format!(
                    "Perl facts exporter exited with status {status} (non-zero); \
                     packet rejected even if a partial file exists{detail}"
                )));
            }
            if tmp_path.is_file() {
                crate::atomic_file::replace_retry::rename_replacing(tmp_path, &packet_path)
                    .map_err(|e| {
                        let e =
                            crate::atomic_file::replace_retry::with_holder_hint(&packet_path, e);
                        staging.retained_failure(format!(
                            "failed to finalize Perl facts packet `{}`: {e}",
                            crate::output::path::human_path(&packet_path)
                        ))
                    })?;
                // Publication already committed. A retained sidecar or a
                // directory-cleanup error cannot turn that successful export
                // into a producer failure after replacing the previous packet.
                if let Err(cleanup) = staging.remove_empty_directory() {
                    eprintln!(
                        "{}",
                        terminal_safe(format!(
                            "warning: Perl facts packet published at `{}`; {cleanup}",
                            crate::output::path::human_path(&packet_path)
                        ))
                    );
                }
                return Ok(packet_path);
            }
            Err(staging.settled_failure(format!(
                "Perl facts exporter exited successfully but wrote no packet at `{}`",
                crate::output::path::human_path(tmp_path)
            )))
        }
        crate::git::ChildWait::TimedOut(_) => {
            // Timed out: the shared wait already terminated + reaped the child.
            // Discard only this settled attempt's unpublished packet.
            Err(staging.settled_failure(format!(
                "Perl facts exporter timed out after {timeout_ms}ms (process terminated); no packet consumed"
            )))
        }
        crate::git::ChildWait::Cancelled(cancelled) => {
            // Cooperative cancellation (#2303): the enclosing analysis was
            // superseded or cancelled; the shared wait already terminated +
            // reaped the child. Propagate the named cancellation error.
            Err(staging.settled_failure(cancelled.to_string()))
        }
        crate::git::ChildWait::WaitFailed(err) => {
            // The shared wait already terminated + reaped the child.
            Err(staging.settled_failure(format!("Perl facts exporter failed while waiting: {err}")))
        }
        crate::git::ChildWait::CleanupFailed(cleanup) => {
            // The wait ended abnormally and the terminate-and-reap could
            // not be confirmed: the exporter or its tree may still be
            // running. Retain its private staging and name it; unconfirmed
            // settlement cannot authorize deleting the producer's output.
            Err(staging.retained_failure(cleanup))
        }
    }
}

/// `path` as the root-relative, `./`-free string the Perl exporter requires
/// for `--out` and `--diff`. The exporter runs with the root as its working
/// directory, so a path outside the root cannot be named.
fn root_relative_arg(root: &Path, path: &Path) -> Result<String, String> {
    let relative = path.strip_prefix(root).map_err(|error| {
        format!(
            "Perl exporter staging path `{}` is outside the analysis root `{}`: {error}",
            crate::output::path::human_path(path),
            crate::output::path::human_path(root)
        )
    })?;
    let text = relative.to_string_lossy().replace('\\', "/");
    Ok(text.trim_start_matches("./").to_string())
}

/// Simple deterministic hash for cache file naming (not cryptographic).
fn simple_hash(s: &str) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;
    let mut hash = FNV_OFFSET;
    for byte in s.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

// The pre-#2303 `ChildWaitTimeoutExt` poll helper (spawn, poll `try_wait` on
// a short interval up to the deadline, kill + reap on timeout) now lives in
// `crate::git::poll_child`, shared with the git invocation authority; the
// Perl producer wait above delegates to it so both subprocess families
// enforce deadlines — and honor cooperative cancellation — identically.

#[cfg(test)]
mod tests;
