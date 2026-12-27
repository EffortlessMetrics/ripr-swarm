//! What the Go run did not compare, as shared limitations (RIPR-SPEC-0414,
//! "Build and source law").
//!
//! A place is unfinished when it stayed undecided because it was never compared:
//! its file or a test that reaches it was left out, this kind of change is not
//! compared, or a time or step limit cut the work short. A place that was
//! followed and stayed undecided is an ordinary `static_unknown`, as in the
//! other adapters, and leaves the run complete.

use super::findings::{Undecided, reason_text};
use super::packet::{Change, Verdict};
use crate::analysis::pipeline::bounded_path_listing;
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage, MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The changed places whose comparison was not done or not finished.
pub(super) fn unfinished(module: &Path, change: &Change) -> Option<Undecided> {
    let unfinished = change.verdict == Verdict::Unknown
        && matches!(
            change.reason.as_str(),
            "change_not_evaluated" | "budget" | "too_large_to_follow" | "tests_left_out_of_build"
        );
    unfinished.then(|| Undecided {
        file: module.join(&change.file),
        line: change.line,
        kind: change.reason.clone(),
    })
}

/// Changed files left out as a whole.
pub(super) fn skipped_files(undecided: &[Undecided]) -> usize {
    undecided
        .iter()
        .filter(|place| place.line == 0 && place.kind != "go_previous_version_unparsed")
        .map(|place| &place.file)
        .collect::<BTreeSet<_>>()
        .len()
}

/// One limitation for each reason, naming the places it covers.
pub(super) fn limitations(places: &[Undecided]) -> Result<Vec<AnalysisLimitation>, String> {
    let mut groups: BTreeMap<&str, BTreeSet<(&PathBuf, usize)>> = BTreeMap::new();
    for place in places {
        groups
            .entry(place.kind.as_str())
            .or_default()
            .insert((&place.file, place.line));
    }
    groups
        .into_iter()
        .map(|(kind, places)| limitation(kind, &places))
        .collect()
}

fn limitation(
    kind: &str,
    places: &BTreeSet<(&PathBuf, usize)>,
) -> Result<AnalysisLimitation, String> {
    let (limitation_kind, recovery_kind, recovery) = cause(kind);
    let listed: Vec<String> = places
        .iter()
        .map(|(file, line)| super::findings::place_text(file, *line))
        .collect();
    let count = places.len();
    let noun = if count == 1 { "place" } else { "places" };
    let limitation = AnalysisLimitation::new(
        limitation_kind,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(recovery_kind, recovery)?,
    )
    .with_affected_items(u64::try_from(count).unwrap_or(u64::MAX))?
    .with_detail(format!(
        "{count} changed Go {noun} not compared: {}; {}",
        bounded_path_listing(&listed),
        reason_text(kind)
    ))?;
    let files: BTreeSet<&PathBuf> = places.iter().map(|(file, _)| *file).collect();
    // A name that is not portable stays in the detail alone.
    Ok(match (files.first(), files.len()) {
        (Some(file), 1) => limitation
            .clone()
            .with_path(super::findings::slashed(file))
            .unwrap_or(limitation),
        _ => limitation,
    })
}

/// Unchanged files next to the change that keep a package from being read or
/// built, one limitation for each reason.
pub(super) fn unread_nearby(places: &[Undecided]) -> Result<Vec<AnalysisLimitation>, String> {
    let mut groups: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for place in places {
        groups
            .entry(place.kind.as_str())
            .or_default()
            .insert(super::findings::place_text(&place.file, place.line));
    }
    groups
        .into_iter()
        .map(|(kind, names)| {
            let text = match kind {
                "go_package_does_not_type_check" => {
                    "Go files near the change do not type-check in this build, so `go test` cannot run the tests that need them"
                }
                "go_dependency_missing" => {
                    "Go files near the change import a module that is not in the module cache, so their tests may be missing"
                }
                _ => {
                    "Go files near the change are in a package that does not parse, so tests in it may be missing"
                }
            };
            listing(kind, text, &names.into_iter().collect::<Vec<_>>())
        })
        .collect()
}

