//! Verdict for the advisory Windows lane (#2393).
//!
//! The lane runs the workspace suite twice and hands both samples' logs plus
//! their captured exit statuses here. A sample is one `cargo test` log, or
//! several over disjoint test targets (`--run1-part`, `--run2-part`): the
//! nightly splits the suite across jobs so that each part fits its deadline,
//! and `--expected-targets` holds the split to the unsplit build's own list of
//! test executables, admitted only when that build's captured status is `0`.
//!
//! # Absence is not a pass
//!
//! The load-bearing rule is that a test missing from a log has **not** been
//! observed passing. `cargo test` can stop before later binaries, a run can die
//! mid-way, and a filter can exclude a name — so "failed in run 1, absent in
//! run 2" cannot be read as "passed in run 2, therefore flaky". Each test gets a
//! three-state observation per run ([`TestObservation`]) and the verdict is
//! derived from the pair, with an explicit `masked_unknown` outcome when one side
//! never observed the test at all.
//!
//! A test subject includes its Cargo target kind, source path and exact
//! executable basename, including the Cargo hash. The two runs execute the same
//! compiled workspace: a different artifact cannot borrow evidence. Cargo text
//! does not expose package IDs for integration targets, so none is invented.
//! Doctests use only their explicit `Doc-tests` header. Unknown or ambiguous
//! provenance is incomplete evidence rather than a name-only legacy fallback.
//!
//! Verdicts are deliberately named for what two samples establish:
//! `repeated_failure` (reproduced in both samples) rather than "deterministic
//! defect", because a shared race can reproduce twice.
//!
//! # Missing evidence is a failure, not a pass
//!
//! Known test failures are advisory, and the lane gates no merge. With
//! `--known-failures` a repeated failure that the checked-in list does not name
//! fails the command, and so does an entry that passed twice. Failure to
//! *produce trustworthy evidence* is different, and this command exits non-zero
//! for it — a missing log, a missing exit status, an unreadable file, or a zero
//! exit status over a log that does not show a test run ([`RunState::
//! IncompleteEvidence`]). A lane that reported success while its own evidence was
//! absent would be the exact false-confidence condition it exists to prevent,
//! and a `0` in a status file is not on its own evidence that anything ran.
//!
//! # Release-seam controls must be observed
//!
//! A handful of tests are the only native Windows proof for a release seam
//! (#3922): Job Object process ownership, poisoned LSP initialize terminality,
//! the stat-only cache refusal, and the real-binary CLI, cache, PowerShell and
//! LSP journeys under spaced, non-ASCII and beyond-`MAX_PATH` roots. Their
//! names are listed in [`RELEASE_SEAM_CONTROLS`] and every run reports each
//! one's observation. A control that *fails* stays advisory like any other
//! test. A control that is *absent* from a usable run is an evidence failure:
//! the seam would otherwise read as covered by a green lane that never executed
//! its only native proof.
//!
//! A run this lane refuses supplies no observation at all, so its column reads
//! `run_refused`: the run is what was refused, not the seam. The refusal itself
//! already fails the lane; the row must not also claim that the seam has no
//! native Windows proof, which a refused run cannot establish either way.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use crate::windows_advisory_run::is_runner_diagnostic_line;

mod known_failures;

/// One named native-Windows control for a release seam (#3922).
pub(crate) struct SeamControl {
    /// The seam row this control proves.
    pub(crate) seam: &'static str,
    /// The issue that owns the seam's implementation.
    pub(crate) issue: &'static str,
    /// The test name exactly as libtest prints it.
    pub(crate) test: &'static str,
    /// Repository-relative source file that defines the test, so a rename is
    /// caught by an ordinary (non-Windows) test run rather than only by the
    /// Windows lane refusing its evidence.
    pub(crate) source: &'static str,
    /// Cargo target that owns the control, independently of the test name.
    target: ControlTarget,
}

#[derive(Clone, Copy)]
struct ControlTarget {
    kind: TargetKind,
    source: &'static str,
    executable: &'static str,
}

const RIPR_LIB: ControlTarget = ControlTarget {
    kind: TargetKind::Unit,
    source: "src/lib.rs",
    executable: "ripr",
};
const XTASK_BIN: ControlTarget = ControlTarget {
    kind: TargetKind::Unit,
    source: "src/main.rs",
    executable: "xtask",
};
const NATIVE_PATH_ROOTS: ControlTarget = ControlTarget {
    kind: TargetKind::Integration,
    source: "tests/native_path_roots.rs",
    executable: "native_path_roots",
};
const LSP_LIFECYCLE: ControlTarget = ControlTarget {
    kind: TargetKind::Integration,
    source: "tests/lsp_lifecycle.rs",
    executable: "lsp_lifecycle",
};

/// Tests that are the native Windows proof for a release seam. Most are
/// `#[cfg(windows)]` or `#[cfg(not(unix))]`, so no other lane executes them.
pub(crate) const RELEASE_SEAM_CONTROLS: &[SeamControl] = &[
    SeamControl {
        seam: "process",
        issue: "#3803",
        test: "process_owner::tests::owner_drop_terminates_a_still_running_child",
        source: "crates/ripr/src/process_owner.rs",
        target: RIPR_LIB,
    },
    SeamControl {
        seam: "process",
        issue: "#3803",
        test: "process_owner::tests::terminate_tree_kills_pipe_inheriting_descendants",
        source: "crates/ripr/src/process_owner.rs",
        target: RIPR_LIB,
    },
    SeamControl {
        seam: "process",
        issue: "#3803",
        test: "process_owner::tests::terminate_tree_leaves_unrelated_processes_alive",
        source: "crates/ripr/src/process_owner.rs",
        target: RIPR_LIB,
    },
    SeamControl {
        seam: "process",
        issue: "#3803",
        test: "process_owner::tests::owner_drop_kills_descendants_after_the_primary_exits",
        source: "crates/ripr/src/process_owner.rs",
        target: RIPR_LIB,
    },
    SeamControl {
        seam: "process",
        issue: "#3803",
        test: "process_owner::tests::terminate_tree_after_primary_exit_kills_descendants",
        source: "crates/ripr/src/process_owner.rs",
        target: RIPR_LIB,
    },
    SeamControl {
        seam: "process",
        issue: "#3096",
        test: "run::tests::capture_output_with_timeout_terminates_pipe_inheriting_descendants",
        source: "xtask/src/run.rs",
        target: XTASK_BIN,
    },
    SeamControl {
        seam: "lsp",
        issue: "#3802",
        test: "lsp::tests::initialize_surfaces_poisoned_client_features_store_as_a_session_failure",
        source: "crates/ripr/src/lsp/tests.rs",
        target: RIPR_LIB,
    },
    SeamControl {
        seam: "lsp",
        issue: "#3802",
        test: "lsp::tests::poisoned_initialize_failure_commit_survives_a_wedged_client_channel",
        source: "crates/ripr/src/lsp/tests.rs",
        target: RIPR_LIB,
    },
    SeamControl {
        seam: "cache",
        issue: "#3848",
        test: "analysis::seam_cache::tests::corpus_fingerprint_is_none_without_a_content_change_witness",
        source: "crates/ripr/src/analysis/seam_cache.rs",
        target: RIPR_LIB,
    },
    SeamControl {
        seam: "paths",
        issue: "#3922",
        test: "spaced_root_check_and_file_fact_cache_round_trip",
        source: "crates/ripr/tests/native_path_roots.rs",
        target: NATIVE_PATH_ROOTS,
    },
    SeamControl {
        seam: "paths",
        issue: "#3922",
        test: "unicode_root_check_and_file_fact_cache_round_trip",
        source: "crates/ripr/tests/native_path_roots.rs",
        target: NATIVE_PATH_ROOTS,
    },
    SeamControl {
        seam: "paths",
        issue: "#3922",
        test: "long_root_check_round_trips_or_names_the_windows_path_limit",
        source: "crates/ripr/tests/native_path_roots.rs",
        target: NATIVE_PATH_ROOTS,
    },
    SeamControl {
        seam: "paths",
        issue: "#3922",
        test: "powershell_launch_passes_a_quoted_unicode_root_to_ripr",
        source: "crates/ripr/tests/native_path_roots.rs",
        target: NATIVE_PATH_ROOTS,
    },
    SeamControl {
        seam: "paths",
        issue: "#3922",
        test: "refresh_publishes_diagnostics_under_a_spaced_unicode_root",
        source: "crates/ripr/tests/lsp_lifecycle.rs",
        target: LSP_LIFECYCLE,
    },
    SeamControl {
        seam: "paths",
        issue: "#3922",
        test: "refresh_under_a_root_beyond_max_path_publishes_or_names_the_windows_path_limit",
        source: "crates/ripr/tests/lsp_lifecycle.rs",
        target: LSP_LIFECYCLE,
    },
];

/// What one run observed about one test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TestObservation {
    Failed,
    ObservedPass,
    /// The run never reported this test: masked by an earlier target, filtered,
    /// or the run ended first. Never treated as a pass.
    NotObserved,
}

/// How one run terminated, derived from its captured exit status rather than
/// inferred from log prose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunState {
    /// Exit status zero **and** the log demonstrates tests actually ran.
    CompletedClean,
    /// Non-zero exit with at least one parsed test failure. Deliberately not
    /// called "completed": tests were observed failing, but a later package
    /// could still have died in compile or harness, so normal completion of the
    /// whole workspace run is not claimed.
    NonZeroWithObservedTestFailures,
    /// Non-zero exit with no parsed test failure: compile, link, harness, or
    /// runner problem. Not a product verdict.
    CompileOrHarnessFailure,
    /// Status says success but the log does not show a test run — empty,
    /// truncated, or not a `cargo test` log. A zero status alone is not evidence
    /// that anything executed.
    IncompleteEvidence,
    LogMissing,
    StatusMissing,
}

impl RunState {
    fn label(self) -> &'static str {
        match self {
            Self::CompletedClean => "completed_clean",
            Self::NonZeroWithObservedTestFailures => "nonzero_with_observed_test_failures",
            Self::CompileOrHarnessFailure => "compile_or_harness_failure",
            Self::IncompleteEvidence => "incomplete_evidence",
            Self::LogMissing => "log_missing",
            Self::StatusMissing => "status_missing",
        }
    }

    /// Whether this run produced evidence that can be compared at all.
    ///
    /// `IncompleteEvidence` is unusable on purpose: treating a zero status over
    /// an unrecognised log as a clean run is the same false-confidence error as
    /// treating an absent test as a passing one.
    fn is_usable(self) -> bool {
        !matches!(
            self,
            Self::LogMissing | Self::StatusMissing | Self::IncompleteEvidence
        )
    }
}

/// Cargo logs do not provide package IDs for integration targets. Preserve the
/// exact executable artifact token rather than inventing one or erasing the
/// hash that can distinguish same-named targets in different packages. This
/// lane compares two executions of the same compiled workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum TargetKind {
    Unit,
    Integration,
    DocTest,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct TargetIdentity {
    kind: TargetKind,
    source: String,
    artifact: String,
}

impl TargetIdentity {
    fn owns(&self, control: ControlTarget) -> bool {
        self.kind == control.kind
            && self.source == control.source
            && self
                .artifact
                .rsplit_once('-')
                .is_some_and(|(stem, _)| stem == control.executable)
    }
}

impl std::fmt::Display for TargetIdentity {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            TargetKind::Unit => write!(out, "unittests {} ({})", self.source, self.artifact),
            TargetKind::Integration => write!(out, "{} ({})", self.source, self.artifact),
            TargetKind::DocTest => write!(out, "Doc-tests {}", self.artifact),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct TestIdentity {
    target: TargetIdentity,
    name: String,
}

impl std::fmt::Display for TestIdentity {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{} :: {}", self.target, self.name)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RunOutcome {
    pub(crate) state: RunState,
    pub(crate) exit_status: Option<i32>,
    failed: BTreeSet<TestIdentity>,
    passed: BTreeSet<TestIdentity>,
    targets: Vec<TargetIdentity>,
    pub(crate) results: Vec<String>,
    /// First explanatory line of each failed test's captured libtest block.
    reasons: BTreeMap<TestIdentity, String>,
    provenance_errors: Vec<String>,
    raw_headers: Vec<String>,
}

impl RunOutcome {
    fn missing(state: RunState) -> Self {
        Self {
            state,
            exit_status: None,
            failed: BTreeSet::new(),
            passed: BTreeSet::new(),
            targets: Vec::new(),
            results: Vec::new(),
            reasons: BTreeMap::new(),
            provenance_errors: Vec::new(),
            raw_headers: Vec::new(),
        }
    }

    fn observe(&self, name: &TestIdentity) -> TestObservation {
        if self.failed.contains(name) {
            TestObservation::Failed
        } else if self.passed.contains(name) {
            TestObservation::ObservedPass
        } else {
            TestObservation::NotObserved
        }
    }
}

/// What two samples establish about one test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    /// Failed in both samples. Reproduced twice — not yet demonstrated to be
    /// deterministic, since a shared race can also reproduce twice.
    RepeatedFailure,
    /// Failed in one sample and observed passing in the other.
    Unstable,
    /// Failed in one sample and never observed in the other. Cannot be
    /// classified without a run that actually reached it.
    MaskedUnknown,
}

impl Verdict {
    fn label(self) -> &'static str {
        match self {
            Self::RepeatedFailure => "repeated_failure",
            Self::Unstable => "unstable",
            Self::MaskedUnknown => "masked_unknown",
        }
    }
}

fn classify(first: TestObservation, second: TestObservation) -> Option<Verdict> {
    use TestObservation::{Failed, NotObserved, ObservedPass};
    match (first, second) {
        (Failed, Failed) => Some(Verdict::RepeatedFailure),
        (Failed, ObservedPass) | (ObservedPass, Failed) => Some(Verdict::Unstable),
        (Failed, NotObserved) | (NotObserved, Failed) => Some(Verdict::MaskedUnknown),
        // Nothing failed anywhere: not reported.
        _ => None,
    }
}

/// The four artifact roles this command consumes.
#[derive(Debug, PartialEq, Eq)]
struct Inputs {
    run1_log: String,
    run1_status: String,
    run2_log: String,
    run2_status: String,
    /// Further `(log, status)` pairs of the same sample, produced by other
    /// jobs over a disjoint set of test targets (`--run1-part`).
    run1_parts: Vec<(String, String)>,
    run2_parts: Vec<(String, String)>,
    /// A `cargo test --workspace --no-run` log naming every test executable
    /// the unsplit workspace run would start, and that build's captured exit
    /// status (`--expected-targets <log> <status>`).
    expected_targets: Option<(String, String)>,
    /// The checked-in list the night's failures are compared with.
    known_failures: Option<String>,
}

