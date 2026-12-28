//! Skip content scans of unchanged Yarn committed package-manager bundles
//! (#21585).
//!
//! Repositories that use Yarn Berry check multi-megabyte `.cjs` bundles under
//! `.yarn/releases/` and `.yarn/plugins/`. They are workspace sources for
//! discovery, but when no diff touches them and no test imports them, parsing
//! them on every run wastes time without changing findings. Those files stay
//! out of the Phase-1 read and parse loop; the skip is disclosed in the run's
//! limitations.

use super::bounded_read::CappedWorkspaceSources;
use super::offpath_mocks::import_specifiers;
use super::paths::{is_relative_specifier, normalized_path};
use super::related_tests::normalized_relative_import_module;
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::config::is_yarn_committed_package_manager_path;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Taxonomy detail prefix for the skip disclosure (also checked by tests).
pub(crate) const YARN_BUNDLE_CONTENT_SKIPPED_DETAIL_PREFIX: &str =
    "typescript_yarn_bundle_content_skipped:";

/// Most bytes read from one file when scanning test imports for bundle paths.
const TEST_IMPORT_SCAN_MAX_BYTES: u64 = 4 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    static LAST_YARN_BUNDLE_CONTENT_SKIPPED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// How many committed bundle paths the last run on this thread skipped.
#[cfg(test)]
pub(crate) fn last_yarn_bundle_content_skipped_for_test() -> usize {
    LAST_YARN_BUNDLE_CONTENT_SKIPPED.with(std::cell::Cell::get)
}

#[derive(Debug)]
pub(crate) struct YarnBundleScanPlan {
    pub(crate) skipped_count: usize,
    /// Normalized workspace-relative paths intentionally omitted from the read.
    pub(crate) skipped_paths: BTreeSet<String>,
}

/// Read workspace sources, deferring unchanged Yarn bundles that no test names.
pub(crate) fn read_workspace_sources_with_yarn_bundle_skips(
    root: &Path,
    workspace_files: &[PathBuf],
    changed_paths: &[String],
    file_read_limit: u64,
    workspace_read_budget: u64,
) -> (CappedWorkspaceSources, YarnBundleScanPlan) {
    let yarn_paths = yarn_bundle_paths(workspace_files);
    let changed_yarn = changed_yarn_paths(changed_paths, &yarn_paths);
    let first_pass_files: Vec<PathBuf> = workspace_files
        .iter()
        .filter(|file| {
            let normalized = normalized_path(file);
            !yarn_paths.contains(normalized.as_str()) || changed_yarn.contains(normalized.as_str())
        })
        .cloned()
        .collect();
    let mut workspace_read = super::bounded_read::read_workspace_sources_capped(
        root,
        &first_pass_files,
        file_read_limit,
        workspace_read_budget,
    );
    let runner_tests = super::runner_test_include::runner_included_test_files(
        workspace_files,
        &workspace_read.sources,
        super::discovery::is_test_file,
    );
    let is_test_for_import_scan = |path: &Path| {
        super::discovery::is_test_file(path)
            || runner_tests.contains(normalized_path(path).as_str())
    };
    let imported_yarn = yarn_paths_imported_by_tests(
        root,
        workspace_files,
        &workspace_read.sources,
        &yarn_paths,
        is_test_for_import_scan,
    );
    let required_yarn: BTreeSet<String> = changed_yarn
        .iter()
        .chain(imported_yarn.iter())
        .cloned()
        .collect();
    let to_read_yarn: Vec<PathBuf> = workspace_files
        .iter()
        .filter(|file| {
            let normalized = normalized_path(file);
            required_yarn.contains(normalized.as_str())
                && !workspace_read.sources.contains_key(*file)
        })
        .cloned()
        .collect();
    if !to_read_yarn.is_empty() {
        let consumed: u64 = workspace_read
            .sources
            .values()
            .map(|source| source.len() as u64)
            .sum();
        let remaining_budget = workspace_read_budget.saturating_sub(consumed);
        let yarn_read = super::bounded_read::read_workspace_sources_capped(
            root,
            &to_read_yarn,
            file_read_limit,
            remaining_budget,
        );
        merge_workspace_reads(&mut workspace_read, yarn_read);
    }
    let skipped_paths: BTreeSet<String> = yarn_paths
        .iter()
        .filter(|path| !required_yarn.contains(path.as_str()))
        .cloned()
        .collect();
    let skipped_count = skipped_paths.len();
    #[cfg(test)]
    LAST_YARN_BUNDLE_CONTENT_SKIPPED.with(|cell| cell.set(skipped_count));
    (
        workspace_read,
        YarnBundleScanPlan {
            skipped_count,
            skipped_paths,
        },
    )
}

