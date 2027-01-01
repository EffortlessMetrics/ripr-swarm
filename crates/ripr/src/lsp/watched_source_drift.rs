//! Watched-file events for sources the committed snapshot already analyzed
//! (#14099), for sources created since (#18047), and for the pytest
//! configuration that decides which Python tests are collected.
//!
//! A file that is not open has no document-sync path: when it is deleted,
//! renamed or rewritten outside the editor (a terminal, a formatter, a coding
//! agent) the only signal is `workspace/didChangeWatchedFiles`. This module
//! decides whether such an event moved a committed input, so the caller can
//! schedule one diagnostics refresh instead of leaving rows on a file that is
//! gone or on evidence that predates the rewrite.
//!
//! It makes no analysis claim. The consumed-source carrier stays the owner of
//! "do these bytes still match" (`ConsumedRustSources::first_drift`); this
//! file only routes events to it.

use super::uri::{
    file_uri_relative_to_root, file_uris_match_on, path_from_file_uri, paths_equal_or_below_on,
};
use crate::analysis::consumed_source::ConsumedRustSources;
use crate::output::path::{host_paths_case_insensitive, path_identity_key_on};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use tower_lsp_server::ls_types::{FileChangeType, FileEvent, LSPAny, Uri};

/// `WatchKind.Create`: a new source file, such as a test an agent or a
/// terminal wrote, can add the discriminator a committed gap says is missing.
const WATCH_CREATE: u32 = 1;
/// `WatchKind.Change`: a rewrite of a source file.
const WATCH_CHANGE: u32 = 2;
/// `WatchKind.Delete`.
const WATCH_DELETE: u32 = 4;

/// Root-anchored watchers for what a committed snapshot can refer to.
/// Registered with the root diagnostics inputs so they follow root
/// transitions. `absolute_root` is the glob-safe display form the caller
/// already validated; it is used only when the client cannot anchor a
/// `RelativePattern`.
///
/// A third registration covers the pytest configuration files the Python
/// collection pass reads (`pytest.ini`, `pyproject.toml`, ...) for creation
/// and change; their deletion rides the root-wide delete watcher.
///
/// Two registrations, so a source file never reaches the server twice for one
/// deletion: source files are watched for creation and change, and every path under the
/// root is watched for deletion. The deletion glob is not limited to source
/// extensions because a folder deleted as one entry (`rm -rf src/nested`, a
/// branch switch) is reported as the folder, not as the files it held, and a
/// glob that matches only `*.rs` never sees it (#14099).
pub(super) fn committed_source_watchers(
    root_uri: Option<&Uri>,
    absolute_root: &str,
) -> Vec<LSPAny> {
    let extensions = ["rs", "py", "pm", "pl", "t", "psgi"]
        .iter()
        .chain(crate::analysis::TYPESCRIPT_SOURCE_EXTENSIONS)
        .chain(crate::analysis::JAVASCRIPT_SOURCE_EXTENSIONS)
        .copied()
        .collect::<Vec<_>>()
        .join(",");
    let pattern = format!("**/*.{{{extensions}}}");
    let glob = |pattern: &str| match root_uri {
        Some(base) => serde_json::json!({"baseUri": base.as_str(), "pattern": pattern}),
        None => serde_json::json!(format!("{absolute_root}/{pattern}")),
    };
    let pytest_config = format!(
        "**/{{{}}}",
        crate::config::PYTEST_CONFIG_FILE_NAMES.join(",")
    );
    vec![
        serde_json::json!({"globPattern": glob(&pattern), "kind": WATCH_CREATE | WATCH_CHANGE}),
        serde_json::json!({"globPattern": glob("**/*"), "kind": WATCH_DELETE}),
        serde_json::json!({"globPattern": glob(&pytest_config), "kind": WATCH_CREATE | WATCH_CHANGE}),
    ]
}

/// The committed inputs one batch of watched-file events is checked against.
pub(super) struct CommittedSources<'a> {
    pub(super) root: &'a Path,
    pub(super) consumed: &'a ConsumedRustSources,
    /// Every URI the committed snapshot carries diagnostics for.
    pub(super) diagnostic_uris: Vec<&'a Uri>,
    /// Root-relative files that committed findings list as related tests.
    pub(super) related_test_files: BTreeSet<PathBuf>,
    /// The repository's `[languages]` configuration: each preview adapter's
    /// handwritten-file and excluded-pattern declarations decide which script
    /// sources it reads.
    pub(super) languages: &'a crate::config::LanguagesConfig,
}

