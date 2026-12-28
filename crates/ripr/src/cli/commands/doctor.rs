//! Dispatch and environment reporting for `ripr doctor`.
//!
//! This is the CLI adapter layer only. Analysis, evaluation, and rendering
//! semantics live in `crate::app`, `crate::analysis`, and `crate::output`.
//! This module owns argv parsing, probe/report printing, and exit mapping
//! for the doctor command family.

use crate::analysis;
use crate::analysis::cancellation;
use crate::app::{
    AnalysisProgressScope, AnalysisProgressSink, AnalysisProgressStage, Mode, ProgressRun,
};
use crate::cli::CommandError;
use crate::cli::help;
use crate::cli::parse::reconcile_root;
use crate::cli::progress::{CliProgressSink, ProgressPolicy};
use crate::cli::suggest::{unknown_argument, unknown_value};
#[cfg(test)]
use crate::config::language_detection::detect_languages;
use crate::config::language_detection::{
    LanguageDetectionOutcome, detect_languages_with_outcome, is_skipped_walk_dir, is_walkable_dir,
};
use crate::config::{CONFIG_FILE_NAME, DEFAULT_LSP_SEAM_DIAGNOSTICS, RiprConfig};
use crate::domain::{LanguageId, LanguageStatus};
use crate::output;
use crate::process_owner::program_path::{
    judged_exporter_path, path_command, path_lies_under_root, program_name_is_explicit_path,
};
use std::path::{Path, PathBuf};

/// Advisory check name added only when workspace language detection hits its
/// entry budget (#16387). Absent on bounded complete scans, so normal reports
/// stay unchanged.
const LANGUAGE_DETECTION_PARTIAL_CHECK: &str = "language_detection";

/// Advisory check names added when a bounded discovery walk stopped at its
/// entry budget (#16387).
const UNANALYZED_SCAN_PARTIAL_CHECK: &str = "unanalyzed_source_scan";
const CACHE_SIZE_PARTIAL_CHECK: &str = "cache_size";

fn bounded_scan_advisories(environment: &DoctorEnvironment) -> Vec<(&'static str, String)> {
    let budget = crate::config::language_detection::DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES;
    let mut advisories = Vec::new();
    if environment.unanalyzed_partial {
        advisories.push((
            UNANALYZED_SCAN_PARTIAL_CHECK,
            format!(
                "unanalyzed-source scan partial: workspace walk stopped at the entry budget ({budget}); unanalyzed language counts are a lower bound"
            ),
        ));
    }
    if environment.cache_partial {
        advisories.push((
            CACHE_SIZE_PARTIAL_CHECK,
            format!(
                "cache size partial: cache walk stopped at the entry budget ({budget}); the reported cache size is a lower bound"
            ),
        ));
    }
    advisories
}

pub(super) fn language_detection_partial_advisory(
    outcome: &LanguageDetectionOutcome,
) -> Option<String> {
    if !outcome.partial {
        return None;
    }
    Some(format!(
        "language detection partial: workspace walk stopped after {} entries (budget {}); pass `--root <subdir>` or configure `[languages] enabled` in ripr.toml",
        outcome.entries_visited, outcome.entry_budget
    ))
}

/// Root markers determine checks and runtime probes. The broader inventory
/// adds nested package markers for the visible list, tip and budget advisory.
struct DoctorLanguageScan {
    detection: LanguageDetectionOutcome,
    inventory: LanguageDetectionOutcome,
    elapsed: std::time::Duration,
}

impl DoctorLanguageScan {
    fn new(root: &Path) -> Self {
        let started = std::time::Instant::now();
        let detection = detect_languages_with_outcome(root);
        let inventory =
            crate::config::language_detection::doctor_language_inventory(root, &detection);
        Self {
            detection,
            inventory,
            elapsed: started.elapsed(),
        }
    }
}

fn doctor_progress_sink(quiet: bool, json_output: bool) -> Option<CliProgressSink> {
    use std::io::IsTerminal;
    if crate::cli::progress::progress_silenced(quiet, json_output) {
        return None;
    }
    Some(CliProgressSink::for_stderr(
        std::io::stderr().is_terminal(),
        ProgressPolicy::STANDARD,
    ))
}

fn check_doctor_cancelled() -> Result<(), CommandError> {
    if cancellation::checkpoint().is_err() {
        return Err(CommandError::Interrupted(
            "doctor interrupted; rerun the same command when ready.".to_string(),
        ));
    }
    Ok(())
}

pub(in crate::cli) fn doctor(args: &[String]) -> Result<(), CommandError> {
    let mut json_output = false;
    let mut timings = false;
    let mut quiet = false;
    let mut profile = output::doctor::DoctorProfile::Analysis;
    let mut root: Option<String> = None;
    let mut arguments = args.iter();
    while let Some(arg) = arguments.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                help::print_doctor_help();
                return Ok(());
            }
            "--json" => json_output = true,
            // #9807: timing fields are volatile, so the default `--json`
            // document omits them and stays byte-stable across runs;
            // `--timings` restores the pre-#9807 projection.
            "--timings" => timings = true,
            // #16387: suppress stderr progress lines, matching `pilot`.
            "--quiet" => quiet = true,
            "--profile" => {
                profile = match arguments.next().map(String::as_str) {
                    Some("analysis") => output::doctor::DoctorProfile::Analysis,
                    Some("source-build") => output::doctor::DoctorProfile::SourceBuild,
                    Some(other) => {
                        return Err(CommandError::from(unknown_value(
                            "doctor profile",
                            other,
                            &["analysis", "source-build"],
                        )));
                    }
                    None => {
                        return Err(CommandError::from(crate::cli::parse::missing_value(
                            "--profile",
                        )));
                    }
                };
            }
            "--root" => {
                let value = match arguments.next().map(String::as_str) {
                    // A known doctor flag in the value position means the
                    // root was omitted; consuming it ran the report against a
                    // directory named after the flag (#4318 review). The
                    // pre-#4318 parser answered `missing value for --root`
                    // here. Other dash-prefixed paths stay legitimate values.
                    Some(
                        "--help" | "-h" | "--json" | "--timings" | "--quiet" | "--profile"
                        | "--root",
                    ) => {
                        return Err(CommandError::from(crate::cli::parse::missing_value(
                            "--root",
                        )));
                    }
                    Some(value) => value,
                    None => {
                        return Err(CommandError::from(crate::cli::parse::missing_value(
                            "--root",
                        )));
                    }
                };
                // #4318: a known doctor flag in the value position means the
                // root was omitted; consuming it ran the report against a
                // directory named after the flag (#4318 review). The
                // pre-#4318 parser answered `missing value for --root`
                // here. Other dash-prefixed paths stay legitimate values.
                // #9008/#10542: a second `--root` reconciles instead of
                // refusing blindly — an identical repeat is absorbed for
                // scripted double-root invocations, a conflicting value is
                // a usage error naming both values.
                let reconciled = reconcile_root(
                    Path::new(root.as_deref().unwrap_or(".")),
                    root.is_some(),
                    value,
                    "doctor",
                )?;
                root = Some(reconciled.display().to_string());
            }
            other if other.starts_with('-') => {
                return Err(CommandError::from(unknown_argument("doctor", other)));
            }
            other => {
                return Err(CommandError::from(format!(
                    "doctor does not accept positional arguments; got {other:?}; pass the workspace root with `--root <path>`. Run `ripr doctor --help`."
                )));
            }
        }
    }
    let root_explicit = root.is_some();
    let mut root = root.map_or_else(|| PathBuf::from("."), PathBuf::from);
    // #15304: diagnose the root `ripr check` would analyze from here. Without
    // `--root`, check widens to the enclosing workspace, package or Git top
    // level (#4610, #8767), so a doctor that stayed at the invocation
    // directory detected languages and suggested an `enabled` list for a
    // tree check never analyzes. The shared resolver prints the same stderr
    // disclosure as check; `--root .` still diagnoses this directory alone.
    if let Err(error) = super::check::resolve_implicit_command_root(&mut root, root_explicit) {
        // Doctor diagnoses rather than refuses: report on the current
        // directory, whose own checks name what is wrong with it.
        eprintln!(
            "{}",
            crate::output::human::terminal_safe(format!(
                "ripr: could not resolve the root `ripr check` would analyze ({error}); diagnosing the current directory"
            ))
        );
        root = PathBuf::from(".");
    }
    // #8540: one clock for the whole run, shared by both surfaces, so the
    // total the human screen prints is the total the JSON document carries.
    let run_started = std::time::Instant::now();
    // #16387: per-phase stderr progress matching `pilot`, suppressed by
    // `--quiet` / `RIPR_QUIET` (and silent on non-TTY `--json` unless
    // `RIPR_PROGRESS` opts in).
    let progress_sink = doctor_progress_sink(quiet, json_output);
    let progress_ref = progress_sink
        .as_ref()
        .map(|sink| sink as &dyn AnalysisProgressSink);
    let mut progress = ProgressRun::new(progress_ref, AnalysisProgressScope::Repo);
    progress.emit(AnalysisProgressStage::LoadingInput);
    check_doctor_cancelled()?;

    // Share root detection between JSON and human output. `--json` used to branch
    // away before any of the environment facts were gathered, so the machine
    // surface reported none of them (#5214).
    let scan = DoctorLanguageScan::new(&root);
    check_doctor_cancelled()?;
    let detected = &scan.detection.languages;
    progress.emit(AnalysisProgressStage::Analyzing);

    if json_output {
        let result = doctor_json(&root, profile, &scan, run_started, timings, &mut progress);
        if let Some(sink) = &progress_sink {
            match &result {
                Ok(()) => sink.commit_success(),
                // #20301: failed checks are a completed diagnosis the
                // document already carries, not a crashed run.
                Err(CommandError::Decision(_)) => {
                    AnalysisProgressSink::user_fixable_failure(sink);
                }
                Err(_) => {}
            }
        }
        return result;
    }

    // Human-readable path. Gather every typed fact first, then project a
    // compact screen (or the verbose full screen). Printing while probing
    // used to bury failures under later passing checks (#8168).
    let core_evaluation = output::doctor::evaluate_doctor_core_for_detection(
        &root,
        detected,
        scan.detection.partial,
        profile,
    );
    check_doctor_cancelled()?;
    let mut report = core_evaluation.report;
    if let Some(advisory) = language_detection_partial_advisory(&scan.inventory) {
        report.add_advisory_check(LANGUAGE_DETECTION_PARTIAL_CHECK, advisory);
    }
    let mut ok = matches!(report.status, output::doctor::DoctorStatus::Pass);
    let enabled_languages = enabled_languages(&core_evaluation.config);
    let environment = DoctorEnvironment::probe(
        &root,
        &scan,
        &core_evaluation.config,
        core_evaluation.nested_cargo_manifest,
    );
    check_doctor_cancelled()?;
    for (name, advisory) in bounded_scan_advisories(&environment) {
        report.add_advisory_check(name, advisory);
    }
    report.segments = environment.facts.segments.clone();
    let binary = output::doctor_binary::probe_binary_identity(&root);
    record_mcp_checks(&root, &binary, &mut report);
    add_language_runtime_probes(
        &root,
        detected,
        &enabled_languages,
        &mut report,
        false,
        probe_runtime,
    );
    // Probed once, so every line of the screen reads the same answer.
    if output::doctor::DoctorFirstCommand::resolve_for_report(&report, || false)
        == output::doctor::DoctorFirstCommand::NoDefaultBase
    {
        report.no_default_base = Some(analysis::no_default_base_step(
            &root,
            Some(output::doctor::DOCTOR_TOOL_TIMEOUT),
        ));
    }
    check_doctor_cancelled()?;
    for name in ["root_directory", "cargo_toml", "git_repository"] {
        if check_named(&report, name).is_none() {
            ok = false;
        }
    }
    for tool in output::doctor::DOCTOR_TOOLS {
        if check_named(&report, &format!("tool_{tool}")).is_none() {
            ok = false;
        }
    }
    // A signal after the last probe must not print a complete-looking
    // report and then exit 130 through the interrupt wrapper (#17168
    // review): check once more before rendering either surface.
    check_doctor_cancelled()?;
    let passed = ok && report.status == output::doctor::DoctorStatus::Pass;
    report.elapsed_ms = Some(run_started.elapsed().as_millis() as u64);
    progress.emit(AnalysisProgressStage::BuildingOutput);
    let screen = render_doctor_human_screen(DoctorHumanScreen {
        root: &root,
        profile,
        report: &report,
        config: &core_evaluation.config,
        environment: &environment,
        binary: &binary,
        verbose: crate::is_verbose(),
        passed,
    })
    .join("\n");
    // Rendering can still run a Git status probe to choose the next command,
    // and a cancelled probe degrades to "unknown" there instead of failing.
    // Check again at the publication boundary so an interrupted run prints
    // nothing rather than a passing screen followed by exit 130 (#17168
    // review).
    check_doctor_cancelled()?;
    // The shared styling policy (ADR 0029), env-driven on this surface:
    // doctor's status glyphs are ripr-owned line starts.
    let screen = {
        let choice = std::env::var("RIPR_COLOR")
            .map(|value| crate::output::style::ColorChoice::parse(&value))
            .unwrap_or_default();
        let enabled = choice.enabled_for_stdout();
        crate::output::style::style_human_report(&screen, enabled)
    };
    println!("{screen}");
    progress.complete();
    // The sink holds the completed terminal until success is committed; a
    // passing run that never commits drops into a `failed` projection
    // (#17168 review). Failed checks are a completed diagnosis whose `!`
    // lines are already on the screen, so the held terminal is discarded
    // instead of projecting `ripr progress: failed` under them (#20301).
    if let Some(sink) = &progress_sink {
        if passed {
            sink.commit_success();
        } else {
            AnalysisProgressSink::user_fixable_failure(sink);
        }
    }

    if passed {
        Ok(())
    } else {
        // #5102: the diagnosis completed and produced its report, so failed
        // checks are a typed decision (exit 3), not could-not-complete (2).
        Err(CommandError::Decision("doctor found issues".to_string()))
    }
}

/// Typed JSON doctor output. Carries the same environment facts as the human
/// screen as typed fields: every value below comes from one
/// [`DoctorEnvironment`] probe that the human path also reads, so `--json` is
/// not a second, thinner report (#5214).
fn doctor_json(
    root: &Path,
    profile: output::doctor::DoctorProfile,
    scan: &DoctorLanguageScan,
    run_started: std::time::Instant,
    timings: bool,
    progress: &mut ProgressRun<'_>,
) -> Result<(), CommandError> {
    let detected = &scan.detection.languages;
    let evaluation = output::doctor::evaluate_doctor_core_for_detection(
        root,
        detected,
        scan.detection.partial,
        profile,
    );
    check_doctor_cancelled()?;
    let mut report = evaluation.report;
    if let Some(advisory) = language_detection_partial_advisory(&scan.inventory) {
        report.add_advisory_check(LANGUAGE_DETECTION_PARTIAL_CHECK, advisory);
    }
    let binary = output::doctor_binary::probe_binary_identity(root);
    record_mcp_checks(root, &binary, &mut report);
    report.binary = Some(binary);
    let enabled_languages = enabled_languages(&evaluation.config);
    add_language_runtime_probes(
        root,
        detected,
        &enabled_languages,
        &mut report,
        false,
        probe_runtime,
    );
    check_doctor_cancelled()?;
    if let Some(advisory) = generated_workflow_advisory(root) {
        report.add_advisory_check("generated_workflow", advisory);
    }
    let environment = DoctorEnvironment::probe(
        root,
        scan,
        &evaluation.config,
        evaluation.nested_cargo_manifest,
    );
    check_doctor_cancelled()?;
    for (name, advisory) in bounded_scan_advisories(&environment) {
        report.add_advisory_check(name, advisory);
    }
    report.apply_environment(environment.facts);
    if profile == output::doctor::DoctorProfile::SourceBuild
        && let Some(advisory) = linker_temp_redirect_advisory(root)
    {
        report.add_advisory_check("linker_temp_redirect", advisory);
    }
    report.attach_canonical_next_action(root);
    // Same pre-render cancellation rule as the human surface: no complete
    // JSON document for a run the user already interrupted (#17168 review).
    check_doctor_cancelled()?;
    report.elapsed_ms = Some(run_started.elapsed().as_millis() as u64);
    progress.emit(AnalysisProgressStage::BuildingOutput);
    // #9807: timing fields are volatile, so the default `--json` document
    // renders without them and stays byte-stable across runs that changed
    // nothing; `--timings` restores the full projection.
    if timings {
        println!("{}", report.render_json()?);
    } else {
        println!("{}", report.render_json_stable()?);
    }
    progress.complete();
    // #5102: a rendered report with failed checks is a completed typed
    // answer (exit 3); render failures above stay could-not-complete (2).
    output::doctor::doctor_report_result(&report).map_err(CommandError::Decision)
}

/// The run's environment facts, plus the one input the human enablement tip
/// needs that is not part of the JSON document.
///
/// The typed facts live in one owner
/// ([`output::doctor::DoctorEnvironmentFacts`]) that both surfaces read, so a
/// fact cannot be printed for a user and missing from the machine document.
/// Check status and exit code come from the checks themselves. The human tip
/// uses these environment facts to suggest configuration changes.
struct DoctorEnvironment {
    facts: output::doctor::DoctorEnvironmentFacts,
    preview_enablement: Option<PreviewEnablement>,
    /// The unanalyzed-source scan stopped at its entry budget, so its
    /// counts are a lower bound (#16387).
    unanalyzed_partial: bool,
    /// The cache-size walk stopped at its entry budget (#16387).
    cache_partial: bool,
}

impl DoctorEnvironment {
    fn probe(
        root: &Path,
        scan: &DoctorLanguageScan,
        config: &Result<RiprConfig, String>,
        nested_cargo_manifest: bool,
    ) -> Self {
        let loaded = config.as_ref().ok();
        let listed = &scan.inventory.languages;
        let preview_enablement = preview_languages_to_enable(root, listed, config);
        // #8540 follow-up: each expensive computation is timed where it runs
        // and named after itself, so the segment list can explain the run
        // total alongside the timed checks and probes.
        let mut segments = vec![output::doctor::DoctorSegmentTiming {
            name: "language_detection".to_string(),
            elapsed_ms: scan.elapsed.as_millis() as u64,
        }];
        let segment_started = std::time::Instant::now();
        let (unanalyzed_source_languages, unanalyzed_partial) = unanalyzed_language_entries(root);
        segments.push(output::doctor::DoctorSegmentTiming {
            name: "unanalyzed_source_scan".to_string(),
            elapsed_ms: segment_started.elapsed().as_millis() as u64,
        });
        let segment_started = std::time::Instant::now();
        let perl_cache_dir = loaded.and_then(|config| config.perl().cache_dir());
        let cache = cache_status(root, perl_cache_dir);
        segments.push(output::doctor::DoctorSegmentTiming {
            name: "cache_status".to_string(),
            elapsed_ms: segment_started.elapsed().as_millis() as u64,
        });
        let segment_started = std::time::Instant::now();
        let (test_surfaces, perl_counts) = detect_test_surfaces(root, &scan.detection.languages);
        segments.push(output::doctor::DoctorSegmentTiming {
            name: "test_surfaces".to_string(),
            elapsed_ms: segment_started.elapsed().as_millis() as u64,
        });
        let segment_started = std::time::Instant::now();
        let perl_preview = perl_counts.map(|counts| probe_perl_preview(root, loaded, counts));
        segments.push(output::doctor::DoctorSegmentTiming {
            name: "perl_preview".to_string(),
            elapsed_ms: segment_started.elapsed().as_millis() as u64,
        });
        let cache_partial = cache.size_partial;
        Self {
            facts: output::doctor::DoctorEnvironmentFacts {
                detected_languages: detected_language_entries(
                    &listed_languages(
                        listed,
                        nested_cargo_manifest,
                        loaded.is_some_and(|config| config.source_text().is_none()),
                    ),
                    loaded.map(|config| config.languages().enabled()),
                    loaded.is_some_and(|config| config.source_text().is_none()),
                ),
                unanalyzed_source_languages,
                preview_language_gaps: preview_language_gaps(preview_enablement.as_ref()),
                config_defaults: config_defaults(config),
                cache,
                test_surfaces,
                perl_preview,
                segments,
            },
            preview_enablement,
            unanalyzed_partial,
            cache_partial,
        }
    }
}

/// The languages the detected-languages line and JSON list: the shallow
/// package inventory, plus Rust when the `cargo_toml` check credited a crate below
/// the root and the scan named another language (#17341). `ripr check`
/// analyzes that nested Rust under the default enablement, so a line naming
/// only Python beside a passing `Cargo.toml found at safetensors/Cargo.toml`
/// contradicts itself. The same holds for an empty scan without a `ripr.toml`
/// (#21034); with one, the line names the configured languages instead (#15195).
/// Only the listing changes: scope, probes
/// and tips keep their separate inputs.
fn listed_languages(
    detected: &[LanguageId],
    nested_cargo_manifest: bool,
    built_in_config: bool,
) -> Vec<LanguageId> {
    let mut listed = detected.to_vec();
    if nested_cargo_manifest
        && (built_in_config || !listed.is_empty())
        && !listed.contains(&LanguageId::Rust)
    {
        // Rust first, matching `detect_languages` order.
        listed.insert(0, LanguageId::Rust);
    }
    listed
}

/// `auto_defaulted` is true when no `ripr.toml` was loaded, so the enabled list
/// is the built-in default plus project-marker detection. Python and TypeScript
/// are the languages that detection can enable; reporting them as explicitly
/// configured would hide that origin, so they resolve with an unspecified
/// intent and the when-detected policy (`auto_detected_enabled`).
fn detected_language_entries(
    detected: &[LanguageId],
    enabled: Option<&[LanguageId]>,
    auto_defaulted: bool,
) -> Vec<output::doctor::DoctorDetectedLanguage> {
    use crate::domain::language_availability::availability_report_for_detected;
    detected
        .iter()
        .map(|id| {
            // JavaScript is analyzed by the `typescript` entry (and
            // `javascript` is accepted as its alias), so enablement is read
            // through the same
            // mapping the gaps path uses. `None` (no loaded configuration)
            // stays unknown rather than reading as disabled.
            let enabled_in_config = enabled.map(|list| list.contains(&config_entry(*id)));
            let report = availability_report_for_detected(*id, 0, enabled, auto_defaulted);
            output::doctor::DoctorDetectedLanguage {
                language: id.as_str().to_string(),
                status: language_status(*id),
                adapter_available: id.is_available(),
                enabled: enabled_in_config,
                // Unloaded configuration leaves enablement unknown; the resolver
                // has no unknown state, so publish none rather than a definite
                // `not_enabled` plus an enable step the config may already satisfy.
                availability_state: enabled_in_config.map(|_| report.state.as_str()),
                remediation: if enabled_in_config.is_some() {
                    report.remediation
                } else {
                    Vec::new()
                },
            }
        })
        .collect()
}

