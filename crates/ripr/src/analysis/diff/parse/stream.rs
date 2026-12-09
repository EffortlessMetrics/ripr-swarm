use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::path::{Path, PathBuf};

use crate::core_error::CoreError;

use super::{
    ChangedFile, DIFF_CHANGED_LINE_LIMIT_ENV, DIFF_FILE_LIMIT_ENV, MAX_DIFF_PATH_COMPONENTS,
    ParsedDiff, is_new_path_marker, parse_old_path_marker, parser_state,
    path_marker_exceeds_depth_bound,
};

#[cfg(test)]
use super::DEFAULT_DIFF_CHANGED_LINE_LIMIT;

/// How many scoped-out paths the parse keeps by name for the disclosure; the
/// total comes from the distinct-path set.
const OUT_OF_SCOPE_SAMPLE: usize = 3;

/// Files the operator's scope removed during the parse (#9331). Counted by
/// distinct path but never held as sections, so they neither trip the
/// file-count bound nor keep hunk bodies in memory.
#[derive(Default)]
struct OutOfScopeTally {
    seen: BTreeSet<PathBuf>,
    sample: Vec<PathBuf>,
}

impl OutOfScopeTally {
    fn record(&mut self, path: &Path) {
        // A rename's metadata and its `+++` header register the same path, and
        // a hand-supplied patch may repeat a path non-adjacently; the set makes
        // the total a count of files, as it is for the files the parse keeps.
        if !self.seen.insert(path.to_path_buf()) {
            return;
        }
        if self.sample.len() < OUT_OF_SCOPE_SAMPLE {
            self.sample.push(path.to_path_buf());
        }
    }

    fn count(&self) -> usize {
        self.seen.len()
    }
}

pub(super) fn parse_unbounded(input: &str) -> ParsedDiff {
    match parse_lines(
        input.lines(),
        |_| true,
        |_| Ok::<(), Infallible>(()),
        |_| Ok::<(), Infallible>(()),
        |_| Ok::<(), Infallible>(()),
    ) {
        Ok(parsed) => parsed,
        Err(never) => match never {},
    }
}

#[cfg(test)]
pub(super) fn parse_bounded_lines<'a>(
    lines: impl Iterator<Item = &'a str>,
    limit: usize,
) -> Result<ParsedDiff, CoreError> {
    parse_bounded_lines_scoped(lines, limit, DEFAULT_DIFF_CHANGED_LINE_LIMIT, |_| true)
}

/// `keep` is the operator's `--path`/`--exclude` scope: a section it rejects
/// is dropped as soon as its path registers, before the file-count bound
/// sees it, and is tallied on the result so the caller can still disclose it.
pub(super) fn parse_bounded_lines_scoped<'a>(
    lines: impl Iterator<Item = &'a str>,
    limit: usize,
    line_limit: usize,
    keep: impl Fn(&Path) -> bool,
) -> Result<ParsedDiff, CoreError> {
    parse_lines(
        lines,
        keep,
        |count| {
            if count <= limit {
                return Ok(());
            }
            Err(format!(
                "diff_scope_oversized: at least {count} changed files exceed the \
                 {DIFF_FILE_LIMIT_ENV} limit ({limit}); parsing stopped before the \
                 remaining file bodies and analysis was not run. Repair route: reduce \
                 the diff scope, split the extraction PR, run a narrower diff, or \
                 raise the limit via {DIFF_FILE_LIMIT_ENV}=<number>."
            )
            .into())
        },
        |count| {
            if count <= line_limit {
                return Ok(());
            }
            Err(format!(
                "diff_scope_oversized: at least {count} changed lines exceed the \
                 {DIFF_CHANGED_LINE_LIMIT_ENV} limit ({line_limit}); parsing stopped \
                 before the remaining diff lines and analysis was not run. Repair \
                 route: reduce the diff scope, split the extraction PR, run a \
                 narrower diff, or raise the limit via \
                 {DIFF_CHANGED_LINE_LIMIT_ENV}=<number>. To analyze a subset, pass \
                 `--path <glob>` and/or `--exclude <glob>` (for example \
                 `--exclude '.venv/**'` for a committed virtualenv) to `ripr check` \
                 (repeatable, repository-relative; files left out are reported as \
                 not analyzed)."
            )
            .into())
        },
        |raw| {
            if !path_marker_exceeds_depth_bound(raw) {
                return Ok(());
            }
            Err(format!(
                "diff_path_too_deep: a diff path header exceeds the \
                 {MAX_DIFF_PATH_COMPONENTS}-component path depth bound; parsing \
                 stopped before the header was resolved and analysis was not run. \
                 Repair route: regenerate the diff from a real checkout, whose \
                 paths are far shallower than this bound."
            )
            .into())
        },
    )
}

