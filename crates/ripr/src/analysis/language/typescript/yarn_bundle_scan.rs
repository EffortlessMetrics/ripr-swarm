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
pub(crate) const TEST_IMPORT_SCAN_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// Generated Yarn Berry release/plugin bundles are multi-hundred-kilobyte
/// distributions that embed `@yarnpkg/*` identifiers. Handwritten stubs, bridge
/// files, and comment-only markers stay ordinary sources (#21585 review).
pub(crate) const YARN_BUNDLE_CONTENT_SKIP_MIN_BYTES: usize = 250_000;

const YARN_DISTRIBUTION_MARKER: &str = "@yarnpkg/";

/// Generated Yarn Berry bundles embed the scoped package namespace many times
/// (mostly inside minified string literals); a few regex literals are not
/// distribution evidence (#21585 review).
const YARN_DISTRIBUTION_MARKER_MIN_OCCURRENCES: usize = 8;

/// Yarn Berry release distributions embed this runtime shape in minified output.
const YARN_DISTRIBUTION_PROTO_SNIPPET: &str = "Object.prototype";
const YARN_DISTRIBUTION_REQUIRE_SNIPPET: &str = "typeof require";

/// Overlap between head and tail import-scan windows so specifiers split on
/// the byte cap boundary are still visible (#21585 review).
const IMPORT_SCAN_SLICE_OVERLAP_BYTES: usize = 512;

/// Local window around each `.yarn/…` anchor when a test is larger than the
/// capped import-scan prefix (#21585 review).
const YARN_IMPORT_ANCHOR_WINDOW_BYTES: usize = 768;

