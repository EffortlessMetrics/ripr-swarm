//! Typed diff-scope guard authority (#4861 / ERR3 under #2688).
//!
//! Oversized diff scope is a structured internal fact. Human text starting with
//! `diff_scope_oversized:` is rendered only at [`fmt::Display`] boundaries; semantic
//! consumers match [`crate::core_error::CoreError::is_diff_scope_oversized`], never message prefixes.

use std::fmt;

use crate::domain::LanguageId;

/// Stable wire/LSP component-outcome kind (no trailing colon).
pub const DIFF_SCOPE_OVERSIZED_KIND: &str = "diff_scope_oversized";

/// Legacy display prefix rendered at output boundaries.
const DIFF_SCOPE_OVERSIZED_DISPLAY_PREFIX: &str = "diff_scope_oversized:";

/// Override name for the maximum number of changed lines accepted by the parser.
pub const DIFF_CHANGED_LINE_LIMIT_ENV: &str = "RIPR_MAX_DIFF_CHANGED_LINES";
/// How many times the changed-line limit the files ripr does not analyze may
/// carry together (#23517). Their lines cost memory only, and one regenerated
/// lockfile or translation set is larger than any reviewed source change, so
/// they must not refuse the source files beside them.
pub const OTHER_FILE_LINE_FACTOR: usize = 10;
/// Override name for the maximum number of changed or indexed files.
pub const DIFF_INDEX_FILE_LIMIT_ENV: &str = "RIPR_MAX_DIFF_INDEX_FILES";
/// Override name for the maximum Rust changed lines.
pub const DIFF_CHANGED_RUST_LINE_LIMIT_ENV: &str = "RIPR_MAX_DIFF_CHANGED_RUST_LINES";
/// Override name for the maximum Python changed lines.
pub const DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV: &str = "RIPR_MAX_DIFF_CHANGED_PYTHON_LINES";
/// Override name for the maximum TypeScript and JavaScript changed lines.
pub const DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV: &str = "RIPR_MAX_DIFF_CHANGED_TYPESCRIPT_LINES";

/// Which budget fired; carries the facts needed to render legacy-compatible text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DiffScopeGuardKind {
    ParserAtLeastChangedFiles {
        configured_limit: usize,
        observed_at_least: usize,
    },
    ParserAtLeastChangedLines {
        configured_limit: usize,
        observed_at_least: usize,
    },
    CopiedAtLeastChangedLines {
        configured_limit: usize,
        observed_at_least: usize,
    },
    AtLeastOtherChangedLines {
        ceiling: usize,
        observed_at_least: usize,
    },
    RustIndexedFiles {
        files: usize,
        scope_limit: usize,
    },
    RustOpenFilesAdmitted {
        files: usize,
        scope_limit: usize,
    },
    NoFileFits {
        count: usize,
        largest_language: LanguageId,
        largest_lines: usize,
        largest_limit: usize,
        limit_envs: Vec<&'static str>,
    },
    ChangedLines {
        language: LanguageId,
        changed_line_count: usize,
        changed_file_count: usize,
        line_limit: usize,
    },
}

/// Typed oversized diff scope with governed limit/count/route data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffScopeOversized {
    kind: DiffScopeGuardKind,
}

impl DiffScopeOversized {
    /// The parser stopped after admitting the first file over its budget.
    pub fn parser_at_least_changed_files(
        configured_limit: usize,
        observed_at_least: usize,
    ) -> Self {
        Self {
            kind: DiffScopeGuardKind::ParserAtLeastChangedFiles {
                configured_limit,
                observed_at_least,
            },
        }
    }

    /// The parser stopped when the changed-line count first exceeded its budget.
    pub fn parser_at_least_changed_lines(
        configured_limit: usize,
        observed_at_least: usize,
    ) -> Self {
        Self {
            kind: DiffScopeGuardKind::ParserAtLeastChangedLines {
                configured_limit,
                observed_at_least,
            },
        }
    }

    /// Reading the files a diff creates by copy exceeded the changed-line budget.
    pub fn copied_at_least_changed_lines(
        configured_limit: usize,
        observed_at_least: usize,
    ) -> Self {
        Self {
            kind: DiffScopeGuardKind::CopiedAtLeastChangedLines {
                configured_limit,
                observed_at_least,
            },
        }
    }

    /// The changed lines of files ripr does not analyze exceeded their own
    /// ceiling, [`OTHER_FILE_LINE_FACTOR`] times the changed-line limit.
    pub fn at_least_other_changed_lines(ceiling: usize, observed_at_least: usize) -> Self {
        Self {
            kind: DiffScopeGuardKind::AtLeastOtherChangedLines {
                ceiling,
                observed_at_least,
            },
        }
    }

