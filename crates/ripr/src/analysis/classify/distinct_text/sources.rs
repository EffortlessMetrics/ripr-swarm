//! Where else in the workspace a text could come from.

use super::{fixed_runs, line_at, words};
use crate::analysis::diff::ChangedFile;
use crate::analysis::extract::string_literal_spans;
use crate::analysis::rust_index::RustIndex;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// How many entries of the workspace, and how many bytes of one file, the
/// search for data files reads.
const DATA_ENTRIES: usize = 50_000;
const DATA_BYTES: u64 = 2_000_000;

/// The kinds of file a program reads or builds texts from. Recorded output of
/// a test (`.snap`, `.stderr`) is none: a program does not print it.
const DATA_KINDS: [&str; 27] = [
    "askama",
    "cfg",
    "conf",
    "csv",
    "ftl",
    "graphql",
    "hbs",
    "html",
    "ini",
    "j2",
    "jinja",
    "json",
    "jsonl",
    "lalrpop",
    "mo",
    "pest",
    "po",
    "properties",
    "proto",
    "sql",
    "tera",
    "tmpl",
    "toml",
    "txt",
    "xml",
    "yaml",
    "yml",
];

/// Folders that hold builds, prose or fetched packages.
const NO_DATA_FOLDERS: [&str; 4] = ["target", "node_modules", "doc", "docs"];

/// How far above a test its attributes are read.
const ATTRIBUTE_LINES: usize = 8;

/// The texts of one run, read once and shared by its probes.
#[derive(Debug, Default)]
pub(in crate::analysis) struct WorkspaceTexts {
    /// Every line the whole diff removes.
    removed: Vec<String>,
    pieces: OnceLock<Vec<Piece>>,
    data_files: OnceLock<Option<Vec<PathBuf>>>,
}

/// A run of two or more words in a string outside the test functions.
#[derive(Debug)]
struct Piece {
    file: PathBuf,
    /// The line the string starts on.
    line: usize,
    text: String,
}

impl WorkspaceTexts {
    /// `files` is the whole diff.
    pub(in crate::analysis) fn from_changed_files<'a>(
        files: impl IntoIterator<Item = &'a ChangedFile>,
    ) -> Self {
        Self {
            removed: files
                .into_iter()
                .flat_map(|file| &file.removed_lines)
                .map(|line| line.text.clone())
                .collect(),
            ..Self::default()
        }
    }

    /// Whether, besides the string on `line` of `file`, nothing in the Rust
    /// files or the removed lines holds `text` or a part a template completes.
    pub(super) fn stands_alone(
        &self,
        text: &str,
        file: &Path,
        line: usize,
        index: &RustIndex,
    ) -> bool {
        let plain = letters(text);
        if self
            .removed
            .iter()
            .any(|removed| letters(removed).contains(&plain))
        {
            return false;
        }
        let mut stands = 0;
        for (path, facts) in index.files().iter() {
            if facts.used_lexical_fallback {
                return false;
            }
            for (at, _) in facts.source.match_indices(text) {
                let at = line_at(&facts.source, at);
                if in_test_function(&facts, at) {
                    continue;
                }
                stands += 1;
                if stands > 1 || path.as_path() != file {
                    return false;
                }
            }
        }
        stands == 1
            && !self
                .pieces
                .get_or_init(|| pieces(index))
                .iter()
                .filter(|piece| piece.line != line || piece.file != file)
                .any(|piece| completes(&piece.text, text))
    }

    /// Whether a file that is not Rust holds the text: a template, a message
    /// catalog or a fixture can print it without the changed line. A folder
    /// too large to search counts as one that holds it.
    pub(super) fn stands_in_data_file(&self, text: &str, root: &Path) -> bool {
        self.data_files
            .get_or_init(|| data_files(root))
            .as_ref()
            .is_none_or(|files| {
                files.iter().any(|file| {
                    std::fs::read(file)
                        .map_or(true, |bytes| String::from_utf8_lossy(&bytes).contains(text))
                })
            })
    }
}

/// Whether `line` belongs to a test function or to the attributes above one.
fn in_test_function(facts: &crate::analysis::facts::FileFactsView<'_>, line: usize) -> bool {
    let above = |start: usize| {
        line > 0
            && line < start
            && start - line <= ATTRIBUTE_LINES
            && facts
                .source
                .lines()
                .skip(line - 1)
                .take(start - line)
                .all(|text| text.trim_start().starts_with("#["))
    };
    facts
        .tests
        .iter()
        .any(|test| (test.start_line..=test.end_line).contains(&line) || above(test.start_line))
}

/// Whether `piece` is part of `text`, on whole words.
pub(super) fn completes(piece: &str, text: &str) -> bool {
    text.match_indices(piece).any(|(at, _)| {
        let is_word = |character: char| character.is_alphanumeric();
        let (first, last) = (piece.chars().next(), piece.chars().next_back());
        !(first.is_some_and(is_word) && text[..at].chars().next_back().is_some_and(is_word))
            && !(last.is_some_and(is_word)
                && text[at + piece.len()..].chars().next().is_some_and(is_word))
    })
}

fn pieces(index: &RustIndex) -> Vec<Piece> {
    let mut known = HashSet::new();
    let mut found = Vec::new();
    for (path, facts) in index.files().iter() {
        for (open, close, _) in string_literal_spans(&facts.source) {
            let content = &facts.source[open + 1..close];
            let runs: Vec<&str> = fixed_runs(content)
                .into_iter()
                .filter(|run| words(run).nth(1).is_some())
                .collect();
            if runs.is_empty() {
                continue;
            }
            let line = line_at(&facts.source, open);
            if in_test_function(&facts, line) {
                continue;
            }
            for run in runs {
                if known.insert((path.clone(), line, run.to_string())) {
                    found.push(Piece {
                        file: path.clone(),
                        line,
                        text: run.to_string(),
                    });
                }
            }
        }
    }
    found
}

/// The data files of the workspace, or `None` when it holds too many entries,
/// a file too large to search, or a folder that cannot be read.
fn data_files(root: &Path) -> Option<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut open = vec![root.to_path_buf()];
    let mut left = DATA_ENTRIES;
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(&folder).ok()? {
            let entry = entry.ok()?;
            let kind = entry.file_type().ok()?;
            left = left.checked_sub(1)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if !name.starts_with('.') && !NO_DATA_FOLDERS.contains(&name.as_ref()) {
                    open.push(entry.path());
                }
                continue;
            }
            let path = entry.path();
            let is_data = path.extension().is_some_and(|end| {
                DATA_KINDS.contains(&end.to_string_lossy().to_ascii_lowercase().as_str())
            });
            if is_data {
                if entry.metadata().ok()?.len() > DATA_BYTES {
                    return None;
                }
                found.push(path);
            }
        }
    }
    Some(found)
}

/// The letters and digits of `text`, so a change of spacing, quotes or line
/// ends does not hide an old copy.
fn letters(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}
