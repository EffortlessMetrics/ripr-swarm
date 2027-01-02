#[path = "file_policy_native_receipt.rs"]
mod native_receipt;
pub(crate) use native_receipt::{native_compiler_probe, run_native_policy};
#[path = "file_policy_test_lists.rs"]
mod test_lists;
pub(crate) use test_lists::check_selectors_in_test_lists;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use crate::run::{COMMAND_DIAGNOSTIC_DISCLOSURE, CommandDiagnostic, TimedOutput};
use crate::{
    FilePolicyHost, FilePolicyTestCommand, FixKind, PolicyDisclosure, PolicyReportSpec,
    capture_output_with_timeout, collect_files, finish_policy_report_with_disclosures,
    is_cargo_test_command, is_file_policy_candidate, is_non_rust_programming_candidate,
    matches_any_glob, non_rust_programming_retention_reason, normalize_path,
    read_file_policy_allowlist, read_file_policy_test_commands,
};

const TEST_COVERED_BY_LIST_TIMEOUT: Duration = Duration::from_mins(5);
/// Compile budget, separate from listing. A cold `cargo test --list` spends
/// almost all of its wall clock building; that must not be charged against
/// the list cap or reported as an unresolved `covered_by` pointer (#4141).
const TEST_COVERED_BY_BUILD_TIMEOUT: Duration = Duration::from_mins(30);

/// The longest single Cargo build `check_file_policy` itself allows. A caller
/// that bounds the whole check with a shorter deadline cuts the check off
/// inside its own documented budget (#12510).
#[cfg(all(test, windows))]
pub(crate) const FILE_POLICY_COVERED_BY_BUILD_BUDGET: Duration = TEST_COVERED_BY_BUILD_TIMEOUT;
const COVERED_BY_INSTRUMENT_PREFIX: &str = "covered_by_instrument_timeout:";
/// Infrastructure state: the spawn timed out while Cargo was blocked on a
/// build/package lock held by another process (#8793). Still an instrument
/// failure, never a policy violation and never a pass.
const COVERED_BY_LOCK_WAIT_PREFIX: &str = "covered_by_lock_wait_timeout:";
/// Cargo prints this line while it waits on a lock another process holds.
const CARGO_LOCK_WAIT_MARKER: &str = "waiting for file lock";
/// A spawn that timed out while only waiting on a cargo lock is retried this
/// many times, so time spent queued behind another process's build does not
/// consume the enumeration budget. The bound keeps the gate fail-closed.
const LOCK_WAIT_RETRIES: usize = 6;
/// Total wall-clock ceiling for one lock-wait retry sequence (#8939). The
/// attempt bound alone allows 7 spawns of the 30-minute build timeout (about
/// 3.5h). The sum of the lock-wait attempts' recorded durations is checked
/// after each attempt, so the sequence may overshoot by at most one spawn
/// timeout. 90 minutes lets three build-length lock waits clear and no more.
const LOCK_WAIT_CEILING: Duration = Duration::from_mins(90);
/// First word of the history line recording that the ceiling stopped retrying.
const LOCK_WAIT_CEILING_NOTE_PREFIX: &str = "xtask: lock-wait ceiling";
const INSTRUMENT_FAILURE_PHRASE: &str = "instrument timeout, not an unresolved pointer";

/// True when `error` is a `check-file-policy` instrument failure (timeout or
/// lock wait), as opposed to a policy violation. `precommit` uses this to run
/// its remaining checks and still fail at the end.
pub(crate) fn is_covered_by_instrument_failure(error: &str) -> bool {
    // Anchored to the first line, which the validator formats itself. Later
    // lines embed arbitrary cargo stdout/stderr, which must not be able to
    // turn a real failure into an infrastructure one.
    error.lines().next().is_some_and(|first| {
        first.contains(&format!(
            "enumeration did not finish ({INSTRUMENT_FAILURE_PHRASE})"
        ))
    })
}

/// The lock line, only while cargo was still blocked on it: cargo keeps the
/// line after it acquires the lock and goes on to compile, so a lock line
/// followed by any other output is a stale mention, not a lock wait.
fn lock_wait_note(stderr: &str) -> Option<&str> {
    stderr
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .filter(|line| line.contains(CARGO_LOCK_WAIT_MARKER))
}

/// Run `capture`, retrying while the only observed cause of a timeout is a
/// cargo lock wait. Any other timeout, exhausted lock-wait retries, or an
/// exhausted [`LOCK_WAIT_CEILING`] (summed from the recorded attempt
/// durations, so no clock is read) is returned as a timed-out output and stays
/// a failure.
fn capture_past_lock_wait(
    spawn: &CoveredBySpawn,
    capture: &mut impl FnMut(&CoveredBySpawn) -> Result<TimedOutput, String>,
) -> Result<TimedOutput, String> {
    let mut attempts = 0;
    let mut waited = Duration::ZERO;
    loop {
        let mut output = capture(spawn)?;
        let lock_wait = output.timed_out && lock_wait_note(&output.stderr).is_some();
        if lock_wait {
            waited = waited.saturating_add(output.duration);
        }
        let ceiling_exhausted = lock_wait && waited >= LOCK_WAIT_CEILING;
        if lock_wait && !ceiling_exhausted && attempts < LOCK_WAIT_RETRIES {
            attempts += 1;
            continue;
        }
        // History lines are kept ahead of cargo's own output so the last-line
        // lock check above is unaffected.
        if ceiling_exhausted {
            output.stderr = format!(
                "{LOCK_WAIT_CEILING_NOTE_PREFIX} of {LOCK_WAIT_CEILING:?} exhausted after {waited:?} blocked on a cargo lock\n{}",
                output.stderr
            );
        }
        if attempts > 0 {
            output.stderr = format!(
                "xtask: retried {attempts} time(s) while blocked on a cargo lock (final attempt took {:?})\n{}",
                output.duration, output.stderr
            );
        }
        return Ok(output);
    }
}

/// Validate the repository's non-Rust file policy and write its standard
/// report. The parser and shared path predicates remain in `main.rs` until
/// their other policy/report consumers can move in a later slice.
/// Whether `check-file-policy` builds test binaries to enumerate the
/// test-valued `covered_by` selectors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CoverageEnumeration {
    /// Only the explicit hosted join. The ordinary CI and standalone paths
    /// continue to enumerate all applicable selectors in this process.
    HostedGate(native_receipt::PendingReceipt),
    /// The hosted gates job beside the test shards: as `Enumerate`, except that
    /// each selector the shard verifier can look up in the shards' own test
    /// lists is left to it (Rule 12, #20418).
    LeaveToTestShards,
    /// Build and list every applicable selector. Hosted `ci-policy` and the
    /// standalone `cargo xtask check-file-policy` always use this.
    Enumerate,
    /// Local `precommit` for a change set that can change a listing. As
    /// `Enumerate`, except that a library unit-test selector that resolves in
    /// source (`library_selector`) is accepted without building the library
    /// test target; its row says it was not listed. A selector that does not
    /// resolve is built and listed as usual (#13705).
    EnumerateResolvingLibrarySelectorsInSource,
    /// Local `precommit` for a change set that cannot reach some workspace
    /// packages (RIPR-SPEC-0280 Rule 9, #14201). As
    /// `EnumerateResolvingLibrarySelectorsInSource`, except that a selector
    /// `cargo test -p <package> ...` naming one of `unreached` is not built or
    /// listed: no changed path lies in that package or in a file it compiles
    /// from elsewhere, so its listing equals the merge base's. Its row says it
    /// was not enumerated, and the run retains no coverage subject.
    EnumerateReachedPackages { unreached: Vec<String> },
    /// The local `precommit` change set touches no Rust source, manifest,
    /// workspace-wide Rust control file or `policy/` path and deletes or
    /// renames no path, so no selector's
    /// listing can differ from the merge base. The selectors are still parsed;
    /// no Cargo build runs and no coverage is claimed (#13705).
    SkipUnaffectedChangeSet,
}

impl CoverageEnumeration {
    /// Whether a library unit-test selector that resolves in source is
    /// accepted without a build (Rule 7).
    fn resolves_library_selectors_in_source(&self) -> bool {
        matches!(
            self,
            Self::EnumerateResolvingLibrarySelectorsInSource
                | Self::EnumerateReachedPackages { .. }
        )
    }

    /// Packages whose selectors this run leaves unenumerated (Rule 9).
    fn unreached_packages(&self) -> &[String] {
        match self {
            Self::EnumerateReachedPackages { unreached } => unreached,
            _ => &[],
        }
    }
}

/// Disclosure row published in place of coverage observations when the
/// enumeration is skipped. It must never read as an enumerated selector.
const COVERAGE_NOT_ENUMERATED_DISCLOSURE: &str = "not_enumerated; the unaffected change set contains only readable UTF-8 text, touches no Rust source, manifest, workspace-wide Rust control file or `policy/` path, and deletes or renames no path. This run built and listed no test-valued selector and supplies no fresh listing.";

pub(crate) fn check_file_policy() -> Result<(), String> {
    check_file_policy_with(CoverageEnumeration::Enumerate)
}

pub(crate) fn check_file_policy_with(enumeration: CoverageEnumeration) -> Result<(), String> {
    let report_file = if matches!(enumeration, CoverageEnumeration::HostedGate(_)) {
        "file-policy-native-gate.md"
    } else {
        "file-policy.md"
    };
    let policy_path = "policy/non-rust-allowlist.toml";
    let mut diagnostics = Vec::new();
    let report_input_error = |phase: &str, error: &str| {
        file_policy_failure_report(phase, error, &[], |body| {
            crate::write_report(report_file, body)
        })
    };
    let allowlist = match read_file_policy_allowlist(policy_path) {
        Ok(allowlist) => allowlist,
        Err(error) => return report_input_error("policy declarations", &error),
    };
    let violations = match file_policy_path_violations(&allowlist) {
        Ok(violations) => violations,
        Err(error) => return report_input_error("file enumeration", &error),
    };
    let commands = read_file_policy_test_commands(policy_path);
    let enumerated = if violations.is_empty() {
        coverage_for(&enumeration, commands, |commands| {
            let in_source =
                |command: &str| super::library_selector::resolve_in_source(Path::new("."), command);
            let (to_validate, unreached) = partition_unreached_packages(
                commands,
                FilePolicyHost::current()?,
                enumeration.unreached_packages(),
            );
            let (to_validate, left) = if enumeration == CoverageEnumeration::LeaveToTestShards {
                test_lists::partition_left_to_test_shards(to_validate, FilePolicyHost::current()?)
            } else {
                (to_validate, Vec::new())
            };
            let mut observations = validate_test_covered_by_recorded(
                policy_path,
                &to_validate,
                &mut diagnostics,
                enumeration
                    .resolves_library_selectors_in_source()
                    .then_some(&in_source),
                match &enumeration {
                    CoverageEnumeration::HostedGate(gate) => Some(&gate.deadline),
                    _ => None,
                },
            )?;
            observations.extend(unreached);
            observations.extend(left);
            observations.sort_by_key(|row| row.selector.line);
            Ok(observations)
        })
    } else {
        commands.map(|_| None)
    };
    let coverage = match enumerated {
        Ok(coverage) => coverage,
        Err(error) => {
            return file_policy_failure_report(
                "coverage enumeration",
                &error,
                &diagnostics,
                |body| crate::write_report(report_file, body),
            );
        }
    };
    let result = finish_policy_report_with_disclosures(
        PolicyReportSpec {
            report_file,
            check: "check-file-policy",
            why_it_matters: "Rust and xtask are the default implementation surface so repo automation stays typed, tested, and reviewable.",
            fix_kind: FixKind::PolicyExceptionRequired,
            recommended_fixes: &[
                "Move implementation or automation logic into Rust/xtask.",
                "If the file belongs to an approved surface, add an allowlist entry with owner and reason.",
                "Shorten a repository path that exceeds the Windows checkout length bound; it has no allowlist.",
            ],
            rerun_command: "cargo xtask check-file-policy",
            exception_template: Some(
                "policy/non-rust-allowlist.toml entry:\n[[allow]]\nglob = \"path/**/*.ext\"\nkind = \"surface_kind\"\nowner = \"team/area\"\nsurface = \"docs|editor|fixtures|policy|rust|ci\"\nclassification = \"production|test|tooling|generated|config|docs|fixture|metadata\"\nreason = \"why this must remain non-Rust or declarative\"\ncovered_by = [\"cargo xtask check-file-policy\"]",
            ),
        },
        &violations,
        &[PolicyDisclosure {
            heading: "Test-valued coverage applicability".to_string(),
            intro: "Applicable selectors must enumerate nonzero tests. Enumeration is not test execution. Host-inapplicable selectors are not enumerated and confer no coverage on this host.".to_string(),
            items: if violations.is_empty() {
                let mut items = coverage_disclosure_items(coverage.as_deref());
                if matches!(enumeration, CoverageEnumeration::HostedGate(_)) {
                    items.insert(0, "full_proof_pending; packed RIPR selectors require the companion native inventory on this checkout and attempt.".to_string());
                }
                items
            } else {
                vec!["not_enumerated; source paths violate file policy. No covered_by build or listing ran.".to_string()]
            },
        }, PolicyDisclosure {
            heading: "Cargo child command diagnostics".to_string(),
            intro: format!("{COMMAND_DIAGNOSTIC_DISCLOSURE} Capture scope: actual covered-by warmup/list calls only. Reused listings, skipped warmups and host-inapplicable selectors add no executed rows."),
            items: diagnostics.iter().map(CommandDiagnostic::render).collect(),
        }],
    );
    if !matches!(enumeration, CoverageEnumeration::HostedGate(_))
        && retains_coverage_subject(result.is_ok(), coverage.as_deref())
    {
        // The sidecar only serves the Windows advisory admission step, which
        // refuses a report without it. A passing policy run must not become a
        // failure where git HEAD is unavailable (source export, no commits), so
        // report the write failure and withhold any stale sidecar instead.
        if let Err(error) = super::file_policy_retained_evidence::write_retained_subject() {
            eprintln!("warning: {error}");
            super::file_policy_retained_evidence::remove_retained_subject();
        }
    } else {
        super::file_policy_retained_evidence::remove_retained_subject();
    }
    result
}

fn file_policy_path_violations(allowlist: &[crate::GlobAllow]) -> Result<Vec<String>, String> {
    let mut violations = Vec::new();
    let files = collect_files(Path::new("."))?;
    for path in files {
        let normalized = normalize_path(&path);
        if !is_file_policy_candidate(&normalized) {
            continue;
        }
        if normalized.ends_with(".rs") {
            continue;
        }
        if !matches_any_glob(allowlist, &normalized) {
            violations.push(format!(
                "unapproved non-Rust programming/declarative file: {normalized}\n  preferred: implement automation in Rust/xtask or add a policy allowlist entry with owner and reason"
            ));
            continue;
        }
        if is_non_rust_programming_candidate(&normalized)
            && non_rust_programming_retention_reason(&normalized).is_none()
        {
            violations.push(format!(
                "non-Rust programming file lacks a keep-non-Rust retention rule: {normalized}\n  preferred: convert implementation/test automation to Rust/xtask unless the file is bound to an approved non-Rust runtime surface"
            ));
        }
    }
    violations.extend(super::path_length::repo_path_length_violations()?);
    Ok(violations)
}