    /// The Rust allocation guard refused this number of indexed files.
    pub fn rust_indexed_files(files: usize, scope_limit: usize) -> Self {
        Self {
            kind: DiffScopeGuardKind::RustIndexedFiles { files, scope_limit },
        }
    }

    /// The Rust editor guard refused the admitted open-file set before tracking.
    pub fn rust_open_files_admitted(files: usize, scope_limit: usize) -> Self {
        Self {
            kind: DiffScopeGuardKind::RustOpenFilesAdmitted { files, scope_limit },
        }
    }

    /// The analyzer refused probe expansion for this language and line budget.
    pub fn changed_lines(
        language: LanguageId,
        changed_line_count: usize,
        changed_file_count: usize,
        line_limit: usize,
    ) -> Self {
        Self {
            kind: DiffScopeGuardKind::ChangedLines {
                language,
                changed_line_count,
                changed_file_count,
                line_limit,
            },
        }
    }

    /// Environment variable for the changed-line limit applied to this adapter.
    pub fn line_limit_env(language: LanguageId) -> &'static str {
        match language {
            LanguageId::Rust | LanguageId::Perl => DIFF_CHANGED_RUST_LINE_LIMIT_ENV,
            LanguageId::Python => DIFF_CHANGED_PYTHON_LINE_LIMIT_ENV,
            LanguageId::TypeScript | LanguageId::JavaScript => {
                DIFF_CHANGED_TYPESCRIPT_LINE_LIMIT_ENV
            }
        }
    }

    /// No enabled whole file fits its per-language changed-line limit.
    pub fn no_file_fits(
        count: usize,
        largest_language: LanguageId,
        largest_lines: usize,
        largest_limit: usize,
        limit_envs: Vec<&'static str>,
    ) -> Self {
        Self {
            kind: DiffScopeGuardKind::NoFileFits {
                count,
                largest_language,
                largest_lines,
                largest_limit,
                limit_envs,
            },
        }
    }

    /// `--json` limited-artifact `basis` for this guard (#10730).
    pub fn json_basis(&self) -> &'static str {
        match &self.kind {
            DiffScopeGuardKind::ChangedLines { language, .. }
            | DiffScopeGuardKind::NoFileFits {
                largest_language: language,
                ..
            } => match language {
                LanguageId::Python => "python_diff_scope_budget",
                LanguageId::TypeScript | LanguageId::JavaScript => "typescript_diff_scope_budget",
                LanguageId::Rust | LanguageId::Perl => "rust_diff_scope_budget",
            },
            _ => "rust_diff_scope_budget",
        }
    }
}

