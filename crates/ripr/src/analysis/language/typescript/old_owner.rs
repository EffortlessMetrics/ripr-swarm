//! What the function was before the change, read from the old file.
//!
//! The diff cannot tell. Git keeps any line that both versions have, so when a
//! helper is written above a function, or the function moves, its old lines
//! stand anywhere in the file (#21918).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use super::comment_whitespace_only::reconstruct_old_source;
use super::*;

/// The functions of a changed file before the change.
pub(crate) struct OldFile {
    /// The old text without literals and comments.
    code: String,
    owners: Vec<Arc<TypeScriptOwner>>,
    /// The new file lacks one of them, so a new name can be a new name for it.
    lost_one: bool,
    /// `Math` is the object of the language in both versions of the file.
    math_is_built_in: bool,
}

impl OldFile {
    /// `None` when the diff does not fit `source`, the new text of the file.
    /// `math_is_patched` says whether a file of the workspace may replace a
    /// member of `Math`.
    pub(crate) fn read(
        changed: &ChangedFile,
        source: &str,
        new_owners: &[TypeScriptOwner],
        math_is_patched: impl FnOnce() -> bool,
    ) -> Option<Self> {
        let new_source = source;
        let source = reconstruct_old_source(source, &changed.added_lines, &changed.removed_lines)?;
        let owners = extract_owners(&changed.path, &source);
        let kept: HashSet<_> = new_owners.iter().map(identity).collect();
        let lost_one = owners.iter().any(|old| !kept.contains(&identity(old)));
        let versions = [new_source, source.as_str()];
        let math_is_built_in = versions.iter().any(|text| text.contains("Math"))
            && versions
                .iter()
                .all(|text| literal_eval::math_is_untouched(text))
            && !math_is_patched();
        Some(Self {
            lost_one,
            math_is_built_in,
            code: ts_mask_literals_and_comments(&source),
            owners: owners.into_iter().map(Arc::new).collect(),
        })
    }

    /// `elsewhere`: see [`known_elsewhere`].
    pub(crate) fn owner(&self, new: &TypeScriptOwner, elsewhere: &BTreeSet<String>) -> OldOwner {
        let mut same = self.owners.iter().filter(|old| is_same(old, new));
        match (same.next(), same.next()) {
            (Some(old), None) if old.source_text.is_some() => OldOwner::Known {
                owner: Arc::clone(old),
                math_is_built_in: self.math_is_built_in,
            },
            // `export const f = g;` names it too.
            (None, _)
                if !self.lost_one
                    && !elsewhere.contains(last_segment(&new.name))
                    && !elsewhere.contains(&twin_key(new))
                    && !names(&self.code, last_segment(&new.name)) =>
            {
                OldOwner::Absent
            }
            _ => OldOwner::Unknown,
        }
    }
}

fn is_same(old: &TypeScriptOwner, new: &TypeScriptOwner) -> bool {
    identity(old) == identity(new)
}

fn identity(owner: &TypeScriptOwner) -> (&str, Option<&str>, &str) {
    (
        &owner.name,
        owner.class_name.as_deref(),
        owner.owner_kind.as_str(),
    )
}

fn twin_key(owner: &TypeScriptOwner) -> String {
    let class = owner.class_name.as_deref().unwrap_or_default();
    format!("{class} {}", owner.name)
}

/// What shows that a function comes from another file: the words on the removed
/// lines of the whole diff, and the functions that two files have. The diff
/// keeps no lines of a deleted file.
pub(crate) fn known_elsewhere(
    files: &[ChangedFile],
    owners: &[TypeScriptOwner],
) -> BTreeSet<String> {
    let mut first = BTreeMap::new();
    let twins = owners.iter().filter_map(|owner| {
        let key = twin_key(owner);
        let file = *first.entry(key.clone()).or_insert(&owner.file);
        (file != &owner.file).then_some(key)
    });
    let mut known: BTreeSet<String> = twins.collect();
    let removed = files
        .iter()
        .flat_map(|file| &file.removed_lines)
        .flat_map(|line| {
            line.text
                .split(|ch| !mock_payload_guard::is_identifier_part(ch))
        })
        .filter(|word| !word.is_empty())
        .map(str::to_string);
    known.extend(removed);
    known
}

#[derive(Clone, Debug, Default)]
pub(crate) enum OldOwner {
    #[default]
    Unknown,
    /// The old file has nothing of that name, and nothing that could have been
    /// renamed to it.
    Absent,
    Known {
        owner: Arc<TypeScriptOwner>,
        /// See [`OldFile`].
        math_is_built_in: bool,
    },
}

impl OldOwner {
    pub(super) fn known(&self) -> Option<(&TypeScriptOwner, &str)> {
        match self {
            Self::Known { owner, .. } => Some((owner, owner.source_text.as_deref()?)),
            Self::Unknown | Self::Absent => None,
        }
    }

    /// Whether a call of `Math` in the function gives what the language says.
    pub(super) fn math_is_built_in(&self) -> bool {
        matches!(
            self,
            Self::Known {
                math_is_built_in: true,
                ..
            }
        )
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

    /// Whether `text` is one line of the old version. The diff pairs lines by
    /// their place, so the counterpart of a changed line can belong to another
    /// function.
    pub(super) fn has_line(&self, text: &str) -> bool {
        self.known().is_some_and(|(_, source)| {
            code_lines(source)
                .iter()
                .any(|(line, code)| line == text.trim() && !code.is_empty())
        })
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
