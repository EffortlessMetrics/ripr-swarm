#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;
use crate::analysis::cancellation::{self, AnalysisAbortKind, AnalysisCancellationToken};
use crate::app::check::check_with_progress;
use crate::app::{CheckInput, Mode, OutputFormat};
use crate::config::RiprConfig;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct ProgressRecorder {
    events: Arc<Mutex<Vec<AnalysisProgressEvent>>>,
    deferred_cli_handoff: Arc<Mutex<Option<(u64, AnalysisProgressScope)>>>,
}

impl ProgressRecorder {
    fn new() -> Self {
        Self {
            events: Arc::new(Mutex::new(Vec::new())),
            deferred_cli_handoff: Arc::new(Mutex::new(None)),
        }
    }

    fn events(&self) -> Vec<AnalysisProgressEvent> {
        match self.events.lock() {
            Ok(events) => events.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    fn deferred_cli_handoff(&self) -> Option<(u64, AnalysisProgressScope)> {
        match self.deferred_cli_handoff.lock() {
            Ok(slot) => *slot,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }
}

impl AnalysisProgressSink for ProgressRecorder {
    fn note_app_pipeline_finished_for_deferred_cli(
        &self,
        app_finished_ms: u64,
        scope: AnalysisProgressScope,
    ) {
        match self.deferred_cli_handoff.lock() {
            Ok(mut slot) => *slot = Some((app_finished_ms, scope)),
            Err(poisoned) => *poisoned.into_inner() = Some((app_finished_ms, scope)),
        }
    }

    fn emit(&self, event: AnalysisProgressEvent) {
        match self.events.lock() {
            Ok(mut events) => events.push(event),
            Err(poisoned) => poisoned.into_inner().push(event),
        }
    }

    fn unit_emitter(&self) -> Option<Arc<dyn Fn(u64, u64) + Send + Sync>> {
        let events = Arc::clone(&self.events);
        Some(Arc::new(move |completed, total| match events.lock() {
            Ok(mut events) => events.push(AnalysisProgressEvent {
                stage: AnalysisProgressStage::Analyzing,
                scope: AnalysisProgressScope::Repo,
                completed_units: Some(completed),
                total_units: Some(total),
                elapsed_ms: 0,
            }),
            Err(poisoned) => poisoned.into_inner().push(AnalysisProgressEvent {
                stage: AnalysisProgressStage::Analyzing,
                scope: AnalysisProgressScope::Repo,
                completed_units: Some(completed),
                total_units: Some(total),
                elapsed_ms: 0,
            }),
        }))
    }
}

fn sample_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/sample")
}

fn sample_diff_input() -> CheckInput {
    let root = sample_root();
    CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("example.diff")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    }
}

fn stages(events: &[AnalysisProgressEvent]) -> Vec<AnalysisProgressStage> {
    events.iter().map(|event| event.stage).collect()
}

fn terminal_count(events: &[AnalysisProgressEvent]) -> usize {
    events.iter().filter(|event| event.is_terminal()).count()
}

fn require_check_failure<T>(result: Result<T, String>, why: &str) -> Result<(), String> {
    match result {
        Err(_) => Ok(()),
        Ok(_) => Err(why.to_string()),
    }
}

fn assert_honest_events(
    events: &[AnalysisProgressEvent],
    scope: AnalysisProgressScope,
    secret: &str,
    expected_terminal_stages: usize,
) {
    assert!(
        !events.is_empty(),
        "producer must emit at least one progress boundary"
    );
    assert!(
        events
            .windows(2)
            .all(|pair| pair[0].elapsed_ms <= pair[1].elapsed_ms),
        "elapsed_ms must be monotonic"
    );
    for event in events {
        assert_eq!(event.scope, scope);
        assert_eq!(event.completed_units, None);
        assert_eq!(event.total_units, None);
        let rendered = format!("{event:?}");
        assert!(
            !rendered.contains(secret),
            "progress event leaked private text `{secret}`: {rendered}"
        );
    }
    assert_eq!(terminal_count(events), expected_terminal_stages);
}

#[test]
fn check_progress_reports_real_boundaries_without_invented_totals() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let input = sample_diff_input();
    let secret = input.root.display().to_string();
    let output = check_with_progress(
        input,
        &RiprConfig::default(),
        AnalysisProgressScope::Diff,
        Some(&recorder),
    )?;
    assert!(
        !output.findings.is_empty(),
        "sample diff must execute analysis"
    );
    let events = recorder.events();
    assert_eq!(
        stages(&events),
        [
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::PreparingWorkspace,
            AnalysisProgressStage::Analyzing,
            AnalysisProgressStage::BuildingOutput,
            AnalysisProgressStage::Completed,
        ]
    );
    assert_honest_events(&events, AnalysisProgressScope::Diff, &secret, 1);
    Ok(())
}

