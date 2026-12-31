//! The `addopts` words that decide collection.
//!
//! pytest puts `addopts` in front of the command line, so a path among them
//! (`addopts = "--strict-markers --maxfail 1 tests/"`) replaces `testpaths`
//! as the place collection starts (#20399). Reading it means telling a path
//! from an option's value, which only the option's own definition settles:
//! `--cov svc` names what to measure, not what to collect. A word is a
//! collection root when it starts the list, or follows a word that is known
//! to take no more of it: a listed flag, an option with its value written
//! inline, or a value that a listed option already took. A path-like word
//! after any other option leaves the section unevaluated, and so does a bare
//! word there that names a file or directory (`--reuse-db tests`).

use super::selection::Expression;
use super::{IniRules, UNEVALUATED_CONFIG, normalize_entry, selection_option};
use std::path::Path;

/// The control for a test file outside every path `addopts` names.
const ADDOPTS_PATH: &str = "pytest.collection(addopts path)";
/// The control for a test that `--deselect` in `addopts` names.
const DESELECTED: &str = "pytest.collection(--deselect)";

#[derive(Clone, Copy, PartialEq, Eq)]
enum IgnoreKind {
    Path,
    Glob,
}

/// Options of pytest and common plugins that take a value, so the next word
/// is never a positional collection argument.
const VALUE_OPTIONS: &[&str] = &[
    "--junitxml",
    "--junit-xml",
    "--html",
    "--log-file",
    "--basetemp",
    "--report-log",
    "--resultlog",
    "--cov",
    "--cov-report",
    "--cov-config",
    "--cov-context",
    "--cov-fail-under",
    "--alluredir",
    "--cache-dir",
    "--json-report-file",
    "--maxfail",
    "--durations",
    "--durations-min",
    "--tb",
    "--color",
    "--capture",
    "--show-capture",
    "--verbosity",
    "--import-mode",
    "--log-level",
    "--log-cli-level",
    "--log-file-level",
    "--numprocesses",
    "--dist",
    "--asyncio-mode",
    "--timeout",
];

/// Options of pytest and pytest-cov that take no value, so the next word is
/// not theirs.
const FLAG_OPTIONS: &[&str] = &[
    "--strict-markers",
    "--strict-config",
    "--strict",
    "--no-header",
    "--no-summary",
    "--showlocals",
    "--no-showlocals",
    "--noconftest",
    "--pdb",
    "--setup-show",
    "--trace-config",
    "--exitfirst",
    "--verbose",
    "--quiet",
    "--disable-warnings",
    "--disable-pytest-warnings",
    "--doctest-modules",
    "--doctest-continue-on-failure",
    "--runxfail",
    "--full-trace",
    "--cache-clear",
    "--no-cov",
    "--no-cov-on-fail",
    "--cov-branch",
    "--cov-append",
];

/// Options after which a run executes no test (`--collect-only`, `--help`), or
/// reads a positional word as a package name instead of a path (`--pyargs`).
const UNREAD_FLAGS: &[&str] = &[
    "--co",
    "--collect-only",
    "--collectonly",
    "--pyargs",
    "--setup-only",
    "--setup-plan",
    "--help",
    "--markers",
    "--fixtures",
    "--funcargs",
    "--fixtures-per-test",
];

/// One-letter options that take no value and may share a dash (`-xvs`).
const SHORT_FLAGS: &[char] = &['q', 'v', 'x', 's', 'l'];
/// Other one-letter options than `-k` and `-m` whose value is the rest of the word or the next word.
const SHORT_VALUES: &[char] = &['r', 'p', 'W', 'n'];

/// `--ignore` and `--ignore-glob`, including argparse's unambiguous prefixes.
fn ignore_kind(name: &str) -> Option<IgnoreKind> {
    if name == "--ignore" || (name.len() >= 4 && "--ignore".starts_with(name)) {
        Some(IgnoreKind::Path)
    } else if name == "--ignore-glob" || (name.len() > 8 && "--ignore-glob".starts_with(name)) {
        Some(IgnoreKind::Glob)
    } else {
        None
    }
}

/// What a `-x` style word does with the word after it.
enum ShortWord {
    /// It takes nothing more: a flag, or an option with its value inline.
    Complete,
    /// The next word is the value of its option.
    TakesNext,
    /// It holds a letter this pass does not know.
    Unknown,
}

fn short_word(word: &str) -> ShortWord {
    let letters = word.trim_start_matches('-');
    for (index, letter) in letters.char_indices() {
        if SHORT_VALUES.contains(&letter) {
            return if index + letter.len_utf8() == letters.len() {
                ShortWord::TakesNext
            } else {
                ShortWord::Complete
            };
        }
        if !SHORT_FLAGS.contains(&letter) {
            return ShortWord::Unknown;
        }
    }
    ShortWord::Complete
}

/// Skip the value at `index`. A word with a dash there is the next option.
fn skip_value(words: &[String], index: usize) -> usize {
    index + usize::from(words.get(index).is_some_and(|word| !word.starts_with('-')))
}

