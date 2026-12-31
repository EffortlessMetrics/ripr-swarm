use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage,
};
use crate::core_error::CoreError;

use super::model::{ChangedFile, ChangedLine};
use super::path::{
    MAX_DIFF_PATH_COMPONENTS, git_header_matches_rename, is_dev_null_new_path_marker,
    is_new_path_marker, parse_git_old_path, parse_new_path_marker, parse_old_path_for_confinement,
    parse_old_path_marker, parse_rename_from_path, parse_rename_to_path,
    path_marker_exceeds_depth_bound,
};

mod stream;

#[cfg(test)]
mod differential_tests;

#[cfg(test)]
mod prefix_free_tests;

#[cfg(kani)]
mod hunk_kani;

/// Default file-count limit for parsed diffs. Same default as the Rust adapter
/// (`analysis/language/rust/mod.rs:DIFF_INDEX_FILE_LIMIT`); kept in sync so the
/// parser-level guard is consistent with the adapter-level guard (#2398).
/// It was raised to 1200 with the adapter defaults (repo-growth evidence in
/// the guard-raise commit); the parser counts distinct changed paths while
/// the adapter counts indexed Rust files, so both limits stay necessary.
/// Raised to 10,000 with the adapter's memory guard once its time bound moved
/// to the separate narrowing threshold (`RIPR_DIFF_NARROW_INDEX_FILES`).
const DEFAULT_DIFF_FILE_LIMIT: usize = 10_000;
use crate::diff_scope_guard::DIFF_INDEX_FILE_LIMIT_ENV as DIFF_FILE_LIMIT_ENV;

/// Default language-neutral ceiling on the added plus removed source lines the
/// parser retains as `ChangedLine` payloads (#2398). The file-count bound
/// cannot stop one accepted file from accumulating unbounded payloads, and the
/// per-language guards only run after the whole `ParsedDiff` exists. This is a
/// parser memory bound well above the stricter per-adapter analysis-cost guards
/// (`RIPR_MAX_DIFF_CHANGED_{RUST,PYTHON,TYPESCRIPT}_LINES`, 2,000 by default),
/// which stay independently in force.
pub(crate) const DEFAULT_DIFF_CHANGED_LINE_LIMIT: usize = 100_000;
pub(crate) use crate::diff_scope_guard::DIFF_CHANGED_LINE_LIMIT_ENV;
use crate::diff_scope_guard::{DiffScopeOversized, OTHER_FILE_LINE_FACTOR};

/// The changed lines kept so far, against one ceiling for the files ripr
/// analyzes and a higher one for all others (#23517).
pub(super) struct ChangedLineBudget {
    limit: usize,
    analyzed: usize,
    other: usize,
}

impl ChangedLineBudget {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit,
            analyzed: 0,
            other: 0,
        }
    }

    fn is_analyzed(path: &Path) -> bool {
        crate::analysis::route(path).is_some()
    }

    /// The lines counted for files of the kind `path` is.
    fn count(&mut self, path: &Path) -> &mut usize {
        if Self::is_analyzed(path) {
            &mut self.analyzed
        } else {
            &mut self.other
        }
    }

    fn ceiling(&self, path: &Path) -> usize {
        if Self::is_analyzed(path) {
            self.limit
        } else {
            self.limit.saturating_mul(OTHER_FILE_LINE_FACTOR)
        }
    }

    /// Count `lines` more changed lines of `path`.
    pub(super) fn add(&mut self, path: &Path, lines: usize) {
        let count = self.count(path);
        *count = count.saturating_add(lines);
    }

    /// Give back `lines` counted for `path`, which other lines replace.
    pub(super) fn give_back(&mut self, path: &Path, lines: usize) {
        let count = self.count(path);
        *count = count.saturating_sub(lines);
    }

    /// How many more lines of `path` fit.
    pub(super) fn room(&mut self, path: &Path) -> usize {
        self.ceiling(path).saturating_sub(*self.count(path))
    }

    /// Refuse once the files of the kind `path` is are past their ceiling.
    /// `analyzed` words the refusal for files ripr analyzes.
    pub(super) fn check(
        &mut self,
        path: &Path,
        analyzed: impl Fn(usize, usize) -> DiffScopeOversized,
    ) -> Result<(), CoreError> {
        let (count, ceiling) = (*self.count(path), self.ceiling(path));
        if count <= ceiling {
            Ok(())
        } else if Self::is_analyzed(path) {
            Err(analyzed(ceiling, count).into())
        } else {
            Err(DiffScopeOversized::at_least_other_changed_lines(ceiling, count).into())
        }
    }
}

/// The effective changed-line ceiling. An invalid value (non-numeric, zero,
/// non-UTF-8) is an error through the shared positive-limit policy, never an
/// unbounded parse.
pub(crate) fn diff_changed_line_limit_from_env_core() -> Result<usize, CoreError> {
    crate::analysis::language::positive_limit_from_env(
        DIFF_CHANGED_LINE_LIMIT_ENV,
        DEFAULT_DIFF_CHANGED_LINE_LIMIT,
        crate::analysis::language::diff_limit_env(DIFF_CHANGED_LINE_LIMIT_ENV),
    )
    .map_err(Into::into)
}

/// String compatibility wrapper around [`diff_changed_line_limit_from_env_core`].
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "String boundary for diff parse tests; production uses diff_changed_line_limit_from_env_core"
    )
)]
pub(crate) fn diff_changed_line_limit_from_env() -> Result<usize, String> {
    diff_changed_line_limit_from_env_core().map_err(Into::into)
}

pub(crate) fn parse_unified_diff_bounded_with_metadata_core(
    input: &str,
) -> Result<ParsedDiff, CoreError> {
    let limit = diff_file_limit_from_env();
    let line_limit = diff_changed_line_limit_from_env_core()?;
    stream::parse_bounded_lines_scoped(input.lines(), limit, line_limit, |_| true)
}

/// String compatibility wrapper around [`parse_unified_diff_bounded_with_metadata_core`].
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "String boundary for diff parse tests; production uses parse_unified_diff_bounded_with_metadata_core"
    )
)]
pub(crate) fn parse_unified_diff_bounded_with_metadata(input: &str) -> Result<ParsedDiff, String> {
    parse_unified_diff_bounded_with_metadata_core(input).map_err(Into::into)
}

/// #9331: the bounded parse with the operator's scope applied at path
/// registration, so a diff whose bulk is out of scope fits the file bound.
pub(crate) fn parse_unified_diff_bounded_scoped_core(
    input: &str,
    keep: impl Fn(&Path) -> bool,
) -> Result<ParsedDiff, CoreError> {
    stream::parse_bounded_lines_scoped(
        input.lines(),
        diff_file_limit_from_env(),
        diff_changed_line_limit_from_env_core()?,
        keep,
    )
}

/// String compatibility wrapper around [`parse_unified_diff_bounded_scoped_core`].
#[cfg(test)]
pub(crate) fn parse_unified_diff_bounded_scoped(
    input: &str,
    keep: impl Fn(&Path) -> bool,
) -> Result<ParsedDiff, String> {
    parse_unified_diff_bounded_scoped_core(input, keep).map_err(Into::into)
}

/// Parse with an explicit file-count limit. Exposed for testing (#2398).
#[cfg(test)]
pub(crate) fn parse_unified_diff_with_limit(
    input: &str,
    limit: usize,
) -> Result<Vec<ChangedFile>, String> {
    Ok(parse_unified_diff_with_metadata_and_limit(input, limit)?.changed_files)
}

#[cfg(test)]
fn parse_unified_diff_with_metadata_and_limit(
    input: &str,
    limit: usize,
) -> Result<ParsedDiff, String> {
    stream::parse_bounded_lines(input.lines(), limit).map_err(Into::into)
}

pub(crate) fn diff_file_limit_from_env() -> usize {
    std::env::var(DIFF_FILE_LIMIT_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_DIFF_FILE_LIMIT)
}

pub fn parse_unified_diff(input: &str) -> Vec<ChangedFile> {
    parse_unified_diff_with_metadata(input).changed_files
}

pub(crate) fn parse_unified_diff_with_metadata(input: &str) -> ParsedDiff {
    stream::parse_unbounded(input)
}