const YARN_IMPORT_ANCHOR_SCAN_LIMIT: usize = 32;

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
    typescript_handwritten: &[String],
) -> (CappedWorkspaceSources, YarnBundleScanPlan) {
    let yarn_path_candidates = yarn_bundle_path_candidates(workspace_files);
    let workspace_read = super::bounded_read::read_workspace_sources_capped(
        root,
        workspace_files,
        file_read_limit,
        workspace_read_budget,
    );
    let changed_yarn = changed_yarn_paths(changed_paths, &yarn_path_candidates);
    let declared_handwritten_yarn: BTreeSet<String> = typescript_handwritten
        .iter()
        .filter(|path| yarn_path_candidates.contains(path.as_str()))
        .cloned()
        .collect();
    let runner_tests = super::runner_test_include::runner_included_test_files(
        workspace_files,
        &workspace_read.sources,
        super::discovery::is_test_file,
    );
    let eligible_yarn = yarn_bundle_content_skip_eligible(
        &yarn_path_candidates,
        &workspace_read.sources,
        &changed_yarn,
        &declared_handwritten_yarn,
        &runner_tests,
    );
    if eligible_yarn.is_empty() {
        return (
            workspace_read,
            YarnBundleScanPlan {
                skipped_count: 0,
                skipped_paths: BTreeSet::new(),
            },
        );
    }
    let is_test_for_import_scan = |path: &Path| {
        super::discovery::is_test_file(path)
            || runner_tests.contains(normalized_path(path).as_str())
    };
    let alias_map = load_alias_map_with_read_error(root).0;
    let imported_yarn = yarn_paths_referenced_by_sources(
        root,
        workspace_files,
        &workspace_read.sources,
        &yarn_path_candidates,
        &eligible_yarn,
        is_test_for_import_scan,
        alias_map.as_ref(),
    );
    let required_yarn: BTreeSet<String> = changed_yarn
        .iter()
        .chain(imported_yarn.iter())
        .chain(declared_handwritten_yarn.iter())
        .cloned()
        .collect();
    let tests_unread = workspace_files
        .iter()
        .any(|file| is_test_for_import_scan(file) && !workspace_read.sources.contains_key(file));
    let skipped_paths: BTreeSet<String> = if tests_unread {
        // A test we could not read may still import a bundle; skipping content
        // would be fail-closed on the import graph (#21585 review).
        BTreeSet::new()
    } else {
        eligible_yarn
            .iter()
            .filter(|path| !required_yarn.contains(path.as_str()))
            .filter(|path| !super::discovery::is_test_file(Path::new(path.as_str())))
            .filter(|path| !runner_tests.contains(path.as_str()))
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

fn yarn_bundle_path_candidates(workspace_files: &[PathBuf]) -> BTreeSet<String> {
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

fn yarn_bundle_content_skip_eligible(
    yarn_path_candidates: &BTreeSet<String>,
    sources: &HashMap<PathBuf, String>,
    changed_yarn: &BTreeSet<String>,
    declared_handwritten_yarn: &BTreeSet<String>,
    runner_test_paths: &BTreeSet<String>,
) -> BTreeSet<String> {
    yarn_path_candidates
        .iter()
        .filter(|path| {
            !changed_yarn.contains(path.as_str())
                && !declared_handwritten_yarn.contains(path.as_str())
                && !runner_test_paths.contains(path.as_str())
                && !super::discovery::is_test_file(Path::new(path.as_str()))
        })
        .filter(|path| {
            sources
                .get(Path::new(path.as_str()))
                .is_some_and(|source| source_eligible_for_yarn_bundle_content_skip(source))
        })
        .cloned()
        .collect()
}

fn source_eligible_for_yarn_bundle_content_skip(source: &str) -> bool {
    if source.len() < YARN_BUNDLE_CONTENT_SKIP_MIN_BYTES {
        return false;
    }
    yarn_distribution_runtime_shape(source)
        && yarn_distribution_marker_occurrences_in_code(source)
            >= YARN_DISTRIBUTION_MARKER_MIN_OCCURRENCES
}

fn yarn_distribution_runtime_shape(source: &str) -> bool {
    source.contains(YARN_DISTRIBUTION_PROTO_SNIPPET)
        && source.contains(YARN_DISTRIBUTION_REQUIRE_SNIPPET)
}

/// Count `@yarnpkg/` in string and template literals; ignore comments and regex literals.
fn yarn_distribution_marker_occurrences_in_code(source: &str) -> usize {
    let mut count = 0usize;
    let mut index = 0usize;
    while index < source.len() {
        index = source.floor_char_boundary(index);
        if source[index..].starts_with("/*") {
            let Some(close) = source[index + 2..].find("*/") else {
                break;
            };
            index = source.floor_char_boundary(index + 2 + close + 2);
            continue;
        }
        if source[index..].starts_with("//") {
            let line_end = source[index..]
                .find('\n')
                .map(|offset| index + offset)
                .unwrap_or(source.len());
            index = source.floor_char_boundary(line_end.saturating_add(1));
            continue;
        }
        let Some(quote) = source[index..]
            .chars()
            .next()
            .filter(|ch| matches!(ch, '"' | '\'' | '`'))
        else {
            if source.as_bytes()[index] == b'/'
                && regex_literal_allowed_before(&source[..index])
                && let Some(end) = end_of_regex_literal(source, index)
            {
                index = end;
                continue;
            }
            index = source.floor_char_boundary(
                index + source[index..].chars().next().map_or(1, char::len_utf8),
            );
            continue;
        };
        if quote == '`' {
            count += count_markers_in_template_literal(source, &mut index);
        } else {
            count += count_markers_in_quoted_literal(source, &mut index, quote);
        }
    }
    count
}

fn count_markers_in_quoted_literal(source: &str, index: &mut usize, quote: char) -> usize {
    *index += quote.len_utf8();
    let body_start = *index;
    while *index < source.len() {
        *index = source.floor_char_boundary(*index);
        if source[*index..].starts_with('\\') {
            let advance = source[*index..]
                .chars()
                .nth(1)
                .map_or(2, |ch| ch.len_utf8() + 1);
            *index = source.floor_char_boundary(*index + advance);
            continue;
        }
        if source[*index..].starts_with(quote) {
            let body_end = *index;
            *index += quote.len_utf8();
            return source[body_start..body_end]
                .matches(YARN_DISTRIBUTION_MARKER)
                .count();
        }
        *index = source.floor_char_boundary(
            *index + source[*index..].chars().next().map_or(1, char::len_utf8),
        );
    }
    0
}

fn count_markers_in_template_literal(source: &str, index: &mut usize) -> usize {
    let mut count = 0usize;
    *index += '`'.len_utf8();
    let mut text_start = *index;
    while *index < source.len() {
        *index = source.floor_char_boundary(*index);
        if source[*index..].starts_with('\\') {
            let advance = source[*index..]
                .chars()
                .nth(1)
                .map_or(2, |ch| ch.len_utf8() + 1);
            *index = source.floor_char_boundary(*index + advance);
            continue;
        }
        if source[*index..].starts_with('`') {
            count += source[text_start..*index]
                .matches(YARN_DISTRIBUTION_MARKER)
                .count();
            *index += '`'.len_utf8();
            break;
        }
        if source[*index..].starts_with("${") {
            count += source[text_start..*index]
                .matches(YARN_DISTRIBUTION_MARKER)
                .count();
            *index += 2;
            skip_template_expression(source, index);
            text_start = *index;
            continue;
        }
        *index = source.floor_char_boundary(
            *index + source[*index..].chars().next().map_or(1, char::len_utf8),
        );
    }
    count
}

fn skip_template_expression(source: &str, index: &mut usize) {
    let mut depth = 1usize;
    while *index < source.len() && depth > 0 {
        *index = source.floor_char_boundary(*index);
        if source[*index..].starts_with("/*") {
            let Some(close) = source[*index + 2..].find("*/") else {
                *index = source.len();
                break;
            };
            *index = source.floor_char_boundary(*index + 2 + close + 2);
            continue;
        }
        if source[*index..].starts_with("//") {
            let line_end = source[*index..]
                .find('\n')
                .map(|offset| *index + offset)
                .unwrap_or(source.len());
            *index = source.floor_char_boundary(line_end.saturating_add(1));
            continue;
        }
        let Some(ch) = source[*index..].chars().next() else {
            break;
        };
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth -= 1;
        }
        *index += ch.len_utf8();
    }
}

fn regex_literal_allowed_before(prefix: &str) -> bool {
    let trimmed = prefix.trim_end();
    if trimmed.is_empty() {
        return true;
    }
    if keyword_ends(trimmed, "return") || keyword_ends(trimmed, "case") {
        return true;
    }
    let Some(last) = trimmed.chars().last() else {
        return true;
    };
    matches!(
        last,
        '(' | '[' | ',' | '=' | ':' | '!' | '&' | '|' | '?' | ';' | '{' | '}' | '\n' | '\r'
    )
}

fn keyword_ends(text: &str, keyword: &str) -> bool {
    text.strip_suffix(keyword).is_some_and(|head| {
        head.is_empty()
            || !head
                .chars()
                .last()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$')
    })
}

fn end_of_regex_literal(source: &str, slash_start: usize) -> Option<usize> {
    let mut index = slash_start + 1;
    while index < source.len() {
        index = source.floor_char_boundary(index);
        if source.as_bytes()[index] == b'\\' {
            index += 1;
            if index < source.len() {
                index += source[index..].chars().next().map_or(0, char::len_utf8);
            }
            continue;
        }
        if source.as_bytes()[index] == b'/' {
            index += 1;
            while index < source.len() {
                index = source.floor_char_boundary(index);
                let ch = source[index..].chars().next()?;
                if ch.is_ascii_alphabetic() {
                    index += ch.len_utf8();
                } else {
                    break;
                }
            }
            return Some(index);
        }
        index += source[index..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

fn collect_yarn_reference_specifiers(source: &str) -> Vec<String> {
    yarn_bundle_test_import_specifiers(source, source.contains('\\') || source.contains(".yarn/"))
}

fn record_yarn_specifiers_as_imported(
    imported: &mut BTreeSet<String>,
    root: &Path,
    importer: &Path,
    specifiers: &[String],
    yarn_paths: &BTreeSet<String>,
    alias_map: Option<&TsAliasMap>,
) {
    for specifier in specifiers {
        if let Some(path) =
            yarn_path_named_by_import(root, importer, specifier, yarn_paths, alias_map)
        {
            imported.insert(path);
        }
    }
}

fn changed_yarn_paths(changed_paths: &[String], yarn_paths: &BTreeSet<String>) -> BTreeSet<String> {
    changed_paths
        .iter()
        .filter(|path| yarn_paths.contains(path.as_str()))
        .cloned()
        .collect()
}

fn yarn_paths_referenced_by_sources(
    root: &Path,
    workspace_files: &[PathBuf],
    sources: &HashMap<PathBuf, String>,
    yarn_paths: &BTreeSet<String>,
    content_skip_eligible: &BTreeSet<String>,
    is_test_for_import_scan: impl Fn(&Path) -> bool,
    alias_map: Option<&TsAliasMap>,
) -> BTreeSet<String> {
    let mut imported = BTreeSet::new();
    for file in workspace_files {
        let normalized = normalized_path(file);
        let Some(source) = sources.get(file) else {
            continue;
        };
        let content_skipped = content_skip_eligible.contains(normalized.as_str());
        if content_skipped {
            record_yarn_specifiers_as_imported(
                &mut imported,
                root,
                file,
                &collect_yarn_reference_specifiers(source),
                yarn_paths,
                alias_map,
            );
            continue;
        }
        let is_test = is_test_for_import_scan(file);
        let mut slices = if is_test {
            import_scan_slices(source, TEST_IMPORT_SCAN_MAX_BYTES)
        } else {
            vec![source.as_str()]
        };
        if is_test {
            slices.extend(yarn_anchor_windows(source));
        }
        let extended_literals = is_test || source.len() <= 64 * 1024;
        let mut specifiers = Vec::new();
        for slice in slices {
            specifiers.extend(yarn_bundle_test_import_specifiers(slice, extended_literals));
        }
        record_yarn_specifiers_as_imported(
            &mut imported,
            root,
            file,
            &specifiers,
            yarn_paths,
            alias_map,
        );
    }
    expand_yarn_paths_via_commonjs_requires(
        root,
        sources,
        yarn_paths,
        content_skip_eligible,
        alias_map,
        imported,
    )
}

fn expand_yarn_paths_via_commonjs_requires(
    root: &Path,
    sources: &HashMap<PathBuf, String>,
    yarn_paths: &BTreeSet<String>,
    _content_skip_eligible: &BTreeSet<String>,
    alias_map: Option<&TsAliasMap>,
    mut imported: BTreeSet<String>,
) -> BTreeSet<String> {
    let mut queue: Vec<String> = yarn_paths
        .iter()
        .filter(|path| is_yarn_committed_package_manager_path(Path::new(path.as_str())))
        .cloned()
        .collect();
    let mut seen_scanned: BTreeSet<String> = BTreeSet::new();
    while let Some(path) = queue.pop() {
        if !seen_scanned.insert(path.clone()) {
            continue;
        }
        let file = PathBuf::from(path.as_str());
        let Some(source) = sources.get(&file) else {
            continue;
        };
        let specifiers = collect_yarn_reference_specifiers(source);
        for specifier in specifiers {
            let Some(resolved) =
                yarn_path_named_by_import(root, &file, &specifier, yarn_paths, alias_map)
            else {
                continue;
            };
            if imported.insert(resolved.clone()) {
                queue.push(resolved);
            }
        }
    }
    imported
}

fn yarn_anchor_windows(source: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for needle in [".yarn/releases/", ".yarn/plugins/", ".yar"] {
        let mut start = 0usize;
        let mut anchors = 0usize;
        while anchors < YARN_IMPORT_ANCHOR_SCAN_LIMIT {
            let Some(rel) = source[start..].find(needle) else {
                break;
            };
            let abs = start + rel;
            let window_start =
                source.floor_char_boundary(abs.saturating_sub(YARN_IMPORT_ANCHOR_WINDOW_BYTES));
            let window_end = (abs + YARN_IMPORT_ANCHOR_WINDOW_BYTES).min(source.len());
            let window_end = if window_end < source.len() {
                source.floor_char_boundary(window_end)
            } else {
                window_end
            };
            if window_end > window_start {
                out.push(&source[window_start..window_end]);
            }
            start = abs.saturating_add(1);
            anchors += 1;
        }
    }
    out
}

pub(crate) fn import_scan_slices(source: &str, max_bytes: u64) -> Vec<&str> {
    if source.len() as u64 <= max_bytes {
        return vec![source];
    }
    let head_limit = match usize::try_from(max_bytes) {
        Ok(limit) => limit.min(source.len()),
        Err(_) => source.len(),
    };
    let head_end = if head_limit >= source.len() {
        source.len()
    } else {
        source.floor_char_boundary(head_limit)
    };
    let tail_limit = head_limit;
    let tail_start = source.len().saturating_sub(tail_limit);
    let tail_start = source.floor_char_boundary(tail_start);
    if tail_start >= head_end {
        let overlap_start = head_end.saturating_sub(IMPORT_SCAN_SLICE_OVERLAP_BYTES.min(head_end));
        let overlap_start = source.floor_char_boundary(overlap_start);
        let tail_from = tail_start.min(overlap_start);
        return vec![&source[..head_end], &source[tail_from..]];
    }
    vec![&source[..head_end], &source[head_end..]]
}

/// Module specifiers a test file may use to name a Yarn bundle, including
/// `import /* … */ "bundle"` forms and helper-call literals `import_specifiers`
/// does not keyword-match.
pub(crate) fn yarn_bundle_test_import_specifiers(
    source: &str,
    allow_extended_quote_scan: bool,
) -> Vec<String> {
    let mut out = import_specifiers(source);
    if !allow_extended_quote_scan || !source.contains(".yarn/") {
        return out;
    }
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
            'u' => match chars.peek().copied() {
                Some('{') => {
                    chars.next();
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
                _ => {
                    let mut hex = String::new();
                    for _ in 0..4 {
                        hex.push(chars.next()?);
                    }
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(code)?);
                }
            },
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
    let specifier = if decoded.starts_with('#') {
        decoded.as_str()
    } else {
        decoded
            .split('?')
            .next()
            .and_then(|path| path.split('#').next())
            .unwrap_or(decoded.as_str())
    };
    if let Some(lexical) = lexical_resolve_specifier(importer, specifier)
        && let Some(path) = yarn_path_for_resolved_module(lexical.as_str(), yarn_paths)
    {
        return Some(path);
    }
    if let Some(module) =
        normalized_relative_import_module(importer, specifier, alias_map, Some(root))
        && let Some(path) = yarn_path_for_resolved_module(module.as_str(), yarn_paths)
    {
        return Some(path);
    }
    if let Some(alias_map) = alias_map
        && specifier.starts_with('#')
        && let Some(resolved) = alias_map.resolve_subpath_import(importer, specifier)
    {
        let module = normalized_path(&resolved);
        return yarn_path_for_resolved_module(module.as_str(), yarn_paths);
    }
    None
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

/// Export facts for one unchanged Yarn bundle: use the process-lifetime cache
/// when present; otherwise derive importer edges from source text without a
/// parse worker (#21585).
pub(crate) fn importer_graph_facts_for_yarn_bundle(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&super::tsconfig::TsAliasMap>,
) -> Result<super::related_tests::ModuleExportFacts, String> {
    use super::extraction_cache;

    if let Some(export_facts) = extraction_cache::complete_owner_export_facts_in_memory(
        relative,
        source,
        workspace_root,
        alias_map,
    ) {
        return Ok(export_facts);
    }
    text_importer_export_facts(relative, source, workspace_root, alias_map)
}

fn text_importer_export_facts(
    relative: &Path,
    source: &str,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> Result<super::related_tests::ModuleExportFacts, String> {
    use super::related_tests::{ModuleExportFacts, normalized_module_path};
    let module = normalized_module_path(relative);
    let mut facts = ModuleExportFacts::default();
    for specifier in import_specifiers(source) {
        let Some(resolved) = normalized_relative_import_module(
            relative,
            &specifier,
            alias_map,
            Some(workspace_root),
        ) else {
            continue;
        };
        facts.commonjs_forwards.push((module.clone(), resolved));
    }
    facts.plain_require_local = first_plain_require_binding(source);
    Ok(facts)
}

fn first_plain_require_binding(source: &str) -> Option<String> {
    let trimmed = source.trim_start();
    let rest = trimmed
        .strip_prefix("const")
        .or_else(|| trimmed.strip_prefix("let"))
        .or_else(|| trimmed.strip_prefix("var"))?;
    let rest = rest.trim_start();
    let (name, rest) = rest.split_once('=')?;
    if !rest.trim_start().starts_with("require") {
        return None;
    }
    let name = name.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
    {
        return None;
    }
    Some(name.to_string())
}

#[cfg(test)]
pub(crate) fn yarn_distribution_marker_occurrences_for_test(source: &str) -> usize {
    yarn_distribution_marker_occurrences_in_code(source)
}

#[cfg(test)]
#[path = "yarn_bundle_scan_tests.rs"]
mod tests;
