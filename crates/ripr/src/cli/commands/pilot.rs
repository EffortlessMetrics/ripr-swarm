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
    start_gate: output::evidence_record::RepairStartVeto<'_>,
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
                start_gate,
            ),
        );
    };
    let mut render_error = None;
    // The renderer reports a failed write as text; keep the OS error kind so
    // a full disk still gets its next step (#17623).
    let mut io_error_kind = None;
    output::file_write::write_with(path, |file| {
        let mut writer = std::io::BufWriter::new(ErrorKindRecorder {
            inner: file,
            kind: &mut io_error_kind,
        });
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
    .map_err(|err| {
        let kind = io_error_kind.unwrap_or_else(|| err.kind());
        let mut message = write_failed(render_error.take().unwrap_or_else(|| err.to_string()));
        if let Some(step) =
            crate::atomic_file::write_destination_next_step(&std::io::Error::from(kind))
        {
            message.push_str("; ");
            message.push_str(step);
        }
        message
    })
}

/// Passes writes through and remembers the kind of the first failed one.
struct ErrorKindRecorder<'a, W> {
    inner: W,
    kind: &'a mut Option<std::io::ErrorKind>,
}

impl<W: std::io::Write> ErrorKindRecorder<'_, W> {
    fn record<T>(&mut self, result: std::io::Result<T>) -> std::io::Result<T> {
        if let Err(err) = &result
            && self.kind.is_none()
        {
            *self.kind = Some(err.kind());
        }
        result
    }
}

impl<W: std::io::Write> std::io::Write for ErrorKindRecorder<'_, W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let result = self.inner.write(buf);
        self.record(result)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let result = self.inner.flush();
        self.record(result)
    }
}

pub(in crate::cli) fn pilot(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        help::print_pilot_help();
        return Ok(());
    }

    run_pilot(parse_pilot_options(args)?, PilotOutput::Packet)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum PilotOutput {
    Packet,
    Snapshot,
}

/// A canonical comparison consumes the exposure snapshot only. Keep temporary
/// packet paths and next commands out of the user's terminal.
pub(super) fn write_canonical_snapshot(root: &Path, out: &Path) -> Result<(), String> {
    let options = PilotOptions {
        root: root.to_owned(),
        root_explicit: true,
        // The snapshot is repo-wide exposure at a pinned commit; no
        // `--base` keeps pilot's default-branch detection (#17423).
        base: None,
        out_dir: out.to_owned(),
        out_explicit: true,
        mode: Mode::Ready,
        explicit: CheckInputExplicit {
            mode: true,
            ..Default::default()
        },
        max_seams: 2000,
        timeout_ms: 120_000,
        timeout_explicit: true,
        quiet: true,
        format: PilotStdoutFormat::Human,
        unbounded_seam_limits: true,
    };
    run_pilot(options, PilotOutput::Snapshot)
}