/// The root-relative files that committed findings list as related tests. A
/// file outside the root or an unnormalized path is dropped: it cannot be
/// matched against a watched-file event under the root.
pub(super) fn related_test_files<'a>(
    root: &Path,
    files: impl IntoIterator<Item = &'a Path>,
) -> BTreeSet<PathBuf> {
    related_test_files_on(root, files, host_paths_case_insensitive())
}

/// [`related_test_files`] with host case-insensitivity explicit, mirroring
/// `file_uris_match_on`: on a case-insensitive host a file recorded under a
/// differently cased root still strips to its root-relative form.
pub(super) fn related_test_files_on<'a>(
    root: &Path,
    files: impl IntoIterator<Item = &'a Path>,
    case_insensitive: bool,
) -> BTreeSet<PathBuf> {
    files
        .into_iter()
        .filter_map(|file| {
            let relative = strip_root_prefix_on(root, file, case_insensitive);
            relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
                .then(|| relative.to_path_buf())
        })
        .collect()
}

fn strip_root_prefix_on(root: &Path, file: &Path, case_insensitive: bool) -> PathBuf {
    if let Ok(relative) = file.strip_prefix(root) {
        return relative.to_path_buf();
    }
    if case_insensitive && paths_equal_or_below_on(root, file, true) {
        file.components().skip(root.components().count()).collect()
    } else {
        file.to_path_buf()
    }
}

fn paths_match_on(left: &Path, right: &Path, case_insensitive: bool) -> bool {
    // The identity key compares raw text, so first restore the component
    // normalization the former PathBuf equality applied: a recorded
    // `tests/./a.rs` (or a repeated separator) names the same file as
    // `tests/a.rs`.
    let normalized = |path: &Path| -> PathBuf {
        path.components()
            .filter(|part| !matches!(part, std::path::Component::CurDir))
            .collect()
    };
    path_identity_key_on(&normalized(left), cfg!(windows), case_insensitive)
        == path_identity_key_on(&normalized(right), cfg!(windows), case_insensitive)
}

/// Whether any event names a committed source whose saved bytes moved.
///
/// - A `Created` source file drifts when it is still a file and the analysis
///   would read it: a new test (an agent, a terminal, `git stash pop`) can
///   discriminate a committed gap, so "no test checks this" is stale once it
///   exists. A creation over a captured path is compared like a change, so an
///   atomic save that recreates the analyzed bytes schedules nothing.
/// - A pytest configuration file (`pytest.ini`, `pyproject.toml`, `tox.ini`,
///   `setup.cfg`, ...) outside dependency and build directories drifts on any
///   event, open or not: its `testpaths`, `python_files` or `addopts` decide
///   which tests pytest collects, so an edit can move a Python finding with
///   no source change, and document sync refreshes no analysis for it. A
///   deletion drifts once the file is confirmed gone.
/// - A created or changed open document is skipped: document sync owns it
///   (#1970, #11153), and the watcher echo of a save the editor already
///   reported must not analyze the same bytes twice. A deleted open document
///   is judged by the rules below, like a closed one: nothing else reports
///   that its file is gone. The backend refreshes when such a file returns.
/// - A path with a captured commitment drifts only when its current bytes
///   hash differently or cannot be read, so a `touch` schedules nothing.
/// - A path without a commitment drifts when it carries committed
///   diagnostics: `Changed` has nothing to compare against, and `Deleted`
///   must be confirmed by the file actually being gone.
/// - A Python, TypeScript, JavaScript or Perl source never has a commitment,
///   so a change to one outside dependency and build directories drifts
///   whether or not it carries diagnostics, and a deletion drifts once the
///   file is confirmed gone (see [`is_uncaptured_script_source`]).
/// - A deleted directory drifts when it is gone and covered a committed
///   source or a diagnostics URI. The registered deletion glob covers every
///   path under the root, so a folder deleted as one entry reaches here.
/// - A test file that a committed finding lists as a related test, but whose
///   bytes the snapshot never captured (a test the analysis matched without
///   loading it as a consumed source), has nothing to compare against: a
///   change drifts, and a deletion drifts once the file is confirmed gone.
///   This is the repair loop where an agent rewrites a test the developer
///   does not have open.
/// - A committed source replaced by a link that resolves outside the root
///   drifts without its new target being read.
pub(super) fn events_drift_committed_sources(
    committed: &CommittedSources<'_>,
    changes: &[FileEvent],
    is_open: &dyn Fn(&Uri) -> bool,
) -> bool {
    events_drift_committed_sources_on(committed, changes, is_open, host_paths_case_insensitive())
}

