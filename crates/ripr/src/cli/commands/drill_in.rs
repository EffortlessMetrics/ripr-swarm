//! Shared argv and scope helpers for `ripr explain` and `ripr context`.
//!
//! Drill-in commands share finding-selector parsing, diff-scope narrowing,
//! and mutually exclusive live diff sources. This module owns that shared CLI
//! surface; dispatch and output stay in each command module.

use crate::app::{self, CheckInput};
use std::path::Path;

/// A flag-shaped token can still name a file such as `-generated.rs:42`.
pub(in crate::cli) fn is_finding_selector_argument(value: &str) -> bool {
    !value.starts_with('-')
        || value.rsplit_once(':').is_some_and(|(file, line)| {
            !file.is_empty() && !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit())
        })
}

pub(in crate::cli) fn take_flagged_finding_selector(
    command: &str,
    args: &[String],
    i: &mut usize,
    selector: &mut Option<String>,
) -> Result<(), String> {
    let flag = &args[*i];
    if selector.is_some() {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            flag,
            &format!("ripr {command} takes one finding selector; pass it only once"),
        ));
    }
    *i += 1;
    let value = crate::cli::parse::expect_value(args, *i, flag)?;
    if value.trim().is_empty() || !is_finding_selector_argument(value) {
        return Err(crate::cli::parse::missing_value(flag));
    }
    *selector = Some(value.to_string());
    Ok(())
}

/// The selector-less `explain`/`context` error. `listing` lists finding ids
/// for the same scope: a `--worktree` run names a worktree-scoped listing,
/// since plain `ripr check --json` omits findings only uncommitted edits
/// produce.
pub(in crate::cli) fn missing_selector_error(what: &str, listing: &str) -> String {
    format!(
        "{what}; pass a finding id (e.g. `probe:src_lib.rs:error_path:abc123`) or `file:line`. Run `{listing}` to list finding ids"
    )
}

/// #8872/#8902: bind a member-relative `file:line` drill-in selector (`explain`
/// and `context`) to the invocation directory. With `--from`/`--diff`
/// (`replay`) the named file need not exist in the working tree (for example a
/// file the diff deletes), so a selector that binds to nothing is not refused:
/// it is anchored to the invocation directory instead (never left as a bare
/// suffix that could match a sibling member's finding); with an unmoved root it
/// is used as typed.
pub(in crate::cli) fn bind_member_drill_in_selector(
    prefix: Option<&str>,
    root: &Path,
    item: String,
    replay: bool,
) -> Result<String, String> {
    match super::check::bind_member_selector_item(prefix, root, &item) {
        Err(_) if replay => match prefix {
            Some(prefix) => {
                // Normalize `./` first so `./pkg/x.rs:2` is not prefixed twice.
                let bare = item.trim_start_matches("./");
                let anchored = if bare.starts_with(&format!("{prefix}/")) {
                    bare.to_string()
                } else {
                    format!("{prefix}/{bare}")
                };
                match anchored.rsplit_once(':') {
                    Some((file, _)) => {
                        super::check::refuse_root_shadowed_selector(root, file).map(|()| anchored)
                    }
                    None => Ok(anchored),
                }
            }
            None => Ok(item),
        },
        bound => bound,
    }
}

/// `ripr check` reads the working tree by default when it holds uncommitted
/// tracked edits, and prints finding ids from that run. `explain`/`context`
/// must resolve those ids against the same subject, so a live-repository
/// drill-in without a supplied scope (`--diff`, `--from`, candidate tree)
/// follows the shared `app::diff_source` default instead of re-analysing
/// committed history only.
pub(in crate::cli) fn dirty_tree_default_is_worktree(
    input: &CheckInput,
    from_artifact: bool,
    committed: bool,
) -> bool {
    !committed
        && !from_artifact
        && input.diff_file.is_none()
        && input.git_candidate.is_none()
        && app::diff_source::select_live_diff_source(
            &input.root,
            app::diff_source::DiffSourceRequest::Default,
            input.git_timeout,
        )
        .is_working_tree()
}

/// Bind `--path`/`--exclude` onto a drill-in command's [`CheckInput`] (#9340).
/// Empty vectors leave the unrestricted default. Pattern errors use the same
/// [`crate::analysis::DiffScopeFilter::new`] messages `ripr check` prints.
pub(in crate::cli) fn bind_diff_scope_flags(
    input: &mut CheckInput,
    include: Vec<String>,
    exclude: Vec<String>,
) -> Result<(), String> {
    if include.is_empty() && exclude.is_empty() {
        return Ok(());
    }
    input.scope = crate::analysis::DiffScopeFilter::new(include, exclude)?;
    Ok(())
}

/// Explicit live sources are mutually exclusive and cannot override a supplied
/// diff or an artifact. These are argv errors, before root or input reads.
pub(in crate::cli) fn drill_in_scope_conflict(
    command: &str,
    worktree: bool,
    committed: bool,
    diff_file: bool,
    from_artifact: bool,
) -> Result<(), String> {
    if committed && worktree {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--worktree",
            &format!(
                "{command} --committed and --worktree select different diff sources; pass one"
            ),
        ));
    }
    if committed && diff_file {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--committed",
            &format!("{command} --committed cannot be combined with --diff"),
        ));
    }
    if committed && from_artifact {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--committed",
            &format!(
                "{command} --committed cannot be combined with --from: the artifact already records the diff it was written from"
            ),
        ));
    }
    if worktree && diff_file {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--worktree",
            &format!("{command} --worktree cannot be combined with --diff"),
        ));
    }
    if worktree && from_artifact {
        return Err(crate::cli::usage_refusal::conflicting_flags(
            "--worktree",
            &format!(
                "{command} --worktree cannot be combined with --from: the artifact already records the diff it was written from"
            ),
        ));
    }
    Ok(())
}
