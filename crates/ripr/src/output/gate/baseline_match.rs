//! Joins gate candidates to reviewed baseline entries (RIPR-SPEC-0014
//! § Baseline Comparison).
//!
//! The join runs over the whole candidate list, not one candidate at a time,
//! because one reviewed entry covers one gap: a second gap that shares the
//! identity of a baselined one is new (#20365).

mod moved_file;

pub(super) use moved_file::follow_moved_files;

use super::model::GateCandidate;
use crate::analysis::language::{rust_check_gap_file_agnostic_key, rust_check_gap_location};
use crate::analysis::rust_gap_qualified_owner_still_in_file_source;
use crate::output::baseline_delta::{canonical_gap_id_from_value, canonical_identity_divergence};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct BaselineIndex {
    pub(super) entries: Vec<BaselineEntry>,
    /// Items of the `entries` ledger array that name no gap (#21195).
    pub(super) entries_without_identity: usize,
}

/// The identity one baseline record carries.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct BaselineEntry {
    pub(super) canonical_gap_id: Option<String>,
    /// The function the gap was in, to follow it to another file (#20369).
    changed_owner: Option<String>,
    /// Seam, source, item and dedupe ids. A seam id is minted from the file,
    /// owner, kind and byte offset, so it can name different code after an
    /// edit; these join only while no canonical disagreement exists (#20364).
    pub(super) selectors: Vec<String>,
    /// The legacy `path:line:static_class` selector.
    pub(super) fallback: Option<String>,
    /// The file recorded when the baseline entry was reviewed, for relocation.
    pub(super) recorded_path: Option<String>,
}

impl BaselineEntry {
    pub(super) fn has_identity(&self) -> bool {
        self.canonical_gap_id.is_some() || !self.selectors.is_empty() || self.fallback.is_some()
    }

    fn shares_selector_with(&self, candidate: &GateCandidate) -> bool {
        candidate_ids(candidate).any(|id| self.selectors.contains(id))
    }
}

/// How one candidate relates to the baseline.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum BaselineMatch {
    /// A baseline entry names this gap.
    Identity,
    /// Only the legacy `path:line:static_class` selector matched.
    LegacyFallback,
    /// A baseline entry names this gap in the file its function moved from.
    MovedFile {
        gap_id: String,
    },
    New(NewGap),
}

/// Why a candidate is new.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum NewGap {
    /// Nothing in the baseline names it.
    Unlisted,
    /// An entry shares the candidate's seam position but names another gap.
    ChangedSinceReview { divergence: String },
    /// More gaps share this identity than the baseline has entries for it.
    ExceedsBaseline { entries: usize, present: usize },
}

impl BaselineMatch {
    pub(super) fn is_new(&self) -> bool {
        matches!(self, Self::New(_))
    }

    /// The baseline entry's own id when the gap moved here from another file.
    pub(super) fn moved_from_gap_id(&self) -> Option<&str> {
        match self {
            Self::MovedFile { gap_id } => Some(gap_id),
            Self::Identity | Self::LegacyFallback | Self::New(_) => None,
        }
    }

    /// The clause a new-gap reason adds when the baseline holds a near match.
    pub(super) fn reason_suffix(&self) -> Option<String> {
        match self {
            Self::New(NewGap::ChangedSinceReview { divergence }) => Some(format!(
                "; the baseline entry at this position names a different gap ({divergence}), so it does not cover this one"
            )),
            Self::New(NewGap::ExceedsBaseline { entries, present }) => Some(format!(
                "; {present} gaps share this identity and the baseline covers {entries}"
            )),
            Self::New(NewGap::Unlisted)
            | Self::Identity
            | Self::LegacyFallback
            | Self::MovedFile { .. } => None,
        }
    }
}

/// Head revision sources for relocated-gap joins (#20369).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct BaselineRelocationContext {
    root: PathBuf,
}

impl BaselineRelocationContext {
    pub(super) fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    #[cfg(test)]
    pub(super) fn from_root(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }
}