/// Both entry points use the same grammar and accepted-path map. The admission
/// check runs at the two registration sites, before reading another input line.
/// The unbounded caller has an infallible policy rather than a fallback that
/// could accidentally turn a refused parse into an empty successful result.
fn parse_lines<'a, E>(
    lines: impl Iterator<Item = &'a str>,
    keep: impl Fn(&Path) -> bool,
    mut admit_file_count: impl FnMut(usize) -> Result<(), E>,
    mut admit_changed_lines: impl FnMut(usize) -> Result<(), E>,
    mut admit_line: impl FnMut(&str) -> Result<(), E>,
) -> Result<ParsedDiff, E> {
    let mut files: BTreeMap<PathBuf, ChangedFile> = BTreeMap::new();
    let mut state = parser_state::ParserState::default();
    let mut out_of_scope = OutOfScopeTally::default();
    // One-line lookahead preserves plain ---/+++ section boundaries without
    // collecting the whole input. The input &str itself is already in memory;
    // this file-count policy does not bound its bytes or a single large hunk.
    let mut lines = lines.peekable();
    while let Some(raw) = lines.next() {
        if state.combined_quarantine()
            && parse_old_path_marker(raw)
            && lines.peek().is_some_and(|next| is_new_path_marker(next))
        {
            // Quarantined parent columns remain inert until this grammar
            // recognizes an unprefixed plain file boundary.
            state.close_combined_quarantine();
        }

        if state.in_hunk()
            && state.can_end_at_plain_boundary()
            && parse_old_path_marker(raw)
            && lines.peek().is_some_and(|next| is_new_path_marker(next))
        {
            state.close_hunk();
        }

        // Decide whether ---/+++ is hunk data before path admission. A Git
        // boundary can close even an unfinished hunk and resolves its old
        // path immediately, so it must still be admitted before that work.
        if (!state.in_hunk() && !state.combined_quarantine()) || raw.starts_with("diff --git ") {
            admit_line(raw)?;
        }
        if state.handle_diff_boundary(raw) {
            continue;
        }

        if state.handle_binary_files_sentinel(raw) {
            state.record_binary_deletion(raw);
            state.record_binary_section(raw);
            continue;
        }

        state.note_symlink_header(raw);

        if state.handle_submodule_mode(raw) {
            continue;
        }

        if state.handle_submodule_index(raw) {
            continue;
        }

        if state.handle_rename_metadata(raw, &mut files) {
            drop_if_out_of_scope(&mut state, &mut files, &keep, &mut out_of_scope);
            admit_file_count(files.len())?;
            continue;
        }

        if state.register_path_marker(raw, &mut files) {
            drop_if_out_of_scope(&mut state, &mut files, &keep, &mut out_of_scope);
            admit_file_count(files.len())?;
            continue;
        }

        if state.handle_hunk_header(raw) {
            continue;
        }

        let before = state.changed_line_count();
        state.consume_hunk_line(raw, &mut files);
        // The ceiling is checked at the one site that records a payload, before
        // another input line is read, so the oversized tail stays unconsumed.
        if state.changed_line_count() != before {
            admit_changed_lines(state.changed_line_count())?;
        }
    }

    // End of stream closes a hunk that was still open: lines it promised but
    // never delivered are malformed. #4375: end of stream also closes the
    // final open file section, so a section truncated at EOF counts exactly
    // like one closed by a later boundary.
    state.close_hunk();
    state.close_file_section_accounting();
    state.close_git_section_kind();
    state.forget_limitations_outside(&keep);
    // #15268: a path edited in more than one section has no single
    // coordinate space, so none of its lines are read; the parser's typed
    // limitation names it instead.
    let repeated = state.repeated_section_paths();
    files.retain(|path, _| !repeated.contains(path));
    let unrepeated = |paths: Vec<PathBuf>| -> Vec<PathBuf> {
        paths
            .into_iter()
            .filter(|path| !repeated.contains(path))
            .collect()
    };
    Ok(ParsedDiff {
        changed_files: files.into_values().collect(),
        deleted_file_count: state.deleted_file_count(),
        deleted_paths: state.deleted_paths().to_vec(),
        non_deletion_section_count: state.non_deletion_section_count(),
        binary_paths: state
            .binary_paths()
            .iter()
            .filter(|path| keep(path))
            .cloned()
            .collect(),
        submodule_file_count: state.submodule_file_count(),
        symlink_file_count: state
            .symlink_paths()
            .iter()
            .filter(|path| keep(path))
            .count(),
        renamed_file_count: state.renamed_file_count(),
        pure_rename_file_count: state.pure_rename_file_count(),
        pure_rename_paths: unrepeated(state.pure_rename_paths()),
        renamed_from_paths: state
            .renamed_from_paths()
            .iter()
            .filter(|path| keep(path))
            .cloned()
            .collect(),
        copy_destination_paths: unrepeated(state.copy_destination_paths()),
        truncated_file_sections: state.truncated_file_sections(),
        raw_line1_bom_paths: state.raw_line1_bom_paths(),
        limitations: state.limitations(),
        out_of_scope_file_count: out_of_scope.count(),
        out_of_scope_sample: out_of_scope.sample,
    })
}

/// Remove the section that just registered when the scope rejects its path.
/// Its hunk lines are then consumed without a file to record into, the same
/// inert handling the parser already gives a path it never registered.
fn drop_if_out_of_scope(
    state: &mut parser_state::ParserState,
    files: &mut BTreeMap<PathBuf, ChangedFile>,
    keep: &impl Fn(&Path) -> bool,
    out_of_scope: &mut OutOfScopeTally,
) {
    let Some(path) = state.current_path().cloned() else {
        return;
    };
    if keep(&path) {
        return;
    }
    files.remove(&path);
    out_of_scope.record(&path);
    state.disown_section();
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod path_admission_tests;

#[cfg(test)]
mod scope_tests;

#[cfg(test)]
mod repeated_section_tests;
