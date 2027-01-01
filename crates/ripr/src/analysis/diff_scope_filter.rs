//! Caller-chosen narrowing of a diff's changed-file set (#9277).
//!
//! `ripr check --path <glob>` / `--exclude <glob>` name the files an operator
//! wants analyzed. The filter is applied once, at pipeline intake, before the
//! diff-size guards and adapter dispatch, so the guards measure only the
//! scope the operator asked for. A file outside the scope is never silently
//! dropped: the pipeline records it as a typed `language_scope_unsupported`
//! limitation, which makes the outcome `partial_with_limitations`.

use super::path_glob::path_glob_matches;
use std::path::Path;

/// The per-run intake inputs of the diff pipeline that are not part of
/// `AnalysisOptions`: the configured `[perl].cache_dir` whose ripr-written
/// artifacts the intake excludes (#8751), and the operator's file scope.
pub(crate) struct DiffIntake<'a> {
    pub(crate) perl_cache_dir: Option<&'a Path>,
    pub(crate) scope: &'a DiffScopeFilter,
    /// Invoked on the analysis thread when the Rust workspace index is ready
    /// (#21570). Wired from [`crate::app::WorkspaceIndexReadyBoundary`].
    pub(crate) on_rust_workspace_index_ready:
        Option<&'a mut dyn super::workspace_prep_progress::WorkspaceIndexReadyHook>,
}

impl std::fmt::Debug for DiffIntake<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiffIntake")
            .field("perl_cache_dir", &self.perl_cache_dir)
            .field("scope", &self.scope)
            .field(
                "on_rust_workspace_index_ready",
                &self.on_rust_workspace_index_ready.is_some(),
            )
            .finish()
    }
}

/// Repository-relative include and exclude patterns for one analysis run.
///
/// A pattern with no glob character (`*`, `?`) names a file or a directory:
/// `src/lib.rs` matches that file and `crates/api` matches everything under
/// it. A pattern with glob characters uses the shared `/`-separated dialect
/// (`**` spans segments, `*` and `?` stay inside one segment). No include
/// pattern admits every file the excludes do not remove.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffScopeFilter {
    include: Vec<String>,
    exclude: Vec<String>,
}

impl DiffScopeFilter {
    /// Builds a filter, refusing a pattern that cannot name a repository file.
    ///
    /// # Errors
    ///
    /// Returns a message naming the offending pattern when it is empty,
    /// absolute, or contains a `..` segment.
    pub fn new(
        include: impl IntoIterator<Item = String>,
        exclude: impl IntoIterator<Item = String>,
    ) -> Result<Self, String> {
        Ok(Self {
            include: include
                .into_iter()
                .map(|pattern| normalize_pattern("--path", &pattern))
                .collect::<Result<_, _>>()?,
            exclude: exclude
                .into_iter()
                .map(|pattern| normalize_pattern("--exclude", &pattern))
                .collect::<Result<_, _>>()?,
        })
    }

    /// True when the filter admits every file (no pattern was supplied).
    pub fn is_unrestricted(&self) -> bool {
        self.include.is_empty() && self.exclude.is_empty()
    }

    /// Patterns a file must match at least one of; empty admits every file.
    pub fn include(&self) -> &[String] {
        &self.include
    }

    /// Patterns that remove a file even when an include pattern admits it.
    pub fn exclude(&self) -> &[String] {
        &self.exclude
    }

    /// Whether the filter keeps the repository-relative `path` in scope.
    pub fn admits(&self, path: &Path) -> bool {
        let path = path.to_string_lossy().replace('\\', "/");
        let included =
            self.include.is_empty() || self.include.iter().any(|p| pattern_matches(p, &path));
        included && !self.exclude.iter().any(|p| pattern_matches(p, &path))
    }

