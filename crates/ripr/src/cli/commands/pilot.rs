use super::pilot_timings::PilotTimings;
use crate::analysis;
use crate::app::{self, CheckInput, Mode, OutputFormat};
use crate::cli::commands_numeric::{parse_positive_u64, parse_positive_usize};
use crate::cli::commands_options::{PilotOptions, PilotStdoutFormat};
use crate::cli::help;
use crate::cli::parse::{expect_path_value, expect_value, parse_mode, reconcile_root};
use crate::cli::progress::{CliProgressSink, ProgressPolicy};
use crate::cli::suggest::{unknown_argument, unknown_value};
use crate::config::{CheckInputExplicit, RiprConfig, apply_to_check_input, load_for_root};
use crate::core_error::CoreError;
use crate::output;
use crate::output::human::terminal_safe;
use crate::output::repo_exposure::RepoExposureLimit;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const DEFAULT_PILOT_TIMEOUT_MS: u64 = 30_000;

/// After the analysis budget fires, the worker gets this long to reach a
/// cancellation checkpoint before pilot writes the timeout partial summary.
const PILOT_CANCEL_GRACE: Duration = Duration::from_secs(5);

/// Poll interval while waiting on the analysis worker under a deadline.
const PILOT_DEADLINE_POLL: Duration = Duration::from_millis(250);

/// Budget for the auto-retry when the default timeout fires (#2424).
/// A cold fact cache on a multi-crate workspace can need ~155s; the
/// default 30s is too low for first-run. The retry budget is set high
/// enough to cover a cold cache on the ripr-swarm repo itself.
const PILOT_RETRY_TIMEOUT_MS: u64 = 240_000;

/// Write pilot's `repo-exposure.json`.
///
/// When pilot saw the same seam population `ripr check --format
/// repo-exposure-json` would, the snapshot carries the same producer-owned
/// `artifact` identity, so it can be the `--before` of `ripr agent verify`
/// that the first-PR workflow and the evidence records name (#3906). When the
/// pilot seam budget truncated the population, or pilot added the current
/// change's seams past the inventory seam limit (#6943), the snapshot is
/// written without that identity: a stamped snapshot of another population
/// would pass verify's comparability check against a `ripr check` after
/// snapshot and compare two different populations. Verify then refuses it
/// rather than misreporting.
/// Diff-bound generated-source selection also withholds identity whenever its
/// source/evidence inputs differ from ordinary repo exposure.
#[allow(
    clippy::too_many_arguments,
    reason = "the failed-evidence limitations travel beside the sibling disclosures this writer already takes; bundling them would hide which authority supplies each"
)]
fn write_pilot_repo_exposure_json(
    path: &Path,
    input: &CheckInput,
    classified: &[analysis::ClassifiedSeam],
    limit_info: Option<RepoExposureLimit<'_>>,
    generated_skip: Option<&output::repo_exposure::GeneratedRustSkip>,
    context: Option<&crate::agent::artifact::RepoExposureArtifactContext>,
    byte_bound: Option<&output::repo_exposure::RepoExposureByteBound>,
    evidence_limitations: &[crate::analysis_outcome::AnalysisLimitation],
) -> Result<(), String> {
    let ts_guidance = output::render::detect_ts_full_repo_guidance_pub(&input.root, classified);
    let python_guidance =
        output::render::detect_python_repo_exposure_guidance_pub(&input.root, classified);
    let write_failed = |err: String| format!("write {} failed: {err}", path.display());
    let Some(context) = context else {
        return write_pilot_file(
            path,
            output::repo_exposure::render_repo_exposure_json_bounded(
                classified,
                limit_info,
                ts_guidance.as_ref(),
                python_guidance.as_ref(),
                generated_skip,
                byte_bound,
                evidence_limitations,
            ),
        );
    };
    let mut render_error = None;
    output::file_write::write_with(path, |file| {
        let mut writer = std::io::BufWriter::new(file);
        if let Err(err) = output::repo_exposure::write_repo_exposure_json_with_context(
            classified,
            limit_info.map(RepoExposureLimit::info),
            ts_guidance.as_ref(),
            python_guidance.as_ref(),
            generated_skip,
            evidence_limitations,
            crate::analysis::owner_opt_out::RepoOwnerOptOuts::default(),
            context,
            &mut writer,
        ) {
            render_error = Some(err);
            return Err(std::io::Error::other("repo exposure rendering failed"));
        }
        std::io::Write::flush(&mut writer)
    })
    .map_err(|err| write_failed(render_error.take().unwrap_or_else(|| err.to_string())))
}

