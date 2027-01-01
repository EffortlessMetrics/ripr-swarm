//! A baselined gap whose function moved to another file (#20369).
//!
//! A canonical gap id holds the file, so a function that moves gets a new one.
//! The id itself stays as it is: existing baselines and the commands that take
//! an id depend on it. A new gap is compared once more with the entries nothing
//! else named, under the owner such an entry records.

use super::{BaselineEntry, BaselineIndex, BaselineMatch, NewGap};
use crate::analysis::canonical_gap::gap_id_under_owner;
use crate::output::gate::model::GateCandidate;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Give reviewed entries of moved functions to the gaps that moved with them.
/// One entry still covers one gap.
pub(in crate::output::gate) fn follow_moved_files(
    candidates: &[GateCandidate],
    baseline: &BaselineIndex,
    mut matches: Vec<BaselineMatch>,
    root: &Path,
) -> Vec<BaselineMatch> {
    let present = candidates
        .iter()
        .flat_map(super::candidate_ids)
        .collect::<BTreeSet<_>>();
    // The entries of each reviewed gap that moved, and where it can be now.
    let mut moves = BTreeMap::<&str, (usize, Vec<usize>)>::new();
    for entry in &baseline.entries {
        let Some(id) = entry
            .canonical_gap_id
            .as_ref()
            .filter(|id| !present.contains(id))
        else {
            continue;
        };
        let (entries, _) = moves.entry(id).or_insert_with(|| {
            let moved = candidates
                .iter()
                .enumerate()
                .filter(|(index, candidate)| {
                    matches[*index] == BaselineMatch::New(NewGap::Unlisted)
                        && moved_owners(entry, candidate).is_some_and(|(old, new)| {
                            declares(root, new) == Some(true) && declares(root, old) == Some(false)
                        })
                })
                .map(|(index, _)| index)
                .collect();
            (0, moved)
        });
        *entries += 1;
    }
    for (id, (entries, moved)) in moves {
        // With more gaps than entries, nothing says which one was reviewed.
        if moved.len() > entries {
            continue;
        }
        for index in moved {
            matches[index] = BaselineMatch::MovedFile {
                gap_id: id.to_string(),
            };
        }
    }
    matches
}

/// A function as a baseline entry or a candidate names it: file and path
/// inside the file.
type Owner<'a> = (&'a str, &'a str);

/// The entry's and the candidate's owner when both are one gap in two files.
fn moved_owners<'a>(
    entry: &'a BaselineEntry,
    candidate: &'a GateCandidate,
) -> Option<(Owner<'a>, Owner<'a>)> {
    let id = entry.canonical_gap_id.as_deref()?;
    let new_owner = candidate.route_facts.changed_owner.as_deref()?;
    let new = new_owner.split_once("::")?;
    let old_owner = entry.changed_owner.as_deref()?;
    let old = old_owner.split_once("::")?;
    if old.0 == new.0 || old.1 != new.1 {
        return None;
    }
    let same = gap_id_under_owner(
        candidate.canonical_gap_id.as_deref()?,
        new_owner,
        candidate.missing_discriminator.as_deref()?,
        old_owner,
    )?;
    (same == id).then_some((old, new))
}

/// Whether the file still spells `fn <name>` for this owner. A file that is
/// gone declares nothing; `None` when it cannot be read.
///
/// The gate sees gaps on changed lines only. A function that was copied keeps
/// its reviewed gap in the old file, so the copy is a new gap.
fn declares(root: &Path, (file, owner): Owner<'_>) -> Option<bool> {
    let name = owner.rsplit("::").next().filter(|name| !name.is_empty())?;
    let path = crate::output::gate::input::contained_input_path(root, Path::new(file)).ok()?;
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    let mut words = text
        .split(|letter: char| !(letter.is_alphanumeric() || letter == '_'))
        .filter(|word| !word.is_empty());
    while let Some(word) = words.next() {
        if word == "fn" && words.clone().next() == Some(name) {
            return Some(true);
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests;
