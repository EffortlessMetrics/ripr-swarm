//! Diff intake disclosures for changes that reach ripr without analyzable
//! text (#15324).
//!
//! A deleted file has no new-side code, so it seeds no probe. Before #15324
//! the run said so only when nothing else changed; a deletion beside any
//! other changed file left an empty result that never mentioned the removed
//! file or the tests it held. [`deleted_files_disclosure`] names the deleted
//! files whenever the result is empty.
//!
//! Git prints `Binary files a/x and b/x differ` instead of hunks for a file
//! it treats as binary. For a source file that is a `-diff` or `binary`
//! attribute, or a NUL byte in the file, and the change is then invisible to
//! ripr. A patch ripr loads from Git reads through the attribute (#14230), so
//! there only a file that is not text arrives this way; a `--diff` file can
//! carry either cause. The diff parser records each such
//! section's path through the same header, prefix, quoting and scope rules as
//! every other section; [`binary_rendered_source_paths`] keeps the source
//! files among them so the run can name the files, the cause and the recovery
//! instead of reading as a complete analysis.

use std::path::{Path, PathBuf};

use crate::analysis::language::{route, unanalyzed_source_language};
use crate::analysis::pipeline::bounded_path_listing;
use crate::terminal_text::terminal_safe;

/// The reader-facing text of one deleted path: the diff path with `/`
/// separators. The pipeline records this text on the run-local
/// [`crate::analysis_outcome::ChangedLineIndex`], so the structured
/// empty-scope hint names the same files the stderr line names.
pub(crate) fn deleted_path_text(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Whether a deleted file held source code: an adapter reads its language, or
/// it is source in a language ripr does not analyze. Only these had behavior
/// to lose; any other deleted file (a README, a lockfile) is reported like a
/// modified non-source file (#21609).
pub(crate) fn is_deleted_source(path: &Path) -> bool {
    route(path).is_some() || unanalyzed_source_language(path).is_some()
}

/// The in-scope deleted source files the pipeline recorded, in path order.
pub(crate) fn deleted_source_names(
    index: &crate::analysis_outcome::ChangedLineIndex,
) -> Vec<String> {
    index
        .deleted_files()
        .filter(|name| is_deleted_source(Path::new(name)))
        .map(str::to_string)
        .collect()
}

/// The stderr line for `deleted_paths`, or `None` when nothing was deleted.
/// `other_changes` is whether the diff also changed files ripr reads.
pub(crate) fn deleted_files_disclosure(
    deleted_paths: &[PathBuf],
    other_changes: bool,
) -> Option<String> {
    let names = deleted_paths
        .iter()
        .map(|path| deleted_path_text(path))
        .collect::<Vec<_>>();
    deleted_files_fact(&names, other_changes).map(|fact| format!("ripr: {fact}."))
}

/// The deletion fact shared by the stderr line and the MCP empty-scope hint:
/// `diff deleted N file(s) (listing); reason`. `None` when nothing was
/// deleted.
fn deleted_files_fact(deleted_names: &[String], other_changes: bool) -> Option<String> {
    if deleted_names.is_empty() {
        return None;
    }
    let names = deleted_names
        .iter()
        .map(|name| terminal_safe(name.clone()))
        .collect::<Vec<_>>();
    let listed = bounded_path_listing(&names);
    let count = deleted_names.len();
    let reason = if other_changes {
        "deleted files produce no probes (deleted behavior has no new-side code to analyze), \
         so this result covers only the other changed files"
    } else {
        "deletion-only diffs produce no probes (deleted behavior has no new-side code to analyze)"
    };
    Some(format!("diff deleted {count} file(s) ({listed}); {reason}"))
}

/// The deleted source files an empty-scope result must name (#17931): `count`
/// and the first path, from the run-local changed-line index. `None` when the
/// diff deleted no in-scope source file, so an actually-empty diff keeps its
/// own wording and a deleted README is not described as removed behavior.
pub(crate) fn deleted_files_scope_fact(
    outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
) -> Option<String> {
    let index = outcome?.changed_lines.as_ref()?;
    let names = deleted_source_names(index);
    let first = names.first()?;
    Some(format!(
        "the diff deleted {} file(s), first `{}`; deleted files are not analyzed",
        names.len(),
        // One line: the name is quoted inside a sentence of the report.
        terminal_safe(crate::terminal_text::prose_path_text(first))
    ))
}

/// #21609: the deleted files an empty-scope result must name when none of
/// them was source, so the reader is told neither that nothing changed nor
/// that behavior was removed. `None` when the diff deleted a source file
/// ([`deleted_files_scope_fact`] owns that case) or deleted nothing.
pub(crate) fn deleted_non_source_scope_fact(
    outcome: Option<&crate::analysis_outcome::AnalysisOutcome>,
) -> Option<String> {
    let index = outcome?.changed_lines.as_ref()?;
    if !deleted_source_names(index).is_empty() {
        return None;
    }
    let mut names = index.deleted_files();
    let first = names.next()?;
    let count = 1 + names.count();
    Some(format!(
        "the diff deleted {count} non-source file(s), first `{}`",
        // One line: the name is quoted inside a sentence of the report.
        terminal_safe(crate::terminal_text::prose_path_text(first))
    ))
}

/// The recovery text of the `deleted_source_files` disclosure (#21609).
pub(crate) const DELETED_SOURCE_RECOVERY: &str =
    "Review the removed behavior and the tests that covered it by hand.";

/// The detail of the `deleted_source_files` disclosure. Each path is escaped
/// before the listing is bounded, so the detail stays inside the length cap.
/// The paths come early: the agent format cuts a long reason at its end.
pub(crate) fn deleted_source_detail(paths: &[PathBuf]) -> String {
    let escaped = paths
        .iter()
        .map(|path| {
            let name = crate::terminal_text::prose_path_text(&deleted_path_text(path));
            terminal_safe(name)
        })
        .collect::<Vec<_>>();
    format!(
        "deleted source not analyzed ({} file{}): {}",
        paths.len(),
        if paths.len() == 1 { "" } else { "s" },
        bounded_path_listing(&escaped)
    )
}

/// The empty-scope cause for a committed snapshot whose diff only deleted
/// files (no changed file ripr reads), or `None` when nothing was deleted.
/// A base retry cannot help here: the change exists, but deleted code has no
/// new side to analyze. `requested_base` is the explicit base the snapshot
/// was analyzed against (`None`: the default base).
pub(crate) fn deletion_only_scope_sentence(
    requested_base: Option<&str>,
    deleted_names: &[String],
) -> Option<String> {
    deletion_only_scope_sentence_for(
        crate::analysis_outcome::EmptyScopeDiffAuthority::CommittedSnapshot,
        requested_base,
        deleted_names,
    )
}

/// [`deletion_only_scope_sentence`] for the diff `authority` names: MCP's
/// committed snapshot, or the saved worktree bytes the LSP analyzes (#16992).
pub(crate) fn deletion_only_scope_sentence_for(
    authority: crate::analysis_outcome::EmptyScopeDiffAuthority,
    requested_base: Option<&str>,
    deleted_names: &[String],
) -> Option<String> {
    let fact = deleted_files_fact(deleted_names, false)?;
    let diff = match authority {
        crate::analysis_outcome::EmptyScopeDiffAuthority::CommittedSnapshot => "committed diff",
        crate::analysis_outcome::EmptyScopeDiffAuthority::SavedWorktree => "saved diff",
    };
    let subject = match requested_base {
        Some(base) => format!("the {diff} against requested base `{base}`"),
        None => format!("the {diff} against the default base"),
    };
    Some(format!(
        "{subject} only deleted files: {fact}, so a different base does not make them \
         analyzable. This is not an all-clear for the deleted behavior or the tests it held"
    ))
}

/// The binary-rendered section paths (from the diff parser) that route to a
/// language ripr analyzes and that `already_read` does not claim, as
/// portable strings in diff order.
pub(crate) fn binary_rendered_source_paths(
    binary_paths: &[PathBuf],
    already_read: impl Fn(&Path) -> bool,
) -> Vec<String> {
    binary_paths
        .iter()
        .filter(|path| route(path).is_some() && !already_read(path))
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect()
}

/// The recovery text for the typed limitation on binary-rendered sources.
pub(crate) const BINARY_SOURCE_RECOVERY: &str = "Git printed these source files as binary. \
     In a patch ripr loads from Git, the changed lines hold a NUL byte (a UTF-16 file, for \
     example) or the file could not be read again as text: save the file as UTF-8 text. A \
     patch passed with --diff can also come from a `-diff` or `binary` attribute: make it \
     with `git diff --text`.";

/// The limitation detail naming the binary-rendered source files.
/// Each path is escaped before the listing is bounded, so the detail stays
/// inside the limitation's length cap whatever the file names hold.
pub(crate) fn binary_source_detail(paths: &[String]) -> String {
    let escaped = paths
        .iter()
        .map(|path| terminal_safe(path.clone()))
        .collect::<Vec<_>>();
    format!(
        "{} changed source file(s) were rendered by git as binary, so their changes were not \
         analyzed: {}",
        paths.len(),
        bounded_path_listing(&escaped)
    )
}

/// True when one diff line is a Git LFS pointer key line: the spec
/// `version` line or an `oid sha256:<64 lowercase hex>` line (#17383). Git
/// LFS stores a tracked file as a three-line pointer, so a source edit in an
/// LFS-tracked file reaches the diff as these lines, never as code.
pub(crate) fn is_lfs_pointer_line(text: &str) -> bool {
    let text = text.trim_end_matches('\r');
    if text == "version https://git-lfs.github.com/spec/v1" {
        return true;
    }
    text.strip_prefix("oid sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// True when one diff line is any line of a Git LFS pointer: a key line
/// ([`is_lfs_pointer_line`]), `size <bytes>`, or an
/// `ext-<n>-<name> sha256:<64 hex>` extension line.
fn is_any_lfs_pointer_line(text: &str) -> bool {
    let text = text.trim_end_matches('\r');
    if is_lfs_pointer_line(text) {
        return true;
    }
    if let Some(size) = text.strip_prefix("size ") {
        return !size.is_empty() && size.bytes().all(|b| b.is_ascii_digit());
    }
    text.strip_prefix("ext-").is_some_and(|rest| {
        rest.split_once(" sha256:").is_some_and(|(name, hex)| {
            name.split_once('-').is_some_and(|(priority, label)| {
                !priority.is_empty()
                    && priority.bytes().all(|b| b.is_ascii_digit())
                    && !label.is_empty()
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            }) && hex.len() == 64
                && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
    })
}

/// True when `file` routes to a language ripr analyzes and its diff is a Git
/// LFS pointer change: every changed line is a pointer line and at least one
/// is a pointer key line (#17383). A source file that merely quotes a pointer
/// line (an LFS test fixture in a raw string, a docstring) also changes other
/// lines, so it stays analyzed.
pub(crate) fn is_lfs_pointer_source(file: &crate::analysis::diff::ChangedFile) -> bool {
    let mut lines = file.added_lines.iter().chain(&file.removed_lines);
    route(&file.path).is_some()
        && lines.clone().any(|line| is_lfs_pointer_line(&line.text))
        && lines.all(|line| is_any_lfs_pointer_line(&line.text))
}

/// The recovery text for the typed limitation on LFS pointer sources.
pub(crate) const LFS_POINTER_SOURCE_RECOVERY: &str = "Git LFS stores these source files as \
     pointers, so the diff carries pointer lines, not code. Analyze a patch of the source text \
     instead (for example `git diff --no-index` between two checkouts), or keep source files \
     out of Git LFS.";

/// The limitation detail naming the LFS pointer source files (#17383).
pub(crate) fn lfs_pointer_source_detail(paths: &[String]) -> String {
    let escaped = paths
        .iter()
        .map(|path| terminal_safe(path.clone()))
        .collect::<Vec<_>>();
    format!(
        "{} changed source file(s) are stored in Git LFS, so the diff holds their LFS \
         pointers and their changes were not analyzed: {}",
        paths.len(),
        bounded_path_listing(&escaped)
    )
}

/// #17362: whether a `diff --git` header (the text after `diff --git `) names
/// one path, the same on both sides, that no language adapter routes. Only an
/// unambiguous header counts: the old and new halves are split at the single
/// separating space in the middle (`a/P b/P`, `"a/P" "b/P"` or a prefixless
/// `P P`). A header that cannot be read that way, a rename between two
/// names, or a routed extension is `false`, so a binary section on it keeps
/// the unsupported-input refusal.
pub(crate) fn git_header_names_unrouted_path(header: &str) -> bool {
    let bytes = header.as_bytes();
    if bytes.len().is_multiple_of(2) {
        return false;
    }
    let middle = bytes.len() / 2;
    if bytes[middle] != b' ' || !header.is_char_boundary(middle) {
        return false;
    }
    let (old, new) = (&header[..middle], &header[middle + 1..]);
    let unquote = |side: &str| {
        side.strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .map_or(side.to_string(), ToString::to_string)
    };
    let (old, new) = (unquote(old), unquote(new));
    let path = match (old.strip_prefix("a/"), new.strip_prefix("b/")) {
        (Some(old), Some(new)) if old == new => old.to_string(),
        _ if old == new => old,
        _ => return false,
    };
    !path.is_empty() && route(Path::new(&path)).is_none()
}

/// #17362: whether a `rename from`/`rename to`/`copy from`/`copy to` line
/// names a path a language adapter routes. A binary section that renames or
/// copies a source file is not an asset-only change.
pub(crate) fn metadata_line_names_routed_path(line: &str) -> bool {
    ["rename from ", "rename to ", "copy from ", "copy to "]
        .iter()
        .find_map(|prefix| line.strip_prefix(prefix))
        .is_some_and(|raw| {
            let raw = raw
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .unwrap_or(raw);
            route(Path::new(raw)).is_some()
        })
}

#[cfg(test)]
mod tests;