/// Match every candidate, in candidate order.
pub(super) fn match_baseline(
    candidates: &[GateCandidate],
    baseline: &BaselineIndex,
    relocation: &BaselineRelocationContext,
) -> Vec<BaselineMatch> {
    let mut matches = vec![None; candidates.len()];
    let mut paired_entries = BTreeSet::<usize>::new();
    for group in canonical_groups(candidates, baseline).values() {
        pair_group(
            group,
            candidates,
            baseline,
            &mut matches,
            &mut paired_entries,
        );
    }
    pair_relocated(
        candidates,
        baseline,
        relocation,
        &mut matches,
        &mut paired_entries,
    );
    let positions = PositionIndex::new(baseline);
    candidates
        .iter()
        .zip(matches)
        .map(|(candidate, matched)| match matched {
            Some(BaselineMatch::Identity) => BaselineMatch::Identity,
            named => positions.match_candidate(candidate, named),
        })
        .collect()
}

/// The entries and the candidates that carry one canonical gap id.
#[derive(Default)]
struct CanonicalGroup {
    entries: Vec<usize>,
    candidates: Vec<usize>,
}

fn canonical_groups<'a>(
    candidates: &[GateCandidate],
    baseline: &'a BaselineIndex,
) -> BTreeMap<&'a str, CanonicalGroup> {
    let mut groups = BTreeMap::<&str, CanonicalGroup>::new();
    for (slot, entry) in baseline.entries.iter().enumerate() {
        if let Some(id) = entry.canonical_gap_id.as_deref() {
            groups.entry(id).or_default().entries.push(slot);
        }
    }
    for (index, candidate) in candidates.iter().enumerate() {
        for id in candidate_ids(candidate).collect::<BTreeSet<_>>() {
            if let Some(group) = groups.get_mut(id.as_str()) {
                group.candidates.push(index);
            }
        }
    }
    groups
}

/// Give each entry of the group to at most one candidate. Exact seam agreement
/// goes first. Then an unchanged gap takes an entry before a gap on a changed
/// line does, because the unchanged one is the reviewed one, and a suppressed
/// candidate goes last because it cannot block. When more gaps than entries
/// remain and no seam id tells them apart, none of them is paired: the baseline
/// cannot say which one was reviewed.
fn pair_group(
    group: &CanonicalGroup,
    candidates: &[GateCandidate],
    baseline: &BaselineIndex,
    matches: &mut [Option<BaselineMatch>],
    paired_entries: &mut BTreeSet<usize>,
) {
    let mut free = group.entries.clone();
    let mut open = group
        .candidates
        .iter()
        .copied()
        .filter(|index| matches[*index] != Some(BaselineMatch::Identity))
        .collect::<Vec<_>>();
    open.retain(|index| {
        let exact = free
            .iter()
            .position(|slot| baseline.entries[*slot].shares_selector_with(&candidates[*index]));
        if let Some(position) = exact {
            let slot = free.remove(position);
            paired_entries.insert(slot);
            matches[*index] = Some(BaselineMatch::Identity);
        }
        exact.is_none()
    });
    for rank in [
        PairingRank::Unchanged,
        PairingRank::Changed,
        PairingRank::Suppressed,
    ] {
        let ranked = open
            .iter()
            .copied()
            .filter(|index| PairingRank::of(&candidates[*index]) == rank)
            .collect::<Vec<_>>();
        let covered = ranked.len() <= free.len();
        // An overflowing kind uses up what is left: one of its gaps was
        // reviewed, so a later kind must not take that entry.
        if covered {
            let keep = free.len().saturating_sub(ranked.len());
            for slot in &free[keep..] {
                paired_entries.insert(*slot);
            }
            free.truncate(keep);
        } else {
            free.clear();
        }
        for index in ranked {
            matches[index] = Some(if covered {
                BaselineMatch::Identity
            } else {
                BaselineMatch::New(NewGap::ExceedsBaseline {
                    entries: group.entries.len(),
                    present: group.candidates.len(),
                })
            });
        }
    }
}