/// Files that ripr has nothing to compare for, whose change can still alter
/// what the Go code does: what was deleted, and what is not Go source.
pub(super) fn unread_inputs(
    root: &Path,
    changed: &[PathBuf],
    deleted: &[PathBuf],
) -> Result<Vec<AnalysisLimitation>, String> {
    let names = |files: &[PathBuf], go_source: bool| -> Vec<String> {
        files
            .iter()
            .filter(|file| {
                is_input(root, file)
                    || go_source
                        && super::route(file) == Some(super::LanguageId::Go)
                        && !super::is_go_test_path(file)
            })
            .map(|file| super::findings::slashed(file))
            .collect()
    };
    let removed = names(deleted, true);
    let inputs = names(changed, false);
    [
        (
            "go_file_deleted",
            "Go files were deleted, and ripr does not compare the code they held",
            removed,
        ),
        (
            "go_input_changed",
            "go.mod, go.work and assembly files changed, and ripr does not compare them",
            inputs,
        ),
    ]
    .into_iter()
    .filter(|(_, _, names)| !names.is_empty())
    .map(|(kind, text, names)| listing(kind, text, &names))
    .collect()
}

/// `go.mod`, `go.work`, and assembly in a Go module.
fn is_input(root: &Path, path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == "go.mod" || name == "go.work")
        || path.extension().is_some_and(|extension| extension == "s")
            && super::module_dir(root, path).is_some()
}

/// The changed files of one module whose analysis failed.
pub(super) fn failed_module(
    module: &Path,
    files: &[PathBuf],
    error: &str,
) -> Result<AnalysisLimitation, String> {
    let names: Vec<String> = files
        .iter()
        .map(|file| super::findings::slashed(file))
        .collect();
    let name = match super::findings::slashed(module) {
        name if name.is_empty() => ".".to_string(),
        name => crate::terminal_text::prose_path_text(&name),
    };
    let error: String = error.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = format!(
        "Go module `{name}` was not analyzed, so its changed files are not compared: {}; {error}",
        bounded_path_listing(&names)
    )
    .chars()
    .take(MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
    .collect();
    AnalysisLimitation::new(
        AnalysisLimitationKind::ProducerFailure,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(
            AnalysisRecoveryKind::InspectFailure,
            "Run `go build ./...` in that module, fix what it reports, then re-run the analysis.",
        )?,
    )
    .with_affected_items(u64::try_from(names.len()).unwrap_or(u64::MAX))?
    .with_detail(text)
}

fn listing(kind: &str, text: &str, names: &[String]) -> Result<AnalysisLimitation, String> {
    let (limitation_kind, recovery_kind, recovery) = cause(kind);
    AnalysisLimitation::new(
        limitation_kind,
        AnalysisStage::LanguageAdapter,
        AnalysisRecovery::new(recovery_kind, recovery)?,
    )
    .with_affected_items(u64::try_from(names.len()).unwrap_or(u64::MAX))?
    .with_detail(format!("{text}: {}", bounded_path_listing(names)))
}

fn cause(kind: &str) -> (AnalysisLimitationKind, AnalysisRecoveryKind, &'static str) {
    use AnalysisLimitationKind::{LanguageScopeUnsupported, ProducerTimeout};
    use AnalysisRecoveryKind::{EditSource, InspectFailure, NarrowDiff, VerifySeparately};
    match kind {
        "budget" => (
            ProducerTimeout,
            NarrowDiff,
            "Check a smaller diff, for example one package at a time, then re-run the analysis.",
        ),
        "too_large_to_follow" => (
            LanguageScopeUnsupported,
            VerifySeparately,
            "A smaller test of the changed function can be followed; or check the change by hand.",
        ),
        "go_dependency_missing" => (
            LanguageScopeUnsupported,
            InspectFailure,
            "Run `go mod download` in the module, then re-run the analysis.",
        ),
        "go_file_deleted" => (
            LanguageScopeUnsupported,
            VerifySeparately,
            "Check by hand that no behavior depends on the deleted code.",
        ),
        "go_module_not_found" => (
            LanguageScopeUnsupported,
            EditSource,
            "Add a go.mod at or above the file, or check it by hand, then re-run the analysis.",
        ),
        "go_package_unresolved"
        | "go_package_does_not_parse"
        | "go_package_does_not_type_check" => (
            LanguageScopeUnsupported,
            InspectFailure,
            "Run `go vet` on the package, fix what it reports, then re-run the analysis.",
        ),
        "tests_left_out_of_build" => (
            LanguageScopeUnsupported,
            VerifySeparately,
            "Run the tests that need build tags or another platform on their own.",
        ),
        "go_previous_version_unparsed" => (
            LanguageScopeUnsupported,
            InspectFailure,
            "Make sure the diff matches the files in the working tree, then re-run the analysis.",
        ),
        _ => (
            LanguageScopeUnsupported,
            VerifySeparately,
            "ripr does not compare these changes; check them with their own tests.",
        ),
    }
}