fn unanalyzed_language_entries(
    root: &Path,
) -> (Vec<output::doctor::DoctorUnanalyzedLanguage>, bool) {
    let (counts, partial) = crate::analysis::workspace_unanalyzed_source_languages_bounded(
        root,
        crate::config::language_detection::DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES,
    );
    let entries = counts
        .into_iter()
        .map(
            |(language, file_count)| output::doctor::DoctorUnanalyzedLanguage {
                language: language.to_string(),
                file_count,
            },
        )
        .collect();
    (entries, partial)
}

/// The enablement tip's payload as typed data: which `[languages] enabled`
/// entry to add, and which detected source it analyzes. They differ for a
/// JavaScript-only workspace, which the `typescript` entry analyzes.
fn preview_language_gaps(
    enablement: Option<&PreviewEnablement>,
) -> Vec<output::doctor::DoctorPreviewLanguageGap> {
    let Some(enablement) = enablement else {
        return Vec::new();
    };
    enablement
        .gaps
        .iter()
        .map(|gap| output::doctor::DoctorPreviewLanguageGap {
            config_entry: gap.entry.as_str().to_string(),
            detected_language: gap.label.clone(),
        })
        .collect()
}

/// The effective configuration defaults, or `None` when the configuration could
/// not be loaded. The load error itself stays on the `config` check, redacted
/// for the JSON surface (RIPR-SPEC-0007).
fn config_defaults(
    config: &Result<RiprConfig, String>,
) -> Option<output::doctor::DoctorConfigDefaults> {
    let config = config.as_ref().ok()?;
    Some(output::doctor::DoctorConfigDefaults {
        source_path: config.source_path().map(output::path::human_path),
        analysis_mode: config
            .analysis()
            .mode()
            .map(Mode::as_str)
            .unwrap_or_else(|| Mode::Draft.as_str())
            .to_string(),
        lsp_seam_diagnostics: config
            .lsp()
            .seam_diagnostics()
            .unwrap_or(DEFAULT_LSP_SEAM_DIAGNOSTICS),
        suppressions_path: config.suppressions().display_path(),
        bun_ub_profile_configured: config.profiles().bun_ub().is_some(),
        bun_ub_test_roots: config
            .profiles()
            .bun_ub()
            .map(|profile| profile.test_roots().to_vec())
            .unwrap_or_default(),
        bun_ub_bridge_hints: config
            .profiles()
            .bun_ub()
            .map(|profile| profile.display_bridge_hints()),
    })
}

/// The seam cache doctor will use for `root`, with its measured size. The
/// artifact-ignore and artifact-tracking probes cover every root ripr's
/// writers actually use — the default `target/ripr`, a relocated
/// `RIPR_CACHE_DIR` base inside the repository, and a configured
/// `[perl].cache_dir` — not just the default location (#8751).
fn cache_status(root: &Path, perl_cache_dir: Option<&Path>) -> output::doctor::DoctorCacheStatus {
    let cache_dir = analysis::seam_cache::cache_base_dir(root);
    let relocated =
        std::env::var(analysis::seam_cache::CACHE_DIR_ENV).is_ok_and(|v| !v.trim().is_empty());
    let (size_bytes, size_partial) = dir_size_bytes_bounded(
        &cache_dir,
        crate::config::language_detection::DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES,
    );
    let artifact_roots = analysis::ripr_artifact_roots(root, &cache_dir, perl_cache_dir);
    let artifact_ignore = artifact_ignore_verdict(root, &artifact_roots);
    output::doctor::DoctorCacheStatus {
        cache_dir: output::path::human_path(&cache_dir),
        relocated_by_env: relocated,
        size_bytes,
        size_partial,
        size_display: format_bytes(size_bytes),
        artifact_ignore,
        artifact_tracking: ripr_artifact_tracking(root, &artifact_roots),
    }
}

fn enabled_languages(config: &Result<RiprConfig, String>) -> Vec<LanguageId> {
    config
        .as_ref()
        .map(|config| config.languages().enabled().to_vec())
        .unwrap_or_default()
}

/// Names a project file whose ripr settings ripr never reads, so the user is
/// told why their config is ignored. ripr reads `ripr.toml` only.
///
/// A project manifest is a file the checkout controls, so it is read only
/// when it is a regular file: a FIFO named `pyproject.toml` or
/// `package.json` would block the doctor on `open` forever (#19217). An
/// unreadable manifest reads as absent, exactly as an empty one does.
fn ignored_config_source(root: &Path) -> Option<&'static str> {
    let pyproject =
        crate::bounded_input::read_metadata_toml(root.join("pyproject.toml")).unwrap_or_default();
    if pyproject.lines().any(|line| {
        let line = line.trim();
        line.starts_with("[tool.ripr]") || line.starts_with("[tool.ripr.")
    }) {
        return Some("pyproject.toml [tool.ripr]");
    }
    let package = crate::bounded_input::read_repository_artifact(root.join("package.json"))
        .unwrap_or_default();
    let has_key = serde_json::from_str::<serde_json::Value>(&package)
        .ok()
        .is_some_and(|value| value.get("ripr").is_some_and(|ripr| !ripr.is_null()));
    has_key.then_some("package.json \"ripr\" key")
}

fn push_ignored_config_hint(lines: &mut Vec<String>, root: &Path) {
    if let Some(source) = ignored_config_source(root) {
        lines.push(format!(
            "- Hint: ripr reads only {CONFIG_FILE_NAME}; {source} is ignored."
        ));
        lines.push(format!(
            "- Move the settings into {CONFIG_FILE_NAME} (`ripr init` writes one)."
        ));
    }
}

fn check_named<'a>(
    report: &'a output::doctor::DoctorReport,
    name: &str,
) -> Option<&'a output::doctor::DoctorCheck> {
    report.checks.iter().find(|check| check.name == name)
}

/// Default human doctor must fit one 80x24 screen (#8168).
#[cfg(test)]
const DOCTOR_HUMAN_SCREEN_BUDGET: usize = 24;

struct DoctorHumanScreen<'a> {
    root: &'a Path,
    profile: output::doctor::DoctorProfile,
    report: &'a output::doctor::DoctorReport,
    config: &'a Result<RiprConfig, String>,
    environment: &'a DoctorEnvironment,
    binary: &'a output::doctor_binary::DoctorBinaryIdentity,
    verbose: bool,
    passed: bool,
}

fn doctor_profile_name(profile: output::doctor::DoctorProfile) -> &'static str {
    match profile {
        output::doctor::DoctorProfile::Analysis => "analysis",
        output::doctor::DoctorProfile::SourceBuild => "source-build",
    }
}

fn split_state_and_fix(evidence: &str) -> (&str, Option<&str>) {
    match evidence.split_once("; ") {
        Some((state, fix)) if !fix.is_empty() => (state, Some(fix)),
        _ => (evidence, None),
    }
}

fn display_text(value: &str) -> String {
    crate::terminal_text::single_line(value)
}

fn display_path(path: &Path) -> String {
    display_text(&output::path::human_path(path))
}

fn failure_block(evidence: &str) -> Vec<String> {
    let (state, fix) = split_state_and_fix(evidence);
    let mut lines = vec![format!("! {}", display_text(state))];
    if let Some(fix) = fix.or_else(|| tool_probe_renderer_fix(state)) {
        lines.push(format!("  Fix: {}", display_text(fix)));
    }
    lines
}

/// Renderer-only repair for tool-probe Fail evidence that has no `; ` clause.
/// JSON evidence stays the producer string; these are not missing-tool
/// install cases.
fn tool_probe_renderer_fix(evidence: &str) -> Option<&'static str> {
    output::doctor::DOCTOR_TOOLS.iter().find_map(|tool| {
        let rest = evidence.strip_prefix(tool)?;
        if rest.starts_with(" --version failed") {
            Some(
                "the binary on PATH ran but `--version` failed; repair or replace it so the probe can succeed",
            )
        } else if rest.starts_with(" timed out after") {
            Some(
                "retry after reducing load, or repair the binary on PATH so `--version` answers in time",
            )
        } else if rest.starts_with(" could not be launched") {
            Some("repair permissions or replace the binary on PATH so doctor can spawn it")
        } else if rest.starts_with(" could not be waited on") {
            Some("retry the probe; doctor could not confirm the process ended")
        } else {
            None
        }
    })
}

/// The shared reason of a skipped Rust check whose root is not a Rust
/// project (`<tool> check skipped: Rust not detected ...` or `Rust is not
/// enabled ...`), so the printer can say it once. Other skip reasons (an
/// unusable root) keep their per-check lines.
fn rust_scope_skip_reason(evidence: &str) -> Option<&str> {
    let (_, reason) = evidence.split_once(" check skipped: ")?;
    (reason.starts_with("Rust not detected") || reason.starts_with("Rust is not enabled"))
        .then_some(reason)
}

/// Plain wording for the analysis-profile cargo/rustc notes on the compact
/// screen (#10696). The JSON evidence keeps the producer string; this only
/// rewrites the two known `<state>; <effect>; project verification ...`
/// shapes and passes anything else through unchanged.
fn plain_toolchain_note(text: &str) -> String {
    const BUILD_TAIL: &str = "; project verification and source builds require their own toolchain";
    let Some(head) = text.strip_suffix(BUILD_TAIL) else {
        return text.to_string();
    };
    let Some((state, effect)) = head.split_once("; ") else {
        return text.to_string();
    };
    let state = state.replace(" timed out after ", " did not answer within ");
    if effect.contains("does not run rustc") {
        format!("{state}. ripr does not need rustc to analyze your code; your own builds do.")
    } else if effect.contains("cargo metadata") {
        format!(
            "{state}. ripr still analyzes, but skips test-target details that need `cargo metadata`; your own builds need cargo."
        )
    } else {
        text.to_string()
    }
}

fn compact_tilde_line(text: &str) -> String {
    format!("~ {}", display_text(text))
}

fn runtime_failure_block(probe: &output::doctor::DoctorRuntimeProbe) -> Vec<String> {
    vec![
        format!(
            "! {} verify-route runtime: {}",
            probe.language,
            display_text(&probe.evidence)
        ),
        format!("  Fix: {}", display_text(&probe.hint)),
    ]
}

fn primary_runtime_probe(probe: &output::doctor::DoctorRuntimeProbe) -> bool {
    primary_runtime(&probe.language).is_some_and(|(tool, _)| tool == probe.tool)
}

/// The verify-command dependency probes: pytest when Python is in scope, and
/// installed `node_modules` for a JavaScript/TypeScript package root.
fn pytest_runtime_probe(probe: &output::doctor::DoctorRuntimeProbe) -> bool {
    (probe.language == "python" && probe.tool == "pytest") || probe.tool == NODE_MODULES_PROBE
}

fn join_compact(label: &str, parts: &[String]) -> Option<String> {
    if parts.is_empty() {
        return None;
    }
    Some(format!("✓ {label}: {}", parts.join(" · ")))
}

/// The ` in 4.9s (slowest: tool_cargo 3.1s)` suffix for the final doctor
/// line (#8540). Empty when the report carries no measured total, so
/// un-timed reports render exactly as before.
fn doctor_timing_suffix(report: &output::doctor::DoctorReport) -> String {
    let Some(total) = report.elapsed_ms else {
        return String::new();
    };
    match report.slowest_measured() {
        Some((name, ms)) => format!(
            " in {} (slowest: {name} {})",
            doctor_duration(total),
            doctor_duration(ms)
        ),
        None => format!(" in {}", doctor_duration(total)),
    }
}

fn doctor_duration(elapsed_ms: u64) -> String {
    if elapsed_ms < 1_000 {
        format!("{elapsed_ms}ms")
    } else {
        format!("{:.1}s", elapsed_ms as f64 / 1_000.0)
    }
}