pub(in crate::cli) fn pilot(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_pilot_help();
        return Ok(());
    }

    let mut options = parse_pilot_options(args)?;
    // #8767: same implicit root `ripr check` uses; `--root .` opts out. The
    // default packet directory follows the resolved root.
    super::check::resolve_implicit_command_root(&mut options.root, options.root_explicit)?;
    if !options.root_explicit && !options.out_explicit {
        options.out_dir = default_pilot_out_dir(&options.root);
    }
    if !options.root.is_dir() {
        return Err(format!(
            "pilot root {} is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)",
            options.root.display()
        ));
    }

    // #9922: refuse a root with nothing to inspect before any output dir or
    // cache is created under it.
    if let Some(message) = pilot_root_without_workspace(&options.root) {
        return Err(message);
    }

    crate::atomic_file::ensure_default_output_contained(&options.root)?;
    let config = load_for_root(&options.root)?;
    // Refuse an invalid RIPR_PILOT_SEAM_BUDGET (#4529) before the analysis
    // it would bound, not after it.
    // The same guard bounds the built-in inventory cap by that budget (#10726).
    let _pilot_inventory_default = analysis::PilotInventoryDefault::enter()?;
    // Refuse an invalid RIPR_PILOT_REPO_EXPOSURE_BYTES (#12108) the same way.
    let repo_exposure_byte_budget = output::repo_exposure::pilot_repo_exposure_byte_budget()?;
    // RIPR_GIT_TIMEOUT bounds pilot's current-change git calls as it bounds
    // check's (#2613): seconds, `0` disables the deadline, and an invalid
    // value fails closed here rather than running with the default.
    let git_timeout = super::check::git_timeout_from_env(false, std::env::var("RIPR_GIT_TIMEOUT"))?
        .unwrap_or(Some(app::default_cli_git_timeout()));
    let mut input = CheckInput {
        root: options.root.clone(),
        mode: options.mode.clone(),
        ..CheckInput::default()
    };
    apply_to_check_input(&mut input, &config, options.explicit);

    let artifacts = pilot_artifacts(&options.out_dir);
    output::file_write::create_output_dir(&options.out_dir, "--out")?;

    // #5019: pilot's repo inventory is the same multi-minute walk `ripr
    // check` projects progress for, so route it through the shared
    // app-layer progress-bearing entry point instead of calling the
    // analyzer directly.
    //
    // When the default deadline fires and the user did not pass an explicit
    // --timeout-ms (#2424), the deadline extends on the same run instead of
    // cancelling it and starting over. A cold fact cache on a multi-crate
    // workspace can need minutes, and a cancelled first attempt leaves
    // nothing the restart can reuse, so restarting redid the first 30s of
    // work (serde cold: 75s with the restart, 44s without, identical
    // output).
    //
    // #5205: pilot ranks Rust seams only, so without Rust enabled it ranks
    // nothing. Determine that BEFORE the inventory (Codex P1): the walk
    // would analyze a disabled language for minutes, and on a large
    // workspace it can exhaust the deadline and return through the timeout
    // branch without ever emitting the exclusion. The bypassed report is
    // exactly what the post-inventory filter produced (empty classified,
    // no limit, no skips), so downstream artifacts are identical; only the
    // wasted walk is gone. Preview-language work is unaffected: it runs
    // its own checks below, outside the inventory.
    let rust_enabled = config
        .languages()
        .enabled()
        .contains(&crate::domain::LanguageId::Rust);
    let extension_ms = pilot_deadline_extension_ms(&options);
    let deadline_extended = std::cell::Cell::new(false);
    let progress = pilot_progress_sink(options.quiet, options.format == PilotStdoutFormat::Json);
    let analysis_started = Instant::now();
    let mut timings = PilotTimings::start();
    let analysis_result = if rust_enabled {
        run_pilot_inventory_with_deadline(
            progress.as_deref(),
            options.timeout_ms,
            extension_ms,
            || {
                deadline_extended.set(true);
                eprintln!(
                    "ripr: pilot still running after {}ms; extending the deadline by {}ms (a cold cache needs more time)...",
                    DEFAULT_PILOT_TIMEOUT_MS, PILOT_RETRY_TIMEOUT_MS
                );
            },
            {
                let input = input.clone();
                let cfg = config.clone();
                let sink = progress.as_ref().map(Arc::clone);
                move || {
                    // The loaded change selects both the generated-source view
                    // and later change-first ranking, inside the same deadline.
                    let load_started = Instant::now();
                    let change = load_pilot_current_change(&input, &cfg, git_timeout);
                    let load_ms = elapsed_ms(load_started);
                    let inventory_started = Instant::now();
                    // #10727: the inventory already reports its phases through
                    // the latency-phase owner; `-v` reads them instead of
                    // adding a second timer beside each one.
                    let run = || {
                        run_pilot_inventory(
                            &input.root,
                            &cfg,
                            &change.changed_files(),
                            sink.as_ref(),
                        )
                    };
                    let (report, phases) = if crate::is_verbose() {
                        analysis::resource_cost::record_latency_phases(run)
                    } else {
                        (run(), Vec::new())
                    };
                    let report = report?;
                    let inventory_ms = elapsed_ms(inventory_started);
                    Ok((
                        report,
                        change,
                        PilotStageTimes {
                            load_ms,
                            inventory_ms,
                            inventory_phases: phases,
                        },
                    ))
                }
            },
        )?
    } else {
        let load_started = Instant::now();
        let change = load_pilot_current_change(&input, &config, git_timeout);
        PilotAnalysisResult::Complete((
            analysis::ClassifiedSeamsReport {
                classified: Vec::new(),
                corpus_key: None,
                analyzed_production_files: Vec::new(),
                diff_bound_corpus: false,
                limit_info: None,
                skipped_generated: Vec::new(),
                naming_only_skips: Vec::new(),
                declined_rust_files: Vec::new(),
                evidence_limitations: Vec::new(),
            },
            change,
            PilotStageTimes {
                load_ms: elapsed_ms(load_started),
                inventory_ms: 0,
                inventory_phases: Vec::new(),
            },
        ))
    };
    // The timeout hint floors at the budget actually spent, so an
    // extended run does not suggest a smaller --timeout-ms than it used
    // (#5443). The printed retry also stays inside an interactive cap
    // instead of multiplying the spent budget by four (#7427).
    let spent_timeout_ms = options.timeout_ms.saturating_add(extension_ms.unwrap_or(0));
    let (complete_timeout_ms, complete_timeout_extension_ms) =
        pilot_complete_summary_timeout(options.timeout_ms, extension_ms, deadline_extended.get());
    let PilotAnalysisResult::Complete((report, current_change, stage_times)) = analysis_result
    else {
        // #7425: a timeout overwrites only the two summaries. Remove leftover
        // repo-exposure and seam-packet files from an earlier complete run so
        // the packet directory does not present them as this run's outputs.
        // Removal, not in-place stale markers: no schema change, and a
        // missing file cannot be read as current evidence.
        publish_timeout_packet(
            &artifacts,
            options.format,
            output::pilot::PilotSummaryContext {
                root: &input.root,
                mode: &input.mode,
                config_path: config.source_path(),
                max_seams: options.max_seams,
                timeout_ms: spent_timeout_ms,
                timeout_extension_ms: extension_ms.unwrap_or(0),
                artifacts: &artifacts,
                python_first_use: None,
                language_routes: None,
                current_change: None,
                scope_attribution: None,
                seam_limit: None,
                repo_exposure_byte_bound: None,
                inventory_evidence_limitations: &[],
            },
        )?;
        return Ok(());
    };

    // #5205: the inventory was bypassed above when Rust is disabled, so a
    // disabled run always arrives here with an empty report. Disclose only
    // when the exclusion changed the result meaning: Rust files exist but
    // were not analyzed.
    let PilotStageTimes {
        load_ms,
        inventory_ms,
        inventory_phases,
    } = stage_times;
    timings.record_ms(
        "load_change",
        load_ms,
        Some(current_change.changed_files().len()),
    );
    // Rust disabled bypasses the inventory, so there is no stage to report.
    if rust_enabled {
        timings.record_ms("inventory", inventory_ms, Some(report.classified.len()));
        timings.record_inventory_phases(&inventory_phases);
    }
    let rust_files = analysis::workspace_rust_files(&input.root);
    // An unreadable-only tree is still Rust source (#13624): it must not read
    // as "no Rust files". Its readable count is 0 and renders as unknown.
    let rust_excluded = (!rust_enabled && analysis::workspace_has_rust_source(&input.root))
        .then_some(rust_files.len());

    // Apply the pilot artifact seam budget.  The inventory may already have
    // been capped by the repo-exposure seam limit; we then further cap the
    // classified slice for the two pilot artifacts so they stay under a
    // manageable size. Preserve both cuts when each independently fires;
    // the inventory limit is the outer bound.
    let mut classified = report.classified;
    let corpus_key = report.corpus_key;
    let analyzed_production_files = report.analyzed_production_files;
    let diff_bound_corpus = report.diff_bound_corpus;
    let mut inventory_limit_info = report.limit_info;
    let declined_rust_files = report.declined_rust_files.clone();
    let inventory_evidence_limitations = report.evidence_limitations;
    let generated_skip = output::repo_exposure::GeneratedRustSkip::from_parts(
        report.skipped_generated,
        report.naming_only_skips,
        report.declined_rust_files,
    );
    // The current change is loaded before the budget cut so an actionable
    // changed seam past the cut is kept and can still rank change-first. A
    // changed seam pilot cannot recommend is not kept: it would displace an
    // actionable seam and leave nothing to recommend.
    // #6943: the inventory seam limit cuts before the change is known, so on
    // a large repo it can drop the very seams the developer changed. Classify
    // the change's own files in what is left of pilot's deadline and add its
    // cut seams; they count as analyzed. A failed or late classification
    // never fails pilot: the seam-limit caveat on the change stays.
    let change_started = Instant::now();
    let change_classification = classify_change_past_seam_limit(
        &input.root,
        &config,
        &current_change,
        inventory_limit_info.is_some(),
        spent_timeout_ms.saturating_sub(elapsed_ms(analysis_started)),
        !options.quiet,
    );
    let classify_ms = elapsed_ms(change_started);
    // #6944: name the changed files `ripr check` analyzes but the repo
    // inventory leaves out (build scripts, `xtask/`, roots outside `src`),
    // so a change there is not read as a change with no seams. It runs after
    // the change's own classification, so this explanation never spends the
    // deadline that ranks changed seams. Without Rust enabled neither
    // command analyzes these files, so there is nothing to name.
    let diff_only_started = Instant::now();
    let current_change = if rust_enabled {
        let diff_only = name_diff_only_files(
            &input.root,
            &config,
            &current_change,
            spent_timeout_ms.saturating_sub(elapsed_ms(analysis_started)),
        );
        current_change.with_diff_only_files(diff_only)
    } else {
        current_change
    };
    let diff_only_ms = elapsed_ms(diff_only_started);
    let folded = current_change.fold_classified_change(
        &mut classified,
        &mut inventory_limit_info,
        change_classification,
    );
    if let Some(error) = &folded.error {
        eprintln!(
            "{}",
            terminal_safe(format!(
                "ripr pilot: could not classify the current change past the seam limit ({error})"
            ))
        );
    }
    timings.record_ms("change_classification", classify_ms, Some(folded.added));
    if rust_enabled {
        timings.record_ms("diff_only_files", diff_only_ms, None);
    }
    // A snapshot holding seams `ripr check` never classifies is not the same
    // population as its after snapshot, so it is written without identity.
    let change_seams_added = folded.added > 0;
    // Source admission is independent of the inventory cap. Without a
    // supplement (or after a failed one), an absent changed source still
    // needs the shared disclosure; observing file presence does not clear
    // the failed supplement's classification caveat.
    let absent_file_limitations = if let Some(limitations) = folded.absent_file_limitations {
        Some(limitations)
    } else if rust_enabled {
        if current_change.changed_rust_files().is_empty() {
            None
        } else {
            Some(analysis::absent_changed_rust_file_limitations(
                &input.root,
                &config,
                &current_change.changed_files(),
            )?)
        }
    } else {
        None
    };
    let current_change = current_change
        .with_absent_file_limitations(absent_file_limitations)
        .with_evidence_limitations(folded.evidence_limitations)
        .with_seams_counted(&classified, folded.caveat_limit);
    // #15278: a changed spot the inventory reads as gripped may still hold a
    // gap `ripr check` reports for the changed lines. Check runs only when
    // such a spot exists, inside what is left of pilot's deadline.
    let check_reads_open = crate::app::task_first::count_gripped_seams_check_reads_open(
        &classified,
        |entry| current_change.touches(entry),
        || {
            check_findings_within_deadline(
                &input.root,
                &config,
                spent_timeout_ms.saturating_sub(elapsed_ms(analysis_started)),
            )
        },
    );
    let current_change = current_change.with_check_reads_open(check_reads_open);
    let budget_started = Instant::now();
    let mut pilot_budget_info = analysis::apply_pilot_seam_budget(&mut classified, |entry| {
        current_change.keeps_past_budget(entry)
    })?;
    // The pilot-scoped default inventory cap (#10726) is the pilot budget cut
    // earlier. Disclose it as the budget, naming `RIPR_PILOT_SEAM_BUDGET`, and
    // not as an inventory cut whose repair route would not lift the budget.
    // The total is the real inventory even when current-change seams folded in
    // past the cap made the budget fire too (its own total then counts the
    // capped inventory plus the folded seams). The population is also not what
    // `ripr check` analyzes, so the snapshot carries no comparable identity,
    // exactly as for a budget cut.
    if let Some(default_cut) =
        analysis::PilotInventoryDefault::as_budget_cut(inventory_limit_info.as_ref())
    {
        pilot_budget_info = Some(match pilot_budget_info {
            Some(budget) => analysis::SeamLimitInfo {
                total: default_cut.total,
                ..budget
            },
            None => default_cut,
        });
        inventory_limit_info = None;
    }
    timings.record("seam_budget", budget_started, Some(classified.len()));
    let pilot_budget_truncated = pilot_budget_info.is_some();
    // #12108: the seam budget bounds the seam count, not bytes. Cut the
    // `seams[]` entries of repo-exposure.json to the byte budget, disclosed in
    // the file and pilot-summary.json. Markdown, packets and the summary keep
    // the full classified population.
    // The cut keeps the current change first, then the pilot ranking (#12152),
    // so the ranked list is only built when a byte budget applies.
    let ranked_for_byte_bound = if repo_exposure_byte_budget.is_some() {
        output::pilot::top_actionable_seams(&classified, usize::MAX, Some(&current_change))
    } else {
        Vec::new()
    };
    let repo_exposure_byte_bound = output::repo_exposure::bound_repo_exposure_seams(
        &classified,
        repo_exposure_byte_budget,
        |entry| current_change.keeps_past_budget(entry),
        &ranked_for_byte_bound,
    );
    // The summary's disclosure counts from the outermost population: when
    // both caps fired, the pilot budget's total is the already-capped
    // inventory, which would hide the seams the inventory limit dropped.
    let summary_limit = match (&pilot_budget_info, &inventory_limit_info) {
        (Some(budget), Some(inventory)) => Some(analysis::SeamLimitInfo {
            analyzed: budget.analyzed,
            total: inventory.total,
            source: budget.source.clone(),
        }),
        (budget, inventory) => budget.clone().or_else(|| inventory.clone()),
    };
    let repo_exposure_limit = match (&pilot_budget_info, &inventory_limit_info, &summary_limit) {
        (Some(_), Some(inventory), Some(summary)) => {
            Some(RepoExposureLimit::Both(summary, inventory))
        }
        (Some(budget), None, _) => Some(RepoExposureLimit::PilotBudget(budget)),
        (None, Some(inventory), _) => Some(RepoExposureLimit::Inventory(inventory)),
        _ => None,
    };
    let (causal_projection, causal_projection_warning) =
        crate::app::causal_projection::CausalDeltaArtifact::load_optional(&input.root);
    if let Some(warning) = causal_projection_warning {
        eprintln!("{}", terminal_safe(format!("ripr pilot: {warning}")));
    }

    let scan_started = Instant::now();
    let python_first_use =
        collect_pilot_python_first_use(&input, &config, current_change.is_working_tree());
    // #3906 / #7665: pilot ranks Rust seams only. Name the languages it did
    // not rank so an empty ranking is never read as a clean result for them;
    // when an enabled supported language is present, the headline names its
    // `ripr check` route instead of "none".
    let language_routes = output::pilot::PilotLanguageRoutes::from_discovered(
        &input.root,
        !classified.is_empty(),
        config.languages().enabled(),
        config.source_text().is_none(),
        &analysis::workspace_preview_language_files(&input.root),
    )
    .with_unanalyzed(
        analysis::workspace_unanalyzed_source_languages(&input.root),
        !rust_files.is_empty(),
    )
    .with_rust_exclusion(rust_excluded)
    .with_declined_rust_files(declined_rust_files.clone());
    let language_routes = withhold_check_routes_without_work_tree(language_routes, &input.root);
    timings.record("language_scan", scan_started, None);
    let scope_attribution = detect_pilot_scope_attribution_limit(
        &input.root,
        &analyzed_production_files,
        &current_change,
        git_timeout,
    );
    let context = output::pilot::PilotSummaryContext {
        root: &input.root,
        mode: &input.mode,
        config_path: config.source_path(),
        max_seams: options.max_seams,
        timeout_ms: complete_timeout_ms,
        timeout_extension_ms: complete_timeout_extension_ms,
        artifacts: &artifacts,
        python_first_use: python_first_use.as_ref(),
        language_routes: Some(&language_routes),
        current_change: Some(&current_change),
        scope_attribution: scope_attribution.as_ref(),
        seam_limit: summary_limit.as_ref(),
        repo_exposure_byte_bound: repo_exposure_byte_bound.as_ref(),
        inventory_evidence_limitations: &inventory_evidence_limitations,
    };

    let ts_guidance = output::render::detect_ts_full_repo_guidance_pub(&input.root, &classified);
    let python_guidance =
        output::render::detect_python_repo_exposure_guidance_pub(&input.root, &classified);
    // The existing context is available only for the check-comparable full
    // population. Keep base None, matching pilot's printed after command.
    let snapshot_context = if pilot_budget_truncated
        || change_seams_added
        || diff_bound_corpus
        || repo_exposure_byte_bound.is_some()
    {
        None
    } else {
        Some(
            crate::agent::artifact::RepoExposureArtifactContext::for_repo_exposure(
                input.root.clone(),
                input.mode.as_str().to_string(),
                None,
                &config,
            )?
            .with_rust_inventory(corpus_key.as_ref(), &analyzed_production_files),
        )
    };
    let write_started = Instant::now();
    write_pilot_repo_exposure_json(
        &artifacts.repo_exposure_json,
        &input,
        &classified,
        repo_exposure_limit,
        generated_skip.as_ref(),
        snapshot_context.as_ref(),
        repo_exposure_byte_bound.as_ref(),
        &inventory_evidence_limitations,
    )?;
    write_pilot_file(
        &artifacts.repo_exposure_md,
        output::repo_exposure::render_repo_exposure_md_with_limit(
            &classified,
            repo_exposure_limit,
            ts_guidance.as_ref(),
            python_guidance.as_ref(),
            generated_skip.as_ref(),
            &inventory_evidence_limitations,
        ),
    )?;
    let packet_bound = analysis::pilot_packet_budget()?
        .map(|(max, source)| output::agent_seam_packets::PacketBound { max, source });
    write_pilot_file(
        &artifacts.agent_seam_packets_json,
        output::agent_seam_packets::render_agent_seam_packets_json_for_root_with_limitations(
            &classified,
            repo_exposure_limit,
            causal_projection.as_ref(),
            &crate::agent::loop_commands::bound_root(&options.root.to_string_lossy()),
            &declined_rust_files,
            packet_bound,
            &inventory_evidence_limitations,
        ),
    )?;

    let summary_json = output::pilot::render_pilot_summary_json(&classified, context);
    // #16381: observe the before phase's own dirty-premise preflight (in
    // `ripr check`'s order) for both human surfaces, so a printed repair
    // start is preceded by the commit it needs, or withheld with check's
    // advisory where no commit can clear it. The renderer asks it once, and
    // only when a start will be printed.
    let (summary_md, terminal) =
        output::pilot::render_pilot_human_summaries_with_premise(&classified, context, true);
    write_pilot_file(&artifacts.pilot_summary_json, &summary_json)?;
    write_pilot_file(&artifacts.pilot_summary_md, summary_md)?;
    timings.record("write_artifacts", write_started, Some(classified.len()));
    // #10727: the sidecar is written last, so it cannot change any other
    // artifact. A run without `-v` drops a prior run's sidecar rather than
    // leave it standing as this run's timings.
    timings.finish();
    let timings_path = pilot_timings_path(&artifacts);
    if crate::is_verbose() {
        if let Err(error) = write_pilot_file(&timings_path, timings.render_json()) {
            // The atomic writer keeps the old file when a replace fails, so
            // drop it: a prior run's timings must not read as this run's.
            remove_timeout_packet_sibling(&timings_path)?;
            eprintln!("ripr pilot: timings sidecar not written: {error}");
        }
    } else {
        remove_timeout_packet_sibling(&timings_path)?;
    }

    print!("{}", pilot_stdout(options.format, &summary_json, &terminal));
    // #10727: stderr only, so stdout and the artifacts stay byte-identical.
    // Through the shadowed `eprintln!`, so a held-open TTY progress row is
    // finished before the table starts instead of being glued onto.
    if crate::is_verbose() {
        for line in timings.render().lines() {
            eprintln!("{line}");
        }
    }
    // #5019: producer `completed` was held until every artifact write and
    // the terminal render succeeded; commit it now. An earlier failure
    // already dropped the sink, which projected `failed` instead.
    if let Some(sink) = progress.as_ref() {
        sink.commit_success();
    }
    // #9858: the artifacts above live under Cargo-conventional `target/ripr`,
    // which Python/TypeScript ignore templates do not cover. Doctor warns on
    // its own first run; say it here too so a pilot-first session hears it
    // before `git add .` can commit ripr's own reports.
    if !options.quiet
        && let Some(note) = artifact_root_ignore_note(&options.root, &options.out_dir)
    {
        eprintln!("{}", terminal_safe(note));
    }
    Ok(())
}