/// Join a candidate to a baseline entry at another file when the reviewed gap
/// moved and its `gap:rust:` owner no longer appears in the recorded file at
/// the evaluated head (#20369).
fn pair_relocated(
    candidates: &[GateCandidate],
    baseline: &BaselineIndex,
    relocation: &BaselineRelocationContext,
    matches: &mut [Option<BaselineMatch>],
    paired_entries: &mut BTreeSet<usize>,
) {
    for (index, candidate) in candidates.iter().enumerate() {
        if matches[index] == Some(BaselineMatch::Identity) {
            continue;
        }
        let Some(candidate_key) = relocation_key_for_candidate(candidate) else {
            continue;
        };
        let mut matches_entry = None;
        for (slot, entry) in baseline.entries.iter().enumerate() {
            if paired_entries.contains(&slot) {
                continue;
            }
            let Some(entry_gap_id) = relocation_source_gap_id(entry) else {
                continue;
            };
            let Some(entry_key) = rust_check_gap_file_agnostic_key(entry_gap_id) else {
                continue;
            };
            if entry_key != candidate_key
                || !owner_left_recorded_file(relocation, entry, entry_gap_id)
            {
                continue;
            }
            if matches_entry.is_some() {
                matches_entry = None;
                break;
            }
            matches_entry = Some(slot);
        }
        if let Some(slot) = matches_entry {
            paired_entries.insert(slot);
            matches[index] = Some(BaselineMatch::Identity);
        }
    }
}

fn relocation_key_for_candidate(candidate: &GateCandidate) -> Option<String> {
    candidate
        .check_gap_id
        .as_deref()
        .and_then(rust_check_gap_file_agnostic_key)
}

fn relocation_source_gap_id(entry: &BaselineEntry) -> Option<&str> {
    entry
        .canonical_gap_id
        .as_deref()
        .filter(|id| id.starts_with("gap:rust:"))
        .or_else(|| {
            entry
                .selectors
                .iter()
                .find(|id| id.starts_with("gap:rust:"))
                .map(String::as_str)
        })
}