fn run_pilot(mut options: PilotOptions, output: PilotOutput) -> Result<(), String> {
    // #8767: same implicit root `ripr check` uses; `--root .` opts out. The
    // default packet directory follows the resolved root.
    super::check::resolve_implicit_command_root(&mut options.root, options.root_explicit)?;
    if !options.root_explicit && !options.out_explicit {
        options.out_dir = default_pilot_out_dir(&options.root);
    }
    // Under `--format json` a bad root is also the shared `cli_refusal`
    // document on stdout, as on the other `--root` commands.
    crate::cli::commands_context::ensure_command_root_dir_noted(&options.root, "pilot")?;

    // #9922: refuse a root with nothing to inspect before any output dir or
    // cache is created under it.
    if let Some(message) = pilot_root_without_workspace(&options.root) {
        return Err(message);
    }

    // #9365: the report directory is judged too. A canonical snapshot writes to
    // a temporary directory, so it keeps the shared guard and its next step.
    match output {
        PilotOutput::Packet => {
            crate::atomic_file::ensure_pilot_output_contained(&options.root, &options.out_dir)?;
        }
        PilotOutput::Snapshot => {
            crate::atomic_file::ensure_default_output_contained(&options.root)?;
        }
    }
    let config = load_for_root(&options.root)?;
    // Refuse an invalid RIPR_PILOT_SEAM_BUDGET (#4529) before the analysis
    // it would bound, not after it.
    // The same guard bounds the built-in inventory cap by that budget (#10726).
    // Canonical snapshot materialization opts out of interactive caps (#18668).
    let _interactive_pilot_inventory = match options.unbounded_seam_limits {
        false => Some(analysis::PilotInventoryDefault::enter()?),
        true => None,
    };
    let _canonical_snapshot_limits = match options.unbounded_seam_limits {
        true => Some(analysis::PilotCanonicalSnapshotSeamLimits::enter()?),
        false => None,
    };
    // Refuse an invalid RIPR_PILOT_REPO_EXPOSURE_BYTES (#12108) the same way.
    // Canonical snapshot materialization opts out of the interactive byte cap
    // as well as seam caps (#18668).
    let repo_exposure_byte_budget = if options.unbounded_seam_limits {
        let _ = output::repo_exposure::pilot_repo_exposure_byte_budget()?;
        None
    } else {
        output::repo_exposure::pilot_repo_exposure_byte_budget()?
    };
    // RIPR_GIT_TIMEOUT bounds pilot's current-change git calls as it bounds
    // check's (#2613): seconds, `0` disables the deadline, and an invalid
    // value fails closed here rather than running with the default.
    let git_timeout = super::check::git_timeout_from_env(false, std::env::var("RIPR_GIT_TIMEOUT"))?
        .unwrap_or(Some(app::default_cli_git_timeout()));
    let mut input = CheckInput {
        root: options.root.clone(),
        // #17423: the current change uses the caller's base (ci-packet passes
        // the pull request's), not default-branch detection, when one is given.
        base: options.base.clone(),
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
                let canonical_snapshot = output == PilotOutput::Snapshot;
                move || {
                    // The loaded change selects both the generated-source view
                    // and later change-first ranking, inside the same deadline.
                    let load_started = Instant::now();
                    let (change, rescope_check) =
                        load_pilot_current_change(&input, &cfg, git_timeout);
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
                            canonical_snapshot,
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
                        rescope_check,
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
        let (change, rescope_check) = load_pilot_current_change(&input, &config, git_timeout);
        PilotAnalysisResult::Complete((
            analysis::ClassifiedSeamsReport {
                classified: Vec::new(),
                corpus_key: None,
                portable_workspace_identity: None,
                analyzed_production_files: Vec::new(),
                diff_bound_corpus: false,
                limit_info: None,
                skipped_generated: Vec::new(),
                naming_only_skips: Vec::new(),
                declined_rust_files: Vec::new(),
                lexical_fallback_files: Vec::new(),
                evidence_limitations: Vec::new(),
            },
            change,
            rescope_check,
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
    let PilotAnalysisResult::Complete((report, current_change, rescope_check, stage_times)) =
        analysis_result
    else {
        if output == PilotOutput::Snapshot {
            return Err(format!(
                "canonical snapshot analysis timed out after {spent_timeout_ms} ms"
            ));
        }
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
                config: Some(&config),
                mode: &input.mode,
                config_path: config.source_path(),
                max_seams: options.max_seams,
                timeout_ms: spent_timeout_ms,
                timeout_extension_ms: extension_ms.unwrap_or(0),
                artifacts: &artifacts,
                python_first_use: None,
                language_routes: None,
                current_change: None,
                seam_limit: None,
                repo_exposure_byte_bound: None,
                inventory_evidence_limitations: &[],
                requested_base: options.base.as_deref(),
                refused_starts: None,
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
    let portable_workspace_identity = report.portable_workspace_identity;
    let analyzed_production_files = report.analyzed_production_files;
    let diff_bound_corpus = report.diff_bound_corpus;
    let mut inventory_limit_info = report.limit_info;
    let declined_rust_files = report.declined_rust_files.clone();
    let inventory_evidence_limitations = report.evidence_limitations;
    // #20773: a production file that does not parse offers no seam, so its
    // silence is not a clean result. The parse-limit files are named already.
    let unparsed_rust_files = report
        .lexical_fallback_files
        .iter()
        .filter(|path| analyzed_production_files.contains(path))
        .filter(|path| declined_rust_files.iter().all(|file| file.path != **path))
        .cloned()
        .collect::<Vec<_>>();
    let naming_skip_recovery = (!report.naming_only_skips.is_empty()).then(|| {
        analysis::generated_rust_recovery(&report.skipped_generated, &report.naming_only_skips)
    });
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
    let inventory_was_cut = inventory_limit_info.is_some();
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
        let current_change =
            match analysis::untracked_diff_only_rust_files(&input.root, &config, git_timeout) {
                Ok(untracked) => current_change.with_untracked_diff_only_files(untracked),
                Err(_) => current_change,
            };
        let (diff_only, diff_only_unconfirmed) = name_diff_only_files(
            &input.root,
            &config,
            &current_change,
            spent_timeout_ms.saturating_sub(elapsed_ms(analysis_started)),
        );
        current_change
            .with_diff_only_files(diff_only)
            .with_diff_only_lookup_unconfirmed(diff_only_unconfirmed)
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
    let scope_limitations = pilot_scope_limitations(&input, &current_change, rust_enabled)?;
    let current_change = current_change
        .with_absent_file_limitations(absent_file_limitations)
        .with_evidence_limitations(folded.evidence_limitations)
        .with_scope_limitations(scope_limitations)
        .with_seams_counted(&classified, folded.caveat_limit);
    // #15278: a changed spot the inventory reads as gripped may still hold a
    // gap `ripr check` reports for the changed lines. Check runs only when
    // such a spot exists, inside what is left of pilot's deadline.
    // #16230: the same run also tells whether check reads a gap on a changed
    // spot pilot withholds, which check can lead with and pilot never ranks.
    // #22136: and whether the repair start would refuse a changed spot no test
    // reaches, which pilot must then not offer.
    // The changed line need not be the spot's own: an edited `let` can leave the
    // condition that reads it unreached, and the start still refuses.
    let start_reads_change = input.base.is_none() && !current_change.changed_files().is_empty();
    let check_findings = classified
        .iter()
        .any(|entry| {
            (current_change.touches(entry)
                && (entry.class == analysis::seams::SeamGripClass::StronglyGripped
                    || current_change.touches_withheld(entry)))
                || (start_reads_change && output::pilot::offers_unreached_start(entry))
        })
        .then(|| {
            check_findings_within_deadline(
                CheckedComparison::CurrentChange,
                rescope_check,
                &input.root,
                input.base.as_deref(),
                &config,
                spent_timeout_ms.saturating_sub(elapsed_ms(analysis_started)),
            )
        })
        .flatten();
    let check_reads_open = crate::app::task_first::count_gripped_seams_check_reads_open(
        &classified,
        |entry| current_change.touches(entry),
        || check_findings.clone(),
    );
    let check_reads_withheld_gap = check_findings.as_deref().map_or(0, |findings| {
        crate::app::task_first::count_withheld_seams_check_reads_as_gap(
            &classified,
            |entry| current_change.touches_withheld(entry),
            findings,
        )
    });
    // The start takes no base for a seam id, so it asks check's own default
    // comparison. With an explicit `--base`, ask that one too, and for every
    // seam pilot could offer: the two comparisons can differ either way.
    let start_check_findings = if input.base.is_none() {
        check_findings
    } else {
        // No readable default comparison means the start has no veto either.
        (classified.iter().any(output::pilot::offers_unreached_start)
            && analysis::resolve_effective_base(&input.root, None, git_timeout).is_ok())
        .then(|| {
            check_findings_within_deadline(
                CheckedComparison::RepairStart,
                None,
                &input.root,
                None,
                &config,
                spent_timeout_ms.saturating_sub(elapsed_ms(analysis_started)),
            )
        })
        .flatten()
    };
    let refused_starts =
        start_check_findings.map_or_else(std::collections::BTreeSet::new, |findings| {
            let refused = crate::app::task_first::seams_check_refuses_to_start(
                &classified,
                output::pilot::offers_unreached_start,
                &findings,
                &classified,
            );
            if refused.is_empty() || !inventory_was_cut {
                return refused;
            }
            // The start reads the whole inventory, where a second seam on the
            // line can leave the finding naming neither. Without those seams
            // the refusal is not established, so the offer stays.
            seams_beside(
                &input.root,
                &config,
                classified
                    .iter()
                    .filter(|entry| refused.contains(entry.seam.id().as_str())),
                spent_timeout_ms.saturating_sub(elapsed_ms(analysis_started)),
            )
            .map_or_else(std::collections::BTreeSet::new, |beside| {
                crate::app::task_first::seams_check_refuses_to_start(
                    &classified,
                    |entry| refused.contains(entry.seam.id().as_str()),
                    &findings,
                    &beside,
                )
            })
        });
    let current_change = current_change
        .with_check_reads_open(check_reads_open)
        .with_check_reads_withheld_gap(check_reads_withheld_gap);
    let budget_started = Instant::now();
    let mut pilot_budget_info = if options.unbounded_seam_limits {
        None
    } else {
        analysis::apply_pilot_seam_budget(&mut classified, |entry| {
            current_change.keeps_past_budget(entry)
        })?
    };
    // The pilot-scoped default inventory cap (#10726) is the pilot budget cut
    // earlier. Disclose it as the budget, naming `RIPR_PILOT_SEAM_BUDGET`, and
    // not as an inventory cut whose repair route would not lift the budget.
    // The total is the real inventory even when current-change seams folded in
    // past the cap made the budget fire too (its own total then counts the
    // capped inventory plus the folded seams). The population is also not what
    // `ripr check` analyzes, so the snapshot carries no comparable identity,
    // exactly as for a budget cut.
    if !options.unbounded_seam_limits
        && let Some(default_cut) =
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
    if options.unbounded_seam_limits {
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
    let start_gate =
        output::evidence_record::RepairStartVeto::new(Some(&config), Some(&refused_starts));
    let ranked_for_byte_bound = if repo_exposure_byte_budget.is_some() {
        output::pilot::top_actionable_seams(
            &classified,
            usize::MAX,
            Some(&current_change),
            start_gate,
        )
    } else {
        Vec::new()
    };
    let repo_exposure_byte_bound = output::repo_exposure::bound_repo_exposure_seams(
        &classified,
        repo_exposure_byte_budget,
        |entry| current_change.keeps_past_budget(entry),
        &ranked_for_byte_bound,
        start_gate,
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
    let (causal_projection, causal_projection_warning) = match output {
        PilotOutput::Packet => crate::app::causal_projection::CausalDeltaArtifact::load_optional(
            &input.root,
            crate::app::causal_projection::CausalDeltaSubject::checkout_head(&input.root).as_ref(),
        ),
        PilotOutput::Snapshot => (None, None),
    };
    if let Some(warning) = causal_projection_warning {
        eprintln!("{}", terminal_safe(format!("ripr pilot: {warning}")));
    }

    // The existing context is available only for the check-comparable full
    // population. Keep base None, matching pilot's printed after command.
    let snapshot_context = if output == PilotOutput::Snapshot && options.unbounded_seam_limits {
        Some(
            crate::agent::artifact::RepoExposureArtifactContext::for_repo_exposure(
                input.root.clone(),
                input.mode.as_str().to_string(),
                None,
                &config,
            )?
            .with_rust_inventory(
                corpus_key.as_ref(),
                portable_workspace_identity.as_deref(),
                &analyzed_production_files,
            )
            .with_refused_repair_starts(&refused_starts),
        )
    } else if pilot_budget_truncated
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
            .with_rust_inventory(
                corpus_key.as_ref(),
                portable_workspace_identity.as_deref(),
                &analyzed_production_files,
            )
            .with_refused_repair_starts(&refused_starts),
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
        start_gate,
    )?;
    if output == PilotOutput::Snapshot {
        return Ok(());
    }
    let scan_started = Instant::now();
    let python_first_use =
        collect_pilot_python_first_use(&input, &config, current_change.is_working_tree());
    // #3906 / #7665: pilot ranks Rust seams only. Name the languages it did
    // not rank so an empty ranking is never read as a clean result for them;
    // when an enabled supported language is present, the headline names its
    // `ripr check` route instead of "none".
    let python_changed_for_route = crate::output::nested_python_preview::pilot_route_python_paths(
        &input.root,
        &current_change.changed_files(),
    );
    let mut language_routes = output::pilot::PilotLanguageRoutes::from_discovered(
        &input.root,
        !classified.is_empty(),
        config.languages().enabled(),
        config.source_text().is_none(),
        &analysis::workspace_preview_language_files(&input.root),
    );
    if !config
        .languages()
        .enabled()
        .contains(&crate::domain::LanguageId::Python)
    {
        language_routes = language_routes
            .with_python_check_routes_from_change(&input.root, &python_changed_for_route);
    }
    // #20253: judged from what the inventory read, not from which files
    // exist: a stray file outside `src/` is discovered but not analyzed.
    let rust_not_analyzed = output::pilot::RustNotAnalyzed::from_inventory(
        &input.root,
        &config,
        analyzed_production_files.len(),
        classified.len(),
        rust_files.len(),
        generated_skip
            .as_ref()
            .map_or(&[], |skip| skip.paths.as_slice()),
        generated_skip
            .as_ref()
            .map_or(&[], |skip| skip.naming_only_paths.as_slice()),
    );
    let language_routes = language_routes
        .with_unanalyzed(
            analysis::workspace_unanalyzed_source_languages(&input.root),
            !rust_files.is_empty(),
        )
        .with_rust_exclusion(rust_excluded)
        .with_rust_not_analyzed(rust_not_analyzed)
        .with_declined_rust_files(declined_rust_files.clone());
    let language_routes = withhold_check_routes_without_work_tree(language_routes, &input.root);
    let language_routes =
        language_routes.with_unchecked_rust_files(unparsed_rust_files, naming_skip_recovery);
    timings.record("language_scan", scan_started, None);
    let context = output::pilot::PilotSummaryContext {
        root: &input.root,
        config: Some(&config),
        mode: &input.mode,
        config_path: config.source_path(),
        max_seams: options.max_seams,
        timeout_ms: complete_timeout_ms,
        timeout_extension_ms: complete_timeout_extension_ms,
        artifacts: &artifacts,
        python_first_use: python_first_use.as_ref(),
        language_routes: Some(&language_routes),
        current_change: Some(&current_change),
        seam_limit: summary_limit.as_ref(),
        repo_exposure_byte_bound: repo_exposure_byte_bound.as_ref(),
        inventory_evidence_limitations: &inventory_evidence_limitations,
        requested_base: options.base.as_deref(),
        refused_starts: Some(&refused_starts),
    };
    let ts_guidance = output::render::detect_ts_full_repo_guidance_pub(&input.root, &classified);
    let python_guidance =
        output::render::detect_python_repo_exposure_guidance_pub(&input.root, &classified);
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
            start_gate,
        ),
    )?;

    // #16381/#16409: observe the before phase's own dirty-premise preflight
    // (in `ripr check`'s order) once, for every surface, so a printed repair
    // start is preceded by the commit it needs, or withheld with check's
    // advisory where no commit can clear it, and the JSON (stdout and the
    // saved summary alike) withholds `next.repair_command` from the same
    // answer. The renderer asks it only when a start will be printed.
    let output::pilot::PilotSummaries {
        json: summary_json,
        markdown: summary_md,
        terminal,
    } = output::pilot::render_pilot_summaries(&classified, context, true);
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

/// Every seam that shares a line with one of `entries`, those the inventory
/// seam limit cut included (#22136), under the `remaining_ms` left of pilot's
/// deadline. `None` when they could not all be read, which is reported on
/// stderr even under `--quiet`.
fn seams_beside<'a>(
    root: &Path,
    config: &RiprConfig,
    entries: impl Iterator<Item = &'a analysis::ClassifiedSeam>,
    remaining_ms: u64,
) -> Option<Vec<analysis::ClassifiedSeam>> {
    let lines = |seam: &analysis::seams::RepoSeam| {
        seam.span()
            .map_or((seam.display_line(), seam.display_line()), |span| {
                (span.start_line, span.end_line)
            })
    };
    let mut spots = std::collections::BTreeMap::<PathBuf, Vec<(usize, usize)>>::new();
    for entry in entries {
        let file = entry.seam.file();
        spots
            .entry(file.strip_prefix(root).unwrap_or(file).to_path_buf())
            .or_default()
            .push(lines(&entry.seam));
    }
    let files = spots.keys().cloned().collect::<Vec<_>>();
    let (task_root, config) = (root.to_path_buf(), config.clone());
    let result = if remaining_ms == 0 {
        Ok(PilotAnalysisResult::TimedOut)
    } else {
        run_pilot_analysis_with_timeout(
            remaining_ms,
            None,
            || {},
            move || {
                analysis::classify_seams_in_files_at_with_config(
                    &task_root,
                    &config,
                    &files,
                    &files,
                    &|seam| {
                        let (start, end) = lines(seam);
                        let file = seam.file();
                        spots
                            .get(file.strip_prefix(&task_root).unwrap_or(file))
                            .is_some_and(|spots| {
                                spots.iter().any(|(from, to)| start <= *to && *from <= end)
                            })
                    },
                )
            },
        )
    };
    match result {
        Ok(PilotAnalysisResult::Complete(report)) => Some(report.classified),
        Ok(PilotAnalysisResult::TimedOut) | Err(_) => {
            eprintln!(
                "ripr pilot: could not read every gap beside a changed one within its deadline, so a printed repair command may still refuse"
            );
            None
        }
    }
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
) -> (Vec<(PathBuf, analysis::DiffOnlySource)>, bool) {
    if change.changed_rust_files().is_empty() {
        return (Vec::new(), false);
    }
    let files = change.changed_files();
    let missed = || {
        eprintln!(
            "ripr pilot: could not check the current change for build scripts or xtask files within its deadline"
        );
        (Vec::new(), true)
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
        Ok(PilotAnalysisResult::Complete(named)) => (named, false),
        Ok(PilotAnalysisResult::TimedOut) | Err(_) => missed(),
    }
}

/// The default `ripr check` findings for the #15278 follow-up, under the
/// `remaining_ms` left of pilot's deadline. A late or failed check yields
/// `None`, which pilot reports as unconfirmed rather than as agreement. The
/// miss is reported on stderr even under `--quiet`.
fn check_findings_within_deadline(
    comparison: CheckedComparison,
    rescope_check: Option<app::diff_source::DefaultBranchCheck>,
    root: &Path,
    base: Option<&str>,
    config: &RiprConfig,
    remaining_ms: u64,
) -> Option<Vec<crate::domain::Finding>> {
    let missed = || {
        eprintln!(
            "ripr pilot: could not run `ripr check` on {} within its deadline",
            match comparison {
                CheckedComparison::CurrentChange => "the current change",
                CheckedComparison::RepairStart => "the default comparison a repair start uses",
            }
        );
        None
    };
    if remaining_ms == 0 {
        return missed();
    }
    let (root, base, config) = (root.to_path_buf(), base.map(str::to_owned), config.clone());
    match run_pilot_analysis_with_timeout(
        remaining_ms,
        None,
        || {},
        move || {
            app::diff_source::check_for_loaded_change(
                &root,
                base.as_deref(),
                &config,
                rescope_check,
            )
            .map(|output| output.findings)
        },
    ) {
        Ok(PilotAnalysisResult::Complete(findings)) => Some(findings),
        // The start reads no veto from a comparison it cannot make (no default
        // branch, no merge base), so there is nothing to report either.
        Err(_) if comparison == CheckedComparison::RepairStart => None,
        Ok(PilotAnalysisResult::TimedOut) | Err(_) => missed(),
    }
}

/// Which comparison one of pilot's check runs reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckedComparison {
    /// The change pilot reports on.
    CurrentChange,
    /// The default comparison `ripr agent repair` makes for a seam id, when
    /// pilot was given another base (#22136).
    RepairStart,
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
        crate::cli::progress::stderr_interactive(),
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
    canonical_snapshot: bool,
) -> Result<analysis::ClassifiedSeamsReport, String> {
    app::repo_inventory_with_progress(
        sink.map(|sink| &**sink as &dyn crate::app::AnalysisProgressSink),
        || {
            if canonical_snapshot {
                analysis::inventory_classified_seams_report_at_with_config(root, config)
            } else {
                analysis::inventory_pilot_seams_report_at_with_config(root, config, changed_paths)
            }
        },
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
) -> (
    output::pilot::PilotCurrentChange,
    Option<app::diff_source::DefaultBranchCheck>,
) {
    let mut rescope_check = None;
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
                    if input.base.is_none() {
                        rescope_check = app::diff_source::apply_last_commit_fallback(
                            &input.root,
                            &mut loaded,
                            config,
                            git_timeout,
                            None,
                        );
                    }
                    loaded
                })
            }
            .map_err(|err| current_change_unavailable_reason(&err, "git diff failed"))
        })
        .map(|loaded| (loaded.text, loaded.effective_base));
    (
        output::pilot::PilotCurrentChange::from_diff_load(&input.root, loaded)
            .with_working_tree(from_working_tree),
        rescope_check,
    )
}