impl fmt::Display for DiffScopeOversized {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            DiffScopeGuardKind::ParserAtLeastChangedFiles {
                configured_limit,
                observed_at_least,
            } => write!(
                formatter,
                "{DIFF_SCOPE_OVERSIZED_DISPLAY_PREFIX} at least {observed_at_least} changed files exceed the \
                 {DIFF_INDEX_FILE_LIMIT_ENV} limit ({configured_limit}); parsing stopped before the \
                 remaining file bodies and analysis was not run. Repair route: reduce \
                 the diff scope, split the extraction PR, run a narrower diff, or \
                 raise the limit via {DIFF_INDEX_FILE_LIMIT_ENV}=<number>."
            ),
            DiffScopeGuardKind::ParserAtLeastChangedLines {
                configured_limit,
                observed_at_least,
            } => write!(
                formatter,
                "{DIFF_SCOPE_OVERSIZED_DISPLAY_PREFIX} at least {observed_at_least} changed lines exceed the \
                 {DIFF_CHANGED_LINE_LIMIT_ENV} limit ({configured_limit}); parsing stopped \
                 before the remaining diff lines and analysis was not run. Repair \
                 route: reduce the diff scope, split the extraction PR, run a \
                 narrower diff, or raise the limit via \
                 {DIFF_CHANGED_LINE_LIMIT_ENV}=<number>. To analyze a subset, pass \
                 `--path <glob>` and/or `--exclude <glob>` (for example \
                 `--exclude '.venv/**'` for a committed virtualenv) to `ripr check` \
                 (repeatable, repository-relative; files left out are reported as \
                 not analyzed)."
            ),
            DiffScopeGuardKind::CopiedAtLeastChangedLines {
                configured_limit,
                observed_at_least,
            } => write!(
                formatter,
                "{DIFF_SCOPE_OVERSIZED_DISPLAY_PREFIX} at least {observed_at_least} changed lines, counting \
                 every line of the files the diff creates by copy, exceed the \
                 {DIFF_CHANGED_LINE_LIMIT_ENV} limit ({configured_limit}); reading stopped before the \
                 remaining copied lines and analysis was not run. Repair route: reduce the diff \
                 scope, run a narrower diff, or raise the limit via \
                 {DIFF_CHANGED_LINE_LIMIT_ENV}=<number>."
            ),
            DiffScopeGuardKind::AtLeastOtherChangedLines {
                ceiling,
                observed_at_least,
            } => write!(
                formatter,
                "{DIFF_SCOPE_OVERSIZED_DISPLAY_PREFIX} at least {observed_at_least} changed lines in files \
                 ripr does not analyze (such as JSON or lockfiles) exceed their limit ({ceiling}, \
                 {OTHER_FILE_LINE_FACTOR} times {DIFF_CHANGED_LINE_LIMIT_ENV}); reading stopped before the remaining lines and \
                 analysis was not run. Repair route: leave those files out with \
                 `--exclude <glob>` (for example `--exclude '**/*.json'`) on `ripr check`, or raise \
                 the limit via {DIFF_CHANGED_LINE_LIMIT_ENV}=<number>."
            ),
            DiffScopeGuardKind::RustIndexedFiles { files, scope_limit } => write!(
                formatter,
                "{DIFF_SCOPE_OVERSIZED_DISPLAY_PREFIX} {files} indexed Rust files exceed the \
                 {DIFF_INDEX_FILE_LIMIT_ENV} limit ({scope_limit}); analysis was not run to \
                 protect runner memory. Repair route: reduce the diff scope, run a narrower \
                 mode, or raise the limit via {DIFF_INDEX_FILE_LIMIT_ENV}=<number>."
            ),
            DiffScopeGuardKind::RustOpenFilesAdmitted { files, scope_limit } => write!(
                formatter,
                "{DIFF_SCOPE_OVERSIZED_DISPLAY_PREFIX} {files} admitted open Rust files exceed the \
                 {DIFF_INDEX_FILE_LIMIT_ENV} limit ({scope_limit}) before tracking; \
                 reduce the open-file scope or raise the limit"
            ),
            DiffScopeGuardKind::NoFileFits {
                count,
                largest_language,
                largest_lines,
                largest_limit,
                limit_envs,
            } => write!(
                formatter,
                "{DIFF_SCOPE_OVERSIZED_KIND}: every one of the {} changed file(s) ripr's enabled \
                 adapters read exceeds its language's changed-line limit on its own (largest: {} \
                 changed lines over the {} limit ({})); a partition never splits a file, so analysis \
                 was not run to protect runner memory before probe expansion. Repair route: reduce the \
                 diff scope, split the extraction PR, run a narrower diff, or raise the limit via {}. \
                 To analyze a subset, pass `--path <glob>` and/or `--exclude <glob>` to `ripr check` \
                 (repeatable, repository-relative; files left out are reported as not analyzed). \
                 When ripr runs as a pre-commit hook, set those flags in the hook's `args:`, or skip \
                 this hook for one commit with `SKIP=ripr git commit ...`.",
                count,
                largest_lines,
                Self::line_limit_env(*largest_language),
                largest_limit,
                limit_envs
                    .iter()
                    .map(|env| format!("{env}=<number>"))
                    .collect::<Vec<_>>()
                    .join(" / ")
            ),
            DiffScopeGuardKind::ChangedLines {
                language,
                changed_line_count,
                changed_file_count,
                line_limit,
            } => {
                let language_label = language.display_name();
                let limit_env = Self::line_limit_env(*language);
                write!(
                    formatter,
                    "{DIFF_SCOPE_OVERSIZED_DISPLAY_PREFIX} {changed_line_count} changed {language_label} lines across \
                 {changed_file_count} {language_label} files exceed the {limit_env} limit ({line_limit}); \
                 analysis was not run to protect runner memory before probe expansion. Repair route: \
                 reduce the diff scope, split the extraction PR, run a narrower diff, or raise the \
                 limit via {limit_env}=<number>. To analyze a subset, pass `--path <glob>` and/or \
                 `--exclude <glob>` to `ripr check` (repeatable, repository-relative; files left out \
                 are reported as not analyzed). When ripr runs as a pre-commit hook, set those flags \
                 in the hook's `args:`, or skip this hook for one commit with \
                 `SKIP=ripr git commit ...`."
                )
            }
        }
    }
}

#[cfg(test)]
mod tests;