/// [`events_drift_committed_sources`] with host case-insensitivity explicit,
/// mirroring `file_uris_match_on`.
pub(super) fn events_drift_committed_sources_on(
    committed: &CommittedSources<'_>,
    changes: &[FileEvent],
    is_open: &dyn Fn(&Uri) -> bool,
    case_insensitive: bool,
) -> bool {
    changes
        .iter()
        .any(|event| event_drifts_committed_source(committed, event, is_open, case_insensitive))
}

fn event_drifts_committed_source(
    committed: &CommittedSources<'_>,
    event: &FileEvent,
    is_open: &dyn Fn(&Uri) -> bool,
    case_insensitive: bool,
) -> bool {
    let deleted = event.typ == FileChangeType::DELETED;
    let created = event.typ == FileChangeType::CREATED;
    if !deleted && !created && event.typ != FileChangeType::CHANGED {
        return false;
    }
    if let Some(drifts) = pytest_config_event_drifts(committed, &event.uri, deleted) {
        return drifts;
    }
    // Document sync owns an open document's saves and external rewrites, but
    // it reports nothing when the file vanishes (VS Code keeps the editor open
    // and sends no `didClose`), so a deletion is judged like any other path.
    if !deleted && is_open(&event.uri) {
        return false;
    }
    let Some(path) = path_from_file_uri(&event.uri) else {
        return false;
    };
    let Some(relative) = file_uri_relative_to_root(committed.root, &event.uri) else {
        // The entry no longer resolves under the root. If its lexical place
        // still names a committed source, that source was replaced by a link
        // pointing outside: drift, without reading the new target.
        return paths_equal_or_below_on(committed.root, &path, case_insensitive)
            && committed.consumed.is_captured_input(&strip_root_prefix_on(
                committed.root,
                &path,
                case_insensitive,
            ));
    };
    if committed.consumed.is_captured_input(&relative) {
        return committed
            .consumed
            .first_drift([relative.as_path()], |relative| {
                // A committed source is a file the checkout controls, so it
                // is read only when it is a regular file: a FIFO planted at a
                // captured source would block the editor session forever on
                // `open` (#19221). A refused read is "cannot be read", which
                // is the drift this rule already reports for an unreadable
                // captured path.
                crate::bounded_input::read_repository_file_bytes(committed.root.join(relative)).ok()
            })
            .is_some();
    }
    let is_uncaptured_script_source = is_uncaptured_script_source(&relative, committed.languages);
    if created {
        // A new file: nothing committed refers to it, so what matters is
        // whether the analysis would read it now. The path rules are answered
        // from memory first; only a path they admit is stat'd. A link or a
        // directory is left alone (discovery skips links; a created folder is
        // not reported through the source glob).
        return (is_uncaptured_script_source
            || is_analyzed_rust_source(&relative, committed.languages))
            && std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
    }
    let carries_diagnostics = committed
        .diagnostic_uris
        .iter()
        .any(|uri| file_uris_match_on(uri, &event.uri, case_insensitive));
    let is_related_test = committed
        .related_test_files
        .iter()
        .any(|file| paths_match_on(file, &relative, case_insensitive));
    if !deleted {
        return carries_diagnostics || is_related_test || is_uncaptured_script_source;
    }
    // The delete watcher covers every path under the root, so most events
    // (build output, editor scratch files) name nothing committed: answer that
    // from memory first and touch the filesystem only for a covered path.
    let covers_committed_input = carries_diagnostics
        || is_related_test
        || is_uncaptured_script_source
        || committed
            .related_test_files
            .iter()
            .any(|file| paths_equal_or_below_on(&relative, file, case_insensitive))
        || committed.consumed.any_captured_below(&relative)
        || committed.diagnostic_uris.iter().any(|uri| {
            path_from_file_uri(uri).is_some_and(|stored| {
                !paths_match_on(&stored, &path, case_insensitive)
                    && paths_equal_or_below_on(&path, &stored, case_insensitive)
            })
        });
    // `symlink_metadata` so a dangling link left behind still reads as present
    // (the event named the entry, not its target).
    covers_committed_input && std::fs::symlink_metadata(&path).is_err()
}