#[derive(Debug, Default)]
pub(crate) struct ParsedDiff {
    pub(crate) changed_files: Vec<ChangedFile>,
    pub(crate) deleted_file_count: usize,
    /// #15324: the old-side path of each deleted file section, in diff
    /// order, so an empty result can name what the diff removed.
    pub(crate) deleted_paths: Vec<PathBuf>,
    /// #16977: git file sections that were not deletions (edits, additions
    /// including an empty file with no `+++` header, renames, mode,
    /// submodule and symlink sections), before any scope filtering. Zero
    /// beside `deleted_paths` means the diff only deleted files.
    pub(crate) non_deletion_section_count: usize,
    /// #15324: the path of each non-deleted file section git rendered as
    /// `Binary files ... differ`, read from the section's own header or
    /// rename/copy metadata, so the caller can name unread source files.
    pub(crate) binary_paths: Vec<PathBuf>,
    pub(crate) submodule_file_count: usize,
    /// Symlink (mode `120000`) file sections, counted once per section (#13659).
    pub(crate) symlink_file_count: usize,
    pub(crate) renamed_file_count: usize,
    pub(crate) pure_rename_file_count: usize,
    pub(crate) pure_rename_paths: Vec<PathBuf>,
    /// #21350: the old and the new path of every renamed file, pure or edited.
    pub(crate) renames: Vec<(PathBuf, PathBuf)>,
    /// #15121: destinations of `copy from`/`copy to` sections, pure or
    /// edited. A copy leaves its source in place, so every line of the
    /// destination is new code the patch does not carry; the diff intake
    /// reads these files as added (`expand_copy_destinations`).
    pub(crate) copy_destination_paths: Vec<PathBuf>,
    /// File sections (#4375) that opened with a registered textual `+++ `
    /// header, are not submodule gitlink or binary-sentinel sections, and
    /// closed without a validated hunk body line. Positive means the
    /// producer stream ended mid-diff for at least one file, even when
    /// other sections parsed completely.
    pub(crate) truncated_file_sections: usize,
    /// #4959: paths whose raw line-1 diff text carried a UTF-8 byte-order
    /// mark on either side. `source_line_text` strips that mark before
    /// storing either text, so a BOM-only rewrite pairs equal afterwards;
    /// the eol-only churn discrimination consults this record instead of
    /// misclaiming a line-endings-only change.
    pub(crate) raw_line1_bom_paths: Vec<PathBuf>,
    /// Typed record of diff regions this parser deliberately refused to read as
    /// ordinary source (#2828). Truncated textual sections are recorded
    /// separately in `truncated_file_sections`, so this vector alone cannot
    /// establish that the input was read completely.
    pub(crate) limitations: Vec<AnalysisLimitation>,
    /// #9331: sections an operator scope removed while parsing, so they never
    /// counted toward the file bound. The count disclosures need; the sample
    /// is the first few paths, enough for the bounded listing.
    pub(crate) out_of_scope_file_count: usize,
    pub(crate) out_of_scope_sample: Vec<PathBuf>,
}

struct HunkHeader {
    old_start: usize,
    old_count: usize,
    new_start: usize,
    new_count: usize,
}

/// Text of one changed line. A UTF-8 byte-order mark opening line 1 is file
/// encoding metadata, not source, so it is dropped the way compilers and
/// the Rust index drop it; otherwise the changed text of an item on line 1
/// never matches its parsed owner.
/// Returns whether a line-1 BOM was dropped (#4959): the eol-only churn
/// discrimination must know the raw delta carried an encoding marker, which
/// the stripped texts alone cannot express once both sides are stored.
fn source_line_text(line: usize, text: &str) -> (String, bool) {
    match text.strip_prefix('\u{feff}') {
        Some(rest) if line == 1 => (rest.to_string(), true),
        _ => (text.to_string(), false),
    }
}

fn parse_hunk_header(raw: &str) -> Option<HunkHeader> {
    // Format: @@ -old,count +new,count @@ optional
    let mut parts = raw.split_whitespace();
    if parts.next()? != "@@" {
        return None;
    }
    let (old_start, old_count) = parse_range(parts.next()?.strip_prefix('-')?)?;
    let (new_start, new_count) = parse_range(parts.next()?.strip_prefix('+')?)?;
    if parts.next()? != "@@" {
        return None;
    }
    Some(HunkHeader {
        old_start,
        old_count,
        new_start,
        new_count,
    })
}

fn parse_range(segment: &str) -> Option<(usize, usize)> {
    let (start, count) = match segment.split_once(',') {
        Some((start, count)) => (start, parse_hunk_number(count)?),
        None => (segment, 1),
    };
    let start = parse_hunk_number(start)?;
    // Positive spans name real one-based lines. The exclusive end must fit:
    // usize::MAX itself is not a usable source coordinate (see hunk guard).
    if (count > 0 && start == 0) || start.checked_add(count).is_none() {
        return None;
    }
    Some((start, count))
}

fn parse_hunk_number(raw: &str) -> Option<usize> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

/// The kind of one two-way hunk body line, by its prefix column. An empty line
/// is context (some tools strip the lone space). `None` is anything else,
/// such as `\ No newline at end of file` or an unprefixed malformed line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BodyKind {
    Added,
    Removed,
    Context,
}

impl BodyKind {
    fn of(raw: &str) -> Option<Self> {
        match raw.as_bytes().first() {
            Some(b'+') => Some(Self::Added),
            Some(b'-') => Some(Self::Removed),
            Some(b' ') | None => Some(Self::Context),
            _ => None,
        }
    }
}

/// What one body line does to an open hunk's coordinates. This is the pure
/// arithmetic core of `ParserState::consume_hunk_line`, kept separate so the
/// Kani harnesses in `hunk_kani` can prove it over every `usize` coordinate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HunkStep {
    /// Empty sides may start at zero, but an excess body line cannot turn that
    /// cursor into a real one-based source coordinate: the line is ignored.
    Refused,
    Added {
        line: usize,
        next_new: usize,
    },
    Removed {
        line: usize,
        new_side_line: usize,
        next_old: usize,
    },
    Context {
        next_old: usize,
        next_new: usize,
    },
    /// A counter would overflow: stop emitting misleading line numbers for
    /// the rest of this hunk.
    Exhausted,
}

fn hunk_step(old_line: usize, new_line: usize, new_side_empty: bool, kind: BodyKind) -> HunkStep {
    match kind {
        BodyKind::Added if new_line == 0 => HunkStep::Refused,
        BodyKind::Removed if old_line == 0 => HunkStep::Refused,
        BodyKind::Added => match new_line.checked_add(1) {
            Some(next_new) => HunkStep::Added {
                line: new_line,
                next_new,
            },
            None => HunkStep::Exhausted,
        },
        BodyKind::Removed => match old_line.checked_add(1) {
            Some(next_old) => HunkStep::Removed {
                line: old_line,
                // A hunk that deletes from the top of a file is headed `+0,0`:
                // git's "after line 0". No file has a line 0, and it would
                // surface as `file:0` in findings, so anchor at the first line
                // (#11486). Any other empty new side (`+S,0`) names the line
                // before the gap, so the removal sits at the next new line, as
                // in a hunk with context (#13098).
                new_side_line: new_line.saturating_add(usize::from(new_side_empty)).max(1),
                next_old,
            },
            None => HunkStep::Exhausted,
        },
        BodyKind::Context => match (old_line.checked_add(1), new_line.checked_add(1)) {
            (Some(next_old), Some(next_new)) => HunkStep::Context { next_old, next_new },
            _ => HunkStep::Exhausted,
        },
    }
}

/// Charge one body line against the header's remaining `(old, new)` counts.
/// `None` means the body delivered more lines than the header promised.
fn hunk_account(remaining: (usize, usize), kind: BodyKind) -> Option<(usize, usize)> {
    let (old, new) = match kind {
        BodyKind::Added => (0, 1),
        BodyKind::Removed => (1, 0),
        BodyKind::Context => (1, 1),
    };
    Some((remaining.0.checked_sub(old)?, remaining.1.checked_sub(new)?))
}