#[test]
fn progress_sink_cannot_change_analysis_identity() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let input = sample_diff_input();
    let quiet = crate::app::check_workspace_with_config(input.clone(), &RiprConfig::default())?;
    let observed = check_with_progress(
        input,
        &RiprConfig::default(),
        AnalysisProgressScope::Diff,
        Some(&recorder),
    )?;
    assert_eq!(observed.findings, quiet.findings);
    assert_eq!(observed.summary, quiet.summary);
    assert_eq!(observed.schema_version, quiet.schema_version);
    assert!(
        !recorder.events().is_empty(),
        "observed run must actually emit progress"
    );
    Ok(())
}

#[test]
fn missing_diff_fails_after_loading_input_without_false_completion() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let mut input = sample_diff_input();
    let secret = input.root.display().to_string();
    input.diff_file = Some(input.root.join("absent-progress-input.diff"));
    require_check_failure(
        check_with_progress(
            input,
            &RiprConfig::default(),
            AnalysisProgressScope::Diff,
            Some(&recorder),
        ),
        "missing diff must fail the check",
    )?;
    let events = recorder.events();
    assert_eq!(events[0].stage, AnalysisProgressStage::LoadingInput);
    assert_eq!(
        events.last().map(|event| event.stage),
        Some(AnalysisProgressStage::Failed)
    );
    assert!(!stages(&events).contains(&AnalysisProgressStage::Completed));
    assert!(!stages(&events).contains(&AnalysisProgressStage::BuildingOutput));
    assert_honest_events(&events, AnalysisProgressScope::Diff, &secret, 1);
    Ok(())
}

#[test]
fn suppression_policy_failure_after_analysis_is_failed_not_completed() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let mut input = sample_diff_input();
    input.suppression_policy = Some(input.root.join("absent-progress-suppression.toml"));
    require_check_failure(
        check_with_progress(
            input,
            &RiprConfig::default(),
            AnalysisProgressScope::Diff,
            Some(&recorder),
        ),
        "absent suppression policy must fail the check",
    )?;
    let events = recorder.events();
    assert_eq!(
        stages(&events),
        [
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::PreparingWorkspace,
            AnalysisProgressStage::Analyzing,
            AnalysisProgressStage::BuildingOutput,
            AnalysisProgressStage::Failed,
        ]
    );
    assert_eq!(terminal_count(&events), 1);
    Ok(())
}

#[test]
fn git_candidate_bind_failure_never_claims_analysis_or_completion() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let temp = std::env::temp_dir().join("ripr-2608-progress-not-a-repo");
    std::fs::create_dir_all(&temp).map_err(|error| error.to_string())?;
    let tree = crate::domain::GitObjectId::parse(
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    )
    .map_err(|error| error.to_string())?;
    let subject = crate::domain::GitCandidateSubject::new(
        &temp,
        crate::domain::GitCandidateBase::EmptyTree,
        tree,
    );
    let mut input = sample_diff_input();
    input.root = temp;
    input.diff_file = None;
    input.base = None;
    input.git_candidate = Some(subject);
    require_check_failure(
        check_with_progress(
            input,
            &RiprConfig::default(),
            AnalysisProgressScope::Diff,
            Some(&recorder),
        ),
        "unbound git candidate must fail the check",
    )?;
    let events = recorder.events();
    assert_eq!(events[0].stage, AnalysisProgressStage::LoadingInput);
    assert!(!stages(&events).contains(&AnalysisProgressStage::Analyzing));
    assert_eq!(
        events.last().map(|event| event.stage),
        Some(AnalysisProgressStage::Failed)
    );
    assert!(!stages(&events).contains(&AnalysisProgressStage::BuildingOutput));
    assert!(!stages(&events).contains(&AnalysisProgressStage::Completed));
    assert_eq!(terminal_count(&events), 1);
    Ok(())
}