/// The one-line first-run stderr note naming the artifact root pilot just
/// wrote and the `.gitignore` entry that covers it (#9858). `None` for Cargo
/// projects (the `target/` convention applies), an explicit `--out` outside
/// the selected root's `target/ripr`, covered ignore rules, or a probe that
/// cannot establish coverage — the note must never claim a fact ripr did
/// not check.
fn artifact_root_ignore_note(root: &Path, out_dir: &Path) -> Option<String> {
    if root.join("Cargo.toml").is_file() {
        return None;
    }
    let artifact_root = Path::new("target").join("ripr");
    // Anchor the check in the selected root's coordinate system (#9858
    // review follow-up): with a non-dot `--root`, a bare relative out_dir
    // resolves against the process cwd, not the repository, so accepting it
    // could probe the root's ignore rules for artifacts the run wrote
    // elsewhere. The dot root keeps the historical bare form (cwd ==
    // root). `default_pilot_out_dir` anchors the default packet under the
    // root (#5324), so the stripped form covers every default run; an
    // explicit out_dir outside the root stays silent — custom output
    // outside the artifact root is the documented silence.
    let repo_relative_out: &Path = if root == Path::new(".") {
        out_dir
    } else {
        out_dir.strip_prefix(root).ok()?
    };
    // Lexically resolve `.`/`..` before the prefix decision (#9858 review
    // follow-up): `--out target/ripr/../reports` starts with the artifact
    // root component-wise yet lands outside it, and the note must not claim
    // an ignore fact about a directory the run did not write. A path that
    // climbs above the root cannot be anchored repository-relative, so it
    // stays silent like every other unestablishable case.
    let repo_relative_out = normalize_parent_components(repo_relative_out)?;
    if !repo_relative_out.starts_with(&artifact_root) {
        return None;
    }
    let uncovered = super::doctor::uncovered_artifact_roots(root, &[artifact_root])?;
    if uncovered.is_empty() {
        return None;
    }
    Some(format!(
        "ripr note: this run wrote artifacts under {}; that path is not covered by git \
         ignore rules — add `/target/ripr/` to .gitignore so a future `git add -A` does \
         not commit ripr's own reports.",
        uncovered.join(", ")
    ))
}

/// Lexically resolve `.` and `..` components in a repository-relative path
/// without touching the filesystem (the packet directory may not exist yet).
/// `None` when a `..` would climb above the root — the path cannot be
/// anchored repository-relative, so callers stay silent rather than guess.
fn normalize_parent_components(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return None;
                }
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    Some(normalized)
}

/// Classify the current change's Rust files on their own when the
/// inventory seam limit fired (#6943), under the `remaining_ms` left of
/// pilot's deadline. `None` when the limit did not fire or the change has no
/// Rust file; an error (including running out of time) when the change could
/// not be classified, which pilot reports without failing.
fn classify_change_past_seam_limit(
    root: &Path,
    config: &RiprConfig,
    change: &output::pilot::PilotCurrentChange,
    inventory_limited: bool,
    remaining_ms: u64,
    announce: bool,
) -> Option<Result<analysis::ClassifiedChangeReport, String>> {
    if !inventory_limited {
        return None;
    }
    let files = change.changed_rust_files();
    if files.is_empty() {
        return None;
    }
    if remaining_ms == 0 {
        return Some(Err("the inventory used pilot's whole deadline".to_string()));
    }
    if announce {
        eprintln!(
            "ripr: pilot hit the seam limit; classifying the current change's {} Rust file(s) on their own...",
            files.len()
        );
    }
    let (root, config, change) = (root.to_path_buf(), config.clone(), change.clone());
    let changed_paths = change.changed_files();
    Some(
        match run_pilot_analysis_with_timeout(
            remaining_ms,
            None,
            || {},
            move || {
                analysis::classify_seams_in_files_at_with_config(
                    &root,
                    &config,
                    &files,
                    &changed_paths,
                    &|seam| change.touches_seam(seam),
                )
            },
        ) {
            Ok(PilotAnalysisResult::Complete(classified)) => Ok(classified),
            Ok(PilotAnalysisResult::TimedOut) => {
                Err("it did not finish within pilot's deadline; raise `--timeout-ms`, or narrow the change".to_string())
            }
            Err(error) => Err(error),
        },
    )
}

/// The change's diff-only files (#6944), under the `remaining_ms` left of
/// pilot's deadline: the module-graph evidence behind them can read the
/// whole corpus. A late or failed lookup names nothing, so pilot keeps the
/// plain "no seam pilot analyzed" reason rather than naming a file it did
/// not establish. The miss is reported on stderr even under `--quiet`,
/// which silences progress, not failures.
fn name_diff_only_files(
    root: &Path,
    config: &RiprConfig,
    change: &output::pilot::PilotCurrentChange,
    remaining_ms: u64,
) -> Vec<(PathBuf, analysis::DiffOnlySource)> {
    if change.changed_rust_files().is_empty() {
        return Vec::new();
    }
    let files = change.changed_files();
    let missed = || {
        eprintln!(
            "ripr pilot: could not check the current change for build scripts or xtask files within its deadline"
        );
        Vec::new()
    };
    if remaining_ms == 0 {
        return missed();
    }
    let (root, config) = (root.to_path_buf(), config.clone());
    match run_pilot_analysis_with_timeout(
        remaining_ms,
        None,
        || {},
        move || Ok(analysis::diff_only_rust_files(&root, &config, &files)),
    ) {
        Ok(PilotAnalysisResult::Complete(named)) => named,
        Ok(PilotAnalysisResult::TimedOut) | Err(_) => missed(),
    }
}

/// The default `ripr check` findings for the #15278 follow-up, under the
/// `remaining_ms` left of pilot's deadline. A late or failed check yields
/// `None`, which pilot reports as unconfirmed rather than as agreement. The
/// miss is reported on stderr even under `--quiet`.
fn check_findings_within_deadline(
    root: &Path,
    config: &RiprConfig,
    remaining_ms: u64,
) -> Option<Vec<crate::domain::Finding>> {
    let missed = || {
        eprintln!(
            "ripr pilot: could not run `ripr check` on the current change within its deadline"
        );
        None
    };
    if remaining_ms == 0 {
        return missed();
    }
    let (root, config) = (root.to_path_buf(), config.clone());
    match run_pilot_analysis_with_timeout(
        remaining_ms,
        None,
        || {},
        move || crate::app::task_first::default_check_findings(&root, &config),
    ) {
        Ok(PilotAnalysisResult::Complete(findings)) => Some(findings),
        Ok(PilotAnalysisResult::TimedOut) | Err(_) => missed(),
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Build the stderr progress sink for one pilot analysis attempt (#5019).
///
/// `--quiet` opts out of the progress stream per the #2608 contract; the
/// one-shot timeout notice and command errors still reach stderr. The
/// sink is terminal-once, so a timed-out attempt (or its #2424 retry)
/// needs a fresh one from `pilot_progress_sink`.
fn pilot_progress_sink(quiet: bool, machine_format: bool) -> Option<Arc<CliProgressSink>> {
    if crate::cli::progress::progress_silenced(quiet, machine_format) {
        return None;
    }
    Some(Arc::new(CliProgressSink::for_stderr(
        std::io::stderr().is_terminal(),
        ProgressPolicy::STANDARD,
    )))
}

/// Run the main pilot analysis under its deadline, and close its progress
/// run when the deadline wins (#5444).
///
/// The controller owns the timed-out run's terminal. The detached worker
/// reaches its own `cancelled` only when it hits a cancellation checkpoint
/// inside `PILOT_CANCEL_GRACE`, so leaving the line to it made the same
/// timeout print it on some runs and not others. Exactly one
/// `cancelled [repo]` line now ends the run, and a worker that wakes later
/// cannot add to it.
fn run_pilot_inventory_with_deadline<T, F>(
    progress: Option<&CliProgressSink>,
    timeout_ms: u64,
    extension_ms: Option<u64>,
    on_extend: impl FnOnce(),
    runner: F,
) -> Result<PilotAnalysisResult<T>, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let result = run_pilot_analysis_with_timeout(timeout_ms, extension_ms, on_extend, runner)?;
    if matches!(result, PilotAnalysisResult::TimedOut)
        && let Some(sink) = progress
    {
        sink.abandon_with_scope(crate::app::AnalysisProgressScope::Repo);
    }
    Ok(result)
}

/// Run the pilot repo inventory through the shared app-layer
/// progress-bearing entry point (#5019): the same producer-owned
/// `loading_input`/`analyzing`/`building_output`/`completed` boundaries
/// `ripr check` projects, at repo scope, so a cold multi-minute first
/// run shows bounded stage lines and throttled heartbeats instead of
/// minutes of silence. Stage identity stays producer-owned; pilot adds
/// no stage vocabulary of its own.
/// What the analysis worker measured for the `-v` stage table (#10727).
struct PilotStageTimes {
    load_ms: u64,
    inventory_ms: u64,
    /// The inventory's own phases; empty unless `-v` asked for them.
    inventory_phases: Vec<analysis::resource_cost::RecordedLatencyPhase>,
}

fn run_pilot_inventory(
    root: &Path,
    config: &RiprConfig,
    changed_paths: &[PathBuf],
    sink: Option<&Arc<CliProgressSink>>,
) -> Result<analysis::ClassifiedSeamsReport, String> {
    app::repo_inventory_with_progress(
        sink.map(|sink| &**sink as &dyn crate::app::AnalysisProgressSink),
        || analysis::inventory_pilot_seams_report_at_with_config(root, config, changed_paths),
        Ok,
    )
}

/// The current change: the base (resolved as `ripr check` resolves it,
/// RIPR-SPEC-0084) against the live working tree when it has uncommitted
/// tracked changes, else `<base>...HEAD`. Plain `ripr check` reads committed
/// history only, so a working-tree change is recorded as such and pilot's
/// printed `ripr check` command carries `--worktree` to analyze the same
/// diff. With no `--base` on a clean checkout of the comparison base, the
/// change is the last commit, as bare `ripr check` reads it (#16082). Keep
/// this the one place pilot picks its diff. Pilot ranks seams on
/// the changed lines first and says whether its top recommendation is part
/// of the change. A load failure (not a Git work tree, no resolvable default
/// base, a git error) never fails pilot: it is recorded as `unavailable` and
/// the ranking stays repo-wide.
fn load_pilot_current_change(
    input: &CheckInput,
    config: &RiprConfig,
    git_timeout: Option<std::time::Duration>,
) -> output::pilot::PilotCurrentChange {
    let mut from_working_tree = false;
    // Resolve the base first: a root with no resolvable base (outside a Git
    // work tree, say) is `unavailable` without running the working-tree
    // probe at all.
    let loaded = analysis::resolve_effective_base(&input.root, input.base.as_deref(), git_timeout)
        .map_err(|err| {
            current_change_unavailable_reason(&CoreError::from(err), "no default base resolved")
        })
        .and_then(|base| {
            // A failed probe is not a clean tree: loading `<base>...HEAD`
            // then would silently drop uncommitted edits from the change.
            from_working_tree =
                analysis::probe_working_tree_tracked_changes_within(&input.root, git_timeout)
                    .map_err(|err| {
                        current_change_unavailable_reason(
                            &CoreError::from(err),
                            "git status failed",
                        )
                    })?;
            if from_working_tree {
                analysis::load_worktree_diff_with_effective_base_core(
                    &input.root,
                    Some(&base),
                    git_timeout,
                )
            } else {
                analysis::load_diff_with_effective_base_core(
                    &input.root,
                    Some(&base),
                    None,
                    git_timeout,
                )
                .map(|mut loaded| {
                    // #16082: on a clean checkout of the comparison base, a
                    // bare `ripr check` analyzes the last commit; pilot's
                    // change and its printed check command follow it.
                    if input.base.is_none()
                        && let Some(text) = app::diff_source::last_commit_fallback_diff(
                            &input.root,
                            &loaded.text,
                            loaded.effective_base.as_deref(),
                            config,
                            git_timeout,
                        )
                    {
                        loaded.text = text;
                        loaded.effective_base =
                            Some(app::diff_source::LAST_COMMIT_BASE.to_string());
                    }
                    loaded
                })
            }
            .map_err(|err| current_change_unavailable_reason(&err, "git diff failed"))
        })
        .map(|loaded| (loaded.text, loaded.effective_base));
    output::pilot::PilotCurrentChange::from_diff_load(&input.root, loaded)
        .with_working_tree(from_working_tree)
}

/// `ripr check` refuses a root that is not a Git work tree (and a bare
/// repository, or any root when Git is missing), so pilot must not print it as the follow-up there (#15297).
/// Probed only when a route would otherwise print a check command.
fn withhold_check_routes_without_work_tree(
    routes: output::pilot::PilotLanguageRoutes,
    root: &std::path::Path,
) -> output::pilot::PilotLanguageRoutes {
    use output::doctor::WorkTreeProbe;
    use output::pilot::CheckBlocker;
    if !routes.routes.iter().any(|route| route.command.is_some()) {
        return routes;
    }
    match output::doctor::work_tree_probe(root) {
        Some(WorkTreeProbe::Outside) => routes.with_check_blocker(root, CheckBlocker::NotWorkTree),
        Some(WorkTreeProbe::Bare) => routes.with_check_blocker(root, CheckBlocker::BareRepository),
        Some(WorkTreeProbe::GitMissing) => {
            routes.with_check_blocker(root, CheckBlocker::GitMissing)
        }
        _ => routes,
    }
}

/// A few fixed words for why the current change could not be loaded, shown
/// in pilot's scope line. Fixed phrases keep pilot artifacts deterministic;
/// the loader's full message (paths, git stderr) belongs to `ripr check`.
fn current_change_unavailable_reason(error: &CoreError, fallback: &'static str) -> &'static str {
    let message = error.to_string();
    if crate::git::is_git_not_found_on_path(&message) {
        "git is not on PATH"
    } else if error.is_git_invocation_timeout() {
        "git timed out"
    } else if message.contains("is not inside a Git work tree") {
        "not a Git work tree"
    } else {
        fallback
    }
}

/// Pilot's Python preview reads the same diff pilot's current change and the
/// printed `ripr check` command select. `from_working_tree` (uncommitted
/// tracked changes) must use the worktree entry; the committed-history entry
/// would see an empty diff and report zero findings (#10681).
fn collect_pilot_python_first_use(
    input: &CheckInput,
    config: &RiprConfig,
    from_working_tree: bool,
) -> Option<output::pilot::PilotPythonFirstUse> {
    if !config
        .languages()
        .enabled()
        .contains(&crate::domain::LanguageId::Python)
    {
        return None;
    }

    let mut check_input = input.clone();
    check_input.format = OutputFormat::Json;
    let result = if from_working_tree {
        app::check_workspace_worktree_with_config(check_input, config)
    } else {
        app::check_workspace_with_config(check_input, config)
    };
    Some(match result {
        Ok(output) => output::pilot::PilotPythonFirstUse::from_check_output(&output),
        Err(error) => output::pilot::PilotPythonFirstUse::analysis_unavailable(error),
    })
}

fn parse_pilot_options(args: &[String]) -> Result<PilotOptions, String> {
    let mut options = PilotOptions {
        root: PathBuf::from("."),
        root_explicit: false,
        out_dir: PathBuf::from(DEFAULT_PILOT_OUT_DIR),
        out_explicit: false,
        mode: Mode::Draft,
        explicit: CheckInputExplicit::default(),
        max_seams: 5,
        timeout_ms: DEFAULT_PILOT_TIMEOUT_MS,
        timeout_explicit: false,
        quiet: false,
        format: PilotStdoutFormat::Human,
    };
    let mut out_explicit = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                i += 1;
                let reconciled = reconcile_root(
                    &options.root,
                    options.root_explicit,
                    expect_value(args, i, "--root")?,
                    "pilot",
                )?;
                options.root = reconciled;
                options.root_explicit = true;
            }
            "--out" => {
                i += 1;
                options.out_dir = PathBuf::from(expect_path_value(args, i, "--out")?);
                out_explicit = true;
            }
            "--mode" => {
                i += 1;
                options.mode = parse_mode(expect_value(args, i, "--mode")?)?;
                options.explicit.mode = true;
            }
            "--max-seams" => {
                i += 1;
                options.max_seams =
                    parse_positive_usize(expect_value(args, i, "--max-seams")?, "--max-seams")?;
            }
            "--timeout-ms" => {
                i += 1;
                options.timeout_ms =
                    parse_positive_u64(expect_value(args, i, "--timeout-ms")?, "--timeout-ms")?;
                options.timeout_explicit = true;
            }
            "--quiet" => {
                options.quiet = true;
            }
            "--format" => {
                i += 1;
                options.format = parse_pilot_format(expect_value(args, i, "--format")?)?;
            }
            other => return Err(unknown_argument("pilot", other)),
        }
        i += 1;
    }
    options.out_explicit = out_explicit;
    if !out_explicit {
        options.out_dir = default_pilot_out_dir(&options.root);
    }
    Ok(options)
}

