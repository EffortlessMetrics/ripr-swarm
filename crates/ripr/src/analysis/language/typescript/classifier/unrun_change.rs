//! Withdraws credit when no assertion ever runs the changed line (#20873,
//! #21125).
//!
//! `expect(() => guard("x")).toThrow("no")` earns nothing for the message of
//! a `throw` that `"x"` does not come to. `guard_entry_guard` reads the shapes
//! it can decide from the text of the condition; this reader runs the owner on
//! the inputs the assertions write, on the base version for a deleted line and
//! on both versions for a replaced one.

use super::{
    OwnerKind, Path, PathBuf, TsAliasMap, TypeScriptMethodKind, TypeScriptOwner,
    TypeScriptRelatedCandidate,
    projected_read::identifier_offsets,
    ts_mask_literals_and_comments,
    unseen_change::{JudgedFiles, analyzed_source, observing_files},
};
use crate::analysis::diff::ChangedFile;
use crate::analysis::language::typescript::comment_whitespace_only::reconstruct_old_source;
use crate::analysis::language::typescript::version_run::unrun::{Side, Subject, line_never_runs};
use std::collections::HashMap;

/// Where a finding's line stands in the edited file and in its base version.
#[derive(Clone, Copy, Default)]
pub(crate) struct ChangedSides<'a> {
    pub(crate) file: Option<&'a ChangedFile>,
    /// `None` for a deleted line.
    pub(crate) new_line: Option<usize>,
    /// `None` for a line the diff only adds.
    pub(crate) old_line: Option<usize>,
}

/// The calls the assertions make, none of which comes to the changed line.
pub(super) struct UnrunChange {
    calls: String,
}

impl UnrunChange {
    pub(super) fn missing(&self, owner: &str) -> String {
        format!(
            "The changed line in `{owner}` never runs in the related tests: {}. No assertion can observe it. Add a test input that comes to the line.",
            self.observed(owner)
        )
    }

    pub(super) fn infection(&self, owner: &str) -> String {
        format!(
            "No related test call comes to the changed line: {}.",
            self.observed(owner)
        )
    }

    fn observed(&self, owner: &str) -> String {
        format!("observed `{owner}` calls: {}", self.calls)
    }
}

pub(super) fn ts_change_never_runs(
    sides: ChangedSides<'_>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: Option<&HashMap<PathBuf, String>>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<UnrunChange> {
    let class = match owner.owner_kind {
        OwnerKind::Function | OwnerKind::ArrowFunction => None,
        OwnerKind::Method if owner.method_kind == TypeScriptMethodKind::Ordinary => {
            Some(owner.class_name.clone()?)
        }
        _ => return None,
    };
    let changed = sides.file?;
    let root = workspace_root?;
    let new_source = analyzed_source(root, &owner.file)?;
    let mut versions = Vec::new();
    if let Some(line) = sides.old_line {
        let old =
            reconstruct_old_source(&new_source, &changed.added_lines, &changed.removed_lines)?;
        versions.push(side(old, line)?);
    }
    if let Some(line) = sides.new_line {
        versions.push(side(new_source, line)?);
    }
    let files = observing_files(owner, candidates, alias_map, workspace_root, |_| true)?;
    // A method call outside the assertions names no import, so it is looked
    // for by the method's name.
    if class.is_some()
        && files.iter().any(|file| {
            let code = ts_mask_literals_and_comments(&file.source);
            let mut unread = code.clone();
            for observed in &file.observed {
                let text = ts_mask_literals_and_comments(&observed.text);
                unread = unread.replace(text.trim(), "");
            }
            !identifier_offsets(&unread, &owner.name).is_empty()
        })
    {
        return None;
    }
    let judged = JudgedFiles::of(&files);
    let never = line_never_runs(
        Subject {
            file: owner.file.clone(),
            name: owner.name.clone(),
            class,
            sides: versions,
        },
        files,
    )?;
    if !judged.settle(owner, &never.globals, sources) {
        return None;
    }
    const NAMED: usize = 4;
    let mut calls: Vec<String> = never
        .calls
        .iter()
        .take(NAMED)
        .map(|call| format!("`{call}`"))
        .collect();
    if let Some(more) = never
        .calls
        .len()
        .checked_sub(NAMED)
        .filter(|more| *more > 0)
    {
        calls.push(format!("and {more} more"));
    }
    Some(UnrunChange {
        calls: calls.join(", "),
    })
}

/// `source` with the byte range of its 1-based `line`.
fn side(source: String, line: usize) -> Option<Side> {
    let before: usize = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum();
    let text = source.lines().nth(line - 1)?;
    let start = u32::try_from(before).ok()?;
    let end = u32::try_from(before + text.len()).ok()?;
    Some(Side {
        line: start..end,
        source,
    })
}