#[test]
fn worktree_scope_survives_an_early_failure() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let mut input = sample_diff_input();
    input.diff_file = None;
    input.root = std::env::temp_dir().join("ripr-2608-progress-worktree-missing");
    require_check_failure(
        check_with_progress(
            input,
            &RiprConfig::default(),
            AnalysisProgressScope::Worktree,
            Some(&recorder),
        ),
        "missing worktree root must fail the check",
    )?;
    let events = recorder.events();
    assert!(
        events
            .iter()
            .all(|event| event.scope == AnalysisProgressScope::Worktree)
    );
    assert_eq!(
        events.last().map(|event| event.stage),
        Some(AnalysisProgressStage::Failed)
    );
    assert!(!stages(&events).contains(&AnalysisProgressStage::Completed));
    Ok(())
}

#[test]
fn repo_scope_uses_the_same_producer_boundaries() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let input = CheckInput {
        root: sample_root(),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        ..CheckInput::default()
    };
    let output = check_with_progress(
        input,
        &RiprConfig::default(),
        AnalysisProgressScope::Repo,
        Some(&recorder),
    )?;
    assert!(
        !output.findings.is_empty(),
        "sample repo check must execute analysis"
    );
    let events = recorder.events();
    assert_eq!(
        stages(&events),
        [
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::PreparingWorkspace,
            AnalysisProgressStage::Analyzing,
            AnalysisProgressStage::BuildingOutput,
            AnalysisProgressStage::Completed,
        ]
    );
    assert_honest_events(
        &events,
        AnalysisProgressScope::Repo,
        &sample_root().display().to_string(),
        1,
    );
    Ok(())
}

#[test]
fn cancelled_token_through_check_emits_cancelled_not_completed() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let token = AnalysisCancellationToken::new();
    assert!(token.cancel(AnalysisAbortKind::Cancelled));
    let result = cancellation::with_token(&token, || {
        check_with_progress(
            sample_diff_input(),
            &RiprConfig::default(),
            AnalysisProgressScope::Diff,
            Some(&recorder),
        )
    });
    require_check_failure(result, "cancelled token must fail the check")?;
    let events = recorder.events();
    assert_eq!(
        events.last().map(|event| event.stage),
        Some(AnalysisProgressStage::Cancelled)
    );
    assert!(!stages(&events).contains(&AnalysisProgressStage::Completed));
    assert_eq!(terminal_count(&events), 1);
    Ok(())
}

#[test]
fn deadline_abort_is_cancelled_not_completed() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let token = AnalysisCancellationToken::new();
    assert!(token.cancel(AnalysisAbortKind::DeadlineExceeded));
    let result = cancellation::with_token(&token, || {
        check_with_progress(
            sample_diff_input(),
            &RiprConfig::default(),
            AnalysisProgressScope::Diff,
            Some(&recorder),
        )
    });
    require_check_failure(result, "deadline abort must fail the check")?;
    let events = recorder.events();
    assert_eq!(
        events.last().map(|event| event.stage),
        Some(AnalysisProgressStage::Cancelled)
    );
    assert!(!stages(&events).contains(&AnalysisProgressStage::Completed));
    Ok(())
}

#[test]
fn drop_does_not_invent_a_deadline_by_calling_checkpoint() {
    let recorder = ProgressRecorder::new();
    let started = Instant::now();
    let token = AnalysisCancellationToken::with_budget(
        started,
        Duration::ZERO,
        std::sync::Arc::new(Instant::now),
    );
    cancellation::with_token(&token, || {
        let mut progress = ProgressRun::new(Some(&recorder), AnalysisProgressScope::Diff);
        progress.emit(AnalysisProgressStage::LoadingInput);
    });
    let events = recorder.events();
    assert_eq!(
        stages(&events),
        [
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::Failed,
        ]
    );
    assert!(token.abort_kind().is_none());
}

#[test]
fn missing_diff_file_flags_user_fixable_failure_before_failed_terminal() -> Result<(), String> {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct Flagging {
        flagged: AtomicBool,
        flagged_at_failed: AtomicBool,
    }
    impl AnalysisProgressSink for Flagging {
        fn emit(&self, event: AnalysisProgressEvent) {
            if event.stage == AnalysisProgressStage::Failed {
                self.flagged_at_failed
                    .store(self.flagged.load(Ordering::SeqCst), Ordering::SeqCst);
            }
        }
        fn user_fixable_failure(&self) {
            self.flagged.store(true, Ordering::SeqCst);
        }
    }
    let sink = Flagging {
        flagged: AtomicBool::new(false),
        flagged_at_failed: AtomicBool::new(false),
    };
    let mut input = sample_diff_input();
    input.diff_file = Some(PathBuf::from("/nonexistent-ripr-9922/missing.diff"));
    let result = check_with_progress(
        input,
        &RiprConfig::default(),
        AnalysisProgressScope::Diff,
        Some(&sink),
    );
    assert!(result.is_err(), "a missing diff file must fail the check");
    assert!(sink.flagged_at_failed.load(Ordering::SeqCst));
    Ok(())
}