/// #18014: new path to old path for each stated rename. A new path that two
/// sections claim from different old paths names neither.
pub(crate) fn stated_old_paths(renames: &[(PathBuf, PathBuf)]) -> BTreeMap<PathBuf, PathBuf> {
    let mut stated: BTreeMap<&PathBuf, Option<&PathBuf>> = BTreeMap::new();
    for (old, new) in renames {
        stated
            .entry(new)
            .and_modify(|seen| {
                if *seen != Some(old) {
                    *seen = None;
                }
            })
            .or_insert(Some(old));
    }
    stated
        .into_iter()
        .filter_map(|(new, old)| Some((new.clone(), old?.clone())))
        .collect()
}

mod parser_state {
    use super::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage, BodyKind, ChangedFile, ChangedLine, HunkStep, git_header_matches_rename,
        hunk_account, hunk_step, is_dev_null_new_path_marker, is_new_path_marker,
        parse_git_old_path, parse_hunk_header, parse_new_path_marker,
        parse_old_path_for_confinement, parse_old_path_marker, parse_rename_from_path,
        parse_rename_to_path, source_line_text,
    };
    use crate::analysis::diff::path::parse_prefixless_binary_path;
    use crate::analysis::diff::path::{parse_one_name_marker_pair, parse_unstripped_path};
    use crate::analysis::diff::side_prefix::{MnemonicSides, NoPrefixSides};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use crate::analysis::diff::path::{parse_copy_from_path, parse_copy_to_path};

    /// The single-character diff side a conflict region was opened on. A region
    /// opened on `+` is only closed by a `+` terminator, so an unrelated `-`
    /// line cannot silently end the quarantine.
    #[derive(Clone, Copy, Eq, PartialEq)]
    enum ConflictSide {
        Added,
        Removed,
        Context,
    }

    /// Git conflict markers use at least seven repeated marker characters,
    /// optionally followed by a space and a label (`<<<<<<< ours`). A bare
    /// `=======` is deliberately NOT an opener: it appears verbatim in
    /// ordinary source (Markdown rules, comment banners) and treating it as
    /// one would quarantine real changes. Git's `conflict-marker-size` setting
    /// can increase the repeated marker width.
    fn is_conflict_marker(payload: &str, marker: &str) -> bool {
        let Some(marker_char) = marker.chars().next() else {
            return false;
        };
        let marker_width = marker.chars().count();
        let repeated_width = payload
            .chars()
            .take_while(|character| *character == marker_char)
            .count();
        if repeated_width < marker_width {
            return false;
        }
        let rest = &payload[repeated_width..];
        rest.is_empty() || rest.starts_with(' ')
    }

    /// A line that ends the patch text of one `git format-patch` message: the
    /// mail signature separator (`-- `, RFC 3676) or the mbox separator git
    /// writes before the next message (`From <object id> <date>`). Only
    /// consulted once a hunk's declared counts are complete, where neither
    /// could be a body line the header still owes.
    fn is_mail_patch_boundary(raw: &str) -> bool {
        if raw == "-- " {
            return true;
        }
        raw.strip_prefix("From ")
            .and_then(|rest| rest.split_once(' '))
            .is_some_and(|(object_id, date)| {
                matches!(object_id.len(), 40 | 64)
                    && object_id.bytes().all(|byte| byte.is_ascii_hexdigit())
                    && !date.is_empty()
            })
    }

    /// The header line `git log` writes before each commit's patch:
    /// `commit <object id>`, optionally followed by ` (decorations)` or the
    /// parent ids `--parents` adds, or the tab-separated ref `--source` adds.
    fn is_log_commit_header(raw: &str) -> bool {
        raw.strip_prefix("commit ").is_some_and(|rest| {
            let object_id = rest.split_whitespace().next().unwrap_or_default();
            matches!(object_id.len(), 40 | 64)
                && object_id.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    }

    #[derive(Default)]
    pub(super) struct ParserState {
        /// Ordinary added/removed `ChangedLine` payloads recorded so far
        /// (#2398). Quarantined, context, scope-dropped and unregistered
        /// lines never count.
        changed_line_count: usize,
        current_path: Option<PathBuf>,
        old_line: usize,
        new_line: usize,
        in_hunk: bool,
        remaining_hunk_lines: Option<(usize, usize)>,
        /// The open hunk's new side is empty (`+S,0`). Git then writes `S` as
        /// the line *before* the gap, while every other hunk's start is the
        /// first new line it covers, so a removal's new-side anchor is `S + 1`
        /// (#13098).
        hunk_new_side_empty: bool,
        saw_old_path_marker: bool,
        section_old_path: Option<PathBuf>,
        section_git_header: Option<String>,
        /// #15103: this section's sides use git's mnemonic prefixes; its
        /// header and path markers are read respelled as `a/` and `b/`.
        section_mnemonic_sides: Option<MnemonicSides>,
        /// #20919: this section was written without side prefixes over an
        /// `a/` or `b/` directory; its markers are read with prefixes added.
        section_noprefix_sides: Option<NoPrefixSides>,
        /// The name on the section's `rename from` or `copy from` line.
        section_moved_from: Option<String>,
        /// The section's latest `--- ` line, paired with its `+++ ` line.
        section_old_marker: Option<String>,
        deletion_section: bool,
        deletion_counted: bool,
        deleted_file_count: usize,
        /// #16977: whether a `diff --git`/`--cc`/`--combined` file section is
        /// open, and how many such sections closed without being a deletion
        /// (an edit, addition, empty addition, rename, mode change, submodule
        /// or symlink section). Zero beside a deletion means the diff only
        /// deleted files.
        git_section_open: bool,
        non_deletion_section_count: usize,
        deleted_paths: Vec<PathBuf>,
        binary_paths: Vec<PathBuf>,
        /// The members of `binary_paths`, so a patch of many binary sections
        /// is not searched once per section (#20745).
        binary_path_set: std::collections::BTreeSet<PathBuf>,
        submodule_section: bool,
        submodule_counted: bool,
        submodule_new_file: bool,
        submodule_file_count: usize,
        /// Set for a symlink (mode `120000`) file section. Git renders the
        /// link target as the blob's one line, which is a path, not source,
        /// so the section's path is not registered and its hunk lines are
        /// consumed without being recorded (#4577).
        symlink_section: bool,
        /// Paths of symlink sections, deduplicated; the scoped parse filters them (#13659).
        symlink_paths: std::collections::BTreeSet<PathBuf>,
        /// Set once a header names a regular-file mode (`100644`/`100755`), so
        /// quoted `Subproject commit` text in a document is never a gitlink.
        regular_file_section: bool,
        /// The last hunk line was a `-Subproject commit <sha>` removal.
        gitlink_removal_pending: bool,
        rename_section: bool,
        pure_rename_section: bool,
        rename_from_path: Option<PathBuf>,
        rename_counted: bool,
        renamed_file_count: usize,
        pure_rename_counted: bool,
        pure_rename_file_count: usize,
        pure_rename_paths: Vec<PathBuf>,
        renames: Vec<(PathBuf, PathBuf)>,
        copy_from_path: Option<PathBuf>,
        copy_destination_paths: Vec<PathBuf>,
        /// Set while an n-way (`@@@`) hunk body is being skipped. Cleared at the
        /// next file boundary or the next ordinary `@@` header.
        combined_quarantine: bool,
        conflict_region: Option<ConflictSide>,
        combined_hunks: BTreeMap<Option<PathBuf>, u64>,
        conflict_regions: BTreeMap<Option<PathBuf>, u64>,
        /// File sections (#4375) that opened with a registered textual `+++ `
        /// header, are not submodule gitlink or binary-sentinel sections (both
        /// valid without hunks), and closed — at a new file boundary or end of
        /// stream — without a single validated hunk body line. Per-section
        /// accounting: a complete hunk in one file must not mask a later
        /// truncated section, and a valid hunkless gitlink must not mask a
        /// truncated source section elsewhere in the same diff.
        truncated_file_sections: usize,
        /// Whether the section opened by the most recent textual `+++ ` header
        /// still owes a hunk body. Submodule gitlink and binary-sentinel
        /// sections are answered without one.
        current_section_awaits_body: bool,
        /// Whether the currently open section has produced at least one
        /// validated hunk body line (`+`/`-`/context/empty, or a deliberately
        /// quarantined conflict-marker line). A lone `@@` header or an
        /// unprefixed malformed line is not body evidence (#4375).
        current_section_has_body: bool,
        malformed_hunks: BTreeMap<Option<PathBuf>, u64>,
        /// #15268: paths whose hunks arrive from file sections on both sides
        /// of a commit boundary (a `git format-patch` series or `git log -p`
        /// output that edits the file in two commits). Each side's
        /// coordinates belong to a different version of the file, so no line
        /// of the path can be placed in the result; its lines are dropped and
        /// disclosed. Sections of one two-way diff that repeat a path (one
        /// section per hunk, as hand-assembled diffs often do) share one
        /// coordinate space and stay readable.
        repeated_section_paths: std::collections::BTreeSet<PathBuf>,
        /// Paths with hunk lines recorded before the latest commit boundary
        /// (an mbox `From <object id>` line or a `git log` `commit <object id>`
        /// header).
        edited_before_commit_boundary: std::collections::BTreeSet<PathBuf>,
        /// Paths whose first recorded line arrived after that boundary. The
        /// next boundary moves them into the set above, so a long history
        /// does not revisit every edited file at every commit (#20745).
        edited_since_commit_boundary: Vec<PathBuf>,
        /// The old blob id from the current section's `index <old>..<new>`
        /// line, and the first one seen for each path. `git log -p --oneline`
        /// and custom formats write no `commit` header, but a later commit's
        /// section of a file starts from a different old blob.
        section_index_old_blob: Option<String>,
        first_index_old_blob: BTreeMap<PathBuf, String>,
        /// #4959: paths whose raw line-1 diff text carried a UTF-8 BOM on
        /// either side; see `ParsedDiff::raw_line1_bom_paths`.
        raw_line1_bom_paths: Vec<PathBuf>,
    }

    impl ParserState {
        /// Whether the parser is currently inside a hunk body.
        pub(super) fn in_hunk(&self) -> bool {
            self.in_hunk
        }

        pub(super) fn can_end_at_plain_boundary(&self) -> bool {
            // A source removal of `-- a/name` and addition of `++ b/name`
            // has exactly the same bytes as a plain section marker pair.
            // Declared spans take precedence while both can consume it.
            !self
                .remaining_hunk_lines
                .is_some_and(|(old, new)| old > 0 && new > 0)
        }

        /// A section the operator's scope dropped (#9331) is never read, so it
        /// owes no hunk body and must not later count as a truncated stream.
        pub(super) fn disown_section(&mut self) {
            self.current_section_awaits_body = false;
        }

        /// Forget hunk-level limitations recorded against a path the scope
        /// dropped (#9331). A malformed or conflicted hunk in a file the
        /// operator excluded says nothing about the files still analyzed.
        pub(super) fn forget_limitations_outside(&mut self, keep: impl Fn(&Path) -> bool) {
            let kept = |path: &Option<PathBuf>, _: &mut u64| match path {
                Some(path) => keep(path),
                None => true,
            };
            self.combined_hunks.retain(kept);
            self.conflict_regions.retain(kept);
            self.malformed_hunks.retain(kept);
        }

        /// The path the most recent registration selected, if any.
        pub(super) fn current_path(&self) -> Option<&PathBuf> {
            self.current_path.as_ref()
        }

        pub(super) fn combined_quarantine(&self) -> bool {
            self.combined_quarantine
        }

        pub(super) fn deleted_file_count(&self) -> usize {
            self.deleted_file_count
        }

        pub(super) fn deleted_paths(&self) -> &[PathBuf] {
            &self.deleted_paths
        }

        pub(super) fn non_deletion_section_count(&self) -> usize {
            self.non_deletion_section_count
        }

        /// #16977: close the open git file section's deletion accounting.
        /// Called at the next file boundary and at end of stream.
        pub(super) fn close_git_section_kind(&mut self) {
            if self.git_section_open && !self.deletion_section {
                self.non_deletion_section_count = self.non_deletion_section_count.saturating_add(1);
            }
            self.git_section_open = false;
        }

        pub(super) fn binary_paths(&self) -> &[PathBuf] {
            &self.binary_paths
        }

        pub(super) fn symlink_paths(&self) -> &std::collections::BTreeSet<PathBuf> {
            &self.symlink_paths
        }

        pub(super) fn submodule_file_count(&self) -> usize {
            self.submodule_file_count
        }

        pub(super) fn renamed_file_count(&self) -> usize {
            self.renamed_file_count
        }

        pub(super) fn pure_rename_file_count(&self) -> usize {
            self.pure_rename_file_count
        }

        pub(super) fn pure_rename_paths(&self) -> Vec<PathBuf> {
            self.pure_rename_paths.clone()
        }

        pub(super) fn renames(&self) -> Vec<(PathBuf, PathBuf)> {
            self.renames.clone()
        }

        pub(super) fn copy_destination_paths(&self) -> Vec<PathBuf> {
            self.copy_destination_paths.clone()
        }

        /// Ordinary changed-line payloads recorded so far (#2398).
        pub(super) fn changed_line_count(&self) -> usize {
            self.changed_line_count
        }

        /// Paths whose raw line-1 diff text carried a UTF-8 BOM (#4959).
        pub(super) fn raw_line1_bom_paths(&self) -> Vec<PathBuf> {
            self.raw_line1_bom_paths.clone()
        }

        /// File sections that parsed a textual header but closed without a
        /// validated hunk body (#4375).
        pub(super) fn truncated_file_sections(&self) -> usize {
            self.truncated_file_sections
        }

        /// Close the currently open file section's truncation accounting
        /// (#4375): a section that awaited a hunk body and never received a
        /// validated one counts as truncated. Called at a new file boundary,
        /// when a new textual header opens the next section, and at end of
        /// stream.
        pub(super) fn close_file_section_accounting(&mut self) {
            if self.current_section_awaits_body && !self.current_section_has_body {
                self.truncated_file_sections = self.truncated_file_sections.saturating_add(1);
            }
            self.current_section_awaits_body = false;
            self.current_section_has_body = false;
        }

        /// Mark the currently open section as having produced a validated
        /// hunk body line (#4375). `@@` headers and unprefixed malformed
        /// lines must not reach this.
        fn mark_section_body_seen(&mut self) {
            self.current_section_has_body = true;
        }

        /// Advance line coordinates for a line the parser deliberately skipped,
        /// so lines after a quarantined region keep honest numbers.
        fn advance_quarantined_line(&mut self, side: Option<ConflictSide>) {
            match side {
                Some(ConflictSide::Added) => match self.new_line.checked_add(1) {
                    Some(next) => self.new_line = next,
                    None => self.close_hunk(),
                },
                Some(ConflictSide::Removed) => match self.old_line.checked_add(1) {
                    Some(next) => self.old_line = next,
                    None => self.close_hunk(),
                },
                Some(ConflictSide::Context) => self.advance_quarantined_line(None),
                None => match (self.old_line.checked_add(1), self.new_line.checked_add(1)) {
                    (Some(old), Some(new)) => {
                        self.old_line = old;
                        self.new_line = new;
                    }
                    _ => self.close_hunk(),
                },
            }
        }

        /// Typed record of every region this parser refused to read as ordinary
        /// source. Deterministic: both maps are ordered by path.
        pub(super) fn limitations(&self) -> Vec<AnalysisLimitation> {
            let combined = self.combined_hunks.iter().map(|(path, count)| {
                (
                    AnalysisLimitationKind::CombinedHunkUnsupported,
                    AnalysisRecoveryKind::UseTwoWayDiff,
                    "An n-way merge hunk carries one prefix column per parent, so its body is not read as ordinary source. Re-run against a two-way diff of the merge result to analyze these lines.",
                    path,
                    *count,
                )
            });
            let conflicts = self.conflict_regions.iter().map(|(path, count)| {
                (
                    AnalysisLimitationKind::UnresolvedConflictMarkers,
                    AnalysisRecoveryKind::ResolveConflicts,
                    "A conflict region holds two rival source states rather than one changed program, so its lines are not read as changes. Resolve the conflict and re-run to analyze these lines.",
                    path,
                    *count,
                )
            });
            let malformed = self.malformed_hunks.iter().map(|(path, count)| {
                (
                    AnalysisLimitationKind::MalformedDiff,
                    AnalysisRecoveryKind::Retry,
                    "A two-way hunk has invalid ranges or its body does not match the declared old/new line counts. Obtain the complete valid unified diff and re-run; retained changed lines are advisory only.",
                    path,
                    *count,
                )
            });

            let repeated_paths: Vec<Option<PathBuf>> = self
                .repeated_section_paths
                .iter()
                .cloned()
                .map(Some)
                .collect();
            let repeated = repeated_paths.iter().map(|path| {
                // A per-file scope limitation, not `MalformedDiff`: the
                // pipeline keeps it only for an analyzed language, so a
                // README edited in two commits of a series stays harmless.
                (
                    AnalysisLimitationKind::LanguageScopeUnsupported,
                    AnalysisRecoveryKind::UseTwoWayDiff,
                    "This patch changes the file in more than one section (a `git format-patch` series or `git log -p` output), so its line numbers describe different versions of the file and none of its lines are read. Analyze one diff of the whole change instead: `git diff <base>...HEAD`, or `ripr check --base <base>`.",
                    path,
                    1_u64,
                )
            });

            combined
                .chain(conflicts)
                .chain(malformed)
                .chain(repeated)
                .filter_map(|(kind, recovery_kind, detail, path, count)| {
                    let Ok(recovery) = AnalysisRecovery::new(recovery_kind, detail) else {
                        return None;
                    };
                    let mut limitation =
                        AnalysisLimitation::new(kind, AnalysisStage::DiffParse, recovery);
                    // A path or count the typed contract rejects must not delete
                    // the limitation itself: an unattributed limitation is still
                    // honest, a dropped one is not.
                    if let Some(path) = path
                        && let Ok(located) = limitation.clone().with_path(path.to_string_lossy())
                    {
                        limitation = located;
                    }
                    if let Ok(counted) = limitation.clone().with_affected_items(count) {
                        limitation = counted;
                    }
                    Some(limitation)
                })
                .collect()
        }

        pub(super) fn handle_rename_metadata(
            &mut self,
            raw: &str,
            files: &mut BTreeMap<PathBuf, ChangedFile>,
        ) -> bool {
            if self.in_hunk || self.combined_quarantine {
                return false;
            }
            // #15103: rename or copy metadata means the header's two tokens
            // are two real paths, not one path under mnemonic prefixes.
            if ["similarity index ", "rename from ", "copy from "]
                .iter()
                .any(|prefix| raw.starts_with(prefix))
                && let Some(sides) = self.section_mnemonic_sides.take()
            {
                self.section_old_path = parse_git_old_path(sides.raw_header());
                self.section_git_header = Some(sides.raw_header().to_owned());
            }
            if let Some(percent) = raw.strip_prefix("similarity index ") {
                let value = percent
                    .trim()
                    .strip_suffix('%')
                    .and_then(|value| value.parse::<u8>().ok());
                self.rename_section = value.is_some_and(|value| value <= 100);
                self.pure_rename_section = value == Some(100);
                return self.rename_section;
            }
            if let Some(name) = raw
                .strip_prefix("rename from ")
                .or_else(|| raw.strip_prefix("copy from "))
            {
                self.section_moved_from = Some(name.to_owned());
            }
            if let Some(name) = raw
                .strip_prefix("rename to ")
                .or_else(|| raw.strip_prefix("copy to "))
            {
                self.section_noprefix_sides = self
                    .section_git_header
                    .as_deref()
                    .zip(self.section_moved_from.as_deref())
                    .and_then(|(header, old)| NoPrefixSides::of_moved(header, old, name));
            }
            if raw.starts_with("rename from ") {
                self.rename_from_path = parse_rename_from_path(raw);
                return true;
            }
            if let Some(path) = parse_rename_to_path(raw) {
                let valid_rename_pair = self
                    .section_git_header
                    .as_deref()
                    .zip(self.rename_from_path.as_deref())
                    .is_some_and(|(header, old)| git_header_matches_rename(header, old, &path));
                if self.rename_section && valid_rename_pair {
                    self.section_old_path = self.rename_from_path.clone();
                    if let Some(old) = self.rename_from_path.clone() {
                        self.note_repeated_section(&old);
                    }
                    self.note_repeated_section(&path);
                }
                if self.rename_section && !self.rename_counted && valid_rename_pair {
                    self.renamed_file_count = self.renamed_file_count.saturating_add(1);
                    self.rename_counted = true;
                    if let Some(old) = self.rename_from_path.clone() {
                        self.renames.push((old, path.clone()));
                    }
                    if self.pure_rename_section && !self.pure_rename_counted {
                        self.pure_rename_file_count = self.pure_rename_file_count.saturating_add(1);
                        self.pure_rename_paths.push(path.clone());
                        self.pure_rename_counted = true;
                    }
                }
                if self.pure_rename_section && !valid_rename_pair {
                    self.current_path = None;
                    return true;
                }
                self.current_path = Some(path.clone());
                files.entry(path.clone()).or_insert_with(|| ChangedFile {
                    path,
                    ..ChangedFile::default()
                });
                return true;
            }
            self.handle_copy_metadata(raw, files)
        }

        /// #15121: `copy from`/`copy to` under a `similarity index` line. The
        /// destination is registered as a changed file even when the section
        /// carries no hunk, and recorded as a copy destination only when the
        /// header and both lines name the same pair of paths.
        fn handle_copy_metadata(
            &mut self,
            raw: &str,
            files: &mut BTreeMap<PathBuf, ChangedFile>,
        ) -> bool {
            if raw.starts_with("copy from ") {
                self.copy_from_path = parse_copy_from_path(raw);
                return true;
            }
            let Some(path) = parse_copy_to_path(raw) else {
                return false;
            };
            let valid_copy_pair = self.rename_section
                && self
                    .section_git_header
                    .as_deref()
                    .zip(self.copy_from_path.as_deref())
                    .is_some_and(|(header, old)| git_header_matches_rename(header, old, &path));
            if valid_copy_pair {
                self.note_repeated_section(&path);
                if !self.copy_destination_paths.contains(&path) {
                    self.copy_destination_paths.push(path.clone());
                }
                self.current_path = Some(path.clone());
                files.entry(path.clone()).or_insert_with(|| ChangedFile {
                    path,
                    ..ChangedFile::default()
                });
            }
            true
        }

        pub(super) fn handle_submodule_mode(&mut self, raw: &str) -> bool {
            if self.in_hunk {
                return false;
            }
            if matches!(raw, "new file mode 160000" | "deleted file mode 160000") {
                self.submodule_section = true;
                self.deletion_section = raw == "deleted file mode 160000";
                return true;
            }
            false
        }

        /// Mark a symlink section from its mode or index header. This only
        /// observes: `deleted file mode` must still reach the deletion
        /// accounting in `register_path_marker`.
        pub(super) fn note_symlink_header(&mut self, raw: &str) {
            if self.in_hunk {
                return;
            }
            let is_symlink = match raw
                .strip_prefix("new file mode ")
                .or_else(|| raw.strip_prefix("deleted file mode "))
            {
                Some(mode) => mode == "120000",
                None => {
                    let mut fields = raw.split_whitespace();
                    fields.next() == Some("index")
                        && fields.next().is_some_and(|range| range.contains(".."))
                        && fields.next() == Some("120000")
                        && fields.next().is_none()
                }
            };
            if is_symlink {
                self.symlink_section = true;
            }
            let mut fields = raw.split_whitespace();
            let is_regular = raw
                .strip_prefix("new file mode ")
                .or_else(|| raw.strip_prefix("deleted file mode "))
                .is_some_and(|mode| matches!(mode, "100644" | "100755"))
                || (fields.next() == Some("index")
                    && fields.next().is_some_and(|range| range.contains(".."))
                    && matches!(fields.next(), Some("100644" | "100755")));
            if is_regular {
                self.regular_file_section = true;
            }
        }

        /// A submodule whose working tree is dirty diffs as `Subproject commit
        /// <sha>-dirty` with no `160000` mode or index header, so the header
        /// handlers never see a gitlink. The hunk body is the only evidence:
        /// count it once so the section is disclosed as a skipped submodule
        /// instead of being reported as a non-source file.
        fn note_unheadered_gitlink(&mut self, raw: &str) {
            let gitlink_body = |prefix: char| {
                raw.strip_prefix(prefix)
                    .map(str::trim_end)
                    .and_then(|body| body.strip_prefix("Subproject commit "))
                    .is_some_and(|sha| {
                        let sha = sha.strip_suffix("-dirty").unwrap_or(sha);
                        sha.len() >= 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
                    })
            };
            // Only an immediate `-`/`+` pair of gitlink lines in a section no
            // header called a regular file: a document that quotes one commit
            // line, or one that appears in a regular-file diff, is prose.
            let removal = gitlink_body('-');
            let replaced = self.gitlink_removal_pending && gitlink_body('+');
            self.gitlink_removal_pending = removal;
            if replaced && !self.submodule_section && !self.regular_file_section {
                self.submodule_section = true;
                self.current_section_awaits_body = false;
                if !self.submodule_counted {
                    self.submodule_file_count = self.submodule_file_count.saturating_add(1);
                    self.submodule_counted = true;
                }
            }
        }

        pub(super) fn handle_submodule_index(&mut self, raw: &str) -> bool {
            if self.in_hunk {
                return false;
            }
            if let Some((old, _)) = raw
                .strip_prefix("index ")
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|range| range.split_once(".."))
                && !old.is_empty()
                && old.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                self.section_index_old_blob = Some(old.to_ascii_lowercase());
            }
            let mut fields = raw.split_whitespace();
            let is_gitlink = fields.next() == Some("index")
                && fields.next().is_some_and(|range| range.contains(".."))
                && fields.next() == Some("160000")
                && fields.next().is_none();
            if is_gitlink {
                self.submodule_section = true;
            }
            is_gitlink
        }

        fn record_deleted_file_if_ready(&mut self) {
            if self.deletion_section
                && !self.deletion_counted
                && let Some(path) = self.section_old_path.clone()
            {
                self.deleted_file_count = self.deleted_file_count.saturating_add(1);
                self.deleted_paths.push(path);
                self.deletion_counted = true;
            }
        }

        pub(super) fn record_binary_deletion(&mut self, raw: &str) {
            if raw.starts_with("Binary files ") && raw.ends_with(" and /dev/null differ") {
                self.deletion_section = true;
                self.record_deleted_file_if_ready();
            }
        }

        /// #15324: record the section's path for a binary sentinel that is
        /// not a deletion. A rename or copy destination comes from its
        /// metadata (`current_path`); otherwise the header names the path,
        /// already decoded and stripped of its side prefixes.
        pub(super) fn record_binary_section(&mut self, raw: &str) {
            if raw.ends_with(" and /dev/null differ") || self.deletion_section {
                return;
            }
            let path = self
                .current_path
                .clone()
                .or_else(|| self.section_old_path.clone())
                .or_else(|| {
                    // #15665: a `--no-prefix` section has no `a/` identity.
                    self.section_git_header
                        .as_deref()
                        .and_then(|header| parse_prefixless_binary_path(header, raw))
                });
            if let Some(path) = path
                && self.binary_path_set.insert(path.clone())
            {
                self.binary_paths.push(path);
            }
        }

        /// Close the current hunk without consuming a line.  Called by the
        /// outer loop when it detects a plain-diff file-section boundary while
        /// a hunk is still open (RANK-2 fix).
        pub(super) fn close_hunk(&mut self) {
            if let Some(remaining) = self.remaining_hunk_lines.take()
                && remaining != (0, 0)
            {
                self.record_malformed_hunk();
            }
            self.in_hunk = false;
            // A plain-diff file boundary also ends a symlink section; git's
            // own sections reset it at `diff --git` (#4594 review).
            self.symlink_section = false;
            self.saw_old_path_marker = false;
            self.conflict_region = None;
        }

        fn record_malformed_hunk(&mut self) {
            let path = self
                .current_path
                .clone()
                .or_else(|| self.section_old_path.clone());
            let count = self.malformed_hunks.entry(path).or_insert(0);
            *count = count.saturating_add(1);
        }

        /// #15268: a section that opens on a path whose hunk lines were
        /// recorded before a commit boundary describes a different version of
        /// that file.
        fn note_repeated_section(&mut self, path: &Path) {
            if self.edited_before_commit_boundary.contains(path) {
                self.repeated_section_paths.insert(path.to_path_buf());
            }
            // A creation section (old blob all zeros) after a deletion of the
            // same path is one diff's type change (file <-> symlink), not a
            // later commit.
            let Some(blob) = self
                .section_index_old_blob
                .clone()
                .filter(|blob| !blob.bytes().all(|byte| byte == b'0'))
            else {
                return;
            };
            match self.first_index_old_blob.get(path) {
                // Abbreviations of one id may differ in length.
                Some(first) if !first.starts_with(&blob) && !blob.starts_with(first.as_str()) => {
                    self.repeated_section_paths.insert(path.to_path_buf());
                }
                Some(_) => {}
                None => {
                    self.first_index_old_blob.insert(path.to_path_buf(), blob);
                }
            }
        }

        /// A commit boundary: every path edited so far belongs to an earlier
        /// version of the tree than any section that follows.
        fn note_commit_boundary(&mut self) {
            self.edited_before_commit_boundary
                .extend(self.edited_since_commit_boundary.drain(..));
        }

        /// Paths whose lines came from more than one file section (#15268).
        pub(super) fn repeated_section_paths(&self) -> &std::collections::BTreeSet<PathBuf> {
            &self.repeated_section_paths
        }

        fn account_hunk_line(&mut self, raw: &str) {
            let Some((old, new)) = self.remaining_hunk_lines else {
                return;
            };
            let Some(kind) = BodyKind::of(raw) else {
                return;
            };
            match hunk_account((old, new), kind) {
                Some(remaining) => self.remaining_hunk_lines = Some(remaining),
                None => {
                    self.record_malformed_hunk();
                    // One record per malformed hunk; keep its earlier lines as
                    // advisory evidence rather than discarding parsed changes.
                    self.remaining_hunk_lines = None;
                }
            }
        }

        pub(super) fn close_combined_quarantine(&mut self) {
            self.combined_quarantine = false;
            self.current_path = None;
            self.in_hunk = false;
            self.saw_old_path_marker = false;
            self.conflict_region = None;
        }

        pub(super) fn register_path_marker(
            &mut self,
            raw: &str,
            files: &mut BTreeMap<PathBuf, ChangedFile>,
        ) -> bool {
            // While a combined hunk body is quarantined its prefix columns can
            // mimic a `--- `/`+++ ` file marker (`--` parent columns plus text).
            // Ignoring them here keeps the quarantined body from re-pointing
            // `current_path` at a file it does not describe (#2828).
            if self.in_hunk || self.combined_quarantine {
                return false;
            }

            if raw.starts_with("deleted file mode ") {
                self.deletion_section = true;
                self.record_deleted_file_if_ready();
                // #15268: an emptied file deletes with no `---`/`+++` pair.
                if let Some(old) = self.section_old_path.clone() {
                    self.note_repeated_section(&old);
                }
                return true;
            }

            let respelled = self
                .section_mnemonic_sides
                .as_ref()
                .map(|sides| sides.canonical_marker(raw).into_owned())
                .or_else(|| {
                    self.section_noprefix_sides
                        .as_ref()
                        .map(|sides| sides.canonical_marker(raw).into_owned())
                });
            let raw = respelled.as_deref().unwrap_or(raw);
            // The section's new-path marker ends its marker pair: a later
            // plain section in the same stream names its own paths.
            if raw.starts_with("+++ ") {
                self.section_mnemonic_sides = None;
                self.section_noprefix_sides = None;
            }
            if parse_old_path_marker(raw) {
                self.saw_old_path_marker = true;
                self.section_old_path = parse_old_path_for_confinement(raw);
                self.section_old_marker = Some(raw.to_owned());
                self.submodule_new_file = raw == "--- /dev/null";
                self.record_deleted_file_if_ready();
                if self.submodule_section
                    && self.deletion_section
                    && !self.submodule_counted
                    && self.section_old_path.is_some()
                {
                    self.submodule_file_count = self.submodule_file_count.saturating_add(1);
                    self.submodule_counted = true;
                }
                return true;
            }

            // A `diff --git` section is decided by its header instead.
            let one_name = self
                .section_old_marker
                .as_deref()
                .filter(|_| self.saw_old_path_marker && self.section_git_header.is_none())
                .and_then(|old| parse_one_name_marker_pair(old, raw));
            if one_name.is_some() {
                self.section_old_path = one_name.clone();
            }

            let Some(path) = one_name.or_else(|| parse_new_path_marker(raw)) else {
                if self.saw_old_path_marker && is_dev_null_new_path_marker(raw) {
                    if self.symlink_section
                        && let Some(old) = self.section_old_path.clone()
                    {
                        // A deleted symlink has no new path; count it by its
                        // old path so a type change's link half is disclosed.
                        self.symlink_paths.insert(old);
                    }
                    self.deletion_section = true;
                    self.record_deleted_file_if_ready();
                    if let Some(old) = self.section_old_path.clone() {
                        self.note_repeated_section(&old);
                    }
                }
                // A syntactically valid `+++` marker whose path was rejected
                // by confinement (or `/dev/null`): consume the marker and
                // clear the current file so the following hunk lines cannot
                // be mis-attributed to the previous file. consume_hunk_line
                // ignores hunk lines while current_path is None (#2099).
                if is_new_path_marker(raw) {
                    self.current_path = None;
                    self.saw_old_path_marker = false;
                    return true;
                }
                return false;
            };
            if self.symlink_section {
                // A symlink is not source: registering its path would count
                // it as a changed file and admit the link into indexing
                // (#4577, #4594 review). Its hunk lines are skipped too.
                self.symlink_paths.insert(path);
                self.current_path = None;
                self.saw_old_path_marker = false;
                return true;
            }
            if self.submodule_section
                && !self.submodule_counted
                && (self.submodule_new_file || self.section_old_path.as_ref() == Some(&path))
            {
                self.submodule_file_count = self.submodule_file_count.saturating_add(1);
                self.submodule_counted = true;
            }
            if self.current_path.is_none() || self.saw_old_path_marker {
                self.note_repeated_section(&path);
                self.current_path = Some(path.clone());
                // #4375: this is the one registration site that proves a
                // textual file section opened and a hunk body was expected
                // next. Rename and gitlink metadata register elsewhere, so
                // hunkless-but-valid git sections never open a debt here.
                // A submodule gitlink section also registers through this
                // marker but is valid without a hunk, so it opens no body
                // debt; a plain source section does. Opening a section also
                // closes the previous one, so a complete hunk in an earlier
                // file cannot mask this section's missing body.
                self.close_file_section_accounting();
                self.current_section_awaits_body = !self.submodule_section;
                self.current_section_has_body = false;
                files.entry(path.clone()).or_insert_with(|| ChangedFile {
                    path,
                    ..ChangedFile::default()
                });
            }
            self.saw_old_path_marker = false;
            true
        }

        pub(super) fn handle_diff_boundary(&mut self, raw: &str) -> bool {
            // Recognise every form of `git diff` file-section boundary:
            //   diff --git a/x b/x      (the common two-way diff)
            //   diff --cc a/x b/x       (combined diff for a merge commit)
            //   diff --combined a/x b/x (explicit --combined flag)
            // Without the `--cc`/`--combined` cases, a merge-commit diff would
            // fall through: the `diff ` prefix is consumed by no handler, the
            // following `--- `/`+++ ` markers may be mis-attributed to the
            // previous file, and the parser silently produces zero or wrong
            // probes for the merge. Treat all three as the same boundary so
            // the parser closes any open hunk and resets file context.
            let is_boundary = raw.strip_prefix("diff --").is_some_and(|rest| {
                rest.starts_with("git ") || rest.starts_with("cc ") || rest.starts_with("combined ")
            });
            if !is_boundary {
                return false;
            }
            // A file boundary closes a hunk that was still open (RANK-2):
            // lines it promised but never delivered are malformed. #4375: the
            // boundary also closes the previous section's truncation
            // accounting; if the section owed a hunk body and never received
            // one, it counts as truncated even when other sections parsed
            // completely.
            self.close_hunk();
            self.close_file_section_accounting();
            self.close_git_section_kind();
            self.git_section_open = true;
            self.current_path = None;
            self.in_hunk = false;
            self.saw_old_path_marker = false;
            self.section_mnemonic_sides = MnemonicSides::of_header(raw);
            let header = self
                .section_mnemonic_sides
                .as_ref()
                .map_or(raw, MnemonicSides::canonical_header);
            self.section_old_path = parse_git_old_path(header);
            self.section_git_header = header.starts_with("diff --git ").then(|| header.to_owned());
            self.section_noprefix_sides = NoPrefixSides::of_header(raw);
            if let Some(sides) = &self.section_noprefix_sides {
                self.section_old_path = parse_unstripped_path(sides.old_token());
            }
            self.section_moved_from = None;
            self.section_index_old_blob = None;
            self.deletion_section = false;
            self.deletion_counted = false;
            self.submodule_section = false;
            self.regular_file_section = false;
            self.gitlink_removal_pending = false;
            self.submodule_counted = false;
            self.submodule_new_file = false;
            self.symlink_section = false;
            self.rename_section = false;
            self.pure_rename_section = false;
            self.rename_from_path = None;
            self.rename_counted = false;
            self.pure_rename_counted = false;
            self.combined_quarantine = false;
            self.conflict_region = None;
            self.copy_from_path = None;
            true
        }

        pub(super) fn handle_hunk_header(&mut self, raw: &str) -> bool {
            if !raw.starts_with("@@") {
                return false;
            }
            // A conflict region is a property of the file, not of one hunk:
            // a zero-context diff (`-U0`, which the live loader uses) splits
            // `<<<<<<<` from `=======`/`>>>>>>>` across hunks whenever the
            // lines between them equal the base. Keep the quarantine open
            // across `@@` headers so the later lines of the region are not
            // read as ordinary changes; file boundaries still close it.
            let open_region = self.conflict_region;
            self.close_hunk();
            self.saw_old_path_marker = false;
            self.conflict_region = open_region;
            // #4375: an `@@` header alone is not body evidence. The section's
            // body debt is only answered by a validated body line, so a
            // stream that ends here — or after an unprefixed malformed line —
            // stays distinguishable from a section that parsed.

            // An n-way hunk header (`@@@` for a two-parent merge, `@@@@` for an
            // octopus) carries one prefix column per parent, so its body cannot
            // be read with the two-way `+`/`-` rules. Previously the coordinate
            // parse simply failed, `in_hunk` went false, and the body vanished
            // with no record - indistinguishable from a supported file with no
            // changed lines. Quarantine it and record why (#2828).
            if raw.chars().take_while(|c| *c == '@').count() > 2 {
                self.in_hunk = false;
                self.combined_quarantine = true;
                // #4375: a quarantined combined hunk is validated hunk
                // content the parser deliberately refused to read, carrying
                // its own typed limitation. It answers the section's body
                // debt, so a complete combined section (which does carry
                // `--- `/`+++ ` markers) is never also claimed as truncated.
                self.mark_section_body_seen();
                let path = self
                    .current_path
                    .clone()
                    .or_else(|| self.section_old_path.clone());
                let count = self.combined_hunks.entry(path).or_insert(0);
                *count = count.saturating_add(1);
                return true;
            }
            self.combined_quarantine = false;
            if let Some(header) = parse_hunk_header(raw) {
                // Overflow guard: if either start coordinate is at usize::MAX,
                // the counter cannot advance and every line in this hunk would
                // be tagged with a meaningless line number. usize::MAX is never
                // a real source line, and downstream consumers (classifier,
                // probe generator) trust `line` unconditionally — emitting a
                // probe at usize::MAX produces a finding that points nowhere.
                // Drop the entire hunk (including the first line) by refusing
                // to enter it. The earlier fail-closed variant recorded the
                // first line at usize::MAX and then closed; this stricter
                // variant drops even that first line, because usize::MAX is
                // not an honest coordinate for any line. See the post-merge
                // review of #2050.
                if header.old_start == usize::MAX || header.new_start == usize::MAX {
                    self.record_malformed_hunk();
                    self.in_hunk = false;
                    return true;
                }
                self.old_line = header.old_start;
                self.new_line = header.new_start;
                self.hunk_new_side_empty = header.new_count == 0;
                self.remaining_hunk_lines = Some((header.old_count, header.new_count));
                self.in_hunk = true;
            } else {
                self.record_malformed_hunk();
                self.in_hunk = false;
            }
            true
        }

        /// Detect the `Binary files a/x and b/x differ` sentinel git emits in
        /// place of a textual hunk when a file's bytes differ but cannot be
        /// shown as text. Returns `true` (and closes any open hunk) so the
        /// caller advances past the line; `false` otherwise.
        pub(super) fn handle_binary_files_sentinel(&mut self, raw: &str) -> bool {
            // `Binary files ` is git's literal prefix; the full line shape is:
            //   Binary files a/<path> and b/<path> differ
            //   Binary files a/<path> and /dev/null differ
            //   Binary files /dev/null and b/<path> differ
            // We do not try to register the path: ripr cannot extract line
            // probes from a binary blob, so the file is correctly treated as
            // having no changed lines. We only need to ensure that any open
            // hunk is closed so a later textual section is not mis-attributed.
            if !raw.starts_with("Binary files ") || !raw.ends_with(" differ") {
                return false;
            }
            self.close_hunk();
            self.saw_old_path_marker = false;
            // #4375: the sentinel is git's answer for a textual section whose
            // content is binary — valid without any hunk body, so the section
            // owes no body debt to the truncation gate.
            self.current_section_awaits_body = false;
            true
        }

        pub(super) fn consume_hunk_line(
            &mut self,
            raw: &str,
            files: &mut BTreeMap<PathBuf, ChangedFile>,
        ) {
            if !self.in_hunk {
                if is_mail_patch_boundary(raw) || is_log_commit_header(raw) {
                    self.note_commit_boundary();
                }
                self.saw_old_path_marker = false;
                return;
            }
            // A hunk whose declared counts are delivered owes no more body
            // (#14072). An empty line here is padding after the patch, not a
            // context line with its space stripped, and git's mail separators
            // end the patch text: `git format-patch` closes each message with
            // a `-- ` signature and opens the next with an mbox `From ` line.
            // Charging those as body refused a valid diff as malformed and
            // recorded mail text as changed source. Any other `+`/`-`/context
            // line past the counts is still excess and stays malformed.
            if self.remaining_hunk_lines == Some((0, 0)) {
                if raw.is_empty() {
                    return;
                }
                // `git log -p` opens each commit with a `commit <id>` header;
                // like the mbox line it ends the previous commit's patch.
                if is_mail_patch_boundary(raw) || is_log_commit_header(raw) {
                    self.close_hunk();
                    self.note_commit_boundary();
                    return;
                }
            }
            self.account_hunk_line(raw);
            if raw.starts_with("\\ No newline at end of file") {
                return;
            }

            // Coordinates do not move between here and the use of `step` below:
            // every branch that advances them (the conflict quarantine)
            // returns first.
            let step = BodyKind::of(raw).map(|kind| {
                hunk_step(self.old_line, self.new_line, self.hunk_new_side_empty, kind)
            });
            if step == Some(HunkStep::Refused) {
                return;
            }

            let Some(path) = self.current_path.clone() else {
                return;
            };
            let Some(file) = files.get_mut(&path) else {
                return;
            };
            // After the lookup so a section the scope dropped is not counted.
            self.note_unheadered_gitlink(raw);

            // Unresolved conflict markers describe two rival source states, not
            // one changed program. Emitting their lines as ordinary changes
            // invents behavior that exists in neither parent, so quarantine the
            // region and record it instead (#2828). Coordinates still advance so
            // that lines after a quarantined region keep honest line numbers.
            let side = match raw.as_bytes().first() {
                Some(b'+') => Some(ConflictSide::Added),
                Some(b'-') => Some(ConflictSide::Removed),
                Some(b' ') => Some(ConflictSide::Context),
                _ => None,
            };
            let payload = if side.is_some() { &raw[1..] } else { raw };

            match (self.conflict_region, side) {
                (Some(open_side), _) => {
                    let closes = side == Some(open_side) && is_conflict_marker(payload, ">>>>>>>");
                    if closes {
                        self.conflict_region = None;
                    }
                    // #4375: a quarantined conflict line is validated hunk
                    // content the parser deliberately refused to read as
                    // source; it answers the section's body debt, and the
                    // typed conflict limitation carries the evidence onward.
                    self.mark_section_body_seen();
                    self.advance_quarantined_line(side);
                    return;
                }
                (None, Some(open_side)) if is_conflict_marker(payload, "<<<<<<<") => {
                    self.mark_section_body_seen();
                    self.conflict_region = Some(open_side);
                    let count = self.conflict_regions.entry(Some(path.clone())).or_insert(0);
                    *count = count.saturating_add(1);
                    self.advance_quarantined_line(side);
                    return;
                }
                _ => {}
            }

            // #4375: only a validated body form answers the section's hunk
            // debt. `+`/`-`/context/empty are the forms recorded or advanced
            // below; quarantined conflict lines above are validated content
            // with their own typed limitation. Anything else — notably an
            // unprefixed malformed line after an `@@` header — is silently
            // ignored by this parser and must not read as a parsed hunk, or
            // a header-plus-garbage stream would project a complete
            // zero-change outcome again.
            let validated_body =
                matches!(raw.as_bytes().first(), Some(b'+') | Some(b'-') | Some(b' '))
                    || raw.is_empty();
            if validated_body {
                self.mark_section_body_seen();
            }

            // A file's first recorded line queues it for the next commit
            // boundary; a file that already holds lines is queued or noted.
            if file.added_lines.is_empty()
                && file.removed_lines.is_empty()
                && matches!(
                    step,
                    Some(HunkStep::Added { .. } | HunkStep::Removed { .. })
                )
            {
                self.edited_since_commit_boundary.push(path.clone());
            }

            // `Added`/`Removed` steps come only from a `+`/`-` first byte, so
            // the payload after that one ASCII byte is the line's text.
            match step {
                Some(HunkStep::Added { line, next_new }) => {
                    let (text, raw_line1_bom) = source_line_text(line, &raw[1..]);
                    if raw_line1_bom && !self.raw_line1_bom_paths.contains(&path) {
                        self.raw_line1_bom_paths.push(path.clone());
                    }
                    file.added_lines.push(ChangedLine {
                        line,
                        new_side_line: line,
                        text,
                    });
                    self.changed_line_count = self.changed_line_count.saturating_add(1);
                    self.new_line = next_new;
                }
                Some(HunkStep::Removed {
                    line,
                    new_side_line,
                    next_old,
                }) => {
                    // RANK-1 fix: record both the old-side line (`line`) and
                    // the current new-side position (`new_side_line`). When an
                    // earlier hunk has a non-zero net line-delta,
                    // `line != new_side_line`. Callers that build a
                    // SourceLocation pointing into the NEW file MUST use
                    // `new_side_line`; using `line` (the old-side counter)
                    // would target the wrong position in the new file.
                    let (text, raw_line1_bom) = source_line_text(line, &raw[1..]);
                    if raw_line1_bom && !self.raw_line1_bom_paths.contains(&path) {
                        self.raw_line1_bom_paths.push(path.clone());
                    }
                    file.removed_lines.push(ChangedLine {
                        line,
                        new_side_line,
                        text,
                    });
                    self.changed_line_count = self.changed_line_count.saturating_add(1);
                    self.old_line = next_old;
                }
                Some(HunkStep::Context { next_old, next_new }) => {
                    self.old_line = next_old;
                    self.new_line = next_new;
                }
                // A malformed excess body can exhaust even a valid header's
                // counter. Refuse that coordinate before emitting the line.
                Some(HunkStep::Exhausted) => self.close_hunk(),
                Some(HunkStep::Refused) | None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests;