fn render_doctor_human_screen(screen: DoctorHumanScreen<'_>) -> Vec<String> {
    let DoctorHumanScreen {
        root,
        profile,
        report,
        config,
        environment,
        binary,
        verbose,
        passed,
    } = screen;
    let mut lines = Vec::new();
    lines.push(format!(
        "ripr doctor ({}) · ripr {}",
        doctor_profile_name(profile),
        report.ripr_version
    ));
    // The build minimum is ripr's own source-build requirement (#10696); it
    // stays in the JSON report, not on the first screen.
    lines.push(format!("Root: {}", display_path(root)));
    lines.push(String::new());

    // Failures first, each with its own fix line (#8168).
    for name in ["root_directory", "cargo_toml", "git_repository"] {
        match check_named(report, name) {
            Some(check) if check.status == output::doctor::DoctorCheckStatus::Fail => {
                let evidence = check.evidence.as_deref().unwrap_or(check.name.as_str());
                lines.extend(failure_block(evidence));
            }
            None => lines.push(format!("! missing doctor core check: {name}")),
            Some(_) => {}
        }
    }
    // #14114: `ripr check` refuses this root's output location, so the
    // cache lines below would describe a run that cannot happen.
    let output_location_refused = match check_named(report, output::doctor::OUTPUT_LOCATION_CHECK) {
        Some(check) if check.status == output::doctor::DoctorCheckStatus::Fail => {
            let evidence = check.evidence.as_deref().unwrap_or(check.name.as_str());
            lines.extend(failure_block(evidence));
            true
        }
        _ => false,
    };
    if let Some(language) = report.uncompiled_detected_language
        && let Err(err) = config
    {
        // #20845: no `ripr.toml` exists, so no file is named as invalid.
        let feature = language.required_feature();
        lines.push(format!(
            "! Config: this ripr binary was built without Cargo feature `{feature}`"
        ));
        lines.push(format!(
            "  Fix: {}, then rerun `ripr doctor`",
            language.unavailable_adapter_recovery()
        ));
        lines.push(format!(
            "- No {CONFIG_FILE_NAME} was found; this is not an error in a config file."
        ));
        for error in crate::config::config_error_display_lines(err, verbose) {
            lines.push(format!("  error: {}", display_text(&error)));
        }
        push_ignored_config_hint(&mut lines, root);
    } else if let Err(err) = config {
        let path = display_path(&root.join(CONFIG_FILE_NAME));
        lines.push(format!("! Config: invalid {CONFIG_FILE_NAME}"));
        lines.push(format!(
            "  Fix: correct {path} so it loads, then rerun `ripr doctor`"
        ));
        lines.push(format!("- Config path: {path}"));
        for error in crate::config::config_error_display_lines(err, verbose) {
            lines.push(format!("  error: {}", display_text(&error)));
        }
    }
    if let Ok(loaded) = config {
        for warning in &loaded.load_warnings {
            lines.push(compact_tilde_line(warning));
        }
    }
    for tool in output::doctor::DOCTOR_TOOLS {
        let name = format!("tool_{tool}");
        match check_named(report, &name) {
            Some(check) if check.status == output::doctor::DoctorCheckStatus::Fail => {
                let evidence = check.evidence.as_deref().unwrap_or(check.name.as_str());
                lines.extend(failure_block(evidence));
            }
            None => lines.push(format!("! missing doctor core check: {name}")),
            Some(_) => {}
        }
    }
    for probe in &report.runtime_probes {
        if probe.required && probe.status == output::doctor::DoctorStatus::Fail {
            lines.extend(runtime_failure_block(probe));
        }
    }

    // Advisories that are themselves the repair signal stay on the compact
    // screen: unborn HEAD, generated workflow, cache, linker temp, PATH
    // substitution.
    if let Some(check) = check_named(report, "git_head") {
        let evidence = check.evidence.as_deref().unwrap_or(check.name.as_str());
        if check.status == output::doctor::DoctorCheckStatus::Fail {
            lines.extend(failure_block(evidence));
        } else {
            lines.push(compact_tilde_line(evidence));
        }
    }
    for check in ["git_default_base", "git_base", "git_origin_head"]
        .into_iter()
        .filter_map(|name| check_named(report, name))
    {
        let evidence = check.evidence.as_deref().unwrap_or(check.name.as_str());
        if check.status == output::doctor::DoctorCheckStatus::Pass {
            lines.push(format!("✓ {}", display_text(evidence)));
        } else {
            lines.push(compact_tilde_line(evidence));
        }
    }
    if let Some(check) = check_named(report, "git_operation") {
        let evidence = check.evidence.as_deref().unwrap_or(check.name.as_str());
        lines.push(compact_tilde_line(evidence));
    }
    if let Some(check) = check_named(report, LANGUAGE_DETECTION_PARTIAL_CHECK) {
        let evidence = check.evidence.as_deref().unwrap_or(check.name.as_str());
        lines.push(compact_tilde_line(evidence));
    }
    if let Some(advisory) = generated_workflow_advisory(root) {
        lines.push(compact_tilde_line(&format!(
            "Generated workflow: {advisory}"
        )));
    }
    if profile == output::doctor::DoctorProfile::SourceBuild
        && let Some(advisory) = linker_temp_redirect_advisory(root)
    {
        lines.push(compact_tilde_line(&advisory));
    }
    for warning in &binary.warnings {
        // #10347: a config that launches `ripr` by name with no `ripr` on PATH
        // is an advisory repair signal, spelled like the other `~` advisories.
        if binary.compact_path_advisory() == Some(warning.as_str()) {
            lines.push(compact_tilde_line(warning));
        } else {
            lines.push(format!("- warning: {}", display_text(warning)));
        }
    }

    // Compact passing groups, then leftover skip/advisory lines that tests
    // and SPEC-0007 still name by their evidence text.
    let mut workspace = Vec::new();
    let mut toolchains = Vec::new();
    // One line for the Rust checks a non-Rust root skips (Cargo.toml, cargo,
    // rustc, ...), instead of one near-identical line per check.
    let mut rust_skip_emitted = false;
    for name in ["root_directory", "cargo_toml", "git_repository"] {
        if let Some(check) = check_named(report, name) {
            match check.status {
                output::doctor::DoctorCheckStatus::Pass => {
                    workspace.push(display_text(
                        check.evidence.as_deref().unwrap_or(check.name.as_str()),
                    ));
                }
                output::doctor::DoctorCheckStatus::Skipped => {
                    let evidence = check.evidence.as_deref().unwrap_or(check.name.as_str());
                    if let Some(reason) = rust_scope_skip_reason(evidence) {
                        if !rust_skip_emitted {
                            rust_skip_emitted = true;
                            lines.push(format!("- Rust checks skipped: {}", display_text(reason)));
                        }
                    } else {
                        lines.push(format!("- {}", display_text(evidence)));
                    }
                }
                _ => {}
            }
        }
    }
    if config.is_ok() {
        if let Some(defaults) = environment.facts.config_defaults.as_ref() {
            match &defaults.source_path {
                // A root that is not a directory is already reported as the
                // failure; a parent `ripr.toml` found by upward discovery must
                // not read as a healthy loaded workspace config.
                _ if !root.is_dir() => {}
                Some(path) => {
                    workspace.push(format!("Config: loaded {CONFIG_FILE_NAME}"));
                    lines.push(format!("- Config path: {}", display_text(path)));
                    // Init follow-ups replay bare `ripr doctor` to confirm
                    // the written policy (#8168 keeps the rest verbose).
                    lines.push(format!(
                        "- Analysis mode default: {}",
                        defaults.analysis_mode
                    ));
                    lines.push(format!(
                        "- LSP seam diagnostics default: {}",
                        defaults.lsp_seam_diagnostics
                    ));
                }
                None => {
                    workspace.push("Config: not found; using built-in defaults".to_string());
                    push_ignored_config_hint(&mut lines, root);
                }
            }
        } else {
            lines.push(format!("! Config: invalid {CONFIG_FILE_NAME}"));
            lines.push(format!(
                "- Config path: {}",
                display_path(&root.join(CONFIG_FILE_NAME))
            ));
            lines.push("  error: configuration loaded but produced no defaults".to_string());
        }
    }
    if let Some(line) = join_compact("Workspace", &workspace) {
        lines.push(line);
    }
    for tool in output::doctor::DOCTOR_TOOLS {
        let name = format!("tool_{tool}");
        if let Some(check) = check_named(report, &name) {
            match check.status {
                output::doctor::DoctorCheckStatus::Pass => {
                    toolchains.push(display_text(check.evidence.as_deref().unwrap_or(tool)));
                }
                output::doctor::DoctorCheckStatus::Skipped
                | output::doctor::DoctorCheckStatus::Advisory => {
                    if check.status == output::doctor::DoctorCheckStatus::Skipped
                        && let Some(reason) =
                            check.evidence.as_deref().and_then(rust_scope_skip_reason)
                    {
                        if !rust_skip_emitted {
                            rust_skip_emitted = true;
                            lines.push(format!("- Rust checks skipped: {}", display_text(reason)));
                        }
                        continue;
                    }
                    lines.push(format!(
                        "{} {}",
                        if check.status == output::doctor::DoctorCheckStatus::Advisory {
                            "~"
                        } else {
                            "-"
                        },
                        plain_toolchain_note(&display_text(
                            check.evidence.as_deref().unwrap_or(check.name.as_str())
                        ))
                    ));
                }
                output::doctor::DoctorCheckStatus::Fail => {}
            }
        }
    }
    if let Some(line) = join_compact("Toolchains", &toolchains) {
        lines.push(line);
    }
    // #15195: name the languages a loaded ripr.toml enables when the
    // shallow root scan finds none, so a monorepo whose projects sit deeper
    // is not told "none detected" while `check` analyzes them.
    let configured = match (config, environment.facts.config_defaults.as_ref()) {
        (Ok(config), Some(defaults)) if defaults.source_path.is_some() => {
            config.languages().enabled().to_vec()
        }
        _ => Vec::new(),
    };
    lines.extend(detected_languages_lines(
        &environment.facts.detected_languages,
        &environment.facts.unanalyzed_source_languages,
        &configured,
    ));
    // #17168 review: the unanalyzed-source counts above are lower bounds when
    // their walk hit the entry budget. Say so beside them on both the compact
    // and the verbose screen, separately from the language-marker advisory.
    if let Some(check) = check_named(report, UNANALYZED_SCAN_PARTIAL_CHECK) {
        let evidence = check.evidence.as_deref().unwrap_or(check.name.as_str());
        lines.push(compact_tilde_line(evidence));
    }
    lines.extend(perl_not_enabled_line(
        &environment.facts.detected_languages,
        environment.facts.perl_preview.as_ref(),
    ));
    // Compact keeps the ignored-[perl].executable disclosure: the full
    // Perl preview dump is verbose-only, but this line is a safety
    // contract (`repo_config_perl_executable_runs_only_with_user_opt_in`).
    if !verbose
        && let Some(disclosure) =
            ignored_perl_executable_compact_lines(environment.facts.perl_preview.as_ref())
    {
        lines.extend(disclosure);
    }
    // Same rule for a refused PATH exporter: a security refusal stays
    // visible on the default screen (#5349 finding 1).
    if !verbose
        && let Some(line) =
            perl_exporter_refused_compact_line(environment.facts.perl_preview.as_ref())
    {
        lines.push(line);
    }
    let cache = &environment.facts.cache;
    let cache_loc = if cache.relocated_by_env {
        format!("{} (RIPR_CACHE_DIR active)", cache.cache_dir)
    } else {
        cache.cache_dir.clone()
    };
    let cache_skip_reason = if cache.relocated_by_env {
        None
    } else {
        output::doctor::root_unusable_skip_reason(root)
    };
    let cache_skip_reason = cache_skip_reason.or(if output_location_refused {
        Some("the default output location is refused (see the `!` line above)")
    } else {
        None
    });
    if let Some(reason) = cache_skip_reason {
        // The default cache lives under the unusable root; a ✓ would claim
        // a usable cache for a root that cannot hold one.
        lines.push(format!("- Cache check skipped: {reason}"));
    } else {
        lines.push(format!(
            "✓ Cache: {} ({}{})",
            display_text(&cache_loc),
            cache.size_display,
            if cache.size_partial {
                ", partial: walk stopped at entry budget"
            } else {
                ""
            }
        ));
    }
    // Keep the historical `- Cache location:` / `- Cache size:` spellings on
    // verbose so JSON/human parity still names the same words.
    if (!cache.relocated_by_env && !root.is_dir()) || output_location_refused {
        // A missing root already failed `root_directory`, and a refused
        // output location already has its `!` line; do not probe.
    } else if let Some(reason) = default_cache_link_reason(root, cache.relocated_by_env)
        .or_else(|| cache_unwritable_reason(&analysis::seam_cache::cache_base_dir(root)))
    {
        lines.push(format!(
            "~ Cache not writable: {}; results stay correct but every run recomputes. \
Point RIPR_CACHE_DIR at a writable directory.",
            display_text(&reason)
        ));
    }
    // #7663: an un-ignored artifact root is an advisory that is itself the
    // repair signal, so it stays on the compact screen. The line renders the
    // typed verdict the JSON report carries (#8257 review).
    if let output::doctor::DoctorArtifactIgnore::Unignored { warning } = &cache.artifact_ignore {
        lines.push(warning.clone());
    }
    if let output::doctor::DoctorArtifactTracking::Tracked { warning } = &cache.artifact_tracking {
        lines.push(warning.clone());
    }

    for name in ["mcp_config", "mcp_stdio_executable"] {
        if let Some(check) = check_named(report, name) {
            let evidence = check.evidence.as_deref().unwrap_or(name);
            if binary.compact_path_advisory() == Some(evidence) {
                continue; // Already rendered with the binary's PATH advisories.
            }
            let icon = if check.status == output::doctor::DoctorCheckStatus::Pass {
                "✓"
            } else {
                "~"
            };
            lines.push(format!("{icon} {evidence}"));
        }
    }

    lines.extend(preview_language_enable_suggestions(
        environment.preview_enablement.as_ref(),
    ));

    for probe in &report.runtime_probes {
        if probe.required && probe.status == output::doctor::DoctorStatus::Fail {
            continue;
        }
        // Compact keeps enabled primary runtimes visible so source-build
        // still reports them as advisory (RIPR-SPEC-0007). Optional extras
        // (pnpm, …) stay behind `-v`; pytest and installed node_modules
        // back the printed verify command, so their found/missing state stays
        // visible whenever it is probed.
        if verbose
            || (probe.required && probe.status == output::doctor::DoctorStatus::Pass)
            || primary_runtime_probe(probe)
            || pytest_runtime_probe(probe)
        {
            lines.push(language_runtime_probe_display_line(probe));
        }
    }

    if profile == output::doctor::DoctorProfile::Analysis {
        let packet = root.join("target/ripr/reports/start-here.md");
        // It replaces the preview-language "Before that" line, which names
        // only part of what is off.
        let empty_languages = empty_enabled_languages_line(root, config);
        if verbose {
            lines.extend(doctor_start_here_lines(
                root,
                report,
                environment
                    .preview_enablement
                    .as_ref()
                    .filter(|_| empty_languages.is_none()),
            ));
            lines.extend(empty_languages);
        } else {
            let first = output::doctor::DoctorFirstCommand::resolve_for_report(report, || {
                analysis::working_tree_has_tracked_changes(
                    root,
                    crate::app::working_tree_probe_deadline(std::env::var("RIPR_GIT_TIMEOUT")),
                )
            });
            // A present packet is the user's next artifact, but Recovery /
            // Proof / Refresh-scope stay behind `-v` so the default screen
            // still fits 80x24 (#8168).
            if passed && packet.is_file() {
                lines.extend(doctor_packet_status_lines(root));
            } else if let Err(error) = first.command_line_for_report(report, root) {
                lines.push(format!(
                    "- Safe next action: {error}; restore access or select a lossless root alias, then rerun doctor."
                ));
            } else if let Some(line) =
                output::doctor::safe_next_action_recovery_line(report, first, root)
                    .filter(|_| !passed)
            {
                lines.push(line.to_string());
            }
            lines.extend(first.recommendation_lines_for_report(report, root));
            if matches!(first, output::doctor::DoctorFirstCommand::Worktree) {
                lines.push(
                    "- Scope note: `--worktree` analyzes staged and unstaged tracked edits; untracked files remain out of scope until staged or supplied through `--diff`."
                        .to_string(),
                );
            }
            if let Some(line) = empty_languages.or_else(|| {
                enable_before_first_command_line(environment.preview_enablement.as_ref(), first)
            }) {
                lines.push(line);
            }
        }
    }

    // #8540: the final line carries the run's total and slowest measured
    // check as a suffix, inside the existing line budget. Reports built
    // without the adapter's clock (unit tests, core-only evaluations) carry
    // no elapsed value and render the plain line.
    let timing = doctor_timing_suffix(report);
    if passed {
        lines.push(format!("✓ doctor checks passed{timing}"));
    } else {
        lines.push(output::doctor::doctor_failed_line(&timing));
    }

    if verbose {
        lines.push(String::new());
        lines.extend(binary.human_lines());
        lines.extend(config_verbose_lines(
            config,
            environment.facts.config_defaults.as_ref(),
            report,
        ));
        lines.extend(cache_detail_lines(cache));
        if !environment.facts.test_surfaces.is_empty() {
            let evidence = environment
                .facts
                .test_surfaces
                .iter()
                .map(|surface| surface.evidence.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            lines.push(format!("- Detected test surfaces: {evidence}"));
        }
        if let Some(preview) = environment.facts.perl_preview.as_ref() {
            lines.extend(perl_preview_lines(preview));
        }
        lines.extend(known_limitation_lines());
        if profile == output::doctor::DoctorProfile::Analysis && !passed {
            // Failures already named the repair. Verbose still shows the
            // adapter/limitation dump above, not a second start-here wall.
        }
    }

    lines
}

fn cache_detail_lines(cache: &output::doctor::DoctorCacheStatus) -> Vec<String> {
    let mut lines = Vec::new();
    if cache.relocated_by_env {
        lines.push(format!(
            "- Cache location: {} (RIPR_CACHE_DIR active)",
            cache.cache_dir
        ));
    } else {
        lines.push(format!("- Cache location: {}", cache.cache_dir));
    }
    lines.push(format!(
        "- Cache size: {} (run `ripr cache status` for details)",
        cache.size_display
    ));
    // Same typed verdict the compact screen renders (#7663, #8257 review).
    if let output::doctor::DoctorArtifactIgnore::Unignored { warning } = &cache.artifact_ignore {
        lines.push(warning.clone());
    }
    if let output::doctor::DoctorArtifactTracking::Tracked { warning } = &cache.artifact_tracking {
        lines.push(warning.clone());
    }
    lines
}

fn config_verbose_lines(
    config: &Result<RiprConfig, String>,
    defaults: Option<&output::doctor::DoctorConfigDefaults>,
    report: &output::doctor::DoctorReport,
) -> Vec<String> {
    let mut lines = Vec::new();
    let Ok(_) = config else {
        return lines;
    };
    let Some(defaults) = defaults else {
        return lines;
    };
    // Compact already printed these two when a config file loaded.
    if defaults.source_path.is_none() {
        lines.push(format!(
            "- Analysis mode default: {}",
            defaults.analysis_mode
        ));
        lines.push(format!(
            "- LSP seam diagnostics default: {}",
            defaults.lsp_seam_diagnostics
        ));
    }
    lines.push(format!(
        "- Suppressions path: {}",
        defaults.suppressions_path
    ));
    lines.push(format!(
        "- Enabled languages: {}",
        report.languages.join(", ")
    ));
    if defaults.bun_ub_profile_configured {
        lines.push("- Bun UB profile: configured (preview advisory only)".to_string());
        lines.push(format!(
            "- Bun UB test roots: {}",
            defaults.bun_ub_test_roots.join(", ")
        ));
        lines.push(format!(
            "- Bun UB bridge hints: {}",
            defaults.bun_ub_bridge_hints.as_deref().unwrap_or("unknown")
        ));
        lines.push(
            "- Bun UB authority: no runtime Bun, tsc, tsserver, generated tests, gates, badges, baselines, or support-tier promotion"
                .to_string(),
        );
    } else {
        lines.push("- Bun UB profile: not configured".to_string());
    }
    lines
}

/// Present/stale packet plus the refresh command. Recovery states, proof
/// rail, and refresh-scope stay on the verbose dump so default doctor
/// still fits one 80x24 screen (#8168).
fn doctor_packet_status_lines(root: &Path) -> Vec<String> {
    let mut lines = Vec::new();
    let md = root.join("target/ripr/reports/start-here.md");
    if !md.is_file() {
        return lines;
    }
    // First-run honesty: name the packet as present only when it exists and
    // was written by this ripr. An unconditional path reads as an existing
    // artifact on a fresh workspace where `ripr first-pr` has never run
    // (RIPR-SPEC-0051 names the path, not its existence). A packet without
    // this ripr's `ripr_version` is stale_evidence after an upgrade: 0.10
    // packets have no version field, so existence alone cannot be trusted
    // (#4757). `is_file` (not `exists`) so a directory squatting the packet
    // path cannot read as openable evidence.
    use crate::agent::loop_commands::shell_arg;
    let json = root.join("target/ripr/reports/start-here.json");
    let freshness = crate::output::first_pr::start_here_json_version_freshness(&json);
    let stale_detail = crate::output::first_pr::start_here_version_stale_detail(&freshness);
    if let Some(detail) = &stale_detail {
        lines.push(format!(
            "- Start-here packet: target/ripr/reports/start-here.md ({detail})"
        ));
    } else {
        lines.push(
            "- Start-here packet: target/ripr/reports/start-here.md (present; open it first)"
                .to_string(),
        );
    }
    // Packet reads above follow filesystem path resolution. Resolve the
    // existing selected directory the same way: lexical cleanup of a
    // symlink followed by `..` can name a different repository. Keep the
    // shared lexical helper unchanged for not-yet-created output paths.
    let refresh_root = root
        .canonicalize()
        .map_err(|error| error.to_string())
        .and_then(|resolved| output::doctor::doctor_command_root_display(root, &resolved));
    match refresh_root {
        Ok(resolved_root) => {
            let refresh = format!(
                "ripr first-pr --root {} --head HEAD",
                shell_arg(&resolved_root)
            );
            if stale_detail.is_some() {
                lines.push(format!("- Safe next action: `{refresh}` refreshes it"));
            } else {
                lines.push(format!(
                    "- Safe next action: open that packet; `{refresh}` refreshes it"
                ));
            }
            if let output::markdown::PowershellForm::Translated(powershell) =
                output::markdown::powershell_form(&refresh)
            {
                lines.push(format!("- Refresh command (PowerShell): {powershell}"));
            }
        }
        Err(error) => lines.push(format!(
            "- Safe next action: refresh unavailable because the selected root could not be bound: {error}; restore access to that directory or use a lossless alias and rerun doctor."
        )),
    }
    lines
}

fn doctor_start_here_lines(
    root: &Path,
    report: &output::doctor::DoctorReport,
    preview_enablement: Option<&PreviewEnablement>,
) -> Vec<String> {
    let mut lines = Vec::new();
    // Both the first action and the recommendation consume this one fallible
    // route. No-packet guidance must not point at a command below when its
    // selected root cannot be rendered losslessly. The report states decide
    // before any probe: a missing root (#4531) is not probed for work-tree
    // changes, and a git binary that cannot run still wins over the
    // repository state (#4735).
    let first = output::doctor::DoctorFirstCommand::resolve_for_report(report, || {
        analysis::working_tree_has_tracked_changes(
            root,
            crate::app::working_tree_probe_deadline(std::env::var("RIPR_GIT_TIMEOUT")),
        )
    });
    let recommendation = first.command_line_for_report(report, root);
    // The safe next action follows the packet's freshness, because `first-pr`
    // composes the packet out of artifacts `ripr check` produces -- it runs no
    // analysis of its own (the boundary `help --all` states). Recommending it
    // on a fresh workspace dead-ends: measured, it returns `missing_artifacts`
    // and answers with `Regeneration command: ripr check ...`, which is the
    // command this same screen already prints three lines below. Two different
    // first commands on one screen, one of which bounces straight back to the
    // other, is not a route.
    let md = root.join("target/ripr/reports/start-here.md");
    // A blocking recovery outranks packet advice, as on the compact screen:
    // opening or refreshing the packet cannot help while a `!` check (for
    // example a refused output location, #14114) stops every command.
    let packet_recovery = md
        .is_file()
        .then(|| output::doctor::safe_next_action_recovery_line(report, first, root))
        .flatten();
    if let Some(line) = packet_recovery {
        lines.push(
            "- Start-here packet: target/ripr/reports/start-here.md (present; refresh it after the `!` checks pass)"
                .to_string(),
        );
        lines.push(line.to_string());
    } else if md.is_file() {
        lines.extend(doctor_packet_status_lines(root));
        if root
            .canonicalize()
            .ok()
            .and_then(|resolved| output::doctor::doctor_command_root_display(root, &resolved).ok())
            .is_some()
        {
            // First-pr owns default-base resolution; an old packet is
            // not authority for a custom comparison.
            lines.push(
                "- Refresh scope: the repository's default base and HEAD; add --base REF and --head REF for a custom comparison."
                    .to_string(),
            );
        }
    } else {
        lines.push(
            "- Start-here packet: target/ripr/reports/start-here.md (not yet generated; `ripr first-pr` composes it once analysis evidence exists)"
                .to_string(),
        );
        match &recommendation {
            Ok(command) => {
                // The missing-root recommendation is a recovery action, not a
                // runnable command (#5252 item 3): sending the reader to "run"
                // it would prescribe the failure doctor just diagnosed.
                let fallback = if first == output::doctor::DoctorFirstCommand::NoAnalyzableSource {
                    output::doctor::SAFE_NEXT_ACTION_NO_ANALYZABLE_SOURCE_LINE
                } else if command.is_empty()
                    && first == output::doctor::DoctorFirstCommand::NoDefaultBase
                {
                    output::doctor::SAFE_NEXT_ACTION_REPAIR_BASE_LINE
                } else {
                    output::doctor::SAFE_NEXT_ACTION_RUN_FIRST_LINE
                };
                lines.push(
                    output::doctor::safe_next_action_recovery_line(report, first, root)
                        .unwrap_or(fallback)
                        .to_string(),
                );
            }
            Err(error) => lines.push(format!(
                "- Safe next action: {error}; restore access or select a lossless root alias, then rerun doctor."
            )),
        }
    }
    lines.push(
        "- Recovery states: missing artifact, stale evidence, wrong root, malformed artifact, no actionable gap, preview-limited evidence"
            .to_string(),
    );
    lines.push(
        "- Proof rail: verify command, receipt command, and receipt path are advisory static movement evidence"
            .to_string(),
    );
    // First-run honesty: when the working tree has uncommitted changes,
    // a committed-history `ripr check` analyzes committed history only and would
    // silently exclude the user's draft (the RIPR-SPEC-0112 dirty-worktree case).
    // Route them to the command that actually covers their edits instead of the
    // one that looks clean while ignoring them. Reuses the same helper as the
    // check-time disclosure (reuse, don't fork). When git cannot run, both
    // `ripr check` and `--worktree` fail the same way; name the `--diff` route
    // instead and do not probe the worktree (#4735). A missing root or a root
    // Git will not read (#4531) cannot run the diff-scoped first command, and
    // probing its working tree only prints a raw git failure for a problem the
    // checks above already name.
    lines.extend(first.recommendation_lines_for_report(report, root));
    match first {
        output::doctor::DoctorFirstCommand::Worktree => {
            lines.push(
                "- Scope note: `--worktree` analyzes staged and unstaged tracked edits; untracked files remain out of scope until staged or supplied through `--diff`."
                    .to_string(),
            );
        }
        output::doctor::DoctorFirstCommand::DefaultCheck => {
            // No `--base origin/main`: this screen is read in whatever repository
            // the user has, and that ref does not exist in one whose default
            // branch is not `main`. Without a base, the loader resolves the
            // repository's own default (`analysis::diff::load::resolve_default_base`).
        }
        output::doctor::DoctorFirstCommand::SavedDiff => {}
        output::doctor::DoctorFirstCommand::MissingRoot
        | output::doctor::DoctorFirstCommand::OutsideGit
        | output::doctor::DoctorFirstCommand::BareRepository
        | output::doctor::DoctorFirstCommand::InvalidConfig
        | output::doctor::DoctorFirstCommand::LanguageNotInBuild(_)
        | output::doctor::DoctorFirstCommand::DamagedRefs
        | output::doctor::DoctorFirstCommand::FailedPrerequisites
        | output::doctor::DoctorFirstCommand::NoAnalyzableSource => {}
        // #5259: the recommended line above already names the commit-first
        // repair; the advisory `git_head` check line carries the same state.
        output::doctor::DoctorFirstCommand::UnbornHead => {}
        // The recommendation carries its own base note, on both screens.
        output::doctor::DoctorFirstCommand::NoDefaultBase => {}
    }
    // A detected preview language that is not enabled is skipped by `ripr
    // check`, so in a TypeScript-only repository the recommended command is a
    // guaranteed no-op. Name the enable step next to the command.
    if let Some(line) = enable_before_first_command_line(preview_enablement, first) {
        lines.push(line);
    }
    lines
}

/// An empty `[languages] enabled` list turns the recommended command into a
/// no-op, so say so next to it (#17363). A root that is not a directory has
/// its own failure to repair first.
fn empty_enabled_languages_line(
    root: &Path,
    config: &Result<RiprConfig, String>,
) -> Option<String> {
    if !root.is_dir() {
        return None;
    }
    crate::config::empty_enabled_languages_advisory(config.as_ref().ok()?, root)
        .map(|advisory| format!("- Before that: {advisory}"))
}

fn enable_before_first_command_line(
    enablement: Option<&PreviewEnablement>,
    first: output::doctor::DoctorFirstCommand,
) -> Option<String> {
    // The enable step gates a `ripr check`. A first command that is not a
    // check (whole-repository pilot outside Git, or a missing root) does not
    // read the language setting, so it is no prerequisite there (#15297).
    if matches!(
        first,
        output::doctor::DoctorFirstCommand::OutsideGit
            | output::doctor::DoctorFirstCommand::BareRepository
            | output::doctor::DoctorFirstCommand::MissingRoot
    ) {
        return None;
    }
    // Name the config entries here: this line says what to write in
    // ripr.toml, while the Tip names the detected source.
    let names = enablement?
        .gaps
        .iter()
        .map(|gap| gap.entry.as_str())
        .collect::<Vec<_>>()
        .join(" and ");
    Some(format!(
        "- Before that: enable {names} in ripr.toml (see the Tip above); until then `ripr check` skips those files"
    ))
}

/// Language-to-status mapping used by the doctor first-run diagnosis.
///
/// Only Rust is `Stable`. All preview surfaces (TypeScript, JavaScript,
/// Python, Perl, Go) carry `Preview` per `LanguageStatus::as_str()` and
/// RIPR-SPEC-0026.
fn language_status(id: LanguageId) -> LanguageStatus {
    match id {
        LanguageId::Rust => LanguageStatus::Stable,
        LanguageId::TypeScript
        | LanguageId::JavaScript
        | LanguageId::Python
        | LanguageId::Perl
        | LanguageId::Go => LanguageStatus::Preview,
    }
}

/// Probe the runtimes the verify/proof route needs for each detected
/// language (#2071). Every probe is advisory (#17341, #17615): `ripr check`
/// parses Python and TypeScript itself and never spawns python or node, so a
/// missing runtime limits only the verify commands ripr prints, not analysis.
/// An enabled language's primary runtime still stays on the compact screen.
fn add_language_runtime_probes<F>(
    root: &Path,
    detected: &[LanguageId],
    enabled: &[LanguageId],
    report: &mut output::doctor::DoctorReport,
    print: bool,
    mut probe: F,
) where
    F: FnMut(&str) -> (output::doctor::DoctorStatus, String),
{
    for (language, tool, hint) in language_runtime_probes_for(root, detected, enabled) {
        let probe_started = std::time::Instant::now();
        let (status, evidence) = if language == "python" && tool == "pytest" {
            let (status, evidence) = python_pytest_runtime_probe(root, &mut probe);
            let evidence = with_python_src_layout_note(root, status, evidence);
            (status, evidence)
        } else if tool == NODE_MODULES_PROBE {
            node_modules_runtime_probe(root)
        } else if language == LanguageId::Go.as_str() {
            go_toolchain_probe(root, std::env::var_os("PATH").unwrap_or_default())
        } else {
            probe(tool)
        };
        let probe_elapsed = probe_started.elapsed();
        // Evidence that already names the exact install command for the verify
        // interpreter replaces the generic static hint (one message, not two).
        let hint = if (language == "python"
            && tool == "pytest"
            && (evidence.contains("install it with `")
                || evidence.starts_with(NO_PATH_PYTHON_LEAD)))
            || tool == NODE_MODULES_PROBE
        {
            ""
        } else {
            hint
        };
        // Neither profile requires a language runtime: building RIPR from
        // source needs none, and only the Go analysis runs one. A missing `go`
        // fails that analysis with its own message; the other checks stand.
        report.add_runtime_probe(language, tool, status, &evidence, false, hint);
        if let Some(probe) = report.runtime_probes.last_mut() {
            probe.elapsed_ms = Some(probe_elapsed.as_millis() as u64);
        }
        if print && let Some(probe) = report.runtime_probes.last() {
            println!("{}", language_runtime_probe_display_line(probe));
        }
    }
}

/// #17341: on a `src/`-layout project whose package nothing static makes
/// importable, the printed pytest command fails at import until the project
/// is installed into the verify interpreter. A passing pytest line names that
/// step; a failing one already names an install and stays one message.
fn with_python_src_layout_note(
    root: &Path,
    status: output::doctor::DoctorStatus,
    evidence: String,
) -> String {
    #[cfg(feature = "lang-python")]
    if status == output::doctor::DoctorStatus::Pass
        && analysis::python_src_layout_needs_install(root)
    {
        // Paste from the caller's directory even with `--root` elsewhere.
        let at_root = root.as_os_str().is_empty() || root == Path::new(".");
        let quoted = |path: &Path| crate::agent::loop_commands::shell_arg(&path.to_string_lossy());
        let project = if at_root {
            ".".to_string()
        } else {
            quoted(root)
        };
        let venv = analysis::python_env::project_venv_python(root).map(|venv| {
            if at_root {
                venv.to_string()
            } else {
                quoted(&root.join(venv))
            }
        });
        let install = match (venv, root.join("uv.lock").exists()) {
            (Some(venv), true) => format!("uv pip install --python {venv} -e {project}"),
            (Some(venv), false) => format!("{venv} -m pip install -e {project}"),
            (None, _) => format!("python -m pip install -e {project}"),
        };
        return format!(
            "{evidence}; src layout: install the project into that interpreter before running the printed verify command (`{install}`)"
        );
    }
    #[cfg(not(feature = "lang-python"))]
    let _ = (root, status);
    evidence
}

/// The pytest probe describes the interpreter the printed verify command
/// uses. With a project virtualenv the producer names `<venv>/bin/python`
/// (#13801), so doctor reads that same interpreter's static pytest fact
/// (`project_venv_pytest`, never executing checkout code) instead of probing
/// PATH `python` (#13617). Without a venv the verify route is PATH
/// `python -m pytest` and the injected PATH probe decides.
fn python_pytest_runtime_probe<F>(
    root: &Path,
    probe: &mut F,
) -> (output::doctor::DoctorStatus, String)
where
    F: FnMut(&str) -> (output::doctor::DoctorStatus, String),
{
    use analysis::python_env::{VenvPytest, project_venv_pytest, project_venv_python};
    let Some(venv) = project_venv_python(root) else {
        let (status, evidence) = probe(PYTHON_PYTEST_PROBE);
        if status == output::doctor::DoctorStatus::Pass {
            return (status, format!("{evidence} (PATH `python -m pytest`)"));
        }
        // #17729: the probe never launched, so PATH has no `python` at all
        // (Debian, Ubuntu and macOS ship only `python3`). "Install pytest
        // with `python -m pip`" would fail the same way; name the command
        // that is missing and the two routes that work. Windows installers
        // put `python` on PATH and the venv route below is POSIX only.
        if !cfg!(windows) && evidence == format!("{PYTHON_PYTEST_PROBE} not available") {
            return (
                status,
                format!(
                    "{NO_PATH_PYTHON_LEAD}, which the printed verify command runs \
                     (`python -m pytest`); create a project virtualenv so the command names \
                     its own interpreter (`python3 -m venv .venv`, then `.venv/bin/python -m \
                     pip install pytest`), or run the printed command with `python3` in place \
                     of `python`"
                ),
            );
        }
        return (status, evidence);
    };
    match project_venv_pytest(root) {
        VenvPytest::Present(version) => {
            let version = version.map_or_else(String::new, |v| format!(" {v}"));
            (
                output::doctor::DoctorStatus::Pass,
                format!("pytest{version} (project virtualenv `{venv} -m pytest`)"),
            )
        }
        VenvPytest::Missing => {
            // Paste from the caller's directory even with `--root` elsewhere.
            let interpreter = if root.as_os_str().is_empty() || root == Path::new(".") {
                venv.to_string()
            } else {
                crate::agent::loop_commands::shell_arg(&root.join(venv).to_string_lossy())
            };
            let uv = root.join("uv.lock").exists();
            let install = if uv {
                format!("uv pip install --python {interpreter} pytest")
            } else {
                format!("{interpreter} -m pip install pytest")
            };
            (
                output::doctor::DoctorStatus::Fail,
                format!(
                    "pytest is not installed in the project virtualenv ({venv}), which the printed verify command runs; install it with `{install}`"
                ),
            )
        }
        VenvPytest::Unknown | VenvPytest::NoVenv => (
            output::doctor::DoctorStatus::Fail,
            format!(
                "a project virtualenv ({venv}) exists but pytest there is not verified (layout not statically readable); the printed verify command runs {venv}, not PATH `python`"
            ),
        ),
    }
}

/// Lead of the pytest probe evidence when PATH has no `python` command
/// (#17729). The evidence names its own routes, so the generic install hint
/// is left off.
const NO_PATH_PYTHON_LEAD: &str = "no `python` command on PATH";

/// The static dependency probe for a JavaScript/TypeScript package root. The
/// printed verify command launches the locally installed test runner
/// (`npx --no-install vitest ...`), which cannot run before the dependencies
/// are installed, so a missing `node_modules` is named on the first doctor
/// screen instead of surfacing as an npx error later. Never executes the
/// package manager.
const NODE_MODULES_PROBE: &str = "node_modules";

fn node_modules_runtime_probe(root: &Path) -> (output::doctor::DoctorStatus, String) {
    if root.join("node_modules").is_dir() {
        return (
            output::doctor::DoctorStatus::Pass,
            "dependencies installed (node_modules found at the package root)".to_string(),
        );
    }
    // Yarn Plug'n'Play installs without a node_modules directory.
    if root.join(".pnp.cjs").is_file() || root.join(".pnp.loader.mjs").is_file() {
        return (
            output::doctor::DoctorStatus::Pass,
            "dependencies installed (Yarn Plug'n'Play files found at the package root)".to_string(),
        );
    }
    // A workspace member resolves dependencies hoisted to a parent package.
    // The walk stops at the repository boundary, so an unrelated
    // node_modules above the checkout never counts.
    if let Some(dir) = hoisted_node_modules_dir(root) {
        return (
            output::doctor::DoctorStatus::Pass,
            format!(
                "dependencies installed (node_modules found in the parent directory {})",
                display_path(&dir)
            ),
        );
    }
    // `npm install` in a package that declares no dependency installs
    // nothing, and a runner such as `node --test` needs no node_modules
    // (#20301).
    if package_json_declares_no_dependencies(root) {
        return (
            output::doctor::DoctorStatus::Pass,
            "no dependencies declared in package.json, so there is nothing to install".to_string(),
        );
    }
    let install = node_install_command(root);
    (
        output::doctor::DoctorStatus::Fail,
        format!(
            "node_modules not found at the package root, so the printed verify command cannot \
             launch the project's test runner; install dependencies with `{install}`"
        ),
    )
}

/// Whether `npm install` has nothing to install for `root`: its own
/// `package.json` is readable, is not a workspace root and lists no entry
/// under any dependency key, and the same holds for every `package.json`
/// above it up to the repository top (a workspace member's runner is usually
/// declared by a parent). A `pnpm-workspace.yaml` on that path declares
/// members outside `package.json`, so it answers `false`. Without a
/// repository top every ancestor is read. An unreadable or malformed
/// manifest answers `false`, so the missing-`node_modules` line stays.
fn package_json_declares_no_dependencies(root: &Path) -> bool {
    if !package_manifest_declares_no_dependencies(&root.join("package.json")) {
        return false;
    }
    let Ok(absolute) = std::path::absolute(root) else {
        return false;
    };
    let top = absolute.ancestors().find(|dir| dir.join(".git").exists());
    absolute
        .ancestors()
        .take_while(|dir| top.is_none_or(|top| dir.starts_with(top)))
        .all(|dir| {
            let manifest = dir.join("package.json");
            !dir.join("pnpm-workspace.yaml").exists()
                && (dir == absolute
                    || !manifest.is_file()
                    || package_manifest_declares_no_dependencies(&manifest))
        })
}

fn package_manifest_declares_no_dependencies(manifest: &Path) -> bool {
    const DEPENDENCY_KEYS: [&str; 4] = [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
    ];
    let Ok(text) = crate::bounded_input::read_repository_artifact(manifest) else {
        return false;
    };
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    manifest.is_object()
        && !crate::config::package_json_declares_workspace(&manifest)
        && DEPENDENCY_KEYS.iter().all(|key| {
            manifest
                .get(key)
                .is_none_or(|entries| entries.as_object().is_some_and(serde_json::Map::is_empty))
        })
}

/// The nearest parent directory of `root`, up to and including the
/// repository top (the first directory with a `.git` entry), that holds a
/// `node_modules` directory. `None` when `root` is itself the repository top
/// or no such parent exists inside the repository.
fn hoisted_node_modules_dir(root: &Path) -> Option<std::path::PathBuf> {
    if root.join(".git").exists() {
        return None;
    }
    let absolute = std::path::absolute(root).ok()?;
    for dir in absolute.ancestors().skip(1) {
        if dir.join("node_modules").is_dir() {
            return Some(dir.to_path_buf());
        }
        if dir.join(".git").exists() {
            return None;
        }
    }
    None
}

/// The install command of the package manager the root's lockfile names.
fn node_install_command(root: &Path) -> &'static str {
    if root.join("pnpm-lock.yaml").exists() {
        "pnpm install"
    } else if root.join("yarn.lock").exists() {
        "yarn install"
    } else if root.join("bun.lockb").exists() || root.join("bun.lock").exists() {
        "bun install"
    } else {
        "npm install"
    }
}