fn owner_left_recorded_file(
    relocation: &BaselineRelocationContext,
    entry: &BaselineEntry,
    gap_id: &str,
) -> bool {
    let (recorded_file, qualified_owner) = match (
        entry.recorded_path.as_deref(),
        rust_check_gap_location(gap_id),
    ) {
        (Some(path), Some((_, owner))) => (path, owner),
        (None, Some((file, owner))) => (file, owner),
        _ => return false,
    };
    let source = match std::fs::read_to_string(relocation.root.join(recorded_file)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    matches!(
        rust_gap_qualified_owner_still_in_file_source(
            &source,
            Path::new(recorded_file),
            qualified_owner,
        ),
        Some(false)
    )
}

fn fallback_path(fallback: &str) -> Option<String> {
    let (path, _) = fallback.split_once(':')?;
    (!path.is_empty()).then(|| path.to_string())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PairingRank {
    Unchanged,
    Changed,
    Suppressed,
}

impl PairingRank {
    fn of(candidate: &GateCandidate) -> Self {
        if candidate.suppressed {
            Self::Suppressed
        } else if super::candidate_lacks_changed_line_placement(candidate) {
            Self::Unchanged
        } else {
            Self::Changed
        }
    }
}

/// The baseline by the selectors that name a position rather than a gap.
struct PositionIndex<'a> {
    selectors: BTreeMap<&'a str, Vec<&'a BaselineEntry>>,
    fallbacks: BTreeMap<&'a str, Vec<&'a BaselineEntry>>,
}

impl<'a> PositionIndex<'a> {
    fn new(baseline: &'a BaselineIndex) -> Self {
        let mut index = Self {
            selectors: BTreeMap::new(),
            fallbacks: BTreeMap::new(),
        };
        for entry in &baseline.entries {
            for id in &entry.selectors {
                index.selectors.entry(id).or_default().push(entry);
            }
            if let Some(id) = &entry.fallback {
                index.fallbacks.entry(id).or_default().push(entry);
            }
        }
        index
    }

    /// Match a candidate no canonical entry was given to. An entry joins here
    /// only when it and the candidate do not both carry a canonical gap id:
    /// equal ids were settled by [`pair_group`], and different ids are the
    /// divergence `ripr baseline diff` refuses too (#1964).
    fn match_candidate(
        &self,
        candidate: &GateCandidate,
        named: Option<BaselineMatch>,
    ) -> BaselineMatch {
        let joins = |entry: &&BaselineEntry| {
            entry.canonical_gap_id.is_none() || candidate.canonical_gap_id.is_none()
        };
        let at_position = candidate_ids(candidate)
            .filter_map(|id| self.selectors.get(id.as_str()))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        if at_position.iter().any(joins) {
            return BaselineMatch::Identity;
        }
        if super::baseline_fallback_identity(candidate)
            .and_then(|fallback| self.fallbacks.get(fallback.as_str()))
            .is_some_and(|entries| entries.iter().any(joins))
        {
            return BaselineMatch::LegacyFallback;
        }
        named.unwrap_or_else(|| {
            let divergence = at_position.iter().find_map(|entry| {
                canonical_identity_divergence(
                    entry.canonical_gap_id.as_deref(),
                    candidate.canonical_gap_id.as_deref(),
                )
            });
            BaselineMatch::New(match divergence {
                Some(divergence) => NewGap::ChangedSinceReview { divergence },
                None => NewGap::Unlisted,
            })
        })
    }
}

/// Every id that can name this candidate. `check_gap_id` is the id `ripr check`
/// prints for the same gap, which `ripr baseline create --from-check` records
/// (#20363).
fn candidate_ids(candidate: &GateCandidate) -> impl Iterator<Item = &String> {
    candidate
        .canonical_gap_id
        .iter()
        .chain(&candidate.check_gap_id)
        .chain(&candidate.gap_id)
        .chain(&candidate.seam_id)
        .chain(std::iter::once(&candidate.source_id))
        .filter(|id| !id.is_empty())
}

pub(super) fn baseline_index_from_value(value: &Value) -> BaselineIndex {
    let mut entries = Vec::new();
    let mut entries_without_identity = 0;
    for (array, selectors) in [
        (
            "entries",
            &[
                "/identity/seam_id",
                "/identity/source_id",
                "/identity/id",
                "/identity/dedupe_key",
            ][..],
        ),
        ("decisions", &["/seam_id", "/source_id"][..]),
        ("comments", &["/seam_id", "/id", "/dedupe_key"][..]),
        ("summary_only", &["/seam_id", "/id", "/dedupe_key"][..]),
        ("suppressed", &["/seam_id", "/id", "/dedupe_key"][..]),
    ] {
        for item in value
            .get(array)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let fallback = (array == "entries")
                .then(|| identity_text(item, "/identity/fallback"))
                .flatten();
            let entry = BaselineEntry {
                changed_owner: identity_text(item, "/changed_owner")
                    .or_else(|| identity_text(item, "/repair_route/changed_owner")),
                // Same lookup and precedence as `ripr baseline diff` (#1964).
                canonical_gap_id: canonical_gap_id_from_value(item),
                selectors: selectors
                    .iter()
                    .filter_map(|pointer| identity_text(item, pointer))
                    .collect(),
                fallback: fallback.clone(),
                recorded_path: identity_text(item, "/path")
                    .or_else(|| fallback.as_deref().and_then(fallback_path)),
            };
            if entry.has_identity() {
                entries.push(entry);
            } else if array == "entries" {
                entries_without_identity += 1;
            }
        }
    }
    BaselineIndex {
        entries,
        entries_without_identity,
    }
}

fn identity_text(item: &Value, pointer: &str) -> Option<String> {
    item.pointer(pointer)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests;