fn parse_pilot_format(value: &str) -> Result<PilotStdoutFormat, String> {
    const ACCEPTED: &[&str] = &["human", "json"];
    match value {
        "human" => Ok(PilotStdoutFormat::Human),
        "json" => Ok(PilotStdoutFormat::Json),
        other => Err(unknown_value("format", other, ACCEPTED)),
    }
}

/// Choose the stdout body for one finished pilot run (#7428).
///
/// `--format json` emits the same `pilot-summary.json` document already
/// written under `--out` and suppresses the human terminal. Packet files
/// and stderr progress are unchanged.
fn pilot_stdout<'a>(format: PilotStdoutFormat, json: &'a str, terminal: &'a str) -> &'a str {
    match format {
        PilotStdoutFormat::Human => terminal,
        PilotStdoutFormat::Json => json,
    }
}

/// Where pilot writes its packet when `--out` is not given, relative to the
/// working directory.
const DEFAULT_PILOT_OUT_DIR: &str = "target/ripr/pilot";

/// #9922: a root with no `Cargo.toml` and no source file in any language ripr
/// reads is not a workspace; `ripr pilot` there used to print "RIPR pilot
/// complete" with no recommendation and write `target/ripr/` into the folder.
/// Returns the refusal message, or `None` when the root has something to
/// inspect. #15297: a bare repository never holds source, because it has no
/// work tree, so its refusal names the repository and the route to a work
/// tree rather than another `--root`.
fn pilot_root_without_workspace(root: &Path) -> Option<String> {
    if !analysis::root_has_no_inspectable_workspace(root) {
        return None;
    }
    if matches!(
        output::doctor::work_tree_probe(root),
        Some(output::doctor::WorkTreeProbe::Bare)
    ) {
        return Some(format!(
            "pilot root {} is a bare Git repository with no work tree, so there is no source to inspect and nothing was written. {}, then run `ripr pilot --root <path>`",
            root.display(),
            crate::work_tree_route::bare_root_work_tree_route_or_plain(root)
        ));
    }
    Some(format!(
        "pilot root {} has no Cargo.toml and no source files to inspect; pass --root <dir> for the directory that contains your workspace (nothing was written)",
        root.display()
    ))
}

/// The default packet directory sits under `--root`, where the cache already
/// goes and where `ripr agent status --root` reads `pilot-summary.json`
/// (#5324). Anchoring it at the working directory wrote the packet beside
/// whatever repository the shell was in, overwriting that repository's own
/// packet. A `.` root keeps the bare relative path so printed commands are
/// unchanged; an explicit `--out` still resolves against the working
/// directory.
fn default_pilot_out_dir(root: &Path) -> PathBuf {
    if root == Path::new(".") {
        PathBuf::from(DEFAULT_PILOT_OUT_DIR)
    } else {
        root.join(DEFAULT_PILOT_OUT_DIR)
    }
}

/// The deadline extension applies only to the default budget. A typed
/// `--timeout-ms`, even one equal to the default, is a hard limit.
fn pilot_deadline_extension_ms(options: &PilotOptions) -> Option<u64> {
    (!options.timeout_explicit).then_some(PILOT_RETRY_TIMEOUT_MS)
}

/// Inspected timeout fields for a completed pilot summary (#5443).
fn pilot_complete_summary_timeout(
    base_timeout_ms: u64,
    extension_ms: Option<u64>,
    deadline_extended: bool,
) -> (u64, u64) {
    if deadline_extended {
        let extension = extension_ms.unwrap_or(0);
        (base_timeout_ms.saturating_add(extension), extension)
    } else {
        (base_timeout_ms, 0)
    }
}

enum PilotAnalysisResult<T> {
    Complete(T),
    TimedOut,
}

/// Run the pilot analysis on a worker thread under a deadline.
///
/// When `extension_ms` is set and the first deadline passes, `on_extend` runs
/// once and the same analysis keeps going for `extension_ms` more; work done
/// before the first deadline is never thrown away.
fn run_pilot_analysis_with_timeout<T, F>(
    timeout_ms: u64,
    extension_ms: Option<u64>,
    on_extend: impl FnOnce(),
    runner: F,
) -> Result<PilotAnalysisResult<T>, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let cancellation_token = crate::analysis::cancellation::AnalysisCancellationToken::new();
    let worker_token = cancellation_token.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = crate::analysis::cancellation::with_token(&worker_token, runner);
        let _ignored = tx.send(result);
    });

    let total_budget_ms = timeout_ms.saturating_add(extension_ms.unwrap_or(0));
    let started = Instant::now();
    let mut on_extend = Some(on_extend);
    loop {
        let elapsed = started.elapsed();
        // Announce the extension before the budget check: one wait that
        // overshoots both boundaries (a descheduled thread on a loaded host,
        // #16104) must still report that the run entered its extension.
        if extension_ms.is_some()
            && elapsed >= Duration::from_millis(timeout_ms)
            && let Some(callback) = on_extend.take()
        {
            callback();
        }
        let remaining = Duration::from_millis(total_budget_ms).saturating_sub(elapsed);
        if remaining.is_zero() {
            break;
        }
        let mut wait = remaining.min(PILOT_DEADLINE_POLL);
        if on_extend.is_some() {
            let until_extension = Duration::from_millis(timeout_ms).saturating_sub(elapsed);
            if !until_extension.is_zero() {
                wait = wait.min(until_extension);
            }
        }
        match rx.recv_timeout(wait) {
            Ok(result) => return result.map(PilotAnalysisResult::Complete),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(super::check_budget::worker_stopped_detail(
                    "ripr pilot",
                    "lower --max-seams or narrow the scope",
                ));
            }
        }
    }
    cancellation_token.cancel(crate::analysis::cancellation::AnalysisAbortKind::DeadlineExceeded);
    // #5019: give the worker a bounded window to reach a cancellation
    // checkpoint and finish. A worker stuck past the window cannot be
    // forced (it is a detached thread); the caller closes the progress
    // run itself (#5444), so its `cancelled` line does not depend on it.
    let _ignored = rx.recv_timeout(PILOT_CANCEL_GRACE);
    Ok(PilotAnalysisResult::TimedOut)
}

fn pilot_artifacts(out_dir: &Path) -> output::pilot::PilotArtifacts {
    output::pilot::PilotArtifacts {
        repo_exposure_json: out_dir.join("repo-exposure.json"),
        repo_exposure_md: out_dir.join("repo-exposure.md"),
        agent_seam_packets_json: out_dir.join("agent-seam-packets.json"),
        pilot_summary_json: out_dir.join("pilot-summary.json"),
        pilot_summary_md: out_dir.join("pilot-summary.md"),
    }
}

/// Pilot artifacts default under the analyzed repository, which may commit a
/// symlink at an artifact path; never write through it.
fn write_pilot_file(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), String> {
    output::file_write::write(path, contents.as_ref()).map_err(|err| {
        format!(
            "write output {} failed: {err}; check you can write to that path, then rerun",
            path.display()
        )
    })
}

/// Drop leftover complete-run siblings so a timeout packet cannot be read as
/// the previous run (#7425). Missing paths are a no-op; a directory at a
/// sibling path fails closed rather than leaving mixed evidence.
fn remove_unwritten_timeout_packet_siblings(
    artifacts: &output::pilot::PilotArtifacts,
) -> Result<(), String> {
    for path in artifacts.unwritten_timeout_siblings() {
        remove_timeout_packet_sibling(path)?;
    }
    Ok(())
}

fn remove_timeout_packet_sibling(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "inspect leftover timeout packet file {} failed: {error}; check permissions on that path, then rerun",
            path.display()
        )),
        Ok(metadata) if metadata.file_type().is_dir() => Err(format!(
            "leftover timeout packet path {} is a directory; refusing to leave it as if it were this run's output; remove that directory, then rerun",
            path.display()
        )),
        Ok(_) => std::fs::remove_file(path).map_err(|error| {
            format!(
                "remove leftover timeout packet file {} failed: {error}; check you can write to that path, then rerun",
                path.display()
            )
        }),
    }
}

/// `pilot-timings.json` beside the summary: the machine-readable twin of the
/// `-v` stage table (#10727).
fn pilot_timings_path(artifacts: &output::pilot::PilotArtifacts) -> PathBuf {
    artifacts
        .pilot_summary_json
        .with_file_name("pilot-timings.json")
}

/// Publish the timeout packet: remove the prior-run siblings this run will
/// not rewrite (#7425), then overwrite the two summaries with the partial
/// timeout result. Extracted verbatim from `pilot`'s timeout branch so the
/// packet contract is testable deterministically, without racing a real
/// process deadline.
fn publish_timeout_packet(
    artifacts: &output::pilot::PilotArtifacts,
    format: PilotStdoutFormat,
    context: output::pilot::PilotSummaryContext<'_>,
) -> Result<(), String> {
    remove_unwritten_timeout_packet_siblings(artifacts)?;
    remove_timeout_packet_sibling(&pilot_timings_path(artifacts))?;
    let summary_json = output::pilot::render_pilot_timeout_summary_json(context);
    write_pilot_file(&artifacts.pilot_summary_json, &summary_json)?;
    write_pilot_file(
        &artifacts.pilot_summary_md,
        output::pilot::render_pilot_timeout_summary_md(context),
    )?;
    // #9368 item 2: a timeout partial run exits 0 deliberately (pinned by
    // the cli-smoke contract), which reads as success to a CI pipeline
    // keying on exit codes. Disclose the contract on stderr at the moment it
    // happens — stdout stays byte-clean for `--format json` — and name the
    // packet field CI must gate on. This is contract disclosure, not
    // progress, so `--quiet` does not suppress it.
    eprintln!(
        "{}",
        output::human::terminal_safe(
            "ripr pilot: timed out; wrote a partial timeout packet and exited 0 deliberately. For CI: gate on pilot-summary.json top-level status (complete vs partial), not the exit code.".to_string()
        )
    );
    print!(
        "{}",
        pilot_stdout(
            format,
            &summary_json,
            &output::pilot::render_pilot_timeout_terminal(context),
        )
    );
    Ok(())
}