/// The probe name routed through the injected probe closure for the PATH
/// `python` interpreter (#13617); `probe_runtime` maps it to the isolated run.
const PYTHON_PYTEST_PROBE: &str = "python -m pytest";

fn probe_runtime(tool: &str) -> (output::doctor::DoctorStatus, String) {
    if tool == PYTHON_PYTEST_PROBE {
        return output::doctor::doctor_python_pytest_check_isolated();
    }
    // Probe every runtime outside the checkout. yarn loads project config on
    // --version (#2183 review), and pnpm fetches and runs the release a
    // project `packageManager` names; version managers read project files too.
    // A hostile checkout must not choose what doctor executes.
    output::doctor::doctor_tool_check_isolated(tool)
}

/// The primary runtime probe per language. Python's command name and install
/// hint depend on the host ([`python_runtime_for_os`]).
fn primary_runtime_probes() -> [(&'static str, &'static str, &'static str); 4] {
    let (python_tool, python_hint) = python_runtime_for_os(std::env::consts::OS);
    [
        ("typescript", "node", "install Node.js"),
        ("javascript", "node", "install Node.js"),
        ("python", python_tool, python_hint),
        ("go", "go", "install Go 1.22 or newer and put `go` on PATH"),
    ]
}

/// Whether the Go adapter would find a `go` to run. It looks `go` up the way
/// the adapter does and starts nothing.
fn go_toolchain_probe(
    root: &Path,
    path: impl AsRef<std::ffi::OsStr>,
) -> (output::doctor::DoctorStatus, String) {
    use crate::process_owner::program_path::{ProgramResolution, resolve_program_outside_root_in};
    let pathext = std::env::var("PATHEXT").ok();
    match resolve_program_outside_root_in("go", path, pathext.as_deref(), root, false) {
        Ok(go) => (
            output::doctor::DoctorStatus::Pass,
            output::path::human_path(&go),
        ),
        Err(ProgramResolution::NotFound) => (
            output::doctor::DoctorStatus::Fail,
            "no `go` command on PATH".to_string(),
        ),
        Err(ProgramResolution::InsideRoot(go)) => (
            output::doctor::DoctorStatus::Fail,
            format!(
                "the `go` on PATH is inside this repository ({}), so ripr does not run it",
                output::path::human_path(&go)
            ),
        ),
    }
}

/// The Python command doctor probes and the install hint it prints, for a
/// host OS name as `std::env::consts::OS` spells it (#4378). Pure so every
/// host's answer is testable from any host.
///
/// The python.org and winget installers put `python` (not `python3`) on a
/// Windows PATH, and `apt` does not exist there, so Windows probes `python`
/// with a Windows install route. RIPR never runs the interpreter itself; the
/// probe only tells a user whether their Python verify route can start.
fn python_runtime_for_os(os: &str) -> (&'static str, &'static str) {
    match os {
        "windows" => (
            "python",
            "install Python and put `python` on PATH (e.g. winget install Python.Python.3.13)",
        ),
        "macos" => ("python3", "install python3 (e.g. brew install python)"),
        _ => ("python3", "install python3 (e.g. apt install python3)"),
    }
}

fn primary_runtime(language: &str) -> Option<(&'static str, &'static str)> {
    primary_runtime_probes()
        .into_iter()
        .find(|(candidate, _, _)| *candidate == language)
        .map(|(_, tool, hint)| (tool, hint))
}

fn language_runtime_probes_for(
    root: &Path,
    detected: &[LanguageId],
    enabled: &[LanguageId],
) -> Vec<(&'static str, &'static str, &'static str)> {
    let mut probes = language_runtime_probes_for_detected(root, detected);
    append_missing_primary_runtime_probes(&mut probes, enabled);
    probes
}

fn append_missing_primary_runtime_probes(
    probes: &mut Vec<(&'static str, &'static str, &'static str)>,
    enabled: &[LanguageId],
) {
    for (language, tool, hint) in primary_runtime_probes() {
        let enabled_language = enabled.iter().any(|id| id.as_str() == language);
        // JavaScript source is analyzed by the adapter named `typescript`,
        // so a JavaScript-only project already carries this Node probe under
        // its detected language; a second row for the adapter name repeats
        // the same version (#20301).
        let same_runtime_family = |found: &str| {
            found == language || (is_node_language(found) && is_node_language(language))
        };
        if enabled_language
            && !probes.iter().any(|(found, detected_tool, _)| {
                same_runtime_family(found) && *detected_tool == tool
            })
        {
            probes.push((language, tool, hint));
        }
    }
}

fn is_node_language(language: &str) -> bool {
    matches!(language, "typescript" | "javascript")
}

fn language_runtime_probe_display_line(probe: &output::doctor::DoctorRuntimeProbe) -> String {
    let evidence = display_text(&probe.evidence);
    let hint = display_text(&probe.hint);
    if probe.language == LanguageId::Go.as_str() {
        // Unlike the other runtimes, the analysis itself runs `go`.
        return if probe.status == output::doctor::DoctorStatus::Pass {
            format!("✓ go toolchain: {evidence}")
        } else {
            format!(
                "! go toolchain: {evidence} — `ripr check` cannot read Go files without it; {hint}"
            )
        };
    }
    if probe.status == output::doctor::DoctorStatus::Fail
        && !probe.required
        && primary_runtime_probe(probe)
    {
        // The interpreter is missing, not just an optional runner: say what
        // still works so a sandbox without it is not sent to install one
        // before its first check (#17341).
        format!(
            "~ {} verify-route runtime: {} — optional for `ripr check`; {} to run the verify commands ripr prints",
            probe.language, evidence, hint
        )
    } else if probe.status == output::doctor::DoctorStatus::Fail && !probe.required {
        if hint.is_empty() {
            format!(
                "- {} verify-route runtime: {} — optional for `ripr check`",
                probe.language, evidence
            )
        } else {
            format!(
                "- {} verify-route runtime: {} — optional for `ripr check`; {}",
                probe.language, evidence, hint
            )
        }
    } else {
        language_runtime_probe_line(&probe.language, probe.status, &evidence, &hint)
    }
}

/// One doctor output line for a runtime probe (#2071). Pure so the emitted
/// contract (labels, evidence, install hint) is directly testable (#2183
/// review).
fn language_runtime_probe_line(
    language: &str,
    status: output::doctor::DoctorStatus,
    evidence: &str,
    hint: &str,
) -> String {
    match status {
        output::doctor::DoctorStatus::Pass => {
            format!("✓ {language} verify-route runtime: {evidence}")
        }
        output::doctor::DoctorStatus::Fail => {
            format!("! {language} verify-route runtime: {evidence} — {hint}")
        }
    }
}

/// The (language, tool, install hint) runtime probes for a root (#2071).
/// Factored from the printer so the probe list is directly testable.
/// [`language_runtime_probes_for_detected`] over the root's own marker scan.
#[cfg(test)]
fn language_runtime_probes(root: &Path) -> Vec<(&'static str, &'static str, &'static str)> {
    language_runtime_probes_for_detected(root, &detect_languages(root))
}

/// [`language_runtime_probes`] over an already-computed marker scan, so the
/// run's four consumers of the scan share one walk.
fn language_runtime_probes_for_detected(
    root: &Path,
    detected: &[LanguageId],
) -> Vec<(&'static str, &'static str, &'static str)> {
    let mut probes: Vec<(&str, &str, &str)> = Vec::new();
    if detected.contains(&LanguageId::Python) {
        let (python_tool, python_hint) = python_runtime_for_os(std::env::consts::OS);
        probes.push(("python", python_tool, python_hint));
        // Reuse the shared framework detector (#2183 review) — no parallel
        // marker list. Gated behind lang-python: the detector lives in the
        // Python adapter which is not compiled under --no-default-features
        // --features lang-rust (#2418).
        #[cfg(feature = "lang-python")]
        {
            // #13617: the verify command is `python -m pytest` unless the
            // project is unittest-only, so probe it without requiring config.
            let frameworks = analysis::detect_python_test_frameworks(root);
            if frameworks.contains(&"pytest") || !frameworks.contains(&"unittest") {
                probes.push((
                    "python",
                    "pytest",
                    "install pytest for the verify command's python (e.g. python -m pip install pytest)",
                ));
            }
        }
    }
    for id in [LanguageId::TypeScript, LanguageId::JavaScript] {
        if !detected.contains(&id) {
            continue;
        }
        // Label with the actually-detected language (#2183 review): a
        // JS-only workspace must not read "typescript".
        let lang = id.as_str();
        probes.push((lang, "node", "install Node.js"));
        if root.join("package.json").is_file() {
            probes.push((lang, NODE_MODULES_PROBE, ""));
        }
        if root.join("bun.lockb").exists() || root.join("bun.lock").exists() {
            probes.push((lang, "bun", "install Bun"));
        }
        if root.join("pnpm-lock.yaml").exists() {
            probes.push((lang, "pnpm", "install pnpm"));
        }
        if root.join("yarn.lock").exists() {
            probes.push((lang, "yarn", "install Yarn"));
        }
    }
    probes
}

/// Print `- Detected languages: rust (stable), typescript (preview), …`
///
/// Each entry shows its canonical `LanguageStatus` tier in parentheses.
/// Appends `[adapter not compiled]` when `LanguageId::is_available()` is
/// false for the detected language. If no markers are found, prints
/// `none detected` rather than claiming any language.
/// The detected-languages line, followed by the unanalyzed-languages line
/// whenever such source exists: a mixed Rust and Go workspace needs the Go
/// half named as much as a Go-only one does.
///
/// Renders the same typed entries the JSON document serializes, so the two
/// surfaces cannot disagree about what was found.
///
/// `configured` holds the languages a loaded `ripr.toml` enables (#15195).
/// The marker scan stays shallow on purpose (#7506), so when it finds
/// nothing while the config enables languages, the line says where it looked and names the configured languages instead of the bare
/// "none detected" that reads as "ripr will analyze nothing here".
fn detected_languages_lines(
    detected: &[output::doctor::DoctorDetectedLanguage],
    unanalyzed: &[output::doctor::DoctorUnanalyzedLanguage],
    configured: &[LanguageId],
) -> Vec<String> {
    let mut lines = Vec::new();
    if detected.is_empty() && !configured.is_empty() {
        let names: Vec<&str> = configured
            .iter()
            .map(|language| language.as_str())
            .collect();
        lines.push(format!(
            "- Detected languages: no markers at the root, in src/ or one directory down; {CONFIG_FILE_NAME} enables {}",
            names.join(", ")
        ));
    } else if detected.is_empty() {
        lines.push("- Detected languages: none detected".to_string());
    } else {
        let entries: Vec<String> = detected
            .iter()
            .map(|language| {
                if language.adapter_available && language.enabled == Some(false) {
                    // The Tip below says "detected but not enabled"; the line
                    // naming the language says the same (#15297).
                    format!(
                        "{} ({}) [not enabled]",
                        language.language,
                        language.status.as_str()
                    )
                } else if language.adapter_available {
                    format!("{} ({})", language.language, language.status.as_str())
                } else {
                    format!(
                        "{} ({}) [adapter not compiled]",
                        language.language,
                        language.status.as_str()
                    )
                }
            })
            .collect();
        lines.push(format!("- Detected languages: {}", entries.join(", ")));
    }
    lines.extend(unanalyzed_languages_line(unanalyzed));
    lines
}

/// Names source ripr cannot analyze, so a Go or Java repository is told why
/// `ripr check` will find nothing instead of being sent there as the
/// recommended first command, and a mixed workspace learns which half is
/// reported as not analyzed.
fn unanalyzed_languages_line(
    unanalyzed: &[output::doctor::DoctorUnanalyzedLanguage],
) -> Option<String> {
    if unanalyzed.is_empty() {
        return None;
    }
    let found = unanalyzed
        .iter()
        .map(|language| format!("{} ({} file(s))", language.language, language.file_count))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "~ Unanalyzed languages: {found}; ripr analyzes Rust, plus TypeScript/JavaScript and Python as previews, so changes to this source are reported as not analyzed, never as clean"
    ))
}

