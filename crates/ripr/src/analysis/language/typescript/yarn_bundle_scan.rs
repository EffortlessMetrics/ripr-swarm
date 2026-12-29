//! Skip content scans of unchanged Yarn committed package-manager bundles
//! (#21585).
//!
//! Repositories that use Yarn Berry check multi-megabyte `.cjs` bundles under
//! `.yarn/releases/` and `.yarn/plugins/`. They are workspace sources for
//! discovery, but when no diff touches them and no test imports them, parsing
//! them on every run wastes time without changing findings. Workspace reads stay
//! in discovery order under the shared capped-read budget; only owner and test
//! extraction are skipped for those paths, while a lighter importer-graph pass
//! still runs. The skip is disclosed in the run's limitations.

use super::bounded_read::CappedWorkspaceSources;
use super::offpath_mocks::import_specifiers;
use super::paths::normalized_path;
use super::related_tests::normalized_relative_import_module;
use super::tsconfig::{TsAliasMap, load_alias_map_with_read_error};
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

const IMPORT_KEYWORDS: &[&str] = &["from", "import", "require", "require.resolve"];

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
    /// Normalized workspace-relative bundle paths whose owner/test extraction
    /// was skipped (their sources are still read in discovery order).
    pub(crate) skipped_paths: BTreeSet<String>,
}

