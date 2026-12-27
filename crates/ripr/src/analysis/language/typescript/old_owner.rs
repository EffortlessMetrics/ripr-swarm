//! What the function was before the change, read from the old file.
//!
//! The diff cannot tell. Git keeps any line that both versions have, so when a
//! helper is written above a function, or the function moves, its old lines
//! stand anywhere in the file (#21918).

use std::sync::Arc;

use super::comment_whitespace_only::reconstruct_old_source;
use super::*;

/// The functions of a changed file before the change.
pub(crate) struct OldFile {
    /// The old text without literals and comments.
    code: String,
    owners: Vec<Arc<TypeScriptOwner>>,
}

impl OldFile {
    /// `None` when the diff does not fit `source`, the new text of the file.
    pub(crate) fn read(changed: &ChangedFile, source: &str) -> Option<Self> {
        let source = reconstruct_old_source(source, &changed.added_lines, &changed.removed_lines)?;
        let owners = extract_owners(&changed.path, &source);
        Some(Self {
            code: ts_mask_literals_and_comments(&source),
            owners: owners.into_iter().map(Arc::new).collect(),
        })
    }

    pub(crate) fn owner(&self, new: &TypeScriptOwner) -> OldOwner {
        let mut same = self.owners.iter().filter(|old| {
            old.name == new.name
                && old.class_name == new.class_name
                && old.owner_kind == new.owner_kind
        });
        match (same.next(), same.next()) {
            (Some(old), None) if old.source_text.is_some() => OldOwner::Known(Arc::clone(old)),
            // `export const f = g;` names it too.
            (None, _) if !names(&self.code, last_segment(&new.name)) => OldOwner::Absent,
            _ => OldOwner::Unknown,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) enum OldOwner {
    #[default]
    Unknown,
    /// The old file has nothing of that name.
    Absent,
    Known(Arc<TypeScriptOwner>),
}

impl OldOwner {
    pub(super) fn known(&self) -> Option<(&TypeScriptOwner, &str)> {
        match self {
            Self::Known(old) => Some((old, old.source_text.as_deref()?)),
            Self::Unknown | Self::Absent => None,
        }
    }

    /// Whether the old version did nothing with the argument that `new` takes
    /// as its parameter `name`.
    pub(super) fn never_used(&self, new: &TypeScriptOwner, name: &str) -> bool {
        if matches!(self, Self::Absent) {
            return true;
        }
        let (Some((old, source)), Some(index)) =
            (self.known(), new.params.iter().position(|it| it == name))
        else {
            return false;
        };
        let code = ts_mask_literals_and_comments(source);
        let mentions = mock_payload_guard::identifier_offsets(&code, name).len();
        !names(&code, "arguments")
            && match old.params.get(index) {
                // Only its declaration.
                Some(known) => known == name && mentions == 1,
                // `...rest` and patterns are not recorded, and take it too.
                None => mentions == 0 && !old.params.is_empty() && !code.contains("..."),
            }
    }

    /// Whether the new version of the function is the old one with `after` in
    /// the place of `before`, and lines added.
    pub(super) fn differs_only_in(&self, new: &TypeScriptOwner, before: &str, after: &str) -> bool {
        let (Some((_, old)), Some(new)) = (self.known(), new.source_text.as_deref()) else {
            return false;
        };
        let (old, new) = (code_lines(old), code_lines(new));
        let is_line = |line: &(String, String), text: &str| line.0 == text.trim();
        let Some(at) = old.iter().position(|line| is_line(line, before)) else {
            return false;
        };
        let Some(to) = new.iter().position(|line| is_line(line, after)) else {
            return false;
        };
        let once = |lines: &[(String, String)], text: &str| {
            lines.iter().filter(|line| is_line(line, text)).count() == 1
        };
        once(&old, before)
            && once(&new, after)
            && in_order(&old[..at], &new[..to])
            && in_order(&old[at + 1..], &new[to + 1..])
    }
}

/// The lines that hold code: the text, and the text with literals and comments
/// masked.
fn code_lines(source: &str) -> Vec<(String, String)> {
    let masked = ts_mask_literals_and_comments(source);
    source
        .lines()
        .zip(masked.lines())
        .map(|(text, code)| (text.trim().to_string(), code.trim().to_string()))
        .filter(|(text, code)| {
            let comment = ["//", "/*", "*"]
                .iter()
                .any(|start| text.starts_with(start));
            !(text.is_empty() || code.is_empty() && comment)
        })
        .collect()
}

/// Whether `lines` stand in `among` in the same order.
fn in_order(lines: &[(String, String)], among: &[(String, String)]) -> bool {
    let mut rest = among.iter();
    lines.iter().all(|line| rest.any(|other| other == line))
}

fn names(code: &str, name: &str) -> bool {
    !mock_payload_guard::identifier_offsets(code, name).is_empty()
}

fn last_segment(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}