/// When a preview language is detected at the root but is not yet enabled in
/// `ripr.toml`, print a copy-paste-ready TOML block so the user can enable
/// it in a single edit.
///
/// Gated on BOTH conditions to stay fail-closed:
/// 1. `LanguageId::is_available()` — the adapter was compiled into this binary
///    (`cfg!(feature = "lang-<x>")`). If the feature was not compiled in, a
///    user cannot enable the adapter regardless of `ripr.toml`.
/// 2. The language is NOT already in `config.languages().enabled()`.
///
/// Emits nothing when either condition fails, when the root has no config
/// file, or when the config cannot be loaded.
/// Pure rendering of the preview-enablement tip — the tip lines (ready to
/// print) for each preview language that is detected, available (compiled in),
/// and not yet enabled in `ripr.toml`.
///
/// Returns an empty vec when there is nothing to suggest. The same
/// `PreviewEnablement` becomes the typed `preview_language_gaps` field, so the
/// tip and the JSON document name the same languages.
fn preview_language_enable_suggestions(enablement: Option<&PreviewEnablement>) -> Vec<String> {
    let Some(PreviewEnablement { gaps, suggestion }) = enablement else {
        return Vec::new();
    };
    // One snippet for every language to add, built on the languages already
    // enabled that belong in this repo: a per-language `["typescript"]`
    // snippet would disable Python in a mixed repository, so following one
    // tip would produce the other. Default `rust` is kept only when Rust is
    // actually detected (#7648) or the user enabled it explicitly (#15304).
    let names = gaps
        .iter()
        .map(|gap| gap.label.as_str())
        .collect::<Vec<_>>()
        .join(" and ");
    let enabled_names: Vec<&str> = suggestion.iter().map(LanguageId::as_str).collect();
    let enabled_line = crate::domain::format_languages_enabled_toml(&enabled_names);
    let javascript_note = if gaps.iter().any(|gap| gap.label == "javascript") {
        " (the `typescript` entry also analyzes JavaScript)"
    } else {
        ""
    };
    vec![format!(
        "- Tip: {names} files detected but not enabled, so `ripr check` does not analyze them. Set `{enabled_line}` under `[languages]` in ripr.toml{javascript_note}"
    )]
}

/// The enabled languages and the detected, compiled-in preview languages that
/// are not enabled. `None` when there is nothing to suggest or the config
/// cannot be loaded (fail closed: no tip).
fn preview_languages_to_enable(
    root: &Path,
    detected: &[LanguageId],
    config: &Result<RiprConfig, String>,
) -> Option<PreviewEnablement> {
    // JavaScript is analyzed by the TypeScript adapter, so a detected
    // JavaScript source maps to the `typescript` entry. The tip prints the
    // canonical `typescript` name even though `javascript` is also accepted
    // as an alias, so one spelling owns the suggestion.
    let mut preview_detected: Vec<LanguageId> = Vec::new();
    for id in detected
        .iter()
        .copied()
        .filter(|id| matches!(language_status(*id), LanguageStatus::Preview))
    {
        let entry = config_entry(id);
        if !preview_detected.contains(&entry) {
            preview_detected.push(entry);
        }
    }
    if preview_detected.is_empty() {
        return None;
    }
    let config = config.as_ref().ok()?;
    let enabled = config.languages().enabled().to_vec();
    // One pass builds each (config entry, detected source) pair together, so the
    // count and the pairing are the same fact the tip prints and the JSON
    // document serializes (#5214 review).
    let gaps: Vec<PreviewLanguageGap> = preview_detected
        .into_iter()
        // Perl detects as a preview language (see language_status). In a
        // default build, `LanguageId::Perl.is_available()` is
        // `cfg!(feature="lang-perl")` == false, so the Tip never fires for
        // Perl anyway. This guard is defense-in-depth for the
        // `--features lang-perl` build: even when the Cargo feature is ON,
        // the adapter is still scaffold-only (#[cfg(test)] mod perl; not
        // production-routable, pipeline fail-closed stub). Suggesting
        // `perl` in that build would mislead: the user would enable it and
        // get zero analysis plus an explicit error. Detection at
        // detect_languages() stays honest; only the enablement Tip is
        // suppressed for Perl until Campaign 31 (#1379) lands the production
        // bridge. TypeScript/Python are real preview adapters and remain
        // Tip-eligible.
        .filter(|id| id.is_available() && !enabled.contains(id) && !matches!(id, LanguageId::Perl))
        .map(|entry| {
            let javascript_only = entry == LanguageId::TypeScript
                && !detected.contains(&LanguageId::TypeScript)
                && detected.contains(&LanguageId::JavaScript);
            PreviewLanguageGap {
                entry,
                label: if javascript_only {
                    "javascript".to_string()
                } else {
                    entry.as_str().to_string()
                },
            }
        })
        .collect();
    if gaps.is_empty() {
        return None;
    }
    // #15304 review: only the built-in default `rust` is dropped when no Rust
    // marker is found (#7648). A `rust` the user wrote into
    // `[languages].enabled` is their selection, and the replacement list must
    // keep it. So must a root whose crate is nested (`backend/Cargo.toml`):
    // `ripr check` analyzes that Rust, and a list without `rust` stops it.
    let keep_rust = detected.contains(&LanguageId::Rust)
        || crate::domain::enablement_tip_keeps_rust(root)
        || crate::config::languages_enabled_is_explicit(config);
    let suggestion = crate::domain::enablement_tip_languages(
        &enabled,
        keep_rust,
        gaps.iter().map(|gap| gap.entry),
    );
    Some(PreviewEnablement { gaps, suggestion })
}

/// The `[languages].enabled` entries a doctor tip may add, each paired with the
/// detected source it turns on.
///
/// The pair is built once and stored together, so the human tip and the typed
/// `preview_language_gaps` can never disagree about how many entries there are
/// or which label belongs to which entry (#5214 review: two parallel vectors
/// zipped together truncate silently the moment they diverge, which would drop a
/// gap from JSON while the screen still printed it).
struct PreviewEnablement {
    /// One (config entry, detected source name) pair per language to add.
    gaps: Vec<PreviewLanguageGap>,
    /// Copy-paste `[languages] enabled` list: already-enabled languages that
    /// belong in this repo, plus the gaps. Default `rust` is omitted when
    /// Rust is not detected (#7648).
    suggestion: Vec<LanguageId>,
}

/// One `[languages].enabled` entry and the detected source it analyzes.
struct PreviewLanguageGap {
    /// The config entry to add, a value `parse_languages_enabled` accepts.
    entry: LanguageId,
    /// The user-facing name of the detected source that entry analyzes.
    label: String,
}

/// The `[languages].enabled` entry that turns on analysis of `id`.
fn config_entry(id: LanguageId) -> LanguageId {
    match id {
        LanguageId::JavaScript => LanguageId::TypeScript,
        other => other,
    }
}

/// Print the detected test surfaces the environment probe found.
///
/// `framework` stays `None` rather than guessing when no clear marker is
/// found — doctor never claims a framework it cannot confirm. The
/// `<language>: …` fragment printed here is the same string the JSON
/// `test_surfaces[].evidence` carries.
/// Build the detected test surfaces for doctor (#2106). Each entry is one
/// `<language>: …` fragment the human screen prints, plus the detected
/// framework name typed separately for machine consumers.
fn detect_test_surfaces(
    root: &Path,
    detected: &[LanguageId],
) -> (
    Vec<output::doctor::DoctorTestSurface>,
    Option<PerlFileCounts>,
) {
    use output::doctor::DoctorTestSurface;
    let mut perl_counts = None;
    let surface = |language: &str, framework: Option<&str>, evidence: String| DoctorTestSurface {
        language: language.to_string(),
        framework: framework.map(str::to_string),
        evidence,
    };
    let mut surfaces: Vec<DoctorTestSurface> = Vec::new();
    for id in detected {
        match id {
            LanguageId::Rust => {
                // Cargo.toml presence is the Rust test surface marker
                // (`cargo test` and `#[cfg(test)]` are available in any
                // Cargo workspace).
                if root.join("Cargo.toml").exists() {
                    surfaces.push(surface(
                        "rust",
                        Some("cargo test"),
                        "rust: cargo test (#[cfg(test)])".to_string(),
                    ));
                } else {
                    surfaces.push(surface(
                        "rust",
                        None,
                        "rust: test framework not detected".to_string(),
                    ));
                }
            }
            LanguageId::Python => {
                // One shared detector (#2106 / #7664): the same pytest/unittest
                // marker set the adapter's code-level detection implies.
                // Mixed evidence emits one surface per confirmed framework.
                #[cfg(feature = "lang-python")]
                let frameworks = analysis::detect_python_test_frameworks(root);
                #[cfg(not(feature = "lang-python"))]
                let frameworks: Vec<&'static str> =
                    if root.join("pytest.ini").exists() || root.join("pyproject.toml").exists() {
                        vec!["pytest"]
                    } else {
                        Vec::new()
                    };
                if frameworks.is_empty() {
                    surfaces.push(surface(
                        "python",
                        None,
                        "python: test framework not detected".to_string(),
                    ));
                } else {
                    for name in frameworks {
                        surfaces.push(surface("python", Some(name), format!("python: {name}")));
                    }
                }
            }
            LanguageId::TypeScript | LanguageId::JavaScript => {
                // One shared detector (#2106): the same package.json /
                // config-file signals the adapter's package discovery trusts.
                let lang = id.as_str();
                #[cfg(feature = "lang-typescript")]
                let framework = analysis::detect_typescript_test_framework(root);
                #[cfg(not(feature = "lang-typescript"))]
                let framework: Option<&'static str> = if root.join("jest.config.js").exists()
                    || root.join("jest.config.ts").exists()
                    || root.join("jest.config.mjs").exists()
                    || root.join("jest.config.cjs").exists()
                {
                    Some("jest")
                } else if root.join("vitest.config.ts").exists()
                    || root.join("vitest.config.js").exists()
                    || root.join("vitest.config.mjs").exists()
                {
                    Some("vitest")
                } else if root.join("bun.lockb").exists() {
                    Some("bun")
                } else {
                    None
                };
                match framework {
                    Some(name) => {
                        surfaces.push(surface(lang, Some(name), format!("{lang}: {name}")))
                    }
                    None => surfaces.push(surface(
                        lang,
                        None,
                        format!("{lang}: test framework not detected"),
                    )),
                }
            }
            LanguageId::Go => {
                let framework = root.join("go.mod").exists().then_some("go test");
                surfaces.push(surface(
                    "go",
                    framework,
                    format!("go: {}", framework.unwrap_or("no go.mod at the root")),
                ));
            }
            LanguageId::Perl => {
                // Phase D PR 2 (#1408): upgraded Perl doctor diagnostics.
                let counts = count_perl_files(root);
                let PerlFileCounts { pm, pl, t, partial } = counts;
                perl_counts = Some(counts);
                if pm > 0 || pl > 0 || t > 0 {
                    let framework = detect_perl_framework(root);
                    let partial_note = if partial {
                        "; counts partial: walk stopped at entry budget"
                    } else {
                        ""
                    };
                    surfaces.push(surface(
                        "perl",
                        perl_framework_name(framework),
                        format!(
                            "perl: {} .pm, {} .pl, {} .t; framework: {}{}",
                            pm, pl, t, framework, partial_note
                        ),
                    ));
                    // Report adapter availability.
                    if id.is_available() {
                        surfaces.push(surface(
                            "perl",
                            None,
                            "perl: adapter compiled (lang-perl feature ON)".to_string(),
                        ));
                    } else {
                        // #7434: this catalog line is a semicolon-joined
                        // detection list, not the recovery owner. The full
                        // `unavailable_adapter_recovery()` paragraph already
                        // prints as Perl preview `next:` (and JSON
                        // `perl_preview.next_command`). Repeating it here
                        // made the human screen print the same ~340-character
                        // block twice. JSON `test_surfaces[].evidence` is this
                        // same catalog fragment by contract, so the field
                        // stays; only the catalog wording shortens.
                        surfaces.push(surface(
                            "perl",
                            None,
                            "perl: adapter NOT compiled (see Perl preview below)".to_string(),
                        ));
                    }
                    // Report runner availability from PATH, never the checkout cwd
                    // (#5103 / #4742 residual), through the same typed surface the
                    // JSON document serializes.
                    surfaces.push(surface("perl", None, perl_prove_path_line()));
                    // Report exact first command.
                    if id.is_available() {
                        surfaces.push(surface(
                            "perl",
                            None,
                            "perl: first command: ripr check --perl-facts <packet.json> --diff <diff.patch> --json".to_string(),
                        ));
                    }
                } else if partial {
                    surfaces.push(surface(
                        "perl",
                        None,
                        "perl: no Perl files detected in the scanned portion (walk stopped at entry budget)".to_string(),
                    ));
                } else {
                    surfaces.push(surface(
                        "perl",
                        None,
                        "perl: no Perl files detected".to_string(),
                    ));
                }
            }
        }
    }
    (surfaces, perl_counts)
}

/// The framework name a `detect_perl_framework` answer carries, or `None` for
/// its two "not detected" spellings, which name no framework.
fn perl_framework_name(framework: &str) -> Option<&str> {
    if framework.starts_with("not detected") {
        None
    } else {
        Some(framework)
    }
}

#[derive(Clone, Copy, Default)]
struct PerlFileCounts {
    pm: usize,
    pl: usize,
    t: usize,
    /// The walk stopped at its entry budget, so the counts are a lower bound
    /// (#16387 whole-command bound, following the language-detection budget).
    partial: bool,
}

fn count_perl_files(root: &Path) -> PerlFileCounts {
    count_perl_files_with_budget(
        root,
        crate::config::language_detection::DEFAULT_LANGUAGE_DETECTION_MAX_ENTRIES,
    )
}

fn count_perl_files_with_budget(root: &Path, max_entries: usize) -> PerlFileCounts {
    fn visit(dir: &Path, counts: &mut PerlFileCounts, visited: &mut usize, max_entries: usize) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if counts.partial {
                return;
            }
            if cancellation::checkpoint().is_err() {
                return;
            }
            *visited += 1;
            if *visited > max_entries {
                counts.partial = true;
                return;
            }
            let path = entry.path();
            if is_walkable_dir(&entry) {
                if !is_skipped_walk_dir(&path) {
                    visit(&path, counts, visited, max_entries);
                }
            } else if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
                match ext {
                    "pm" if path.is_file() => counts.pm += 1,
                    "pl" if path.is_file() => counts.pl += 1,
                    "t" if path.is_file() => counts.t += 1,
                    _ => {}
                }
            }
        }
    }
    let mut counts = PerlFileCounts::default();
    let mut visited = 0usize;
    visit(root, &mut counts, &mut visited, max_entries);
    counts
}

/// Detect the Perl test framework from .t files (shallow scan).
///
/// The answer depends only on what the `t/*.t` files say, never on the order
/// the directory lists them (#14103): `read_dir` order is filesystem-defined,
/// so "the first file that names a framework" reported `Test2::V0` on one
/// checkout and `Test::More` on another for the same mixed suite.
fn detect_perl_framework(root: &Path) -> &'static str {
    let t_dir = root.join("t");
    let Ok(entries) = std::fs::read_dir(&t_dir) else {
        return "not detected (no t/ directory)";
    };
    let sources = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "t"))
        .filter_map(|path| crate::bounded_input::read_repository_artifact(path).ok());
    perl_framework_in(sources).unwrap_or("not detected")
}

/// Framework markers in the order doctor prefers them. One file naming two
/// of them has always answered with the earlier one; the same order now
/// decides between files too.
const PERL_FRAMEWORK_MARKERS: [(&str, &str); 4] = [
    ("use Test2::V0", "Test2::V0"),
    ("use Test::More", "Test::More"),
    ("use Test::Exception", "Test::Exception"),
    ("use Test::Fatal", "Test::Fatal"),
];

/// The most preferred framework any of `sources` names, whatever order they
/// arrive in.
fn perl_framework_in<S: AsRef<str>>(sources: impl IntoIterator<Item = S>) -> Option<&'static str> {
    let mut best: Option<usize> = None;
    for source in sources {
        let source = source.as_ref();
        let limit = best.unwrap_or(PERL_FRAMEWORK_MARKERS.len());
        if let Some(rank) = PERL_FRAMEWORK_MARKERS[..limit]
            .iter()
            .position(|(marker, _)| source.contains(marker))
        {
            best = Some(rank);
            if rank == 0 {
                break;
            }
        }
    }
    best.map(|rank| PERL_FRAMEWORK_MARKERS[rank].1)
}

/// Perl test runners doctor may name. Availability is PATH-only (#5103).
const PERL_PATH_RUNNERS: [&str; 4] = ["prove", "yath", "carton", "dzil"];

fn perl_prove_path_line() -> String {
    if path_command("prove").is_some() {
        "perl: prove available on PATH".to_string()
    } else {
        "perl: prove NOT found on PATH".to_string()
    }
}

/// Resolve a doctor probe name to a program.
///
/// Bare names (`prove`, `perllsp`) come from PATH only. Windows `where`
/// searches the process cwd first, so a repo-local `prove.cmd` must not
/// count. Names that already contain a path separator are explicit paths
/// (the opted-in `[perl].executable`).
fn doctor_program(candidate: &str) -> Option<PathBuf> {
    if program_name_is_explicit_path(candidate) {
        Some(PathBuf::from(candidate))
    } else {
        path_command(candidate)
    }
}

/// Rich Perl preview for the doctor (Campaign 31 item 5). Reports everything a
/// maintainer needs to know whether Perl analysis is available and how to
/// invoke it: project markers, lang-perl compiled, [perl] producer configured,
/// perllsp/perl-lsp found + version, schema compatible, t/ and t2/ roots,
/// detected test frameworks, runner availability, and an exact next command.
///
/// Conservative throughout: every line reports only what the static layer can
/// determine. No claim is made that the producer works end-to-end (that is the
/// two-binary proof, item 3). Prints only when Perl markers are detected.
/// Shared wording for a refused `[perl].executable`. Compact and verbose
/// both include this exact phrase so the opt-in smoke test cannot pass one
/// surface and miss the other. Control and bidi characters are spelled
/// `\u{XX}` so a crafted path cannot forge extra doctor lines.
fn ignored_perl_executable_disclosure(refused: &str) -> String {
    format!(
        "ignoring [perl].executable `{}` from ripr.toml (not run)",
        display_text(refused)
    )
}

/// One line for a workspace where Perl is detected and its adapter is compiled
/// in but `[languages] enabled` omits it: `ripr check` skips Perl until the
/// config says otherwise. Names the managed-mode config and whether the
/// canonical exporter is on PATH. Silent when Perl is enabled, not detected,
/// not compiled (the detected-languages line already says so), or when
/// enablement is unknown (config failed to load).
fn perl_not_enabled_line(
    detected: &[output::doctor::DoctorDetectedLanguage],
    preview: Option<&output::doctor::DoctorPerlPreview>,
) -> Option<String> {
    let perl = detected
        .iter()
        .find(|language| language.language == LanguageId::Perl.as_str())?;
    if !perl.adapter_available || perl.enabled != Some(false) {
        return None;
    }
    let exporter = crate::domain::PERL_FACT_EXPORTER;
    let on_path = match preview {
        Some(p) if p.canonical_exporter_on_path => "is on PATH",
        Some(_) => "is NOT on PATH",
        None => "PATH state unknown",
    };
    Some(format!(
        "~ Perl is detected but not enabled, so `ripr check` skips it. Add \"perl\" to `enabled` under `[languages]` and set `producer = \"{exporter}\"` under `[perl]` in ripr.toml; `{exporter}` {on_path}"
    ))
}

fn ignored_perl_executable_compact_lines(
    preview: Option<&output::doctor::DoctorPerlPreview>,
) -> Option<Vec<String>> {
    preview
        .and_then(|preview| preview.ignored_configured_executable.as_deref())
        .map(|refused| {
            vec![
                format!("- {}", ignored_perl_executable_disclosure(refused)),
                format!(
                    "  set {}=1 to trust it",
                    crate::config::PERL_EXECUTABLE_OPT_IN_ENV
                ),
            ]
        })
}

/// Compact-screen line for a refused PATH exporter (#5349 finding 1).
/// The full Perl preview is verbose-only, but a security refusal must
/// not be hidden behind `--verbose`.
fn perl_exporter_refused_compact_line(
    preview: Option<&output::doctor::DoctorPerlPreview>,
) -> Option<String> {
    let preview = preview?;
    if preview.exporter.state != output::doctor::DoctorPerlExporterState::Refused {
        return None;
    }
    Some(format!(
        "- exporter: refused `{}` (not run): resolved path is inside the analyzed checkout; set {}=1 to trust it",
        display_text(preview.exporter.executable.as_deref().unwrap_or_default()),
        crate::config::PERL_EXECUTABLE_OPT_IN_ENV
    ))
}

/// The Perl preview lines, in the order the human screen prints them. Rendered
/// from the same typed value the JSON `perl_preview` object serializes, so the
/// two surfaces cannot drift.
fn perl_preview_lines(preview: &output::doctor::DoctorPerlPreview) -> Vec<String> {
    let mut lines = vec![
        "- Perl preview:".to_string(),
        format!(
            "project: {} .pm, {} .pl, {} .t{}",
            preview.pm_files,
            preview.pl_files,
            preview.t_files,
            if preview.counts_partial {
                " (counts partial: walk stopped at entry budget)"
            } else {
                ""
            }
        ),
    ];

    // lang-perl compiled? (cfg!(feature = "lang-perl") is build-time constant.)
    if preview.adapter_compiled {
        lines.push("adapter: compiled (lang-perl feature ON)".to_string());
    } else {
        lines.push("adapter: NOT compiled in this ripr binary (see next)".to_string());
    }

    // [perl] producer configured?
    lines.push(match preview.producer.as_deref() {
        Some("perl-ripr-facts") => {
            "producer: configured as `perl-ripr-facts` (canonical)".to_string()
        }
        Some("perllsp") => "producer: configured as `perllsp` (compatibility wrapper)".to_string(),
        Some("perl-lsp") => {
            "producer: configured as `perl-lsp` (compatibility wrapper)".to_string()
        }
        Some(other) => format!("producer: configured as `{other}`"),
        None => "producer: not configured (managed mode off)".to_string(),
    });

    // A configured executable the opt-in gate refused, so the user can see why
    // the configured path was not probed.
    if let Some(refused) = &preview.ignored_configured_executable {
        lines.push(format!(
            "executable: {}; set {}=1 to trust it",
            ignored_perl_executable_disclosure(refused),
            crate::config::PERL_EXECUTABLE_OPT_IN_ENV
        ));
    }

    // Find a compatible exporter: one that accepts the managed `ripr-facts`
    // subcommand (`--version` only supplies the reported version; the
    // canonical exporter has none). A binary that only answers
    // `--version` (for example the published perllsp LSP server) is reported
    // as found-but-incompatible, never as a working exporter.
    lines.extend(perl_exporter_lines(&preview.exporter));

    // schema compatible? (always reports the schema this ripr build consumes.)
    lines.push(format!("schema: {} expected", preview.expected_schema));

    // t/ and t2/ roots detected?
    lines.push(format!(
        "test roots: {}",
        perl_test_roots_display(&preview.test_roots)
    ));

    // Detected test frameworks.
    lines.push(format!(
        "frameworks: {}",
        perl_list_display(&preview.frameworks, "none detected")
    ));

    // Runner availability: prove/yath/carton/dzil.
    lines.push(format!(
        "runners: {}",
        perl_list_display(&preview.runners, "none found on PATH")
    ));

    // Exact next command: branch on whether the adapter is compiled in,
    // whether managed mode is configured, and whether a COMPATIBLE exporter
    // is present.
    lines.push(format!("next: {}", preview.next_command));

    // The heading is the one line without the two-space body indent.
    let mut rendered = Vec::new();
    for (index, line) in lines.into_iter().enumerate() {
        if index == 0 {
            rendered.push(line);
        } else {
            rendered.push(format!("  {line}"));
        }
    }
    rendered
}