    /// The flags as the operator typed them, for refusal and limitation text.
    pub(crate) fn flags(&self) -> String {
        self.include
            .iter()
            .map(|pattern| format!("--path {pattern}"))
            .chain(
                self.exclude
                    .iter()
                    .map(|pattern| format!("--exclude {pattern}")),
            )
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// [`Self::flags`] capped for the 512-character limitation text bounds;
    /// the full filter stays in the identity and the refusal text.
    pub(crate) fn flags_bounded(&self) -> String {
        const SHOWN: usize = 120;
        let flags = self.flags();
        if flags.chars().count() <= SHOWN {
            return flags;
        }
        format!(
            "{}… ({} pattern(s) in total)",
            flags.chars().take(SHOWN - 1).collect::<String>(),
            self.include.len() + self.exclude.len()
        )
    }

    /// Stable text bound into the analysis input identity, so the same diff
    /// under a different scope is a different analysis subject. Empty for an
    /// unrestricted filter, which keeps every existing identity unchanged.
    pub(crate) fn identity_suffix(&self) -> Option<String> {
        if self.is_unrestricted() {
            return None;
        }
        let mut include = self.include.clone();
        let mut exclude = self.exclude.clone();
        include.sort();
        exclude.sort();
        Some(format!(
            "\0ripr-diff-scope-filter-v1\0include={}\0exclude={}",
            include.join("\u{1f}"),
            exclude.join("\u{1f}")
        ))
    }
}

/// How many distinct pattern misses [`LetterCaseMisses`] names.
const LETTER_CASE_MISSES_SHOWN: usize = 3;

/// #17936: patterns that missed a changed file only by ASCII letter case.
///
/// Matching stays exact, as Git pathspecs are, so `SRC/EVAL.RS` does not
/// select `src/eval.rs` even on a file system where both name one file. This
/// records, while the scope is applied, each pattern that would have matched
/// a changed file had letter case been ignored, so the run can say so instead
/// of leaving the miss unexplained (and, for `--exclude`, silent).
#[derive(Debug, Default)]
pub(crate) struct LetterCaseMisses {
    /// `(flag, pattern)` to the first changed file it missed by case alone.
    missed: std::cell::RefCell<std::collections::BTreeMap<(&'static str, String), String>>,
    /// Patterns that matched some changed file exactly: the operator's
    /// spelling names a real file, so a differently cased sibling is not a
    /// typo to report.
    matched: std::cell::RefCell<std::collections::BTreeSet<(&'static str, String)>>,
}

impl LetterCaseMisses {
    /// Record how every pattern of `scope` relates to one changed `path`.
    pub(crate) fn observe(&self, scope: &DiffScopeFilter, path: &Path) {
        let path = path.to_string_lossy().replace('\\', "/");
        let folded_path = path.to_ascii_lowercase();
        let flagged = scope
            .include
            .iter()
            .map(|pattern| ("--path", pattern))
            .chain(scope.exclude.iter().map(|pattern| ("--exclude", pattern)));
        for (flag, pattern) in flagged {
            if pattern_matches(pattern, &path) {
                self.matched
                    .borrow_mut()
                    .insert((flag, pattern.to_string()));
            } else if pattern_matches(&pattern.to_ascii_lowercase(), &folded_path) {
                self.missed
                    .borrow_mut()
                    .entry((flag, pattern.to_string()))
                    .or_insert_with(|| path.trim_start_matches("./").to_string());
            }
        }
    }

    /// One clause per pattern that matched no changed file exactly but
    /// would have matched one ignoring letter case; `None` when there is
    /// nothing to say.
    pub(crate) fn note(&self) -> Option<String> {
        let matched = self.matched.borrow();
        let clauses = self
            .missed
            .borrow()
            .iter()
            .filter(|(key, _)| !matched.contains(*key))
            .take(LETTER_CASE_MISSES_SHOWN)
            .map(|((flag, pattern), path)| {
                format!(
                    "`{flag} {}` differs only in letter case from {}",
                    crate::terminal_text::prose_path_text(pattern),
                    crate::terminal_text::prose_path_text(path)
                )
            })
            .collect::<Vec<_>>();
        (!clauses.is_empty()).then(|| {
            format!(
                "{}; patterns match letter case exactly, so spell the path as Git lists it",
                clauses.join(", ")
            )
        })
    }
}

fn normalize_pattern(flag: &str, raw: &str) -> Result<String, String> {
    let normalized = raw.trim().replace('\\', "/");
    let trimmed = normalized.trim_start_matches("./").trim_end_matches('/');
    let invalid = |why: &str| {
        format!(
            "{flag} pattern {raw:?} {why}; pass a repository-relative path or glob such as \
             `src/lib.rs`, `crates/api` or `src/**/*.rs`"
        )
    };
    if trimmed.is_empty() {
        return Err(invalid("is empty"));
    }
    if trimmed.starts_with('/') || trimmed.as_bytes().get(1) == Some(&b':') {
        return Err(invalid("is absolute"));
    }
    if trimmed.split('/').any(|segment| segment == "..") {
        return Err(invalid("contains a `..` segment"));
    }
    Ok(trimmed.to_string())
}

fn pattern_matches(pattern: &str, path: &str) -> bool {
    let path = path.trim_start_matches("./");
    if pattern.contains(['*', '?']) {
        return path_glob_matches(pattern, path);
    }
    path == pattern
        || path
            .strip_prefix(pattern)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests;