#[test]
fn complete_then_drop_emits_one_completed_terminal() {
    let recorder = ProgressRecorder::new();
    {
        let mut progress = ProgressRun::new(Some(&recorder), AnalysisProgressScope::Diff);
        progress.emit(AnalysisProgressStage::LoadingInput);
        progress.complete();
        progress.emit(AnalysisProgressStage::Analyzing);
        progress.complete();
    }
    let events = recorder.events();
    assert_eq!(
        stages(&events),
        [
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::Completed,
        ]
    );
    assert_eq!(terminal_count(&events), 1);
}

#[test]
fn progress_sink_panic_cannot_change_analysis_result() -> Result<(), String> {
    struct BrokenSink;
    impl AnalysisProgressSink for BrokenSink {
        fn emit(&self, _: AnalysisProgressEvent) {
            let slots = [0u8];
            let out_of_bounds = std::env::args_os().count() + 1;
            let _tombstone = slots[out_of_bounds];
        }
    }
    let input = sample_diff_input();
    let baseline = crate::app::check_workspace_with_config(input.clone(), &RiprConfig::default())?;
    let observed = check_with_progress(
        input,
        &RiprConfig::default(),
        AnalysisProgressScope::Diff,
        Some(&BrokenSink),
    )?;
    assert_eq!(observed.findings, baseline.findings);
    assert_eq!(observed.summary, baseline.summary);
    Ok(())
}

#[test]
fn no_sink_path_stays_available() -> Result<(), String> {
    let output = check_with_progress(
        sample_diff_input(),
        &RiprConfig::default(),
        AnalysisProgressScope::Diff,
        None,
    )?;
    assert!(
        !output.findings.is_empty(),
        "optional sink must not be required for analysis"
    );
    Ok(())
}

#[test]
fn repo_inventory_with_progress_reports_the_diff_stage_shape_at_repo_scope() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let assembled =
        repo_inventory_with_progress(Some(&recorder), || Ok(41usize), |value| Ok(value + 1))?;
    assert_eq!(assembled, 42);
    let events = recorder.events();
    assert_eq!(
        stages(&events),
        [
            AnalysisProgressStage::LoadingInput,
            AnalysisProgressStage::Analyzing,
            AnalysisProgressStage::BuildingOutput,
        ],
        "in-app repo inventory stops before completed; the CLI owns the terminal stage"
    );
    assert!(
        !stages(&events).contains(&AnalysisProgressStage::Completed),
        "completed must not be emitted on the recorder sink: {events:?}"
    );
    let Some((_, scope)) = recorder.deferred_cli_handoff() else {
        return Err("repo inventory must hand terminal completion to the outer owner".to_string());
    };
    assert_eq!(scope, AnalysisProgressScope::Repo);
    assert_honest_events(&events, AnalysisProgressScope::Repo, "private-root-text", 0);
    Ok(())
}

#[test]
fn repo_inventory_with_progress_forwards_honest_seam_units() -> Result<(), String> {
    let recorder = ProgressRecorder::new();
    let assembled = repo_inventory_with_progress(
        Some(&recorder),
        || {
            crate::analysis::inventory_progress::report_units(500, 10_000);
            Ok(41usize)
        },
        |value| Ok(value + 1),
    )?;
    assert_eq!(assembled, 42);
    let events = recorder.events();
    assert!(
        events.iter().any(|event| {
            event.stage == AnalysisProgressStage::Analyzing
                && event.scope == AnalysisProgressScope::Repo
                && event.completed_units == Some(500)
                && event.total_units == Some(10_000)
        }),
        "inventory unit reports must become analyzing events with both counts: {events:?}"
    );
    assert!(
        events
            .iter()
            .all(|event| match (event.completed_units, event.total_units) {
                (None, None) => true,
                (Some(completed), Some(total)) => {
                    completed <= total && event.stage == AnalysisProgressStage::Analyzing
                }
                _ => false,
            }),
        "units may only appear together on analyzing: {events:?}"
    );
    assert!(
        !format!("{events:?}").to_ascii_lowercase().contains("eta"),
        "unit events must not invent an ETA"
    );
    Ok(())
}