/// The `test roots:` value for the detected Perl test roots.
fn perl_test_roots_display(roots: &[&str]) -> String {
    match roots {
        [t, t2] => format!("{t} and {t2} detected"),
        [only] => format!("{only} detected"),
        [] => "none detected".to_string(),
        _ => roots.join(", "),
    }
}

fn perl_list_display(values: &[&str], empty: &str) -> String {
    if values.is_empty() {
        empty.to_string()
    } else {
        values.join(", ")
    }
}

/// The typed Perl preview state, or `None` when the marker scan found no Perl
/// project. Computed once per run and read by both surfaces.
fn probe_perl_preview(
    root: &Path,
    config: Option<&RiprConfig>,
    counts: PerlFileCounts,
) -> output::doctor::DoctorPerlPreview {
    let producer_configured = perl_producer_configured(config);
    let refused_executable =
        config.and_then(|config| config.perl().refused_executable().map(Path::to_path_buf));
    let exporter = probe_perl_exporter(root, config);
    let adapter_compiled = cfg!(feature = "lang-perl");
    output::doctor::DoctorPerlPreview {
        pm_files: counts.pm,
        pl_files: counts.pl,
        t_files: counts.t,
        counts_partial: counts.partial,
        adapter_compiled,
        producer: producer_configured.clone(),
        ignored_configured_executable: refused_executable.map(|path| path.display().to_string()),
        canonical_exporter_on_path: doctor_program(crate::domain::PERL_FACT_EXPORTER).is_some(),
        exporter: exporter_typed(&exporter),
        expected_schema: crate::app::PERL_FACT_PACKET_SCHEMA.to_string(),
        test_roots: detect_perl_test_roots(root),
        frameworks: detect_perl_frameworks(root),
        runners: perl_runners(),
        // Exact next command: branch on whether the adapter is compiled in,
        // whether managed mode is configured, and whether a COMPATIBLE exporter
        // is present.
        next_command: perl_next_command(
            adapter_compiled,
            producer_configured.as_deref(),
            exporter.compatible_bin(),
        ),
    }
}

fn exporter_typed(exporter: &PerlExporterProbe) -> output::doctor::DoctorPerlExporter {
    use output::doctor::{DoctorPerlExporter, DoctorPerlExporterState};
    let (state, (executable, version)) = match exporter {
        PerlExporterProbe::Compatible { bin, version } => (
            DoctorPerlExporterState::Compatible,
            (Some(bin.clone()), Some(version.clone())),
        ),
        PerlExporterProbe::Incompatible { bin, version } => (
            DoctorPerlExporterState::Incompatible,
            (Some(bin.clone()), Some(version.clone())),
        ),
        PerlExporterProbe::NotFound => (DoctorPerlExporterState::NotFound, (None, None)),
        PerlExporterProbe::Refused { bin } => {
            (DoctorPerlExporterState::Refused, (Some(bin.clone()), None))
        }
    };
    DoctorPerlExporter {
        state,
        executable,
        version,
    }
}

/// Perl test runners found on PATH, in a fixed order.
///
/// Availability is PATH-only and comes from the shared
/// [`PERL_PATH_RUNNERS`] order and resolver (#5103 / #4742 residual): a
/// repo-local `prove.cmd` in the checkout must never read as "available on
/// PATH". This feeds the typed `perl_preview.runners` the JSON document
/// serializes, so the machine surface inherits the same rule rather than a
/// second copy of it.
fn perl_runners() -> Vec<&'static str> {
    PERL_PATH_RUNNERS
        .into_iter()
        .filter(|name| path_command(name).is_some())
        .collect()
}

/// Whether `[perl].producer` is configured in the root's ripr config. Returns
/// the configured producer name, or None if not set / config unreadable.
/// Takes the already-loaded configuration so the preview agrees with
/// `config_defaults` instead of racing a second load.
fn perl_producer_configured(config: Option<&RiprConfig>) -> Option<String> {
    let config = config?;
    config.perl().producer().map(|s| s.to_string())
}

/// Result of probing for a Perl fact exporter.
#[derive(Debug, PartialEq, Eq)]
enum PerlExporterProbe {
    /// Accepts the managed `ripr-facts` subcommand. `version` is
    /// "version unknown" when `--version` did not answer.
    Compatible { bin: String, version: String },
    /// Answers `--version` but rejects `ripr-facts`, so managed mode would
    /// fail against it. Not an exporter ripr can use.
    Incompatible { bin: String, version: String },
    /// No candidate answered `--version` or accepted `ripr-facts`.
    NotFound,
    /// A PATH hit canonicalized inside the analyzed root and was not run
    /// (#5349). Carries the resolved program path for the report.
    Refused { bin: String },
}

impl PerlExporterProbe {
    fn compatible_bin(&self) -> Option<&str> {
        match self {
            PerlExporterProbe::Compatible { bin, .. } => Some(bin),
            _ => None,
        }
    }
}

/// Upper bound on bytes captured from each probe stream. Help and version
/// text is small; an unknown binary must not flood the doctor.
const PERL_EXPORTER_PROBE_OUTPUT_LIMIT: usize = 64 * 1024;

/// Whether doctor must refuse to execute this PATH hit: its canonical path
/// lies under the analyzed root and the user did not opt in (#5349). The
/// analyzed checkout is hostile input to a read-only diagnosis. Relative
/// PATH entries keep working for exporters outside the root because only
/// the canonical destination is judged, not the PATH spelling.
fn perl_path_exporter_refused(candidate: &Path, root: &Path, opt_in: bool) -> bool {
    !opt_in && path_lies_under_root(candidate, root)
}

/// Probe for a compatible Perl fact exporter. Honors `[perl].executable`
/// when set; otherwise probes PATH for `perl-ripr-facts` (canonical, post
/// perl-lsp-swarm #3294), then `perllsp` (the compatibility name managed
/// mode invokes for `producer = "perllsp"` or `"perl-lsp"`). A bare
/// `perl-lsp` binary is not probed: managed mode never invokes that name,
/// and unrelated crates install binaries called `perl-lsp`.
///
/// Compatibility is a capability probe, not an end-to-end proof: the
/// candidate must exit successfully for `ripr-facts --help` and its help
/// must mention `--schema`, the first flag of the managed argv. Both probes
/// run under the configured `[perl].timeout_ms` deadline with bounded
/// capture and a null stdin, so an LSP server that waits on stdin cannot
/// hang the doctor. Packet validity is still only checked by `ripr check`.
fn probe_perl_exporter(root: &Path, config: Option<&RiprConfig>) -> PerlExporterProbe {
    let timeout =
        std::time::Duration::from_millis(config.map_or(30_000, |c| c.perl().timeout_ms()));
    // `[perl].executable` from ripr.toml is only probed when the user opts
    // in (see `PerlConfig::executable`); doctor is usually the first command
    // run in a fresh clone and must not execute a repository-chosen program.
    let explicit = config.and_then(|c| c.perl().executable().map(|p| p.display().to_string()));
    let has_explicit = explicit.is_some();
    let candidates: Vec<String> = match explicit {
        Some(path) => vec![path],
        None => vec![
            crate::domain::PERL_FACT_EXPORTER.to_string(),
            "perllsp".to_string(),
        ],
    };
    let opt_in = crate::config::perl_executable_opt_in();
    let resolved_root = judged_exporter_path(root);
    let mut first_incompatible = None;
    let mut first_refused = None;
    for candidate in &candidates {
        let Some(program) = doctor_program(candidate) else {
            continue;
        };
        // Resolve once: the judged path is the reported path and the
        // executed path (#5349 findings 2 and 6). A later swap of the
        // relative or symlink PATH spelling therefore cannot redirect
        // execution to a different file than the one that was judged.
        let judged = judged_exporter_path(&program);
        // #5349: never execute a PATH hit whose canonical path lies under
        // the analyzed root unless the user opted in. The explicit
        // `[perl].executable` branch only reaches here when opted in, so
        // its existing gating is unchanged.
        // `judged`/`resolved_root` are already canonical, so this
        // re-judgement is idempotent and cannot be redirected by
        // swapping the original PATH spelling.
        if !has_explicit && perl_path_exporter_refused(&judged, &resolved_root, opt_in) {
            first_refused.get_or_insert(PerlExporterProbe::Refused {
                bin: judged.display().to_string(),
            });
            continue;
        }
        let program = judged;
        let bin = program.display().to_string();
        // The canonical exporter has no top-level `--version` (it exits 1 on
        // it), so a failed version probe is not "missing": the capability
        // probe below decides compatibility and the version reads unknown.
        let version_answer = run_exporter_probe(&program, &["--version"], timeout)
            .filter(|output| output.status.success())
            .map(|output| {
                String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string()
            });
        let answered_version = version_answer.is_some();
        let version = match version_answer {
            Some(version) if !version.is_empty() => version,
            _ => "version unknown".to_string(),
        };
        if exporter_accepts_ripr_facts(&program, timeout) {
            return PerlExporterProbe::Compatible { bin, version };
        }
        // Only a binary that answered `--version` is reported as an
        // incompatible exporter; a silent non-exporter stays not found.
        if answered_version {
            first_incompatible.get_or_insert(PerlExporterProbe::Incompatible { bin, version });
        }
    }
    // A refusal is a security decision and must not be masked by an
    // incompatible hit for the other candidate name (#5349 finding 3).
    first_refused
        .or(first_incompatible)
        .unwrap_or(PerlExporterProbe::NotFound)
}

/// Whether `candidate ripr-facts --help` succeeds and documents `--schema`.
fn exporter_accepts_ripr_facts(candidate: &Path, timeout: std::time::Duration) -> bool {
    run_exporter_probe(candidate, &["ripr-facts", "--help"], timeout).is_some_and(|output| {
        output.status.success()
            && (String::from_utf8_lossy(&output.stdout).contains("--schema")
                || String::from_utf8_lossy(&output.stderr).contains("--schema"))
    })
}

/// The single exporter spawn site for doctor: bounded, deadline-enforced,
/// null stdin. `None` when the binary cannot be spawned, times out, or
/// exceeds the capture limit.
fn run_exporter_probe(
    candidate: &Path,
    args: &[&str],
    timeout: std::time::Duration,
) -> Option<std::process::Output> {
    let mut command = std::process::Command::new(candidate);
    crate::process_owner::program_path::drop_relative_path_entries(&mut command);
    command.args(args);
    crate::git::collect_output_with_deadline_and_limit(
        command,
        timeout,
        PERL_EXPORTER_PROBE_OUTPUT_LIMIT,
        &format!("Perl fact exporter probe `{}`", candidate.display()),
    )
    .ok()
}

/// Doctor lines for the typed exporter probe result. The `Compatible` and
/// `Incompatible` arms name the probed binary and its version because the
/// probe only recorded them for those two states.
fn perl_exporter_lines(exporter: &output::doctor::DoctorPerlExporter) -> Vec<String> {
    use output::doctor::DoctorPerlExporterState;
    match exporter.state {
        DoctorPerlExporterState::Compatible => vec![format!(
            "exporter: compatible `{}` ({}) accepts `ripr-facts` (capability probe only; packets are validated by `ripr check`)",
            exporter.executable.as_deref().unwrap_or_default(),
            exporter.version.as_deref().unwrap_or_default()
        )],
        DoctorPerlExporterState::Incompatible => vec![
            format!(
                "exporter: found `{}` ({}) but it does not accept `ripr-facts`; not a compatible exporter",
                exporter.executable.as_deref().unwrap_or_default(),
                exporter.version.as_deref().unwrap_or_default()
            ),
            format!(
                "note: managed mode runs `<exporter> ripr-facts --schema {} ...`; the compatible exporter is `{}`, which is not yet published",
                crate::app::PERL_FACT_PACKET_SCHEMA,
                crate::domain::PERL_FACT_EXPORTER
            ),
        ],
        DoctorPerlExporterState::NotFound => vec![format!(
            "exporter: NOT found (expected `{}` or a `perllsp` wrapper on PATH, or [perl].executable with {}=1); `{}` is not yet published",
            crate::domain::PERL_FACT_EXPORTER,
            crate::config::PERL_EXECUTABLE_OPT_IN_ENV,
            crate::domain::PERL_FACT_EXPORTER
        )],
        DoctorPerlExporterState::Refused => vec![
            format!(
                "exporter: refused `{}` (not run): resolved path is inside the analyzed checkout, so doctor does not execute it",
                display_text(exporter.executable.as_deref().unwrap_or_default())
            ),
            format!(
                "note: set {}=1 to trust it, or put the exporter outside the repo and on PATH",
                crate::config::PERL_EXECUTABLE_OPT_IN_ENV
            ),
        ],
    }
}

/// Detect Perl test directories: `t/` and `t2/`.
fn detect_perl_test_roots(root: &Path) -> Vec<&'static str> {
    let mut roots = Vec::new();
    if root.join("t").is_dir() {
        roots.push("t/");
    }
    if root.join("t2").is_dir() {
        roots.push("t2/");
    }
    roots
}

/// Detect Perl test frameworks from .t files in t/ and t2/ (Test::More,
/// Test2::V0/V1/Suite, Test::Exception, Test::Fatal). Empty means none were
/// found; doctor never names a framework it did not read.
fn detect_perl_frameworks(root: &Path) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = Vec::new();
    let mut contents: Vec<String> = Vec::new();
    for dir in ["t", "t2"] {
        let test_dir = root.join(dir);
        let Ok(entries) = std::fs::read_dir(&test_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "t")
                && let Ok(content) = crate::bounded_input::read_repository_artifact(&path)
            {
                contents.push(content);
            }
        }
    }
    let blob = contents.join("\n");
    if blob.contains("use Test2::V1") || blob.contains("use Test2::Bundle::More") {
        found.push("Test2::V1");
    }
    if blob.contains("use Test2::V0") || blob.contains("use Test2::Tools::Basic") {
        found.push("Test2::V0");
    }
    if blob.contains("use Test2::Suite") {
        found.push("Test2::Suite");
    }
    if blob.contains("use Test::More") {
        found.push("Test::More");
    }
    if blob.contains("use Test::Exception") {
        found.push("Test::Exception");
    }
    if blob.contains("use Test::Fatal") {
        found.push("Test::Fatal");
    }
    found
}

/// Choose the exact next command based on adapter availability, producer
/// configuration, and whether a COMPATIBLE exporter was found.
///
/// An uncompiled adapter comes first: every other recommendation (a
/// `ripr.toml` edit, `--perl-facts`) fails against this binary, so the only
/// honest next step is the shared prerequisite text.
fn perl_next_command(
    adapter_compiled: bool,
    producer_configured: Option<&str>,
    compatible_exporter: Option<&str>,
) -> String {
    if !adapter_compiled {
        return LanguageId::Perl.unavailable_adapter_recovery();
    }
    let managed = producer_configured.is_some_and(crate::app::is_managed_perl_producer);
    if managed && compatible_exporter.is_some() {
        // Managed mode + compatible producer present: ripr invokes the
        // exporter itself. There is no --languages flag (#2105): perl is
        // enabled through config, and check then runs the enabled set.
        // Name the additive edit, not a replacement list, so a user with
        // TypeScript/Python already enabled keeps them (#2105 review).
        "add \"perl\" to [languages] enabled in ripr.toml, then: ripr check".to_string()
    } else if managed {
        // Managed mode configured but no compatible producer.
        format!(
            "install a compatible Perl fact exporter (`{}`, not yet published) on PATH, or set [perl].executable and {}=1, and add \"perl\" to [languages] enabled in ripr.toml, then: ripr check",
            crate::domain::PERL_FACT_EXPORTER,
            crate::config::PERL_EXECUTABLE_OPT_IN_ENV
        )
    } else {
        // Explicit packet mode (or producer absent): supply --perl-facts.
        "ripr check --perl-facts <packet.json> --diff <diff.patch> --json".to_string()
    }
}

/// Print static limitation notes for the doctor first-run diagnosis.
///
/// Every statement is conservative: no claim is made beyond what the static
/// analysis layer can actually determine. Wording sources:
///   - `language.rs` doc comment: TypeScript/JavaScript/Python/Perl are
///     preview surfaces.
///   - `StaticLimitKind::CrossLanguageOracleVisibilityUnresolved` wire string
///     and its doc comment.
///   - 0.9.0 CHANGELOG non-claims.
fn known_limitation_lines() -> Vec<String> {
    vec![
        "- Known limitations:".to_string(),
        "  TypeScript/JavaScript/Bun analysis is preview (advisory only); \
        not stable support — findings are additive, not gating"
            .to_string(),
        "  Cross-language oracle visibility is fail-closed: an FFI/binding seam tested \
        from another language reads as cross_language_oracle_visibility_unresolved, \
        not a Rust gap — verify the external oracle directly"
            .to_string(),
        format!(
            "  Full-repo repo-exposure analysis applies a default cap of {} seams; \
        set RIPR_REPO_EXPOSURE_SEAM_LIMIT=0 to analyze all seams.",
            analysis::DEFAULT_REPO_EXPOSURE_SEAM_LIMIT
        ),
        "  Preview-language evidence is advisory and does not block by default; \
        it yields repair cards or packets only for findings that satisfy the full \
        actionability, edit, verify, and receipt contract"
            .to_string(),
    ]
}

/// The typed evidence on whether git ignore rules cover ripr's own artifact
/// roots under the doctor root (#7663, relocated bases #8751). Standard
/// Python `.gitignore` templates cover `__pycache__/` and `.pytest_cache/`
/// but never Rust-conventional `target/`, so a routine `git add -A` commits
/// ripr's own reports and caches into the user's history; the next `ripr
/// check` then diffs them. The probed roots are the ones ripr's writers
/// actually use — the default `target/ripr` plus any in-repository
/// relocation — so a `RIPR_CACHE_DIR` or `[perl].cache_dir` move cannot
/// silently take the reports out from under the warning (#8751).
/// `git check-ignore --no-index` applies the full ignore semantics (nested
/// `.gitignore` files, `.git/info/exclude`, global excludes) without letting
/// already-tracked descendants veto the answer, so it — not a line-by-line
/// reimplementation — decides coverage. Exit 1 means the path is positively
/// not ignored; exit 0 means covered; any other outcome (not a repository,
/// git unavailable, deadline) keeps doctor honest by reporting `NotChecked`
/// instead of claiming a checked fact it could not establish. Tracked
/// descendants are a separate fact the ignore verdict deliberately does not
/// fold in (#8257 review follow-up).
fn ripr_artifact_ignore(
    root: &Path,
    artifact_roots: &[PathBuf],
) -> output::doctor::DoctorArtifactIgnore {
    use output::doctor::DoctorArtifactIgnore;
    let present: Vec<PathBuf> = artifact_roots
        .iter()
        .filter(|relative| root.join(relative).is_dir())
        .cloned()
        .collect();
    if present.is_empty() {
        return DoctorArtifactIgnore::NoArtifacts;
    }
    // A Cargo project's repair preflight needs the whole build directory
    // `target/` ignored (a child-only `/target/ripr/` rule is insufficient),
    // so coverage of the default root is judged by `target/` itself and the
    // advice names `/target/` (#9006).
    let cargo_project = root.join("Cargo.toml").is_file();
    let probe_roots = if cargo_project {
        let mut roots: Vec<PathBuf> = Vec::new();
        for relative in &present {
            let probe = if analysis::artifact_root_pathspec(relative) == "target/ripr" {
                PathBuf::from("target")
            } else {
                relative.clone()
            };
            if !roots.contains(&probe) {
                roots.push(probe);
            }
        }
        roots
    } else {
        present
    };
    let Some(uncovered) = uncovered_artifact_roots(root, &probe_roots) else {
        return DoctorArtifactIgnore::NotChecked;
    };
    if uncovered.is_empty() {
        return DoctorArtifactIgnore::Ignored;
    }
    // Only the repair prerequisite is unmet when a child-only rule already
    // ignores ripr's own reports: do not claim `git add -A` would commit them.
    if cargo_project
        && uncovered_artifact_roots(root, &[PathBuf::from("target/ripr")])
            .is_some_and(|child| child.is_empty())
    {
        return DoctorArtifactIgnore::Unignored {
            warning: format!(
                "~ ripr's own reports under target/ripr are ignored, but Rust repair \
                 requires Cargo's whole build directory `target/` to be Git-ignored. \
                 {}",
                artifact_gitignore_advice(&uncovered),
            ),
        };
    }
    DoctorArtifactIgnore::Unignored {
        warning: format!(
            "~ ripr artifacts under {} are not covered by git ignore rules; \
             `git add -A` would commit ripr's own reports into your history. \
             {}",
            artifact_roots_display(&uncovered),
            artifact_gitignore_advice(&uncovered),
        ),
    }
}

/// Pasteable `.gitignore` advice for uncovered roots. One entry keeps the
/// historical single-line wording; multiple entries are newline-separated
/// because Git applies one pattern per line.
fn artifact_gitignore_advice(uncovered: &[String]) -> String {
    let entries: Vec<String> = uncovered
        .iter()
        .map(|root| analysis::artifact_root_gitignore_entry(Path::new(root)))
        .collect();
    match entries.len() {
        0 => String::new(),
        1 => format!("Add this line to .gitignore: {}", entries[0]),
        _ => format!("Add these lines to .gitignore:\n{}", entries.join("\n")),
    }
}