/// Read workspace sources once in discovery order, then decide which bundles
/// skip owner/test extraction.
pub(crate) fn read_workspace_sources_with_yarn_bundle_skips(
    root: &Path,
    workspace_files: &[PathBuf],
    changed_paths: &[String],
    file_read_limit: u64,
    workspace_read_budget: u64,
) -> (CappedWorkspaceSources, YarnBundleScanPlan) {
    let yarn_paths = yarn_bundle_paths(workspace_files);
    let changed_yarn = changed_yarn_paths(changed_paths, &yarn_paths);
    let workspace_read = super::bounded_read::read_workspace_sources_capped(
        root,
        workspace_files,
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
    let alias_map = load_alias_map_with_read_error(root).0;
    let imported_yarn = yarn_paths_imported_by_tests(
        root,
        workspace_files,
        &workspace_read.sources,
        &yarn_paths,
        is_test_for_import_scan,
        alias_map.as_ref(),
    );
    let required_yarn: BTreeSet<String> = changed_yarn
        .iter()
        .chain(imported_yarn.iter())
        .cloned()
        .collect();
    let tests_unread = workspace_files.iter().any(|file| {
        is_test_for_import_scan(file) && !workspace_read.sources.contains_key(file)
    });
    let skipped_paths: BTreeSet<String> = if tests_unread {
        // A test we could not read may still import a bundle; skipping content
        // would be fail-closed on the import graph (#21585 review).
        BTreeSet::new()
    } else {
        yarn_paths
            .iter()
            .filter(|path| !required_yarn.contains(path.as_str()))
            .cloned()
            .collect()
    };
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

fn yarn_bundle_paths(workspace_files: &[PathBuf]) -> BTreeSet<String> {
    let untracked: BTreeSet<String> = crate::analysis::committed_source::current_overlay()
        .map(|overlay| {
            overlay
                .untracked_source_paths()
                .into_iter()
                .collect::<BTreeSet<_>>()
        })
        .unwrap_or_default();
    workspace_files
        .iter()
        .filter(|file| is_yarn_committed_package_manager_path(file))
        .map(|file| normalized_path(file))
        .filter(|path| !untracked.contains(path))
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
    alias_map: Option<&TsAliasMap>,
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
        for specifier in yarn_bundle_test_import_specifiers(scan) {
            if let Some(path) =
                yarn_path_named_by_import(root, file, &specifier, yarn_paths, alias_map)
            {
                imported.insert(path);
            }
        }
    }
    imported
}

/// Module specifiers a test file may use to name a Yarn bundle, including
/// `import /* … */ "bundle"` forms and helper-call literals `import_specifiers`
/// does not keyword-match.
fn yarn_bundle_test_import_specifiers(source: &str) -> Vec<String> {
    let mut out = import_specifiers(source);
    for (start, quote) in source
        .char_indices()
        .filter(|(_, ch)| matches!(ch, '"' | '\'' | '`'))
    {
        let body_start = start + quote.len_utf8();
        let Some(rest) = source.get(body_start..) else {
            continue;
        };
        let Some(len) = rest.find([quote, '\n']) else {
            continue;
        };
        if !rest[len..].starts_with(quote) {
            continue;
        }
        let Some(literal) = unescape_import_literal(&rest[..len]) else {
            continue;
        };
        if literal.is_empty() || literal.len() > 512 {
            continue;
        }
        if literal.contains(char::is_whitespace) || literal.contains("${") {
            continue;
        }
        let keyword_led = import_keyword_led_at(source, start);
        let yarn_shaped = literal.contains(".yarn/releases")
            || literal.contains(".yarn/plugins")
            || literal.starts_with('.')
            || literal.starts_with('/')
            || literal.starts_with('@');
        if (keyword_led || yarn_shaped) && !out.iter().any(|seen| seen == &literal) {
            out.push(literal);
        }
    }
    out
}

fn import_keyword_led_at(source: &str, literal_start: usize) -> bool {
    let before = strip_trailing_line_comments(strip_trailing_block_comments(
        source[..literal_start].trim_end(),
    ));
    let before = before.strip_suffix('(').map_or(before, str::trim_end);
    IMPORT_KEYWORDS.iter().any(|keyword| {
        before.strip_suffix(keyword).is_some_and(|head| {
            !head
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
        })
    })
}

fn strip_trailing_block_comments(mut text: &str) -> &str {
    loop {
        text = text.trim_end();
        let Some(close) = text.rfind("*/") else {
            break;
        };
        let Some(open) = text[..close].rfind("/*") else {
            break;
        };
        text = text[..open].trim_end();
    }
    text
}

fn strip_trailing_line_comments(mut text: &str) -> &str {
    loop {
        text = text.trim_end();
        let Some((head, tail)) = text.rsplit_once("//") else {
            break;
        };
        if tail.contains(['"', '\'', '`']) {
            break;
        }
        text = head;
    }
    text
}

fn unescape_import_literal(literal: &str) -> Option<String> {
    if !literal.contains('\\') {
        return Some(literal.to_string());
    }
    let mut out = String::with_capacity(literal.len());
    let mut chars = literal.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next()? {
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            '\'' => out.push('\''),
            '/' => out.push('/'),
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }
                let mut hex = String::new();
                while let Some(&next) = chars.peek() {
                    if next == '}' {
                        chars.next();
                        break;
                    }
                    hex.push(next);
                    chars.next();
                }
                let code = u32::from_str_radix(&hex, 16).ok()?;
                out.push(char::from_u32(code)?);
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    Some(out)
}

fn yarn_path_named_by_import(
    root: &Path,
    importer: &Path,
    specifier: &str,
    yarn_paths: &BTreeSet<String>,
    alias_map: Option<&TsAliasMap>,
) -> Option<String> {
    let decoded = percent_decode_import_specifier(specifier)?;
    let specifier = decoded.split(['?', '#']).next().unwrap_or(decoded.as_str());
    if let Some(lexical) = lexical_resolve_specifier(importer, specifier)
        && let Some(path) = yarn_path_for_resolved_module(lexical.as_str(), yarn_paths)
    {
        return Some(path);
    }
    normalized_relative_import_module(importer, specifier, alias_map, Some(root))
        .and_then(|module| yarn_path_for_resolved_module(module.as_str(), yarn_paths))
}

fn yarn_path_for_resolved_module(module: &str, yarn_paths: &BTreeSet<String>) -> Option<String> {
    if yarn_paths.contains(module) {
        return Some(module.to_string());
    }
    for suffix in [".cjs", ".js", "/index.cjs", "/index.js"] {
        let candidate = format!("{module}{suffix}");
        if yarn_paths.contains(candidate.as_str()) {
            return Some(candidate);
        }
        if let Some(path) = yarn_paths.iter().find(|yarn_path| {
            yarn_path.as_str() == candidate || yarn_path.ends_with(&format!("/{candidate}"))
        }) {
            return Some(path.clone());
        }
    }
    yarn_paths
        .iter()
        .find(|path| path.ends_with(&format!("/{module}")) || path.as_str() == module)
        .cloned()
}

fn percent_decode_import_specifier(specifier: &str) -> Option<String> {
    if !specifier.contains('%') {
        return Some(specifier.to_string());
    }
    let bytes = specifier.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok()?;
            let byte = u8::from_str_radix(hex, 16).ok()?;
            out.push(byte);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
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
            "{YARN_BUNDLE_CONTENT_SKIPPED_DETAIL_PREFIX} {skipped_count} committed package-manager bundle {files} skipped owner and test extraction because the diff did not change {pronoun} and no test imports {pronoun}",
        ))?,
    ))
}

/// Export facts for one unchanged Yarn bundle read only for importer-graph
/// membership (#21585).
pub(crate) fn importer_graph_facts_for_yarn_bundle(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&super::tsconfig::TsAliasMap>,
) -> Result<super::related_tests::ModuleExportFacts, String> {
    super::extraction_cache::compute_importer_graph_file_facts(
        relative,
        source,
        workspace_root,
        alias_map,
    )
}

#[cfg(test)]
#[path = "yarn_bundle_scan_tests.rs"]
mod tests;