/// Parse the argument list exhaustively.
///
/// Written as a single typed pass rather than repeated positional scanning so
/// that an unrecognised flag or a stray positional is refused rather than
/// ignored. Silently tolerating an extra argument is how a caller ends up
/// believing it supplied four independent artifacts when it did not.
fn parse_inputs(args: &[String]) -> Result<Inputs, String> {
    let mut run1_log: Option<String> = None;
    let mut run1_status: Option<String> = None;
    let mut run2_log: Option<String> = None;
    let mut run2_status: Option<String> = None;
    let mut run1_parts: Vec<(String, String)> = Vec::new();
    let mut run2_parts: Vec<(String, String)> = Vec::new();
    let mut expected_targets: Option<(String, String)> = None;
    let mut known_failures: Option<String> = None;

    fn path_value(args: &[String], index: usize, flag: &str) -> Result<String, String> {
        let value = args
            .get(index)
            .ok_or_else(|| format!("windows-advisory-summary requires a value for {flag}"))?;
        if value.starts_with('-') {
            return Err(format!(
                "windows-advisory-summary got {flag} followed by {value}, which looks like a flag rather than a path"
            ));
        }
        Ok(value.clone())
    }

    let mut index = 0usize;
    while index < args.len() {
        let flag = args[index].as_str();
        // A part is one `(log, status)` pair, so the flag takes both paths:
        // pairing two independent repeatable flags by position is how a log
        // ends up judged against another part's exit status.
        if flag == "--run1-part" || flag == "--run2-part" {
            let log = path_value(args, index + 1, flag)?;
            let status = path_value(args, index + 2, flag)?;
            if flag == "--run1-part" {
                run1_parts.push((log, status));
            } else {
                run2_parts.push((log, status));
            }
            index += 3;
            continue;
        }
        // The build list is only a denominator when the build finished, so it
        // travels with its own exit status, paired for the same reason.
        if flag == "--expected-targets" {
            if expected_targets.is_some() {
                return Err(format!(
                    "windows-advisory-summary got {flag} more than once; pass it once"
                ));
            }
            let log = path_value(args, index + 1, flag)?;
            let status = path_value(args, index + 2, flag)?;
            expected_targets = Some((log, status));
            index += 3;
            continue;
        }
        let slot = match flag {
            "--run1" => &mut run1_log,
            "--run1-status" => &mut run1_status,
            "--run2" => &mut run2_log,
            "--run2-status" => &mut run2_status,
            "--known-failures" => &mut known_failures,
            other => {
                return Err(format!(
                    "windows-advisory-summary got unexpected argument {other:?}; expected only --run1, --run1-status, --run2, --run2-status, --run1-part, --run2-part, --expected-targets, --known-failures"
                ));
            }
        };
        if slot.is_some() {
            return Err(format!(
                "windows-advisory-summary got {flag} more than once; pass it once"
            ));
        }
        *slot = Some(path_value(args, index + 1, flag)?);
        index += 2;
    }

    let missing = [
        ("--run1", &run1_log),
        ("--run1-status", &run1_status),
        ("--run2", &run2_log),
        ("--run2-status", &run2_status),
    ]
    .into_iter()
    .filter_map(|(flag, slot)| slot.is_none().then_some(flag))
    .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(format!(
            "windows-advisory-summary is missing {}",
            missing
                .iter()
                .map(|flag| format!("{flag} <path>"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    // The two samples must cover the same split: a part present in one run
    // only would compare a whole sample against a fragment.
    if run1_parts.len() != run2_parts.len() {
        return Err(format!(
            "windows-advisory-summary got {} --run1-part and {} --run2-part; each part of the split must be supplied for both runs",
            run1_parts.len(),
            run2_parts.len()
        ));
    }
    let inputs = Inputs {
        run1_log: run1_log.unwrap_or_default(),
        run1_status: run1_status.unwrap_or_default(),
        run2_log: run2_log.unwrap_or_default(),
        run2_status: run2_status.unwrap_or_default(),
        run1_parts,
        run2_parts,
        expected_targets,
        known_failures,
    };

    // Every role must be a distinct artifact. Two runs sharing a log would
    // report every failure as reproduced; two runs sharing a *status* would give
    // one run the other's exit code, so a clean run could be labelled a harness
    // failure — both are wrong verdicts rather than errors. A log reused as a
    // status file is equally incoherent, and so is one part supplied twice.
    let mut paths = vec![
        &inputs.run1_log,
        &inputs.run1_status,
        &inputs.run2_log,
        &inputs.run2_status,
    ];
    for (log, status) in inputs.run1_parts.iter().chain(&inputs.run2_parts) {
        paths.push(log);
        paths.push(status);
    }
    if let Some((log, status)) = &inputs.expected_targets {
        paths.push(log);
        paths.push(status);
    }
    let distinct: BTreeSet<&&String> = paths.iter().collect();
    if distinct.len() != paths.len() {
        if paths.len() == 4 {
            return Err(format!(
                "windows-advisory-summary requires four distinct paths; got --run1 {}, --run1-status {}, --run2 {}, --run2-status {}",
                inputs.run1_log, inputs.run1_status, inputs.run2_log, inputs.run2_status
            ));
        }
        return Err(format!(
            "windows-advisory-summary requires every log, status and expected-targets path to be distinct; got {}",
            paths
                .iter()
                .map(|path| path.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(inputs)
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let Inputs {
        run1_log,
        run1_status,
        run2_log,
        run2_status,
        run1_parts,
        run2_parts,
        expected_targets,
        known_failures,
    } = parse_inputs(args)?;

    let mut first = load_sample((run1_log, run1_status), run1_parts);
    let mut second = load_sample((run2_log, run2_status), run2_parts);
    if let Some((build_log, build_status)) = expected_targets {
        let expected = load_expected_targets(Path::new(&build_log), Path::new(&build_status));
        for outcome in [&mut first, &mut second] {
            require_expected_targets(outcome, &expected);
        }
    }
    print!("{}", render(&first, &second));
    // Both halves travel the pipe: the comparison is printed before a refusal.
    let comparison = match &known_failures {
        Some(path) if first.state.is_usable() && second.state.is_usable() => {
            let list = std::fs::read_to_string(path)
                .map_err(|error| format!("windows-advisory-summary: read {path}: {error}"))?;
            let known = known_failures::parse(&list)?;
            let difference = known_failures::compare(&known, &first, &second);
            print!("{}", difference.render(path, known.len()));
            difference.verdict(path)
        }
        _ => Ok(()),
    };

    // A known test failure is advisory; missing evidence is not. A run whose log or
    // status is missing means this lane cannot be trusted, so fail loudly.
    let mut unusable = Vec::new();
    for (label, outcome) in [("run 1", &first), ("run 2", &second)] {
        if !outcome.state.is_usable() {
            unusable.push(format!("{label} is {}", outcome.state.label()));
        }
    }
    unusable.extend(unobserved_controls(&first, &second, RELEASE_SEAM_CONTROLS));
    if unusable.is_empty() {
        comparison
    } else {
        Err(format!(
            "windows-advisory-summary could not produce trustworthy evidence: {}",
            unusable.join("; ")
        ))
    }
}

/// One sample of the workspace suite, whether one `cargo test` wrote it or
/// several did over disjoint test targets.
fn load_sample(primary: (String, String), parts: Vec<(String, String)>) -> RunOutcome {
    let loaded = std::iter::once(primary)
        .chain(parts)
        .map(|(log, status)| {
            let outcome = load_run(Path::new(&log), Path::new(&status));
            (log, outcome)
        })
        .collect::<Vec<_>>();
    merge_parts(loaded)
}

/// How far a part's state is from a clean run. The merged sample takes the
/// worst part's state: one part that is missing, truncated or dead in compile
/// leaves the whole sample exactly as unusable as it would leave a single run.
fn state_severity(state: RunState) -> u8 {
    match state {
        RunState::CompletedClean => 0,
        RunState::NonZeroWithObservedTestFailures => 1,
        RunState::CompileOrHarnessFailure => 2,
        RunState::IncompleteEvidence => 3,
        RunState::StatusMissing => 4,
        RunState::LogMissing => 5,
    }
}

/// Join the parts of one sample (#12668, #3922).
///
/// The nightly splits `cargo test --workspace` across jobs by test target so
/// each part fits its deadline. The parts are disjoint by construction, so a
/// target that two parts both report is a broken split, not extra evidence:
/// it is a provenance error and the sample is unusable, and so is a part
/// that started no target at all. A single part is returned unchanged.
fn merge_parts(parts: Vec<(String, RunOutcome)>) -> RunOutcome {
    if parts.len() == 1 {
        return parts
            .into_iter()
            .next()
            .map(|(_, outcome)| outcome)
            .unwrap_or_else(|| RunOutcome::missing(RunState::LogMissing));
    }
    let mut merged = RunOutcome::missing(RunState::CompletedClean);
    let mut exit_status = Some(0);
    for (log, part) in parts {
        if state_severity(part.state) > state_severity(merged.state) {
            merged.state = part.state;
        }
        if !part.state.is_usable() {
            merged
                .provenance_errors
                .push(format!("part {log} is {}", part.state.label()));
        }
        // A part that started no target handed over no test evidence: cargo
        // did not start (status 127), or the part died in compile. Its state
        // alone is a usable `compile_or_harness_failure`, and for doctests
        // the build's executable list cannot show the gap, so the other
        // parts must not carry the sample past it.
        if part.state.is_usable() && part.targets.is_empty() {
            merged
                .provenance_errors
                .push(format!("part {log} started no test target"));
        }
        // The largest status names the worst termination among the parts
        // (0 clean, 101 test or compile failure, 124 deadline, 127 not
        // started). An unknown status in any part leaves the sample's unknown.
        exit_status = match (exit_status, part.exit_status) {
            (Some(worst), Some(code)) => Some(worst.max(code)),
            _ => None,
        };
        for target in part.targets {
            if merged.targets.contains(&target) {
                merged.provenance_errors.push(format!(
                    "part {log} repeats a target another part already ran: {target}"
                ));
            }
            merged.targets.push(target);
        }
        merged.failed.extend(part.failed);
        merged.passed.extend(part.passed);
        merged.results.extend(part.results);
        merged.reasons.extend(part.reasons);
        merged.raw_headers.extend(part.raw_headers);
        merged.provenance_errors.extend(
            part.provenance_errors
                .into_iter()
                .map(|error| format!("part {log}: {error}")),
        );
    }
    merged.exit_status = exit_status;
    if !merged.provenance_errors.is_empty() && merged.state.is_usable() {
        merged.state = RunState::IncompleteEvidence;
    }
    merged
}

/// The test executables `cargo test --workspace --no-run` built, read from its
/// `Executable ...` lines, or why that list cannot be trusted.
///
/// Compared without the Cargo hash: the list comes from one job's build and
/// the parts from other jobs', and this check is about which targets ran, not
/// which build ran them. Identity within a part still carries the hash.
///
/// The list is a denominator only when the build finished. A build stopped by
/// its deadline (status 124) or by a compile error lists fewer executables
/// than the workspace has, and a sample that skipped the unlisted targets
/// would then pass this check; so the build's own status must read `0`.
fn load_expected_targets(
    build_log: &Path,
    build_status: &Path,
) -> Result<Vec<(TargetKind, String, String)>, String> {
    let status = std::fs::read_to_string(build_status).map_err(|error| {
        format!(
            "expected-targets status {} could not be read: {error}",
            build_status.display()
        )
    })?;
    require_finished_build(build_status, &status)?;
    let text = std::fs::read_to_string(build_log).map_err(|error| {
        format!(
            "expected-targets log {} could not be read: {error}",
            build_log.display()
        )
    })?;
    let expected = expected_targets(&text);
    if expected.is_empty() {
        return Err(format!(
            "expected-targets log {} names no test executable",
            build_log.display()
        ));
    }
    Ok(expected)
}

/// Admit the build list only from a build whose captured status is `0`.
fn require_finished_build(build_status: &Path, raw: &str) -> Result<(), String> {
    match raw.trim().parse::<i32>() {
        Ok(0) => Ok(()),
        Ok(code) => Err(format!(
            "the workspace build exited {code} ({}; 124 is its deadline), so its executable list may be incomplete",
            build_status.display()
        )),
        Err(error) => Err(format!(
            "expected-targets status {} is not an integer exit status: {error}",
            build_status.display()
        )),
    }
}

fn expected_targets(text: &str) -> Vec<(TargetKind, String, String)> {
    text.lines()
        .filter_map(|raw_line| {
            let line = strip_ansi(raw_line);
            let rest = line.trim().strip_prefix("Executable ")?;
            running_target(&format!("Running {rest}"))
        })
        .map(|target| hashless(&target))
        .collect()
}

fn hashless(target: &TargetIdentity) -> (TargetKind, String, String) {
    let stem = target
        .artifact
        .rsplit_once('-')
        .map_or(target.artifact.as_str(), |(stem, _)| stem);
    (target.kind, target.source.clone(), stem.to_string())
}

/// Every executable the unsplit workspace build produced must have been
/// started by this sample, as many times as the build produced it.
///
/// A split is only as complete as its selectors. A test target that no part
/// selects is absent from every part's log, so nothing in the logs themselves
/// can show it is missing; the unsplit build's own list is the denominator.
/// An unusable sample is already refused and is not reported again per target,
/// but an unusable build list is still named on it: the verdict must show a
/// failed build even when both samples failed for their own reasons too.
fn require_expected_targets(
    outcome: &mut RunOutcome,
    expected: &Result<Vec<(TargetKind, String, String)>, String>,
) {
    let expected = match expected {
        Ok(expected) => expected,
        Err(error) => {
            // First, so the bounded rendering shows it even when the sample's
            // own errors already exceed the display limit.
            outcome.provenance_errors.insert(0, error.clone());
            if outcome.state.is_usable() {
                outcome.state = RunState::IncompleteEvidence;
            }
            return;
        }
    };
    if !outcome.state.is_usable() {
        return;
    }
    let mut started: BTreeMap<(TargetKind, String, String), usize> = BTreeMap::new();
    for target in &outcome.targets {
        *started.entry(hashless(target)).or_default() += 1;
    }
    let mut wanted: BTreeMap<&(TargetKind, String, String), usize> = BTreeMap::new();
    for target in expected {
        *wanted.entry(target).or_default() += 1;
    }
    for (target, count) in wanted {
        let ran = started.get(target).copied().unwrap_or(0);
        if ran < count {
            let (kind, source, stem) = target;
            outcome.provenance_errors.push(format!(
                "the workspace build produced {count} {kind:?} target(s) {source} ({stem}) but this sample started {ran}"
            ));
        }
    }
    if !outcome.provenance_errors.is_empty() {
        outcome.state = RunState::IncompleteEvidence;
    }
}

const NESTED_ALIAS_TEST: &str = "analysis::test_grip_evidence::tests::nested_test_module_alias_ancestry_resolves_through_production_path";

#[derive(Debug, PartialEq, Eq)]
enum IsolatedObservation {
    Pass { status: i32, result: String },
    TestFailure { status: i32, result: String },
    EvidenceFailure(String),
}

fn exact_isolated_result(result: &str, passed: bool) -> bool {
    let prefix = if passed {
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
    } else {
        "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; "
    };
    let Some(rest) = result.strip_prefix(prefix) else {
        return false;
    };
    valid_result_tail(rest)
}

fn valid_result_tail(rest: &str) -> bool {
    let Some((filtered, duration)) = rest.split_once(" filtered out; finished in ") else {
        return false;
    };
    if filtered.is_empty() || !filtered.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let Some(seconds) = duration.strip_suffix('s') else {
        return false;
    };
    filtered.parse::<u64>().is_ok()
        && seconds
            .parse::<f64>()
            .is_ok_and(|value| value.is_finite() && value >= 0.0)
}

fn classify_isolated(log: Option<&str>, raw_status: Option<&str>) -> IsolatedObservation {
    let Some(log) = log else {
        return IsolatedObservation::EvidenceFailure("log missing or unreadable".to_string());
    };
    let Some(raw_status) = raw_status else {
        return IsolatedObservation::EvidenceFailure("status missing or unreadable".to_string());
    };
    let Ok(status) = raw_status.trim().parse::<i32>() else {
        return IsolatedObservation::EvidenceFailure(format!(
            "invalid cargo exit status {:?}",
            raw_status.trim()
        ));
    };
    let rows = log
        .lines()
        .filter_map(|line| test_result_line(strip_ansi(line).trim()))
        .collect::<Vec<_>>();
    let outcome = parse_log(log);
    if rows.len() != 1
        || rows
            .first()
            .is_none_or(|(name, _)| name.as_str() != NESTED_ALIAS_TEST)
    {
        return IsolatedObservation::EvidenceFailure(format!(
            "expected exactly one named test row, found {} total test row(s)",
            rows.len()
        ));
    }
    if outcome.targets.len() != 1
        || outcome
            .targets
            .first()
            .is_none_or(|target| !target.owns(RIPR_LIB))
        || outcome.results.len() != 1
        || !outcome.provenance_errors.is_empty()
    {
        return IsolatedObservation::EvidenceFailure(format!(
            "expected one ripr library target and one result total, found {} target(s) and {} result(s)",
            outcome.targets.len(),
            outcome.results.len()
        ));
    }
    let Some((_, row_failed)) = rows.first() else {
        return IsolatedObservation::EvidenceFailure("named test row missing".to_string());
    };
    let Some(result) = outcome.results.first().cloned() else {
        return IsolatedObservation::EvidenceFailure("result total missing".to_string());
    };
    if status == 0 && !*row_failed && exact_isolated_result(&result, true) {
        IsolatedObservation::Pass { status, result }
    } else if status != 0 && *row_failed && exact_isolated_result(&result, false) {
        IsolatedObservation::TestFailure { status, result }
    } else {
        IsolatedObservation::EvidenceFailure(format!(
            "cargo exit {status}, named row failed={}, result {result:?} disagree",
            row_failed
        ))
    }
}

/// One feature-combination step's verdict, read from its captured status file
/// (#2400, #16036).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FeatureRowState {
    Pass,
    Fail,
    /// The step left no verdict: cut at its deadline (124), not started (127),
    /// an unreadable status, or no status file at all.
    Incomplete,
}

/// Classify one status file's content. `None` is a missing file.
fn feature_row(status: Option<&str>) -> (FeatureRowState, String) {
    let Some(status) = status else {
        return (
            FeatureRowState::Incomplete,
            "not_run (no status file)".to_string(),
        );
    };
    let code = status.trim();
    match code.parse::<i32>() {
        Ok(0) => (FeatureRowState::Pass, "PASS".to_string()),
        Ok(124) => (
            FeatureRowState::Incomplete,
            "INCOMPLETE (cut at its deadline, exit 124; no test verdict)".to_string(),
        ),
        Ok(127) => (
            FeatureRowState::Incomplete,
            "INCOMPLETE (command did not start, exit 127)".to_string(),
        ),
        Ok(code) => (FeatureRowState::Fail, format!("FAIL (exit {code})")),
        Err(_) => (
            FeatureRowState::Incomplete,
            format!("INCOMPLETE (unreadable status `{code}`)"),
        ),
    }
}

/// Join the parts of one split step: a part that failed fails the step, the
/// step passes only when every part passed, and otherwise it has no verdict.
/// FAIL outranks INCOMPLETE because a failure observed in one part stays a
/// failure whatever the other parts did not report.
fn join_feature_parts(parts: &[FeatureRowState]) -> (FeatureRowState, &'static str) {
    if parts.contains(&FeatureRowState::Fail) {
        (FeatureRowState::Fail, "FAIL (a part failed; see its row)")
    } else if !parts.is_empty() && parts.iter().all(|part| *part == FeatureRowState::Pass) {
        (FeatureRowState::Pass, "PASS (every part passed)")
    } else {
        (
            FeatureRowState::Incomplete,
            "INCOMPLETE (no part failed, but a part has no verdict; see its row)",
        )
    }
}

enum FeatureArg {
    Row(String, String),
    Part(String, String),
}

/// Parse `--join <label> (--row <label> <status> | --part <label> <status>)...`.
fn parse_feature_rows(args: &[String]) -> Result<(String, Vec<FeatureArg>), String> {
    const USAGE: &str = "usage: windows-advisory-feature-rows --join <label> \
                         [--row <label> <status>]... --part <label> <status> [--part <label> <status>]...";
    let mut join = None;
    let mut rows = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let value = |offset: usize| {
            args.get(index + offset)
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .cloned()
                .ok_or_else(|| format!("{} needs a value; {USAGE}", args[index]))
        };
        match args[index].as_str() {
            "--join" if join.is_none() => {
                join = Some(value(1)?);
                index += 2;
            }
            "--row" => {
                rows.push(FeatureArg::Row(value(1)?, value(2)?));
                index += 3;
            }
            "--part" => {
                rows.push(FeatureArg::Part(value(1)?, value(2)?));
                index += 3;
            }
            other => return Err(format!("unexpected argument {other:?}; {USAGE}")),
        }
    }
    let join = join.ok_or_else(|| format!("--join is required; {USAGE}"))?;
    if !rows.iter().any(|row| matches!(row, FeatureArg::Part(..))) {
        return Err(format!("at least one --part is required; {USAGE}"));
    }
    Ok((join, rows))
}

/// Render the rows in argument order, with the joined row right after the
/// last part, so it reads beside the parts it summarises.
fn render_feature_rows(join: &str, rows: &[(FeatureArg, Option<String>)]) -> String {
    let last_part = rows
        .iter()
        .rposition(|(row, _)| matches!(row, FeatureArg::Part(..)));
    let mut parts = Vec::new();
    let mut out = String::new();
    for (index, (row, status)) in rows.iter().enumerate() {
        let (FeatureArg::Row(label, _) | FeatureArg::Part(label, _)) = row;
        let (state, text) = feature_row(status.as_deref());
        out.push_str(&format!("- {label}: {text}\n"));
        if matches!(row, FeatureArg::Part(..)) {
            parts.push(state);
        }
        if Some(index) == last_part {
            out.push_str(&format!("- {join}: {}\n", join_feature_parts(&parts).1));
        }
    }
    out
}

/// Print the feature-combination rows (#2400, #16036). Outcomes are advisory:
/// this exits non-zero only for a malformed invocation or a status file that
/// exists but cannot be read.
pub(crate) fn run_feature_rows(args: &[String]) -> Result<(), String> {
    let (join, parsed) = parse_feature_rows(args)?;
    let mut rows = Vec::new();
    for row in parsed {
        let (FeatureArg::Row(_, path) | FeatureArg::Part(_, path)) = &row;
        let status = match std::fs::read_to_string(path) {
            Ok(status) => Some(status),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("read {path}: {error}")),
        };
        rows.push((row, status));
    }
    print!("{}", render_feature_rows(&join, &rows));
    Ok(())
}

/// Summarize three explicitly requested native Windows named-test repetitions.
/// Unlike the broad advisory verdict, any failed named repetition fails this
/// opt-in proof. Every run is reported before the command returns its status.
pub(crate) fn run_isolated(args: &[String]) -> Result<(), String> {
    let [flag, directory] = args else {
        return Err("windows-advisory-isolated-summary requires --dir <path>".to_string());
    };
    if flag != "--dir" || directory.is_empty() || directory.starts_with('-') {
        return Err("windows-advisory-isolated-summary requires --dir <path>".to_string());
    }
    let directory = Path::new(directory);
    println!("### Nested-alias isolated native Windows repeats (#4377)\n");
    let mut failed = false;
    for run in 1..=3 {
        let log_path = directory.join(format!("nested-alias-isolated-{run}.log"));
        let status_path = directory.join(format!("nested-alias-isolated-{run}.status"));
        let log = std::fs::read_to_string(&log_path);
        let status = std::fs::read_to_string(&status_path);
        let verdict = match (&log, &status) {
            (Ok(log), Ok(status)) => classify_isolated(Some(log), Some(status)),
            (Err(error), _) => IsolatedObservation::EvidenceFailure(format!(
                "read {}: {error}",
                log_path.display()
            )),
            (_, Err(error)) => IsolatedObservation::EvidenceFailure(format!(
                "read {}: {error}",
                status_path.display()
            )),
        };
        match verdict {
            IsolatedObservation::Pass { status, result } => {
                println!("- run {run}: PASS (cargo exit {status}; {result})");
            }
            IsolatedObservation::TestFailure { status, result } => {
                failed = true;
                println!("- run {run}: TEST_FAIL (cargo exit {status}; {result})");
            }
            IsolatedObservation::EvidenceFailure(reason) => {
                failed = true;
                println!("- run {run}: EVIDENCE_FAILURE ({reason})");
            }
        }
    }
    std::io::stdout()
        .flush()
        .map_err(|error| format!("flush isolated Windows verdict: {error}"))?;
    if failed {
        Err(
            "nested-alias isolated repetitions did not all pass; see the verdict and raw logs"
                .to_string(),
        )
    } else {
        Ok(())
    }
}

/// Text logs cannot distinguish packages whose target signatures are equal.
/// Admit a release control only when its selector identifies one exact artifact
/// across the pair, never a different hash in each run or multiple owners.
fn control_identity(
    first: &RunOutcome,
    second: &RunOutcome,
    control: &SeamControl,
) -> Option<TestIdentity> {
    let owners: BTreeSet<&TargetIdentity> = first
        .targets
        .iter()
        .chain(&second.targets)
        .filter(|target| target.owns(control.target))
        .collect();
    if owners.len() != 1 {
        return None;
    }
    owners.first().map(|target| TestIdentity {
        target: (*target).clone(),
        name: control.test.to_string(),
    })
}

/// Every usable run must have observed every release-seam control, passing or
/// failing. An unusable run is already refused on its own, so it is not
/// reported a second time per control.
fn unobserved_controls(
    first: &RunOutcome,
    second: &RunOutcome,
    controls: &[SeamControl],
) -> Vec<String> {
    let mut missing = Vec::new();
    for (label, outcome) in [("run 1", first), ("run 2", second)] {
        if !outcome.state.is_usable() {
            continue;
        }
        for control in controls {
            let subject = control_identity(first, second, control);
            if subject
                .as_ref()
                .is_none_or(|subject| outcome.observe(subject) == TestObservation::NotObserved)
            {
                let reason = if subject.is_some() {
                    "test absent from its owning artifact"
                } else {
                    "owning artifact absent or ambiguous"
                };
                missing.push(format!(
                    "{label} did not observe {} control `{}` ({}, defined in {}; {reason})",
                    control.seam, control.test, control.issue, control.source
                ));
            }
        }
    }
    missing
}

fn load_run(log: &Path, status: &Path) -> RunOutcome {
    let text = match std::fs::read_to_string(log) {
        Ok(text) => text,
        Err(error) => {
            eprintln!(
                "windows-advisory-summary: read {} failed: {error}",
                log.display()
            );
            return RunOutcome::missing(RunState::LogMissing);
        }
    };
    let exit_status = match std::fs::read_to_string(status) {
        Ok(raw) => match raw.trim().parse::<i32>() {
            Ok(code) => Some(code),
            Err(error) => {
                eprintln!(
                    "windows-advisory-summary: {} is not an integer exit status: {error}",
                    status.display()
                );
                None
            }
        },
        Err(error) => {
            eprintln!(
                "windows-advisory-summary: read {} failed: {error}",
                status.display()
            );
            None
        }
    };
    judge(&text, exit_status)
}

/// Classify one captured log against its captured exit status.
fn judge(text: &str, exit_status: Option<i32>) -> RunOutcome {
    let Some(exit_status) = exit_status else {
        let mut outcome = parse_log(text);
        outcome.state = RunState::StatusMissing;
        return outcome;
    };
    let mut outcome = parse_log(text);
    outcome.exit_status = Some(exit_status);
    if exit_status == 0 && !outcome.failed.is_empty() {
        outcome
            .provenance_errors
            .push("zero cargo exit status contradicts observed test failures".to_string());
    }
    // A zero status is not, by itself, evidence that tests ran. Require the log
    // to show at least one test target and at least one `test result:` summary
    // before calling a run clean; otherwise an empty, truncated, or non-test log
    // beside a `0` status would be reported as a clean workspace run.
    let demonstrates_a_test_run = !outcome.targets.is_empty() && !outcome.results.is_empty();
    outcome.state = if !outcome.provenance_errors.is_empty() {
        RunState::IncompleteEvidence
    } else if exit_status == 0 {
        if demonstrates_a_test_run {
            RunState::CompletedClean
        } else {
            RunState::IncompleteEvidence
        }
    } else if outcome.failed.is_empty() {
        RunState::CompileOrHarnessFailure
    } else {
        RunState::NonZeroWithObservedTestFailures
    };
    outcome
}

/// Remove ANSI SGR escape sequences from one line.
///
/// CI sets `CARGO_TERM_COLOR: always`, so cargo's own progress lines arrive as
/// `\x1b[1m\x1b[92m     Running\x1b[0m unittests src\lib.rs (...)`. Matching a
/// prefix like `Running ` against that fails, which is how the first real lane
/// run reported no targets while parsing every failure correctly.
pub(crate) fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }
        // Peek rather than consume: an ESC that does not introduce a CSI
        // sequence must not swallow the character after it. Consuming
        // unconditionally silently deleted real text — an ESC followed by `X`
        // lost both.
        if chars.peek() != Some(&'[') {
            continue;
        }
        let _ = chars.next();
        for next in chars.by_ref() {
            if next.is_ascii_alphabetic() {
                break;
            }
        }
    }
    out
}

pub(crate) fn parse_log(text: &str) -> RunOutcome {
    let mut outcome = RunOutcome::missing(RunState::StatusMissing);
    let mut block: Option<FailureBlock> = None;
    let mut current: Option<TargetIdentity> = None;
    let mut doc_context: Option<TargetIdentity> = None;
    let mut announced = None;
    let mut observed_rows = 0usize;
    let mut observed = CompletionCounts::default();
    let mut subjects = BTreeSet::new();
    let mut nested: Option<usize> = None;
    let mut split: Option<SplitRow> = None;
    for raw_line in text.lines() {
        let line = strip_ansi(raw_line);
        let trimmed = line.trim();
        // The runner appends its own diagnostics (timeout banner, replayed
        // "last output" tail, still-running list) after the child ends. The
        // replay restates rows the log already counted, so reading it as
        // observations manufactured a duplicate-identity provenance error that
        // buried the real truncation signal (run 41583153155). Everything from
        // the first runner line on is the runner speaking about the run; stop
        // attributing observations there. The unfinished announced harness
        // still reports its missing completion summary below, which keeps a
        // deadline-truncated log on the honest fail-closed path.
        if is_runner_diagnostic_line(trimmed) {
            close_failure_block(&mut outcome, block.take());
            break;
        }
        let header = running_target(trimmed);
        let boundary = trimmed == "Running"
            || trimmed.starts_with("Running ")
            || trimmed == "Doc-tests"
            || trimmed.starts_with("Doc-tests ");
        // Captured stdout is not Cargo progress. Ordinary prose must remain in
        // its failure block; a complete header-shaped echo is ambiguous, not
        // authority to credit a different target.
        if boundary && block.is_some() {
            if header.is_none() {
                if let Some(open) = block.as_mut() {
                    open.push(trimmed);
                }
                continue;
            }
            outcome
                .provenance_errors
                .push("target header inside an unterminated failure block".to_string());
        }
        // Libtest writes nothing between a row's separator and its outcome, so
        // any other harness line means the outcome is not coming. A recovered
        // row is a complete later row, not the pending row's outcome.
        if boundary
            || trimmed == "failures:"
            || trimmed.starts_with("test ")
            || trimmed.starts_with("running ")
            || glued_result_line(trimmed).is_some()
        {
            split = None;
        }
        if trimmed.starts_with("test result:") && block.is_some() {
            outcome
                .provenance_errors
                .push("result summary inside an unterminated failure block".to_string());
        }
        if boundary || trimmed == "failures:" || trimmed.starts_with("test result:") {
            close_failure_block(&mut outcome, block.take());
        }
        if boundary {
            if current.is_some() {
                outcome
                    .provenance_errors
                    .push("target transition before the owning harness completed".to_string());
            }
            outcome.raw_headers.push(raw_line.to_string());
            current = header;
            doc_context = current
                .as_ref()
                .filter(|target| target.kind == TargetKind::DocTest)
                .cloned();
            announced = None;
            observed_rows = 0;
            observed = CompletionCounts::default();
            nested = None;
            if let Some(target) = &current {
                if outcome.targets.contains(target) {
                    outcome
                        .provenance_errors
                        .push(format!("repeated target header: {target}"));
                }
                outcome.targets.push(target.clone());
            } else {
                outcome
                    .provenance_errors
                    .push(format!("unrecognized target header: {trimmed}"));
            }
            continue;
        }
        if let Some(name) = failure_block_header(trimmed) {
            close_failure_block(&mut outcome, block.take());
            block = current.as_ref().filter(|_| nested.is_none()).map(|target| {
                FailureBlock::new(TestIdentity {
                    target: target.clone(),
                    name,
                })
            });
            continue;
        }
        if let Some(open) = block.as_mut() {
            open.push(trimmed);
            continue;
        }
        if trimmed.starts_with("all doctests ran in ") {
            if doc_context.is_none() || current.is_some() || announced.is_some() || nested.is_some()
            {
                outcome
                    .provenance_errors
                    .push("doctest completion without completed owning batches".to_string());
            }
            current = None;
            doc_context = None;
            announced = None;
            observed_rows = 0;
            continue;
        }
        if let Some(count) = harness_announcement(trimmed) {
            if current.is_none() {
                current = doc_context.clone();
            }
            if current.is_none() {
                outcome
                    .provenance_errors
                    .push("harness announcement without an admitted target".to_string());
            } else if announced.is_some() {
                nested = Some(count);
                if count != 0 {
                    outcome.provenance_errors.push(
                        "nonempty nested harness has no independently admitted target".to_string(),
                    );
                }
            } else {
                announced = Some(count);
                observed_rows = 0;
                observed = CompletionCounts::default();
            }
            continue;
        }
        if trimmed.starts_with("running ") {
            outcome
                .provenance_errors
                .push(format!("malformed harness announcement: {trimmed}"));
            current = None;
            continue;
        }
        if trimmed.starts_with("test result:") {
            outcome.results.push(trimmed.to_string());
            if let Some(count) = nested.take() {
                // Native Windows xtask tests print a filtered, empty child
                // libtest run. It supplies no subjects and does not complete
                // the owning harness. Nonempty or malformed child output has
                // no trustworthy attribution in this interleaved text format.
                if count != 0 || !exact_empty_result(trimmed) {
                    outcome
                        .provenance_errors
                        .push("unproven nested harness result".to_string());
                }
            } else {
                if current.is_none() || announced.is_none() {
                    outcome
                        .provenance_errors
                        .push("completion summary without an announced owning harness".to_string());
                }
                match completion_counts(trimmed) {
                    Some(summary) if summary == observed => {}
                    Some(summary) => outcome.provenance_errors.push(format!(
                        "completion totals {summary:?} contradict observed outcomes {observed:?}"
                    )),
                    None => outcome.provenance_errors.push(format!(
                        "malformed or contradictory completion summary: {trimmed}"
                    )),
                }
                if let Some(expected) = announced
                    && expected != observed_rows
                {
                    outcome.provenance_errors.push(format!("owning harness announced {expected} subjects but observed {observed_rows} rows"));
                }
                current = None;
                announced = None;
                observed_rows = 0;
                observed = CompletionCounts::default();
            }
            continue;
        }
        if nested.is_some()
            && (trimmed.starts_with("test ") || glued_result_line(trimmed).is_some())
        {
            outcome
                .provenance_errors
                .push("test row inside an unowned nested harness".to_string());
            continue;
        }
        if current.is_some()
            && announced.is_none()
            && (trimmed.starts_with("test ") && trimmed.contains(" ... ")
                || glued_result_line(trimmed).is_some())
        {
            outcome
                .provenance_errors
                .push("test row before its owning harness announcement".to_string());
        }
        if let Some(name) = ignored_result_line(trimmed) {
            if let Some(target) = &current {
                observed_rows += 1;
                observed.ignored += 1;
                let subject = TestIdentity {
                    target: target.clone(),
                    name: name.to_string(),
                };
                if !subjects.insert(subject.clone()) {
                    outcome
                        .provenance_errors
                        .push(format!("duplicate test observation: {subject}"));
                }
            } else {
                outcome
                    .provenance_errors
                    .push("ignored test without an admitted target".to_string());
            }
            continue;
        }
        let row = test_result_line(trimmed).or_else(|| {
            let failed = bare_outcome(trimmed)?;
            let row = split.take()?;
            outcome.provenance_errors.remove(row.error);
            Some((row.name, failed))
        });
        if let Some((name, failed)) = row {
            if let Some(target) = &current {
                observed_rows += 1;
                let subject = TestIdentity {
                    target: target.clone(),
                    name,
                };
                if !subjects.insert(subject.clone()) {
                    outcome
                        .provenance_errors
                        .push(format!("duplicate test observation: {subject}"));
                }
                if failed {
                    observed.failed += 1;
                    outcome.failed.insert(subject);
                } else {
                    observed.passed += 1;
                    outcome.passed.insert(subject);
                }
            } else {
                outcome
                    .provenance_errors
                    .push(format!("test without an admitted target: {name}"));
            }
        } else if trimmed.starts_with("test ") && trimmed.contains(" ... ") {
            // Libtest's long-running progress notice also begins with `test`,
            // but has no outcome separator and supplies no additional subject.
            if current.is_some() && announced.is_some() {
                split = split_row_name(trimmed).map(|name| SplitRow {
                    name,
                    error: outcome.provenance_errors.len(),
                });
            }
            outcome
                .provenance_errors
                .push(format!("unrecognized test outcome: {trimmed}"));
        }
    }
    close_failure_block(&mut outcome, block.take());
    if nested.is_some() {
        outcome
            .provenance_errors
            .push("unterminated nested harness".to_string());
    }
    if current.is_some() {
        outcome
            .provenance_errors
            .push("owning harness has no completion summary".to_string());
    }
    outcome
}

fn harness_announcement(line: &str) -> Option<usize> {
    let count = line
        .strip_prefix("running ")?
        .strip_suffix(" tests")
        .or_else(|| line.strip_prefix("running ")?.strip_suffix(" test"))?;
    if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    count.parse().ok()
}

fn ignored_result_line(line: &str) -> Option<&str> {
    line.strip_prefix("test ")
        .and_then(|rest| rest.split_once(" ... "))
        .and_then(|(name, result)| {
            (!name.is_empty() && (result == "ignored" || result.starts_with("ignored, ")))
                .then_some(name)
        })
}

/// A completion must account for each admitted outcome. Measured rows are not
/// part of this cargo-test lane's supported text, so a nonzero measured total
/// cannot match the observed counts and is explicitly incomplete evidence.
#[derive(Debug, Default, PartialEq, Eq)]
struct CompletionCounts {
    passed: usize,
    failed: usize,
    ignored: usize,
    measured: usize,
}

fn completion_counts(line: &str) -> Option<CompletionCounts> {
    let rest = line.strip_prefix("test result: ")?;
    let (verdict, mut rest) = rest.split_once(". ")?;
    let mut counts = [0; 4];
    for (value, label) in
        counts
            .iter_mut()
            .zip([" passed; ", " failed; ", " ignored; ", " measured; "])
    {
        let (count, remaining) = rest.split_once(label)?;
        if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *value = count.parse::<usize>().ok()?;
        rest = remaining;
    }
    if !valid_result_tail(rest) || !matches!((verdict, counts[1]), ("ok", 0) | ("FAILED", 1..)) {
        return None;
    }
    let [passed, failed, ignored, measured] = counts;
    Some(CompletionCounts {
        passed,
        failed,
        ignored,
        measured,
    })
}

fn exact_empty_result(result: &str) -> bool {
    completion_counts(result).is_some_and(|counts| counts == CompletionCounts::default())
}

/// Longest failure reason carried into the verdict. The reason exists so a
/// truncated job log still says *why* a test failed; a full panic payload
/// (some tests print whole JSON documents) would bury the verdict instead.
const MAX_REASON_CHARS: usize = 240;

/// One libtest `---- name stdout ----` block from the `failures:` section.
struct FailureBlock {
    name: TestIdentity,
    error: Option<String>,
    panic: Option<String>,
    awaiting_panic_message: bool,
    first_line: Option<String>,
}

impl FailureBlock {
    fn new(name: TestIdentity) -> Self {
        Self {
            name,
            error: None,
            panic: None,
            awaiting_panic_message: false,
            first_line: None,
        }
    }

    /// Keep the most explanatory line: a returned `Error:` first, then a
    /// panic location with its message, then whatever the test printed first.
    fn push(&mut self, line: &str) {
        if line.is_empty() {
            return;
        }
        if self.awaiting_panic_message {
            self.awaiting_panic_message = false;
            if let Some(location) = self.panic.as_mut() {
                location.push(' ');
                location.push_str(line);
            }
            return;
        }
        if self.error.is_none() && line.starts_with("Error: ") {
            self.error = Some(line.to_string());
        } else if self.panic.is_none()
            && let Some((_, location)) = line.split_once(" panicked at ")
        {
            self.panic = Some(format!("panicked at {location}"));
            self.awaiting_panic_message = true;
        } else if self.first_line.is_none() {
            self.first_line = Some(line.to_string());
        }
    }

    fn reason(self) -> Option<String> {
        let reason = self.error.or(self.panic).or(self.first_line)?;
        if reason.chars().count() <= MAX_REASON_CHARS {
            return Some(reason);
        }
        let mut cut: String = reason.chars().take(MAX_REASON_CHARS).collect();
        cut.push('…');
        Some(cut)
    }
}

/// `---- some::test stdout ----` -> the test name.
fn failure_block_header(line: &str) -> Option<String> {
    let name = line
        .strip_prefix("---- ")?
        .strip_suffix(" stdout ----")?
        .trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn close_failure_block(outcome: &mut RunOutcome, block: Option<FailureBlock>) {
    let Some(block) = block else {
        return;
    };
    let name = block.name.clone();
    if let Some(reason) = block.reason() {
        outcome.reasons.entry(name).or_insert(reason);
    }
}

/// What one run's column says about one control.
///
/// A refused run is reported as `run_refused`, never as missing evidence for
/// the seam. Its log may well hold the control passing; nothing in a refused
/// run is credited, so the only honest claim is about the run. Only a usable
/// run that never observed the control says `not_observed`.
fn observation_label(outcome: &RunOutcome, subject: Option<&TestIdentity>) -> &'static str {
    if !outcome.state.is_usable() {
        return "run_refused";
    }
    match subject.map_or(TestObservation::NotObserved, |subject| {
        outcome.observe(subject)
    }) {
        TestObservation::Failed => "FAILED",
        TestObservation::ObservedPass => "pass",
        TestObservation::NotObserved => "not_observed",
    }
}

/// `test some::path ... FAILED` / `... ok` -> (name, failed).
///
/// Both outcomes are collected: knowing a test was observed *passing* is what
/// separates a flake from a test that was never reached.
///
/// Names containing spaces are accepted. A doctest is reported as
/// `test src/lib.rs - foo::bar (line 12) ... ok`, so rejecting spaces would have
/// silently dropped every doctest from the observation model — a doctest could
/// fail in one run and simply be absent from the verdict. The surrounding
/// `test ` / ` ... ok` shape is specific enough on its own.
///
/// A row that follows other text on its line is also a row (#20633): a sibling
/// child spawned with inherited stdio — cargo `Compiling ...`, a git CRLF
/// warning, a PowerShell CLIXML document — can end its partial output exactly
/// where the next libtest row starts, producing
/// `<noise>test some::path ... ok` on one line. Without recovery the row
/// silently vanished and the harness totals contradicted the observed
/// outcomes, refusing the whole sample as incomplete evidence. The recovered
/// boundary must still carry a test identity ([`plausible_row_name`]), so
/// prose that merely ends with the outcome shape is not credited to an
/// invented subject; a row that cannot be recovered still fails closed
/// through the completion-total checks.
fn test_result_line(line: &str) -> Option<(String, bool)> {
    anchored_result_line(line).or_else(|| glued_result_line(line))
}

/// The anchored whole-line row: the line starts with `test `.
fn anchored_result_line(line: &str) -> Option<(String, bool)> {
    let rest = line.strip_prefix("test ")?;
    let (name, failed) = if let Some(name) = rest.strip_suffix(" ... FAILED") {
        (name, true)
    } else {
        let name = rest.strip_suffix(" ... ok")?;
        (name, false)
    };
    let name = name.trim();
    (!name.is_empty()).then(|| (name.to_string(), failed))
}

/// Recover a row whose `test ` start follows a child's partial output on the
/// same line. The boundary search runs from the end of the line, so a noise
/// prefix that itself contains `test ` (cargo `Compiling test-utils ...`)
/// still resolves to the boundary the outcome belongs to, and a doctest
/// description containing `test ` falls back to the earlier boundary carrying
/// the full `file.rs - description` identity.
fn glued_result_line(line: &str) -> Option<(String, bool)> {
    let (rest, failed) = if let Some(rest) = line.strip_suffix(" ... FAILED") {
        (rest, true)
    } else {
        let rest = line.strip_suffix(" ... ok")?;
        (rest, false)
    };
    let mut boundary = rest.len();
    while let Some(position) = rest[..boundary].rfind("test ") {
        let name = rest[position + "test ".len()..].trim();
        if plausible_row_name(name) {
            return Some((name.to_string(), failed));
        }
        boundary = position;
    }
    None
}

/// A recovered boundary must carry a test identity, not any word after
/// `test `. Ordinary rows are `path::to::test`; doctests are
/// `file.rs - description`. An implausible name rejects the boundary and the
/// search falls back to the previous `test ` occurrence.
fn plausible_row_name(name: &str) -> bool {
    if name.contains("::") {
        return true;
    }
    match name.split_once(" - ") {
        Some((file, description)) => {
            file.ends_with(".rs")
                && !file.is_empty()
                && !file.contains([' ', ':'])
                && !description.is_empty()
        }
        None => false,
    }
}

/// A row whose outcome was pushed to a later line by a child process that
/// writes to the same log, such as
/// `test a::b ... error: Unrecognized option` followed by a lone `ok`.
///
/// The row is an error until its outcome arrives, and `error` is that entry.
/// Nothing here trusts the lone word: a child that printed its own `ok` over a
/// failed test makes the harness totals contradict the observed rows, which is
/// still incomplete evidence.
struct SplitRow {
    name: String,
    error: usize,
}

fn split_row_name(line: &str) -> Option<String> {
    let (name, _) = line.strip_prefix("test ")?.split_once(" ... ")?;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn bare_outcome(line: &str) -> Option<bool> {
    match line {
        "ok" => Some(false),
        "FAILED" => Some(true),
        _ => None,
    }
}

/// Admit Cargo test headers, keeping artifact hashes as identity. Absolute
/// artifact directories and platform separators/extensions are presentation;
/// the basename is the exact compiled artifact shared by the two executions.
/// A changed hash must not borrow observations from another build or package.
fn running_target(line: &str) -> Option<TargetIdentity> {
    if let Some(name) = line.strip_prefix("Doc-tests ") {
        return valid_target_name(name).then(|| TargetIdentity {
            kind: TargetKind::DocTest,
            source: String::new(),
            artifact: name.to_string(),
        });
    }
    let (kind, rest) = if let Some(rest) = line.strip_prefix("Running unittests ") {
        (TargetKind::Unit, rest)
    } else {
        (TargetKind::Integration, line.strip_prefix("Running ")?)
    };
    let (source, binary) = rest.rsplit_once(" (")?;
    let binary = binary.strip_suffix(')')?;
    let windows = binary.ends_with(".exe");
    if !windows && (source.contains('\\') || binary.contains('\\')) {
        return None;
    }
    let source = source.replace('\\', "/");
    if !source.ends_with(".rs")
        || source
            .split('/')
            .any(|part| part.is_empty() || part == ".." || part == ".")
        || source.contains(':')
    {
        return None;
    }
    let binary = binary.replace('\\', "/");
    let artifact = binary.rsplit('/').next()?;
    let artifact = artifact.strip_suffix(".exe").unwrap_or(artifact);
    let (stem, hash) = artifact.rsplit_once('-')?;
    if !valid_target_name(stem)
        || hash.len() != 16
        || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(TargetIdentity {
        kind,
        source,
        artifact: artifact.to_string(),
    })
}

fn valid_target_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Why each reported test failed, per run, so the verdict stays readable
/// when the job log is truncated or its artifacts are unreachable. A failed
/// test with no captured block is said to have none, never left blank.
fn render_failure_reasons(out: &mut String, first: &RunOutcome, second: &RunOutcome) {
    // Observations remain diagnostic evidence even when the pair is unusable
    // for a cross-run verdict. Do not lose the reason with the verdict gate.
    let reported: BTreeSet<&TestIdentity> =
        first.failed.iter().chain(second.failed.iter()).collect();
    if reported.is_empty() {
        return;
    }
    out.push_str("### Failure reasons\n\n");
    for name in reported.iter().copied().take(MAX_EVIDENCE_LINES) {
        out.push_str(&format!("- `{}`\n", evidence_excerpt(&name.to_string())));
        for (label, outcome) in [("Run 1", first), ("Run 2", second)] {
            if !outcome.failed.contains(name) {
                continue;
            }
            let reason = outcome
                .reasons
                .get(name)
                .map_or("no failure block captured", String::as_str);
            out.push_str(&format!("  - {label}: {}\n", evidence_excerpt(reason)));
        }
    }
    let omitted = reported.len().saturating_sub(MAX_EVIDENCE_LINES);
    if omitted > 0 {
        out.push_str(&format!(
            "- {omitted} additional failed subjects omitted ({} total).\n",
            reported.len()
        ));
    }
    out.push('\n');
}

// Keep diagnostic presentation bounded without discarding parsed evidence.
// Unicode scalar counts avoid cutting a UTF-8 code point in a long raw header.
const MAX_EVIDENCE_LINES: usize = 20;
const MAX_EVIDENCE_CHARS: usize = 240;

fn evidence_excerpt(text: &str) -> String {
    let plain = strip_ansi(text);
    let mut chars = plain.chars();
    let mut excerpt: String = chars
        .by_ref()
        .take(MAX_EVIDENCE_CHARS)
        .map(|ch| if ch == '`' { '\'' } else { ch })
        .collect();
    if chars.next().is_some() {
        excerpt.push_str("… [truncated]");
    }
    excerpt
}

fn render(first: &RunOutcome, second: &RunOutcome) -> String {
    let mut out = String::from("### Run states\n\n");
    for (label, outcome) in [("Run 1", first), ("Run 2", second)] {
        let status = match outcome.exit_status {
            Some(code) => format!("cargo exit {code}"),
            None => "cargo exit unknown".to_string(),
        };
        out.push_str(&format!(
            "- {label}: `{}` ({status})\n",
            outcome.state.label()
        ));
    }
    out.push('\n');

    if !first.state.is_usable() || !second.state.is_usable() {
        out.push_str("**Evidence failure.** At least one run did not produce a usable log and exit status, so no verdict can be derived. This is reported as a workflow failure, not as a pass — a lane that goes green without evidence is worse than no lane. A zero exit status over a log that does not show a test run counts as `incomplete_evidence`, not as clean.\n\n");
    }
    if first.state == RunState::CompileOrHarnessFailure
        || second.state == RunState::CompileOrHarnessFailure
    {
        out.push_str("**Infrastructure failure.** A run exited non-zero with no parsed test failure, which indicates a compile, link, harness, or runner problem rather than a product regression.\n\n");
    }

    if !first.provenance_errors.is_empty() || !second.provenance_errors.is_empty() {
        out.push_str("### Provenance errors\n\n");
        for (label, outcome) in [("Run 1", first), ("Run 2", second)] {
            for error in outcome.provenance_errors.iter().take(MAX_EVIDENCE_LINES) {
                out.push_str(&format!(
                    "- {label} provenance: {}\n",
                    evidence_excerpt(error)
                ));
            }
            let omitted = outcome
                .provenance_errors
                .len()
                .saturating_sub(MAX_EVIDENCE_LINES);
            if omitted > 0 {
                out.push_str(&format!(
                    "- {label}: {omitted} additional provenance errors omitted ({} total).\n",
                    outcome.provenance_errors.len()
                ));
            }
        }
        out.push('\n');
    }
    out.push_str("### Verdicts\n\n");
    let mut verdicts: BTreeMap<&'static str, Vec<TestIdentity>> = BTreeMap::new();
    if first.state.is_usable() && second.state.is_usable() {
        let candidates: BTreeSet<&TestIdentity> =
            first.failed.iter().chain(second.failed.iter()).collect();
        for name in candidates {
            if let Some(verdict) = classify(first.observe(name), second.observe(name)) {
                verdicts
                    .entry(verdict.label())
                    .or_default()
                    .push(name.clone());
            }
        }
    }

    if verdicts.is_empty() {
        if first.state.is_usable() && second.state.is_usable() {
            out.push_str("No test failed in either run.\n\n");
        } else {
            out.push_str("No verdict: see the evidence failure above.\n\n");
        }
    }

    for (label, explanation) in [
        (
            "repeated_failure",
            "Failed in both runs. Reproduced twice; a shared race can also reproduce twice, so this is not yet demonstrated to be deterministic.",
        ),
        (
            "unstable",
            "Failed in one run and observed passing in the other. Confirm in isolation before filing as a defect.",
        ),
        (
            "masked_unknown",
            "Failed in one run and never observed in the other, so it cannot be classified. A test absent from a log was not observed passing.",
        ),
    ] {
        let Some(names) = verdicts.get(label) else {
            continue;
        };
        out.push_str(&format!(
            "**{label} ({})** — {explanation}\n\n",
            names.len()
        ));
        for name in names.iter().take(MAX_EVIDENCE_LINES) {
            out.push_str(&format!("- `{}`\n", evidence_excerpt(&name.to_string())));
        }
        let omitted = names.len().saturating_sub(MAX_EVIDENCE_LINES);
        if omitted > 0 {
            out.push_str(&format!(
                "- {omitted} additional {label} subjects omitted ({} total).\n",
                names.len()
            ));
        }
        out.push('\n');
    }

    render_failure_reasons(&mut out, first, second);

    out.push_str("### Release-seam controls (#3922)\n\n");
    out.push_str("Native Windows proof for release seams. A failure here is advisory like any test; an unobserved control fails this lane. `run_refused` marks a run this lane refused: nothing in such a run is credited, and the row says nothing about whether the seam has native proof, because a refused run cannot establish that either way.\n\n");
    out.push_str("| Seam | Issue | Control | Run 1 | Run 2 |\n|---|---|---|---|---|\n");
    for control in RELEASE_SEAM_CONTROLS {
        out.push_str(&format!(
            "| {} | {} | `{}` | {} | {} |\n",
            control.seam,
            control.issue,
            control.test,
            observation_label(first, control_identity(first, second, control).as_ref()),
            observation_label(second, control_identity(first, second, control).as_ref())
        ));
    }
    out.push('\n');

    out.push_str("### Targets reached\n\n");
    out.push_str("Recorded because a compile or harness failure can still stop a run before later targets. With `--no-fail-fast` an ordinary test failure no longer hides them.\n\n");
    for (label, outcome) in [("Run 1", first), ("Run 2", second)] {
        let targets = if outcome.targets.is_empty() {
            "none reported".to_string()
        } else {
            outcome
                .targets
                .iter()
                .take(MAX_EVIDENCE_LINES)
                .map(|target| evidence_excerpt(&target.to_string()))
                .collect::<Vec<_>>()
                .join(", ")
        };
        out.push_str(&format!("- {label}: {targets}\n"));
        let omitted = outcome.targets.len().saturating_sub(MAX_EVIDENCE_LINES);
        if omitted > 0 {
            out.push_str(&format!(
                "  - {omitted} additional targets omitted ({} total).\n",
                outcome.targets.len()
            ));
        }
        for header in outcome.raw_headers.iter().take(MAX_EVIDENCE_LINES) {
            out.push_str(&format!(
                "  - Header text: `{}`\n",
                evidence_excerpt(header)
            ));
        }
        let omitted = outcome.raw_headers.len().saturating_sub(MAX_EVIDENCE_LINES);
        if omitted > 0 {
            out.push_str(&format!(
                "  - {omitted} additional raw headers omitted ({} total).\n",
                outcome.raw_headers.len()
            ));
        }
    }
    out.push('\n');

    out.push_str("### Totals\n\n");
    for (label, outcome) in [("Run 1", first), ("Run 2", second)] {
        if outcome.results.is_empty() {
            out.push_str(&format!("- {label}: no `test result:` line\n"));
            continue;
        }
        out.push_str(&format!(
            "- {label}: observed {} pass, {} fail across {} reported result line(s)\n",
            outcome.passed.len(),
            outcome.failed.len(),
            outcome.results.len()
        ));
    }
    out.push_str("\nTest outcomes here are advisory and do not gate merges (#2393). Missing evidence is not advisory and fails this lane.\n");
    out
}

#[cfg(test)]
mod tests {
    fn packaged_temp_wiring_is_complete(workflow: &str) -> bool {
        let lines = workflow.lines().map(str::trim).collect::<Vec<_>>();
        [
            "$env:CARGO_TEMP_CONFIG = Join-Path $temp 'cargo-package-config.toml'",
            "$env:CARGO_TARGET_DIR = Join-Path $temp 'cargo-target'",
            "$env:TEMP = $env:CARGO_TEMP_DIR",
            "$env:TMP = $env:CARGO_TEMP_DIR",
            "$env:TMPDIR = $env:CARGO_TEMP_DIR",
            "\"CARGO_TEMP_CONFIG=$env:CARGO_TEMP_CONFIG\" >> $env:GITHUB_ENV",
            "\"CARGO_TARGET_DIR=$env:CARGO_TARGET_DIR\" >> $env:GITHUB_ENV",
            "\"TEMP=$env:TEMP\" >> $env:GITHUB_ENV",
            "\"TMP=$env:TMP\" >> $env:GITHUB_ENV",
            "\"TMPDIR=$env:TMPDIR\" >> $env:GITHUB_ENV",
        ]
        .iter()
        .all(|required| lines.iter().any(|line| line.contains(required)))
    }

    /// Lines the packaged lane needs so that the crate it installs is the
    /// publish-stage archive of the candidate (#14198), bound to this run's
    /// rehearsal receipt. Each one is load-bearing: see
    /// `packaged_qualification_stage_contract_rejects_each_missing_binding`.
    const PACKAGED_STAGE_BINDINGS: [&str; 15] = [
        "New-Item -ItemType Directory -Force -Path 'target' | Out-Null",
        "cargo --config $env:CARGO_TEMP_CONFIG xtask publish-dry-run",
        "if ($LASTEXITCODE -ne 0) { throw \"publish-stage packaging failed with exit $LASTEXITCODE\" }",
        "if ($publishReceipt.verification -ne 'packaged-check-passed') { throw",
        "if ($publishReceipt.stage_commit -ne $env:CANDIDATE_SHA.ToLowerInvariant()) { throw",
        "if ($publishReceipt.ripr_sha256 -ne $crateHash) { throw",
        "if ($publishReceipt.contract_sha256 -ne $contractHash) { throw",
        "Copy-Item -LiteralPath $publishReceiptPath -Destination (Join-Path $root 'publish-receipt.json')",
        // The install step takes exactly the archives the receipt named and
        // installs what it extracted from them, never a checkout path.
        "\"RIPR_STAGE_CRATE=$($crate.FullName)\" >> $env:GITHUB_ENV",
        "$crate = Get-Item $env:RIPR_STAGE_CRATE; $contractCrate = Get-Item $env:RIPR_STAGE_CONTRACT_CRATE",
        "if ($publishReceipt.ripr_sha256 -ne $crateHash -or $publishReceipt.contract_sha256 -ne $contractHash) { throw",
        "$packageRoot = Join-Path $env:QUAL_TEMP_ROOT 'crate-source'",
        "tar -xf $crate.FullName -C $packageRoot",
        "$packageDir = Get-Item (Join-Path $packageRoot \"ripr-$env:RIPR_PACKAGED_VERSION\")",
        "$contractPatch = \"patch.crates-io.ripr-contract.path='$($contractDir.FullName)'\"",
    ];

    const PACKAGED_STAGE_VERSION_BINDING: &str = "if ($LASTEXITCODE -ne 0 -or \"$reportedVersion\" -notmatch [regex]::Escape($env:CANDIDATE_SHA.ToLowerInvariant())) { throw";

    /// The packaged lane installs the publish-stage archive: every binding is
    /// present, in workflow order, before the install, and nothing packages the
    /// checkout's own crate.
    fn packaged_stage_contract(workflow: &str) -> Result<(), String> {
        let lines = workflow
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect::<Vec<_>>();
        let install = lines
            .iter()
            .position(|line| line.contains(" install --target-dir"))
            .ok_or_else(|| "workflow must install the extracted crate".to_string())?;
        let mut previous = None;
        for binding in PACKAGED_STAGE_BINDINGS {
            let at = lines
                .iter()
                .position(|line| line.contains(binding))
                .ok_or_else(|| format!("workflow must contain {binding:?}"))?;
            if at >= install {
                return Err(format!("{binding:?} must precede the install"));
            }
            if previous.is_some_and(|before| at <= before) {
                return Err(format!("{binding:?} is out of order"));
            }
            previous = Some(at);
        }
        let install_tokens = lines[install].split_whitespace().collect::<Vec<_>>();
        if !install_tokens
            .windows(2)
            .any(|pair| pair == ["--config", "$contractPatch"])
        {
            return Err("install must resolve ripr-contract from the packaged crate".to_string());
        }
        if !install_tokens.contains(&"--locked") {
            return Err("install must keep the packaged lockfile".to_string());
        }
        // The stage marker makes the build report the plain commit; a binary
        // that does not name the candidate was not built from its stage.
        let reported = lines
            .iter()
            .position(|line| line.contains(PACKAGED_STAGE_VERSION_BINDING))
            .ok_or_else(|| format!("workflow must contain {PACKAGED_STAGE_VERSION_BINDING:?}"))?;
        if reported <= install {
            return Err("the installed binary must be asked for its commit".to_string());
        }
        // `cargo package` from the checkout produces the unstripped crate the
        // release never uploads; only the stage producer may package.
        if let Some(bare) = lines.iter().find(|line| {
            let tokens = line.split_whitespace().collect::<Vec<_>>();
            tokens.first() == Some(&"cargo") && tokens.contains(&"package")
        }) {
            return Err(format!("workflow must not package the checkout: {bare:?}"));
        }
        Ok(())
    }

    use super::*;

    fn isolated_log(row: &str, result: &str) -> String {
        format!(
            "Running unittests src/lib.rs (target/debug/deps/ripr-0000000000000001.exe)\nrunning 1 test\ntest {NESTED_ALIAS_TEST} ... {row}\n{result}\n"
        )
    }

    fn expect_isolated_evidence_failure(
        observed: IsolatedObservation,
        label: &str,
    ) -> Result<(), String> {
        if matches!(&observed, IsolatedObservation::EvidenceFailure(_)) {
            Ok(())
        } else {
            Err(format!(
                "{label}: expected evidence failure, got {observed:?}"
            ))
        }
    }

    #[test]
    fn isolated_summary_accepts_one_exact_named_pass_and_reports_named_failure()
    -> Result<(), String> {
        let pass = isolated_log(
            "ok",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 6032 filtered out; finished in 0.01s",
        );
        let expected_pass = IsolatedObservation::Pass {
            status: 0,
            result: "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 6032 filtered out; finished in 0.01s"
                .to_string(),
        };
        let actual_pass = classify_isolated(Some(&pass), Some("0\n"));
        if actual_pass != expected_pass {
            return Err(format!(
                "exact named pass: expected {expected_pass:?}, got {actual_pass:?}"
            ));
        }
        let fail = isolated_log(
            "FAILED",
            "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 6032 filtered out; finished in 0.01s",
        );
        let actual_fail = classify_isolated(Some(&fail), Some("101\n"));
        if !matches!(
            &actual_fail,
            IsolatedObservation::TestFailure { status: 101, .. }
        ) {
            return Err(format!(
                "named test failure should be distinct: {actual_fail:?}"
            ));
        }
        expect_isolated_evidence_failure(
            classify_isolated(Some(&fail), Some("0")),
            "failed row with zero exit",
        )?;
        Ok(())
    }

    #[test]
    fn isolated_summary_refuses_missing_or_fake_observations() -> Result<(), String> {
        let pass = isolated_log(
            "ok",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 6032 filtered out; finished in 0.01s",
        );
        for (label, log, status) in [
            ("missing log", None, Some("0")),
            ("missing status", Some(pass.as_str()), None),
            ("invalid status", Some(pass.as_str()), Some("not-an-exit")),
            (
                "pass row with nonzero exit",
                Some(pass.as_str()),
                Some("101"),
            ),
        ] {
            expect_isolated_evidence_failure(classify_isolated(log, status), label)?;
        }
        let wrong_total = isolated_log(
            "ok",
            "test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 6032 filtered out; finished in 0.01s",
        );
        let duplicate_result = format!(
            "{pass}test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 6032 filtered out; finished in 0.01s\n"
        );
        let duplicate_row = pass.replace(
            "test result:",
            &format!("test {NESTED_ALIAS_TEST} ... ok\ntest result:"),
        );
        let extra_test = pass.replace("test result:", "test unrelated::test ... ok\ntest result:");
        let no_target = pass.replacen(
            "Running unittests src/lib.rs (target/debug/deps/ripr-0000000000000001.exe)\n",
            "",
            1,
        );
        let wrong_target = pass.replace("ripr-0000000000000001.exe", "xtask-0000000000000001.exe");
        let truncated_total = isolated_log("ok", "test result: ok. 1 passed; 0 failed;");
        let missing_counts = isolated_log(
            "ok",
            "test result: ok. 1 passed; 0 failed; 6032 filtered out; finished in 0.01s",
        );
        let nonnumeric_filtered = isolated_log(
            "ok",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; many filtered out; finished in 0.01s",
        );
        let missing_duration = isolated_log(
            "ok",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 6032 filtered out",
        );
        let nonnumeric_duration = isolated_log(
            "ok",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 6032 filtered out; finished in later",
        );
        for (label, log) in [
            ("wrong total", wrong_total),
            ("duplicate result", duplicate_result),
            ("duplicate named row", duplicate_row),
            ("extra test", extra_test),
            ("missing target", no_target),
            ("wrong target", wrong_target),
            ("truncated total", truncated_total),
            ("missing counts", missing_counts),
            ("nonnumeric filtered", nonnumeric_filtered),
            ("missing duration", missing_duration),
            ("nonnumeric duration", nonnumeric_duration),
        ] {
            expect_isolated_evidence_failure(classify_isolated(Some(&log), Some("0")), label)?;
        }
        Ok(())
    }

    /// Real bytes from a Windows lane run (#2393): cargo's `Running` lines are
    /// ANSI-coloured because CI sets `CARGO_TERM_COLOR: always`, libtest's are
    /// not. Copied verbatim, because synthetic uncoloured fixtures hid a parser
    /// gap that only real runner output exposed.
    const REAL_RUNNER_LOG: &str = concat!(
        "\u{1b}[1m\u{1b}[92m     Running\u{1b}[0m unittests src\\lib.rs (target\\debug\\deps\\ripr-b675962642118180.exe)\n",
        "test some::alpha ... ok\n",
        "test result: ok. 3777 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 16.15s\n",
        "\u{1b}[1m\u{1b}[92m     Running\u{1b}[0m tests\\lsp_lifecycle.rs (target\\debug\\deps\\lsp_lifecycle-d7f865dad16cc0c7.exe)\n",
        "test compat_journey_collect_workspace_status_over_real_wire ... FAILED\n",
        "test result: FAILED. 25 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 15.30s\n",
    );

    fn target(source: &str, artifact: &str) -> TargetIdentity {
        TargetIdentity {
            kind: if source.starts_with("tests/") {
                TargetKind::Integration
            } else {
                TargetKind::Unit
            },
            source: source.to_string(),
            artifact: artifact.to_string(),
        }
    }

    fn subject(name: &str) -> TestIdentity {
        TestIdentity {
            target: target("src/lib.rs", "ripr-0000000000000001"),
            name: name.to_string(),
        }
    }

    fn outcome(state: RunState, failed: &[&str], passed: &[&str]) -> RunOutcome {
        RunOutcome {
            state,
            exit_status: Some(if failed.is_empty() { 0 } else { 101 }),
            failed: failed.iter().map(|name| subject(name)).collect(),
            passed: passed.iter().map(|name| subject(name)).collect(),
            targets: vec![subject("").target],
            results: vec!["test result: FAILED. 1 passed; 1 failed".to_string()],
            reasons: BTreeMap::new(),
            provenance_errors: Vec::new(),
            raw_headers: Vec::new(),
        }
    }

    #[test]
    fn bounded_provenance_rendering_retains_complete_parse_state() -> Result<(), String> {
        let mut log = (0..1000)
            .map(|index| format!("Running malformed_{index}\ntest orphan_{index} ... ok\n"))
            .collect::<String>();
        log.push_str("test result: ok. 1000 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n");
        let parsed = load_synthetic(&log)?;
        assert_eq!(parsed.state, RunState::IncompleteEvidence);
        // Each header and row is invalid; the orphan completion additionally
        // lacks an owner and contradicts the zero admitted outcomes.
        assert_eq!(parsed.provenance_errors.len(), 2002);
        assert_eq!(parsed.raw_headers.len(), 1000);
        assert_eq!(parsed.raw_headers[999], "Running malformed_999");
        assert_eq!(
            parsed.provenance_errors[1999],
            "test without an admitted target: orphan_999"
        );
        assert!(parsed.passed.is_empty() && parsed.failed.is_empty());
        assert_eq!(parsed.results.len(), 1);
        let rendered = render(&parsed, &parsed);
        assert!(rendered.contains("### Provenance errors\n"));
        for label in ["Run 1", "Run 2"] {
            assert_eq!(
                rendered.matches(&format!("- {label} provenance:")).count(),
                20
            );
            assert!(rendered.contains(&format!(
                "- {label}: 1982 additional provenance errors omitted (2002 total)."
            )));
        }
        assert_eq!(rendered.matches("  - Header text:").count(), 40);
        assert_eq!(
            rendered
                .matches("980 additional raw headers omitted (1000 total).")
                .count(),
            2
        );
        assert_eq!(
            rendered
                .matches("observed 0 pass, 0 fail across 1 reported result line(s)")
                .count(),
            2
        );
        assert!(rendered.contains("No verdict: see the evidence failure above."));
        Ok(())
    }

    #[test]
    fn provenance_display_counts_only_unrendered_entries() {
        for count in [0usize, 20, 21] {
            let mut parsed = outcome(RunState::IncompleteEvidence, &[], &[]);
            parsed.provenance_errors = (0..count).map(|index| format!("error_{index}")).collect();
            parsed.raw_headers = (0..count).map(|index| format!("header_{index}")).collect();
            let rendered = render(&parsed, &parsed);
            assert_eq!(rendered.contains("### Provenance errors\n"), count > 0);
            assert_eq!(
                rendered.matches("- Run 1 provenance:").count(),
                count.min(20)
            );
            assert_eq!(
                rendered.matches("  - Header text:").count(),
                count.min(20) * 2
            );
            assert_eq!(
                rendered.contains("additional provenance errors omitted"),
                count > 20
            );
            assert_eq!(
                rendered.contains("additional raw headers omitted"),
                count > 20
            );
            if count == 21 {
                assert_eq!(
                    rendered
                        .matches("1 additional provenance errors omitted (21 total).")
                        .count(),
                    2
                );
                assert_eq!(
                    rendered
                        .matches("1 additional raw headers omitted (21 total).")
                        .count(),
                    2
                );
            }
            assert!(!rendered.contains("[truncated]"));
        }
    }

    #[test]
    fn provenance_display_preserves_unicode_at_the_exact_scalar_bound() {
        for count in [239usize, 240, 241] {
            let raw = format!("\u{1b}[31m{}\u{1b}[0m", "🦀".repeat(count));
            let mut parsed = outcome(RunState::IncompleteEvidence, &[], &[]);
            parsed.provenance_errors.push(strip_ansi(&raw));
            parsed.raw_headers.push(raw.clone());
            let rendered = render(&parsed, &parsed);
            let expected =
                "🦀".repeat(count.min(240)) + if count > 240 { "… [truncated]" } else { "" };
            assert!(rendered.contains(&format!("- Run 1 provenance: {expected}\n")));
            assert!(rendered.contains(&format!("  - Header text: `{expected}`\n")));
            assert_eq!(parsed.raw_headers, vec![raw]);
            assert_eq!(parsed.provenance_errors[0].chars().count(), count);
            assert!(!rendered.contains('\u{fffd}'));
        }
    }

    #[test]
    fn bounded_target_presentation_retains_full_admitted_identity() -> Result<(), String> {
        let source = format!("tests/{}OWNED_TAIL.rs", "🦀界é".repeat(400));
        let log = format!(
            "Running {source} (target/debug/deps/unicode-1111111111111111.exe)\nrunning 1 test\ntest long_source ... FAILED\nfailures:\n---- long_source stdout ----\nError: retained reason\nfailures:\n    long_source\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
        );
        let parsed = load_synthetic(&log)?;
        assert_eq!(parsed.state, RunState::NonZeroWithObservedTestFailures);
        assert!(parsed.provenance_errors.is_empty());
        assert_eq!(parsed.targets.len(), 1);
        assert_eq!(parsed.targets[0].source, source);
        let expected = TestIdentity {
            target: target(&source, "unicode-1111111111111111"),
            name: "long_source".to_string(),
        };
        assert!(parsed.failed.contains(&expected));
        assert_eq!(
            parsed.reasons.get(&expected).map(String::as_str),
            Some("Error: retained reason")
        );
        assert!(parsed.raw_headers[0].contains("OWNED_TAIL.rs"));
        let rendered = render(&parsed, &parsed);
        assert!(!rendered.contains("OWNED_TAIL"));
        assert!(rendered.contains("**repeated_failure (1)**"));
        assert_eq!(
            rendered
                .matches("observed 0 pass, 1 fail across 1 reported result line(s)")
                .count(),
            2
        );
        Ok(())
    }

    #[test]
    fn bounded_failure_lists_keep_distinct_full_keys_and_each_reason() -> Result<(), String> {
        let mut log = format!("{XTASK_HEADER}running 26 tests\n");
        for index in 0..26 {
            log.push_str(&format!(
                "test {}_{index:02} ... FAILED\n",
                "界".repeat(300)
            ));
        }
        log.push_str("failures:\n");
        for index in 0..26 {
            log.push_str(&format!(
                "---- {}_{index:02} stdout ----\nError: reason_{index:02}\n",
                "界".repeat(300)
            ));
        }
        log.push_str("failures:\ntest result: FAILED. 0 passed; 26 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n");
        let parsed = load_synthetic(&log)?;
        assert_eq!(parsed.state, RunState::NonZeroWithObservedTestFailures);
        assert_eq!(parsed.failed.len(), 26);
        assert_eq!(parsed.reasons.len(), 26);
        for index in 0..26 {
            let key = TestIdentity {
                target: target("src/main.rs", "xtask-1111111111111111"),
                name: format!("{}_{index:02}", "界".repeat(300)),
            };
            assert!(parsed.failed.contains(&key));
            assert_eq!(
                parsed.reasons.get(&key),
                Some(&format!("Error: reason_{index:02}"))
            );
        }
        let rendered = render(&parsed, &parsed);
        assert!(rendered.contains("**repeated_failure (26)**"));
        assert!(rendered.contains("6 additional repeated_failure subjects omitted (26 total)."));
        assert!(rendered.contains("6 additional failed subjects omitted (26 total)."));
        assert_eq!(rendered.matches("- `").count(), 40);
        assert!(rendered.contains("Run 1: Error: reason_19\n  - Run 2: Error: reason_19"));
        assert!(!rendered.contains("reason_20"));
        Ok(())
    }

    /// Real failure-section shapes from a Windows lane run: a returned
    /// `Error:`, a panic with its message on the next line, and a block whose
    /// only content is printed output.
    const FAILURE_SECTION_LOG: &str = concat!(
        "\u{1b}[1m\u{1b}[92m     Running\u{1b}[0m unittests src\\lib.rs (target\\debug\\deps\\ripr-0000000000000001.exe)\n",
        "test a::returns_error ... FAILED\n",
        "test b::panics ... FAILED\n",
        "test c::prints_only ... FAILED\n",
        "test d::passes ... ok\n",
        "\n",
        "failures:\n",
        "\n",
        "---- a::returns_error stdout ----\n",
        "some progress output\n",
        "Error: \"descendant PID marker: marker not written\"\n",
        "---- b::panics stdout ----\n",
        "\n",
        "thread 'b::panics' (5684) panicked at crates\\ripr\\src\\b.rs:263:5:\n",
        "expected command to succeed\n",
        "stdout:\n",
        "{\n",
        "---- c::prints_only stdout ----\n",
        "only this line\n",
        "\n",
        "failures:\n",
        "    a::returns_error\n",
        "\n",
        "test result: FAILED. 1 passed; 3 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.00s\n",
    );

    #[test]
    fn failure_blocks_yield_the_most_explanatory_reason() {
        let outcome = parse_log(FAILURE_SECTION_LOG);
        assert_eq!(
            outcome
                .reasons
                .get(&subject("a::returns_error"))
                .map(String::as_str),
            Some("Error: \"descendant PID marker: marker not written\""),
        );
        assert_eq!(
            outcome
                .reasons
                .get(&subject("b::panics"))
                .map(String::as_str),
            Some("panicked at crates\\ripr\\src\\b.rs:263:5: expected command to succeed"),
        );
        assert_eq!(
            outcome
                .reasons
                .get(&subject("c::prints_only"))
                .map(String::as_str),
            Some("only this line"),
        );
        assert!(!outcome.reasons.contains_key(&subject("d::passes")));
        assert_eq!(outcome.failed.len(), 3);
        assert_eq!(outcome.results.len(), 1);
    }

    #[test]
    fn an_unterminated_failure_block_does_not_swallow_later_targets() {
        let log = concat!(
            "     Running unittests src\\lib.rs (target\\debug\\deps\\ripr-0000000000000001.exe)\n",
            "test a::aborts ... FAILED\n",
            "failures:\n",
            "---- a::aborts stdout ----\n",
            "Error: \"harness aborted\"\n",
            "     Running tests\\later.rs (target\\debug\\deps\\later-0000000000000002.exe)\n",
            "test later::ok ... ok\n",
            "test result: ok. 1 passed; 0 failed\n",
        );
        let outcome = parse_log(log);
        assert_eq!(
            outcome.targets,
            vec![
                subject("").target,
                target("tests/later.rs", "later-0000000000000002")
            ]
        );
        assert!(outcome.passed.contains(&TestIdentity {
            target: target("tests/later.rs", "later-0000000000000002"),
            name: "later::ok".to_string()
        }));
        assert_eq!(
            outcome
                .reasons
                .get(&subject("a::aborts"))
                .map(String::as_str),
            Some("Error: \"harness aborted\""),
        );
    }

    #[test]
    fn a_long_reason_is_truncated_to_the_bound() {
        let long = format!("Error: \"{}\"", "x".repeat(MAX_REASON_CHARS * 2));
        let log = format!(
            "Running unittests src/lib.rs (target/debug/deps/ripr-0000000000000001.exe)\ntest a::long ... FAILED\nfailures:\n---- a::long stdout ----\n{long}\n"
        );
        let reason = parse_log(&log)
            .reasons
            .remove(&subject("a::long"))
            .unwrap_or_default();
        assert_eq!(reason.chars().count(), MAX_REASON_CHARS + 1);
        assert!(reason.ends_with('…'), "{reason}");
    }

    #[test]
    fn the_verdict_names_each_failure_reason_per_run() {
        let mut first = outcome(
            RunState::NonZeroWithObservedTestFailures,
            &["seam::flaky", "seam::silent"],
            &[],
        );
        first.reasons.insert(
            subject("seam::flaky"),
            "Error: \"marker `x` missing\"".to_string(),
        );
        let second = outcome(
            RunState::NonZeroWithObservedTestFailures,
            &["seam::silent"],
            &["seam::flaky"],
        );
        let rendered = render(&first, &second);
        assert!(rendered.contains("### Failure reasons"), "{rendered}");
        assert!(
            rendered.contains("- `unittests src/lib.rs (ripr-0000000000000001) :: seam::flaky`\n  - Run 1: Error: \"marker 'x' missing\"\n"),
            "{rendered}"
        );
        assert!(
            rendered.contains(
                "- `unittests src/lib.rs (ripr-0000000000000001) :: seam::silent`\n  - Run 1: no failure block captured\n  - Run 2: no failure block captured\n"
            ),
            "{rendered}"
        );
        let clean = outcome(RunState::CompletedClean, &[], &["seam::flaky"]);
        assert!(!render(&clean, &clean).contains("### Failure reasons"));
    }

    #[test]
    fn parses_ansi_coloured_runner_output_including_passes() {
        let parsed = parse_log(REAL_RUNNER_LOG);
        assert_eq!(
            parsed.targets,
            vec![
                target("src/lib.rs", "ripr-b675962642118180"),
                target("tests/lsp_lifecycle.rs", "lsp_lifecycle-d7f865dad16cc0c7")
            ]
        );
        assert!(parsed.failed.contains(&TestIdentity {
            target: target("tests/lsp_lifecycle.rs", "lsp_lifecycle-d7f865dad16cc0c7"),
            name: "compat_journey_collect_workspace_status_over_real_wire".to_string()
        }));
        assert!(
            parsed.passed.contains(&TestIdentity {
                target: target("src/lib.rs", "ripr-b675962642118180"),
                name: "some::alpha".to_string()
            }),
            "observed passes must be collected too: {:?}",
            parsed.passed
        );
        assert_eq!(parsed.results.len(), 2);
    }

    /// Run 41583153155 (nightly, 2026-11-03): the runner's deadline banner
    /// replays the "last output" tail, restating rows the log already counted.
    /// The replay is the runner speaking about the run; parsing it as
    /// observations manufactured a duplicate-identity provenance error that
    /// buried the real truncation signal and failed the lane as
    /// `incomplete_evidence`. The banner must end attribution, while the
    /// unfinished harness still reports its missing completion summary —
    /// a deadline-truncated log stays on the honest fail-closed path.
    #[test]
    fn a_runner_timeout_replay_is_not_reread_as_duplicate_observations() {
        let log = concat!(
            "\u{1b}[1m\u{1b}[92m     Running\u{1b}[0m tests\\hard_cut_admission_selftest.rs (target\\debug\\deps\\hard_cut_admission_selftest-793d5d62814b530a.exe)\n",
            "\n",
            "running 21 tests\n",
            "test release_cut_admission_self_test_passes ... ok\n",
            "test wrapper_admits_a_lockfile_pr_whose_listing_lacks_counts ... ok\n",
            "windows-advisory-run: TIMEOUT after 4200s running `cargo test --workspace --no-fail-fast -- --skip denies_creation`; process tree terminated\n",
            "windows-advisory-run: no test was reported running for over 60 seconds; last output:\n",
            "  release-cut-admission self-test: all controls passed\n",
            "  test wrapper_admits_a_lockfile_pr_whose_listing_lacks_counts ... ok\n",
            "  candidate-admission self-test: all controls passed\n",
        );
        let parsed = parse_log(log);
        let row = TestIdentity {
            target: target(
                "tests/hard_cut_admission_selftest.rs",
                "hard_cut_admission_selftest-793d5d62814b530a",
            ),
            name: "wrapper_admits_a_lockfile_pr_whose_listing_lacks_counts".to_string(),
        };
        assert!(
            !parsed
                .provenance_errors
                .iter()
                .any(|error| error.contains("duplicate test observation")),
            "the replayed tail must not reread as a second observation: {:?}",
            parsed.provenance_errors
        );
        assert!(
            parsed
                .provenance_errors
                .iter()
                .any(|error| error == "owning harness has no completion summary"),
            "the deadline-truncated harness stays an honest evidence failure: {:?}",
            parsed.provenance_errors
        );
        assert!(
            parsed.passed.contains(&row),
            "the child's own row is observed exactly once: {:?}",
            parsed.passed
        );
    }

    /// The suppression must be banner-gated, not indentation-gated: an
    /// indented row under an announced harness with no runner banner is an
    /// ordinary observation (nested harnesses indent child output), so it
    /// still parses and no banner ever silently truncates attribution here.
    #[test]
    fn an_indented_test_row_without_a_runner_banner_still_parses() {
        let parsed = parse_log(concat!(
            "\u{1b}[1m\u{1b}[92m     Running\u{1b}[0m unittests src\\lib.rs (target\\debug\\deps\\ripr-b675962642118180.exe)\n",
            "running 2 tests\n",
            "test some::alpha ... ok\n",
            "  test some::beta ... ok\n",
            "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 16.15s\n",
        ));
        assert!(
            parsed.provenance_errors.is_empty(),
            "{:?}",
            parsed.provenance_errors
        );
        assert!(parsed.passed.contains(&TestIdentity {
            target: target("src/lib.rs", "ripr-b675962642118180"),
            name: "some::beta".to_string(),
        }));
    }

    /// The rule this module exists for: a test absent from one run has not been
    /// observed passing, so it cannot be called a flake.
    #[test]
    fn absence_is_masked_unknown_not_unstable() {
        let first = outcome(RunState::NonZeroWithObservedTestFailures, &["x::y"], &[]);
        let second = outcome(RunState::CompletedClean, &[], &[]); // never reported x::y
        assert_eq!(
            classify(
                first.observe(&subject("x::y")),
                second.observe(&subject("x::y"))
            ),
            Some(Verdict::MaskedUnknown)
        );
        let rendered = render(&first, &second);
        assert!(rendered.contains("masked_unknown (1)"), "{rendered}");
        assert!(!rendered.contains("unstable ("), "{rendered}");
    }

    /// Only an explicitly observed pass on the other side makes a failure a flake.
    #[test]
    fn observed_pass_on_the_other_side_is_unstable() {
        let first = outcome(RunState::NonZeroWithObservedTestFailures, &["x::y"], &[]);
        let second = outcome(RunState::CompletedClean, &[], &["x::y"]);
        assert_eq!(
            classify(
                first.observe(&subject("x::y")),
                second.observe(&subject("x::y"))
            ),
            Some(Verdict::Unstable)
        );
        let rendered = render(&first, &second);
        assert!(rendered.contains("unstable (1)"), "{rendered}");
        assert!(!rendered.contains("masked_unknown ("), "{rendered}");
    }

    #[test]
    fn failing_twice_is_reported_as_repeated_not_deterministic() {
        let both = outcome(RunState::NonZeroWithObservedTestFailures, &["x::y"], &[]);
        assert_eq!(
            classify(
                both.observe(&subject("x::y")),
                both.observe(&subject("x::y"))
            ),
            Some(Verdict::RepeatedFailure)
        );
        let rendered = render(&both, &both);
        assert!(rendered.contains("repeated_failure (1)"), "{rendered}");
        assert!(
            !rendered.contains("deterministic platform defect"),
            "two samples do not establish determinism: {rendered}"
        );
    }

    #[test]
    fn non_zero_exit_without_parsed_failures_is_infrastructure() {
        let mut broken = outcome(RunState::CompileOrHarnessFailure, &[], &[]);
        broken.exit_status = Some(101);
        let clean = outcome(RunState::CompletedClean, &[], &["x::y"]);
        let rendered = render(&broken, &clean);
        assert!(rendered.contains("Infrastructure failure"), "{rendered}");
    }

    #[test]
    fn missing_evidence_renders_an_evidence_failure_and_no_pass_claim() {
        let missing = RunOutcome::missing(RunState::LogMissing);
        let clean = outcome(RunState::CompletedClean, &[], &["x::y"]);
        let rendered = render(&missing, &clean);
        assert!(rendered.contains("**Evidence failure.**"), "{rendered}");
        assert!(
            !rendered.contains("No test failed in either run."),
            "{rendered}"
        );
    }

    /// The hardest missing-evidence shape to read correctly: the logs parsed
    /// cleanly, so `### Totals` reports observed passes, but the captured exit
    /// status never arrived. Every number on the page looks like a clean run.
    /// The refusal has to survive that, or a reader skimming the totals would
    /// take an unverifiable run for a green one.
    #[test]
    fn pass_shaped_totals_still_refuse_a_verdict_when_the_status_is_missing() {
        let mut unverified = outcome(RunState::StatusMissing, &[], &["x::y"]);
        unverified.exit_status = None;
        let rendered = render(&unverified, &unverified);
        assert!(rendered.contains("**Evidence failure.**"), "{rendered}");
        assert!(
            rendered.contains("No verdict: see the evidence failure above."),
            "{rendered}"
        );
        assert!(
            !rendered.contains("No test failed in either run."),
            "pass-shaped totals must not be promoted to a clean verdict: {rendered}"
        );
        assert!(
            rendered.contains("observed 1 pass, 0 fail"),
            "the observed counts stay on the page; the banner is what refuses: {rendered}"
        );
    }

    /// `cargo test --workspace` builds every `test = true` example, and the
    /// summary requires each built target to have started. An example missing
    /// from the two unit commands therefore refuses the verdict every night,
    /// as `cargo_edit_report` did from 2026-12-23.
    #[test]
    fn both_unit_runs_name_every_tested_workspace_example() -> Result<(), String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let read = |path: &str| {
            std::fs::read_to_string(root.join(path)).map_err(|error| format!("{path}: {error}"))
        };
        let workspace = read("Cargo.toml")?;
        let members = workspace
            .split_once("members = [")
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(members, _)| members)
            .ok_or("the workspace manifest lists no members")?;
        let mut examples = Vec::new();
        for member in members.split('"').skip(1).step_by(2) {
            let manifest = read(&format!("{member}/Cargo.toml"))?;
            for table in manifest.split("[[example]]").skip(1) {
                let table = table.split("\n[").next().unwrap_or(table);
                if table.lines().any(|line| line.trim() == "test = true") {
                    let name = table
                        .lines()
                        .find_map(|line| line.trim().strip_prefix("name = \"")?.strip_suffix('"'))
                        .ok_or_else(|| format!("{member}: an example has no name"))?;
                    examples.push(name.to_string());
                }
            }
        }
        assert!(
            examples.iter().any(|name| name == "cargo_edit_report"),
            "{examples:?}"
        );
        let workflow = read(".github/workflows/windows-advisory.yml")?;
        for run in ["run1", "run2"] {
            let status = format!("--status target/windows-{run}.status -- cargo test ");
            let command = workflow
                .lines()
                .find(|line| line.contains(&status))
                .ok_or_else(|| format!("no unit command writes the {run} status"))?;
            for example in &examples {
                assert!(
                    command.contains(&format!("--example {example} ")),
                    "{run} does not select {example}"
                );
            }
        }
        Ok(())
    }

    /// The summarizer's refusal only protects the lane if a reader can see it.
    ///
    /// `run()` prints the rendered verdict and *then* returns an error for
    /// unusable evidence, so both halves travel the same pipe: the step's
    /// standard output carries the `**Evidence failure.**` banner and its exit
    /// status carries the failure. This binds the workflow side of that. A
    /// redirection operator on the command would consume `tee`'s standard
    /// output and leave the job log with a command echo and nothing else —
    /// which is the state issue #2393's lane was in until this step was
    /// changed — and a `|| true` or a `continue-on-error` would turn the
    /// refusal back into a green job.
    #[test]
    fn the_summarizer_verdict_reaches_the_job_log_and_its_refusal_is_not_suppressed() {
        let workflow = include_str!("../../.github/workflows/windows-advisory.yml");
        let mut checked = false;
        for command in workflow
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("cargo xtask windows-advisory-summary"))
        {
            checked = true;
            assert!(
                !command.contains('>'),
                "no redirection may divert the summarizer's stdout away from the job log: {command}"
            );
            assert!(
                command.contains("| tee target/windows-verdict.md"),
                "the verdict must still reach the artifact file: {command}"
            );
            assert!(
                command.contains(r#"| tee -a "$GITHUB_STEP_SUMMARY""#),
                "the verdict must still reach the step summary, appended not truncated: {command}"
            );
            assert!(
                !command.contains("|| true"),
                "an evidence failure must fail the step: {command}"
            );
        }
        assert!(checked, "the lane must invoke the summarizer");

        assert!(
            !workflow.contains("continue-on-error"),
            "test outcomes are advisory because the run steps exit 0, never because \
             a failure is swallowed; a continue-on-error would also swallow the \
             evidence refusal"
        );
    }

    /// #16036: the Rust-only (`--no-default-features`) tests are split into
    /// parts across jobs, and the feature-combination summary joins them. A
    /// part that runs but is not read, or is read but never produced, would
    /// let the joined `nofeatures-test` row claim a pass over tests it never
    /// saw. Bind the summary's part list to the integration matrix and to the
    /// status files the steps actually write.
    #[test]
    fn the_rust_only_test_parts_are_each_produced_and_joined() {
        let workflow = include_str!("../../.github/workflows/windows-advisory.yml");
        let matrix_parts: Vec<&str> = workflow
            .lines()
            .map(str::trim)
            .filter_map(|line| line.strip_prefix("- part: "))
            .collect();
        assert_eq!(
            matrix_parts,
            ["a-c", "d-o", "rest"],
            "the integration matrix is the split this test binds"
        );

        let command = workflow
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("cargo xtask windows-advisory-feature-rows "))
            .unwrap_or_default();
        let tokens: Vec<&str> = command.split_whitespace().collect();
        let parts: Vec<(&str, &str)> = tokens
            .windows(3)
            .filter(|window| window[0] == "--part")
            .map(|window| (window[1], window[2]))
            .collect();
        let mut expected = vec![
            (
                "nofeatures-test-unit".to_string(),
                "target/nofeatures-test-unit.status".to_string(),
            ),
            (
                "nofeatures-test-doc".to_string(),
                "target/nofeatures-test-doc.status".to_string(),
            ),
        ];
        expected.extend(matrix_parts.iter().map(|part| {
            (
                format!("nofeatures-test-{part}"),
                format!("target/integration/nofeatures-test-{part}.status"),
            )
        }));
        let parts: Vec<(String, String)> = parts
            .into_iter()
            .map(|(label, path)| (label.to_string(), path.to_string()))
            .collect();
        assert_eq!(
            parts, expected,
            "the summary must join the unit, doctest and every integration part: {command}"
        );
        assert!(
            command.contains("--join nofeatures-test ")
                && command.contains("| tee -a target/windows-verdict.md"),
            "the joined row must reach the verdict file: {command}"
        );

        for producer in [
            "--status target/nofeatures-test-unit.status",
            "--status target/nofeatures-test-doc.status",
            r#"--status "target/nofeatures-test-$PART.status""#,
            "target/nofeatures-test-${{ matrix.part }}.status",
        ] {
            assert!(
                workflow.contains(producer),
                "missing producer or upload `{producer}`"
            );
        }
        assert!(
            !workflow.contains("target/nofeatures-test.status"),
            "the unsplit step's status would be read as a row no step writes"
        );
    }

    fn feature_args(rows: &[(&str, &str, &str)]) -> Vec<String> {
        let mut args = argv(&["--join", "joined"]);
        for (flag, label, path) in rows {
            args.extend(argv(&[flag, label, path]));
        }
        args
    }

    /// #16036: a cut, unstarted or unreported step has no verdict; only a
    /// real non-zero exit is a failure.
    #[test]
    fn a_feature_row_separates_failure_from_missing_evidence() {
        assert_eq!(feature_row(Some("0\n")).0, FeatureRowState::Pass);
        assert_eq!(feature_row(Some("101\n")).0, FeatureRowState::Fail);
        assert_eq!(feature_row(Some("1")).0, FeatureRowState::Fail);
        for incomplete in [Some("124\n"), Some("127"), Some(""), Some("ok"), None] {
            assert_eq!(
                feature_row(incomplete).0,
                FeatureRowState::Incomplete,
                "{incomplete:?} is missing evidence, not a verdict"
            );
        }
        assert!(feature_row(Some("124")).1.contains("cut at its deadline"));
        assert!(feature_row(None).1.starts_with("not_run"));
    }

    /// A failure in one part outranks a part with no verdict, and a pass needs
    /// every part to have passed.
    #[test]
    fn the_joined_row_ranks_failure_over_missing_evidence_over_pass() {
        use FeatureRowState::{Fail, Incomplete, Pass};
        assert_eq!(join_feature_parts(&[Pass, Pass, Pass]).0, Pass);
        assert_eq!(join_feature_parts(&[Pass, Incomplete, Pass]).0, Incomplete);
        assert_eq!(join_feature_parts(&[Incomplete, Fail]).0, Fail);
        assert_eq!(join_feature_parts(&[Fail, Incomplete]).0, Fail);
        assert_eq!(join_feature_parts(&[Pass, Fail, Pass]).0, Fail);
        assert_eq!(
            join_feature_parts(&[]).0,
            Incomplete,
            "no parts is no evidence"
        );
    }

    #[test]
    fn feature_rows_render_in_order_with_the_join_after_the_last_part() -> Result<(), String> {
        let (join, parsed) = parse_feature_rows(&feature_args(&[
            ("--row", "check", "c.status"),
            ("--part", "unit", "u.status"),
            ("--part", "rest", "r.status"),
            ("--row", "all", "a.status"),
        ]))?;
        let statuses = [Some("0"), Some("0"), Some("124"), None];
        let rows: Vec<_> = parsed
            .into_iter()
            .zip(statuses)
            .map(|(row, status)| (row, status.map(str::to_string)))
            .collect();
        assert_eq!(
            render_feature_rows(&join, &rows),
            "- check: PASS\n\
             - unit: PASS\n\
             - rest: INCOMPLETE (cut at its deadline, exit 124; no test verdict)\n\
             - joined: INCOMPLETE (no part failed, but a part has no verdict; see its row)\n\
             - all: not_run (no status file)\n"
        );
        Ok(())
    }

    #[test]
    fn feature_rows_refuse_a_malformed_invocation() {
        for args in [
            argv(&["--part", "unit", "u.status"]),
            argv(&["--join", "joined", "--row", "check", "c.status"]),
            argv(&["--join", "joined", "--part", "unit"]),
            argv(&["--join", "joined", "--part", "unit", "--row"]),
            argv(&["--join", "a", "--join", "b", "--part", "unit", "u.status"]),
            argv(&["--join", "joined", "--part", "unit", "u.status", "--extra"]),
        ] {
            assert!(
                parse_feature_rows(&args).is_err(),
                "{args:?} must be refused"
            );
        }
    }

    fn control(test: &'static str) -> SeamControl {
        SeamControl {
            seam: "process",
            issue: "#3803",
            test,
            source: "crates/ripr/src/process_owner.rs",
            target: RIPR_LIB,
        }
    }

    /// #3922: an absent release-seam control is an evidence failure in each
    /// usable run, while a failing control stays advisory.
    #[test]
    fn an_unobserved_release_seam_control_is_an_evidence_failure() {
        let controls = [control("seam::observed"), control("seam::absent")];
        let first = outcome(
            RunState::NonZeroWithObservedTestFailures,
            &["seam::observed"],
            &["seam::absent"],
        );
        let second = outcome(RunState::CompletedClean, &[], &["seam::observed"]);

        let missing = unobserved_controls(&first, &second, &controls);
        assert_eq!(
            missing,
            vec![
                "run 2 did not observe process control `seam::absent` \
                 (#3803, defined in crates/ripr/src/process_owner.rs; test absent from its owning artifact)"
                    .to_string()
            ],
            "a failed control is observed; only the run that never reported one is refused"
        );

        let both = outcome(
            RunState::CompletedClean,
            &[],
            &["seam::observed", "seam::absent"],
        );
        assert!(unobserved_controls(&both, &both, &controls).is_empty());
    }

    /// An unusable run is refused once for itself, not again per control.
    #[test]
    fn an_unusable_run_is_not_double_reported_per_control() {
        let controls = [control("seam::absent")];
        let missing = RunOutcome::missing(RunState::LogMissing);
        let clean = outcome(RunState::CompletedClean, &[], &["seam::absent"]);
        assert!(unobserved_controls(&missing, &clean, &controls).is_empty());
    }

    #[test]
    fn the_verdict_reports_each_release_seam_control_per_run() -> Result<(), String> {
        let [first_control, second_control, ..] = RELEASE_SEAM_CONTROLS else {
            return Err("the lane must watch at least two release-seam controls".to_string());
        };
        let first = outcome(
            RunState::NonZeroWithObservedTestFailures,
            &[first_control.test],
            &[],
        );
        let second = outcome(RunState::CompletedClean, &[], &[first_control.test]);
        let rendered = render(&first, &second);
        assert!(
            rendered.contains(&format!(
                "| {} | {} | `{}` | FAILED | pass |",
                first_control.seam, first_control.issue, first_control.test
            )),
            "{rendered}"
        );
        assert!(
            rendered.contains(&format!(
                "`{}` | not_observed | not_observed |",
                second_control.test
            )),
            "{rendered}"
        );
        let unusable = RunOutcome::missing(RunState::StatusMissing);
        assert!(
            render(&unusable, &second)
                .contains(&format!("`{}` | run_refused | pass |", first_control.test))
        );
        Ok(())
    }

    /// A refused run is not a missing seam.
    ///
    /// The refused run's own log observed the control passing. What the lane
    /// refuses is the run, so the row has to say that; `no_evidence` claimed
    /// the seam had no native Windows proof, which is the one thing a refused
    /// run cannot establish. A usable run that never observed the control
    /// still says `not_observed`, and that claim is kept.
    #[test]
    fn a_refused_run_is_not_reported_as_a_missing_native_proof() -> Result<(), String> {
        let [control, ..] = RELEASE_SEAM_CONTROLS else {
            return Err("the lane must watch at least one release-seam control".to_string());
        };
        let refused = outcome(RunState::StatusMissing, &[], &[control.test]);
        assert!(
            !refused.state.is_usable(),
            "the fixture run must be one this lane refuses"
        );
        let rendered = render(&refused, &refused);
        assert!(
            rendered.contains(&format!("`{}` | run_refused | run_refused |", control.test)),
            "{rendered}"
        );
        assert!(
            !rendered.contains("no_evidence"),
            "a refused run must not claim the seam has no native proof: {rendered}"
        );

        let usable = outcome(RunState::CompletedClean, &[], &[]);
        assert!(
            render(&usable, &usable).contains(&format!(
                "`{}` | not_observed | not_observed |",
                control.test
            )),
            "a usable run that never observed the control must still say so"
        );
        Ok(())
    }

    /// Every control names a test that exists where it says, so a rename breaks
    /// here on any platform instead of only on the Windows lane.
    #[test]
    fn every_release_seam_control_names_a_defined_test() -> Result<(), String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut names = BTreeSet::new();
        for control in RELEASE_SEAM_CONTROLS {
            assert!(
                names.insert(control.test),
                "duplicate control {}",
                control.test
            );
            let source = std::fs::read_to_string(root.join(control.source))
                .map_err(|err| format!("read {}: {err}", control.source))?;
            let leaf = control.test.rsplit("::").next().unwrap_or(control.test);
            let needle = format!("fn {leaf}(");
            // A `tests` module moved out of line keeps the owner as its source
            // and its body in the owner-local `tests.rs` (#15193).
            let in_owner_tests = || {
                owner_tests_file(control.source, control.test)
                    .and_then(|path| std::fs::read_to_string(root.join(path)).ok())
                    .is_some_and(|tests| tests.contains(&needle))
            };
            assert!(
                source.contains(&needle) || in_owner_tests(),
                "{} does not define `{leaf}` for control {}",
                control.source,
                control.test
            );
        }
        Ok(())
    }

    /// `a/b.rs` or `a/b/mod.rs` with a `tests::` control keeps the moved
    /// body in `a/b/tests.rs`; crate roots keep it in `a/tests.rs`.
    fn owner_tests_file(owner: &str, test: &str) -> Option<String> {
        // Only a control directly in the owner's own `tests` module
        // (`<owner module>::tests::<name>`): another module's `tests`, or a
        // module nested under `tests`, names no function of that file.
        let (module, _) = test.rsplit_once("::")?;
        let (_, src_relative) = owner.split_once("/src/")?;
        let dir = ["mod.rs", "lib.rs", "main.rs"]
            .iter()
            .find_map(|root| {
                (src_relative == *root)
                    .then_some("")
                    .or_else(|| src_relative.strip_suffix(&format!("/{root}")))
            })
            .or_else(|| src_relative.strip_suffix(".rs"))?;
        let owner_module = dir.replace('/', "::");
        let expected = if owner_module.is_empty() {
            "tests".to_string()
        } else {
            format!("{owner_module}::tests")
        };
        if module != expected {
            return None;
        }
        let (crate_src, _) = owner.split_at(owner.len() - src_relative.len());
        Some(if dir.is_empty() {
            format!("{crate_src}tests.rs")
        } else {
            format!("{crate_src}{dir}/tests.rs")
        })
    }

    #[test]
    fn owner_tests_file_follows_out_of_line_tests_modules() {
        assert_eq!(
            owner_tests_file(
                "crates/ripr/src/analysis/seam_cache.rs",
                "analysis::seam_cache::tests::x"
            )
            .as_deref(),
            Some("crates/ripr/src/analysis/seam_cache/tests.rs")
        );
        assert_eq!(
            owner_tests_file("crates/ripr/src/lsp/mod.rs", "lsp::tests::x").as_deref(),
            Some("crates/ripr/src/lsp/tests.rs")
        );
        assert_eq!(
            owner_tests_file("crates/ripr/tests/native_path_roots.rs", "spaced_root_case"),
            None
        );
        assert_eq!(
            owner_tests_file("crates/ripr/src/lsp/mod.rs", "lsp::tests::nested::x"),
            None
        );
        assert_eq!(
            owner_tests_file("crates/ripr/src/lib.rs", "tests::x").as_deref(),
            Some("crates/ripr/src/tests.rs")
        );
        // Another module's `tests`, or a `tests` nested deeper under the owner,
        // must not borrow the owner's tests.rs.
        for test in [
            "analysis::unrelated::tests::x",
            "analysis::seam_cache::tests::nested::tests::x",
            "tests::x",
        ] {
            assert_eq!(
                owner_tests_file("crates/ripr/src/analysis/seam_cache.rs", test),
                None,
                "{test}"
            );
        }
    }

    #[test]
    fn run_state_labels_are_stable_wire_strings() {
        assert_eq!(RunState::CompletedClean.label(), "completed_clean");
        assert_eq!(
            RunState::NonZeroWithObservedTestFailures.label(),
            "nonzero_with_observed_test_failures"
        );
        assert_eq!(
            RunState::CompileOrHarnessFailure.label(),
            "compile_or_harness_failure"
        );
        assert_eq!(RunState::IncompleteEvidence.label(), "incomplete_evidence");
        assert_eq!(RunState::LogMissing.label(), "log_missing");
        assert_eq!(RunState::StatusMissing.label(), "status_missing");
        assert!(RunState::NonZeroWithObservedTestFailures.is_usable());
        assert!(RunState::CompletedClean.is_usable());
        assert!(!RunState::LogMissing.is_usable());
        assert!(!RunState::StatusMissing.is_usable());
        assert!(
            !RunState::IncompleteEvidence.is_usable(),
            "a zero status over an unrecognised log is not comparable evidence"
        );
    }

    /// A zero exit status is not evidence that tests ran. An empty, truncated, or
    /// non-`cargo test` log beside a `0` status must not be reported as clean —
    /// that is the same false-confidence error as treating an absent test as a
    /// passing one, in a different place.
    #[test]
    fn zero_status_over_an_empty_log_is_incomplete_evidence_not_clean() {
        let dir = std::env::temp_dir().join(format!(
            "ripr-winadv-incomplete-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let cleanup = |dir: &std::path::Path| {
            let _ = std::fs::remove_dir_all(dir);
        };
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let log = dir.join("empty.log");
        let status = dir.join("empty.status");
        if std::fs::write(&log, "").is_err() || std::fs::write(&status, "0\n").is_err() {
            cleanup(&dir);
            return;
        }
        let outcome = load_run(&log, &status);
        assert_eq!(outcome.state, RunState::IncompleteEvidence);
        assert_eq!(outcome.exit_status, Some(0));

        // Prose that is not a cargo test log is equally unusable.
        let noise = dir.join("noise.log");
        if std::fs::write(&noise, "some unrelated output\nnothing to see\n").is_ok() {
            assert_eq!(
                load_run(&noise, &status).state,
                RunState::IncompleteEvidence
            );
        }

        // This historical excerpt omits almost all rows and announcements. It
        // preserves parser shapes, but cannot qualify as a complete clean run.
        let real = dir.join("real.log");
        if std::fs::write(&real, REAL_RUNNER_LOG).is_ok() {
            assert_eq!(load_run(&real, &status).state, RunState::IncompleteEvidence);
        }
        let complete = format!("{XTASK_HEADER}running 1 test\ntest example ... ok\n{ONE_PASS}");
        if std::fs::write(&real, complete).is_ok() {
            assert_eq!(load_run(&real, &status).state, RunState::CompletedClean);
        }

        let rendered = render(
            &RunOutcome {
                state: RunState::IncompleteEvidence,
                exit_status: Some(0),
                failed: BTreeSet::new(),
                passed: BTreeSet::new(),
                targets: Vec::new(),
                results: Vec::new(),
                reasons: BTreeMap::new(),
                provenance_errors: Vec::new(),
                raw_headers: Vec::new(),
            },
            &outcome,
        );
        assert!(rendered.contains("**Evidence failure.**"), "{rendered}");
        assert!(
            !rendered.contains("No test failed in either run."),
            "an unusable pair must not claim a clean result: {rendered}"
        );
        cleanup(&dir);
    }

    /// Sharing a status file between runs would hand one run the other's exit
    /// code, so a clean run could be labelled a harness failure — a wrong
    /// verdict, not an error. All four paths must be distinct.
    #[test]
    fn duplicate_paths_are_rejected_including_status_paths() {
        let args = |values: &[&str]| -> Vec<String> {
            values.iter().map(|value| (*value).to_string()).collect()
        };
        let shared_status = args(&[
            "--run1",
            "a.log",
            "--run1-status",
            "x.status",
            "--run2",
            "b.log",
            "--run2-status",
            "x.status",
        ]);
        let error = run(&shared_status).err().unwrap_or_default();
        assert!(
            error.contains("four distinct paths"),
            "shared status paths must be refused: {error}"
        );

        let shared_log = args(&[
            "--run1",
            "a.log",
            "--run1-status",
            "1.status",
            "--run2",
            "a.log",
            "--run2-status",
            "2.status",
        ]);
        let error = run(&shared_log).err().unwrap_or_default();
        assert!(
            error.contains("four distinct paths"),
            "shared logs must be refused: {error}"
        );
    }

    /// Doctest names contain spaces. Rejecting them would drop every doctest
    /// from the observation model, so a doctest could fail in one run and be
    /// silently absent from the verdict.
    #[test]
    fn doctest_names_containing_spaces_are_observed() {
        let parsed = parse_log(
            "Doc-tests ripr\ntest src/lib.rs - foo::bar (line 12) ... ok\ntest src/lib.rs - baz::qux (line 30) ... FAILED\n",
        );
        assert!(
            parsed.passed.contains(&TestIdentity {
                target: TargetIdentity {
                    kind: TargetKind::DocTest,
                    source: String::new(),
                    artifact: "ripr".to_string()
                },
                name: "src/lib.rs - foo::bar (line 12)".to_string()
            }),
            "{:?}",
            parsed.passed
        );
        assert!(
            parsed.failed.contains(&TestIdentity {
                target: TargetIdentity {
                    kind: TargetKind::DocTest,
                    source: String::new(),
                    artifact: "ripr".to_string()
                },
                name: "src/lib.rs - baz::qux (line 30)".to_string()
            }),
            "{:?}",
            parsed.failed
        );
    }

    #[test]
    fn strip_ansi_removes_sgr_sequences_and_keeps_text() {
        assert_eq!(
            strip_ansi("\u{1b}[1m\u{1b}[92m     Running\u{1b}[0m unittests src/lib.rs"),
            "     Running unittests src/lib.rs"
        );
        assert_eq!(strip_ansi("plain text"), "plain text");
    }

    /// An ESC that does not introduce a CSI sequence must drop only the ESC.
    /// Consuming the next character unconditionally deleted real text, which
    /// could silently truncate a test name.
    #[test]
    fn strip_ansi_keeps_the_character_after_a_lone_escape() {
        assert_eq!(strip_ansi("a\u{1b}Xb"), "aXb");
        assert_eq!(strip_ansi("\u{1b}"), "");
        assert_eq!(strip_ansi("test some::name\u{1b}"), "test some::name");
        // The pathological case this protects: a stray ESC before the shape the
        // parser matches on.
        assert_eq!(
            strip_ansi("test \u{1b}some::name ... FAILED"),
            "test some::name ... FAILED"
        );
    }

    /// A line beginning `Running ` without a parenthesised binary is not a test
    /// target — build scripts and custom commands can produce one.
    #[test]
    fn running_target_requires_a_parenthesised_binary() {
        assert_eq!(
            running_target(
                "Running unittests src/lib.rs (target/debug/deps/a-0000000000000001.exe)"
            ),
            Some(target("src/lib.rs", "a-0000000000000001"))
        );
        assert_eq!(running_target("Running a custom build command"), None);
        assert_eq!(running_target("Running"), None);
    }

    #[test]
    fn admitted_targets_preserve_the_raw_header_and_reject_malformed_aliases() {
        let raw = "\u{1b}[92m Running\u{1b}[0m unittests src\\lib.rs (elsewhere\\ripr-0123456789abcdef.exe)";
        let parsed = parse_log(&format!("{raw}\ntest example ... ok\n"));
        assert_eq!(parsed.raw_headers, vec![raw]);
        assert_eq!(
            parsed.targets,
            vec![target("src/lib.rs", "ripr-0123456789abcdef")]
        );
        for malformed in [
            "Running unittests src/lib.rs (ripr-0123456789abcdef.exe) trailing",
            "Running unittests src/lib.rs (ripr-not-a-hash.exe)",
            "Running unittests src/lib.rs (ripr-0123456789abcdef.exe.extra)",
            "Running unittests src\\lib.rs (ripr-0123456789abcdef)",
            "Running unittests ../src/lib.rs (ripr-0123456789abcdef.exe)",
            "Doc-tests ripr extra",
        ] {
            assert_eq!(running_target(malformed), None, "{malformed}");
        }
    }

    // Keep the existing process-local sequence pattern from fixture_git.
    fn transition_root(nonce: u128) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT_ROOT.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "ripr-winadv-transition-{}-{nonce}-{sequence}",
            std::process::id()
        ))
    }

    #[test]
    fn transition_roots_are_distinct_with_a_fixed_clock_in_parallel() -> Result<(), String> {
        let roots = std::thread::scope(|scope| {
            let handles = (0..16)
                .map(|_| scope.spawn(|| transition_root(7)))
                .collect::<Vec<_>>();
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .map_err(|panic| format!("root worker failed: {panic:?}"))
                })
                .collect::<Result<Vec<_>, _>>()
        })?;
        let distinct = roots.iter().collect::<BTreeSet<_>>();
        let first = transition_root(7);
        let second = transition_root(7);
        if distinct.len() != 16 || first == second {
            return Err(
                "a fixed clock must still produce distinct serial and concurrent roots".to_string(),
            );
        }
        Ok(())
    }

    fn load_synthetic(log: &str) -> Result<RunOutcome, String> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let directory = transition_root(nonce);
        std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
        let log_path = directory.join("run.log");
        let status_path = directory.join("run.status");
        std::fs::write(&log_path, log).map_err(|error| error.to_string())?;
        std::fs::write(
            &status_path,
            if log.contains(" ... FAILED") {
                "101"
            } else {
                "0"
            },
        )
        .map_err(|error| error.to_string())?;
        let outcome = load_run(&log_path, &status_path);
        std::fs::remove_dir_all(&directory).map_err(|error| error.to_string())?;
        Ok(outcome)
    }

    const XTASK_HEADER: &str =
        "Running unittests src/main.rs (target/debug/deps/xtask-1111111111111111.exe)\n";
    const ONE_PASS: &str = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
    const ZERO_PASS: &str = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 2528 filtered out; finished in 0.00s\n";
    const TWO_PASS: &str = "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";

    #[test]
    fn a_completed_harness_does_not_own_a_later_headerless_control() -> Result<(), String> {
        let log = format!(
            "{XTASK_HEADER}running 1 test\ntest unrelated ... ok\n{ONE_PASS}running 1 test\ntest required_control ... ok\n{ONE_PASS}"
        );
        let outcome = load_synthetic(&log)?;
        assert_eq!(outcome.state, RunState::IncompleteEvidence, "{outcome:?}");
        assert!(
            !outcome
                .passed
                .iter()
                .any(|subject| subject.name == "required_control")
        );
        Ok(())
    }

    #[test]
    fn an_empty_nested_harness_does_not_end_the_owning_target() -> Result<(), String> {
        let log = format!(
            "{XTASK_HEADER}running 2 tests\ntest first ... ok\nrunning 0 tests\n{ZERO_PASS}test required_control ... ok\n{TWO_PASS}"
        );
        let outcome = load_synthetic(&log)?;
        assert_eq!(outcome.state, RunState::CompletedClean, "{outcome:?}");
        assert_eq!(outcome.passed.len(), 2);
        assert!(
            outcome
                .passed
                .iter()
                .any(|subject| subject.name == "required_control")
        );
        Ok(())
    }

    /// Shape taken from run 51691319925: a child of another test wrote to the
    /// inherited stderr between this row's separator and its outcome.
    #[test]
    fn a_row_split_by_child_output_keeps_its_own_outcome() -> Result<(), String> {
        let split = "test run::owned ... error: Unrecognized option: 'x'\n\n";
        let passed = load_synthetic(&format!(
            "{XTASK_HEADER}running 2 tests\n{split}ok\ntest last ... ok\n{TWO_PASS}"
        ))?;
        assert_eq!(passed.state, RunState::CompletedClean, "{passed:?}");
        assert!(passed.passed.iter().any(|test| test.name == "run::owned"));

        let failed = parse_log(&format!(
            "{XTASK_HEADER}running 1 test\n{split}FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
        ));
        assert!(failed.provenance_errors.is_empty(), "{failed:?}");
        assert!(failed.failed.iter().any(|test| test.name == "run::owned"));
        Ok(())
    }

    #[test]
    fn a_split_row_without_a_trustworthy_outcome_is_still_refused() {
        let split = "test run::owned ... error: Unrecognized option: 'x'\n";
        let one_failed = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
        for (case, log) in [
            (
                "no outcome before the summary",
                format!("{XTASK_HEADER}running 1 test\n{split}{ONE_PASS}"),
            ),
            (
                "another row before the outcome",
                format!("{XTASK_HEADER}running 2 tests\n{split}test last ... ok\nok\n{TWO_PASS}"),
            ),
            (
                "a child printed ok over a failed test",
                format!("{XTASK_HEADER}running 1 test\n{split}ok\nFAILED\n{one_failed}"),
            ),
            (
                "a lone outcome with no split row",
                format!("{XTASK_HEADER}running 1 test\nok\n{ONE_PASS}"),
            ),
        ] {
            let outcome = parse_log(&log);
            assert!(!outcome.provenance_errors.is_empty(), "{case}: {outcome:?}");
        }
    }

    /// #20633, exact sample line from the issue body: a PowerShell CLIXML
    /// document ends its relayed chunk with no trailing newline exactly where
    /// the next libtest row starts, so one line carries the document
    /// terminator, the row and the outcome. The row follows other text on its
    /// line, but it is still a row — losing it made the harness totals
    /// contradict the observed outcomes and refused the whole sample.
    #[test]
    fn the_clixml_sample_row_glued_after_a_document_is_recovered() {
        let sample = "<Objs Version=\"1.1.0.1\" ...> ... </Objs>test output::outcome::tests::a_new_seam_with_a_contradicted_test_surfaces_in_the_weak_section ... ok";
        assert_eq!(
            test_result_line(sample),
            Some((
                "output::outcome::tests::a_new_seam_with_a_contradicted_test_surfaces_in_the_weak_section"
                    .to_string(),
                false
            ))
        );
    }

    /// #20633 (12-21/12-23): the xtask unit sample lost rows to a cargo
    /// `Compiling ...` line and to a git CRLF warning — children spawned with
    /// inherited stdio whose partial output ends exactly where the row starts.
    #[test]
    fn a_cargo_or_git_partial_line_does_not_swallow_the_following_row() {
        let compiling =
            "   Compiling ripr v0.1.0 (F:\\code\\Rust\\ripr-swarm\\ripr)test run::owned ... ok";
        assert_eq!(
            test_result_line(compiling),
            Some(("run::owned".to_string(), false))
        );
        // Noise that itself contains `test `: the row start is still the
        // boundary the outcome belongs to.
        let noisy_compiling = "   Compiling test support v0.1.0 (root)test run::owned ... ok";
        assert_eq!(
            test_result_line(noisy_compiling),
            Some(("run::owned".to_string(), false))
        );
        let git_crlf = "warning: in the working copy of 'xtask/src/run.rs', LF will be replaced by CRLF the next time Git touches ittest run::owned ... FAILED";
        assert_eq!(
            test_result_line(git_crlf),
            Some(("run::owned".to_string(), true))
        );
    }

    /// A doctest glued after noise keeps its full identity, including a
    /// description that itself contains `test `: the implausible trailing
    /// boundary is rejected and the search falls back to the row start.
    #[test]
    fn a_glued_doctest_row_keeps_its_full_identity() {
        let glued = "warning: 1 file changedtest src/lib.rs - assert test eq (line 3) ... ok";
        assert_eq!(
            test_result_line(glued),
            Some(("src/lib.rs - assert test eq (line 3)".to_string(), false))
        );
    }

    /// Recovery must not credit an invented subject: a boundary is a row only
    /// when its name carries a `::` path or a doctest `file.rs - description`
    /// identity, so prose that merely ends with the outcome shape stays
    /// unrecognized and the completion totals stay the honesty authority.
    #[test]
    fn a_glued_boundary_without_a_test_identity_is_not_credited() {
        for line in [
            "the test harness reported ... ok",
            "warning: test ... ok",
            "run the test suite ... ok",
            "todo: write the test ... ok",
        ] {
            assert_eq!(test_result_line(line), None, "{line}");
        }
    }

    /// The recovered xtask unit sample completes: the glued row is observed
    /// under its owning target and no completion check contradicts.
    #[test]
    fn a_cargo_compiling_glue_does_not_lose_the_xtask_unit_row() -> Result<(), String> {
        let log = format!(
            "{XTASK_HEADER}running 2 tests\n   Compiling ripr v0.1.0 (F:\\code\\Rust\\ripr-swarm\\ripr)test run::owned ... ok\ntest last ... ok\n{TWO_PASS}"
        );
        let outcome = load_synthetic(&log)?;
        assert_eq!(outcome.state, RunState::CompletedClean, "{outcome:?}");
        assert!(outcome.passed.iter().any(|test| test.name == "run::owned"));
        Ok(())
    }

    #[test]
    fn a_git_warning_glue_keeps_the_failed_row_observable() {
        let log = format!(
            "{XTASK_HEADER}running 1 test\nwarning: in the working copy of 'xtask/src/run.rs', LF will be replaced by CRLF the next time Git touches ittest run::owned ... FAILED\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
        );
        let outcome = parse_log(&log);
        assert!(outcome.provenance_errors.is_empty(), "{outcome:?}");
        assert!(outcome.failed.iter().any(|test| test.name == "run::owned"));
    }

    /// Guard parity: a recovered row is subject to the same ownership checks
    /// as an anchored row. Before the announcement it is flagged (and still
    /// recorded, like the anchored form); inside an unowned nested harness it
    /// is refused.
    #[test]
    fn a_glued_row_is_subject_to_the_same_ownership_guards() {
        let early = format!(
            "{XTASK_HEADER}warning: no replacementtest run::early ... ok\nrunning 1 test\n{ONE_PASS}"
        );
        let outcome = parse_log(&early);
        assert!(
            outcome
                .provenance_errors
                .iter()
                .any(|error| error == "test row before its owning harness announcement"),
            "{outcome:?}"
        );
        assert!(outcome.passed.iter().any(|test| test.name == "run::early"));

        let nested = format!(
            "{XTASK_HEADER}running 2 tests\nrunning 1 test\nwarning: no replacementtest required::control ... ok\n{TWO_PASS}"
        );
        let outcome = parse_log(&nested);
        assert!(
            outcome
                .provenance_errors
                .iter()
                .any(|error| error == "test row inside an unowned nested harness"),
            "{outcome:?}"
        );
        assert!(
            !outcome
                .passed
                .iter()
                .any(|test| test.name == "required::control")
        );
    }

    /// A recovered row is a complete later row, not the pending split row's
    /// outcome: it must clear the pending split, or the lone `ok` a child
    /// pushed to the next line would credit the wrong row.
    #[test]
    fn a_glued_row_is_not_a_pending_split_rows_outcome() {
        let split = "test run::owned ... error: Unrecognized option: 'x'\n";
        let log = format!(
            "{XTASK_HEADER}running 2 tests\n{split}warning: no replacementtest last::row ... ok\nok\n{TWO_PASS}"
        );
        let outcome = parse_log(&log);
        assert!(!outcome.provenance_errors.is_empty(), "{outcome:?}");
        assert!(!outcome.passed.iter().any(|test| test.name == "run::owned"));
        assert!(outcome.passed.iter().any(|test| test.name == "last::row"));
    }

    /// Capture parity: inside an open failure block a glued row is block
    /// text, not an observation. The summary-line error matches the
    /// no-glue failure-section shape (the block still being open at the
    /// summary); what matters here is that nothing was credited.
    #[test]
    fn a_glued_row_inside_a_failure_block_is_captured_text_not_an_observation() {
        let log = format!(
            "{XTASK_HEADER}running 1 test\ntest a::aborts ... FAILED\nfailures:\n---- a::aborts stdout ----\nwarning: no replacementtest other::row ... ok\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
        );
        let outcome = parse_log(&log);
        assert!(!outcome.passed.iter().any(|test| test.name == "other::row"));
        let aborts = TestIdentity {
            target: target("src/main.rs", "xtask-1111111111111111"),
            name: "a::aborts".to_string(),
        };
        assert_eq!(
            outcome.reasons.get(&aborts).map(String::as_str),
            Some("warning: no replacementtest other::row ... ok"),
        );
    }

    #[test]
    fn a_nonempty_nested_harness_cannot_supply_owning_target_evidence() -> Result<(), String> {
        let log = format!(
            "{XTASK_HEADER}running 2 tests\ntest first ... ok\nrunning 1 test\ntest required_control ... ok\n{ONE_PASS}test last ... ok\n{TWO_PASS}"
        );
        let outcome = load_synthetic(&log)?;
        assert_eq!(outcome.state, RunState::IncompleteEvidence, "{outcome:?}");
        assert!(
            !outcome
                .passed
                .iter()
                .any(|subject| subject.name == "required_control")
        );
        Ok(())
    }

    #[test]
    fn captured_progress_is_failure_text_not_a_target_transition() -> Result<(), String> {
        let log = format!(
            "{XTASK_HEADER}running 1 test\ntest fails ... FAILED\nfailures:\n---- fails stdout ----\nRunning cleanup for fixture\nDoc-tests are checked separately\nError: actual reason\nfailures:\n    fails\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
        );
        let outcome = load_synthetic(&log)?;
        assert_eq!(
            outcome.state,
            RunState::NonZeroWithObservedTestFailures,
            "{outcome:?}"
        );
        assert_eq!(
            outcome.reasons.values().collect::<Vec<_>>(),
            vec!["Error: actual reason"]
        );
        Ok(())
    }

    #[test]
    fn a_captured_cargo_header_does_not_establish_provenance() -> Result<(), String> {
        let log = format!(
            "{XTASK_HEADER}running 1 test\ntest fails ... FAILED\nfailures:\n---- fails stdout ----\nRunning unittests src/lib.rs (target/debug/deps/ripr-1111111111111111.exe)\ntest copied ... ok\n{ONE_PASS}"
        );
        let outcome = load_synthetic(&log)?;
        assert_eq!(outcome.state, RunState::IncompleteEvidence, "{outcome:?}");
        Ok(())
    }

    #[test]
    fn a_doctest_header_can_own_multiple_announced_batches() -> Result<(), String> {
        let log = format!(
            "Doc-tests ripr\nrunning 1 test\ntest src/lib.rs - first (line 1) ... ok\n{ONE_PASS}running 1 test\ntest src/lib.rs - second (line 2) ... ok\n{ONE_PASS}all doctests ran in 0.01s; merged doctests compilation took 0.01s\n"
        );
        let outcome = load_synthetic(&log)?;
        assert_eq!(outcome.state, RunState::CompletedClean, "{outcome:?}");
        assert_eq!(outcome.passed.len(), 2);
        Ok(())
    }

    #[test]
    fn a_doctest_end_marker_cannot_hide_an_incomplete_batch() -> Result<(), String> {
        let prefix = format!("{XTASK_HEADER}running 1 test\ntest unrelated ... ok\n{ONE_PASS}");
        for unfinished in [
            "Doc-tests ripr\nrunning 2 tests\ntest src/lib.rs - example (line 1) ... ok\n",
            "Running unittests src/lib.rs (target/debug/deps/ripr-1111111111111111.exe)\nrunning 1 test\n",
        ] {
            let log = format!(
                "{prefix}{unfinished}all doctests ran in 0.01s; merged doctests compilation took 0.01s\n"
            );
            let outcome = load_synthetic(&log)?;
            assert_eq!(outcome.state, RunState::IncompleteEvidence, "{outcome:?}");
        }
        Ok(())
    }

    #[test]
    fn ignores_lines_that_only_resemble_a_test_result() {
        let parsed = parse_log("failures:\n    some::name\ntest result: FAILED. 1 failed\n");
        assert!(parsed.failed.is_empty(), "{:?}", parsed.failed);
        assert!(parsed.passed.is_empty(), "{:?}", parsed.passed);
    }

    fn argv(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    fn complete_argv() -> Vec<String> {
        argv(&[
            "--run1",
            "1.log",
            "--run1-status",
            "1.status",
            "--run2",
            "2.log",
            "--run2-status",
            "2.status",
        ])
    }

    /// The whole argument list is validated, asserted on error values so the
    /// operator-facing message is pinned and no panic-family call is needed.
    #[test]
    fn parse_inputs_accepts_exactly_four_distinct_roles() {
        assert_eq!(
            parse_inputs(&complete_argv()),
            Ok(Inputs {
                run1_log: "1.log".to_string(),
                run1_status: "1.status".to_string(),
                run2_log: "2.log".to_string(),
                run2_status: "2.status".to_string(),
                run1_parts: Vec::new(),
                run2_parts: Vec::new(),
                expected_targets: None,
                known_failures: None,
            })
        );
    }

    fn split_argv() -> Vec<String> {
        let mut args = complete_argv();
        args.extend(argv(&[
            "--run1-part",
            "a1.log",
            "a1.status",
            "--run2-part",
            "a2.log",
            "a2.status",
            "--expected-targets",
            "build.log",
            "build.status",
        ]));
        args
    }

    #[test]
    fn parse_inputs_accepts_paired_parts_and_an_expected_target_list() {
        assert_eq!(
            parse_inputs(&split_argv()),
            Ok(Inputs {
                run1_log: "1.log".to_string(),
                run1_status: "1.status".to_string(),
                run2_log: "2.log".to_string(),
                run2_status: "2.status".to_string(),
                run1_parts: vec![("a1.log".to_string(), "a1.status".to_string())],
                run2_parts: vec![("a2.log".to_string(), "a2.status".to_string())],
                expected_targets: Some(("build.log".to_string(), "build.status".to_string())),
                known_failures: None,
            })
        );
    }

    #[test]
    fn parse_inputs_refuses_a_split_that_is_not_the_same_for_both_runs() {
        // A part for one run only.
        let mut one_sided = complete_argv();
        one_sided.extend(argv(&["--run1-part", "a1.log", "a1.status"]));
        assert_eq!(
            parse_inputs(&one_sided),
            Err("windows-advisory-summary got 1 --run1-part and 0 --run2-part; each part of the split must be supplied for both runs".to_string())
        );
        // A part with its status left off must not swallow the next flag.
        let mut short = complete_argv();
        short.extend(argv(&[
            "--run1-part",
            "a1.log",
            "--run2-part",
            "a2.log",
            "a2.status",
        ]));
        assert_eq!(
            parse_inputs(&short),
            Err("windows-advisory-summary got --run1-part followed by --run2-part, which looks like a flag rather than a path".to_string())
        );
        let mut cut = complete_argv();
        cut.extend(argv(&["--run1-part", "a1.log"]));
        assert_eq!(
            parse_inputs(&cut),
            Err("windows-advisory-summary requires a value for --run1-part".to_string())
        );
        // One artifact supplied in two roles.
        let mut reused = split_argv();
        reused.extend(argv(&[
            "--run1-part",
            "b1.log",
            "b1.status",
            "--run2-part",
            "a1.log",
            "b2.status",
        ]));
        assert!(
            parse_inputs(&reused)
                .err()
                .unwrap_or_default()
                .starts_with("windows-advisory-summary requires every log, status and expected-targets path to be distinct; got "),
            "a log reused across parts must be refused"
        );
        let mut twice = split_argv();
        twice.extend(argv(&["--expected-targets", "other.log", "other.status"]));
        assert_eq!(
            parse_inputs(&twice),
            Err(
                "windows-advisory-summary got --expected-targets more than once; pass it once"
                    .to_string()
            )
        );
        // The build list without its status must not swallow the next flag,
        // and a status reused as a run status is one artifact in two roles.
        let mut unpaired = complete_argv();
        unpaired.extend(argv(&["--expected-targets", "build.log", "--run1-part"]));
        assert_eq!(
            parse_inputs(&unpaired),
            Err("windows-advisory-summary got --expected-targets followed by --run1-part, which looks like a flag rather than a path".to_string())
        );
        let mut shared = complete_argv();
        shared.extend(argv(&["--expected-targets", "build.log", "1.status"]));
        assert!(
            parse_inputs(&shared)
                .err()
                .unwrap_or_default()
                .starts_with("windows-advisory-summary requires every log, status and expected-targets path to be distinct; got "),
            "a run status reused as the build status must be refused"
        );
    }

    const SMOKE_HEADER: &str =
        "Running tests/cli_smoke.rs (target/debug/deps/cli_smoke-2222222222222222.exe)\n";
    const ONE_FAIL: &str = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";

    fn unit_part() -> String {
        format!("{XTASK_HEADER}running 1 test\ntest unit_case ... ok\n{ONE_PASS}")
    }

    fn smoke_part(row: &str, summary: &str) -> String {
        format!("{SMOKE_HEADER}running 1 test\ntest smoke_case ... {row}\n{summary}")
    }

    fn merged(parts: &[(&str, &str, Option<i32>)]) -> RunOutcome {
        merge_parts(
            parts
                .iter()
                .map(|(log, text, status)| ((*log).to_string(), judge(text, *status)))
                .collect(),
        )
    }

    #[test]
    fn a_single_part_is_the_run_itself() {
        let text = unit_part();
        assert_eq!(merged(&[("1.log", &text, Some(0))]), judge(&text, Some(0)));
    }

    #[test]
    fn disjoint_parts_join_into_one_sample_with_the_worst_state_and_status() {
        let unit = unit_part();
        let clean = merged(&[
            ("1.log", &unit, Some(0)),
            ("a.log", &smoke_part("ok", ONE_PASS), Some(0)),
        ]);
        assert_eq!(clean.state, RunState::CompletedClean);
        assert_eq!(clean.exit_status, Some(0));
        assert_eq!(clean.targets.len(), 2);
        assert_eq!(clean.passed.len(), 2);
        assert_eq!(clean.results.len(), 2);

        // A failure in the second part is observed on the joined sample.
        let failing = merged(&[
            ("1.log", &unit, Some(0)),
            ("a.log", &smoke_part("FAILED", ONE_FAIL), Some(101)),
        ]);
        assert_eq!(failing.state, RunState::NonZeroWithObservedTestFailures);
        assert_eq!(failing.exit_status, Some(101));
        assert_eq!(failing.passed.len(), 1);
        assert_eq!(
            failing
                .failed
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            vec!["tests/cli_smoke.rs (cli_smoke-2222222222222222) :: smoke_case".to_string()]
        );
    }

    #[test]
    fn one_unusable_part_makes_the_whole_sample_unusable() {
        let unit = unit_part();
        // Deadline-truncated part: announced harness, no completion summary.
        let truncated = format!("{SMOKE_HEADER}running 1 test\n");
        let cut = merged(&[("1.log", &unit, Some(0)), ("a.log", &truncated, Some(124))]);
        assert_eq!(cut.state, RunState::IncompleteEvidence);
        assert_eq!(cut.exit_status, Some(124));
        assert_eq!(
            cut.provenance_errors,
            vec![
                "part a.log is incomplete_evidence".to_string(),
                "part a.log: owning harness has no completion summary".to_string(),
            ]
        );
        // A part with no status.
        let unknown = merged(&[
            ("1.log", &unit, Some(0)),
            ("a.log", &smoke_part("ok", ONE_PASS), None),
        ]);
        assert_eq!(unknown.state, RunState::StatusMissing);
        assert_eq!(unknown.exit_status, None);
        // A part that died in compile, or whose cargo never started (the
        // runner's status 127), started no target. The other parts cannot
        // stand in for it: doctests are not in the build's executable list.
        for (text, status) in [
            ("error: could not compile `xtask`\n", 101),
            ("windows-advisory-run: could not start cargo\n", 127),
        ] {
            let dead = merged(&[
                ("1.log", &smoke_part("FAILED", ONE_FAIL), Some(101)),
                ("doc.log", text, Some(status)),
            ]);
            assert_eq!(dead.state, RunState::IncompleteEvidence, "{text}");
            assert_eq!(
                dead.provenance_errors,
                vec!["part doc.log started no test target".to_string()],
                "{text}"
            );
        }
    }

    #[test]
    fn a_target_two_parts_both_ran_is_a_broken_split() {
        let unit = unit_part();
        let overlap = merged(&[("1.log", &unit, Some(0)), ("a.log", &unit, Some(0))]);
        assert_eq!(overlap.state, RunState::IncompleteEvidence);
        assert_eq!(
            overlap.provenance_errors,
            vec![
                "part a.log repeats a target another part already ran: unittests src/main.rs (xtask-1111111111111111)"
                    .to_string()
            ]
        );
    }

    const BUILD_LOG: &str = concat!(
        "   Compiling xtask v0.0.0\n",
        "\u{1b}[1m\u{1b}[92m  Executable\u{1b}[0m unittests src\\main.rs (target\\debug\\deps\\xtask-9999999999999999.exe)\n",
        "  Executable tests\\cli_smoke.rs (target\\debug\\deps\\cli_smoke-8888888888888888.exe)\n",
        "    Finished `test` profile\n",
    );

    #[test]
    fn the_unsplit_build_list_is_the_denominator_for_a_split_sample() {
        let expected = Ok(expected_targets(BUILD_LOG));
        assert_eq!(
            expected,
            Ok(vec![
                (
                    TargetKind::Unit,
                    "src/main.rs".to_string(),
                    "xtask".to_string()
                ),
                (
                    TargetKind::Integration,
                    "tests/cli_smoke.rs".to_string(),
                    "cli_smoke".to_string()
                ),
            ])
        );
        let unit = unit_part();
        // Both executables started, under other hashes than the build's: usable.
        let mut whole = merged(&[
            ("1.log", &unit, Some(0)),
            ("a.log", &smoke_part("ok", ONE_PASS), Some(0)),
        ]);
        require_expected_targets(&mut whole, &expected);
        assert_eq!(whole.state, RunState::CompletedClean);
        assert_eq!(whole.provenance_errors, Vec::<String>::new());

        // The split dropped the integration target: nothing in the sample's
        // own log shows that, the build list does.
        let mut dropped = judge(&unit, Some(0));
        require_expected_targets(&mut dropped, &expected);
        assert_eq!(dropped.state, RunState::IncompleteEvidence);
        assert_eq!(
            dropped.provenance_errors,
            vec![
                "the workspace build produced 1 Integration target(s) tests/cli_smoke.rs (cli_smoke) but this sample started 0"
                    .to_string()
            ]
        );
    }

    #[test]
    fn an_unusable_build_list_cannot_admit_a_sample() {
        assert_eq!(expected_targets("   Compiling xtask v0.0.0\n"), Vec::new());
        let missing = load_expected_targets(
            Path::new("target/ripr-winadv-no-such-build.log"),
            Path::new("target/ripr-winadv-no-such-build.status"),
        );
        assert!(
            missing
                .as_ref()
                .err()
                .is_some_and(|error| error.starts_with(
                    "expected-targets status target/ripr-winadv-no-such-build.status could not be read: "
                )),
            "{missing:?}"
        );
        let mut sample = judge(&unit_part(), Some(0));
        require_expected_targets(&mut sample, &missing);
        assert_eq!(sample.state, RunState::IncompleteEvidence);
        assert_eq!(sample.provenance_errors.len(), 1);
    }

    /// A build list is a denominator only from a finished build. A prebuild
    /// cut off by its deadline lists fewer executables, and a sample that
    /// skipped the unlisted targets must not pass against it.
    #[test]
    fn a_build_list_from_an_unfinished_build_cannot_admit_a_sample() {
        let status = Path::new("target/windows-build.status");
        assert_eq!(require_finished_build(status, "0\n"), Ok(()));
        let deadline = require_finished_build(status, "124\n");
        assert_eq!(
            deadline,
            Err("the workspace build exited 124 (target/windows-build.status; 124 is its deadline), so its executable list may be incomplete".to_string())
        );
        assert_eq!(
            require_finished_build(status, "101"),
            Err("the workspace build exited 101 (target/windows-build.status; 124 is its deadline), so its executable list may be incomplete".to_string())
        );
        assert!(
            require_finished_build(status, "")
                .err()
                .is_some_and(|error| error.starts_with(
                    "expected-targets status target/windows-build.status is not an integer exit status: "
                ))
        );

        // The truncated list names only the unit target, so the same sample
        // that is short the integration target would match it; the status
        // is what refuses it.
        let truncated = expected_targets(
            "  Executable unittests src\\main.rs (target\\debug\\deps\\xtask-9999999999999999.exe)\n",
        );
        let mut matches_truncated = judge(&unit_part(), Some(0));
        require_expected_targets(&mut matches_truncated, &Ok(truncated));
        assert_eq!(matches_truncated.state, RunState::CompletedClean);
        let mut refused = judge(&unit_part(), Some(0));
        require_expected_targets(&mut refused, &deadline.map(|()| Vec::new()));
        assert_eq!(refused.state, RunState::IncompleteEvidence);
        assert_eq!(
            refused.provenance_errors,
            vec!["the workspace build exited 124 (target/windows-build.status; 124 is its deadline), so its executable list may be incomplete".to_string()]
        );
    }

    #[test]
    fn parse_inputs_rejects_every_malformed_argument_shape() {
        // Missing entirely: every absent role is named with its expected value.
        assert_eq!(
            parse_inputs(&[]),
            Err("windows-advisory-summary is missing --run1 <path>, --run1-status <path>, --run2 <path>, --run2-status <path>".to_string())
        );
        // A partial invocation names only what is actually absent.
        assert_eq!(
            parse_inputs(&argv(&["--run1", "1.log", "--run2", "2.log"])),
            Err(
                "windows-advisory-summary is missing --run1-status <path>, --run2-status <path>"
                    .to_string()
            )
        );
        // Missing final value.
        assert_eq!(
            parse_inputs(&argv(&["--run1"])),
            Err("windows-advisory-summary requires a value for --run1".to_string())
        );
        // A flag consumed as a path (the Gemini finding).
        assert_eq!(
            parse_inputs(&argv(&["--run1", "--run2", "b.log"])),
            Err("windows-advisory-summary got --run1 followed by --run2, which looks like a flag rather than a path".to_string())
        );
        // Duplicated flag.
        assert_eq!(
            parse_inputs(&argv(&["--run1", "a.log", "--run1", "b.log"])),
            Err("windows-advisory-summary got --run1 more than once; pass it once".to_string())
        );
        // An unknown flag must be refused, not ignored.
        let mut unknown = complete_argv();
        unknown.push("--verbose".to_string());
        assert!(
            parse_inputs(&unknown)
                .err()
                .unwrap_or_default()
                .contains("unexpected argument \"--verbose\""),
            "an unknown flag must be refused"
        );
        // A stray positional must be refused too: silently ignoring it is how a
        // caller believes it supplied something the command never read.
        let mut positional = complete_argv();
        positional.push("extra.log".to_string());
        assert!(
            parse_inputs(&positional)
                .err()
                .unwrap_or_default()
                .contains("unexpected argument \"extra.log\""),
            "a stray positional must be refused"
        );
    }

    /// The flags named in a usage string, each once, in order.
    fn flags_named_in(text: &str) -> Vec<String> {
        let mut flags = Vec::new();
        for token in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '[' | ']')) {
            let flag = token.trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-'));
            if flag.starts_with("--") && !flags.iter().any(|seen: &String| seen == flag) {
                flags.push(flag.to_string());
            }
        }
        flags
    }

    /// Public ripr #1745 added `--nofeatures-log` / `--nofeatures-status`, a
    /// single-sample fallback for a `--no-default-features` step that ate the
    /// whole job before either workspace run started. Swarm does not carry it
    /// (#16122): `windows-advisory-run` ends that step at its own deadline and
    /// names every still-running test, so the workspace runs still start and
    /// the stuck test is still named. The catalog entry and the parser must
    /// agree on that, in both directions: a catalog that advertised the pair
    /// (the import's stale duplicate) or a parser that quietly accepted it
    /// without a catalog line would each mislead a caller.
    #[test]
    fn catalog_and_parser_agree_and_the_public_nofeatures_fallback_is_refused() {
        let summary_entries: Vec<_> = crate::command::command_catalog()
            .into_iter()
            .filter(|entry| entry.command.starts_with("windows-advisory-summary "))
            .collect();
        assert_eq!(
            summary_entries.len(),
            1,
            "exactly one catalog entry documents windows-advisory-summary"
        );
        let catalog_flags = flags_named_in(summary_entries[0].command);

        // The parser names what it accepts when it refuses an unknown flag.
        let mut probe = complete_argv();
        probe.push("--catalog-probe".to_string());
        let refusal = parse_inputs(&probe).err().unwrap_or_default();
        let accepted = refusal
            .split_once("expected only ")
            .map(|(_, list)| flags_named_in(list))
            .unwrap_or_default();
        assert!(
            !accepted.is_empty(),
            "the refusal must name the accepted flags: {refusal}"
        );
        let mut catalog_sorted = catalog_flags.clone();
        catalog_sorted.sort();
        let mut accepted_sorted = accepted;
        accepted_sorted.sort();
        assert_eq!(
            catalog_sorted, accepted_sorted,
            "the catalog entry and the parser must name the same flags"
        );

        // The catalog's own usage line, with each `<value>` placeholder filled
        // and the optional brackets and repeat marks dropped, must parse: a
        // catalog that changed a flag's arity (say `--run1-part <log>` without
        // its status) fails here, not in the nightly lane.
        let mut filled = 0usize;
        let documented: Vec<String> = summary_entries[0]
            .command
            .split_whitespace()
            .skip(1)
            .map(|token| {
                token
                    .trim_start_matches('[')
                    .trim_end_matches("...")
                    .trim_end_matches(']')
            })
            .filter(|token| !token.is_empty())
            .map(|token| {
                if token.starts_with('<') && token.ends_with('>') {
                    filled += 1;
                    format!("value{filled}.txt")
                } else {
                    token.to_string()
                }
            })
            .collect();
        assert!(
            catalog_flags
                .iter()
                .all(|flag| documented.iter().any(|arg| arg == flag)),
            "the documented invocation must pass every catalog flag: {documented:?}"
        );
        assert_eq!(
            parse_inputs(&documented).err(),
            None,
            "the catalog's documented invocation must parse: {documented:?}"
        );

        // Public's pair is refused, alone or together, never ignored.
        for extra in [
            &["--nofeatures-log", "nf.log"][..],
            &["--nofeatures-status", "nf.status"][..],
            &[
                "--nofeatures-log",
                "nf.log",
                "--nofeatures-status",
                "nf.status",
            ][..],
        ] {
            let mut args = complete_argv();
            args.extend(argv(extra));
            let error = parse_inputs(&args).err().unwrap_or_default();
            assert!(
                error.contains(&format!("unexpected argument {:?}", extra[0])),
                "{extra:?} must be refused as unexpected: {error:?}"
            );
        }
        assert!(
            !catalog_flags
                .iter()
                .any(|flag| flag.starts_with("--nofeatures")),
            "the catalog must not advertise the public fallback: {catalog_flags:?}"
        );
    }

    #[test]
    fn packaged_qualification_workflow_is_immutable_and_non_publishing() {
        let workflow = include_str!("../../.github/workflows/windows-packaged-qualification.yml");
        let lines = workflow
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect::<Vec<_>>();
        let scalar = |key: &str| {
            lines
                .iter()
                .find_map(|line| {
                    line.strip_prefix(key)
                        .and_then(|value| value.strip_prefix(':'))
                })
                .map(str::trim)
                .map(|value| value.trim_matches('"').trim_matches('\''))
        };
        assert_eq!(scalar("contents"), Some("read"));
        assert_eq!(scalar("persist-credentials"), Some("false"));
        assert_eq!(scalar("ref"), Some("${{ inputs.candidate_sha }}"));
        assert!(lines.iter().any(|line| line.starts_with("candidate_sha:")));
        assert!(lines.iter().any(|line| line.starts_with("candidate_ref:")));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("refs/tags/ripr-release-0\\.11\\.0-"))
        );
        // Rehearsal accepts only a throwaway branch ref and must be marked in both receipts.
        assert!(lines.iter().any(|line| line.starts_with("rehearsal:")));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("refs/heads/rehearsal/windows-packaged-"))
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("NON-QUALIFYING REHEARSAL"))
        );
        assert!(
            lines
                .iter()
                .filter(|line| line.contains("rehearsal = ($env:REHEARSAL -eq 'true')"))
                .count()
                >= 2
        );
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with("$remoteLine = git ls-remote --exit-code origin"))
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("$remoteSha -ne $head"))
        );
        assert!(lines.iter().any(|line| line.contains("$refSha -ne $head")));
        assert!(lines.iter().any(|line| {
            line.contains("$candidateTagSha -ne $env:CANDIDATE_SHA.ToLowerInvariant()")
        }));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("RIPR_TEST_SERVER_PATH = $env:RIPR_PACKAGED"))
        );
        // The trusted editor journey must opt into the packaged-server handshake
        // with the digest recorded at install time; otherwise the editor test
        // host skips that test and the lane still passes (#10195).
        assert!(lines.iter().any(|line| {
            line.contains("RIPR_TEST_SERVER_PATH = $env:RIPR_PACKAGED")
                && line.contains("RIPR_TEST_PACKAGED_SERVER_PATH = $env:RIPR_PACKAGED")
                && line.contains("RIPR_TEST_PACKAGED_SERVER_SHA256 = $env:RIPR_PACKAGED_SHA256")
                && line.contains("RIPR_TEST_WORKSPACE_TRUST = 'trusted'")
        }));
        assert!(
            lines.iter().any(
                |line| line.contains("\"RIPR_PACKAGED_SHA256=$binaryHash\" >> $env:GITHUB_ENV")
            )
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("if ($LASTEXITCODE -ne 0)"))
        );
        assert!(lines.iter().any(|line| line.starts_with("if (-not $binaryPath.StartsWith($env:QUAL_TEMP_ROOT")));
        assert!(
            lines
                .iter()
                .any(|line| line.contains("RIPR_TEST_SERVER_PATH"))
        );
        assert!(lines.iter().any(|line| {
            line.contains("actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9")
        }));
        for forbidden in ["gh release", "vsce publish", "ovsx publish", "secrets."] {
            assert!(
                !lines.iter().any(|line| line.contains(forbidden)),
                "workflow must not publish or use secrets: {forbidden}"
            );
        }
    }

    #[test]
    fn packaged_qualification_cli_helper_preserves_arguments() -> Result<(), String> {
        let workflow = include_str!("../../.github/workflows/windows-packaged-qualification.yml");
        let helper = workflow
            .lines()
            .find(|line| line.trim_start().starts_with("function Invoke-CLI"))
            .ok_or_else(|| "workflow must define the packaged CLI helper".to_string())?;
        if !helper.contains("[string[]]$cliArgs") {
            return Err("packaged CLI helper must use a named argument parameter".to_string());
        }
        if helper.contains("$args") {
            return Err(
                "packaged CLI helper must not shadow PowerShell's automatic $args".to_string(),
            );
        }
        for required in [
            "if ($null -eq $cliArgs -or $cliArgs.Count -eq 0)",
            "throw \"packaged CLI $name requires arguments\"",
            "& $env:RIPR_PACKAGED @cliArgs",
        ] {
            if !helper.contains(required) {
                return Err(format!("Invoke-CLI must contain {required:?}"));
            }
        }
        let guard = helper
            .find("if ($null -eq $cliArgs -or $cliArgs.Count -eq 0)")
            .ok_or_else(|| "Invoke-CLI must guard empty arguments".to_string())?;
        let invocation = helper
            .find("& $env:RIPR_PACKAGED @cliArgs")
            .ok_or_else(|| "Invoke-CLI must forward arguments".to_string())?;
        if guard > invocation {
            return Err("Invoke-CLI must validate arguments before invocation".to_string());
        }
        for required in [
            "Invoke-CLI 'version' @('--version')",
            "packaged --version did not report the package version",
        ] {
            if !workflow.contains(required) {
                return Err(format!(
                    "packaged CLI qualification must contain {required:?}"
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn packaged_qualification_journey_matches_cli_contract() -> Result<(), String> {
        let workflow = include_str!("../../.github/workflows/windows-packaged-qualification.yml");
        let explain = workflow
            .lines()
            .find(|line| line.contains("Invoke-CLI 'explain'"))
            .ok_or_else(|| "workflow must run the packaged explain journey".to_string())?;
        let context = workflow
            .lines()
            .find(|line| line.contains("Invoke-CLI 'context'"))
            .ok_or_else(|| "workflow must run the packaged context journey".to_string())?;
        let pilot = workflow
            .lines()
            .find(|line| line.contains("Invoke-CLI 'pilot'"))
            .ok_or_else(|| "workflow must run the packaged pilot journey".to_string())?;
        let outcome = workflow
            .lines()
            .find(|line| line.contains("Invoke-CLI 'outcome'"))
            .ok_or_else(|| "workflow must run the packaged outcome journey".to_string())?;

        // `explain` has a positional selector and intentionally has no JSON
        // switch. A prior workflow passed --finding and --json, so the
        // packaged binary stopped before the remaining journeys ran.
        if !explain.contains("'--from', $artifact, $finding.id") {
            return Err(
                "explain must pass the artifact followed by the positional finding selector"
                    .to_string(),
            );
        }
        if explain.contains("'--finding'") || explain.contains("'--json'") {
            return Err("explain must not use context-only selector/output flags".to_string());
        }
        if !context.contains("'--from', $artifact, '--at', $finding.id, '--json'") {
            return Err("context must use --at and --json with the check artifact".to_string());
        }
        if explain.contains("Invoke-CLI 'context'") || !context.contains("Invoke-CLI 'context'") {
            return Err(
                "explain and context journeys must remain separate command lines".to_string(),
            );
        }
        if context.contains("Invoke-CLI 'explain'") || !explain.contains("Invoke-CLI 'explain'") {
            return Err("explain and context journeys must not be coalesced".to_string());
        }

        let cli_commands = include_str!("../../crates/ripr/src/cli/commands.rs");
        let cli_explain = include_str!("../../crates/ripr/src/cli/commands/explain.rs");
        let cli_context = include_str!("../../crates/ripr/src/cli/commands/context.rs");
        let cli_pilot = include_str!("../../crates/ripr/src/cli/commands/pilot.rs");
        let cli_help = include_str!("../../crates/ripr/src/cli/help/core.rs");
        for source in [cli_commands, cli_explain, cli_context, cli_pilot] {
            if !source.contains("--root") {
                return Err("packaged journey contract sources must retain --root".to_string());
            }
        }
        for flag in ["--from", "--base"] {
            let supported = cli_explain.contains(&format!("\"{flag}\""))
                || cli_context.contains(&format!("\"{flag}\""));
            if !supported {
                return Err(format!("explain/context parser must support {flag}"));
            }
        }
        for flag in ["--at", "--json"] {
            if !cli_context.contains(&format!("\"{flag}\"")) {
                return Err(format!("context parser must support {flag}"));
            }
        }
        for flag in ["--out", "--max-seams", "--timeout-ms"] {
            if !cli_pilot.contains(&format!("\"{flag}\"")) {
                return Err(format!("pilot parser must support {flag}"));
            }
        }
        for flag in ["--before", "--after", "--format"] {
            if !cli_commands.contains(&format!("\"{flag}\"")) {
                return Err(format!("outcome parser must support {flag}"));
            }
        }
        for usage in [
            "Usage: ripr explain",
            "<finding-id|file:line>",
            "Usage: ripr context",
            "--at <finding-id|file:line>",
            "Usage: ripr pilot",
            "Usage: ripr outcome",
        ] {
            if !cli_help.contains(usage) {
                return Err(format!("CLI help must document {usage:?}"));
            }
        }

        // Keep the remaining commands visible in the same journey line so a
        // future edit cannot silently stop after repairing explain/context.
        for command in ["'pilot'", "'outcome'"] {
            if !workflow.contains(&format!("Invoke-CLI {command}")) {
                return Err(format!("workflow must retain the {command} journey"));
            }
        }
        if !pilot.contains("'--root', $fixture")
            || !pilot.contains("'--out'")
            || !pilot.contains("'--max-seams'")
            || !pilot.contains("'--timeout-ms'")
        {
            return Err("pilot journey flags drifted from its public contract".to_string());
        }
        if !outcome.contains("'--before', $before")
            || !outcome.contains("'--after', $after")
            || !outcome.contains("'--format', 'json'")
        {
            return Err("outcome journey flags drifted from its public contract".to_string());
        }
        Ok(())
    }

    #[test]
    fn packaged_qualification_receipts_survive_checkout_cleanup() -> Result<(), String> {
        let workflow = include_str!("../../.github/workflows/windows-packaged-qualification.yml");
        let lines = workflow.lines().map(str::trim).collect::<Vec<_>>();
        let checkout = lines
            .iter()
            .position(|line| line.starts_with("- name: Checkout immutable candidate"))
            .ok_or_else(|| "workflow must retain the immutable checkout step".to_string())?;
        let before = lines
            .iter()
            .position(|line| line.starts_with("- name: Initialize receipt root before checkout"))
            .ok_or_else(|| "workflow must initialize the early-failure receipt root".to_string())?;
        let after = lines
            .iter()
            .position(|line| line.starts_with("- name: Initialize receipt root after checkout"))
            .ok_or_else(|| "workflow must reinitialize the root after checkout".to_string())?;
        if !(before < checkout && checkout < after) {
            return Err("receipt-root initialization must bracket checkout".to_string());
        }
        if !lines
            .iter()
            .any(|line| line.contains("$receipts = Join-Path $base 'receipts'"))
        {
            return Err("receipt root must use the dedicated receipts child".to_string());
        }
        if !lines
            .iter()
            .any(|line| line.contains("$work = Join-Path $base 'work'"))
        {
            return Err("qualification work must use the dedicated work child".to_string());
        }
        if !lines
            .iter()
            .any(|line| line.contains("QUAL_ROOT=$receipts"))
            || !lines
                .iter()
                .any(|line| line.contains("QUAL_TEMP_ROOT=$work"))
        {
            return Err("receipt and work roots must be exported separately".to_string());
        }
        let upload_path = lines
            .iter()
            .find(|line| line.starts_with("path:"))
            .ok_or_else(|| "artifact upload must declare a bounded path".to_string())?;
        if upload_path != &"path: ${{ runner.temp }}\\ripr-windows-packaged-qualification\\receipts"
        {
            return Err("artifact upload must target only the receipts root".to_string());
        }
        if upload_path.contains("\\work") || upload_path.contains("qualification\\receipts\\work") {
            return Err("artifact upload must not include qualification work files".to_string());
        }

        if !lines.iter().any(|line| {
            line.contains("path: ${{ runner.temp }}\\ripr-windows-packaged-qualification\\receipts")
        }) {
            return Err("artifact upload must use the durable receipt root".to_string());
        }

        // Model checkout cleaning the workspace while the receipt root lives
        // in RUNNER_TEMP. A failure before identity verification must still
        // leave a file for the always-run upload step to collect.
        let sandbox = std::env::temp_dir().join(format!(
            "ripr-windows-receipt-contract-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        let workspace = sandbox.join("workspace");
        let receipt_root = sandbox.join("runner-temp").join("receipts");
        let work_root = sandbox.join("runner-temp").join("work");
        if receipt_root == work_root
            || receipt_root.starts_with(&work_root)
            || work_root.starts_with(&receipt_root)
        {
            return Err("receipt and work roots must be distinct non-nested paths".to_string());
        }
        if std::fs::create_dir_all(workspace.join("target"))
            .and(std::fs::create_dir_all(&receipt_root))
            .and(std::fs::create_dir_all(&work_root))
            .is_err()
        {
            return Err("unable to create checkout-cleanup test directories".to_string());
        }
        let failure_receipt = receipt_root.join("failure-receipt.txt");
        let work_file = work_root.join(r"build\install\vsix.bin");
        let result = (|| {
            std::fs::remove_dir_all(&workspace)?;
            std::fs::write(&failure_receipt, "identity verification failed")?;
            std::fs::create_dir_all(work_file.parent().ok_or_else(|| {
                std::io::Error::other("work-file parent directory was not available")
            })?)?;
            std::fs::write(&work_file, "not a receipt")?;
            if !failure_receipt.is_file() {
                return Err(std::io::Error::other("failure receipt was not retained"));
            }
            let uploaded = std::fs::read_dir(&receipt_root)?
                .map(|entry| entry.map(|item| item.path()))
                .collect::<Result<Vec<_>, _>>()?;
            if uploaded.iter().any(|path| path == &work_file) {
                return Err(std::io::Error::other(
                    "artifact receipt root included a qualification work file",
                ));
            }
            Ok::<(), std::io::Error>(())
        })();
        let _ = std::fs::remove_dir_all(&sandbox);
        result.map_err(|error| format!("failure receipts must survive checkout cleanup: {error}"))
    }

    #[test]
    fn packaged_qualification_overrides_workspace_temp_for_package_builds() -> Result<(), String> {
        let workflow = include_str!("../../.github/workflows/windows-packaged-qualification.yml");
        let lines = workflow.lines().map(str::trim).collect::<Vec<_>>();
        let isolate = lines
            .iter()
            .position(|line| line.starts_with("- name: Isolate package installation"))
            .ok_or_else(|| "workflow must isolate package installation".to_string())?;
        let package_line = lines
            .iter()
            .position(|line| !line.starts_with('#') && line.contains(" xtask publish-dry-run"))
            .ok_or_else(|| "workflow must package the publish stage".to_string())?;
        let install_line = lines
            .iter()
            .position(|line| line.contains(" install --target-dir"))
            .ok_or_else(|| "workflow must install the extracted crate".to_string())?;
        if !(isolate < package_line && package_line < install_line) {
            return Err("Cargo temp isolation must precede both package builds".to_string());
        }
        let package = lines[package_line].split_whitespace().collect::<Vec<_>>();
        let install = lines[install_line].split_whitespace().collect::<Vec<_>>();
        let position = |tokens: &[&str], token: &str| {
            tokens
                .iter()
                .position(|candidate| *candidate == token)
                .ok_or_else(|| format!("command must contain {token:?}"))
        };
        // The stage producer is an xtask alias, so the external temp config
        // must be on its own Cargo invocation, before the subcommand.
        let package_config = position(&package, "--config")?;
        let package_command = position(&package, "xtask")?;
        if !(package.first() == Some(&"cargo")
            && package_config < package_command
            && package.get(package_config + 1) == Some(&"$env:CARGO_TEMP_CONFIG")
            && package.get(package_command + 1) == Some(&"publish-dry-run"))
        {
            return Err(
                "package command must be cargo --config <temp config> xtask publish-dry-run"
                    .to_string(),
            );
        }
        packaged_stage_contract(workflow)?;
        let install_command = position(&install, "install")?;
        let install_target = position(&install, "--target-dir")?;
        let install_path = position(&install, "--path")?;
        if !(install_command < install_target
            && install_target < install_path
            && install.get(install_path + 1) == Some(&"$packageDir.FullName"))
        {
            return Err(
                "install command must order install, target-dir, and --path package dir"
                    .to_string(),
            );
        }
        if !packaged_temp_wiring_is_complete(workflow) {
            return Err(
                "Cargo temp process assignments and cross-step exports must be complete"
                    .to_string(),
            );
        }
        for required in [
            "$env:CARGO_TEMP_DIR = Join-Path $temp 'cargo-temp'",
            "$env:CARGO_TEMP_CONFIG = Join-Path $temp 'cargo-package-config.toml'",
            "$env:CARGO_TARGET_DIR = Join-Path $temp 'cargo-target'",
            "$env:TEMP = $env:CARGO_TEMP_DIR",
            "$env:TMP = $env:CARGO_TEMP_DIR",
            "$env:TMPDIR = $env:CARGO_TEMP_DIR",
            "TEMP = { value = '$tomlTemp', force = true, relative = false }",
            "TMP = { value = '$tomlTemp', force = true, relative = false }",
            "TMPDIR = { value = '$tomlTemp', force = true, relative = false }",
            "New-Item -ItemType Directory -Force -Path $env:CARGO_HOME, $env:CARGO_TARGET_DIR, $env:CARGO_TEMP_DIR",
            "\"CARGO_TEMP_DIR=$env:CARGO_TEMP_DIR\" >> $env:GITHUB_ENV",
            "\"CARGO_TEMP_CONFIG=$env:CARGO_TEMP_CONFIG\" >> $env:GITHUB_ENV",
            "\"CARGO_TARGET_DIR=$env:CARGO_TARGET_DIR\" >> $env:GITHUB_ENV",
            "\"TEMP=$env:TEMP\" >> $env:GITHUB_ENV",
            "\"TMP=$env:TMP\" >> $env:GITHUB_ENV",
            "\"TMPDIR=$env:TMPDIR\" >> $env:GITHUB_ENV",
            "cargo_temp_config = $env:CARGO_TEMP_CONFIG",
            "temp = $env:TEMP",
            "tmp = $env:TMP",
            "tmpdir = $env:TMPDIR",
        ] {
            if !lines.iter().any(|line| line.contains(required)) {
                return Err(format!("workflow must contain {required:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn packaged_qualification_vsix_compile_uses_external_cargo_config() -> Result<(), String> {
        let workflow = include_str!("../../.github/workflows/windows-packaged-qualification.yml");
        let lines = workflow.lines().map(str::trim).collect::<Vec<_>>();
        let isolate = lines
            .iter()
            .position(|line| line.starts_with("- name: Isolate package installation"))
            .ok_or_else(|| "workflow must isolate package installation".to_string())?;
        let compile = lines
            .iter()
            .position(|line| line.contains("xtask vscode-compile"))
            .ok_or_else(|| "workflow must compile the VSIX through xtask".to_string())?;
        if compile <= isolate {
            return Err("VSIX compile must run after Cargo isolation".to_string());
        }
        let command = lines[compile];
        let cargo_invocation = command
            .split(';')
            .map(str::trim)
            .find(|segment| segment.contains("xtask vscode-compile"))
            .ok_or_else(|| "VSIX compile command must contain a Cargo invocation".to_string())?;
        for required in [
            "cargo --config $env:CARGO_TEMP_CONFIG",
            "xtask vscode-compile",
        ] {
            if !cargo_invocation.contains(required) {
                return Err(format!(
                    "VSIX compile must carry the external Cargo setting {required:?}"
                ));
            }
        }
        let unisolated = cargo_invocation.replace(
            "cargo --config $env:CARGO_TEMP_CONFIG xtask vscode-compile",
            "npm run compile",
        );
        if unisolated != "npm run compile" {
            return Err(
                "test fixture did not model the unisolated npm compile command".to_string(),
            );
        }
        if unisolated.contains("CARGO_TEMP_CONFIG") || unisolated.contains("CARGO_TARGET_DIR") {
            return Err(
                "unisolated compile mutation unexpectedly retained Cargo isolation".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn packaged_qualification_temp_contract_rejects_each_missing_export() {
        let workflow = include_str!("../../.github/workflows/windows-packaged-qualification.yml");
        let required = [
            "$env:CARGO_TEMP_CONFIG = Join-Path $temp 'cargo-package-config.toml'",
            "$env:CARGO_TARGET_DIR = Join-Path $temp 'cargo-target'",
            "$env:TEMP = $env:CARGO_TEMP_DIR",
            "$env:TMP = $env:CARGO_TEMP_DIR",
            "$env:TMPDIR = $env:CARGO_TEMP_DIR",
            "\"CARGO_TEMP_CONFIG=$env:CARGO_TEMP_CONFIG\" >> $env:GITHUB_ENV",
            "\"CARGO_TARGET_DIR=$env:CARGO_TARGET_DIR\" >> $env:GITHUB_ENV",
            "\"TEMP=$env:TEMP\" >> $env:GITHUB_ENV",
            "\"TMP=$env:TMP\" >> $env:GITHUB_ENV",
            "\"TMPDIR=$env:TMPDIR\" >> $env:GITHUB_ENV",
        ];
        for missing in required {
            let mutated = workflow.replacen(missing, "", 1);
            assert!(
                !mutated.contains(missing),
                "negative fixture retained {missing:?}"
            );
            assert!(
                !packaged_temp_wiring_is_complete(&mutated),
                "contract must reject missing {missing:?}"
            );
        }
    }

    #[test]
    fn packaged_qualification_stage_contract_rejects_each_missing_binding() -> Result<(), String> {
        let workflow = include_str!("../../.github/workflows/windows-packaged-qualification.yml");
        packaged_stage_contract(workflow)?;
        for missing in PACKAGED_STAGE_BINDINGS {
            let mutated = workflow.replacen(missing, "", 1);
            if mutated.contains(missing) {
                return Err(format!("negative fixture retained {missing:?}"));
            }
            if packaged_stage_contract(&mutated).is_ok() {
                return Err(format!("contract must reject missing {missing:?}"));
            }
        }
        let mutated = workflow.replacen(PACKAGED_STAGE_VERSION_BINDING, "", 1);
        if mutated == workflow || packaged_stage_contract(&mutated).is_ok() {
            return Err("contract must reject a binary whose commit is not checked".to_string());
        }
        // The lane this replaced: packaging the checkout's own crate.
        let stage = "cargo --config $env:CARGO_TEMP_CONFIG xtask publish-dry-run";
        let bare = "cargo --config $env:CARGO_TEMP_CONFIG package --target-dir $env:CARGO_TARGET_DIR -p ripr --locked";
        for mutated in [
            workflow.replacen(stage, bare, 1),
            workflow.replacen(stage, &format!("{bare}\n          {stage}"), 1),
        ] {
            if !mutated.contains(bare) {
                return Err("negative fixture did not package the checkout".to_string());
            }
            if packaged_stage_contract(&mutated).is_ok() {
                return Err("contract must reject packaging the checkout crate".to_string());
            }
        }
        // An install that drops the packaged contract or the lockfile.
        for (present, absent) in [
            (" --config $contractPatch install", " install"),
            (" --locked --root", " --root"),
        ] {
            let mutated = workflow.replacen(present, absent, 1);
            if mutated == workflow {
                return Err(format!("negative fixture did not find {present:?}"));
            }
            if packaged_stage_contract(&mutated).is_ok() {
                return Err(format!(
                    "contract must reject an install without {present:?}"
                ));
            }
        }
        Ok(())
    }
}
