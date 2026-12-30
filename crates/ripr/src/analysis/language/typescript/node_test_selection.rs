//! #17986: a `node:test` file the package's `node --test` script never
//! selects does not run, so its assertions cannot notice a change.
//!
//! `discovery::is_test_file` recognizes test files by convention
//! (`*.spec.*`, `tests/`, `__tests__/`). `node --test` has its own, narrower
//! selection: with no positional argument it runs `*.test.*`, `*-test.*`,
//! `*_test.*`, `test-*.*`, `test.*` and every file under a `test` directory;
//! with positional arguments it runs what they name. A file outside that
//! selection is indexed for reach but its tests earn no credit.
//!
//! Bounded and withdraw-on-proof only. Every manifest between the test file
//! and the analysis root that has a `scripts.test` must agree that the file
//! is not selected, and at least one must say so. A manifest gives no opinion
//! (the file keeps its reading) unless:
//!
//! - `scripts.test` is one `node --test ...` command: no shell operator,
//!   substitution, redirection or environment prefix;
//! - its flags are among `--test`, `--test-only`, `--test-name-pattern`,
//!   `--test-skip-pattern`, `--test-reporter`, `--test-concurrency` and
//!   `--experimental-strip-types` (the filter flags only narrow further, so
//!   they cannot make an unselected file run);
//! - each positional is a plain relative path or a glob of `*`, `**` and `?`;
//! - no other script of the manifest passes `--test`.
//!
//! A positional selects a file it matches as a glob, a file it names, and
//! every file under a directory it names (older Node versions walk a
//! directory argument). Only a file that imports or requires `node:test` is
//! withdrawn (the caller checks the parsed imports): a file written for
//! another runner may be run by a command the manifest does not show. A file
//! that another workspace file names in a relative module specifier keeps
//! its reading too, because a selected file that loads it runs its tests.

use super::bounded_read::{config_regular_file_present, read_config_capped};
use super::paths::normalized_path;
use crate::analysis::path_glob::{path_glob_matches, segment_glob_matches};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The condition text a test of an unselected file is indexed under.
pub(crate) const NOT_SELECTED: &str =
    "the package's `node --test` script does not select this file";

/// What one manifest says about one test file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opinion {
    Selected,
    NotSelected,
    Unknown,
}

/// What a manifest's `scripts.test` selects, read once per manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Selection {
    /// The manifest has no `scripts.test`, or cannot be read as JSON.
    NoScript,
    /// A test script this pass does not read.
    Unreadable,
    /// `node --test` with no positional: Node's default patterns.
    Default,
    /// `node --test <positionals>`.
    Positionals(Vec<String>),
}

/// Per-analysis reader: one manifest read per directory.
#[derive(Default)]
pub(crate) struct NodeTestSelection {
    manifests: HashMap<PathBuf, Selection>,
}

impl NodeTestSelection {
    /// The withdrawal condition for the tests of `relative` (workspace-relative
    /// test file with text `source`), when every test script above it that
    /// can be read leaves the file out.
    pub(crate) fn unselected(
        &mut self,
        root: &Path,
        relative: &Path,
        sources: &HashMap<PathBuf, String>,
    ) -> Option<&'static str> {
        let normalized = normalized_path(relative);
        let mut directory = super::setup_file_mocks::parent_dir(&normalized).to_string();
        let mut withdrawn = false;
        loop {
            let selection = self
                .manifests
                .entry(root.join(&directory))
                .or_insert_with_key(|dir| read_selection(root, dir));
            let in_package = if directory.is_empty() {
                normalized.as_str()
            } else {
                normalized.get(directory.len() + 1..).unwrap_or_default()
            };
            match opinion(selection, in_package) {
                Some(Opinion::NotSelected) => withdrawn = true,
                Some(Opinion::Selected | Opinion::Unknown) => return None,
                None => {}
            }
            if directory.is_empty() {
                break;
            }
            directory = super::setup_file_mocks::parent_dir(&directory).to_string();
        }
        // A selected file can load this one, and its tests then run in that
        // process.
        (withdrawn && !loaded_by_another_file(&normalized, sources)).then_some(NOT_SELECTED)
    }
}

/// The limitation text for a test withdrawn by this pass.
pub(crate) fn why_not_actionable(file: &Path, condition: &str) -> Option<String> {
    condition.contains(NOT_SELECTED).then(|| {
        format!(
            "the recognized test file `{}` is outside what the package's `node --test` script runs, so its tests do not run; they are indexed for reach but their assertions earn no credit",
            normalized_path(file),
        )
    })
}