/// The repository-relative artifact roots git positively reports as not
/// covered by ignore rules. `git check-ignore --no-index` applies the full
/// ignore semantics (nested `.gitignore` files, `.git/info/exclude`, global
/// excludes) without letting already-tracked descendants veto the answer, so
/// it decides coverage rather than a line-by-line reimplementation. The probe
/// passes the PLAIN root: check-ignore takes pathnames, not pathspecs, and its
/// ignore-rule globs match the literal characters of the pathname (PR #8901
/// review, coderabbit; verified against git 2.47). `--no-index` asks only
/// whether ignore RULES cover the path: without it, a tracked descendant (the
/// exact state #7663 addresses: ripr reports already committed into history)
/// makes check-ignore answer "not ignored" even when `/target/ripr/` is
/// configured, so doctor would demand a rule that already exists. Exit 1 means
/// the path is positively not ignored; exit 0 means covered; any other outcome
/// (not a repository, git unavailable, deadline) returns `None` so the caller
/// reports `NotChecked`/`NoArtifacts` instead of claiming a checked fact it
/// could not establish. Tracked descendants are a separate fact the ignore
/// verdict deliberately does not fold in (#8257 review follow-up).
///
/// Probing a root that does not exist yet is valid (that is what
/// `--no-index` is for) and is exactly what the first-run pre-emptive
/// warning needs (#9858).
pub(crate) fn uncovered_artifact_roots(
    root: &Path,
    artifact_roots: &[PathBuf],
) -> Option<Vec<String>> {
    let mut uncovered: Vec<String> = Vec::new();
    for relative in artifact_roots {
        let pathspec = analysis::artifact_root_pathspec(relative);
        // A directory-only ignore rule (`/target/ripr/`) cannot match a path
        // git cannot see as a directory: on a first run the artifact root
        // does not exist yet, so probe it with a trailing slash. An existing
        // root answers identically in both forms (verified against git
        // 2.47), so the present-artifact verdict is unchanged (#9858).
        let probe_path = if root.join(relative).is_dir() {
            pathspec.clone()
        } else {
            format!("{pathspec}/")
        };
        let probe = match crate::git::run_git_output_with_deadline(
            root,
            &["check-ignore", "--no-index", "-q", "--", &probe_path],
            Some(std::time::Duration::from_secs(5)),
        ) {
            Ok(probe) => probe,
            Err(_) => return None,
        };
        match probe.status.code() {
            Some(0) => {}
            Some(1) if self_ignored_contents(root, &pathspec)? => {}
            Some(1) => uncovered.push(pathspec),
            _ => return None,
        }
    }
    Some(uncovered)
}

/// Whether ripr's own self-ignore file covers the default artifact root.
/// ripr's `target/ripr/.gitignore` holds `*`, which git applies to the
/// directory's contents, not to the directory name, so the plain root probe
/// answers "not ignored" while `git status` stays clean. Only the default
/// `target/ripr` root qualifies, and only when its ignore file is exactly the
/// one ripr writes: a user-owned file there may unignore part of the tree
/// (`!reports/`), and the Cargo `target` substitute must keep its own
/// whole-directory verdict (#9006). Git still decides the answer: a
/// would-be entry is probed so an outer negation rule is honored. `Some(false)`
/// when the fallback does not apply; `None` when git could not answer.
fn self_ignored_contents(root: &Path, pathspec: &str) -> Option<bool> {
    if pathspec != crate::atomic_file::DEFAULT_OUTPUT_ROOT {
        return Some(false);
    }
    let marker = root.join(pathspec).join(".gitignore");
    let is_ripr_marker = std::fs::symlink_metadata(&marker)
        .is_ok_and(|metadata| metadata.file_type().is_file())
        && std::fs::read_to_string(&marker)
            .is_ok_and(|text| text == crate::atomic_file::DEFAULT_OUTPUT_ROOT_GITIGNORE);
    if !is_ripr_marker {
        return Some(false);
    }
    let entry = format!("{pathspec}/ripr-artifact");
    let probe = crate::git::run_git_output_with_deadline(
        root,
        &["check-ignore", "--no-index", "-q", "--", &entry],
        Some(std::time::Duration::from_secs(5)),
    )
    .ok()?;
    match probe.status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

/// #9858: on the first run in a non-Cargo project nothing exists under
/// `target/ripr` yet, so `ripr_artifact_ignore` reports `NoArtifacts` and the
/// newcomer who runs `ripr doctor` before anything else gets no ignore
/// guidance, then `ripr pilot` leaves a `target/` tree their VCS flags, one
/// `git add .` from being committed. Python/TypeScript templates never ignore
/// Cargo-conventional `target/`, so probe the would-be root anyway and warn
/// before the first write. A Cargo project keeps first-run silence for the
/// default `target/ripr` tree only — the whole-`target/` convention and
/// self-ignore cover that path — while relocated in-repository bases stay
/// warned the same as in non-Cargo projects (#12100). A probe that cannot
/// establish coverage (not a git repository, git unavailable, deadline)
/// stays `NotChecked`-quiet like the existing verdict.
fn preemptive_artifact_ignore(
    root: &Path,
    artifact_roots: &[PathBuf],
) -> output::doctor::DoctorArtifactIgnore {
    use output::doctor::DoctorArtifactIgnore;
    // The default `target/ripr` tree ignores itself the moment a command
    // first writes there (`atomic_file::write_self_ignore_file`), so
    // only a relocated in-repository writer base still needs a user rule.
    let relocated: Vec<PathBuf> = artifact_roots
        .iter()
        .filter(|relative| {
            analysis::artifact_root_pathspec(relative) != crate::atomic_file::DEFAULT_OUTPUT_ROOT
        })
        // #20604: nothing can be written under a path that runs through a
        // file (`RIPR_CACHE_DIR` naming a file), so there is nothing to
        // ignore; the cache note says what is wrong instead.
        .filter(|relative| !runs_through_a_file(root, relative))
        .cloned()
        .collect();
    if relocated.is_empty() {
        return DoctorArtifactIgnore::NoArtifacts;
    }
    let Some(uncovered) = uncovered_artifact_roots(root, &relocated) else {
        return DoctorArtifactIgnore::NotChecked;
    };
    if uncovered.is_empty() {
        return DoctorArtifactIgnore::Ignored;
    }
    DoctorArtifactIgnore::Unignored {
        warning: format!(
            "~ ripr will write artifacts under {} in this project (not covered by \
             git ignore rules); `git add -A` would commit ripr's own reports \
             into your history. {}",
            artifact_roots_display(&uncovered),
            artifact_gitignore_advice(&uncovered),
        ),
    }
}

/// True when `relative` or one of its ancestors below `root` exists and is
/// not a directory, so no file can ever be created under it.
fn runs_through_a_file(root: &Path, relative: &Path) -> bool {
    relative
        .ancestors()
        .filter(|ancestor| !ancestor.as_os_str().is_empty())
        .any(|ancestor| {
            std::fs::metadata(root.join(ancestor)).is_ok_and(|metadata| !metadata.is_dir())
        })
}

/// The one ignore verdict doctor and the first-`check` note share. Existing
/// roots are judged by `ripr_artifact_ignore`. #9858: a root that does not
/// exist yet has nothing to probe, so a non-Cargo project would get no
/// guidance before its first write there; when the existing roots are covered
/// (or there are none), the would-be roots are probed pre-emptively. The
/// default `target/ripr` is not among them: it ignores itself on first write,
/// so only a relocated in-repository base can still be warned about early.
fn artifact_ignore_verdict(
    root: &Path,
    artifact_roots: &[PathBuf],
) -> output::doctor::DoctorArtifactIgnore {
    use output::doctor::DoctorArtifactIgnore;
    let existing = ripr_artifact_ignore(root, artifact_roots);
    if !matches!(
        existing,
        DoctorArtifactIgnore::NoArtifacts | DoctorArtifactIgnore::Ignored
    ) {
        return existing;
    }
    let missing: Vec<PathBuf> = artifact_roots
        .iter()
        .filter(|relative| !root.join(relative).is_dir())
        .cloned()
        .collect();
    match preemptive_artifact_ignore(root, &missing) {
        warning @ DoctorArtifactIgnore::Unignored { .. } => warning,
        DoctorArtifactIgnore::Ignored if existing == DoctorArtifactIgnore::NoArtifacts => {
            DoctorArtifactIgnore::Ignored
        }
        _ => existing,
    }
}

/// #11879: the same ignore verdict `ripr doctor` gives, for the first `ripr
/// check` in a project. A newcomer who runs `check` before `doctor` otherwise
/// meets `?? target/` in `git status` with no hint. Returns the warning only
/// when git positively reports the artifact root unignored; a covered root,
/// a missing repository or an unavailable git yield `None`. The probed roots
/// are the ones `doctor` probes: the default `target/ripr` plus a
/// `RIPR_CACHE_DIR` base relocated inside the repository.
///
/// #12432: when the artifact roots are not only unignored but ALREADY
/// tracked, the ignore line alone cannot cure the trap — adding it silences
/// this note while `git add -A` keeps refreshing committed files. The note
/// then also names the exact bound untrack command, and only when the
/// tracking probe positively reports `Tracked`: on a first run with nothing
/// committed the command would fail with "did not match any files", and a
/// wrong actionable repair signal is worse than a missed advisory.
pub(crate) fn first_check_artifact_ignore_note(root: &Path) -> Option<String> {
    use output::doctor::DoctorArtifactIgnore;
    let roots =
        analysis::ripr_artifact_roots(root, &analysis::seam_cache::cache_base_dir(root), None);
    match artifact_ignore_verdict(root, &roots) {
        DoctorArtifactIgnore::Unignored { warning } => Some(note_with_tracking_probe(
            warning,
            probe_artifact_tracking(root, &roots),
            root,
        )),
        _ => None,
    }
}

/// One clause on the unignored note when the tracked condition holds
/// (#12432). `Untracked` keeps the note byte-identical; `NotChecked` keeps
/// the entry advice without claiming a cure git could not establish.
fn note_with_tracking_probe(warning: String, probe: ArtifactTrackingProbe, root: &Path) -> String {
    match probe {
        ArtifactTrackingProbe::Tracked(tracked_roots) => format!(
            "{warning}\n\nThese files are already tracked by git, so adding the line alone \
             will not remove them; untrack them with: {}",
            analysis::untrack_artifacts_command(root, &tracked_roots),
        ),
        ArtifactTrackingProbe::Untracked | ArtifactTrackingProbe::NotChecked => warning,
    }
}

/// The typed evidence on whether git's index tracks files under ripr's
/// artifact roots (#8276, relocated bases #8751). An ignore rule never
/// untracks files committed earlier, so a repository can cover
/// `/target/ripr/` in `.gitignore` while `git add -A` keeps refreshing
/// tracked reports and `ripr check` keeps diffing them. Only a positive
/// non-empty `git ls-files --cached` answer warns; a missing repository, git
/// failure, deadline, or output over the cap reports `NotChecked` rather
/// than a fact doctor did not establish.
fn ripr_artifact_tracking(
    root: &Path,
    artifact_roots: &[PathBuf],
) -> output::doctor::DoctorArtifactTracking {
    use output::doctor::DoctorArtifactTracking;
    match probe_artifact_tracking(root, artifact_roots) {
        ArtifactTrackingProbe::NotChecked => DoctorArtifactTracking::NotChecked,
        ArtifactTrackingProbe::Untracked => DoctorArtifactTracking::Untracked,
        ArtifactTrackingProbe::Tracked(tracked_roots) => {
            let untrack = analysis::untrack_artifacts_command(root, &tracked_roots);
            DoctorArtifactTracking::Tracked {
                warning: format!(
                    "~ ripr artifacts under {} are tracked by git; `git add -A` keeps \
                     refreshing them and `ripr check` diffs them. Untrack them with: {untrack}",
                    artifact_roots_display(
                        &tracked_roots
                            .iter()
                            .map(|root| analysis::artifact_root_pathspec(root))
                            .collect::<Vec<_>>()
                    )
                ),
            }
        }
    }
}

/// What git's index establishes about files under ripr's artifact roots.
/// `Tracked` carries only the roots the index actually names, so the cure
/// built from them cannot fail with "did not match any files" (PR #8901
/// review, devin #4). Shared by doctor's tracking fact and the
/// first-`check` ignore note (#12432) so both surfaces answer from one
/// probe.
enum ArtifactTrackingProbe {
    Tracked(Vec<PathBuf>),
    Untracked,
    NotChecked,
}

fn probe_artifact_tracking(root: &Path, artifact_roots: &[PathBuf]) -> ArtifactTrackingProbe {
    use ArtifactTrackingProbe::*;
    // The index can name tracked files whose directory was deleted from the
    // worktree, so this probe does not depend on any artifact root existing.
    // Configured roots are literal paths, never git pathspec globs: a root
    // like `build/cache*` must not wildcard-match `build/cache1` (PR #8901
    // review, owner P1). The probe therefore passes the PLAIN root under
    // the global `--literal-pathspecs` switch, which disables all pathspec
    // magic for every following argument. The earlier escaped form
    // (`build/cache\*`) does not work: pathspec unescaping leaves a literal
    // star that ls-files matches against the literal directory name only
    // on some forms — verified against git 2.47, where neither
    // `git ls-files --cached -- 'build/cache\*'` nor
    // `git --literal-pathspecs ls-files --cached -- 'build/cache\*'`
    // matches an indexed `build/cache*/a.json`, while the plain root under
    // `--literal-pathspecs` matches both the literal-star directory and a
    // glob-free root such as `target/ripr` (PR #8901 review, coderabbit).
    let mut args: Vec<String> = vec![
        "--literal-pathspecs".into(),
        "ls-files".into(),
        "--cached".into(),
        "-z".into(),
        "--".into(),
    ];
    for relative in artifact_roots {
        args.push(analysis::artifact_root_pathspec(relative));
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let probe = match crate::git::run_git_output_with_deadline_and_limit(
        root,
        &refs,
        std::time::Duration::from_secs(5),
        1024 * 1024,
    ) {
        Ok(probe) => probe,
        Err(_) => return NotChecked,
    };
    if !probe.status.success() {
        return NotChecked;
    }
    if probe.stdout.is_empty() {
        return Untracked;
    }
    // Keep only the roots the index actually names: `git rm --cached`
    // rejects a pathspec with no indexed matches, so an untracked default
    // root in the list would make the printed remedy fail in the
    // relocated-only case (PR #8901 review, devin #4).
    let indexed = String::from_utf8_lossy(&probe.stdout);
    let mut tracked_roots: Vec<PathBuf> = artifact_roots
        .iter()
        .filter(|relative| {
            let pathspec = analysis::artifact_root_pathspec(relative);
            let prefix = format!("{pathspec}/");
            indexed
                .split('\0')
                .any(|path| path == pathspec || path.starts_with(prefix.as_str()))
        })
        .cloned()
        .collect();
    if tracked_roots.is_empty() {
        tracked_roots = artifact_roots.to_vec();
    }
    Tracked(tracked_roots)
}

/// How the warning names the artifact roots: `a and b` for two, comma
/// separation for more, the bare root for one (preserving the original
/// single-root wording the #7663 tests pin).
fn artifact_roots_display(roots: &[String]) -> String {
    match roots {
        [] => "the artifact roots".to_string(),
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        many => many.join(", "),
    }
}

// The untrack command doctor prints is the shared artifact-surface builder
// `analysis::untrack_artifacts_command` (#12432): doctor's tracking fact,
// the first-`check` ignore note, and the tracked-cache-base advisory spell
// one cure through one owner.

/// Why the default cache would refuse a write: a link checked in below
/// `target/ripr/cache` moves one of its folders out of the repository. Judges
/// every folder the probes below write in, the per-key folders of a sharded
/// store included, before they would write through that link. A cache the user
/// relocated is theirs to link.
fn default_cache_link_reason(root: &Path, relocated: bool) -> Option<String> {
    if relocated {
        return None;
    }
    analysis::seam_cache::production_entry_dirs(&root.join("target/ripr/cache"))
        .iter()
        .find_map(|(dir, makes_subdirs)| {
            let refused = |path: &Path| {
                crate::atomic_file::ensure_path_within_root(root, path, "cache folder").err()
            };
            refused(dir).or_else(|| {
                let key_dirs = makes_subdirs
                    .then(|| std::fs::read_dir(dir).ok())
                    .flatten()?;
                key_dirs
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.is_dir())
                    .find_map(|path| refused(&path))
            })
        })
}

/// Why a cache entry could not be created under `cache_dir`, or `None` when
/// one could. For every directory a production cache writes entries into,
/// probes the nearest existing ancestor with a short-lived
/// exclusive file, so doctor never creates the cache or any layer itself. A
/// regular file anywhere on one of those paths is reported by name.
fn cache_unwritable_reason(cache_dir: &Path) -> Option<String> {
    cache_unwritable_reason_with(cache_dir, &|path| std::fs::create_dir(path))
}

/// The directory-creation operation the cache probes perform. Production
/// passes `std::fs::create_dir`; tests inject a refusal so the reason and its
/// route are exercised on hosts whose ACL deny is not enforced (#9688).
type CreateDir<'a> = &'a dyn Fn(&Path) -> std::io::Result<()>;

fn cache_unwritable_reason_with(cache_dir: &Path, create_dir: CreateDir<'_>) -> Option<String> {
    // Only the entry directories matter: their nearest existing ancestor is
    // the base itself whenever the base is missing, blocked or still empty,
    // and a read-only base whose entry directories already exist and accept
    // writes does not stop caching.
    let mut probed: Vec<(PathBuf, bool)> = Vec::new();
    for (target, makes_subdirs) in &analysis::seam_cache::production_entry_dirs(cache_dir) {
        let probe_dir = match nearest_existing_dir(target) {
            Ok(Some(dir)) => dir,
            Ok(None) => continue,
            Err(reason) => return Some(reason),
        };
        // A missing entry directory is created by the producer first, and a
        // sharded cache creates generation subdirectories in it; an ACL
        // (Windows) can allow adding files but deny adding directories.
        let needs_dir = *makes_subdirs || probe_dir != *target;
        if probed
            .iter()
            .any(|(dir, dir_probed)| *dir == probe_dir && (*dir_probed || !needs_dir))
        {
            continue;
        }
        if let Some(reason) = probe_writable(&probe_dir) {
            return Some(reason);
        }
        if needs_dir && let Some(reason) = probe_creatable_dir_with(&probe_dir, create_dir) {
            return Some(reason);
        }
        // #6707: sharded publication creates a generation subdirectory
        // inside an existing per-key directory (`sharded_dir/<key>/g…`),
        // one level below the directory probed above. A key directory
        // that blocks subdirectory creation is otherwise unreported, so
        // probe creation inside every existing key directory too.
        if *makes_subdirs
            && probe_dir == *target
            && let Some(reason) = probe_existing_key_dirs(target, create_dir)
        {
            return Some(reason);
        }
        probed.push((probe_dir, needs_dir));
    }
    None
}

/// Probes the operations sharded publication performs inside each
/// existing immediate subdirectory (per-key directory) of a sharded
/// entry directory: writing a file directly there (the manifest, via
/// its same-directory temporary) and creating a generation
/// subdirectory (whose shard files it then writes). A key directory
/// can permit one and deny the other (a Windows ACL separates adding
/// files from adding subdirectories), so both are probed. The first
/// failure is the reason; unreadable listings stay silent because the
/// entry-directory probes above already passed.
fn probe_existing_key_dirs(sharded_dir: &Path, create_dir: CreateDir<'_>) -> Option<String> {
    let entries = std::fs::read_dir(sharded_dir).ok()?;
    for entry in entries.flatten() {
        let key_dir = entry.path();
        if !key_dir.is_dir() {
            continue;
        }
        if let Some(reason) = probe_writable(&key_dir) {
            return Some(reason);
        }
        if let Some(reason) = probe_creatable_dir_with(&key_dir, create_dir) {
            return Some(reason);
        }
    }
    None
}

/// Creates and removes a short-lived subdirectory, the operation a producer
/// needs before it can write under a missing entry directory.
#[cfg(test)]
fn probe_creatable_dir(probe_dir: &Path) -> Option<String> {
    probe_creatable_dir_with(probe_dir, &|path| std::fs::create_dir(path))
}

fn probe_creatable_dir_with(probe_dir: &Path, create_dir: CreateDir<'_>) -> Option<String> {
    let probe = probe_dir.join(probe_name("dir"));
    match create_dir(&probe) {
        Ok(()) => remove_probe_dir(&probe),
        Err(error) => Some(format!(
            "cannot create a directory in {}: {error}",
            probe_dir.display()
        )),
    }
}

/// Removes a probe directory; a removal failure is itself reported
/// (#6707) rather than silently leaving `.ripr-doctor-probe-*` residue.
fn remove_probe_dir(probe: &Path) -> Option<String> {
    match std::fs::remove_dir(probe) {
        Ok(()) => None,
        Err(error) => Some(format!(
            "cannot remove probe directory {}: {error}",
            probe.display()
        )),
    }
}

/// Removes a probe file; a removal failure is itself reported (#6707)
/// rather than silently leaving `.ripr-doctor-probe-*` residue.
fn remove_probe_file(probe: &Path) -> Option<String> {
    match std::fs::remove_file(probe) {
        Ok(()) => None,
        Err(error) => Some(format!(
            "cannot remove probe file {}: {error}",
            probe.display()
        )),
    }
}

/// The reason for a probe file whose payload write or sync failed. The
/// probe file is removed; when that removal also fails, the residue is
/// reported alongside the write failure (#6707) instead of being left
/// silently as a stranded `.ripr-doctor-probe-*` file.
fn failed_probe_write_reason(probe: &Path, probe_dir: &Path, error: &std::io::Error) -> String {
    let write_reason = format!("cannot write in {}: {error}", probe_dir.display());
    match remove_probe_file(probe) {
        None => write_reason,
        Some(removal_reason) => format!("{write_reason}; {removal_reason}"),
    }
}

fn probe_name(kind: &str) -> String {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    format!(".ripr-doctor-probe-{kind}-{}-{nonce}", std::process::id())
}

/// The nearest existing directory at or above `path`; an error naming the
/// component that blocks it (a file, a dangling symlink, an unreadable
/// entry). Only a missing component walks up to its parent.
fn nearest_existing_dir(path: &Path) -> Result<Option<PathBuf>, String> {
    let mut probe_dir = path;
    loop {
        match std::fs::metadata(probe_dir) {
            Ok(metadata) if metadata.is_dir() => return Ok(Some(probe_dir.to_path_buf())),
            Ok(_) => return Err(format!("{} is not a directory", probe_dir.display())),
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && std::fs::symlink_metadata(probe_dir).is_ok() =>
            {
                return Err(format!("{} is a dangling symlink", probe_dir.display()));
            }
            Err(error)
                if !matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Err(format!(
                    "cannot inspect {}: {error}; check permissions on that path, then rerun",
                    probe_dir.display()
                ));
            }
            Err(_) => match probe_dir.parent() {
                Some(parent) if parent.as_os_str().is_empty() => {
                    probe_dir = Path::new(".");
                }
                Some(parent) => probe_dir = parent,
                None => return Ok(None),
            },
        }
    }
}

