//! Workspace-wide summary of which files another file may load (#21990).
//!
//! Vitest and `node --test` selection withdraw credit from test files their
//! runner config leaves out, unless another workspace file loads them.
//! Building that relation once per analysis avoids scanning every source
//! file for every left-out globals file.

use super::computed_module_loads::{computed_load_line, lists_files};
use super::paths::normalized_path;
use super::setup_file_mocks::{join_normalized, module_file_candidates, parent_dir};
use crate::analysis::path_glob::path_glob_matches;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

const IMPORT_META_GLOB: &str = "import.meta.glob";

/// Normalized workspace-relative paths another file may load.
#[derive(Clone, Debug, Default)]
pub(crate) struct WorkspaceTestLoads {
    loaded: HashSet<String>,
}

impl WorkspaceTestLoads {
    pub(crate) fn build(sources: &HashMap<PathBuf, String>) -> Self {
        let mut normalized_paths = Vec::with_capacity(sources.len());
        let mut stem_index: HashMap<String, Vec<String>> = HashMap::new();
        for file in sources.keys() {
            let normalized = normalized_path(file);
            if normalized.is_empty() {
                continue;
            }
            if let Some(file_name) = normalized
                .rsplit('/')
                .next()
                .filter(|part| !part.is_empty())
            {
                let stem = basename_stem(file_name).to_string();
                stem_index.entry(stem).or_default().push(normalized.clone());
            }
            normalized_paths.push(normalized);
        }

        let mut loaded = HashSet::new();
        for (file, source) in sources {
            let from = normalized_path(file);
            if from.is_empty() {
                continue;
            }
            let directory = parent_dir(&from);
            for pattern in import_meta_glob_patterns(source) {
                let Some(pattern_path) = join_normalized(directory, &pattern) else {
                    continue;
                };
                for target in &normalized_paths {
                    if target != &from && path_glob_matches(&pattern_path, target) {
                        loaded.insert(target.clone());
                    }
                }
            }
            let computed_import = computed_load_line(source).is_some();
            for specifier in quoted_module_specifiers(source) {
                for candidate in resolve_specifier(directory, &specifier) {
                    if candidate != from {
                        loaded.insert(candidate);
                    }
                }
                if !specifier.starts_with("./") && !specifier.starts_with("../") {
                    credit_alias_tail(&specifier, &from, &stem_index, &mut loaded);
                }
            }
            if computed_import && lists_files(source) {
                for target in &normalized_paths {
                    if target != &from && under_directory(directory, target) {
                        loaded.insert(target.clone());
                    }
                }
            }
            if vitest_or_vite_config_file(&from) {
                let config_dir = directory;
                for path in config_setup_file_literals(source) {
                    for candidate in resolve_specifier(config_dir, &path) {
                        loaded.insert(candidate);
                    }
                    credit_alias_tail(&path, &from, &stem_index, &mut loaded);
                }
            }
        }
        Self { loaded }
    }

    pub(crate) fn loads(&self, normalized: &str) -> bool {
        self.loaded.contains(normalized)
    }
}

fn credit_alias_tail(
    specifier: &str,
    from: &str,
    stem_index: &HashMap<String, Vec<String>>,
    loaded: &mut HashSet<String>,
) {
    if !alias_like_specifier(specifier) {
        return;
    }
    let Some(spec_tail) = specifier.rsplit('/').next().filter(|part| !part.is_empty()) else {
        return;
    };
    let stem = basename_stem(spec_tail).to_string();
    let Some(candidates) = stem_index.get(&stem) else {
        return;
    };
    for target in candidates {
        if target != from && specifier_names_target(specifier, target) {
            loaded.insert(target.clone());
        }
    }
}

/// Path-like or alias-shaped specifiers; bare package names (`"vitest"`) are
/// excluded so they cannot match an unrelated workspace file with the same stem.
fn alias_like_specifier(specifier: &str) -> bool {
    specifier.starts_with('@')
        || specifier.starts_with('~')
        || specifier.starts_with('#')
        || specifier.starts_with('/')
        || specifier.contains('/')
}

fn specifier_names_target(specifier: &str, target: &str) -> bool {
    let Some(spec_tail) = specifier.rsplit('/').next().filter(|part| !part.is_empty()) else {
        return false;
    };
    let Some(file_name) = target.rsplit('/').next().filter(|part| !part.is_empty()) else {
        return false;
    };
    basename_stem(spec_tail) == basename_stem(file_name) || spec_tail == file_name
}

fn basename_stem(name: &str) -> &str {
    for suffix in [".tsx", ".mts", ".cts", ".ts", ".jsx", ".mjs", ".cjs", ".js"] {
        if let Some(stem) = name.strip_suffix(suffix) {
            return stem;
        }
    }
    name
}