/// The typed package-scope limitation pilot inherits from the same
/// reverse-dependency producer `ripr check` uses. Pilot's inventory is
/// repo-wide, but its change-first reading is not complete when that producer
/// cannot attribute the changed files under the selected root; an explicit
/// narrow root stays narrow and the limitation carries the recovery instead.
fn pilot_scope_limitations(
    input: &CheckInput,
    change: &output::pilot::PilotCurrentChange,
    rust_enabled: bool,
) -> Result<Vec<output::pilot::PilotScopeLimitation>, String> {
    if !rust_enabled
        || !input.include_unchanged_tests
        || !matches!(
            input.mode.analysis_mode(),
            analysis::AnalysisMode::Draft | analysis::AnalysisMode::Fast
        )
    {
        return Ok(Vec::new());
    }
    let changed_rust_files = change.changed_rust_files();
    if changed_rust_files.is_empty() {
        return Ok(Vec::new());
    }
    let mut changed_package_roots = std::collections::BTreeSet::new();
    let mut unattributed_changed_files = std::collections::BTreeSet::new();
    for path in &changed_rust_files {
        match analysis::package_root(path) {
            Some(root) => {
                changed_package_roots.insert(root);
            }
            None => {
                unattributed_changed_files.insert(analysis::normalize_path(path));
            }
        }
    }
    if changed_package_roots.is_empty() && unattributed_changed_files.is_empty() {
        return Ok(Vec::new());
    }
    let expansion = analysis::reverse_dependent_scope_expansion(
        &input.root,
        &changed_package_roots,
        &unattributed_changed_files,
    );
    Ok(expansion
        .scope_limitation()?
        .map(|limitation| output::pilot::PilotScopeLimitation {
            limitation,
            recovery_root: verified_corrected_pilot_root(&input.root),
        })
        .into_iter()
        .collect())
}