/// Bytes the file probe writes so a volume with free inodes but no free
/// blocks fails the probe instead of passing it (#6707). One filesystem
/// block is enough to force an allocation; real cache entries are larger,
/// so this still understates a nearly-full volume by design.
const PROBE_WRITE_BYTES: usize = 4096;

/// Creates and removes one exclusive probe file in `dir`; the error when
/// that fails. The probe writes [`PROBE_WRITE_BYTES`] and syncs them, so
/// an out-of-blocks volume (ENOSPC) is reported even though a zero-byte
/// creation would have succeeded on its remaining inodes.
fn probe_writable(probe_dir: &Path) -> Option<String> {
    use std::io::Write as _;
    let probe = probe_dir.join(probe_name("file"));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(mut file) => {
            let written = file
                .write_all(&[0_u8; PROBE_WRITE_BYTES])
                .and_then(|()| file.sync_all());
            drop(file);
            if let Err(error) = written {
                return Some(failed_probe_write_reason(&probe, probe_dir, &error));
            }
            remove_probe_file(&probe)
        }
        Err(error) => Some(format!("cannot write in {}: {error}", probe_dir.display())),
    }
}

const GENERATED_WORKFLOW_PATH: &str = ".github/workflows/ripr.yml";

/// Largest generated workflow doctor reads. The template is a few KiB; a
/// bigger file is not one `ripr init` wrote.
const GENERATED_WORKFLOW_MAX_BYTES: u64 = 1024 * 1024;

/// Flags a `ripr init --ci github` workflow generated by another ripr
/// version (#4738). The 0.10-and-earlier template installed ripr unpinned,
/// so after a release CI ran the new binary against the old steps; later
/// templates pin the generating version. Advisory only: a stale template is
/// not a failed check. It recognizes the template's own install step (the
/// ripr-check action tag, or the older `cargo install ripr` line), not every
/// way a hand-written workflow could install ripr.
fn generated_workflow_advisory(root: &Path) -> Option<String> {
    let path = root.join(GENERATED_WORKFLOW_PATH);
    // A repository can commit this path as a symlink (to `/dev/zero`, say);
    // `ripr init` only ever writes a regular file, so read nothing else.
    if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
        return None;
    }
    let workflow =
        crate::bounded_input::read_to_string_with_limit(&path, GENERATED_WORKFLOW_MAX_BYTES)
            .ok()?;
    generated_workflow_line(root, &workflow, env!("CARGO_PKG_VERSION"))
}

/// The ripr-check action reference the generated workflow installs through
/// (#5409); its tag names the pinned release.
const GENERATED_INSTALL_ACTION: &str = "uses: EffortlessMetrics/ripr/.github/actions/ripr-check@v";

/// The action step's tag and `version` input, read from the lines after
/// its `uses:`; the input is `None` when the step passes none.
fn generated_install_action(workflow: &str) -> Option<(&str, Option<&str>)> {
    let mut lines = workflow.lines();
    let tag = lines.by_ref().find_map(|line| {
        let rest = line.trim().strip_prefix(GENERATED_INSTALL_ACTION)?;
        rest.split_whitespace().next()
    })?;
    let input = lines
        .take_while(|line| !line.trim_start().starts_with("- "))
        .find_map(|line| line.trim().strip_prefix("version:"))
        .and_then(|value| value.split_whitespace().next())
        .map(|value| value.trim_matches(|c| c == '\'' || c == '"'));
    Some((tag, input))
}

/// The version the generated workflow's install step pins: `Some(Some(v))`
/// for a pin, `Some(None)` for the unpinned 0.10-and-earlier `cargo install`,
/// `None` when no generated install step is recognized. For the action
/// route the `version` input is the release CI installs, so it wins over
/// the tag (#5409); `generated_workflow_line` flags the two disagreeing.
fn generated_workflow_pin(workflow: &str) -> Option<Option<&str>> {
    if let Some((tag, input)) = generated_install_action(workflow) {
        return Some(Some(input.unwrap_or(tag)));
    }
    let install = workflow.lines().find_map(|line| {
        let command = line.trim().trim_start_matches("run:").trim();
        let rest = command.strip_prefix("cargo install ripr")?;
        (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some(rest)
    })?;
    let words: Vec<&str> = install.split_whitespace().collect();
    Some(
        words
            .windows(2)
            .find(|pair| pair[0] == "--version")
            .map(|pair| pair[1])
            .or_else(|| {
                words
                    .iter()
                    .find_map(|word| word.strip_prefix("--version="))
            }),
    )
}

fn generated_workflow_line(root: &Path, workflow: &str, current_version: &str) -> Option<String> {
    let pinned = generated_workflow_pin(workflow)?;
    let refresh =
        super::init::workflow_refresh_guidance(root, crate::cli::commands_options::InitCi::Github);
    if let Some((tag, Some(input))) = generated_install_action(workflow)
        && tag != input
    {
        return Some(format!(
            "{GENERATED_WORKFLOW_PATH} runs the ripr-check action from v{tag} but installs ripr {input}; the action and the release it installs should match; {refresh}"
        ));
    }
    match pinned {
        None => Some(format!(
            "{GENERATED_WORKFLOW_PATH} installs ripr without a version (the ripr 0.10-and-earlier template), so CI runs whatever release is newest against these steps; {refresh}"
        )),
        Some(version) if version.trim_start_matches('=') != current_version => {
            let pinned = version.trim_start_matches('=');
            // #5208: an unreleased ripr intentionally pins the latest
            // release instead of itself. Refreshing would rewrite the
            // identical pin, so name the fallback and its real repair
            // (upgrade ripr first) instead of prescribing the loop.
            if pinned == super::init_workflow::workflow_install_version(current_version) {
                Some(format!(
                    "{GENERATED_WORKFLOW_PATH} installs ripr {pinned}, the latest-release fallback pin for this unreleased ripr {current_version} (refreshing now would rewrite the same pin); upgrade ripr to a release, then {refresh}"
                ))
            } else {
                Some(format!(
                    "{GENERATED_WORKFLOW_PATH} installs ripr {version}, but this is ripr {current_version}; {refresh}"
                ))
            }
        }
        Some(_) => None,
    }
}

/// Largest `.mcp.json` doctor reads; a real one is a few hundred bytes.
const MCP_CONFIG_MAX_BYTES: u64 = 1024 * 1024;

/// What doctor found in a root's `.mcp.json` (#10347): whether it wires up
/// `ripr mcp --stdio` the way `ripr init --mcp` writes it. Advisory only.
struct McpConfigVerdict {
    ok: bool,
    text: String,
}

/// Record configuration and local executable lookup separately. A matching
/// command line says nothing about whether the MCP server has started.
fn record_mcp_checks(
    root: &Path,
    binary: &output::doctor_binary::DoctorBinaryIdentity,
    report: &mut output::doctor::DoctorReport,
) {
    let Some(verdict) = mcp_config_verdict(root) else {
        return;
    };
    report.add_mcp_config_check(verdict.ok, verdict.text);
    if !verdict.ok {
        return;
    }
    if binary.path_ripr.is_some() {
        report.add_check(
            "mcp_stdio_executable",
            output::doctor::DoctorStatus::Pass,
            Some("MCP stdio: found `ripr` on this shell's PATH".to_string()),
        );
    } else {
        let warning = binary.compact_path_advisory()
            .filter(|_| binary.missing_path_dependents.iter().any(|file| file == ".mcp.json"))
            .unwrap_or(".mcp.json specifies `ripr`, which is missing from this shell's PATH; add the directory containing the intended executable to PATH");
        report.add_advisory_check("mcp_stdio_executable", warning.to_string());
    }
}

/// Judges `<root>/.mcp.json`; `None` when the file is absent (or not a regular
/// file), because a project without MCP config has nothing to verify.
fn mcp_config_verdict(root: &Path) -> Option<McpConfigVerdict> {
    let path = root.join(".mcp.json");
    if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
        return None;
    }
    let verdict = match crate::bounded_input::read_to_string_with_limit(&path, MCP_CONFIG_MAX_BYTES)
    {
        Err(error) => Err((
            format!(".mcp.json could not be read ({error})"),
            MCP_REPAIR_FIX_FILE,
        )),
        Ok(text) => mcp_config_problem(&text),
    };
    Some(match verdict {
        Ok(()) => McpConfigVerdict {
            ok: true,
            text: ".mcp.json: `ripr` server entry specifies `ripr mcp --stdio`".to_string(),
        },
        Err((problem, repair)) => McpConfigVerdict {
            ok: false,
            text: format!(".mcp.json: {problem}; {repair}"),
        },
    })
}

/// Repair advice per failure category: `ripr init --mcp` refuses to touch a
/// file that is not a JSON object with an object `mcpServers`, so those need a
/// manual fix first.
const MCP_REPAIR_FIX_FILE: &str = "fix or remove the file, then run `ripr init --mcp`";
const MCP_REPAIR_INIT: &str = "run `ripr init --mcp`";
const MCP_REPAIR_FORCE: &str = "run `ripr init --mcp --force` to replace the customized entry";

/// `Ok` when the document has a `ripr` server whose command is `ripr` with
/// args exactly `mcp --stdio` (the entry `ripr init --mcp` writes; `ripr mcp`
/// rejects any other leading argument). `Err` carries the problem and repair.
fn mcp_config_problem(text: &str) -> Result<(), (String, &'static str)> {
    let document: serde_json::Value = serde_json::from_str(text).map_err(|error| {
        (
            format!("is not valid JSON ({})", display_text(&error.to_string())),
            MCP_REPAIR_FIX_FILE,
        )
    })?;
    if !document.is_object() {
        return Err(("is not a JSON object".to_string(), MCP_REPAIR_FIX_FILE));
    }
    // `ripr init --mcp` adds a missing `mcpServers` key but refuses one that
    // is not an object.
    let Some(servers) = document.get("mcpServers") else {
        return Err(("has no `mcpServers` object".to_string(), MCP_REPAIR_INIT));
    };
    let servers = servers.as_object().ok_or_else(|| {
        (
            "has an `mcpServers` that is not an object".to_string(),
            MCP_REPAIR_FIX_FILE,
        )
    })?;
    let entry = servers
        .get("ripr")
        .ok_or_else(|| ("has no `ripr` server entry".to_string(), MCP_REPAIR_INIT))?;
    let command = entry.get("command").and_then(serde_json::Value::as_str);
    let args = entry.get("args").and_then(serde_json::Value::as_array);
    let exact = args.is_some_and(|args| {
        args.len() == 2 && args[0].as_str() == Some("mcp") && args[1].as_str() == Some("--stdio")
    });
    if command == Some("ripr") && exact {
        if !output::doctor_binary::mcp_entry_uses_stdio(entry) {
            return Err((
                "`ripr` server entry specifies a URL or a transport other than stdio".to_string(),
                MCP_REPAIR_FORCE,
            ));
        }
        return Ok(());
    }
    let shown = args
        .map(|args| {
            args.iter()
                .map(|arg| arg.as_str().map_or_else(|| arg.to_string(), str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Err((
        format!(
            "`ripr` server entry runs `{}`, not `ripr mcp --stdio`",
            display_text(
                &std::iter::once(command.unwrap_or("<no command>").to_string())
                    .chain(shown)
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        ),
        MCP_REPAIR_FORCE,
    ))
}

/// Workspace-relative Cargo config paths Cargo reads `[env]` from, in Cargo's
/// own precedence order: the extensionless name wins when both exist ("If
/// both files exist, Cargo will use the file without the extension", Cargo
/// reference), so the first existing regular file here is the config a build
/// against this root uses.
const CARGO_CONFIG_PATHS: [&str; 2] = [".cargo/config", ".cargo/config.toml"];

/// The variables MSVC `link.exe` and other native linkers take their temp
/// directory from.
const LINKER_TEMP_VARS: [&str; 3] = ["TEMP", "TMP", "TMPDIR"];

/// Largest Cargo config doctor reads. A real config is a few hundred bytes;
/// a bigger file is not a config this preflight can vouch for.
const CARGO_CONFIG_MAX_BYTES: u64 = 1024 * 1024;

/// The `[env]` linker-temp redirect a workspace's Cargo config declares: the
/// variables it touches, the distinct workspace-relative directories it
/// targets, and whether every entry is `force = true`.
#[derive(Debug, Eq, PartialEq)]
struct LinkerTempRedirect {
    vars: Vec<&'static str>,
    dirs: Vec<String>,
    tmp_dir: Option<String>,
    all_forced: bool,
}

/// Whether an `[env]` entry's `relative = true` value stays inside the
/// workspace. Cargo joins such a value to the config's parent directory, but
/// an absolute value replaces it (on Windows a root-only `/x` does too) and
/// a `..` component escapes it — those are not workspace-relative
/// directories, so the preflight must not label or probe them as ones it
/// owns.
fn is_workspace_relative_value(dir: &str) -> bool {
    let path = Path::new(dir);
    !path.is_absolute()
        && !path.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
}

/// Parse the `[env]` linker-temp redirect out of a Cargo config's text. Only
/// table entries with `relative = true` whose value stays inside the
/// workspace redirect into a workspace directory; plain string values,
/// absolute or parent-escaping entries and other variables do not, so they
/// are not reported — an over-broad match would warn on workspaces the
/// failure cannot hit, and a missing directory is only a defect while it is
/// the linker's temp directory.
/// Whether an inherited temp path names the configured workspace directory.
///
/// This preflight describes the local workspace compiler, which Cargo runs
/// at the workspace root wherever doctor itself was invoked, so a relative
/// inherited path resolves from `root`; an absolute one keeps its own base.
/// The configured directory is usually absent when this matters, so the
/// comparison resolves each containing directory on disk and compares the
/// final names. That follows `child/../target` and a link into the
/// workspace. A spelling whose containing directory cannot be resolved
/// selects nothing here.
fn selects_workspace_directory(root: &Path, inherited: &Path, dir: &str) -> bool {
    fn located(path: &Path) -> Option<PathBuf> {
        if let Ok(resolved) = std::fs::canonicalize(path) {
            return Some(resolved);
        }
        let name = path.file_name()?;
        Some(std::fs::canonicalize(path.parent()?).ok()?.join(name))
    }
    if inherited.as_os_str().is_empty() {
        return false;
    }
    match (located(&root.join(inherited)), located(&root.join(dir))) {
        (Some(selected), Some(configured)) => selected == configured,
        _ => false,
    }
}

#[cfg(test)]
fn linker_temp_redirect(config_text: &str) -> Option<LinkerTempRedirect> {
    linker_temp_redirect_with_env(config_text, Path::new("."), |_| None)
}

fn linker_temp_redirect_with_env(
    config_text: &str,
    root: &Path,
    environment_value: impl Fn(&str) -> Option<PathBuf>,
) -> Option<LinkerTempRedirect> {
    let config = toml::from_str::<toml::Value>(config_text).ok()?;
    let env = config.get("env")?.as_table()?;
    let mut redirect = LinkerTempRedirect {
        vars: Vec::new(),
        dirs: Vec::new(),
        tmp_dir: None,
        all_forced: true,
    };
    for var in LINKER_TEMP_VARS {
        let Some(entry) = env.get(var) else {
            continue;
        };
        let forced = entry
            .get("force")
            .and_then(|force| force.as_bool())
            .unwrap_or(false);
        if !entry
            .get("relative")
            .and_then(|relative| relative.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let Some(dir) = entry.get("value").and_then(|value| value.as_str()) else {
            continue;
        };
        if !is_workspace_relative_value(dir) {
            continue;
        }
        // A caller-supplied value may select this same missing path (including
        // a fallback populated by a parent Cargo process). Only a different
        // path makes the workspace-relative default irrelevant. An empty
        // supplied value is invalid, but does not select this fallback.
        if !forced
            && environment_value(var)
                .is_some_and(|path| !selects_workspace_directory(root, &path, dir))
        {
            continue;
        }
        if !redirect.vars.contains(&var) {
            redirect.vars.push(var);
        }
        if !redirect.dirs.iter().any(|known| known == dir) {
            redirect.dirs.push(dir.to_string());
        }
        if var == "TMP" {
            redirect.tmp_dir = Some(dir.to_string());
        }
        if !forced {
            redirect.all_forced = false;
        }
    }
    (!redirect.vars.is_empty()).then_some(redirect)
}

/// Read the workspace's own Cargo config, in Cargo's precedence order (the
/// extensionless `.cargo/config` wins when both names exist). Returns the
/// relative path for evidence and the text. A repository can commit these
/// paths as a symlink (to `/dev/zero`, say); read nothing but a regular
/// file, and an unreadable or oversized config stays silent — the preflight
/// never fires on evidence it could not read.
fn read_workspace_cargo_config(root: &Path) -> Option<(&'static str, String)> {
    for relative in CARGO_CONFIG_PATHS {
        let path = root.join(relative);
        if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        return crate::bounded_input::read_to_string_with_limit(&path, CARGO_CONFIG_MAX_BYTES)
            .ok()
            .map(|text| (relative, text));
    }
    None
}

/// Preflight for the workspace-relative linker-temp redirect (#5280).
///
/// A workspace can redirect `TEMP`/`TMP`/`TMPDIR` to a local directory even
/// while Cargo outputs go to an external target. When that effective temp
/// directory is absent, MSVC can fail with LNK1104. A caller's different temp
/// path overrides non-forced defaults; forced entries still select the default.
/// This only diagnoses the selected workspace-relative path, not the health
/// of an external temp directory or the build volume's available capacity.
fn linker_temp_redirect_advisory(root: &Path) -> Option<String> {
    linker_temp_redirect_advisory_with_env(root, |name| std::env::var_os(name).map(PathBuf::from))
}

fn linker_temp_redirect_advisory_with_env(
    root: &Path,
    environment_value: impl Fn(&str) -> Option<PathBuf>,
) -> Option<String> {
    let (relative_path, config_text) = read_workspace_cargo_config(root)?;
    let redirect = linker_temp_redirect_with_env(&config_text, root, environment_value)?;
    let absent: Vec<&str> = redirect
        .dirs
        .iter()
        .map(|dir| dir.as_str())
        .filter(|dir| !root.join(dir).is_dir())
        .collect();
    if absent.is_empty() {
        return None;
    }
    // Grammar and repair follow the count. The repair names the workspace-
    // rooted path, not a bare relative name, so running it from a different
    // working directory than the selected root still creates the directory
    // cargo will actually use; it is quoted through the shared shell-arg
    // owner so a root containing spaces survives as one argument, and the
    // plural repair names every absent directory.
    let repair_paths = absent
        .iter()
        .map(|dir| {
            crate::agent::loop_commands::shell_arg(&output::path::human_path(&root.join(dir)))
        })
        .collect::<Vec<_>>()
        .join(" ");
    let (dirs_phrase, existence, persistence, repair) = if absent.len() == 1 {
        (
            format!("{}/", absent[0]),
            "does not exist",
            "it exists",
            format!("Create it before building from source (for example `mkdir {repair_paths}`)"),
        )
    } else {
        let dirs_list = absent
            .iter()
            .map(|dir| format!("{dir}/"))
            .collect::<Vec<_>>()
            .join(", ");
        (
            dirs_list,
            "do not exist",
            "they exist",
            format!("Create each before building from source (for example `mkdir {repair_paths}`)"),
        )
    };
    let variables = redirect.vars.join("/");
    let override_note = if redirect.all_forced {
        format!("exported {variables} cannot override these entries (force = true)")
    } else {
        format!("exported {variables} values override entries without force = true")
    };
    let linker_note = redirect
        .tmp_dir
        .as_deref()
        .filter(|dir| absent.contains(dir))
        .map(|dir| {
            format!(
                " MSVC linking can fail with LNK1104 naming {}/lnk*.tmp when TMP selects this missing directory.",
                output::path::human_path(&root.join(dir))
            )
        })
        .unwrap_or_default();
    Some(format!(
        "{relative_path} redirects linker temp variables ({}) into workspace-relative \
         {dirs_phrase}, which {existence}; processes using these temp paths can fail \
         until {persistence}, even with an isolated CARGO_TARGET_DIR.{linker_note} {repair}; \
         {override_note}",
        redirect.vars.join(", "),
    ))
}

/// Recursively sum file sizes under `dir`. Returns 0 when the directory
/// does not exist or cannot be read — cache absence is not a problem.
#[cfg(all(test, unix))]
fn dir_size_bytes(dir: &Path) -> u64 {
    dir_size_bytes_bounded(dir, usize::MAX).0
}

/// [`dir_size_bytes`] with a visited-entry budget; the second value reports
/// whether the walk stopped at the budget, so the total is a lower bound.
/// Measuring the cache is the one place doctor walks the tree it reports
/// on, so the size itself stays bounded too (#16387).
fn dir_size_bytes_bounded(dir: &Path, max_entries: usize) -> (u64, bool) {
    fn visit(dir: &Path, visited: &mut usize, max_entries: usize, partial: &mut bool) -> u64 {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(_) => return 0,
        };
        let mut total: u64 = 0;
        for entry in entries.flatten() {
            if *partial {
                return total;
            }
            if cancellation::checkpoint().is_err() {
                return total;
            }
            *visited += 1;
            if *visited > max_entries {
                *partial = true;
                return total;
            }
            if is_walkable_dir(&entry) {
                total = total.saturating_add(visit(&entry.path(), visited, max_entries, partial));
            } else if let Ok(meta) = entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
        total
    }
    let mut visited = 0usize;
    let mut partial = false;
    let total = visit(dir, &mut visited, max_entries, &mut partial);
    (total, partial)
}

/// Format a byte count in human-readable form (B, KB, MB, GB).
fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1_024;
    const MB: u64 = 1_024 * KB;
    const GB: u64 = 1_024 * MB;
    // A value just under a unit boundary must not round up to "1024.00" of
    // the smaller unit: compare the two-decimal rounding, not the raw count.
    let rounds_to_next = |value: u64, unit: u64| value as f64 / unit as f64 >= 1_023.995;
    if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB && !rounds_to_next(bytes, MB) {
        format!("{:.2} MB", bytes as f64 / MB as f64)
    } else if bytes >= MB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= KB && !rounds_to_next(bytes, KB) {
        format!("{:.2} KB", bytes as f64 / KB as f64)
    } else if bytes >= KB {
        format!("{:.2} MB", bytes as f64 / MB as f64)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
#[path = "doctor_tests.rs"]
mod tests;