/// Detect the narrow-root attribution failure named in #16556. Git diff paths
/// are repository-relative while repo exposure compares root-relative files.
/// When an explicitly selected subdirectory (usually inside `src/`) maps a
/// changed production Rust file onto a root-relative path that Cargo/source
/// layout no longer recognizes, the seam inventory has not analyzed that
/// behavior. This never widens the root: it uses the verified Git top level
/// only to bind the coordinate comparison and to offer a corrected command.
fn detect_pilot_scope_attribution_limit(
    root: &Path,
    analyzed_production_files: &[PathBuf],
    current_change: &output::pilot::PilotCurrentChange,
    git_timeout: Option<Duration>,
) -> Option<output::pilot::PilotScopeAttributionLimit> {
    if !current_change.is_changed() {
        return None;
    }
    let timeout = git_timeout.unwrap_or(Duration::from_secs(5));
    let repository_root = crate::git::discovered_work_tree_toplevel(root, timeout)?;
    let selected_root = std::fs::canonicalize(root).ok()?;
    if selected_root == repository_root {
        return None;
    }
    let prefix = selected_root.strip_prefix(&repository_root).ok()?;
    let mut mapped_changes = Vec::new();
    for changed in current_change.changed_rust_files() {
        if changed.is_absolute() {
            continue;
        }
        // The diff loader normally carries paths already rebound to the
        // selected root (`lib.rs` when the root is `src/`). Prefer that
        // reading whenever the file exists there: a package can itself sit
        // in `src/`, so a leading `src` component is not proof of
        // repository coordinates. Only when no such file exists below the
        // selected root may the shared repository-relative form apply.
        let (repository_path, inner) =
            if analysis::is_regular_source_below_root(&selected_root, &changed) {
                (prefix.join(&changed), changed.clone())
            } else if let Ok(inner) = changed.strip_prefix(prefix) {
                (changed.clone(), inner.to_path_buf())
            } else {
                continue;
            };
        mapped_changes.push((repository_path, inner));
    }
    let context = analysis::context_for_files(
        &repository_root,
        mapped_changes
            .iter()
            .map(|(repository_path, _)| repository_path.as_path()),
    );
    let mut unattributed = Vec::new();
    for (repository_path, inner) in mapped_changes {
        if !analysis::seeds_diff_probes(&repository_path, &context)
            || inner.as_os_str().is_empty()
            || analyzed_production_files
                .iter()
                .any(|analyzed| analyzed == &inner)
        {
            continue;
        }
        let path = repository_path.to_string_lossy().replace('\\', "/");
        if !unattributed.contains(&path) {
            unattributed.push(path);
        }
    }
    if unattributed.is_empty() {
        return None;
    }
    unattributed.sort();
    Some(output::pilot::PilotScopeAttributionLimit {
        selected_root: root.to_path_buf(),
        executed_root: root.to_path_buf(),
        repository_root,
        unattributed_changed_files: unattributed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    struct CwdRestore(PathBuf);

    impl Drop for CwdRestore {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.0);
        }
    }

    fn enter_cwd(path: &std::path::Path) -> Result<CwdRestore, String> {
        let original = std::env::current_dir().map_err(|err| err.to_string())?;
        std::env::set_current_dir(path).map_err(|err| err.to_string())?;
        Ok(CwdRestore(original))
    }

    fn git(root: &std::path::Path, args: &[&str]) -> Result<(), String> {
        crate::git::run_git(root, args).map_err(|err| format!("git {args:?}: {err}"))?;
        Ok(())
    }

    fn commit_fixture(root: &std::path::Path, message: &str) -> Result<(), String> {
        git(root, &["add", "-A"])?;
        git(
            root,
            &[
                "-c",
                "user.email=a@b.c",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "-m",
                message,
            ],
        )
    }

    fn rust_subdir_scope_fixture(name: &str, clean: bool) -> Result<std::path::PathBuf, String> {
        let root = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let io = |error: std::io::Error| error.to_string();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).map_err(io)?;
        std::fs::create_dir_all(root.join("tests")).map_err(io)?;
        git(&root, &["init", "-q"])?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"scratch\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .map_err(io)?;
        if clean {
            std::fs::write(
                root.join("src/lib.rs"),
                "pub fn answer() -> u64 {\n    42\n}\n",
            )
            .map_err(io)?;
            std::fs::write(
                root.join("tests/discount.rs"),
                "use scratch::answer;\n\n#[test]\nfn exact_answer() {\n    assert_eq!(answer(), 42);\n}\n",
            )
            .map_err(io)?;
            commit_fixture(&root, "clean")?;
        } else {
            std::fs::write(
                root.join("src/lib.rs"),
                "pub fn discount(total: u64) -> u64 {\n    if total >= 20 {\n        total / 2\n    } else {\n        total\n    }\n}\n",
            )
            .map_err(io)?;
            std::fs::write(
                root.join("tests/discount.rs"),
                "use scratch::discount;\n\n#[test]\nfn below_boundary() {\n    assert_eq!(discount(10), 10);\n}\n",
            )
            .map_err(io)?;
            commit_fixture(&root, "initial")?;
            std::fs::write(
                root.join("src/lib.rs"),
                "pub fn discount(total: u64) -> u64 {\n    if total > 20 {\n        total / 2\n    } else {\n        total\n    }\n}\n",
            )
            .map_err(io)?;
            commit_fixture(&root, "change boundary")?;
        }
        Ok(root)
    }

    #[test]
    fn pilot_subdirectory_scope_honesty_covers_implicit_explicit_ranked_and_clean()
    -> Result<(), String> {
        let _cwd = crate::testing::cwd_lock::hold_cwd();
        let root = rust_subdir_scope_fixture("ripr-pilot-subdir-scope", false)?;
        let out = |name: &str| root.join(name).display().to_string();

        let original = enter_cwd(&root.join("src"))?;
        pilot(&args(&["--root", ".", "--out", &out("narrow-pilot")]))?;
        let narrow_json = std::fs::read_to_string(root.join("narrow-pilot/pilot-summary.json"))
            .map_err(|err| err.to_string())?;
        let narrow: serde_json::Value =
            serde_json::from_str(&narrow_json).map_err(|err| err.to_string())?;
        assert_eq!(narrow["status"], "complete");
        assert_eq!(narrow["analysis_completeness"]["status"], "incomplete");
        assert_eq!(
            narrow["analysis_completeness"]["reason"],
            "scope_package_attribution_failed"
        );
        assert_eq!(
            narrow["analysis_completeness"]["unattributed_changed_files"],
            serde_json::json!(["src/lib.rs"])
        );
        assert!(narrow["next"]["after_snapshot_command"].is_null());
        assert!(narrow["next"]["outcome_command"].is_null());
        let narrow_md = std::fs::read_to_string(root.join("narrow-pilot/pilot-summary.md"))
            .map_err(|err| err.to_string())?;
        assert!(narrow_md.contains("Analysis: incomplete"), "{narrow_md}");
        assert!(
            !narrow_md.contains("No gap was found, so there is no test to add"),
            "{narrow_md}"
        );

        pilot(&args(&["--out", &out("implicit-pilot")]))?;
        let implicit_json = std::fs::read_to_string(root.join("implicit-pilot/pilot-summary.json"))
            .map_err(|err| err.to_string())?;
        let implicit: serde_json::Value =
            serde_json::from_str(&implicit_json).map_err(|err| err.to_string())?;
        assert!(
            implicit["top_actionable_seams"]
                .as_array()
                .is_some_and(|seams| !seams.is_empty()),
            "{implicit_json}"
        );
        assert!(
            implicit.get("analysis_completeness").is_none(),
            "{implicit_json}"
        );
        drop(original);

        pilot(&args(&[
            "--root",
            &root.display().to_string(),
            "--out",
            &out("root-pilot"),
        ]))?;
        let correct_json = std::fs::read_to_string(root.join("root-pilot/pilot-summary.json"))
            .map_err(|err| err.to_string())?;
        let correct: serde_json::Value =
            serde_json::from_str(&correct_json).map_err(|err| err.to_string())?;
        assert!(
            correct["top_actionable_seams"]
                .as_array()
                .is_some_and(|seams| !seams.is_empty()),
            "{correct_json}"
        );
        assert!(
            correct.get("analysis_completeness").is_none(),
            "{correct_json}"
        );

        let clean = rust_subdir_scope_fixture("ripr-pilot-clean-root", true)?;
        let clean_out = clean.join("clean-pilot").display().to_string();
        pilot(&args(&[
            "--root",
            &clean.display().to_string(),
            "--out",
            &clean_out,
        ]))?;
        let clean_json = std::fs::read_to_string(clean.join("clean-pilot/pilot-summary.json"))
            .map_err(|err| err.to_string())?;
        let clean_summary: serde_json::Value =
            serde_json::from_str(&clean_json).map_err(|err| err.to_string())?;
        assert_eq!(clean_summary["status"], "complete");
        assert!(
            clean_summary.get("analysis_completeness").is_none(),
            "{clean_json}"
        );
        assert!(
            clean_summary["top_actionable_seams"]
                .as_array()
                .is_some_and(Vec::is_empty),
            "{clean_json}"
        );
        let _ = std::fs::remove_dir_all(&clean);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[cfg(feature = "lang-python")]
    const PRICING_GE: &str =
        "def discount(qty, price):\n    if qty >= 10:\n        return price * 0.1\n    return 0\n";
    #[cfg(feature = "lang-python")]
    const PRICING_GT: &str =
        "def discount(qty, price):\n    if qty > 10:\n        return price * 0.1\n    return 0\n";

    #[cfg(feature = "lang-python")]
    fn commit_all(root: &std::path::Path, message: &str) -> Result<(), String> {
        let git = |args: &[&str]| {
            crate::git::run_git(root, args).map_err(|err| format!("git {args:?} failed: {err}"))
        };
        git(&["add", "-A"])?;
        git(&[
            "-c",
            "user.email=a@b.c",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-m",
            message,
        ])?;
        Ok(())
    }

    #[cfg(feature = "lang-python")]
    /// A Python repo whose `pricing.py` is committed as `>=` with a boundary
    /// test that does not observe the exact boundary.
    fn python_pilot_fixture(name: &str) -> Result<std::path::PathBuf, String> {
        let root = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let io = |error: std::io::Error| error.to_string();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tests")).map_err(io)?;
        crate::git::run_git(&root, &["init", "-q"]).map_err(|err| format!("git init: {err}"))?;
        std::fs::write(root.join("pricing.py"), PRICING_GE).map_err(io)?;
        std::fs::write(
            root.join("tests/test_pricing.py"),
            "from pricing import discount\n\ndef test_discount():\n    assert discount(10, 10) > 0\n",
        )
        .map_err(io)?;
        commit_all(&root, "init")?;
        Ok(root)
    }

    /// #10681: an uncommitted Python edit must reach pilot's Python preview
    /// through the production path (`load_pilot_current_change` selects the
    /// diff source, `collect_pilot_python_first_use` analyzes it), matching
    /// what `ripr check` reports instead of `findings: 0`.
    #[cfg(feature = "lang-python")]
    #[test]
    fn pilot_python_preview_counts_uncommitted_python_change() -> Result<(), String> {
        let root = python_pilot_fixture("ripr-pilot-py")?;
        std::fs::write(root.join("pricing.py"), PRICING_GT).map_err(|e| e.to_string())?;

        let input = CheckInput {
            root: root.clone(),
            ..CheckInput::default()
        };
        let config = load_for_root(&root)?;
        let change =
            load_pilot_current_change(&input, &config, Some(std::time::Duration::from_secs(30)));
        assert!(
            change.is_working_tree(),
            "fixture must be read as a working-tree change: {change:?}"
        );
        let first_use = collect_pilot_python_first_use(&input, &config, change.is_working_tree())
            .ok_or_else(|| "python is enabled by default".to_string())?;
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(first_use.analysis_error, None);
        assert_eq!(
            first_use.findings_total, 1,
            "pilot must count the same Python finding `ripr check` reports"
        );
        Ok(())
    }

    /// #10681: committed `>=`->`>` then an unstaged edit restoring `>=`
    /// leaves the working-tree diff against the base empty (`NoChange`), but
    /// `ripr check` still reads the working tree because tracked files are
    /// dirty. The preview must follow that source and find nothing, not
    /// recommend a repair for code absent from the working tree.
    #[cfg(feature = "lang-python")]
    #[test]
    fn pilot_python_preview_follows_working_tree_when_edit_restores_base() -> Result<(), String> {
        let root = python_pilot_fixture("ripr-pilot-py-revert")?;
        let io = |error: std::io::Error| error.to_string();
        std::fs::write(root.join("pricing.py"), PRICING_GT).map_err(io)?;
        commit_all(&root, "tighten boundary")?;
        std::fs::write(root.join("pricing.py"), PRICING_GE).map_err(io)?;

        let input = CheckInput {
            root: root.clone(),
            base: Some("HEAD~1".to_string()),
            ..CheckInput::default()
        };
        let config = load_for_root(&root)?;
        let change =
            load_pilot_current_change(&input, &config, Some(std::time::Duration::from_secs(30)));
        assert!(
            matches!(change, output::pilot::PilotCurrentChange::NoChange { .. }),
            "restoring the base must leave an empty working-tree diff: {change:?}"
        );
        assert!(
            change.is_working_tree(),
            "an empty diff must keep the working-tree source: {change:?}"
        );
        let first_use = collect_pilot_python_first_use(&input, &config, change.is_working_tree())
            .ok_or_else(|| "python is enabled by default".to_string())?;
        // Contrast: the committed-history source would report the stale edit.
        let committed = collect_pilot_python_first_use(&input, &config, false)
            .ok_or_else(|| "python is enabled by default".to_string())?;
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(first_use.analysis_error, None);
        assert_eq!(first_use.findings_total, 0, "{first_use:?}");
        assert_eq!(committed.findings_total, 1, "{committed:?}");
        Ok(())
    }

    #[test]
    fn pilot_refuses_root_without_workspace_and_accepts_cargo_root() -> Result<(), String> {
        let base = std::env::temp_dir().join(format!("ripr-pilot-root-{}", std::process::id()));
        let empty = base.join("readme-only");
        let cargo = base.join("cargo");
        let python = base.join("python-only");
        let io = |error: std::io::Error| error.to_string();
        std::fs::create_dir_all(&empty).map_err(io)?;
        std::fs::create_dir_all(&cargo).map_err(io)?;
        std::fs::create_dir_all(&python).map_err(io)?;
        std::fs::write(python.join("app.py"), "def f():\n    return 1\n").map_err(io)?;
        std::fs::write(empty.join("README.md"), "hi\n").map_err(io)?;
        std::fs::write(cargo.join("Cargo.toml"), "[package]\nname = \"x\"\n").map_err(io)?;

        let message = pilot_root_without_workspace(&empty)
            .ok_or_else(|| "README-only root must be refused".to_string())?;
        assert!(
            message.contains("no Cargo.toml and no source files"),
            "{message}"
        );
        assert!(message.contains("nothing was written"), "{message}");
        assert_eq!(pilot_root_without_workspace(&cargo), None);
        assert_eq!(pilot_root_without_workspace(&python), None);

        let result = pilot(&args(&["--root", &empty.to_string_lossy()]));
        assert!(result.is_err());
        assert!(!empty.join("target").exists(), "refusal must write nothing");

        // A dangling link named like a source file is not a source: the root
        // is refused and nothing is written.
        #[cfg(unix)]
        {
            let linked = base.join("dangling-link");
            std::fs::create_dir_all(&linked).map_err(io)?;
            std::os::unix::fs::symlink("missing-target", linked.join("app.py")).map_err(io)?;
            let result = pilot(&args(&["--root", &linked.to_string_lossy()]));
            assert!(result.is_err(), "dangling link root must be refused");
            assert!(
                !linked.join("target").exists(),
                "refusal must write nothing"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
        Ok(())
    }

    /// #15297: a real bare repository holds no source file, because it has no
    /// work tree. Pilot refuses it as bare, with the route to a work tree the
    /// way doctor and init do, instead of asking for another `--root`.
    #[test]
    fn pilot_refuses_a_bare_repository_without_source_as_bare() -> Result<(), String> {
        let bare = crate::cli::commands::tests::unique_command_test_dir("pilot-bare-no-source");
        std::fs::create_dir_all(&bare).map_err(|error| error.to_string())?;
        crate::git::run_git_output_with_deadline(
            &bare,
            &["init", "--bare", "-q", "."],
            Some(std::time::Duration::from_secs(30)),
        )
        .map_err(|error| format!("git init --bare: {error}"))?;
        let message = pilot_root_without_workspace(&bare)
            .ok_or_else(|| "a bare repository must be refused".to_string())?;
        assert!(message.contains("bare Git repository"), "{message}");
        assert!(message.contains("nothing was written"), "{message}");
        // An empty bare repository has nothing to check out: its route is a clone.
        assert!(message.contains("has no commits yet"), "{message}");
        assert!(message.contains("git clone"), "{message}");
        assert!(!message.contains("worktree add"), "{message}");
        assert!(message.contains("ripr pilot --root <path>"), "{message}");
        assert!(!message.contains("pass --root <dir>"), "{message}");

        let refused = pilot(&args(&["--root", &bare.to_string_lossy()]))
            .err()
            .unwrap_or_default();
        assert!(refused.contains("bare Git repository"), "{refused}");
        assert!(!bare.join("target").exists(), "refusal must write nothing");
        Ok(())
    }

    #[test]
    fn artifact_root_ignore_note_fires_only_for_the_first_run_litter_case() -> Result<(), String> {
        let root = crate::cli::commands::tests::unique_command_test_dir("pilot-ignore-note");
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let empty_excludes = root.join("empty-excludes");
        std::fs::write(&empty_excludes, "").map_err(|error| error.to_string())?;
        for args in [
            ["init"].as_slice(),
            ["config", "user.email", "ripr@example.invalid"].as_slice(),
            ["config", "user.name", "ripr tests"].as_slice(),
            [
                "config",
                "core.excludesFile",
                empty_excludes.to_str().ok_or("non-utf8 excludes path")?,
            ]
            .as_slice(),
        ] {
            crate::git::run_git(&root, args).map_err(|error| error.to_string())?;
        }
        let out = root.join("target").join("ripr").join("pilot");

        // Non-Cargo project, default packet location (root-prefixed, as
        // `default_pilot_out_dir` produces for any spelled root), no ignore
        // coverage: the note names the root and the exact entry (#9858).
        let note = artifact_root_ignore_note(&root, &out)
            .ok_or("note must fire for an uncovered non-Cargo project")?;
        assert!(note.contains("target/ripr"), "{note}");
        assert!(note.contains("`/target/ripr/`"), "{note}");

        // Covered by ignore rules: silent.
        std::fs::write(root.join(".gitignore"), "/target/ripr/\n")
            .map_err(|error| error.to_string())?;
        assert!(artifact_root_ignore_note(&root, &out).is_none());

        // A Cargo project: the `target/` convention applies, silent.
        std::fs::remove_file(root.join(".gitignore")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.0.0\"\n",
        )
        .map_err(|error| error.to_string())?;
        assert!(artifact_root_ignore_note(&root, &out).is_none());

        // An explicit packet dir outside `target/ripr`: silent.
        std::fs::remove_file(root.join("Cargo.toml")).map_err(|error| error.to_string())?;
        assert!(artifact_root_ignore_note(&root, &root.join("reports/pilot")).is_none());

        // A bare relative out_dir with a non-dot root resolves against the
        // process cwd, not the repository — the note must stay silent
        // rather than probe the root's ignore rules for artifacts the run
        // wrote elsewhere (#9858 review follow-up). The dot-root bare form
        // is exercised by the cli_smoke matrix
        // `pilot_artifact_note_uses_the_selected_root_at_the_cli`.
        let bare_out = Path::new("target").join("ripr").join("pilot");
        assert!(artifact_root_ignore_note(&root, &bare_out).is_none());

        // Parent components resolve before the prefix decision: an out_dir
        // that starts with `target/ripr` component-wise but lands outside
        // it must stay silent (#9858 review follow-up), while a harmless
        // `.` component still resolves into the artifact root.
        let parent_escape = root.join("target").join("ripr").join("..").join("reports");
        assert!(artifact_root_ignore_note(&root, &parent_escape).is_none());
        let dotted = root.join("target").join(".").join("ripr").join("pilot");
        let note = artifact_root_ignore_note(&root, &dotted)
            .ok_or("note must survive a no-op `.` component")?;
        assert!(note.contains("target/ripr"), "{note}");
        // A `..` that climbs above the root cannot be anchored: silent.
        let above_root = root.join("..").join("elsewhere").join("pilot");
        assert!(artifact_root_ignore_note(&root, &above_root).is_none());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn pilot_requires_values_for_value_flags() {
        assert_eq!(
            pilot(&args(&["--root"])),
            Err("missing value for --root; pass a value right after it".to_string())
        );
        assert_eq!(
            pilot(&args(&["--out"])),
            Err("missing value for --out; pass a value right after it".to_string())
        );
        assert_eq!(
            pilot(&args(&["--mode"])),
            Err("missing value for --mode; pass a value right after it".to_string())
        );
        assert_eq!(
            pilot(&args(&["--max-seams"])),
            Err("missing value for --max-seams; pass a value right after it".to_string())
        );
        assert_eq!(
            pilot(&args(&["--timeout-ms"])),
            Err("missing value for --timeout-ms; pass a value right after it".to_string())
        );
        assert_eq!(
            pilot(&args(&["--format"])),
            Err("missing value for --format; pass a value right after it".to_string())
        );
    }

    #[test]
    fn pilot_rejects_unknown_arguments() {
        assert_eq!(
            pilot(&args(&["--wat"])),
            Err("unknown pilot argument \"--wat\". Run `ripr pilot --help`.".to_string())
        );
    }

    #[test]
    fn pilot_rejects_non_positive_max_seams() {
        assert_eq!(
            parse_pilot_options(&args(&["--max-seams", "0"])),
            Err("--max-seams requires a positive integer; pass a whole number of 1 or more, got \"0\"".to_string())
        );
    }

    #[test]
    fn pilot_rejects_non_positive_timeout() {
        assert_eq!(
            parse_pilot_options(&args(&["--timeout-ms", "0"])),
            Err("--timeout-ms requires a positive integer; pass a whole number of 1 or more, got \"0\"".to_string())
        );
    }

    #[test]
    fn pilot_parses_root_out_mode_max_seams_quiet_and_timeout() {
        let options = parse_pilot_options(&args(&[
            "--root",
            "repo",
            "--out",
            "target/pilot",
            "--mode",
            "ready",
            "--max-seams",
            "3",
            "--timeout-ms",
            "120000",
            "--quiet",
        ]));

        assert_eq!(
            options,
            Ok(PilotOptions {
                root: PathBuf::from("repo"),
                root_explicit: true,
                out_dir: PathBuf::from("target/pilot"),
                out_explicit: true,
                mode: Mode::Ready,
                explicit: CheckInputExplicit {
                    mode: true,
                    include_unchanged_tests: false,
                },
                max_seams: 3,
                timeout_ms: 120_000,
                timeout_explicit: true,
                quiet: true,
                format: PilotStdoutFormat::Human,
            })
        );
    }

    #[test]
    fn parse_pilot_options_accepts_format_json_and_human() -> Result<(), String> {
        // #7428: `ripr check --format json` is the machine path; pilot must
        // accept the same flag rather than failing closed as unknown.
        let json = parse_pilot_options(&args(&["--format", "json"]))?;
        assert_eq!(json.format, PilotStdoutFormat::Json);
        let human = parse_pilot_options(&args(&["--format", "human"]))?;
        assert_eq!(human.format, PilotStdoutFormat::Human);
        let omitted = parse_pilot_options(&args(&[]))?;
        assert_eq!(omitted.format, PilotStdoutFormat::Human);
        Ok(())
    }

    #[test]
    fn parse_pilot_options_rejects_unknown_format_and_json_alias() {
        assert_eq!(
            parse_pilot_options(&args(&["--format", "yaml"])),
            Err("unknown format \"yaml\". Accepted: human, json.".to_string())
        );
        assert_eq!(
            parse_pilot_options(&args(&["--format", "jsonn"])),
            Err(
                "unknown format \"jsonn\". Did you mean `json`? Accepted: human, json.".to_string()
            )
        );
        // `--json` never existed on this command; do not invent an alias.
        assert_eq!(
            parse_pilot_options(&args(&["--json"])),
            Err("unknown pilot argument \"--json\". Run `ripr pilot --help`.".to_string())
        );
    }

    #[test]
    fn json_stdout_is_the_summary_document_not_the_human_block() {
        let json = "{\n  \"status\": \"complete\"\n}\n";
        let terminal = "Next: add a focused test\n";
        assert_eq!(pilot_stdout(PilotStdoutFormat::Json, json, terminal), json);
        assert_eq!(
            pilot_stdout(PilotStdoutFormat::Human, json, terminal),
            terminal
        );
    }

    #[test]
    fn default_out_dir_sits_under_the_root() -> Result<(), String> {
        // #5324: without --out the packet goes under --root, where the cache
        // and `ripr agent status --root` already look, not under the shell's
        // directory. A `.` root keeps the bare relative path.
        let other = parse_pilot_options(&args(&["--root", "../other"]))?;
        assert_eq!(other.out_dir, Path::new("../other/target/ripr/pilot"));
        let here = parse_pilot_options(&args(&["--root", "."]))?;
        assert_eq!(here.out_dir, Path::new("target/ripr/pilot"));
        let omitted = parse_pilot_options(&args(&[]))?;
        assert_eq!(omitted.out_dir, Path::new("target/ripr/pilot"));
        // An explicit --out stays as typed, before or after --root.
        let out_first = parse_pilot_options(&args(&["--out", "packet", "--root", "../other"]))?;
        assert_eq!(out_first.out_dir, Path::new("packet"));
        Ok(())
    }

    #[test]
    fn explicit_default_timeout_is_a_hard_limit() -> Result<(), String> {
        // Only an omitted --timeout-ms earns the cold-run extension; typing
        // the default value must not turn a 30s limit into 270s.
        let omitted = parse_pilot_options(&args(&["--quiet"]))?;
        assert_eq!(
            pilot_deadline_extension_ms(&omitted),
            Some(PILOT_RETRY_TIMEOUT_MS)
        );
        let explicit = parse_pilot_options(&args(&["--timeout-ms", "30000"]))?;
        assert_eq!(explicit.timeout_ms, DEFAULT_PILOT_TIMEOUT_MS);
        assert_eq!(pilot_deadline_extension_ms(&explicit), None);
        Ok(())
    }

    #[test]
    fn pilot_analysis_timeout_cancels_worker() {
        let (cancelled_tx, cancelled_rx) = mpsc::channel();
        let result = run_pilot_analysis_with_timeout::<(), _>(
            1,
            None,
            || {},
            move || {
                loop {
                    if crate::analysis::cancellation::checkpoint().is_err() {
                        let _ignored = cancelled_tx.send(());
                        return Err("analysis cancelled".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            },
        );

        assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
        assert_eq!(cancelled_rx.recv_timeout(Duration::from_secs(1)), Ok(()));
    }

    #[test]
    fn pilot_worker_that_unwinds_reports_the_named_stop_not_a_result() -> Result<(), String> {
        let result = run_pilot_analysis_with_timeout::<(), _>(
            30_000,
            None,
            || {},
            || std::panic::resume_unwind(Box::new("injected pilot worker fault (#11116)")),
        );
        let Err(message) = result else {
            return Err("a dead pilot worker must not yield a result".to_string());
        };
        assert!(message.contains("analysis_worker_stopped"), "{message}");
        assert!(message.contains("--max-seams"), "{message}");
        Ok(())
    }

    #[test]
    fn pilot_deadline_extension_keeps_the_running_analysis() {
        // #2424: when the default deadline passes, the same analysis keeps
        // running under the extension. A restart would invoke the runner a
        // second time and redo the work done before the first deadline.
        let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let worker_runs = std::sync::Arc::clone(&runs);
        let extended = std::cell::Cell::new(0);
        let result = run_pilot_analysis_with_timeout(
            20,
            Some(5_000),
            || extended.set(extended.get() + 1),
            move || {
                worker_runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(200));
                crate::analysis::cancellation::checkpoint()?;
                Ok(analysis::ClassifiedSeamsReport {
                    classified: Vec::new(),
                    corpus_key: None,
                    analyzed_production_files: Vec::new(),
                    diff_bound_corpus: false,
                    limit_info: None,
                    skipped_generated: Vec::new(),
                    naming_only_skips: Vec::new(),
                    declined_rust_files: Vec::new(),
                    evidence_limitations: Vec::new(),
                })
            },
        );

        assert!(
            matches!(result, Ok(PilotAnalysisResult::Complete(_))),
            "the extended run must complete instead of timing out"
        );
        assert_eq!(extended.get(), 1, "the extension notice prints once");
        assert_eq!(
            runs.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the analysis must run once, not restart"
        );
    }

    #[test]
    fn pilot_complete_summary_timeout_reflects_an_automatic_extension() {
        assert_eq!(
            super::pilot_complete_summary_timeout(30_000, Some(240_000), false),
            (30_000, 0),
            "a run that finishes inside the default budget keeps the base timeout"
        );
        assert_eq!(
            super::pilot_complete_summary_timeout(30_000, Some(240_000), true),
            (270_000, 240_000),
            "an extended-then-completed run must report the spent budget"
        );
        assert_eq!(
            super::pilot_complete_summary_timeout(30_000, None, true),
            (30_000, 0),
            "an explicit hard limit never reports an automatic extension"
        );
    }

    #[test]
    fn pilot_default_extension_wall_clock_stays_within_total_budget() {
        // #5322: the default-plus-extension path must honor the summed budget
        // from the start of the run, not stall for multiples of it after cancel.
        const FIRST_MS: u64 = 40;
        const EXTENSION_MS: u64 = 60;
        let started = Instant::now();
        let (cancelled_tx, cancelled_rx) = mpsc::channel();
        let extension_notice = std::cell::Cell::new(false);
        let result = run_pilot_analysis_with_timeout::<(), _>(
            FIRST_MS,
            Some(EXTENSION_MS),
            || extension_notice.set(true),
            move || {
                loop {
                    if crate::analysis::cancellation::checkpoint().is_err() {
                        let _ignored = cancelled_tx.send(());
                        return Err("analysis cancelled".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            },
        );
        assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
        assert!(extension_notice.get());
        assert_eq!(cancelled_rx.recv_timeout(Duration::from_secs(1)), Ok(()));
        let ceiling = Duration::from_millis(FIRST_MS + EXTENSION_MS)
            + PILOT_CANCEL_GRACE
            + Duration::from_millis(750);
        assert!(
            started.elapsed() <= ceiling,
            "pilot exceeded its total budget wall clock: {:?} > {ceiling:?}",
            started.elapsed()
        );
    }

    #[test]
    fn pilot_extension_notice_fires_when_one_wait_crosses_both_boundaries() {
        // A zero-length extension puts both boundaries at the same instant,
        // the shape of a wait that overshoots the whole budget at once
        // (#16104). The notice must still fire before the run times out.
        let extension_notice = std::cell::Cell::new(false);
        let result = run_pilot_analysis_with_timeout::<(), _>(
            20,
            Some(0),
            || extension_notice.set(true),
            || {
                loop {
                    if crate::analysis::cancellation::checkpoint().is_err() {
                        return Err("analysis cancelled".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            },
        );
        assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
        assert!(extension_notice.get());
    }

    #[test]
    fn pilot_extension_notice_fires_at_first_phase_boundary() -> Result<(), String> {
        // Negative control for a single long recv through the whole budget:
        // the extension callback must fire at the first-phase boundary, not
        // only after the combined budget elapses (#5322). The extension is
        // long so the two outcomes stay hundreds of milliseconds apart: a
        // loaded runner delayed a correct notice to 81 ms against a 60 ms
        // bound (#16104), while the regression fires only after 640 ms.
        const FIRST_MS: u64 = 40;
        const EXTENSION_MS: u64 = 600;
        let started = Instant::now();
        let notice_at = std::cell::Cell::new(None::<Duration>);
        let result = run_pilot_analysis_with_timeout::<(), _>(
            FIRST_MS,
            Some(EXTENSION_MS),
            || notice_at.set(Some(started.elapsed())),
            || {
                loop {
                    if crate::analysis::cancellation::checkpoint().is_err() {
                        return Err("analysis cancelled".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            },
        );
        assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
        let notice = notice_at.get().ok_or_else(|| {
            "default-plus-extension run must emit the extension notice".to_string()
        })?;
        assert!(
            notice < Duration::from_millis(FIRST_MS + EXTENSION_MS / 2),
            "extension notice must fire at the first-phase boundary, not after the whole budget; got {notice:?}"
        );
        assert!(
            notice >= Duration::from_millis(FIRST_MS.saturating_sub(20)),
            "extension notice fired too early: {notice:?}"
        );
        Ok(())
    }

    #[test]
    fn pilot_deadline_without_extension_still_cancels() {
        // Negative control for the extension: an explicit --timeout-ms
        // passes no extension, so the first deadline cancels the run and
        // the extension callback never fires.
        let extended = std::cell::Cell::new(false);
        let result = run_pilot_analysis_with_timeout::<(), _>(
            20,
            None,
            || extended.set(true),
            || {
                std::thread::sleep(Duration::from_millis(200));
                crate::analysis::cancellation::checkpoint()?;
                Err("analysis was not cancelled".to_string())
            },
        );

        assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
        assert!(!extended.get());
    }

    /// #5444: a worker stuck past the cancel grace (no checkpoint reached)
    /// used to leave the run without its `cancelled` line. The controller now
    /// closes it, and the worker's later events add nothing.
    #[test]
    fn a_worker_stuck_past_the_grace_still_ends_with_one_cancelled_line() {
        use crate::app::{
            AnalysisProgressEvent, AnalysisProgressScope, AnalysisProgressSink,
            AnalysisProgressStage,
        };
        let event = |stage| AnalysisProgressEvent {
            stage,
            scope: AnalysisProgressScope::Repo,
            completed_units: None,
            total_units: None,
            elapsed_ms: 0,
        };
        let buffer = ProgressBuffer::new();
        let sink = std::sync::Arc::new(CliProgressSink::with_writer(
            Box::new(buffer.clone()),
            false,
            ProgressPolicy::STANDARD,
        ));
        sink.hold_success_terminal();
        let worker_sink = std::sync::Arc::clone(&sink);
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel();
        let result = run_pilot_inventory_with_deadline::<(), _>(
            Some(&*sink),
            20,
            None,
            || {},
            move || {
                worker_sink.emit(event(AnalysisProgressStage::Analyzing));
                // Never reaches a checkpoint: only the test releases it, after
                // the controller has given up.
                let _ignored = release_rx.recv();
                worker_sink.emit(event(AnalysisProgressStage::Cancelled));
                worker_sink.emit(event(AnalysisProgressStage::Completed));
                let _ignored = done_tx.send(());
                Ok(())
            },
        );
        // The worker is still blocked, so the only possible source of the
        // terminal is the controller path pilot itself runs.
        assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
        let closed = buffer.text();
        assert_eq!(
            closed.matches("ripr progress: cancelled [repo]").count(),
            1,
            "{closed}"
        );
        let _ignored = release_tx.send(());
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)), Ok(()));
        assert_eq!(buffer.text(), closed, "a late worker must add nothing");
    }

    #[derive(Clone)]
    struct ProgressBuffer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl ProgressBuffer {
        fn new() -> Self {
            Self(std::sync::Arc::new(std::sync::Mutex::new(Vec::new())))
        }

        fn text(&self) -> String {
            match self.0.lock() {
                Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                Err(poisoned) => String::from_utf8_lossy(&poisoned.into_inner()).into_owned(),
            }
        }
    }

    impl std::io::Write for ProgressBuffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            match self.0.lock() {
                Ok(mut bytes) => bytes.extend_from_slice(buf),
                Err(poisoned) => poisoned.into_inner().extend_from_slice(buf),
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn pilot_progress_run_emits_stage_heartbeat_and_cancelled_on_timeout() {
        // #5019: a long-running pilot analysis (a deliberately blocked
        // inventory stands in for a cold-cache multi-minute repo walk) must
        // project the same repo-scope stage lines and throttled heartbeat
        // evidence `ripr check` emits, and the deadline must close the run
        // as `cancelled`, never `completed`.
        let buffer = ProgressBuffer::new();
        let sink = std::sync::Arc::new(CliProgressSink::with_writer(
            Box::new(buffer.clone()),
            false,
            ProgressPolicy {
                // Stage and heartbeat projection only: the #15351 non-TTY
                // quiet window is pinned in `cli::progress` tests.
                non_tty_hold: Duration::ZERO,
                ..ProgressPolicy::STANDARD
            },
        ));
        let (done_tx, done_rx) = mpsc::channel();
        let result = run_pilot_analysis_with_timeout(
            3_000,
            None,
            || {},
            move || {
                let result = app::repo_inventory_with_progress(
                    Some(&*sink),
                    || -> Result<analysis::ClassifiedSeamsReport, String> {
                        loop {
                            if crate::analysis::cancellation::checkpoint().is_err() {
                                return Err("analysis cancelled".to_string());
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    },
                    Ok,
                );
                let _ignored = done_tx.send(());
                result
            },
        );

        assert!(matches!(result, Ok(PilotAnalysisResult::TimedOut)));
        // The bounded handoff joins the cancelled worker before returning,
        // so the run's terminal must already be projected; no waiting on
        // the worker is needed to observe it.
        let text = buffer.text();
        assert!(
            text.contains("ripr progress: cancelled [repo]"),
            "deadline must close the run as cancelled: {text}"
        );
        assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)), Ok(()));
        let text = buffer.text();
        assert!(
            text.contains("ripr progress: loading_input [repo]"),
            "missing repo-scope loading_input: {text}"
        );
        assert!(
            text.contains("ripr progress: analyzing [repo]"),
            "missing repo-scope analyzing: {text}"
        );
        assert!(
            text.contains("still active after 2s"),
            "a stage held past first_heartbeat must heartbeat: {text}"
        );
        assert!(
            !text.contains("completed"),
            "a timed-out run must never project completed: {text}"
        );
        assert!(
            !text.contains("[diff]"),
            "pilot must project repo scope, not diff scope: {text}"
        );
    }

    #[test]
    fn pilot_progress_stream_absent_when_quiet_or_sink_removed() {
        // #5019 removal experiment per #2608's closure rule: disabling the
        // producer-side progress stream (--quiet, or no sink at all) removes
        // every stage and heartbeat line while the timeout machinery still
        // behaves identically.
        assert!(
            pilot_progress_sink(true, false).is_none(),
            "--quiet must suppress the pilot progress sink"
        );
        assert!(pilot_progress_sink(false, false).is_some());

        let result = run_pilot_analysis_with_timeout(
            50,
            None,
            || {},
            || {
                app::repo_inventory_with_progress(
                    None,
                    || -> Result<analysis::ClassifiedSeamsReport, String> {
                        loop {
                            if crate::analysis::cancellation::checkpoint().is_err() {
                                return Err("analysis cancelled".to_string());
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    },
                    Ok,
                )
            },
        );
        assert!(
            matches!(result, Ok(PilotAnalysisResult::TimedOut)),
            "removing the sink must not change the timeout behavior"
        );
    }

    #[cfg(unix)]
    #[test]
    fn unwritable_out_dir_names_out_not_out_dir() -> Result<(), String> {
        use crate::testing::unwritable_output::OutputDirFixture;

        let env = OutputDirFixture::unwritable("pilot-ro", "pilot")?;
        std::fs::write(env.root.join("Cargo.toml"), "[package]\nname = \"x\"\n")
            .map_err(|error| error.to_string())?;
        if crate::testing::access_denial::skip_unless_denied(
            "unwritable_out_dir_names_out_not_out_dir",
            env.denies_creation()?,
        ) {
            return Ok(());
        }
        let root = OutputDirFixture::path_arg(&env.root)?;
        let out = OutputDirFixture::path_arg(&env.target)?;
        let error = match pilot(&args(&["--root", root, "--out", out])) {
            Err(error) => error,
            Ok(()) => return Err("unwritable --out must fail before analysis".to_string()),
        };
        assert!(error.contains(&format!("create {out} failed:")), "{error}");
        assert!(
            error.contains("write elsewhere with --out PATH"),
            "pilot must name --out PATH, got {error}"
        );
        assert!(
            !error.contains("--out-dir"),
            "pilot must not name first-pr's flag, got {error}"
        );
        Ok(())
    }

    #[test]
    fn remove_unwritten_timeout_packet_siblings_is_a_no_op_when_absent() -> Result<(), String> {
        let dir = TempPacketDir::new("absent")?;
        let artifacts = packet_dir_artifacts(&dir);
        remove_unwritten_timeout_packet_siblings(&artifacts)?;
        for path in artifacts.unwritten_timeout_siblings() {
            assert!(
                !path.exists(),
                "absent sibling must stay absent: {}",
                path.display()
            );
        }
        Ok(())
    }

    #[test]
    fn remove_unwritten_timeout_packet_siblings_deletes_prior_run_files() -> Result<(), String> {
        let dir = TempPacketDir::new("stale")?;
        let artifacts = packet_dir_artifacts(&dir);
        for path in artifacts.unwritten_timeout_siblings() {
            std::fs::write(path, "PREVIOUS_COMPLETE_RUN")
                .map_err(|err| format!("write {}: {err}", path.display()))?;
        }
        std::fs::write(dir.join("unrelated.txt"), "keep-me")
            .map_err(|err| format!("write unrelated: {err}"))?;
        std::fs::write(&artifacts.pilot_summary_json, "PREVIOUS_SUMMARY")
            .map_err(|err| format!("write prior summary: {err}"))?;

        remove_unwritten_timeout_packet_siblings(&artifacts)?;

        for path in artifacts.unwritten_timeout_siblings() {
            assert!(
                !path.exists(),
                "timeout must drop leftover sibling {}",
                path.display()
            );
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("unrelated.txt"))
                .map_err(|err| format!("read unrelated: {err}"))?,
            "keep-me",
            "unrelated files in the packet directory must stay"
        );
        assert_eq!(
            std::fs::read_to_string(&artifacts.pilot_summary_json)
                .map_err(|err| format!("read prior summary: {err}"))?,
            "PREVIOUS_SUMMARY",
            "summaries are rewritten by the timeout path, not this helper"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn remove_unwritten_timeout_packet_siblings_unlinks_a_symlink_and_keeps_its_target()
    -> Result<(), String> {
        let dir = TempPacketDir::new("symlink")?;
        let artifacts = packet_dir_artifacts(&dir);
        let target = dir.join("previous-run-repo-exposure.json");
        std::fs::write(&target, "PREVIOUS_COMPLETE_RUN")
            .map_err(|err| format!("write symlink target: {err}"))?;
        std::os::unix::fs::symlink(&target, &artifacts.repo_exposure_json)
            .map_err(|err| format!("symlink: {err}"))?;

        remove_unwritten_timeout_packet_siblings(&artifacts)?;

        assert!(
            artifacts.repo_exposure_json.symlink_metadata().is_err(),
            "the packet-dir name must not still present the prior run"
        );
        assert_eq!(
            std::fs::read_to_string(&target).map_err(|err| format!("read target: {err}"))?,
            "PREVIOUS_COMPLETE_RUN",
            "unlinking the packet-dir name must not delete the symlink target"
        );
        Ok(())
    }

    #[test]
    fn remove_unwritten_timeout_packet_siblings_refuses_a_directory() -> Result<(), String> {
        let dir = TempPacketDir::new("dir-sibling")?;
        let artifacts = packet_dir_artifacts(&dir);
        std::fs::create_dir(&artifacts.repo_exposure_json)
            .map_err(|err| format!("create directory sibling: {err}"))?;
        std::fs::write(artifacts.repo_exposure_json.join("nested.json"), "stale")
            .map_err(|err| format!("write nested: {err}"))?;

        let error = match remove_unwritten_timeout_packet_siblings(&artifacts) {
            Err(error) => error,
            Ok(()) => {
                return Err(
                    "a directory sibling must fail closed, not be left or walked".to_string(),
                );
            }
        };
        assert!(
            error.contains("is a directory"),
            "directory sibling must name the refusal, got: {error}"
        );
        assert!(
            artifacts.repo_exposure_json.is_dir(),
            "fail-closed must leave the unexpected directory in place"
        );
        Ok(())
    }

    #[test]
    fn timed_out_pilot_removes_prior_run_packet_siblings() -> Result<(), String> {
        // Drive the timeout packet publisher directly. Racing a real 1 ms
        // `--timeout-ms` deadline against cold process startup let a tiny
        // fixture's analysis finish inside the window on a fast host, so
        // `pilot` took the complete branch and rewrote the packet before the
        // timeout assertions could bind (#7937 residual). Which branch a
        // real deadline race takes is host timing, not code behavior; the
        // deadline machinery that selects the timeout branch is covered
        // deterministically by the `run_pilot_analysis_with_timeout` tests
        // above.
        let dir = TempPacketDir::new("timeout-stale")?;
        let artifacts = packet_dir_artifacts(&dir);
        let stale = "PREVIOUS_COMPLETE_RUN";
        for path in [
            &artifacts.repo_exposure_json,
            &artifacts.repo_exposure_md,
            &artifacts.agent_seam_packets_json,
            &artifacts.pilot_summary_json,
            &artifacts.pilot_summary_md,
        ] {
            std::fs::write(path, stale)
                .map_err(|err| format!("write stale {}: {err}", path.display()))?;
        }
        std::fs::write(pilot_timings_path(&artifacts), stale)
            .map_err(|err| format!("write stale timings sidecar: {err}"))?;
        std::fs::write(dir.join("unrelated.txt"), "keep-me")
            .map_err(|err| format!("write unrelated: {err}"))?;
        let root = dir.join("repo");
        std::fs::create_dir(&root).map_err(|err| format!("create fixture root: {err}"))?;

        publish_timeout_packet(
            &artifacts,
            PilotStdoutFormat::Human,
            output::pilot::PilotSummaryContext {
                root: &root,
                mode: &Mode::Draft,
                config_path: None,
                max_seams: 5,
                timeout_ms: 1,
                timeout_extension_ms: 0,
                artifacts: &artifacts,
                python_first_use: None,
                language_routes: None,
                current_change: None,
                scope_attribution: None,
                seam_limit: None,
                repo_exposure_byte_bound: None,
                inventory_evidence_limitations: &[],
            },
        )?;

        assert!(
            !pilot_timings_path(&artifacts).exists(),
            "a timeout run must not leave the previous run's timings sidecar"
        );
        let summary = std::fs::read_to_string(&artifacts.pilot_summary_json)
            .map_err(|err| format!("read timeout summary: {err}"))?;
        assert!(
            summary.contains(r#""status": "partial""#)
                && summary.contains(r#""reason": "timeout""#),
            "production timeout path must run; got:\n{summary}"
        );
        assert!(
            !summary.contains(stale),
            "the partial summary must not carry the previous run's bytes:\n{summary}"
        );
        let summary_md = std::fs::read_to_string(&artifacts.pilot_summary_md)
            .map_err(|err| format!("read timeout summary md: {err}"))?;
        assert!(
            summary_md.contains("- Status: `partial`"),
            "the timeout path must rewrite the markdown summary; got:\n{summary_md}"
        );
        assert!(
            !summary_md.contains(stale),
            "the markdown summary must not carry the previous run's bytes:\n{summary_md}"
        );
        for name in [
            "repo-exposure.json",
            "repo-exposure.md",
            "agent-seam-packets.json",
        ] {
            let path = dir.join(name);
            assert!(
                !path.exists(),
                "timed-out pilot must not leave leftover {name} from the previous run"
            );
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("unrelated.txt"))
                .map_err(|err| format!("read unrelated: {err}"))?,
            "keep-me"
        );
        Ok(())
    }

    fn packet_dir_artifacts(dir: &Path) -> output::pilot::PilotArtifacts {
        output::pilot::PilotArtifacts {
            repo_exposure_json: dir.join("repo-exposure.json"),
            repo_exposure_md: dir.join("repo-exposure.md"),
            agent_seam_packets_json: dir.join("agent-seam-packets.json"),
            pilot_summary_json: dir.join("pilot-summary.json"),
            pilot_summary_md: dir.join("pilot-summary.md"),
        }
    }

    struct TempPacketDir(PathBuf);

    impl TempPacketDir {
        fn new(label: &str) -> Result<Self, String> {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|err| format!("clock: {err}"))?
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "ripr-pilot-timeout-{label}-{}-{stamp}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir)
                .map_err(|err| format!("create {}: {err}", dir.display()))?;
            Ok(Self(dir))
        }
    }

    impl std::ops::Deref for TempPacketDir {
        type Target = Path;

        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl Drop for TempPacketDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn occupying_file_out_dir_does_not_name_the_relocate_flag() -> Result<(), String> {
        use crate::testing::unwritable_output::OutputDirFixture;

        let env = OutputDirFixture::occupying_file("pilot-file", "pilot")?;
        std::fs::write(env.root.join("Cargo.toml"), "[package]\nname = \"x\"\n")
            .map_err(|error| error.to_string())?;
        let root = OutputDirFixture::path_arg(&env.root)?;
        let out = OutputDirFixture::path_arg(&env.target)?;
        let error = match pilot(&args(&["--root", root, "--out", out])) {
            Err(error) => error,
            Ok(()) => return Err("file occupying --out must fail".to_string()),
        };
        // The product renders the path through `human_path` (forward slashes
        // and no verbatim prefix on Windows).
        let shown = crate::output::path::human_path(&env.target);
        assert!(
            error.contains(&format!(
                "--out {shown} is an existing file, but --out names the directory"
            )),
            "a file occupying the output directory names the flag and the fix: {error}"
        );
        assert!(!error.contains("os error"), "{error}");
        assert!(
            !error.contains("write elsewhere"),
            "a file occupying --out is not a not-writable tree: {error}"
        );
        Ok(())
    }

    #[test]
    fn change_classification_past_the_limit_runs_only_when_it_can_matter() {
        let change = output::pilot::PilotCurrentChange::from_diff_text(
            Path::new("."),
            None,
            "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-a\n+b\n",
        );
        let config = RiprConfig::default();
        let root = Path::new("/nonexistent/ripr-pilot-root");
        // No limit fired: the inventory already holds every seam.
        assert!(
            classify_change_past_seam_limit(root, &config, &change, false, 1_000, false).is_none()
        );
        // No Rust file in the change: nothing to classify.
        let docs = output::pilot::PilotCurrentChange::from_diff_text(
            Path::new("."),
            None,
            "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-a\n+b\n",
        );
        assert!(
            classify_change_past_seam_limit(root, &config, &docs, true, 1_000, false).is_none()
        );
        // The inventory spent the deadline: an error, so the caveat stays.
        assert_eq!(
            classify_change_past_seam_limit(root, &config, &change, true, 0, false)
                .map(|result| result.map(|report| report.classified.len())),
            Some(Err("the inventory used pilot's whole deadline".to_string()))
        );
    }

    #[test]
    fn pilot_cli_gap_normalize_parent_components_resolves_or_refuses() {
        // Accepted: lexical `.`/`..` resolution inside the root.
        assert_eq!(
            normalize_parent_components(Path::new("target/./ripr/pilot")),
            Some(PathBuf::from("target/ripr/pilot"))
        );
        assert_eq!(
            normalize_parent_components(Path::new("target/ripr/../reports")),
            Some(PathBuf::from("target/reports"))
        );
        assert_eq!(
            normalize_parent_components(Path::new("a/..")),
            Some(PathBuf::new())
        );
        // Refused: a `..` that climbs above the root cannot be anchored.
        assert_eq!(normalize_parent_components(Path::new("../outside")), None);
        assert_eq!(normalize_parent_components(Path::new("a/../../b")), None);
    }

    #[test]
    fn pilot_cli_gap_unavailable_reason_maps_typed_causes() {
        let fallback = "fallback reason";
        let missing = CoreError::message(crate::git::GIT_NOT_FOUND_ON_PATH_MESSAGE);
        assert_eq!(
            current_change_unavailable_reason(&missing, fallback),
            "git is not on PATH"
        );
        let timeout = CoreError::git_invocation_timeout("git diff", 10, true);
        assert_eq!(
            current_change_unavailable_reason(&timeout, fallback),
            "git timed out"
        );
        let not_repo = CoreError::message("/tmp/x is not inside a Git work tree");
        assert_eq!(
            current_change_unavailable_reason(&not_repo, fallback),
            "not a Git work tree"
        );
        // Anything else yields the caller's fixed fallback, never the raw
        // message (paths and git stderr belong to `ripr check`).
        let other = CoreError::message("fatal: bad object /secret/path");
        assert_eq!(
            current_change_unavailable_reason(&other, fallback),
            fallback
        );
    }

    #[test]
    fn pilot_cli_gap_value_flags_reject_non_numeric_and_unknown_mode() {
        assert_eq!(
            parse_pilot_options(&args(&["--max-seams", "many"])),
            Err("--max-seams requires a positive integer; pass a whole number of 1 or more, got \"many\"".to_string())
        );
        assert_eq!(
            parse_pilot_options(&args(&["--max-seams", "-3"])),
            Err("--max-seams requires a positive integer; pass a whole number of 1 or more, got \"-3\"".to_string())
        );
        assert_eq!(
            parse_pilot_options(&args(&["--timeout-ms", "soon"])),
            Err("--timeout-ms requires a positive integer; pass a whole number of 1 or more, got \"soon\"".to_string())
        );
        let error = match parse_pilot_options(&args(&["--mode", "bogus"])) {
            Ok(_) => String::new(),
            Err(error) => error,
        };
        assert!(
            error.contains("bogus"),
            "unknown --mode must be refused and echo the value: {error:?}"
        );
    }

    #[test]
    fn pilot_cli_gap_repeated_root_conflicts_but_identical_repeat_is_accepted() -> Result<(), String>
    {
        assert_eq!(
            parse_pilot_options(&args(&["--root", "a", "--root", "b"])),
            Err("pilot takes --root once (got 'a' and 'b')".to_string())
        );
        let same = parse_pilot_options(&args(&["--root", "a", "--root", "a"]))?;
        assert_eq!(same.root, Path::new("a"));
        assert!(same.root_explicit);
        Ok(())
    }

    #[test]
    fn pilot_cli_gap_flag_edges_quiet_mode_and_defaults() -> Result<(), String> {
        // `--quiet` is a bare switch: it must not consume the next token.
        let quiet_then_root = parse_pilot_options(&args(&["--quiet", "--root", "r"]))?;
        assert!(quiet_then_root.quiet);
        assert_eq!(quiet_then_root.root, Path::new("r"));
        // Defaults: nothing typed means nothing explicit.
        let defaults = parse_pilot_options(&args(&[]))?;
        assert!(!defaults.quiet);
        assert!(!defaults.root_explicit);
        assert!(!defaults.out_explicit);
        assert!(!defaults.explicit.mode);
        assert_eq!(defaults.max_seams, 5);
        assert_eq!(defaults.timeout_ms, DEFAULT_PILOT_TIMEOUT_MS);
        assert!(!defaults.timeout_explicit);
        // A typed `--mode` marks the mode explicit so config cannot override it.
        let moded = parse_pilot_options(&args(&["--mode", "ready"]))?;
        assert_eq!(moded.mode, Mode::Ready);
        assert!(moded.explicit.mode);
        // A later occurrence of a value flag wins.
        let last = parse_pilot_options(&args(&["--max-seams", "2", "--max-seams", "9"]))?;
        assert_eq!(last.max_seams, 9);
        // `--out` is explicit even when it names the default location.
        let out = parse_pilot_options(&args(&["--root", "r", "--out", "target/ripr/pilot"]))?;
        assert!(out.out_explicit);
        assert_eq!(out.out_dir, Path::new("target/ripr/pilot"));
        Ok(())
    }

    #[test]
    fn pilot_cli_gap_timings_path_sits_beside_the_summary() {
        let artifacts = packet_dir_artifacts(Path::new("some/packet"));
        assert_eq!(
            pilot_timings_path(&artifacts),
            artifacts
                .pilot_summary_json
                .parent()
                .map(|dir| dir.join("pilot-timings.json"))
                .unwrap_or_default()
        );
        assert!(pilot_timings_path(&artifacts).ends_with("pilot-timings.json"));
    }
}