#[test]
fn repo_inventory_progress_fail_closes_without_completed_on_either_closure_error() {
    for (name, expected, failing) in [
        (
            "inventory",
            vec![
                AnalysisProgressStage::LoadingInput,
                AnalysisProgressStage::Analyzing,
                AnalysisProgressStage::Failed,
            ],
            true,
        ),
        (
            "assembly",
            vec![
                AnalysisProgressStage::LoadingInput,
                AnalysisProgressStage::Analyzing,
                AnalysisProgressStage::BuildingOutput,
                AnalysisProgressStage::Failed,
            ],
            false,
        ),
    ] {
        let recorder = ProgressRecorder::new();
        let result: Result<(), String> = repo_inventory_with_progress(
            Some(&recorder),
            || {
                if failing {
                    Err("inventory failed".to_string())
                } else {
                    Ok(())
                }
            },
            |_| Err("assembly failed".to_string()),
        );
        let expected_error = if failing {
            "inventory failed"
        } else {
            "assembly failed"
        };
        assert_eq!(
            result,
            Err(expected_error.to_string()),
            "{name} closure error must propagate verbatim"
        );
        let events = recorder.events();
        assert_eq!(stages(&events), expected, "{name} must fail-close");
        assert!(
            !stages(&events).contains(&AnalysisProgressStage::Completed),
            "{name} failure must never project completed"
        );
    }
}

#[test]
fn phase_timing_lines_name_the_previous_stage_duration_and_the_terminal_total() {
    let scope = AnalysisProgressScope::Diff;
    assert!(
        phase_timing_lines(scope, None, AnalysisProgressStage::LoadingInput, 0).is_empty(),
        "the first boundary has no previous stage to time"
    );
    assert_eq!(
        phase_timing_lines(
            scope,
            Some((AnalysisProgressStage::LoadingInput, 5)),
            AnalysisProgressStage::PreparingWorkspace,
            9,
        ),
        vec!["ripr: timing [diff] loading_input took 4 ms".to_string()]
    );
    assert_eq!(
        phase_timing_lines(
            scope,
            Some((AnalysisProgressStage::PreparingWorkspace, 100)),
            AnalysisProgressStage::Analyzing,
            120,
        ),
        vec!["ripr: timing [diff] preparing_workspace took 20 ms".to_string()]
    );
    assert_eq!(
        phase_timing_lines(
            AnalysisProgressScope::Repo,
            Some((AnalysisProgressStage::BuildingOutput, 40)),
            AnalysisProgressStage::Completed,
            43,
        ),
        vec![
            "ripr: timing [repo] building_output took 3 ms".to_string(),
            "ripr: timing [repo] completed after 43 ms total".to_string(),
        ]
    );
    // A clock that reads earlier than the mark never underflows.
    assert_eq!(
        phase_timing_lines(
            scope,
            Some((AnalysisProgressStage::Analyzing, 9)),
            AnalysisProgressStage::Failed,
            4,
        ),
        vec![
            "ripr: timing [diff] analyzing took 0 ms".to_string(),
            "ripr: timing [diff] failed after 4 ms total".to_string(),
        ]
    );
}

const CAPTURE_HELPER: &str = "app::progress::tests::best_effort_capture_helper";
const CAPTURE_MARKER: &str = "ripr-15207-best-effort-marker";

/// Only meaningful as a child of the test below; ignored in ordinary runs.
#[test]
#[ignore = "child of best_effort_diagnostics_stay_inside_libtest_capture"]
fn best_effort_capture_helper() {
    eprintln_best_effort!("{CAPTURE_MARKER}");
}

/// #15207: a raw stderr handle bypasses libtest capture and can join an
/// outcome row on one physical line. A passing child must show no marker.
#[test]
fn best_effort_diagnostics_stay_inside_libtest_capture() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let out = std::process::Command::new(exe)
        .args(["--exact", CAPTURE_HELPER, "--ignored", "--test-threads=1"])
        // An inherited no-capture request would print the marker by design.
        .env_remove("RUST_TEST_NOCAPTURE")
        .output()
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let row = format!("test {CAPTURE_HELPER} ... ok");
    if !stdout.lines().any(|line| line == row) {
        return Err(format!("child outcome row missing: {stdout}"));
    }
    if stdout.contains(CAPTURE_MARKER) || stderr.contains(CAPTURE_MARKER) {
        return Err(format!("diagnostic escaped capture: {stdout} / {stderr}"));
    }
    Ok(())
}