/// Whether another workspace file names `normalized` in a relative module
/// specifier (`require('../lib/calc.spec.js')`, `import "./calc.spec"`).
/// Any quoted relative path that resolves to the file counts, with or
/// without its extension, so a load this pass cannot rule out keeps the
/// file's reading.
pub(super) fn loaded_by_another_file(normalized: &str, sources: &HashMap<PathBuf, String>) -> bool {
    let file_name = normalized.rsplit('/').next().unwrap_or(normalized);
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    let without_extension = normalized
        .rsplit_once('.')
        .map_or(normalized, |(path, _)| path);
    sources.iter().any(|(file, source)| {
        let other = normalized_path(file);
        if other == normalized || !source.contains(stem) {
            return false;
        }
        let directory = super::setup_file_mocks::parent_dir(&other);
        quoted_relative_paths(source).any(|specifier| {
            super::setup_file_mocks::join_normalized(directory, specifier).is_some_and(|resolved| {
                resolved == normalized
                    || resolved == without_extension
                    || resolved
                        .rsplit_once('.')
                        .is_some_and(|(path, _)| path == without_extension)
            })
        })
    })
}

/// Quoted strings of one line that start with `./` or `../`.
fn quoted_relative_paths(source: &str) -> impl Iterator<Item = &str> {
    source.lines().flat_map(|line| {
        let mut found = Vec::new();
        let mut rest = line;
        while let Some(open) = rest.find(['\'', '"', '`']) {
            let quote = rest[open..].chars().next().unwrap_or('"');
            let after = &rest[open + 1..];
            let Some(close) = after.find(quote) else {
                break;
            };
            let text = &after[..close];
            if text.starts_with("./") || text.starts_with("../") {
                found.push(text);
            }
            rest = &after[close + 1..];
        }
        found
    })
}

fn opinion(selection: &Selection, in_package: &str) -> Option<Opinion> {
    match selection {
        Selection::NoScript => None,
        Selection::Unreadable => Some(Opinion::Unknown),
        Selection::Default => Some(if default_selects(in_package) {
            Opinion::Selected
        } else {
            Opinion::NotSelected
        }),
        Selection::Positionals(positionals) => Some(
            if positionals
                .iter()
                .any(|positional| positional_selects(positional, in_package))
            {
                Opinion::Selected
            } else {
                Opinion::NotSelected
            },
        ),
    }
}

/// Node passes this path to the test subprocess without a leading
/// `./`. A leading hyphen then introduces an option, even if the parent
/// command selected the file explicitly (#21728).
pub(super) fn runnable_path(relative: &str) -> bool {
    !relative.starts_with('-')
}

/// Node's default `--test` patterns, for any JavaScript or TypeScript
/// extension (TypeScript files join them when type stripping is on).
pub(super) fn default_selects(in_package: &str) -> bool {
    let mut segments: Vec<&str> = in_package.split('/').collect();
    let Some(file_name) = segments.pop() else {
        return false;
    };
    if segments.contains(&"node_modules") {
        return false;
    }
    let Some((stem, extension)) = file_name.rsplit_once('.') else {
        return false;
    };
    if !matches!(extension, "js" | "mjs" | "cjs" | "ts" | "mts" | "cts") {
        return false;
    }
    segments.contains(&"test")
        || stem == "test"
        || stem.starts_with("test-")
        || stem.ends_with(".test")
        || stem.ends_with("-test")
        || stem.ends_with("_test")
}

fn positional_selects(positional: &str, in_package: &str) -> bool {
    let positional = positional.trim_end_matches('/');
    path_glob_matches(positional, in_package) || directory_prefix_matches(positional, in_package)
}

/// Whether `positional` names (as a path or a glob) a directory above the
/// file.
fn directory_prefix_matches(positional: &str, in_package: &str) -> bool {
    let pattern: Vec<&str> = positional
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    let path: Vec<&str> = in_package.split('/').collect();
    if pattern.contains(&"**") {
        // `**` may stand for any depth, so the prefix test is the glob with
        // the rest of the path left open.
        return path_glob_matches(&format!("{positional}/**"), in_package);
    }
    pattern.len() < path.len()
        && pattern
            .iter()
            .zip(&path)
            .all(|(pattern, segment)| segment_glob_matches(pattern, segment))
}