fn file_policy_failure_report(
    phase: &str,
    error: &str,
    diagnostics: &[CommandDiagnostic],
    mut write: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    super::file_policy_retained_evidence::remove_retained_subject();
    // Preserve the original enumerator failure, including instrument failures,
    // without routing it through a renderer that calls it a policy violation.
    let body = format!(
        "# check-file-policy\n\nStatus: stopped during {phase}\n\nOriginal failure:\n```text\n{error}\n```\n\n## Cargo child command diagnostics\n\n{COMMAND_DIAGNOSTIC_DISCLOSURE}\n\n{}\n",
        diagnostics
            .iter()
            .map(|row| format!("- {}", row.render()))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    match write(&body) {
        Ok(()) => Err(error.to_string()),
        Err(report_error) => Err(format!(
            "{error}; failed to publish current file-policy report: {report_error}"
        )),
    }
}

#[derive(Debug)]
struct TestCoverageObservation {
    selector: FilePolicyTestCommand,
    host: FilePolicyHost,
    // None is explicitly inapplicable, never a successful empty enumeration.
    selected: Option<Vec<String>>,
    // Retain the original libtest output for the controller to parse independently.
    listing: Option<String>,
    // The tests were read from source, not listed from a built test target.
    resolved_in_source: bool,
    // Not built or listed: the local change set cannot reach the selector's
    // package (Rule 9). `selected` is then `None`.
    package_unreached: bool,
    // Not listed here: the shard verifier looks the selector up in the lists of
    // the tests that ran (Rule 12). `selected` is then `None`.
    left_to_test_shards: bool,
}

const PACKET_COMMON_COMMAND: &str =
    "cargo test -p xtask --bin xtask --locked --offline portable_consumer";
pub(super) const PACKET_NATIVE_COMMAND: &str =
    "cargo test -p ripr --locked --offline --test suite_n_p portable_consumer_packet::";
const PACKET_COMMON_SUBJECTS: [&str; 2] = [
    "portable_consumer::tests::consumer_source_does_not_search_path_or_open_a_network_client",
    "portable_consumer::tests::packet_digest_matches_the_producer_formula",
];
pub(super) const PACKET_NATIVE_SUBJECTS: [&str; 2] = [
    "portable_consumer_packet::native_packet_analyzes_a_boundary_gap_without_path_or_compiler_fallback",
    "portable_consumer_packet::native_packet_pilot_consumes_the_summary_artifact",
];

/// The coverage this run observed: `Some` after an accepted enumeration,
/// `None` when the enumeration was skipped. The selectors are parsed in both
/// modes, so a malformed declaration still fails a run that builds nothing.
/// `enumerate` is the only place a Cargo build can start, and it is not called
/// when the enumeration is skipped.
fn coverage_for(
    enumeration: &CoverageEnumeration,
    commands: Result<Vec<FilePolicyTestCommand>, String>,
    enumerate: impl FnOnce(&[FilePolicyTestCommand]) -> Result<Vec<TestCoverageObservation>, String>,
) -> Result<Option<Vec<TestCoverageObservation>>, String> {
    let commands = commands?;
    match enumeration {
        CoverageEnumeration::HostedGate(gate) => gate.enumerate(&commands, enumerate).map(Some),
        CoverageEnumeration::Enumerate
        | CoverageEnumeration::LeaveToTestShards
        | CoverageEnumeration::EnumerateResolvingLibrarySelectorsInSource
        | CoverageEnumeration::EnumerateReachedPackages { .. } => {
            accept_file_policy_coverage(|| enumerate(&commands)).map(Some)
        }
        CoverageEnumeration::SkipUnaffectedChangeSet => Ok(None),
    }
}

/// Whether a finished run keeps its retained coverage subject. A failed run
/// never does. Neither does a run that skipped enumeration: the sidecar would
/// otherwise vouch for coverage this run did not observe. The same holds for
/// a run with a selector resolved in source instead of listed, or left
/// unenumerated because the change set cannot reach its package.
fn retains_coverage_subject(passed: bool, coverage: Option<&[TestCoverageObservation]>) -> bool {
    passed
        && coverage.is_some_and(|rows| {
            rows.iter().all(|row| {
                !row.resolved_in_source && !row.package_unreached && !row.left_to_test_shards
            })
        })
}

/// Report rows for the coverage disclosure: one per observation, or the
/// single not-enumerated row when the enumeration was skipped.
fn coverage_disclosure_items(coverage: Option<&[TestCoverageObservation]>) -> Vec<String> {
    match coverage {
        Some(coverage) => coverage
            .iter()
            .map(TestCoverageObservation::render)
            .collect(),
        None => vec![COVERAGE_NOT_ENUMERATED_DISCLOSURE.to_string()],
    }
}

/// The production acceptance boundary for fresh file-policy inventories.
/// Reuse the enumeration already paid for by this gate; never read a retained
/// report or launch another Cargo inventory to establish packet coverage.
fn accept_file_policy_coverage(
    enumerate: impl FnOnce() -> Result<Vec<TestCoverageObservation>, String>,
) -> Result<Vec<TestCoverageObservation>, String> {
    let coverage = enumerate()?;
    validate_packet_coverage(&coverage)?;
    Ok(coverage)
}

// The canonical command is mandatory. Whitespace and Cargo's network/lock
// flags cannot turn a second copy into a different test selection.
fn same_packet_selection(command: &str, packet: &str) -> bool {
    fn words(command: &str) -> impl Iterator<Item = &str> {
        command
            .split_whitespace()
            .filter(|word| !matches!(*word, "--locked" | "--offline"))
    }
    words(command).eq(words(packet))
}

fn validate_packet_coverage(coverage: &[TestCoverageObservation]) -> Result<(), String> {
    let observation = |command: &str| -> Result<&TestCoverageObservation, String> {
        let mut matching = coverage
            .iter()
            .filter(|row| same_packet_selection(&row.selector.command, command));
        let row = matching
            .next()
            .filter(|row| row.selector.command == command)
            .ok_or_else(|| format!("packet coverage selector absent: {command}"))?;
        if matching.next().is_some() {
            return Err(format!("duplicate packet coverage selector: {command}"));
        }
        Ok(row)
    };
    let common = observation(PACKET_COMMON_COMMAND)?;
    if common.selector.host.is_some() {
        return Err("common packet coverage must be declared for all hosts".to_string());
    }
    validate_packet_subjects(common, &PACKET_COMMON_SUBJECTS)?;

    let native = observation(PACKET_NATIVE_COMMAND)?;
    if native.host != common.host || native.selector.host != Some(FilePolicyHost::Unix) {
        return Err(
            "native packet coverage host/declaration disagrees with common coverage".to_string(),
        );
    }
    match native.host {
        FilePolicyHost::Unix | FilePolicyHost::Linux | FilePolicyHost::Macos => {
            validate_packet_subjects(native, &PACKET_NATIVE_SUBJECTS)
        }
        FilePolicyHost::Windows if native.selected.is_none() => Ok(()),
        FilePolicyHost::Windows => {
            Err("Windows native packet coverage must remain not enumerated".to_string())
        }
    }
}

fn validate_packet_subjects(
    row: &TestCoverageObservation,
    required: &[&str],
) -> Result<(), String> {
    // Rule 9: the listing equals the merge base's, which hosted qualification
    // enumerated; this run claims nothing for it and retains no subject.
    // Rule 12: the shard verifier checks the same subjects in its lists.
    if row.package_unreached || row.left_to_test_shards {
        return Ok(());
    }
    let selected = row.selected.as_ref().ok_or_else(|| {
        format!(
            "applicable packet coverage was not enumerated: {}",
            row.selector.command
        )
    })?;
    if selected.len() < required.len()
        || selected.iter().any(|name| {
            name.is_empty()
                || name.contains([',', '[', ']', ';'])
                || name.contains(char::is_whitespace)
        })
        || required
            .iter()
            .any(|name| !selected.iter().any(|test| test.as_str() == *name))
    {
        return Err(format!(
            "packet coverage lost exact selected subjects: {}: {selected:?}",
            row.selector.command
        ));
    }
    Ok(())
}

impl TestCoverageObservation {
    fn render(&self) -> String {
        let declared = self.selector.host.map_or("all", FilePolicyHost::name);
        let status = match &self.selected {
            Some(tests) if self.resolved_in_source => format!(
                "applicable; resolved_in_source={}; not_listed; tests=[{}]",
                tests.len(),
                tests.join(", ")
            ),
            Some(tests) => format!(
                "applicable; selected={}; tests=[{}]",
                tests.len(),
                tests.join(", ")
            ),
            None if self.package_unreached => {
                "applicable; not_enumerated; package_unreached_by_local_change; not_listed"
                    .to_string()
            }
            None if self.left_to_test_shards => {
                "applicable; not_listed_here; left_to_test_shards".to_string()
            }
            None => "not_applicable; selected=not_enumerated".to_string(),
        };
        format!(
            "line {}; host={}; declared={declared}; {status}; `{}`",
            self.selector.line,
            self.host.name(),
            self.selector.command
        )
    }
}

#[cfg(test)]
fn validate_test_covered_by(
    path: &str,
    commands: &[FilePolicyTestCommand],
) -> Result<Vec<TestCoverageObservation>, String> {
    validate_test_covered_by_recorded(path, commands, &mut Vec::new(), None, None)
}

/// Announce a Cargo child on stderr before and after it runs. A caller that
/// outlives its own deadline (the isolated policy-facade test, #12510) carries
/// this stream in its diagnostic, so a stall names the Cargo command it was
/// inside and how long earlier ones took instead of only the phase.
fn announce_cargo_child<T>(label: &str, run: impl FnOnce() -> T) -> T {
    announce_cargo_child_to(&mut std::io::stderr(), label, run)
}

fn announce_cargo_child_to<T>(
    out: &mut impl std::io::Write,
    label: &str,
    run: impl FnOnce() -> T,
) -> T {
    // Diagnostics only: a failed stderr write must not change the check.
    let _ = writeln!(out, "policy cargo child start: {label}");
    let started = std::time::Instant::now();
    let result = run();
    let _ = writeln!(
        out,
        "policy cargo child done after {}s: {label}",
        started.elapsed().as_secs()
    );
    result
}

/// Names the exact Cargo invocation, so two stalled selectors with the same
/// description stay distinguishable.
fn cargo_child_label(description: &str, args: &[String]) -> String {
    format!("{description}: cargo {}", args.join(" "))
}

/// The single `-p`/`--package` value of a selector, or `None` for any other
/// shape (no package, several packages, `--manifest-path`, `--workspace`,
/// `--all`). Only a selector with exactly one named package can be left out
/// under Rule 9.
fn selector_package(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    if words.next() != Some("cargo") || words.next() != Some("test") {
        return None;
    }
    let mut package = None;
    while let Some(word) = words.next() {
        match word {
            "--" => break,
            "-p" | "--package" => {
                if package.is_some() {
                    return None;
                }
                package = Some(words.next()?);
            }
            "--manifest-path" | "--workspace" | "--all" => return None,
            word if word.starts_with("--package=")
                || word.starts_with("--manifest-path")
                || word.starts_with("-p") && word.len() > 2 =>
            {
                return None;
            }
            _ => {}
        }
    }
    package
}

/// Splits the selectors into those to validate as usual and observations for
/// the applicable ones whose package is in `unreached` (Rule 9). A selector
/// for another host stays with the usual path, which reports it as
/// inapplicable without building.
fn partition_unreached_packages(
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
    unreached: &[String],
) -> (Vec<FilePolicyTestCommand>, Vec<TestCoverageObservation>) {
    let mut to_validate = Vec::new();
    let mut left_out = Vec::new();
    for selector in commands {
        let applicable = selector
            .host
            .is_none_or(|declared| declared.applies_to(host));
        let skipped = applicable
            && selector_package(&selector.command)
                .is_some_and(|package| unreached.iter().any(|name| name == package));
        if skipped {
            left_out.push(TestCoverageObservation {
                selector: selector.clone(),
                host,
                selected: None,
                listing: None,
                resolved_in_source: false,
                package_unreached: true,
                left_to_test_shards: false,
            });
        } else {
            to_validate.push(selector.clone());
        }
    }
    (to_validate, left_out)
}

/// Resolves one selector command to test names without a build, or `None`
/// when the selector must be built and listed.
type SourceResolver<'a> = &'a dyn Fn(&str) -> Option<Vec<String>>;

/// Splits the selectors into those to build and list, and observations for
/// the applicable ones `in_source` resolves. A selector for another host is
/// never resolved here: it stays with the build path, which reports it as
/// inapplicable without building.
fn partition_resolved_in_source(
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
    in_source: Option<SourceResolver<'_>>,
) -> (Vec<FilePolicyTestCommand>, Vec<TestCoverageObservation>) {
    let mut to_list = Vec::new();
    let mut resolved = Vec::new();
    for selector in commands {
        let tests = in_source
            .filter(|_| {
                selector
                    .host
                    .is_none_or(|declared| declared.applies_to(host))
            })
            .and_then(|resolve| resolve(&selector.command))
            .filter(|tests| !tests.is_empty());
        match tests {
            Some(tests) => resolved.push(TestCoverageObservation {
                selector: selector.clone(),
                host,
                selected: Some(tests),
                listing: None,
                resolved_in_source: true,
                package_unreached: false,
                left_to_test_shards: false,
            }),
            None => to_list.push(selector.clone()),
        }
    }
    (to_list, resolved)
}

const LIB_TEST_AREAS_ENV: &str = "RIPR_LIB_TEST_AREAS";

/// The override that makes a covered_by child build the ordinary `ripr` lib
/// tests. A partial lib-test build (#17707) would list only some areas'
/// tests, so a caller's non-empty selection is replaced by the empty value,
/// which is the ordinary build.
///
/// A caller that selected nothing gets no override. `crates/ripr/build.rs`
/// declares `rerun-if-env-changed` for the variable, and Cargo tells an unset
/// variable from an empty one. Setting the empty value in a child of a caller
/// that left it unset recompiled `ripr` in the child, and again in the next
/// Cargo command that ran without it: about seven minutes of each hosted
/// gates job.
fn ordinary_lib_test_build_env(
    exported: Option<&std::ffi::OsStr>,
) -> Option<(&'static str, &'static str)> {
    exported
        .is_some_and(|value| !value.is_empty())
        .then_some((LIB_TEST_AREAS_ENV, ""))
}

fn validate_test_covered_by_recorded(
    path: &str,
    commands: &[FilePolicyTestCommand],
    diagnostics: &mut Vec<CommandDiagnostic>,
    in_source: Option<SourceResolver<'_>>,
    deadline: Option<&native_receipt::NativeDeadline>,
) -> Result<Vec<TestCoverageObservation>, String> {
    let host = FilePolicyHost::current()?;
    // Only local precommit supplies a resolver and a bounded build-job cap.
    let jobs = in_source.map(|_| crate::cargo_job_cap::local_precommit_job_envs());
    let source_bytes = |source: &str| {
        crate::cargo_job_cap::test_program_source_bytes(source, &|path| {
            std::fs::read_to_string(path).ok()
        })
    };
    let exported_areas = std::env::var_os(LIB_TEST_AREAS_ENV);
    let envs_for = |args: &[String]| {
        covered_by_child_envs(jobs, args, &source_bytes, exported_areas.as_deref())
    };
    // Main's opportunistic combined preparation may fall back after a
    // failed status. A receipt capture/cleanup error must stop all spawns.
    let mut fatal: Option<String> = None;
    // Say once per reason when the size guard alone keeps a build at one job.
    let mut size_guard_notices = std::collections::BTreeSet::new();
    validate_test_covered_by_resolved_with(
        path,
        commands,
        host,
        diagnostics,
        in_source,
        |spawn| {
            let envs = envs_for(&spawn.args);
            if let Some(notice) =
                jobs.and_then(|jobs| jobs.size_guard_notice(&spawn.args, &source_bytes))
                && size_guard_notices.insert(notice.clone())
            {
                eprintln!("precommit: {notice}");
            }
            let capture = |timeout| {
                announce_cargo_child(&cargo_child_label(spawn.description, &spawn.args), || {
                    if deadline.is_some() {
                        return crate::run::capture_output_with_timeout_typed(
                            "cargo",
                            &spawn.args,
                            &envs,
                            timeout,
                            spawn.description,
                        )
                        .map_err(crate::run::TimedCaptureError::into_message);
                    }
                    capture_output_with_timeout(
                        "cargo",
                        &spawn.args,
                        &envs,
                        timeout,
                        spawn.description,
                    )
                })
            };
            let Some(deadline) = deadline else {
                return capture(spawn.timeout);
            };
            if let Some(error) = &fatal {
                return Err(error.clone());
            }
            let result = deadline.capture(spawn.timeout, capture);
            if let Err(error) = &result {
                fatal = Some(error.clone());
            }
            result
        },
        |args| {
            let mut key = preparation_key(args)?;
            // Bind reuse to the effective environment of the child these
            // arguments start, including overrides. A member of a combined
            // build is keyed by its own build's environment, which is what
            // the later reuse lookup compares. The two can differ only in
            // the job count, which does not change what Cargo builds.
            key.environment
                .extend(envs_for(args).iter().map(|(name, value)| {
                    (
                        std::ffi::OsString::from(name),
                        std::ffi::OsString::from(value),
                    )
                }));
            Some(key)
        },
    )
}

/// The environment overrides for one `covered_by` Cargo child.
///
/// `jobs` is present only under local `precommit`. A child that builds only
/// small integration tests beside one large library is not held to one job
/// (RIPR-SPEC-0280 Rule 8, #14201); every other child keeps the cap. Without
/// `jobs` (hosted `ci-policy`, standalone `check-file-policy`) no job count
/// is imposed for any argv. `exported_areas` is the caller's lib-test area
/// selection, which [`ordinary_lib_test_build_env`] replaces only when set.
fn covered_by_child_envs(
    jobs: Option<&crate::cargo_job_cap::JobEnvs>,
    args: &[String],
    source_bytes: &dyn Fn(&str) -> Option<u64>,
    exported_areas: Option<&std::ffi::OsStr>,
) -> Vec<(&'static str, &'static str)> {
    let mut envs = jobs
        .map(|jobs| jobs.for_cargo_args(args, source_bytes).to_vec())
        .unwrap_or_default();
    envs.extend(ordinary_lib_test_build_env(exported_areas));
    envs
}

fn validate_test_covered_by_resolved_with(
    path: &str,
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
    diagnostics: &mut Vec<CommandDiagnostic>,
    in_source: Option<SourceResolver<'_>>,
    capture: impl FnMut(&CoveredBySpawn) -> Result<TimedOutput, String>,
    key_for: impl FnMut(&[String]) -> Option<PreparationKey>,
) -> Result<Vec<TestCoverageObservation>, String> {
    let (native, resolved) = partition_resolved_in_source(commands, host, in_source);
    let mut observations =
        validate_test_covered_by_combined_with(path, &native, host, diagnostics, capture, key_for)?;
    observations.extend(resolved);
    observations.sort_by_key(|row| row.selector.line);
    Ok(observations)
}

fn validate_test_covered_by_combined_with(
    path: &str,
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
    diagnostics: &mut Vec<CommandDiagnostic>,
    mut capture: impl FnMut(&CoveredBySpawn) -> Result<TimedOutput, String>,
    mut key_for: impl FnMut(&[String]) -> Option<PreparationKey>,
) -> Result<Vec<TestCoverageObservation>, String> {
    let mut warmed = BTreeSet::new();
    for plan in combined_preparation_plans(commands, host) {
        let spawn = CoveredBySpawn {
            args: plan.args,
            timeout: TEST_COVERED_BY_BUILD_TIMEOUT,
            description: "test-valued covered_by combined build",
        };
        // Bind preparation to the context that actually launched it. A cwd
        // or environment change during capture must not seed another context.
        let member_keys: Vec<_> = plan
            .members
            .into_iter()
            .filter_map(|member| {
                let args: Vec<_> = commands[member]
                    .command
                    .split_whitespace()
                    .skip(1)
                    .map(str::to_owned)
                    .collect();
                build_args_before_list(&args).and_then(|args| key_for(&args))
            })
            .collect();
        let captured = capture(&spawn);
        diagnostics.push(CommandDiagnostic::captured("cargo", &spawn.args, &captured));
        if captured.as_ref().is_ok_and(|output| {
            !output.timed_out && output.status.is_some_and(|status| status.success())
        }) {
            for key in member_keys {
                if key_for(&key.args).as_ref() == Some(&key) {
                    warmed.insert(key);
                }
            }
        }
    }
    validate_test_covered_by_warmed_with(
        path,
        commands,
        host,
        diagnostics,
        warmed,
        capture,
        key_for,
    )
}

#[cfg(test)]
fn validate_test_covered_by_recorded_with(
    path: &str,
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
    diagnostics: &mut Vec<CommandDiagnostic>,
    capture: impl FnMut(&CoveredBySpawn) -> Result<TimedOutput, String>,
) -> Result<Vec<TestCoverageObservation>, String> {
    validate_test_covered_by_warmed_with(
        path,
        commands,
        host,
        diagnostics,
        BTreeSet::new(),
        capture,
        preparation_key,
    )
}

fn validate_test_covered_by_warmed_with(
    path: &str,
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
    diagnostics: &mut Vec<CommandDiagnostic>,
    mut warmed: BTreeSet<PreparationKey>,
    mut capture: impl FnMut(&CoveredBySpawn) -> Result<TimedOutput, String>,
    mut key_for: impl FnMut(&[String]) -> Option<PreparationKey>,
) -> Result<Vec<TestCoverageObservation>, String> {
    validate_test_covered_by_with(path, commands, host, |args| {
        let spawns = enumeration_spawns(args);
        let warmup = spawns.len() == 2;
        let mut listed = None;
        for (index, spawn) in spawns.into_iter().enumerate() {
            let key = (index == 0 && warmup)
                .then(|| key_for(&spawn.args))
                .flatten();
            if key.as_ref().is_some_and(|key| warmed.contains(key)) {
                continue;
            }
            // One diagnostic row per attempt, so the time spent in earlier
            // lock-wait attempts is not lost from the report.
            let output = capture_past_lock_wait(&spawn, &mut |attempt| {
                let captured = capture(attempt);
                diagnostics.push(CommandDiagnostic::captured(
                    "cargo",
                    &attempt.args,
                    &captured,
                ));
                captured
            })?;
            if output.timed_out || !output.status.is_some_and(|status| status.success()) {
                return Ok(enumeration_result(output, spawn.timeout));
            }
            if let Some(key) = key {
                warmed.insert(key);
            }
            listed = Some(output);
        }
        let output = listed
            .ok_or_else(|| "test-valued covered_by enumeration produced no spawn".to_string())?;
        Ok(enumeration_result(output, TEST_COVERED_BY_LIST_TIMEOUT))
    })
}

/// One `cargo test --no-run` per package set, each covering every applicable
/// selector of that set whose build is only `-p`, `--lib`, `--bin`, `--test` and lock
/// flags. Selectors with any other shape are left to their own preparation. A
/// set with a single selector is also left to its own preparation. This is a
/// cache fill, not evidence: successful explicit-target members reuse its
/// preparation within this invocation. Every native listing still runs and
/// owns acceptance. Failure falls back to each selector's own preparation.
///
/// The sets are built separately on purpose. `-p ripr` in test mode adds
/// ripr's dev-dependencies, which changes the features of crates `xtask`
/// also uses (`tokio`, `libc`, `getrandom`). On Windows that made Cargo
/// recompile the `xtask` binary, about 95 s, every time the build switched
/// between `-p xtask` and `-p ripr -p xtask` (#12245). Keeping `xtask`
/// selectors out of any build that selects `ripr` leaves them with the same
/// build that `cargo xtask` made.
///
/// A `--lib` selector joins its package's set: the lib unit-test target shares
/// the package's feature set, so `-p ripr --lib` and `-p ripr --test …` build
/// in one Cargo invocation instead of two serial ones (#13705).
fn combined_preparation_plans(
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
) -> Vec<CombinedPreparation> {
    #[derive(Default)]
    struct Group {
        bins: BTreeSet<String>,
        tests: BTreeSet<String>,
        lib: bool,
        members: Vec<usize>,
        merged: usize,
    }
    let mut groups = BTreeMap::<BTreeSet<String>, Group>::new();
    for (index, selector) in commands.iter().enumerate() {
        if selector
            .host
            .is_some_and(|declared| !declared.applies_to(host))
            || !is_cargo_test_command(&selector.command)
        {
            continue;
        }
        let words = selector.command.split_whitespace().skip(2);
        let mut command_packages = BTreeSet::new();
        let mut command_bins = BTreeSet::new();
        let mut command_tests = BTreeSet::new();
        let mut command_lib = false;
        let mut words = words.peekable();
        let mut mergeable = true;
        while let Some(word) = words.next() {
            let target = match word {
                "-p" | "--package" => Some(&mut command_packages),
                "--bin" => Some(&mut command_bins),
                "--test" => Some(&mut command_tests),
                _ => None,
            };
            match target {
                Some(set) => match words.next() {
                    Some(value) if !value.starts_with('-') => {
                        set.insert(value.to_string());
                    }
                    _ => mergeable = false,
                },
                // A test-name filter or a lock flag does not change the build.
                // Positionals only filter which tests run, never what `--no-run`
                // compiles; a selector whose build a positional could change
                // must not reach this arm.
                None if matches!(word, "--locked" | "--offline") || !word.starts_with('-') => {}
                // `--lib` selects ripr's unit-test target within the same
                // package build; it adds a target, not a feature set (#13705).
                None if word == "--lib" => command_lib = true,
                None => mergeable = false,
            }
        }
        if mergeable && !command_packages.is_empty() {
            let group = groups.entry(command_packages).or_default();
            group.merged += 1;
            // Only explicit targets are covered by the union. A targetless
            // selector may name Cargo's broader default target set.
            if command_lib || !command_bins.is_empty() || !command_tests.is_empty() {
                group.members.push(index);
            }
            group.bins.extend(command_bins);
            group.tests.extend(command_tests);
            group.lib |= command_lib;
        }
    }
    groups
        .into_iter()
        .filter(|(_, group)| group.merged >= 2)
        .map(|(packages, group)| {
            let mut args = vec!["test".to_string(), "--no-run".to_string()];
            for package in packages {
                args.push("-p".to_string());
                args.push(package);
            }
            if group.lib {
                args.push("--lib".to_string());
            }
            for (flag, values) in [("--bin", group.bins), ("--test", group.tests)] {
                for value in values {
                    args.push(flag.to_string());
                    args.push(value);
                }
            }
            CombinedPreparation {
                args,
                members: group.members,
            }
        })
        .collect()
}

struct CombinedPreparation {
    args: Vec<String>,
    members: Vec<usize>,
}

#[cfg(test)]
fn combined_preparation_builds(
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
) -> Vec<Vec<String>> {
    combined_preparation_plans(commands, host)
        .into_iter()
        .map(|plan| plan.args)
        .collect()
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct PreparationKey {
    args: Vec<String>,
    cwd: std::path::PathBuf,
    environment: BTreeMap<std::ffi::OsString, std::ffi::OsString>,
}

fn preparation_key(args: &[String]) -> Option<PreparationKey> {
    Some(PreparationKey {
        args: preparation_args_identity(args),
        cwd: std::env::current_dir().ok()?,
        environment: std::env::vars_os().collect(),
    })
}

/// Cargo passes TESTNAME to the harness; it does not change a no-run build.
/// Recognize only unambiguous option forms here. Unknown or malformed argv
/// keeps its exact identity, so Cargo still decides acceptance. Spawn argv
/// and every native listing remain unchanged. This is invocation-local
/// preparation reuse, not acceptance of a persistent compilation artifact.
fn preparation_args_identity(args: &[String]) -> Vec<String> {
    const VALUES: &[&str] = &[
        "-p",
        "--package",
        "--exclude",
        "--bin",
        "--example",
        "--test",
        "--bench",
        "-F",
        "--features",
        "--target",
        "--profile",
        "--manifest-path",
        "--target-dir",
        "-j",
        "--jobs",
        "--config",
        "--color",
        "--message-format",
        "-Z",
    ];
    const FLAGS: &[&str] = &[
        "--no-run",
        "--no-fail-fast",
        "--workspace",
        "--all",
        "--lib",
        "--bins",
        "--examples",
        "--tests",
        "--benches",
        "--all-targets",
        "--all-features",
        "--no-default-features",
        "-r",
        "--release",
        "--locked",
        "--offline",
        "--frozen",
        "-q",
        "--quiet",
        "-v",
        "--verbose",
        "--keep-going",
    ];
    if args.first().map(String::as_str) != Some("test") || args.iter().any(|arg| arg.contains('\0'))
    {
        return args.to_vec();
    }
    let mut filter = None;
    let mut index = 1;
    while index < args.len() {
        let arg = args[index].as_str();
        if VALUES.contains(&arg) {
            let Some(value) = args.get(index + 1) else {
                return args.to_vec();
            };
            if value.is_empty() || value.starts_with('-') {
                return args.to_vec();
            }
            index += 2;
            continue;
        }
        if FLAGS.contains(&arg)
            || arg.split_once('=').is_some_and(|(name, value)| {
                name.starts_with("--") && VALUES.contains(&name) && !value.is_empty()
            })
        {
            index += 1;
            continue;
        }
        if arg.is_empty() || arg.starts_with('-') || filter.replace(index).is_some() {
            return args.to_vec();
        }
        index += 1;
    }
    let mut identity = args.to_vec();
    if let Some(index) = filter {
        identity.remove(index);
    }
    identity
}

/// One cargo spawn used to prove a test-valued `covered_by` pointer.
struct CoveredBySpawn {
    args: Vec<String>,
    timeout: Duration,
    description: &'static str,
}

/// Warm a cold compile under the build budget, then list under the list cap.
///
/// Ordinary `cargo test` pointers warm with `--no-run`. `cargo test --doc`
/// rejects `--no-run` (`can't skip running doc tests with --no-run`), and a
/// second `cargo test --doc -- --list` still runs `rustdoc --test` after the
/// library is fresh. That pointer is therefore enumerated once, under the
/// compile budget. A second spawn would put the doctest compile back inside
/// the five-minute list cap (#4141).
fn enumeration_spawns(args: &[String]) -> Vec<CoveredBySpawn> {
    if let Some(build_args) = build_args_before_list(args) {
        vec![
            CoveredBySpawn {
                args: build_args,
                timeout: TEST_COVERED_BY_BUILD_TIMEOUT,
                description: "test-valued covered_by build",
            },
            CoveredBySpawn {
                args: args.to_vec(),
                timeout: TEST_COVERED_BY_LIST_TIMEOUT,
                description: "test-valued covered_by enumeration",
            },
        ]
    } else {
        vec![CoveredBySpawn {
            args: args.to_vec(),
            timeout: TEST_COVERED_BY_BUILD_TIMEOUT,
            description: "test-valued covered_by doc enumeration",
        }]
    }
}

/// Build args for `cargo test … --no-run`, or `None` when Cargo rejects
/// that combination. `cargo test --doc --no-run` is an error, so a
/// documentation-test pointer is not given a `--no-run` spawn.
/// [`enumeration_spawns`] enumerates that pointer once under the build
/// budget. Cargo recompiles doctests on every listing, so a follow-up list
/// would charge that compile against the list cap.
fn build_args_before_list(args: &[String]) -> Option<Vec<String>> {
    let mut build_args = Vec::new();
    for arg in args {
        if arg == "--" {
            break;
        }
        if arg == "--doc" {
            return None;
        }
        build_args.push(arg.clone());
    }
    build_args.push("--no-run".to_string());
    Some(build_args)
}

fn enumeration_result(output: TimedOutput, timeout: Duration) -> (bool, String, String) {
    let status = output
        .status
        .map(|status| status.to_string())
        .unwrap_or_else(|| "not available".to_string());
    let timeout_note = if output.timed_out {
        match lock_wait_note(&output.stderr) {
            Some(line) => {
                let ceiling = output
                    .stderr
                    .lines()
                    .take(2)
                    .find(|history| history.starts_with(LOCK_WAIT_CEILING_NOTE_PREFIX))
                    .map(|history| format!("{history}; "))
                    .unwrap_or_default();
                format!(
                    "{COVERED_BY_LOCK_WAIT_PREFIX} timed out after {timeout:?} blocked on a cargo lock held by another process ({}); {ceiling}",
                    line.trim()
                )
            }
            None => format!("{COVERED_BY_INSTRUMENT_PREFIX} timed out after {timeout:?}; "),
        }
    } else {
        String::new()
    };
    let stderr = format!(
        "{timeout_note}status: {status}\n{}",
        output.stderr.trim_end()
    );
    (
        output.status.is_some_and(|status| status.success()) && !output.timed_out,
        output.stdout,
        stderr,
    )
}

fn covered_by_listing_args(
    path: &str,
    selector: &FilePolicyTestCommand,
) -> Result<Vec<String>, String> {
    let command = &selector.command;
    if !is_cargo_test_command(command) {
        return Err(format!(
            "{path}:{} unsupported test-valued `covered_by`: {command}",
            selector.line
        ));
    }
    let words: Vec<_> = command.split_whitespace().skip(2).collect();
    let mut args = vec!["test".to_string()];
    args.extend(words.into_iter().map(ToString::to_string));
    args.extend([
        "--".to_string(),
        "--list".to_string(),
        "--format".to_string(),
        "terse".to_string(),
    ]);
    Ok(args)
}

fn validate_source_selector(path: &str, selector: &FilePolicyTestCommand) -> Result<(), String> {
    let command = &selector.command;
    covered_by_listing_args(path, selector)?;
    let words: Vec<_> = command.split_whitespace().skip(2).collect();
    let takes_value = |flag: &str| {
        matches!(
            flag,
            "--package"
                | "--bin"
                | "--test"
                | "--example"
                | "--features"
                | "--target"
                | "--profile"
                | "--manifest-path"
        )
    };
    for (index, word) in words.iter().enumerate() {
        if *word == "--" {
            break;
        }
        if word.strip_suffix('=').is_some_and(takes_value)
            || ((*word == "-p" || takes_value(word))
                && words
                    .get(index + 1)
                    .is_none_or(|value| value.starts_with('-')))
        {
            return Err(format!(
                "{path}:{} missing operand for `{word}` in test-valued `covered_by`: {command}",
                selector.line
            ));
        }
    }
    Ok(())
}

fn validate_test_covered_by_with(
    path: &str,
    commands: &[FilePolicyTestCommand],
    host: FilePolicyHost,
    mut enumerate: impl FnMut(&[String]) -> Result<(bool, String, String), String>,
) -> Result<Vec<TestCoverageObservation>, String> {
    let mut observations = Vec::new();
    // This synchronous invocation keeps one execution context. Reuse raw
    // successful output by exact argv, retaining each selector's validation.
    let mut enumerated = BTreeMap::<Vec<String>, (bool, String, String)>::new();
    for selector in commands {
        let FilePolicyTestCommand { line, command, .. } = selector;
        let args = covered_by_listing_args(path, selector)?;
        if selector
            .host
            .is_some_and(|declared| !declared.applies_to(host))
        {
            observations.push(TestCoverageObservation {
                selector: selector.clone(),
                host,
                selected: None,
                listing: None,
                resolved_in_source: false,
                package_unreached: false,
                left_to_test_shards: false,
            });
            continue;
        }
        let (success, stdout, stderr) = match enumerated.get(&args) {
            Some(output) => output.clone(),
            None => enumerate(&args)
                .map_err(|error| format!("{path}:{line} enumerate `{command}`: {error}"))?,
        };
        if stderr.starts_with(COVERED_BY_INSTRUMENT_PREFIX)
            || stderr.starts_with(COVERED_BY_LOCK_WAIT_PREFIX)
        {
            return Err(format!(
                "{path}:{line} test-valued `covered_by` enumeration did not finish ({INSTRUMENT_FAILURE_PHRASE}): `{command}`\nstdout: {stdout}\nstderr: {stderr}"
            ));
        }
        if !success {
            return Err(format!(
                "{path}:{line} test-valued `covered_by` could not be enumerated: `{command}`\nstdout: {stdout}\nstderr: {stderr}"
            ));
        }
        let selected: Vec<String> = stdout
            .lines()
            .filter_map(|line| line.strip_suffix(": test").map(str::to_string))
            .collect();
        if selected.is_empty() {
            return Err(format!(
                "{path}:{line} test-valued `covered_by` selects zero tests: `{command}`"
            ));
        }
        let raw = enumerated.entry(args).or_insert((success, stdout, stderr));
        observations.push(TestCoverageObservation {
            selector: selector.clone(),
            host,
            selected: Some(selected),
            listing: Some(raw.1.clone()),
            resolved_in_source: false,
            package_unreached: false,
            left_to_test_shards: false,
        });
    }
    Ok(observations)
}

#[cfg(test)]
mod tests {
    /// An unset or empty selection reaches the covered_by child unchanged, so
    /// the child and the Cargo commands around it agree on the variable that
    /// `crates/ripr/build.rs` tracks and none of them recompiles `ripr`. Only
    /// a caller's partial selection is replaced, by the ordinary empty value.
    #[test]
    fn covered_by_child_overrides_only_a_partial_lib_test_selection() {
        use std::ffi::OsStr;
        assert_eq!(super::ordinary_lib_test_build_env(None), None);
        assert_eq!(
            super::ordinary_lib_test_build_env(Some(OsStr::new(""))),
            None
        );
        assert_eq!(
            super::ordinary_lib_test_build_env(Some(OsStr::new("lsp"))),
            Some(("RIPR_LIB_TEST_AREAS", ""))
        );
        // The override exists only because the build script tracks this name.
        let build_script = include_str!("../../../crates/ripr/build.rs");
        assert!(build_script.contains("const LIB_TEST_AREAS_ENV: &str = \"RIPR_LIB_TEST_AREAS\";"));
        assert!(build_script.contains("cargo:rerun-if-env-changed={LIB_TEST_AREAS_ENV}"));
    }

    /// #13705: a skipped enumeration publishes one row that cannot be read as
    /// an enumerated selector, and an enumerated run publishes none of it.
    #[test]
    fn skipped_enumeration_is_disclosed_as_not_enumerated_never_as_coverage() {
        let skipped = super::coverage_disclosure_items(None);
        assert_eq!(skipped, [super::COVERAGE_NOT_ENUMERATED_DISCLOSURE]);
        assert!(skipped[0].starts_with("not_enumerated;"));
        assert!(!skipped[0].contains("applicable; selected="));
        assert!(super::coverage_disclosure_items(Some(&[])).is_empty());
    }

    /// #13705: the skipped mode never reaches the enumerator (the only place
    /// a Cargo build starts), still refuses a malformed declaration, and
    /// retains no coverage subject. The enumerating mode calls it once and
    /// keeps the packet acceptance boundary.
    #[test]
    fn skipped_enumeration_never_calls_the_enumerator_and_retains_no_subject() -> Result<(), String>
    {
        use super::CoverageEnumeration::{Enumerate, SkipUnaffectedChangeSet};
        let commands = || Ok(packet_commands().to_vec());

        {
            let mode = SkipUnaffectedChangeSet;
            let mut calls = 0;
            let skipped = super::coverage_for(&mode, commands(), |_| {
                calls += 1;
                Err("the enumerator must not run".to_string())
            })?;
            if skipped.is_some() || calls != 0 {
                return Err(format!("{mode:?} enumerated: {skipped:?}, calls={calls}"));
            }
            if super::retains_coverage_subject(true, skipped.as_deref()) {
                return Err(format!("a {mode:?} run retained a coverage subject"));
            }
        }

        for mode in [Enumerate, SkipUnaffectedChangeSet] {
            let malformed =
                super::coverage_for(&mode, Err("malformed selector".to_string()), |_| {
                    Err("the enumerator must not run".to_string())
                });
            if malformed.as_ref().err().map(String::as_str) != Some("malformed selector") {
                return Err(format!("{mode:?} lost the parse error: {malformed:?}"));
            }
        }

        let mut calls = 0;
        let enumerated = super::coverage_for(&Enumerate, commands(), |_| {
            calls += 1;
            packet_observations(super::FilePolicyHost::current()?)
        })?;
        let Some(coverage) = enumerated else {
            return Err("enumeration produced no coverage".to_string());
        };
        if calls != 1 || !super::retains_coverage_subject(true, Some(&coverage)) {
            return Err(format!("enumeration calls={calls} or subject not retained"));
        }
        if super::retains_coverage_subject(false, Some(&coverage)) {
            return Err("a failed run retained a coverage subject".to_string());
        }
        // The acceptance boundary still applies: an enumeration that lost the
        // packet selectors is refused, not accepted as coverage.
        let refused = super::coverage_for(&Enumerate, commands(), |_| Ok(Vec::new()));
        if !refused
            .as_ref()
            .is_err_and(|error| error.contains("packet coverage selector absent"))
        {
            return Err(format!("empty enumeration was accepted: {refused:?}"));
        }
        Ok(())
    }

    /// RIPR-SPEC-0280 Rule 9 (#14201): a selector naming exactly one
    /// unreached package is left out of the build, its row cannot be read as a
    /// listing, the packet check does not demand its subjects, and the run
    /// retains no coverage subject. Every other shape, a reached package and a
    /// selector for another host still go to the usual path.
    #[test]
    fn selectors_of_unreached_packages_are_not_built_and_never_read_as_listed() -> Result<(), String>
    {
        let selector = |line: usize, command: &str, host: Option<crate::FilePolicyHost>| {
            crate::FilePolicyTestCommand {
                line,
                command: command.to_string(),
                host,
            }
        };
        let commands = [
            selector(1, "cargo test -p xtask --bin xtask portable_consumer", None),
            selector(2, "cargo test --package xtask --test policy_all", None),
            selector(3, "cargo test -p ripr --test mcp_stdio", None),
            selector(
                4,
                "cargo test --manifest-path evals/Cargo.toml --locked",
                None,
            ),
            selector(5, "cargo test -p xtask -p ripr", None),
            selector(6, "cargo test -pxtask milestone_parity", None),
            selector(7, "cargo test --package=xtask milestone_parity", None),
            selector(
                8,
                "cargo test -p xtask native_only",
                Some(crate::FilePolicyHost::Windows),
            ),
            selector(9, "cargo test --workspace -p xtask", None),
        ];
        let unreached = ["xtask".to_string(), "repo-policy".to_string()];
        let (to_validate, left_out) = super::partition_unreached_packages(
            &commands,
            crate::FilePolicyHost::Linux,
            &unreached,
        );
        let left_lines = left_out
            .iter()
            .map(|row| row.selector.line)
            .collect::<Vec<_>>();
        if left_lines != [1, 2] {
            return Err(format!("left out {left_lines:?}, expected lines 1 and 2"));
        }
        let validated = to_validate
            .iter()
            .map(|selector| selector.line)
            .collect::<Vec<_>>();
        if validated != [3, 4, 5, 6, 7, 8, 9] {
            return Err(format!("validated {validated:?}"));
        }
        let (all, none) =
            super::partition_unreached_packages(&commands, crate::FilePolicyHost::Linux, &[]);
        if all.len() != commands.len() || !none.is_empty() {
            return Err("an empty unreached set must leave every selector".to_string());
        }
        for row in &left_out {
            let rendered = row.render();
            if !rendered.contains("applicable; not_enumerated; package_unreached_by_local_change")
                || rendered.contains("selected=")
                || rendered.contains("resolved_in_source=")
            {
                return Err(format!("unreached row reads as a listing: {rendered}"));
            }
        }

        // The packet's common selector is in an unreached package; the native
        // one is listed. The packet check accepts that and still checks the
        // native subjects; the run retains no subject.
        let host = crate::FilePolicyHost::Linux;
        let packet = packet_commands();
        let (native, mut rows) = super::partition_unreached_packages(&packet, host, &unreached);
        rows.extend(super::validate_test_covered_by_with(
            "policy.toml",
            &native,
            host,
            |_| Ok((true, packet_listing(true), String::new())),
        )?);
        rows.sort_by_key(|row| row.selector.line);
        super::validate_packet_coverage(&rows)?;
        if super::retains_coverage_subject(true, Some(&rows)) {
            return Err("a run with an unreached selector retained a coverage subject".to_string());
        }
        // The same rows without the Rule 9 mark must fail the packet check:
        // the mark, not the missing listing, is what is accepted.
        for row in &mut rows {
            row.package_unreached = false;
        }
        if super::validate_packet_coverage(&rows).is_ok() {
            return Err("an unlisted packet selector passed without the Rule 9 mark".to_string());
        }
        Ok(())
    }

    /// #13705: a selector resolved in source is taken out of the set that is
    /// built and listed, its row cannot be read as a listing, and a run that
    /// holds one retains no coverage subject. Without a resolver, with a
    /// resolver that declines, and for another host, every selector is listed.
    #[test]
    fn selectors_resolved_in_source_are_not_built_and_never_read_as_listed() -> Result<(), String> {
        let selector = |line, command: &str, host| crate::FilePolicyTestCommand {
            line,
            command: command.to_string(),
            host,
        };
        let host = crate::FilePolicyHost::Unix;
        let commands = [
            selector(1, "cargo test -p a --test t", None),
            selector(2, "cargo test -p a --lib m::tests", None),
            selector(
                3,
                "cargo test -p a --lib m::tests",
                Some(crate::FilePolicyHost::Windows),
            ),
        ];
        let resolve = |command: &str| {
            command
                .contains(" --lib ")
                .then(|| vec!["m::tests::one".to_string()])
        };
        let (to_list, resolved) =
            super::partition_resolved_in_source(&commands, host, Some(&resolve));
        let listed_lines = to_list.iter().map(|row| row.line).collect::<Vec<_>>();
        if listed_lines != [1, 3] || resolved.len() != 1 || resolved[0].selector.line != 2 {
            return Err(format!(
                "wrong partition: listed {listed_lines:?}, resolved {resolved:?}"
            ));
        }
        let row = resolved[0].render();
        if !row.contains("applicable; resolved_in_source=1; not_listed; tests=[m::tests::one]")
            || row.contains("selected=")
        {
            return Err(format!("resolved row reads as a listing: {row}"));
        }
        if super::retains_coverage_subject(true, Some(&resolved)) {
            return Err("a run with a source-resolved selector retained a subject".to_string());
        }

        let declines = |_: &str| None;
        let empty = |_: &str| Some(Vec::new());
        for in_source in [
            None,
            Some(&declines as super::SourceResolver<'_>),
            Some(&empty),
        ] {
            let (to_list, resolved) =
                super::partition_resolved_in_source(&commands, host, in_source);
            if to_list.len() != commands.len() || !resolved.is_empty() {
                return Err(format!(
                    "a selector left the listed set: {to_list:?} / {resolved:?}"
                ));
            }
        }
        Ok(())
    }

    // Literal selectors and subjects are independent of the production table.
    fn packet_commands() -> [crate::FilePolicyTestCommand; 2] {
        [
            crate::FilePolicyTestCommand {
                line: 1,
                command: "cargo test -p xtask --bin xtask --locked --offline portable_consumer"
                    .to_string(),
                host: None,
            },
            crate::FilePolicyTestCommand {
                line: 2,
                command: "cargo test -p ripr --locked --offline --test suite_n_p portable_consumer_packet::"
                    .to_string(),
                host: Some(crate::FilePolicyHost::Unix),
            },
        ]
    }

    fn packet_listing(native: bool) -> String {
        if native {
            concat!(
                "portable_consumer_packet::native_packet_analyzes_a_boundary_gap_without_path_or_compiler_fallback: test\n",
                "portable_consumer_packet::native_packet_pilot_consumes_the_summary_artifact: test\n",
            )
            .to_string()
        } else {
            concat!(
                "portable_consumer::tests::consumer_source_does_not_search_path_or_open_a_network_client: test\n",
                "portable_consumer::tests::packet_digest_matches_the_producer_formula: test\n",
            )
            .to_string()
        }
    }

    fn packet_observations(
        host: crate::FilePolicyHost,
    ) -> Result<Vec<super::TestCoverageObservation>, String> {
        super::validate_test_covered_by_with("policy.toml", &packet_commands(), host, |args| {
            let native = args.iter().any(|arg| arg == "suite_n_p");
            if host == crate::FilePolicyHost::Windows && native {
                return Err("Windows attempted native packet enumeration".to_string());
            }
            Ok((true, packet_listing(native), String::new()))
        })
    }

    #[test]
    fn packet_coverage_acceptance_uses_fresh_host_scoped_inventory() -> Result<(), String> {
        for host in [crate::FilePolicyHost::Unix, crate::FilePolicyHost::Windows] {
            let accepted = super::accept_file_policy_coverage(|| packet_observations(host))?;
            assert_eq!(accepted.len(), 2);
            let common = accepted[0].render();
            assert!(common.contains("declared=all; applicable; selected=2; tests=["));
            let native = accepted[1].render();
            if host == crate::FilePolicyHost::Windows {
                assert!(native.contains(
                    "host=windows; declared=unix; not_applicable; selected=not_enumerated;"
                ));
                assert!(!native.contains("tests=["));
            } else {
                assert!(
                    native.contains("host=unix; declared=unix; applicable; selected=2; tests=[")
                );
            }
            // Additional genuine tests do not invalidate the pinned subjects.
            super::accept_file_policy_coverage(|| {
                let mut rows = packet_observations(host)?;
                rows[0]
                    .selected
                    .as_mut()
                    .ok_or("common tests missing")?
                    .push("neighboring_control".to_string());
                Ok(rows)
            })?;
        }
        Ok(())
    }

    #[test]
    fn packet_coverage_acceptance_rejects_nonzero_neighbor_inventory() {
        // Restoring the old acceptance (enumerate()? without packet validation)
        // makes this test fail even though the real listing parser found tests.
        for host in [crate::FilePolicyHost::Unix, crate::FilePolicyHost::Windows] {
            for changed_native in [false, true] {
                if host == crate::FilePolicyHost::Windows && changed_native {
                    continue;
                }
                for changed_subject in 0..2 {
                    for suffix in [false, true] {
                        let result = super::accept_file_policy_coverage(|| {
                            super::validate_test_covered_by_with(
                                "policy.toml",
                                &packet_commands(),
                                host,
                                |args| {
                                    let native = args.iter().any(|arg| arg == "suite_n_p");
                                    let listing = packet_listing(native);
                                    let listing = if native == changed_native {
                                        listing
                                            .lines()
                                            .enumerate()
                                            .map(|(index, line)| {
                                                if index != changed_subject {
                                                    line.to_string()
                                                } else if suffix {
                                                    line.replace(": test", "_neighbor: test")
                                                } else {
                                                    format!("neighbor::{line}")
                                                }
                                            })
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    } else {
                                        listing
                                    };
                                    Ok((true, listing, String::new()))
                                },
                            )
                        });
                        assert!(
                            matches!(result, Err(error) if error.contains("lost exact selected subjects"))
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn packet_coverage_rejects_a_second_host_copy() -> Result<(), String> {
        for index in 0..2 {
            let mut rows = packet_observations(crate::FilePolicyHost::Unix)?;
            let mut copy = packet_observations(crate::FilePolicyHost::Unix)?.remove(index);
            copy.selector.host = Some(crate::FilePolicyHost::Windows);
            copy.selector.command = copy
                .selector
                .command
                .replace("--locked --offline", "--offline  --locked");
            rows.push(copy);
            assert!(
                super::validate_packet_coverage(&rows)
                    .is_err_and(|e| e.contains("duplicate packet"))
            );
        }
        Ok(())
    }

    #[test]
    fn packet_coverage_acceptance_rejects_selector_and_host_drift() {
        for host in [crate::FilePolicyHost::Unix, crate::FilePolicyHost::Windows] {
            for change in 0..10 {
                let result = super::accept_file_policy_coverage(|| {
                    let mut rows = packet_observations(host)?;
                    match change {
                        0 => {
                            rows.remove(0);
                        }
                        1 => {
                            rows.remove(1);
                        }
                        2 => {
                            rows[0].selector.command = rows[0]
                                .selector
                                .command
                                .replace("--bin xtask", "--bin neighbor");
                        }
                        3 => rows[0].selector.host = Some(host),
                        4 => rows[1].selector.host = None,
                        5 => {
                            rows[1].host = if host == crate::FilePolicyHost::Unix {
                                crate::FilePolicyHost::Windows
                            } else {
                                crate::FilePolicyHost::Unix
                            };
                        }
                        6 => rows[0].selected = None,
                        7 => {
                            rows[1].selected = if host == crate::FilePolicyHost::Windows {
                                Some(vec!["unexpected_native_enumeration".to_string()])
                            } else {
                                None
                            };
                        }
                        8 => {
                            rows[1].selector.command = rows[1]
                                .selector
                                .command
                                .replace("--test suite_n_p", "--test neighbor");
                        }
                        _ => rows[1].selector.host = Some(crate::FilePolicyHost::Windows),
                    }
                    Ok(rows)
                });
                assert!(result.is_err(), "accepted {host:?} drift case {change}");
            }
        }
    }

    #[test]
    fn packet_coverage_acceptance_rejects_malformed_extra_identities() {
        for host in [crate::FilePolicyHost::Unix, crate::FilePolicyHost::Windows] {
            for changed_native in [false, true] {
                if host == crate::FilePolicyHost::Windows && changed_native {
                    continue;
                }
                for extra in [
                    "",
                    "white space",
                    "comma,name",
                    "[bracket",
                    "bracket]",
                    "semi;colon",
                    "tab\tname",
                ] {
                    let result = super::accept_file_policy_coverage(|| {
                        super::validate_test_covered_by_with(
                            "policy.toml",
                            &packet_commands(),
                            host,
                            |args| {
                                let native = args.iter().any(|arg| arg == "suite_n_p");
                                let mut listing = packet_listing(native);
                                if native == changed_native {
                                    listing.push_str(&format!("{extra}: test\n"));
                                }
                                Ok((true, listing, String::new()))
                            },
                        )
                    });
                    assert!(
                        result.is_err(),
                        "accepted malformed extra identity {extra:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn packet_coverage_acceptance_preserves_enumerator_failure() {
        let result =
            super::accept_file_policy_coverage(|| Err("native inventory failed".to_string()));
        assert!(matches!(result, Err(error) if error == "native inventory failed"));
    }

    #[test]
    fn source_resolution_precedes_native_preparation_reuse() -> Result<(), String> {
        let commands = [
            common(1, "cargo test -p xtask --test one alpha"),
            common(2, "cargo test -p ripr --lib source_only"),
            common(3, "cargo test -p xtask --test two beta"),
        ];
        let resolver = |command: &str| {
            command
                .contains("source_only")
                .then(|| vec!["source_only::test".to_string()])
        };
        let mut calls = Vec::new();
        let observations = super::validate_test_covered_by_resolved_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            &mut Vec::new(),
            Some(&resolver),
            |spawn| {
                calls.push(spawn.args.clone());
                let output = if spawn.args.iter().any(|a| a == "alpha") {
                    "alpha: test\n"
                } else {
                    "beta: test\n"
                };
                Ok(timed_output(Some(status(0)), output, "", false))
            },
            super::preparation_key,
        )?;
        assert_eq!(
            calls.len(),
            3,
            "one combined build plus two native listings"
        );
        assert!(
            calls
                .iter()
                .all(|args| !args.iter().any(|arg| arg == "ripr" || arg == "source_only"))
        );
        assert_eq!(
            observations
                .iter()
                .map(|row| row.selector.line)
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
        assert_eq!(
            observations
                .iter()
                .map(|row| row.resolved_in_source)
                .collect::<Vec<_>>(),
            [false, true, false]
        );
        assert!(observations[1].render().contains("not_listed;"));
        assert!(!observations[1].render().contains("selected="));
        assert_eq!(
            observations[0].selected.as_deref(),
            Some(["alpha".to_string()].as_slice())
        );
        assert_eq!(
            observations[2].selected.as_deref(),
            Some(["beta".to_string()].as_slice())
        );
        Ok(())
    }

    /// RIPR-SPEC-0280 Rule 8 (#14201): under local `precommit` on a small
    /// host, the combined build and the per-selector children of a selection
    /// of only small `ripr` integration tests are not held to one job; every
    /// other child is, and without the local cap nothing is imposed.
    #[test]
    fn covered_by_children_keep_the_job_cap_except_for_small_integration_tests()
    -> Result<(), String> {
        const AREAS: (&str, &str) = ("RIPR_LIB_TEST_AREAS", "");
        let small_host = crate::cargo_job_cap::job_envs(false, Some(15 << 30), Some(4));
        let explicit = crate::cargo_job_cap::job_envs(true, Some(15 << 30), Some(4));
        let small_source = |_: &str| Some(1_u64);
        // The caller exported a partial lib-test selection, so every child
        // gets the override beside its job count.
        let lsp = Some(std::ffi::OsStr::new("lsp"));
        let large_source = |source: &str| {
            Some(if source == "crates/ripr/tests/two.rs" {
                crate::cargo_job_cap::SMALL_TEST_SOURCE_BYTES + 1
            } else {
                1
            })
        };
        let one_build = |commands: &[FilePolicyTestCommand]| {
            let mut builds = super::combined_preparation_builds(commands, FilePolicyHost::Unix);
            match (builds.pop(), builds.is_empty()) {
                (Some(build), true) => Ok(build),
                _ => Err("expected exactly one combined build".to_string()),
            }
        };
        let tests_only = one_build(&[
            common(1, "cargo test -p ripr --test one alpha"),
            common(2, "cargo test -p ripr --test two beta"),
        ])?;
        assert_eq!(
            tests_only,
            argv("test --no-run -p ripr --test one --test two")
        );
        let with_lib = one_build(&[
            common(1, "cargo test -p ripr --lib alpha"),
            common(2, "cargo test -p ripr --test two beta"),
        ])?;
        let xtask = one_build(&[
            common(1, "cargo test -p xtask --bin xtask alpha"),
            common(2, "cargo test -p xtask --test two beta"),
        ])?;
        let xtask_tests = one_build(&[
            common(1, "cargo test -p xtask --test one alpha"),
            common(2, "cargo test -p xtask --test two beta"),
        ])?;

        assert_eq!(
            super::covered_by_child_envs(Some(&small_host), &tests_only, &small_source, lsp),
            [("CARGO_BUILD_JOBS", "4"), AREAS]
        );
        // The selector's own build and listing get the same environment as
        // the combined build that prepared them.
        for spawn in super::enumeration_spawns(&argv("test -p ripr --test one alpha -- --list")) {
            assert_eq!(
                super::covered_by_child_envs(Some(&small_host), &spawn.args, &small_source, lsp),
                [("CARGO_BUILD_JOBS", "4"), AREAS],
                "{:?}",
                spawn.args
            );
        }
        for capped in [&with_lib, &xtask, &xtask_tests] {
            assert_eq!(
                super::covered_by_child_envs(Some(&small_host), capped, &small_source, lsp),
                [("CARGO_BUILD_JOBS", "1"), AREAS],
                "{capped:?}"
            );
        }
        for spawn in super::enumeration_spawns(&argv("test -p ripr --lib alpha -- --list")) {
            assert_eq!(
                super::covered_by_child_envs(Some(&small_host), &spawn.args, &small_source, lsp),
                [("CARGO_BUILD_JOBS", "1"), AREAS],
                "{:?}",
                spawn.args
            );
        }
        assert_eq!(
            super::covered_by_child_envs(Some(&small_host), &tests_only, &large_source, lsp),
            [("CARGO_BUILD_JOBS", "1"), AREAS],
            "one large test source keeps the cap"
        );
        // An explicit CARGO_BUILD_JOBS, hosted ci-policy and the standalone
        // command impose no job count, whatever the selection.
        for jobs in [Some(&explicit), None] {
            for args in [&tests_only, &with_lib, &xtask] {
                assert_eq!(
                    super::covered_by_child_envs(jobs, args, &small_source, lsp),
                    [AREAS],
                    "{args:?}"
                );
            }
        }
        // A caller that selected no area gets the job count alone (#20303).
        assert_eq!(
            super::covered_by_child_envs(Some(&small_host), &tests_only, &small_source, None),
            [("CARGO_BUILD_JOBS", "4")]
        );
        assert!(super::covered_by_child_envs(None, &tests_only, &small_source, None).is_empty());
        Ok(())
    }
    #[test]
    fn successful_combined_preparation_replaces_only_member_builds() -> Result<(), String> {
        let commands = [
            common(1, "cargo test -p xtask --test one alpha"),
            common(2, "cargo test -p xtask --test two beta"),
        ];
        for failure in ["none", "exit", "timeout", "status", "capture"] {
            let mut calls = Vec::new();
            let observations = super::validate_test_covered_by_combined_with(
                "policy.toml",
                &commands,
                FilePolicyHost::Unix,
                &mut Vec::new(),
                |spawn| {
                    calls.push(spawn.args.clone());
                    if spawn.description == "test-valued covered_by combined build" {
                        match failure {
                            "exit" => {
                                return Ok(timed_output(
                                    Some(status(7)),
                                    "",
                                    "seeded build failure",
                                    false,
                                ));
                            }
                            "timeout" => {
                                return Ok(timed_output(Some(status(0)), "", "partial", true));
                            }
                            "status" => return Ok(timed_output(None, "", "partial", false)),
                            "capture" => return Err("capture failure".to_string()),
                            _ => {}
                        }
                    }
                    let output = if spawn.args.iter().any(|a| a == "alpha") {
                        "alpha: test\n"
                    } else {
                        "beta: test\n"
                    };
                    Ok(timed_output(Some(status(0)), output, "", false))
                },
                super::preparation_key,
            )?;
            assert_eq!(observations.len(), 2);
            assert_eq!(
                calls
                    .iter()
                    .filter(|args| args.iter().any(|a| a == "--no-run"))
                    .count(),
                if failure == "none" { 1 } else { 3 }
            );
            assert_eq!(
                calls
                    .iter()
                    .filter(|args| args.iter().any(|a| a == "--list"))
                    .count(),
                2
            );
        }
        Ok(())
    }

    #[test]
    fn successful_combined_preparation_reuses_lib_and_keeps_uncovered_builds() -> Result<(), String>
    {
        let commands = [
            common(1, "cargo test -p sample --lib alpha"),
            common(2, "cargo test -p sample --bin sample-tool beta"),
            common(3, "cargo test -p sample --test integration gamma"),
            common(4, "cargo test -p sample targetless"),
            common(5, "cargo test -p sample --lib --all-features feature"),
            FilePolicyTestCommand {
                line: 6,
                command: "cargo test -p sample --lib foreign".to_string(),
                host: Some(FilePolicyHost::Windows),
            },
        ];
        for failure in ["none", "exit", "timeout", "status", "capture"] {
            let mut calls = Vec::new();
            let observations = super::validate_test_covered_by_combined_with(
                "policy.toml",
                &commands,
                FilePolicyHost::Unix,
                &mut Vec::new(),
                |spawn| {
                    calls.push(spawn.args.clone());
                    if spawn.description == "test-valued covered_by combined build" {
                        return match failure {
                            "exit" => Ok(timed_output(Some(status(7)), "", "build failed", false)),
                            "timeout" => Ok(timed_output(Some(status(0)), "", "partial", true)),
                            "status" => Ok(timed_output(None, "", "partial", false)),
                            "capture" => Err("capture failure".to_string()),
                            _ => Ok(timed_output(Some(status(0)), "", "", false)),
                        };
                    }
                    let name = ["alpha", "beta", "gamma", "targetless", "feature"]
                        .into_iter()
                        .find(|name| spawn.args.iter().any(|arg| arg == name))
                        .ok_or_else(|| format!("unexpected selector: {:?}", spawn.args))?;
                    Ok(timed_output(
                        Some(status(0)),
                        &format!("{name}: test\n"),
                        "",
                        false,
                    ))
                },
                super::preparation_key,
            )?;
            assert_eq!(observations.len(), commands.len(), "{failure}");
            assert!(observations[5].selected.is_none(), "{failure}");
            let builds: Vec<_> = calls
                .iter()
                .filter(|args| args.iter().any(|arg| arg == "--no-run"))
                .cloned()
                .collect();
            assert_eq!(
                builds.len(),
                if failure == "none" { 3 } else { 6 },
                "preparation count for {failure}"
            );
            assert_eq!(
                builds[0],
                argv("test --no-run -p sample --lib --bin sample-tool --test integration")
            );
            if failure == "none" {
                assert_eq!(builds[1], argv("test -p sample targetless --no-run"));
                assert_eq!(
                    builds[2],
                    argv("test -p sample --lib --all-features feature --no-run")
                );
            }
            assert_eq!(
                calls
                    .iter()
                    .filter(|args| args.iter().any(|arg| arg == "--list"))
                    .cloned()
                    .collect::<Vec<_>>(),
                vec![
                    argv("test -p sample --lib alpha -- --list --format terse"),
                    argv("test -p sample --bin sample-tool beta -- --list --format terse"),
                    argv("test -p sample --test integration gamma -- --list --format terse"),
                    argv("test -p sample targetless -- --list --format terse"),
                    argv("test -p sample --lib --all-features feature -- --list --format terse"),
                ],
                "native listings for {failure}"
            );
        }
        Ok(())
    }

    #[test]
    fn successful_combined_preparation_requires_unchanged_launch_context() -> Result<(), String> {
        let commands = [
            common(1, "cargo test -p xtask --test one alpha"),
            common(2, "cargo test -p xtask --test two beta"),
        ];
        // Change only the injected snapshot. Process-global cwd/environment
        // mutation would race other tests and is unnecessary for this boundary.
        for change in [
            "stable",
            "cwd",
            "cwd_before_reuse",
            "environment",
            "missing_before",
            "missing_after",
        ] {
            let launched = std::cell::Cell::new(false);
            let first_listed = std::cell::Cell::new(false);
            let mut calls = Vec::new();
            let observations = super::validate_test_covered_by_combined_with(
                "policy.toml",
                &commands,
                FilePolicyHost::Unix,
                &mut Vec::new(),
                |spawn| {
                    calls.push(spawn.args.clone());
                    if spawn.description == "test-valued covered_by combined build" {
                        launched.set(true);
                    }
                    if spawn.args.iter().any(|arg| arg == "--list")
                        && spawn.args.iter().any(|arg| arg == "alpha")
                    {
                        first_listed.set(true);
                    }
                    let output = if spawn.args.iter().any(|arg| arg == "alpha") {
                        "alpha: test\n"
                    } else {
                        "beta: test\n"
                    };
                    Ok(timed_output(Some(status(0)), output, "", false))
                },
                |args| {
                    let after = if change == "cwd_before_reuse" {
                        first_listed.get()
                    } else {
                        launched.get()
                    };
                    if (change == "missing_before" && !after)
                        || (change == "missing_after" && after)
                    {
                        return None;
                    }
                    Some(super::PreparationKey {
                        args: super::preparation_args_identity(args),
                        cwd: std::path::PathBuf::from(
                            if matches!(change, "cwd" | "cwd_before_reuse") && after {
                                "after"
                            } else {
                                "before"
                            },
                        ),
                        environment: std::collections::BTreeMap::from([(
                            std::ffi::OsString::from("RIPR_TEST_CONTEXT"),
                            std::ffi::OsString::from(if change == "environment" && after {
                                "after"
                            } else {
                                "before"
                            }),
                        )]),
                    })
                },
            )?;
            assert_eq!(observations.len(), 2, "{change}");
            assert_eq!(
                calls
                    .iter()
                    .filter(|args| args.iter().any(|arg| arg == "--no-run"))
                    .count(),
                match change {
                    "stable" => 1,
                    "cwd_before_reuse" => 2,
                    _ => 3,
                },
                "preparation count for {change}"
            );
            assert_eq!(
                calls
                    .iter()
                    .filter(|args| args.iter().any(|arg| arg == "--list"))
                    .cloned()
                    .collect::<Vec<_>>(),
                vec![
                    argv("test -p xtask --test one alpha -- --list --format terse"),
                    argv("test -p xtask --test two beta -- --list --format terse"),
                ],
                "native listings for {change}"
            );
        }
        Ok(())
    }

    #[test]
    fn cargo_child_announcements_name_start_finish_and_the_exact_selector() {
        let args = |name: &str| ["test", "--test", name].map(String::from).to_vec();
        let a = super::cargo_child_label("test-valued covered_by enumeration", &args("mcp_stdio"));
        let b = super::cargo_child_label("test-valued covered_by enumeration", &args("causal"));
        assert_ne!(a, b, "same description must still differ by selector");
        let mut out = Vec::new();
        let value = super::announce_cargo_child_to(&mut out, &a, || 7);
        assert_eq!(value, 7);
        let text = String::from_utf8_lossy(&out).into_owned();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert_eq!(
            lines[0],
            "policy cargo child start: test-valued covered_by enumeration: cargo test --test mcp_stdio"
        );
        assert!(
            lines[1].starts_with("policy cargo child done after ")
                && lines[1].ends_with(
                    "s: test-valued covered_by enumeration: cargo test --test mcp_stdio"
                ),
            "{text}"
        );
    }

    use std::time::Duration;

    use super::COVERED_BY_INSTRUMENT_PREFIX;
    use super::COVERED_BY_LOCK_WAIT_PREFIX;
    use super::CoveredBySpawn;
    use super::INSTRUMENT_FAILURE_PHRASE;
    use super::LOCK_WAIT_CEILING;
    use super::LOCK_WAIT_CEILING_NOTE_PREFIX;
    use super::LOCK_WAIT_RETRIES;
    use super::TEST_COVERED_BY_BUILD_TIMEOUT;
    use super::TEST_COVERED_BY_LIST_TIMEOUT;
    use super::build_args_before_list;
    use super::capture_past_lock_wait;
    use super::enumeration_result;
    use super::enumeration_spawns;
    use super::is_covered_by_instrument_failure;
    use super::validate_test_covered_by;
    use super::validate_test_covered_by_with;
    use crate::run::{CommandDiagnostic, TimedOutput};
    use crate::{FilePolicyHost, FilePolicyTestCommand, is_cargo_test_command};

    fn argv(command: &str) -> Vec<String> {
        command.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn covered_by_preparation_identity_preserves_option_values() {
        for options in [
            "-p xtask --bin xtask --locked --offline",
            "--package=xtask --bin=xtask --features=alpha --profile=test",
            "--package xtask --features alpha --target beta --profile gamma",
            "--manifest-path alpha --target-dir beta --config gamma --jobs 2",
            "--workspace --exclude alpha --lib --all-features --frozen",
            "-p alpha -F beta -j 2 --release --no-default-features",
        ] {
            let expected = argv(&format!("test {options} --no-run"));
            for command in [
                format!("test {options} alpha --no-run"),
                format!("test beta {options} --no-run"),
            ] {
                assert_eq!(super::preparation_args_identity(&argv(&command)), expected);
            }
        }
    }

    #[test]
    fn covered_by_combined_preparation_folds_lib_into_its_package_set() {
        let commands = [
            common(
                1,
                "cargo test -p ripr --lib analysis::scip::admission::tests",
            ),
            common(2, "cargo test -p ripr --test mcp_stdio"),
            common(3, "cargo test -p ripr --test causal_delta_fixture beta"),
            common(4, "cargo test -p alpha --bin alpha one"),
            common(5, "cargo test -p alpha --lib two"),
        ];
        assert_eq!(
            super::combined_preparation_builds(&commands, FilePolicyHost::Unix),
            vec![
                argv("test --no-run -p alpha --lib --bin alpha"),
                argv("test --no-run -p ripr --lib --test causal_delta_fixture --test mcp_stdio"),
            ]
        );
        // A lone `--lib` selector still needs no combined build.
        assert!(
            super::combined_preparation_builds(&commands[..1], FilePolicyHost::Unix).is_empty()
        );
    }

    #[test]
    fn covered_by_combined_preparation_builds_each_package_set_apart() {
        let commands = [
            common(1, "cargo test -p xtask --bin xtask alpha"),
            common(2, "cargo test -p ripr --locked --test mcp_stdio"),
            common(3, "cargo test -p ripr --test causal_delta_fixture beta"),
            common(4, "cargo test --workspace"),
            common(5, "cargo test -p ripr --doc"),
            common(6, "cargo test -p windows_only --test w"),
            common(7, "cargo test -p xtask --test policy_all"),
        ];
        let mut windows = commands.to_vec();
        windows[5].host = Some(FilePolicyHost::Windows);
        // `xtask` selectors never share a build with `ripr`: selecting
        // `ripr` in test mode adds its dev-dependencies' features and makes
        // Cargo recompile the `xtask` binary on Windows (#12245).
        assert_eq!(
            super::combined_preparation_builds(&windows, FilePolicyHost::Unix),
            vec![
                argv("test --no-run -p ripr --test causal_delta_fixture --test mcp_stdio"),
                argv("test --no-run -p xtask --bin xtask --test policy_all"),
            ]
        );
        assert!(
            super::combined_preparation_builds(&commands[..1], FilePolicyHost::Unix).is_empty(),
            "a single selector needs no combined build"
        );
        assert!(
            super::combined_preparation_builds(
                &[
                    common(1, "cargo test -p xtask --bin xtask alpha"),
                    common(2, "cargo test -p ripr --test mcp_stdio"),
                ],
                FilePolicyHost::Unix,
            )
            .is_empty(),
            "one selector per package set needs no combined build"
        );
        assert!(
            super::combined_preparation_builds(
                &[
                    common(1, "cargo test --bin xtask alpha"),
                    common(2, "cargo test --test mcp_stdio"),
                ],
                FilePolicyHost::Unix,
            )
            .is_empty(),
            "selectors without -p cannot be merged"
        );
    }

    #[test]
    fn covered_by_preparation_identity_declines_ambiguous_forms() {
        for command in [
            "test -pxtask alpha --no-run",
            "test -Falpha beta --no-run",
            "test --unknown alpha --no-run",
            "test --package --bin xtask alpha --no-run",
            "test --package --no-run",
            "test alpha beta --no-run",
            "test --features= alpha --no-run",
            "test --doc alpha --no-run",
            "test alpha\0beta --no-run",
            "test a\u{1f}b --unknown --no-run",
            "test a b --unknown --no-run",
        ] {
            let args = argv(command);
            assert_eq!(super::preparation_args_identity(&args), args);
        }
        let one = super::preparation_key(&argv("test a\u{1f}b --unknown --no-run"));
        let two = super::preparation_key(&argv("test a b --unknown --no-run"));
        assert!(one != two, "argument boundaries must not alias");
    }

    #[test]
    fn covered_by_launch_invalid_filter_keeps_its_preparation_refusal() -> Result<(), String> {
        let commands = [
            common(1, "cargo test -p xtask alpha"),
            common(2, "cargo test -p xtask beta\0"),
        ];
        let mut rows = Vec::new();
        let result = super::validate_test_covered_by_recorded_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            &mut rows,
            |spawn| {
                if spawn.args.iter().any(|arg| arg.contains('\0')) {
                    return Err(format!(
                        "refused NUL {}",
                        if spawn.args.iter().any(|arg| arg == "--no-run") {
                            "preparation"
                        } else {
                            "listing"
                        }
                    ));
                }
                Ok(timed_output(Some(status(0)), "alpha: test\n", "", false))
            },
        );
        assert!(result.is_err_and(|error| error.ends_with("refused NUL preparation")));
        assert_eq!(
            rows.len(),
            3,
            "healthy preparation/list and refused sibling preparation"
        );
        assert!(rows[2].argv.iter().any(|arg| arg == "--no-run"));
        assert_eq!(rows[2].outcome, "capture_unavailable");
        Ok(())
    }

    #[test]
    fn covered_by_preparation_keeps_compilation_requests_distinct() -> Result<(), String> {
        for (left, right) in [
            ("-p one", "-p two"),
            ("--bin one", "--bin two"),
            ("--test one", "--test two"),
            ("--features one", "--features two"),
            ("--target one", "--target two"),
            ("--profile one", "--profile two"),
            ("--locked", "--offline"),
            ("--locked --offline", "--locked"),
            ("--config one", "--config two"),
            ("--target-dir one", "--target-dir two"),
        ] {
            let commands = [
                common(1, &format!("cargo test {left} alpha")),
                common(2, &format!("cargo test {right} beta")),
            ];
            let mut rows = Vec::new();
            let observations = super::validate_test_covered_by_recorded_with(
                "policy.toml",
                &commands,
                FilePolicyHost::Unix,
                &mut rows,
                |_| Ok(timed_output(Some(status(0)), "selected: test\n", "", false)),
            )?;
            assert_eq!(observations.len(), 2);
            assert_eq!(
                rows.len(),
                4,
                "distinct preparation requests: {left}, {right}"
            );
        }
        Ok(())
    }

    #[test]
    fn covered_by_preparation_reuse_is_local_and_failure_stops_siblings() -> Result<(), String> {
        let commands = [
            common(1, "cargo test -p xtask alpha"),
            common(2, "cargo test -p xtask beta"),
        ];
        for failure in ["exit", "timeout", "status", "capture"] {
            let mut rows = Vec::new();
            let result = super::validate_test_covered_by_recorded_with(
                "policy.toml",
                &commands,
                FilePolicyHost::Unix,
                &mut rows,
                |_| {
                    if failure == "capture" {
                        return Err("refused capture".to_string());
                    }
                    Ok(timed_output(
                        if failure == "status" {
                            None
                        } else {
                            Some(status(if failure == "exit" { 1 } else { 0 }))
                        },
                        "partial: test\n",
                        "partial diagnostic",
                        failure == "timeout",
                    ))
                },
            );
            assert!(result.is_err(), "{failure} preparation was accepted");
            assert_eq!(
                rows.len(),
                1,
                "failed preparation must stop before any listing or sibling"
            );
        }
        for _ in 0..2 {
            let mut rows = Vec::new();
            super::validate_test_covered_by_recorded_with(
                "policy.toml",
                &commands,
                FilePolicyHost::Unix,
                &mut rows,
                |_| Ok(timed_output(Some(status(0)), "selected: test\n", "", false)),
            )?;
            assert_eq!(rows.len(), 3, "each invocation needs its own preparation");
        }
        Ok(())
    }

    #[test]
    fn covered_by_sibling_filters_share_only_successful_preparation() -> Result<(), String> {
        let commands = [
            common(
                11,
                "cargo test -p xtask --bin xtask --locked --offline alpha",
            ),
            common(
                12,
                "cargo test -p xtask --bin xtask --locked --offline beta",
            ),
            common(
                13,
                "cargo test -p xtask --bin xtask --locked --offline alpha",
            ),
        ];
        let mut rows = Vec::new();
        let mut calls = Vec::new();
        let observations = super::validate_test_covered_by_recorded_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            &mut rows,
            |spawn| {
                calls.push(spawn.args.clone());
                let subject = if spawn.args.iter().any(|arg| arg == "beta") {
                    "beta"
                } else {
                    "alpha"
                };
                Ok(timed_output(
                    Some(status(0)),
                    &format!("{subject}: test\n"),
                    "",
                    false,
                ))
            },
        )?;
        assert_eq!(
            calls.len(),
            3,
            "one preparation and both distinct native listings"
        );
        assert_eq!(rows.len(), calls.len());
        assert!(calls[0].contains(&"--no-run".to_string()));
        assert!(
            calls[0].contains(&"alpha".to_string()),
            "spawn argv stays original"
        );
        for (call, subject) in calls[1..].iter().zip(["alpha", "beta"]) {
            assert!(call.contains(&"--list".to_string()));
            assert!(call.contains(&subject.to_string()));
        }
        assert_eq!(observations.len(), 3);
        for ((observation, command), (line, subject)) in
            observations
                .iter()
                .zip(&commands)
                .zip([(11, "alpha"), (12, "beta"), (13, "alpha")])
        {
            assert_eq!(
                observation.selected.as_deref(),
                Some([subject.to_string()].as_slice())
            );
            assert_eq!(
                observation.render(),
                format!(
                    "line {line}; host=unix; declared=all; applicable; selected=1; tests=[{subject}]; `{}`",
                    command.command
                )
            );
        }
        Ok(())
    }

    #[test]
    fn covered_by_diagnostics_count_only_actual_spawns_and_preserve_order() -> Result<(), String> {
        let commands = [
            common(1, "cargo test selected"),
            common(2, "cargo test selected"),
            common(3, "cargo test selected -- --ignored"),
            FilePolicyTestCommand {
                host: Some(FilePolicyHost::Windows),
                ..common(4, "cargo test foreign")
            },
        ];
        let mut rows = Vec::new();
        let mut calls = Vec::new();
        let observations = super::validate_test_covered_by_recorded_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            &mut rows,
            |spawn| {
                calls.push(spawn.args.clone());
                Ok(timed_output(Some(status(0)), "selected: test\n", "", false))
            },
        )?;
        assert_eq!(observations.len(), 4);
        assert_eq!(calls.len(), 3); // one warmup, two distinct listings
        assert_eq!(
            rows.iter().map(|row| row.argv.clone()).collect::<Vec<_>>(),
            calls
        );
        assert!(rows[0].argv.iter().any(|arg| arg == "--no-run"));
        assert!(
            rows[1..]
                .iter()
                .all(|row| row.argv.iter().any(|arg| arg == "--list"))
        );
        assert!(observations[3].selected.is_none());
        Ok(())
    }

    #[test]
    fn covered_by_diagnostics_survive_interrupted_and_zero_subject_enumeration()
    -> Result<(), String> {
        for fail_at in [0, 1] {
            for kind in ["exit", "timeout", "status", "capture", "zero"] {
                let mut rows = Vec::new();
                let mut calls = 0;
                let result = super::validate_test_covered_by_recorded_with(
                    "policy.toml",
                    &[common(1, "cargo test selected")],
                    FilePolicyHost::Unix,
                    &mut rows,
                    |_| {
                        let current = calls;
                        calls += 1;
                        if current != fail_at {
                            return Ok(timed_output(
                                Some(status(0)),
                                "selected: test\n",
                                "",
                                false,
                            ));
                        }
                        match kind {
                            "capture" => Err("capture unavailable".to_string()),
                            "exit" => Ok(timed_output(
                                Some(status(7)),
                                "selected: test\n",
                                "failed",
                                false,
                            )),
                            "timeout" => Ok(timed_output(
                                Some(status(0)),
                                "selected: test\n",
                                "partial",
                                true,
                            )),
                            "status" => {
                                Ok(timed_output(None, "selected: test\n", "partial", false))
                            }
                            _ => Ok(timed_output(Some(status(0)), "0 tests\n", "", false)),
                        }
                    },
                );
                // A zero-subject warmup is not a listing; only listing output
                // owns the selector denominator, so its later list may pass.
                if kind == "zero" && fail_at == 0 {
                    assert!(result.is_ok());
                    assert_eq!(rows.len(), 2);
                } else {
                    assert!(result.is_err(), "{kind} at {fail_at} passed");
                    assert_eq!(rows.len(), fail_at + 1);
                }
                assert_eq!(rows.len(), calls);
            }
        }
        Ok(())
    }

    #[test]
    fn covered_by_failure_keeps_diagnostics_and_report_io_error() {
        let row = CommandDiagnostic::captured(
            "cargo",
            &["test".to_string()],
            &Err("capture".to_string()),
        );
        let original = "instrument timeout, not an unresolved pointer";
        let mut written = String::new();
        let error =
            super::file_policy_failure_report("coverage enumeration", original, &[row], |body| {
                written = body.to_string();
                Err("injected diagnostic I/O".to_string())
            });
        assert!(error.is_err_and(
            |error| error.contains(original) && error.contains("injected diagnostic I/O")
        ));
        assert!(written.contains("capture_unavailable") && !written.contains("Status: pass"));
    }

    fn common(line: usize, command: &str) -> FilePolicyTestCommand {
        FilePolicyTestCommand {
            line,
            command: command.to_string(),
            host: None,
        }
    }

    #[cfg(windows)]
    fn status(code: u32) -> std::process::ExitStatus {
        use std::os::windows::process::ExitStatusExt;

        ExitStatusExt::from_raw(code)
    }

    #[cfg(unix)]
    fn status(code: i32) -> std::process::ExitStatus {
        use std::os::unix::process::ExitStatusExt;

        ExitStatusExt::from_raw(code << 8)
    }

    fn timed_output(
        status: Option<std::process::ExitStatus>,
        stdout: &str,
        stderr: &str,
        timed_out: bool,
    ) -> TimedOutput {
        TimedOutput {
            status,
            stdout: stdout.to_string(),
            stderr: stderr.to_string(),
            duration: Duration::ZERO,
            timed_out,
        }
    }

    #[test]
    fn test_covered_by_reuses_successful_argv_and_retains_each_observation() -> Result<(), String> {
        for host in [FilePolicyHost::Unix, FilePolicyHost::Windows] {
            let other = if host == FilePolicyHost::Unix {
                FilePolicyHost::Windows
            } else {
                FilePolicyHost::Unix
            };
            let commands = [
                FilePolicyTestCommand {
                    host: Some(other),
                    ..common(1, "cargo test shared")
                },
                common(2, "cargo test shared"),
                FilePolicyTestCommand {
                    host: Some(host),
                    ..common(3, "cargo\ttest  shared")
                },
                common(4, "cargo test distinct"),
                FilePolicyTestCommand {
                    host: Some(other),
                    ..common(5, "cargo test shared")
                },
                common(6, "cargo test shared"),
            ];
            let mut calls = Vec::new();
            let observations =
                validate_test_covered_by_with("policy.toml", &commands, host, |args| {
                    calls.push(args.to_vec());
                    Ok((
                        true,
                        format!("{}: test\n", args[1]),
                        "status: success".to_string(),
                    ))
                })?;
            assert_eq!(
                calls,
                [
                    ["test", "shared", "--", "--list", "--format", "terse"]
                        .map(str::to_string)
                        .to_vec(),
                    ["test", "distinct", "--", "--list", "--format", "terse"]
                        .map(str::to_string)
                        .to_vec(),
                ]
            );
            assert_eq!(observations.len(), commands.len());
            for (index, observation) in observations.iter().enumerate() {
                let selector = &commands[index];
                assert_eq!(observation.selector.line, selector.line);
                assert_eq!(observation.selector.command, selector.command);
                assert_eq!(observation.selector.host, selector.host);
                assert_eq!(observation.host, host);
                let status = if index == 0 || index == 4 {
                    assert!(observation.selected.is_none());
                    "not_applicable; selected=not_enumerated".to_string()
                } else {
                    let subject = if index == 3 { "distinct" } else { "shared" };
                    assert_eq!(
                        observation.selected.as_deref(),
                        Some([subject.to_string()].as_slice())
                    );
                    format!("applicable; selected=1; tests=[{subject}]")
                };
                assert_eq!(
                    observation.render(),
                    format!(
                        "line {}; host={}; declared={}; {status}; `{}`",
                        selector.line,
                        host.name(),
                        selector.host.map_or("all", FilePolicyHost::name),
                        selector.command
                    )
                );
            }
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_argv_identity_preserves_argument_boundaries() -> Result<(), String> {
        let commands = [
            common(1, "cargo test a\u{1f}b"),
            common(2, "cargo test a b"),
        ];
        let mut calls = Vec::new();
        let observations = validate_test_covered_by_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            |args| {
                calls.push(args.to_vec());
                let subject = if calls.len() == 1 {
                    "one_argument"
                } else {
                    "two_arguments"
                };
                Ok((true, format!("{subject}: test\n"), String::new()))
            },
        )?;
        assert_eq!(calls.len(), 2);
        assert_ne!(calls[0], calls[1]);
        assert_eq!(calls[0].join("\u{1f}"), calls[1].join("\u{1f}"));
        assert_eq!(
            observations[0].selected.as_deref(),
            Some(["one_argument".to_string()].as_slice())
        );
        assert_eq!(
            observations[1].selected.as_deref(),
            Some(["two_arguments".to_string()].as_slice())
        );
        Ok(())
    }

    #[test]
    fn test_covered_by_reuse_does_not_cross_invocations() -> Result<(), String> {
        let commands = [
            common(8, "cargo test shared"),
            common(9, "cargo test shared"),
        ];
        let mut calls = 0;
        for subject in ["first", "second"] {
            let observations = validate_test_covered_by_with(
                "policy.toml",
                &commands,
                FilePolicyHost::Unix,
                |_| {
                    calls += 1;
                    Ok((true, format!("log\n{subject}: test\n"), String::new()))
                },
            )?;
            for observation in observations {
                assert_eq!(observation.listing, Some(format!("log\n{subject}: test\n")));
                assert_eq!(observation.selected, Some(vec![subject.to_string()]));
            }
        }
        assert_eq!(calls, 2);
        let failed =
            validate_test_covered_by_with("policy.toml", &commands, FilePolicyHost::Unix, |_| {
                calls += 1;
                Err("fresh spawn failure".to_string())
            });
        assert_eq!(calls, 3);
        assert_eq!(
            failed.err().as_deref(),
            Some("policy.toml:8 enumerate `cargo test shared`: fresh spawn failure")
        );
        Ok(())
    }

    #[test]
    fn test_covered_by_reuse_preserves_later_rejections() {
        let commands = [
            common(2, "cargo test good"),
            common(3, "cargo test good"),
            common(17, "cargo test bad"),
        ];
        let cases = [
            (Ok((true, "not_a_test: benchmark\n".to_string(), String::new())),
             "policy.toml:17 test-valued `covered_by` selects zero tests: `cargo test bad`".to_string()),
            (Ok((false, "partial: test\n".to_string(), "status: exit 1".to_string())),
             "policy.toml:17 test-valued `covered_by` could not be enumerated: `cargo test bad`\nstdout: partial: test\n\nstderr: status: exit 1".to_string()),
            (Ok((true, "partial: test\n".to_string(), format!("{COVERED_BY_INSTRUMENT_PREFIX} timed out"))),
             format!("policy.toml:17 test-valued `covered_by` enumeration did not finish (instrument timeout, not an unresolved pointer): `cargo test bad`\nstdout: partial: test\n\nstderr: {COVERED_BY_INSTRUMENT_PREFIX} timed out")),
            (Err("spawn failed".to_string()), "policy.toml:17 enumerate `cargo test bad`: spawn failed".to_string()),
        ];
        for (failure, expected) in cases {
            let mut calls = 0;
            let result = validate_test_covered_by_with(
                "policy.toml",
                &commands,
                FilePolicyHost::Unix,
                |args| {
                    calls += 1;
                    if args[1] == "good" {
                        Ok((true, "good: test\n".to_string(), String::new()))
                    } else {
                        failure.clone()
                    }
                },
            );
            assert_eq!(result.err(), Some(expected));
            assert_eq!(calls, 2);
        }
    }

    #[test]
    fn test_covered_by_output_mapping_fails_closed_with_partial_diagnostics() -> Result<(), String>
    {
        let failed_status = status(1);
        let failed_status_text = failed_status.to_string();
        let cases = [
            (
                timed_output(
                    Some(failed_status),
                    "selected_case: test\n",
                    "compiler stderr",
                    false,
                ),
                (format!("status: {failed_status_text}"), "compiler stderr"),
            ),
            (
                timed_output(
                    Some(status(0)),
                    "selected_case: test\n",
                    "partial stderr",
                    true,
                ),
                ("timed out after 300s".to_string(), "partial stderr"),
            ),
            (
                timed_output(None, "selected_case: test\n", "spawn stderr", false),
                ("status: not available".to_string(), "spawn stderr"),
            ),
        ];

        for (output, (expected_status, expected_stderr)) in cases {
            let (success, stdout, stderr) =
                enumeration_result(output, TEST_COVERED_BY_LIST_TIMEOUT);
            if success || stdout != "selected_case: test\n" || !stderr.contains(&expected_status) {
                return Err(format!(
                    "enumeration output mapping was not fail-closed: success={success}, stdout={stdout:?}, stderr={stderr:?}"
                ));
            }
            if !stderr.contains(expected_stderr) {
                return Err(format!(
                    "enumeration stderr payload was lost: expected={expected_stderr:?}, actual={stderr:?}"
                ));
            }
        }

        Ok(())
    }

    #[test]
    fn test_covered_by_classification_is_token_aware() -> Result<(), String> {
        for command in ["cargo test", "cargo\ttest -p xtask", "cargo\ntest filtered"] {
            if !is_cargo_test_command(command) {
                return Err(format!(
                    "cargo-test command was not classified: {command:?}"
                ));
            }
        }
        for command in ["cargo testable", "cargo check", "xcargo test"] {
            if is_cargo_test_command(command) {
                return Err(format!("non-test command was classified: {command:?}"));
            }
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_host_selection_retains_common_and_discloses_inapplicable()
    -> Result<(), String> {
        let commands = [
            common(1, "cargo test common_case"),
            FilePolicyTestCommand {
                host: Some(FilePolicyHost::Unix),
                ..common(2, "cargo test unix_case")
            },
            FilePolicyTestCommand {
                host: Some(FilePolicyHost::Windows),
                ..common(3, "cargo test windows_case")
            },
        ];
        for host in [FilePolicyHost::Unix, FilePolicyHost::Windows] {
            let mut enumerated = Vec::new();
            let observations =
                validate_test_covered_by_with("policy.toml", &commands, host, |args| {
                    let subject = args.get(1).ok_or("missing test filter")?.clone();
                    enumerated.push(subject.clone());
                    Ok((true, format!("{subject}: test\n"), String::new()))
                })?;
            let applicable = format!("{}_case", host.name());
            assert_eq!(enumerated, ["common_case", applicable.as_str()]);
            assert_eq!(observations.len(), 3);
            assert_eq!(
                observations[0].selected.as_deref(),
                Some(["common_case".to_string()].as_slice())
            );
            for observation in observations {
                let rendered = observation.render();
                assert!(rendered.contains(&format!("host={}", host.name())));
                if observation
                    .selector
                    .host
                    .is_some_and(|declared| !declared.applies_to(host))
                {
                    assert!(observation.selected.is_none());
                    assert!(rendered.contains("not_applicable; selected=not_enumerated;"));
                    assert!(!rendered.contains("tests=["));
                } else {
                    assert!(rendered.contains("applicable; selected=1; tests=["));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_empty_applicable_host_selector_is_rejected() -> Result<(), String> {
        for host in [FilePolicyHost::Unix, FilePolicyHost::Windows] {
            for declared in [None, Some(host)] {
                let commands = [FilePolicyTestCommand {
                    host: declared,
                    ..common(1, "cargo test nonexistent_subject")
                }];
                let result = validate_test_covered_by_with("policy.toml", &commands, host, |_| {
                    Ok((true, "0 tests, 0 benchmarks\n".to_string(), String::new()))
                });
                match result {
                    Err(error) if error.contains("selects zero tests") => {}
                    other => {
                        return Err(format!("empty applicable selector did not fail: {other:?}"));
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_unknown_host_family_is_rejected() {
        assert_eq!(FilePolicyHost::parse("unix"), Ok(FilePolicyHost::Unix));
        assert_eq!(
            FilePolicyHost::parse("windows"),
            Ok(FilePolicyHost::Windows)
        );
        for unsupported in ["", "Linux", "Windows", "wasm", "unix,windows"] {
            assert_eq!(
                FilePolicyHost::parse(unsupported),
                Err(format!(
                    "unsupported file-policy host family `{unsupported}`"
                ))
            );
        }
    }

    #[test]
    fn test_covered_by_native_host_uses_os_not_only_family() -> Result<(), String> {
        if cfg!(target_os = "linux") {
            assert_eq!(FilePolicyHost::current()?, FilePolicyHost::Linux);
        } else if cfg!(target_os = "macos") {
            assert_eq!(FilePolicyHost::current()?, FilePolicyHost::Macos);
        } else if cfg!(windows) {
            assert_eq!(FilePolicyHost::current()?, FilePolicyHost::Windows);
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_os_scope_matrix_has_no_false_credit() -> Result<(), String> {
        use FilePolicyHost::{Linux, Macos, Unix, Windows};
        // Simulated hosts challenge selection, preparation and source resolution.
        // They do not represent native Windows/macOS test execution.
        for (host, eligible) in [
            (Linux, [true, true, false, true, false]),
            (Macos, [true, true, false, false, true]),
            (Windows, [true, false, true, false, false]),
            (Unix, [true, true, false, false, false]),
        ] {
            for (declared, eligible) in [None, Some(Unix), Some(Windows), Some(Linux), Some(Macos)]
                .into_iter()
                .zip(eligible)
            {
                let commands = [FilePolicyTestCommand {
                    host: declared,
                    ..common(1, "cargo test -p xtask --bin xtask scoped_case")
                }];
                let mut enumerations = 0;
                let rows = validate_test_covered_by_with("policy.toml", &commands, host, |_| {
                    enumerations += 1;
                    Ok((true, "scoped_case: test\n".to_string(), String::new()))
                })?;
                assert_eq!(enumerations, usize::from(eligible), "{host:?}/{declared:?}");
                assert_eq!(rows[0].selected.is_some(), eligible);
                let rendered = rows[0].render();
                assert!(rendered.contains(&format!("host={};", host.name())));
                if !eligible {
                    assert!(rendered.contains("not_applicable; selected=not_enumerated;"));
                    assert!(!rendered.contains("tests=["));
                }
                let (to_list, resolved) = super::partition_resolved_in_source(
                    &commands,
                    host,
                    Some(&|_| Some(vec!["scoped_case".to_string()])),
                );
                assert_eq!(resolved.len(), usize::from(eligible));
                assert_eq!(to_list.len(), usize::from(!eligible));

                // Two mergeable selectors make any accidental build visible.
                let paired = [commands[0].clone(), commands[0].clone()];
                assert_eq!(
                    super::combined_preparation_builds(&paired, host).len(),
                    usize::from(eligible)
                );
                for success in [true, false] {
                    let empty =
                        validate_test_covered_by_with("policy.toml", &commands, host, |_| {
                            Ok((success, String::new(), String::new()))
                        });
                    assert_eq!(
                        empty.is_err(),
                        eligible,
                        "empty/failed {host:?}/{declared:?}"
                    );
                }
            }
        }
        assert_eq!(FilePolicyHost::parse("linux")?, Linux);
        assert_eq!(FilePolicyHost::parse("macos")?, Macos);
        Ok(())
    }

    #[test]
    fn committed_xtask_test_selectors_name_one_target() -> Result<(), String> {
        // A bare `cargo test -p xtask <filter>` makes file policy prepare and
        // launch every xtask harness to list one filter (#16894, #17136).
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../policy/non-rust-allowlist.toml");
        let commands = crate::read_file_policy_test_commands(&path.to_string_lossy())?;
        let xtask = commands
            .iter()
            .filter(|row| row.command.starts_with("cargo test -p xtask "))
            .collect::<Vec<_>>();
        assert!(
            xtask.iter().any(|row| row.command.contains(
                "output_properties::committed_sarif_goldens_validate_against_oasis_schema"
            )) && xtask
                .iter()
                .any(|row| row.command.contains("python_judged_panel_replay")),
            "the SARIF schema and Python replay selectors must remain declared"
        );
        let package_wide = xtask
            .iter()
            .filter(|row| {
                !row.command
                    .split_whitespace()
                    .any(|arg| matches!(arg, "--bin" | "--test" | "--example" | "--lib"))
            })
            .map(|row| row.command.as_str())
            .collect::<Vec<_>>();
        assert!(
            package_wide.is_empty(),
            "xtask selectors without a target open every harness: {package_wide:?}"
        );
        Ok(())
    }

    #[test]
    fn test_covered_by_contabo_ledger_splits_linux_shell_and_all_host_rows() -> Result<(), String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../policy/non-rust-allowlist.toml");
        let all_commands = crate::read_file_policy_test_commands(&path.to_string_lossy())?;
        let commands = all_commands
            .iter()
            .filter(|row| row.command.contains("contabo_product_proof"))
            .cloned()
            .collect::<Vec<_>>();
        // Two Linux-only shell rows (shim and result script, whole example)
        // plus two all-host selectors for the platform-neutral contract
        // controls (#18021).
        assert_eq!(
            commands.len(),
            4,
            "both shell rows and both contract selectors must remain present"
        );
        let linux = commands
            .iter()
            .filter(|row| row.host == Some(FilePolicyHost::Linux))
            .collect::<Vec<_>>();
        let all_host = commands
            .iter()
            .filter(|row| row.host.is_none())
            .collect::<Vec<_>>();
        assert_eq!(linux.len(), 2, "shell rows must stay Linux-only");
        assert!(
            linux
                .iter()
                .all(|row| row.command == "cargo test -p xtask --example contabo_product_proof")
        );
        assert_eq!(
            all_host.len(),
            2,
            "contract selectors must apply on every host"
        );
        for needle in [
            "product_members_are_bound_to_actual_producer_paths",
            "wrong_member_path_or_producer_identity_refuses",
        ] {
            assert!(
                all_host.iter().any(|row| row.command.ends_with(needle)),
                "missing all-host selector {needle}"
            );
        }
        let result_policy = all_commands
            .iter()
            .find(|row| row.command.contains("contabo_result_policy"))
            .ok_or("result-policy selector missing")?;
        assert_eq!(result_policy.host, Some(FilePolicyHost::Unix));
        for host in [
            FilePolicyHost::Linux,
            FilePolicyHost::Macos,
            FilePolicyHost::Windows,
        ] {
            let mut calls = 0;
            let rows = validate_test_covered_by_with("policy.toml", &commands, host, |_| {
                calls += 1;
                Ok((true, "selected_case: test\n".to_string(), String::new()))
            })?;
            // The two Linux shell rows share one command, enumerated once.
            let (expected_calls, expected_rows) = if host == FilePolicyHost::Linux {
                (3, 4)
            } else {
                (2, 2)
            };
            assert_eq!(calls, expected_calls, "{host:?}");
            let selected = rows.iter().filter(|row| row.selected.is_some()).count();
            assert_eq!(selected, expected_rows, "{host:?}");
            if host != FilePolicyHost::Linux {
                for row in rows.iter().filter(|row| row.selected.is_none()) {
                    assert!(
                        row.render()
                            .contains("declared=linux; not_applicable; selected=not_enumerated;")
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_requires_nonzero_successful_enumeration() -> Result<(), String> {
        let commands = [common(7, "cargo test -p xtask missing-filter")];
        let empty =
            validate_test_covered_by_with("policy.toml", &commands, FilePolicyHost::Unix, |_| {
                Ok((true, String::new(), String::new()))
            });
        let failed =
            validate_test_covered_by_with("policy.toml", &commands, FilePolicyHost::Unix, |_| {
                Ok((false, String::new(), "instrument failed".to_string()))
            });
        let nonzero =
            validate_test_covered_by_with("policy.toml", &commands, FilePolicyHost::Unix, |_| {
                Ok((true, "selected_case: test\n".to_string(), String::new()))
            });
        if empty.is_err() && failed.is_err() && nonzero.is_ok() {
            Ok(())
        } else {
            Err("test-valued covered_by did not fail closed on its denominator".to_string())
        }
    }

    // The positive end-to-end pin (real wrapper, real Cargo enumeration, an
    // existing filter succeeds) is owned by `cargo xtask check-file-policy`, which
    // the blocking "Repository policy preflight" (`cargo xtask ci-policy`) runs
    // against every declared pointer (#12916). It is not repeated as a ~100 s
    // nextest test; the failure path below stays here as the cheap negative.

    #[test]
    fn test_covered_by_production_wrapper_preserves_cargo_stderr() -> Result<(), String> {
        let commands = [common(17, "cargo test -p package-that-does-not-exist-3528")];
        let error = match validate_test_covered_by("policy.toml", &commands) {
            Ok(_) => return Err("failed Cargo enumeration unexpectedly passed".to_string()),
            Err(error) => error,
        };

        if error.contains("did not match any packages")
            && error.contains("stderr:")
            && error.contains("status:")
        {
            Ok(())
        } else {
            Err(format!("Cargo enumeration diagnostics were lost: {error}"))
        }
    }

    #[test]
    fn test_covered_by_preserves_enumeration_diagnostics() -> Result<(), String> {
        let commands = [common(19, "cargo test -p xtask missing-filter")];
        let error = match validate_test_covered_by_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            |_| {
                Ok((
                    false,
                    "compiler stdout".to_string(),
                    "runner stderr".to_string(),
                ))
            },
        ) {
            Ok(_) => return Err("failed enumeration did not remain fail-closed".to_string()),
            Err(error) => error,
        };

        if error.contains("cargo test -p xtask missing-filter")
            && error.contains("compiler stdout")
            && error.contains("runner stderr")
        {
            Ok(())
        } else {
            Err(format!("enumeration diagnostics were lost: {error}"))
        }
    }

    #[test]
    fn test_covered_by_build_args_stop_before_the_list_harness() -> Result<(), String> {
        let args = [
            "test",
            "-p",
            "xtask",
            "some_filter",
            "--",
            "--list",
            "--format",
            "terse",
        ]
        .map(str::to_string);
        let build = build_args_before_list(&args)
            .ok_or("ordinary cargo test lost its separate build step")?;
        let expected = ["test", "-p", "xtask", "some_filter", "--no-run"].map(str::to_string);
        if build != expected {
            return Err(format!("build args drifted: {build:?}"));
        }
        let spawns = enumeration_spawns(&args);
        if spawns.len() != 2
            || spawns[0].args != expected
            || spawns[0].timeout != TEST_COVERED_BY_BUILD_TIMEOUT
            || spawns[1].args != args
            || spawns[1].timeout != TEST_COVERED_BY_LIST_TIMEOUT
        {
            return Err(
                "ordinary pointer no longer warms with --no-run before the list cap".to_string(),
            );
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_doc_tests_do_not_append_no_run() -> Result<(), String> {
        let args = [
            "test",
            "--workspace",
            "--doc",
            "--",
            "--list",
            "--format",
            "terse",
        ]
        .map(str::to_string);
        if build_args_before_list(&args).is_none() {
            Ok(())
        } else {
            Err("cargo test --doc must not be combined with --no-run".to_string())
        }
    }

    #[test]
    fn test_covered_by_doc_pointer_is_enumerated_once_under_the_build_budget() -> Result<(), String>
    {
        let args = [
            "test",
            "--workspace",
            "--doc",
            "--",
            "--list",
            "--format",
            "terse",
        ]
        .map(str::to_string);
        let spawns = enumeration_spawns(&args);
        if spawns.len() != 1 {
            return Err(format!(
                "doc pointer spawned twice, which recompiles doctests ({})",
                spawns.len()
            ));
        }
        if spawns[0].timeout != TEST_COVERED_BY_BUILD_TIMEOUT {
            return Err(
                "doc enumeration was charged against the list cap instead of the build budget"
                    .to_string(),
            );
        }
        if spawns[0].args.iter().any(|arg| arg == "--no-run") {
            return Err("doc enumeration appended --no-run, which Cargo rejects".to_string());
        }
        if spawns[0].args != args {
            return Err("doc enumeration changed the list command".to_string());
        }
        if spawns[0].description != "test-valued covered_by doc enumeration" {
            return Err("doc enumeration is no longer the spawn that counts tests".to_string());
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_instrument_timeout_is_not_an_unresolved_pointer() -> Result<(), String> {
        let commands = [common(4, "cargo test -p xtask slow_filter")];
        let error = match validate_test_covered_by_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            |_| {
                Ok((
                    false,
                    String::new(),
                    format!("{COVERED_BY_INSTRUMENT_PREFIX} timed out after 300s"),
                ))
            },
        ) {
            Ok(_) => {
                return Err("instrument timeout unexpectedly passed".to_string());
            }
            Err(error) => error,
        };
        if error.contains("not an unresolved pointer") && !error.contains("selects zero tests") {
            Ok(())
        } else {
            Err(format!(
                "instrument timeout was reported as an unresolved pointer: {error}"
            ))
        }
    }

    fn lock_wait_output(timed_out: bool) -> TimedOutput {
        timed_output(
            None,
            "",
            "    Blocking waiting for file lock on build directory\n",
            timed_out,
        )
    }

    fn lock_spawn() -> CoveredBySpawn {
        CoveredBySpawn {
            args: vec!["test".to_string()],
            timeout: TEST_COVERED_BY_LIST_TIMEOUT,
            description: "test",
        }
    }

    fn timed_for(
        millis: u64,
        status: Option<std::process::ExitStatus>,
        stdout: &str,
        stderr: &str,
        timed_out: bool,
    ) -> TimedOutput {
        let mut output = timed_output(status, stdout, stderr, timed_out);
        output.duration = Duration::from_millis(millis);
        output
    }

    #[test]
    fn test_covered_by_lock_wait_attempts_are_all_recorded_with_their_durations()
    -> Result<(), String> {
        let commands = [
            common(1, "cargo test -p xtask slow_filter"),
            common(2, "cargo test -p xtask other_filter"),
        ];
        let lock = "    Blocking waiting for file lock on build directory\n";
        let mut script = vec![
            (
                "slow_filter",
                "--no-run",
                timed_for(1100, None, "", lock, true),
            ),
            (
                "slow_filter",
                "--no-run",
                timed_for(2200, None, "", lock, true),
            ),
            (
                "slow_filter",
                "--no-run",
                timed_for(3300, Some(status(0)), "", "", false),
            ),
            (
                "slow_filter",
                "--list",
                timed_for(4400, Some(status(0)), "slow_case: test\n", "", false),
            ),
            // The second selector shares the first's warmed build, so it only
            // lists.
            (
                "other_filter",
                "--list",
                timed_for(600, Some(status(0)), "other_case: test\n", "", false),
            ),
        ]
        .into_iter();
        let mut rows = Vec::new();
        let observations = super::validate_test_covered_by_recorded_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            &mut rows,
            |spawn| {
                let (filter, flag, output) = script
                    .next()
                    .ok_or_else(|| "unexpected extra spawn".to_string())?;
                if !spawn.args.iter().any(|arg| arg == filter)
                    || !spawn.args.iter().any(|arg| arg == flag)
                {
                    return Err(format!("unexpected argv {:?}", spawn.args));
                }
                Ok(output)
            },
        )?;
        if script.next().is_some() {
            return Err("scripted spawns were not all consumed".to_string());
        }
        let selected = observations
            .iter()
            .map(|observation| observation.selected.clone())
            .collect::<Vec<_>>();
        if selected
            != [
                Some(vec!["slow_case".to_string()]),
                Some(vec!["other_case".to_string()]),
            ]
        {
            return Err(format!("selectors were not kept distinct: {selected:?}"));
        }
        let elapsed = rows.iter().filter_map(|row| row.elapsed_ms).sum::<u128>();
        if rows.len() != 5 || elapsed != 11_600 {
            return Err(format!(
                "every attempt must be recorded: {} rows, {elapsed} ms",
                rows.len()
            ));
        }
        let first_selector = rows
            .iter()
            .take(4)
            .filter_map(|row| row.elapsed_ms)
            .sum::<u128>();
        if first_selector != 11_000 {
            return Err(format!("lock-wait attempts lost time: {first_selector}"));
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_lock_wait_does_not_consume_the_budget_but_stays_bounded()
    -> Result<(), String> {
        // A lock wait that clears within the retry bound completes.
        let mut calls = 0;
        let output = capture_past_lock_wait(&lock_spawn(), &mut |_| {
            calls += 1;
            Ok(if calls <= 3 {
                lock_wait_output(true)
            } else {
                timed_output(Some(status(0)), "case: test\n", "", false)
            })
        })?;
        if output.timed_out || calls != 4 {
            return Err(format!("lock wait was not retried to completion: {calls}"));
        }
        // Negative experiment: a lock that never clears still fails, distinctly.
        let mut calls = 0;
        let output = capture_past_lock_wait(&lock_spawn(), &mut |_| {
            calls += 1;
            Ok(lock_wait_output(true))
        })?;
        if !output.timed_out || calls != LOCK_WAIT_RETRIES + 1 {
            return Err(format!("unbounded or swallowed lock wait: {calls}"));
        }
        let (success, _, stderr) = enumeration_result(output, TEST_COVERED_BY_LIST_TIMEOUT);
        if success || !stderr.starts_with(COVERED_BY_LOCK_WAIT_PREFIX) {
            return Err(format!("lock-wait timeout was not distinct: {stderr}"));
        }
        // Negative experiment: a real timeout with no lock wait is not retried.
        let mut calls = 0;
        let output = capture_past_lock_wait(&lock_spawn(), &mut |_| {
            calls += 1;
            Ok(timed_output(None, "", "Compiling x\n", true))
        })?;
        let (_, _, stderr) = enumeration_result(output, TEST_COVERED_BY_LIST_TIMEOUT);
        if calls != 1 || !stderr.starts_with(COVERED_BY_INSTRUMENT_PREFIX) {
            return Err(format!("real timeout was retried or mislabeled: {calls}"));
        }
        // Negative experiment: a stale lock line followed by compile output is
        // not a lock wait, so it is neither retried nor labeled as one.
        let mut calls = 0;
        let output = capture_past_lock_wait(&lock_spawn(), &mut |_| {
            calls += 1;
            Ok(timed_output(
                None,
                "",
                "    Blocking waiting for file lock on build directory\n   Compiling xtask v0.1.0\n",
                true,
            ))
        })?;
        let (_, _, stderr) = enumeration_result(output, TEST_COVERED_BY_LIST_TIMEOUT);
        if calls != 1 || !stderr.starts_with(COVERED_BY_INSTRUMENT_PREFIX) {
            return Err(format!(
                "stale lock line was retried or mislabeled: {calls}: {stderr}"
            ));
        }
        // Retry history is kept in the report text.
        let output = capture_past_lock_wait(&lock_spawn(), &mut |_| Ok(lock_wait_output(true)))?;
        if !output.stderr.starts_with("xtask: retried 6 time(s)") {
            return Err(format!("retry history missing: {}", output.stderr));
        }
        // Both timeouts surface as instrument failures through the validator.
        let commands = [common(4, "cargo test -p xtask slow_filter")];
        let error = match validate_test_covered_by_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            |_| {
                Ok((
                    false,
                    String::new(),
                    format!("{COVERED_BY_LOCK_WAIT_PREFIX} timed out"),
                ))
            },
        ) {
            Ok(_) => return Err("lock-wait timeout unexpectedly passed".to_string()),
            Err(error) => error,
        };
        if !is_covered_by_instrument_failure(&error) {
            return Err(format!("lock wait not an instrument failure: {error}"));
        }
        // Negative experiment: the phrase quoted in embedded cargo output of a
        // genuine failure does not make it an instrument failure.
        let spoofed =
            validate_test_covered_by_with("policy.toml", &commands, FilePolicyHost::Unix, |_| {
                Ok((
                    false,
                    String::new(),
                    format!("error: {INSTRUMENT_FAILURE_PHRASE}"),
                ))
            });
        match spoofed {
            Err(error) if !is_covered_by_instrument_failure(&error) => {}
            other => return Err(format!("spoofed phrase read as instrument: {other:?}")),
        }
        if is_covered_by_instrument_failure("policy.toml:9 selects zero tests") {
            return Err("unresolved pointer read as instrument failure".to_string());
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_lock_wait_ceiling_stops_retrying_and_names_the_ceiling() -> Result<(), String>
    {
        let attempt = LOCK_WAIT_CEILING / 3 + Duration::from_secs(1);
        // Lock waits whose recorded durations sum past the ceiling stop early,
        // well before the attempt bound.
        let mut calls = 0;
        let output = capture_past_lock_wait(&lock_spawn(), &mut |_| {
            calls += 1;
            let mut output = lock_wait_output(true);
            output.duration = attempt;
            Ok(output)
        })?;
        if calls != 3 || calls > LOCK_WAIT_RETRIES {
            return Err(format!("ceiling did not stop the retries: {calls}"));
        }
        let (success, _, stderr) = enumeration_result(output, TEST_COVERED_BY_LIST_TIMEOUT);
        let ceiling = format!("{LOCK_WAIT_CEILING:?}");
        if success
            || !stderr.starts_with(COVERED_BY_LOCK_WAIT_PREFIX)
            || !stderr.contains(&format!("{LOCK_WAIT_CEILING_NOTE_PREFIX} of {ceiling}"))
        {
            return Err(format!("ceiling stop did not name the ceiling: {stderr}"));
        }
        // Still an instrument failure through the validator, never a pass.
        let commands = [common(4, "cargo test -p xtask slow_filter")];
        let error = match validate_test_covered_by_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            |_| Ok((false, String::new(), stderr.clone())),
        ) {
            Ok(_) => return Err("ceiling stop unexpectedly passed".to_string()),
            Err(error) => error,
        };
        if !is_covered_by_instrument_failure(&error) {
            return Err(format!("ceiling stop not an instrument failure: {error}"));
        }
        // A sum landing exactly on the ceiling is exhausted: the comparison is
        // inclusive.
        let mut calls = 0;
        let output = capture_past_lock_wait(&lock_spawn(), &mut |_| {
            calls += 1;
            let mut output = lock_wait_output(true);
            output.duration = LOCK_WAIT_CEILING / 3;
            Ok(output)
        })?;
        if calls != 3 || !output.stderr.contains(LOCK_WAIT_CEILING_NOTE_PREFIX) {
            return Err(format!("exact-ceiling sum was not exhausted: {calls}"));
        }
        // A sequence below the ceiling is still retried to completion.
        let mut calls = 0;
        let output = capture_past_lock_wait(&lock_spawn(), &mut |_| {
            calls += 1;
            Ok(if calls <= 2 {
                let mut output = lock_wait_output(true);
                output.duration = LOCK_WAIT_CEILING / 4;
                output
            } else {
                timed_output(Some(status(0)), "case: test\n", "", false)
            })
        })?;
        if output.timed_out || calls != 3 || output.stderr.contains(LOCK_WAIT_CEILING_NOTE_PREFIX) {
            return Err(format!("sub-ceiling wait was cut short: {calls}"));
        }
        // Negative experiment: a long real (non-lock) timeout is not a lock
        // wait, is not retried, and is not labeled as the ceiling.
        let mut calls = 0;
        let output = capture_past_lock_wait(&lock_spawn(), &mut |_| {
            calls += 1;
            let mut output = timed_output(None, "", "Compiling x\n", true);
            output.duration = LOCK_WAIT_CEILING * 2;
            Ok(output)
        })?;
        let (_, _, stderr) = enumeration_result(output, TEST_COVERED_BY_LIST_TIMEOUT);
        if calls != 1
            || !stderr.starts_with(COVERED_BY_INSTRUMENT_PREFIX)
            || stderr.contains(LOCK_WAIT_CEILING_NOTE_PREFIX)
        {
            return Err(format!("real timeout changed behavior: {calls}: {stderr}"));
        }
        Ok(())
    }

    #[test]
    fn test_covered_by_zero_tests_stay_unresolved_and_slow_success_passes() -> Result<(), String> {
        let commands = [common(9, "cargo test -p xtask missing_pointer")];
        let unresolved = match validate_test_covered_by_with(
            "policy.toml",
            &commands,
            FilePolicyHost::Unix,
            |_| Ok((true, String::new(), String::new())),
        ) {
            Ok(_) => return Err("zero-test enumeration unexpectedly passed".to_string()),
            Err(error) => error,
        };
        if !unresolved.contains("selects zero tests") || unresolved.contains("instrument timeout") {
            return Err(format!(
                "unresolved pointer was not kept distinct: {unresolved}"
            ));
        }
        let slow_but_complete =
            validate_test_covered_by_with("policy.toml", &commands, FilePolicyHost::Unix, |_| {
                Ok((true, "slow_case: test\n".to_string(), String::new()))
            });
        if slow_but_complete.is_ok() {
            Ok(())
        } else {
            Err(format!(
                "a completed enumeration failed only because it was slow: {slow_but_complete:?}"
            ))
        }
    }
}