impl IniRules {
    pub(super) fn scan_addopts(&mut self, words: &[String]) {
        self.configures_plugins |= words.iter().any(|word| word.starts_with("-p"));
        let mut index = 0;
        // Whether a word without a dash here can only be a positional one.
        let mut settled = true;
        while index < words.len() {
            let word = &words[index];
            index += 1;
            if word.starts_with("-o") || word.starts_with("--override-ini") {
                self.unknown_import_path = true;
            }
            if let Some(long) = word.strip_prefix("--") {
                let (name, inline) = match long.split_once('=') {
                    Some((name, value)) => (format!("--{name}"), Some(value.to_string())),
                    None => (word.clone(), None),
                };
                settled = inline.is_some();
                if name == "--runxfail" {
                    self.runxfail = true;
                }
                if name == "--deselect" {
                    let separate = inline.is_none();
                    let value = inline.or_else(|| words.get(index).cloned());
                    index += usize::from(separate && value.is_some());
                    settled = true;
                    match value {
                        Some(value) if !(separate && value.starts_with('-')) => {
                            self.deselected.push(value);
                        }
                        // pytest stops with a usage error.
                        _ => self.unevaluated = true,
                    }
                } else if let Some(kind) = ignore_kind(&name) {
                    let separate = inline.is_none();
                    let value = inline.or_else(|| {
                        let value = words.get(index).cloned();
                        index += usize::from(value.is_some());
                        value
                    });
                    settled = true;
                    match value {
                        // pytest rejects `--ignore -q` (an option where the
                        // value belongs) before collecting anything.
                        Some(value) if separate && value.starts_with('-') => {
                            self.unevaluated = true;
                        }
                        Some(value) if kind == IgnoreKind::Path => self.ignore.push(value),
                        Some(value) => self.ignore_glob.push(value),
                        None => self.unevaluated = true,
                    }
                } else if inline.is_none() && VALUE_OPTIONS.contains(&name.as_str()) {
                    index = skip_value(words, index);
                    settled = true;
                } else if FLAG_OPTIONS.contains(&name.as_str()) {
                    settled = true;
                } else if UNREAD_FLAGS.contains(&name.as_str()) {
                    self.unevaluated = true;
                    settled = true;
                } else if ["--ov", "--ro", "--confc", "--config"]
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
                {
                    // `--override-ini`, `--rootdir`, `--confcutdir`,
                    // `--config-file` change which rules apply.
                    self.unevaluated = true;
                    // `-c` / `--rootdir` / `--config-file` pick a different
                    // inifile; `--override-ini` and `--confcutdir` do not.
                    self.config_file_override |= ["--ro", "--config"]
                        .iter()
                        .any(|prefix| name.starts_with(prefix));
                }
            } else if let Some((kind, attached)) = selection_option(word) {
                let text = match attached {
                    Some(text) => Some(text.to_string()),
                    None => {
                        let value = words.get(index).cloned();
                        index += usize::from(value.is_some());
                        value
                    }
                };
                settled = true;
                match text {
                    None => self.unevaluated = true,
                    // An empty expression selects everything, as in pytest.
                    Some(text) if text.trim().is_empty() => *self.selection_slot(kind) = None,
                    Some(text) => match Expression::parse(&text) {
                        Some(expression) => *self.selection_slot(kind) = Some(expression),
                        None => self.unevaluated = true,
                    },
                }
            } else if word.starts_with('-') {
                // `-o name=value` and `-c file` rewrite configuration.
                // `-h` prints and stops.
                if word.starts_with("-o") || word.starts_with("-c") || word == "-h" {
                    self.unevaluated = true;
                    self.config_file_override |= word.starts_with("-c");
                }
                settled = match short_word(word) {
                    ShortWord::Complete => true,
                    ShortWord::TakesNext => {
                        index = skip_value(words, index);
                        true
                    }
                    ShortWord::Unknown => false,
                };
            } else if settled {
                self.positional.push(word.clone());
            } else if word.contains('/') || word.ends_with(".py") || word.contains(".py::") {
                // The option before it may take this path as its value, or
                // the path may restrict collection.
                self.unevaluated = true;
            } else {
                // Read as the value of the option before it, unless it names
                // something on disk (`--reuse-db tests`).
                self.doubtful.push(word.clone());
                settled = true;
            }
        }
        self.warnings_filtered |= words
            .iter()
            .any(|word| word.starts_with("-W") || word.starts_with("--pythonwarnings"));
    }

    /// pytest stops with a usage error, and runs nothing, when a path it was
    /// given does not exist. A doubtful word that does exist may be such a
    /// path. `directory` holds the configuration file.
    pub(super) fn require_positional_paths(&mut self, directory: &Path) {
        self.unevaluated |= self
            .positional
            .iter()
            .any(|entry| !directory.join(entry).exists());
        self.unevaluated |= self
            .doubtful
            .iter()
            .any(|word| directory.join(word).exists());
    }

    /// Whether the paths in `addopts` leave out the file whose cumulative
    /// paths are `all`.
    pub(super) fn positional_exclusion(&self, all: &[&str]) -> Option<&'static str> {
        let mut selected = false;
        for entry in &self.positional {
            // An empty word is the directory pytest runs in.
            if matches!(entry.as_str(), "" | "." | "./") {
                selected = true;
                continue;
            }
            // `tests/test_a.py::test_b` runs part of a file.
            let Some(entry) = normalize_entry(entry).filter(|entry| !entry.contains("::")) else {
                return Some(UNEVALUATED_CONFIG);
            };
            selected |= all.contains(&entry.as_str());
        }
        (!selected).then_some(ADDOPTS_PATH)
    }

    /// Whether `--deselect` drops the test `name` of `file`, both as pytest
    /// writes them from its root directory. pytest compares the start of the
    /// whole id, so `test_a.py::test_f` drops `test_f2` too (#23369).
    pub(super) fn deselection(&self, file: &str, name: &str) -> Option<&'static str> {
        let id = format!("{file}::{}", name.replace('.', "::"));
        let row = format!("{id}[");
        if self.deselected.iter().any(|prefix| id.starts_with(prefix)) {
            return Some(DESELECTED);
        }
        // `test_f[2]` drops some rows of the test; which ones is not read.
        self.deselected
            .iter()
            .any(|prefix| prefix.starts_with(&row))
            .then_some(UNEVALUATED_CONFIG)
    }
}