/// `Some` when the event names a pytest configuration file under the root:
/// whether it drifts (Python analysis is enabled for this session, the file
/// is present, or confirmed gone for a deletion, and it sits outside the
/// directories the Python walk never enters). `None` for any other path.
///
/// Without Python in the enabled languages (a Rust-only configuration, or a
/// binary built without `lang-python`) no collection pass reads these files,
/// so a `pyproject.toml` edited for other tooling schedules nothing. A change
/// that turns Python detection on is answered by the configuration path
/// (`event_may_change_detection_unclassified`), not here.
fn pytest_config_event_drifts(
    committed: &CommittedSources<'_>,
    uri: &Uri,
    deleted: bool,
) -> Option<bool> {
    let path = path_from_file_uri(uri)?;
    let name = path.file_name()?.to_str()?;
    if !crate::config::PYTEST_CONFIG_FILE_NAMES.contains(&name) {
        return None;
    }
    if !committed
        .languages
        .enabled()
        .contains(&crate::domain::LanguageId::Python)
    {
        return Some(false);
    }
    let root = committed.root;
    let relative = file_uri_relative_to_root(root, uri)?;
    let normalized = relative.to_string_lossy().replace('\\', "/");
    if crate::analysis::path_enters_ignored_dir(&normalized)
        || crate::config::is_detectable_excluded_python_path(&relative)
    {
        return Some(false);
    }
    let present = std::fs::symlink_metadata(&path).is_ok();
    Some(present != deleted)
}

/// Whether `relative` is a Rust source the workspace walk would read: outside
/// the directories the walk never enters (`target`, `fixtures`, `.ripr`,
/// `node_modules`, ...). The pipeline's exclusion authority is consulted too,
/// though it excludes no Rust path today.
fn is_analyzed_rust_source(relative: &Path, languages: &crate::config::LanguagesConfig) -> bool {
    if crate::analysis::route(relative) != Some(crate::domain::LanguageId::Rust) {
        return false;
    }
    if crate::analysis::is_excluded_from_diff_and_workspace_index(
        crate::domain::LanguageId::Rust,
        relative,
        languages,
    ) {
        return false;
    }
    let normalized = relative.to_string_lossy().replace('\\', "/");
    !crate::analysis::path_enters_ignored_dir(&normalized)
}

/// Whether `relative` is a Python, TypeScript, JavaScript or Perl source the
/// analysis would read, for which a snapshot holds no captured bytes.
///
/// Only Rust sources are captured (`ConsumedRustSources`), so for these
/// languages there is nothing to compare a rewrite against. A snapshot with no
/// diagnostics on such a file therefore knows nothing about it: before this
/// rule, a clean Python or TypeScript file rewritten outside the editor kept
/// its clean result until the next save inside the editor, while the same
/// rewrite of a Rust file refreshed. The event is treated as drift instead,
/// which costs at most one interactive refresh for a `touch`.
///
/// Dependency, environment and build directories are left out so an install
/// or a build that rewrites thousands of files schedules nothing. The
/// rule is the one the analysis pipeline applies to decide that neither the
/// diff loop nor the workspace walk of a language reads a path, so a file
/// declared in `[languages.<lang>] handwritten_files` refreshes although it
/// sits in an excluded directory, and a file matched by
/// `excluded_file_patterns` does not.
fn is_uncaptured_script_source(
    relative: &Path,
    languages: &crate::config::LanguagesConfig,
) -> bool {
    let Some(language) = crate::analysis::route(relative) else {
        return false;
    };
    if language == crate::domain::LanguageId::Rust {
        return false;
    }
    // The producers' own authority: generated names, configured exclusion
    // globs, and excluded directories minus declared handwritten files.
    if crate::analysis::is_excluded_from_diff_and_workspace_index(language, relative, languages) {
        return false;
    }
    let normalized = relative.to_string_lossy().replace('\\', "/");
    !crate::analysis::path_enters_ignored_dir(&normalized)
}

#[cfg(test)]
mod tests;