/// A corrected pilot root only when the established implicit-root
/// policy verifies a different ancestor root. The analyzed root is never
/// rewritten: a command built from this fact is guidance the user can choose,
/// not a widening of the current run. Without a lossless ancestor path there
/// is no verified command.
fn verified_corrected_pilot_root(root: &Path) -> Option<PathBuf> {
    let selected = std::fs::canonicalize(root).ok()?;
    let (corrected, _) = super::check::resolve_project_root(root).ok()??;
    let corrected = std::fs::canonicalize(corrected).ok()?;
    corrected.to_str()?;
    if corrected == selected
        || !selected.starts_with(&corrected)
        || !corrected.join("Cargo.toml").is_file()
    {
        return None;
    }
    Some(corrected)
}

/// `ripr check` refuses a root that is not a Git work tree (and a bare
/// repository, or any root when Git is missing), so pilot must not print it as the follow-up there (#15297).
/// Probed only when a route would otherwise print a check command.
fn withhold_check_routes_without_work_tree(
    routes: output::pilot::PilotLanguageRoutes,
    root: &std::path::Path,
) -> output::pilot::PilotLanguageRoutes {
    if !routes.routes.iter().any(|route| route.command.is_some()) {
        return routes;
    }
    match output::pilot::CheckBlocker::probe(root) {
        Some(blocker) => routes.with_check_blocker(root, blocker),
        None => routes,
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
    // #23746: a repeat of one of these with a different value is refused.
    crate::cli::parse::refuse_conflicting_repeats(
        args,
        "pilot",
        &["--base", "--out"],
        &[
            "--root",
            "--mode",
            "--max-seams",
            "--timeout-ms",
            "--format",
        ],
    )?;
    let mut options = PilotOptions {
        root: PathBuf::from("."),
        root_explicit: false,
        base: None,
        out_dir: PathBuf::from(DEFAULT_PILOT_OUT_DIR),
        out_explicit: false,
        mode: Mode::Draft,
        explicit: CheckInputExplicit::default(),
        max_seams: 5,
        timeout_ms: DEFAULT_PILOT_TIMEOUT_MS,
        timeout_explicit: false,
        quiet: false,
        format: PilotStdoutFormat::Human,
        unbounded_seam_limits: false,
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
            "--base" => {
                i += 1;
                options.base = Some(expect_value(args, i, "--base")?.to_string());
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
            "write output {} failed: {err}; {}",
            path.display(),
            crate::atomic_file::write_destination_next_step(&err)
                .unwrap_or("check you can write to that path, then rerun")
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

#[cfg(test)]
#[path = "pilot_tests.rs"]
mod tests;