fn under_directory(directory: &str, file: &str) -> bool {
    directory.is_empty()
        || file
            .strip_prefix(directory)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn vitest_or_vite_config_file(path: &str) -> bool {
    let Some(name) = path.rsplit('/').next() else {
        return false;
    };
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(extension, "ts" | "mts" | "cts" | "js" | "mjs" | "cjs")
        && matches!(stem, "vitest.config" | "vite.config")
}

fn resolve_specifier(directory: &str, specifier: &str) -> Vec<String> {
    let text = specifier.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let joined = if text.starts_with("./") || text.starts_with("../") {
        join_normalized(directory, text)
    } else if text.starts_with('/') {
        None
    } else if text.contains('/') {
        join_normalized(directory, text).or_else(|| Some(text.trim_start_matches("./").to_string()))
    } else {
        join_normalized(directory, &format!("./{text}"))
    };
    let Some(mut base) = joined else {
        return Vec::new();
    };
    base = base.trim_end_matches('/').to_string();
    module_file_candidates(&base)
}

fn import_meta_glob_patterns(source: &str) -> Vec<String> {
    let mut patterns = Vec::new();
    let bytes = source.as_bytes();
    let needle = IMPORT_META_GLOB.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(next) = skip_comment(bytes, index) {
            index = next;
            continue;
        }
        if bytes.get(index) == Some(&b'/') && bytes.get(index + 1) == Some(&b'/') {
            index = bytes[index..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(bytes.len(), |at| index + at);
            continue;
        }
        if bytes
            .get(index..)
            .is_some_and(|rest| rest.starts_with(needle))
        {
            let after = &source[index + needle.len()..];
            let rest = skip_trivia(after);
            if let Some(rest) = rest.strip_prefix('(')
                && let Some(literal) = read_quoted_literal(skip_trivia(rest))
            {
                patterns.push(literal);
            }
            index += needle.len();
            continue;
        }
        index += 1;
    }
    patterns
}

fn config_setup_file_literals(source: &str) -> Vec<String> {
    let mut literals = Vec::new();
    for key in ["setupFiles", "setupFilesAfterEnv"] {
        for (at, _) in source.match_indices(key) {
            let after = skip_trivia(&source[at + key.len()..]);
            let Some(after) = after.strip_prefix(':') else {
                continue;
            };
            let after = skip_trivia(after);
            literals.extend(collect_array_literals(after));
        }
    }
    literals
}

fn collect_array_literals(mut text: &str) -> Vec<String> {
    text = skip_trivia(text);
    let Some(inner) = text.strip_prefix('[') else {
        return Vec::new();
    };
    let mut literals = Vec::new();
    let mut rest = inner;
    loop {
        rest = skip_trivia(rest);
        if rest.starts_with(']') {
            break;
        }
        if let Some(literal) = read_quoted_literal(rest) {
            push_unique(&mut literals, literal);
            rest = advance_past_quoted(rest);
        } else {
            break;
        }
        rest = skip_trivia(rest);
        if rest.starts_with(',') {
            rest = &rest[1..];
        }
    }
    literals
}

fn advance_past_quoted(text: &str) -> &str {
    let Some(quote) = text
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | '`'))
    else {
        return text;
    };
    let body = &text[quote.len_utf8()..];
    let Some(end) = body.find(quote) else {
        return text;
    };
    &body[end + quote.len_utf8()..]
}

/// Module specifiers taken from quotes that sit in import/require/load
/// positions, skipping comments so an apostrophe in a comment does not start
/// a string.
fn quoted_module_specifiers(source: &str) -> Vec<String> {
    let mut specifiers = Vec::new();
    let bytes = source.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(next) = skip_comment(bytes, index) {
            index = next;
            continue;
        }
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
            index = bytes[index..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(bytes.len(), |at| index + at);
            continue;
        }
        if matches!(bytes[index], b'\'' | b'"' | b'`') {
            let quote = bytes[index] as char;
            if let Some((literal, next)) = parse_quoted(bytes, index, quote) {
                if looks_like_module_specifier(source, index, &literal) {
                    push_unique(&mut specifiers, literal);
                }
                index = next;
                continue;
            }
        }
        index += 1;
    }
    specifiers
}

fn looks_like_module_specifier(source: &str, quote_start: usize, literal: &str) -> bool {
    if literal.is_empty() || literal.contains(char::is_whitespace) || literal.contains("${") {
        return false;
    }
    let before = source[..quote_start].trim_end();
    let before = before.strip_suffix('(').map_or(before, str::trim_end);
    if ["from", "import", "require", "require.resolve"]
        .iter()
        .any(|keyword| before.ends_with(keyword))
    {
        return true;
    }
    literal.starts_with("./")
        || literal.starts_with("../")
        || literal.starts_with('@')
        || literal.starts_with('/')
}

fn push_unique(out: &mut Vec<String>, value: String) {
    if !out.iter().any(|seen| seen == &value) {
        out.push(value);
    }
}

fn parse_quoted(bytes: &[u8], start: usize, quote: char) -> Option<(String, usize)> {
    let mut index = start + quote.len_utf8();
    let mut literal = String::new();
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index += 1;
            if index < bytes.len() {
                literal.push(bytes[index] as char);
                index += 1;
            }
            continue;
        }
        if bytes[index] as char == quote {
            return Some((literal, index + quote.len_utf8()));
        }
        if bytes[index] == b'\n' {
            return None;
        }
        literal.push(bytes[index] as char);
        index += 1;
    }
    None
}

fn skip_comment(bytes: &[u8], index: usize) -> Option<usize> {
    if bytes.get(index) != Some(&b'/') {
        return None;
    }
    match bytes.get(index + 1) {
        Some(b'*') => {
            let rest = bytes.get(index + 2..)?;
            let end = rest.windows(2).position(|window| window == b"*/")?;
            Some(index + 2 + end + 2)
        }
        _ => None,
    }
}

fn read_quoted_literal(text: &str) -> Option<String> {
    let quote = text
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let body = &text[quote.len_utf8()..];
    let end = body.find(quote)?;
    let literal = &body[..end];
    if literal.contains("${") {
        return None;
    }
    Some(literal.to_string())
}

fn skip_trivia(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        if let Some(inner) = text.strip_prefix("/*") {
            let Some(end) = inner.find("*/") else {
                return "";
            };
            text = &inner[end + 2..];
        } else if let Some(inner) = text.strip_prefix("//") {
            text = inner.split_once('\n').map_or("", |(_, after)| after);
        } else {
            return text;
        }
    }
}

#[cfg(test)]
#[path = "workspace_test_loads_tests.rs"]
mod tests;