fn merge_workspace_reads(into: &mut CappedWorkspaceSources, extra: CappedWorkspaceSources) {
    for (path, source) in extra.sources {
        into.sources.insert(path, source);
    }
    into.limits.extend(extra.limits);
    into.io_failures.extend(extra.io_failures);
    into.consumed.absorb(extra.consumed);
}

fn yarn_bundle_paths(workspace_files: &[PathBuf]) -> BTreeSet<String> {
    workspace_files
        .iter()
        .filter(|file| is_yarn_committed_package_manager_path(file))
        .map(|file| normalized_path(file))
        .collect()
}

fn changed_yarn_paths(changed_paths: &[String], yarn_paths: &BTreeSet<String>) -> BTreeSet<String> {
    changed_paths
        .iter()
        .filter(|path| yarn_paths.contains(path.as_str()))
        .cloned()
        .collect()
}

fn yarn_paths_imported_by_tests(
    root: &Path,
    workspace_files: &[PathBuf],
    sources: &HashMap<PathBuf, String>,
    yarn_paths: &BTreeSet<String>,
    is_test_for_import_scan: impl Fn(&Path) -> bool,
) -> BTreeSet<String> {
    let mut imported = BTreeSet::new();
    for file in workspace_files {
        if !is_test_for_import_scan(file) {
            continue;
        }
        let Some(source) = sources.get(file) else {
            continue;
        };
        let scan = capped_test_import_scan_prefix(source, TEST_IMPORT_SCAN_MAX_BYTES);
        for specifier in import_specifiers(scan) {
            if let Some(path) = yarn_path_named_by_import(root, file, &specifier, yarn_paths) {
                imported.insert(path);
            }
        }
    }
    imported
}

fn yarn_path_named_by_import(
    root: &Path,
    importer: &Path,
    specifier: &str,
    yarn_paths: &BTreeSet<String>,
) -> Option<String> {
    let lexical = lexical_resolve_specifier(importer, specifier)?;
    if yarn_paths.contains(lexical.as_str()) {
        return Some(lexical);
    }
    if !is_relative_specifier(specifier) {
        return None;
    }
    normalized_relative_import_module(importer, specifier, None, Some(root)).and_then(|module| {
        yarn_paths
            .iter()
            .find(|path| path.ends_with(&format!("/{module}")) || **path == module)
            .cloned()
    })
}

fn capped_test_import_scan_prefix(source: &str, max_bytes: u64) -> &str {
    if source.len() as u64 <= max_bytes {
        return source;
    }
    let limit = match usize::try_from(max_bytes) {
        Ok(limit) => limit.min(source.len()),
        Err(_) => source.len(),
    };
    if limit >= source.len() {
        source
    } else {
        &source[..source.floor_char_boundary(limit)]
    }
}

fn lexical_resolve_specifier(importer: &Path, specifier: &str) -> Option<String> {
    if !(specifier.starts_with("./") || specifier.starts_with("../")) {
        return None;
    }
    let importer_dir = importer.parent().unwrap_or(Path::new(""));
    let mut resolved = PathBuf::new();
    for component in importer_dir.components() {
        if let std::path::Component::Normal(name) = component {
            resolved.push(name);
        }
    }
    for component in Path::new(specifier).components() {
        match component {
            std::path::Component::ParentDir => {
                resolved.pop();
            }
            std::path::Component::Normal(name) => resolved.push(name),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(normalized_path(&resolved))
}

pub(crate) fn yarn_bundle_content_skipped_limitation(
    skipped_count: usize,
) -> Result<Option<AnalysisLimitation>, String> {
    if skipped_count == 0 {
        return Ok(None);
    }
    let items = u64::try_from(skipped_count).map_err(|err| {
        format!(
            "yarn bundle content skip count does not fit in a limitation affected-items field: {err}"
        )
    })?;
    let files = if skipped_count == 1 { "file" } else { "files" };
    let pronoun = if skipped_count == 1 { "it" } else { "them" };
    Ok(Some(
        AnalysisLimitation::new(
            AnalysisLimitationKind::RequestedScopeExcluded,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::Retry,
                "Change a committed Yarn package-manager bundle or import it from a test when you need findings that depend on its contents; otherwise this skip is expected.",
            )?,
        )
        .with_affected_items(items)?
        .with_detail(format!(
            "{YARN_BUNDLE_CONTENT_SKIPPED_DETAIL_PREFIX} {skipped_count} committed package-manager bundle {files} omitted from the content scan because the diff did not change {pronoun} and no test imports {pronoun}",
        ))?,
    ))
}

#[cfg(test)]
#[path = "yarn_bundle_scan_tests.rs"]
mod tests;