fn read_selection(workspace_root: &Path, directory: &Path) -> Selection {
    let manifest = directory.join("package.json");
    let Ok(text) = read_config_capped(workspace_root, &manifest) else {
        // No manifest here (the common case for a source directory), or one
        // that cannot be read: nothing to weigh.
        return if config_regular_file_present(workspace_root, &manifest) {
            Selection::Unreadable
        } else {
            Selection::NoScript
        };
    };
    selection_of_manifest(&text)
}

/// Whether a readable `node --test` `scripts.test` selects `in_package`
/// (path relative to the package root). `None` when the script is not one
/// plain `node --test` command this pass can read.
pub(crate) fn readable_node_test_script_selects(in_package: &str, script: &str) -> Option<bool> {
    match selection_of_script(script) {
        Selection::Default => Some(default_selects(in_package)),
        Selection::Positionals(positionals) => Some(
            positionals
                .iter()
                .any(|positional| positional_selects(positional, in_package)),
        ),
        Selection::NoScript | Selection::Unreadable => None,
    }
}

fn selection_of_manifest(text: &str) -> Selection {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Selection::Unreadable;
    };
    let Some(scripts) = value.get("scripts").and_then(serde_json::Value::as_object) else {
        return Selection::NoScript;
    };
    let Some(test) = scripts.get("test") else {
        return Selection::NoScript;
    };
    let Some(test) = test.as_str() else {
        return Selection::Unreadable;
    };
    // Another script that passes `--test` may run the files this one leaves
    // out.
    let other_runs_tests = scripts.iter().any(|(name, command)| {
        name != "test"
            && command
                .as_str()
                .is_none_or(|command| command.contains("--test"))
    });
    if other_runs_tests {
        return Selection::Unreadable;
    }
    selection_of_script(test)
}

fn selection_of_script(script: &str) -> Selection {
    let Some(tokens) = shell_words(script) else {
        return Selection::Unreadable;
    };
    let mut tokens = tokens.into_iter();
    if tokens.next().as_deref() != Some("node") {
        return Selection::Unreadable;
    }
    let mut runs_tests = false;
    let mut positionals = Vec::new();
    let mut expects_value = false;
    for token in tokens {
        if expects_value {
            expects_value = false;
            continue;
        }
        if let Some(flag) = token.strip_prefix("--") {
            let (name, has_value) = match flag.split_once('=') {
                Some((name, _)) => (name, true),
                None => (flag, false),
            };
            match name {
                "test" if !has_value => runs_tests = true,
                "test-only" | "experimental-strip-types" if !has_value => {}
                "test-name-pattern" | "test-skip-pattern" | "test-reporter"
                | "test-concurrency" => expects_value = !has_value,
                _ => return Selection::Unreadable,
            }
            continue;
        }
        if token.starts_with('-') || !positional_is_plain(&token) {
            return Selection::Unreadable;
        }
        positionals.push(token.strip_prefix("./").unwrap_or(&token).to_string());
    }
    if !runs_tests || expects_value {
        return Selection::Unreadable;
    }
    if positionals.is_empty() {
        Selection::Default
    } else {
        Selection::Positionals(positionals)
    }
}

/// A relative path or a glob in the dialect `path_glob_matches` reads.
fn positional_is_plain(token: &str) -> bool {
    !token.is_empty()
        && !token.starts_with('/')
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '/' | '-' | '_' | '*' | '?'))
        && token.split('/').all(|segment| segment != "..")
        && token
            .split('/')
            .all(|segment| segment == "**" || !segment.contains("**"))
}

/// The words of a one-command script. `None` for anything a shell would do
/// more with than split: an operator, a substitution, a redirection, an
/// escape, an assignment prefix or an unclosed quote.
fn shell_words(script: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    for c in script.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some('"') if matches!(c, '$' | '`' | '\\') => return None,
            Some(_) => current.push(c),
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    in_word = true;
                }
                ' ' | '\t' => {
                    if in_word {
                        words.push(std::mem::take(&mut current));
                        in_word = false;
                    }
                }
                '&' | '|' | ';' | '<' | '>' | '$' | '`' | '\\' | '(' | ')' | '{' | '}' | '['
                | ']' | '!' | '#' | '~' | '\n' | '\r' => return None,
                _ => {
                    current.push(c);
                    in_word = true;
                }
            },
        }
    }
    if quote.is_some() {
        return None;
    }
    if in_word {
        words.push(current);
    }
    // `NAME=value node --test` sets an environment variable first.
    if words.first().is_some_and(|word| word.contains('=')) {
        return None;
    }
    Some(words)
}

#[cfg(test)]
mod tests;
