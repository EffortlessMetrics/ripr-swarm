//! Joins gate candidates to reviewed baseline entries (RIPR-SPEC-0014
//! § Baseline Comparison).
//!
//! The join runs over the whole candidate list, not one candidate at a time,
//! because one reviewed entry covers one gap: a second gap that shares the
//! identity of a baselined one is new (#20365).

use super::model::GateCandidate;
use crate::analysis::canonical_gap::baseline_gap_identity_aliases;
use crate::output::baseline_delta::{canonical_gap_id_from_value, canonical_identity_divergence};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct BaselineIndex {
    pub(super) entries: Vec<BaselineEntry>,
}

/// The identity one baseline record carries.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct BaselineEntry {
    pub(super) canonical_gap_id: Option<String>,
    /// Seam, source, item and dedupe ids. A seam id is minted from the file,
    /// owner, kind and byte offset, so it can name different code after an
    /// edit; these join only while no canonical disagreement exists (#20364).
    pub(super) selectors: Vec<String>,
    /// The legacy `path:line:static_class` selector.
    pub(super) fallback: Option<String>,
}

impl BaselineEntry {
    fn has_identity(&self) -> bool {
        self.canonical_gap_id.is_some() || !self.selectors.is_empty() || self.fallback.is_some()
    }

    fn shares_selector_with(&self, candidate: &GateCandidate) -> bool {
        candidate_ids(candidate)
            .into_iter()
            .any(|id| self.selectors.iter().any(|selector| selector == id))
    }
}

/// How one candidate relates to the baseline.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum BaselineMatch {
    /// A baseline entry names this gap.
    Identity,
    /// Only the legacy `path:line:static_class` selector matched.
    LegacyFallback,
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

    /// The clause a new-gap reason adds when the baseline holds a near match.
    pub(super) fn reason_suffix(&self) -> Option<String> {
        match self {
            Self::New(NewGap::ChangedSinceReview { divergence }) => Some(format!(
                "; the baseline entry at this position names a different gap ({divergence}), so it does not cover this one"
            )),
            Self::New(NewGap::ExceedsBaseline { entries, present }) => Some(format!(
                "; {present} gaps share this identity and the baseline covers {entries}"
            )),
            Self::New(NewGap::Unlisted) | Self::Identity | Self::LegacyFallback => None,
        }
    }
}

/// Match every candidate, in candidate order.
pub(super) fn match_baseline(
    candidates: &[GateCandidate],
    baseline: &BaselineIndex,
) -> Vec<BaselineMatch> {
    let mut matches = vec![None; candidates.len()];
    for group in canonical_groups(candidates, baseline).values() {
        pair_group(group, candidates, baseline, &mut matches);
    }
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

fn canonical_groups(
    candidates: &[GateCandidate],
    baseline: &BaselineIndex,
) -> BTreeMap<String, CanonicalGroup> {
    let mut groups = BTreeMap::<String, CanonicalGroup>::new();
    for (slot, entry) in baseline.entries.iter().enumerate() {
        if let Some(id) = entry.canonical_gap_id.as_deref() {
            for alias in baseline_gap_identity_aliases(id) {
                groups.entry(alias).or_default().entries.push(slot);
            }
        }
    }
    for (index, candidate) in candidates.iter().enumerate() {
        for id in candidate_ids(candidate) {
            for alias in baseline_gap_identity_aliases(id) {
                if let Some(group) = groups.get_mut(&alias)
                    && !group.candidates.contains(&index)
                {
                    group.candidates.push(index);
                }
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
            free.remove(position);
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
        free.truncate(if covered {
            free.len() - ranked.len()
        } else {
            0
        });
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
            .into_iter()
            .filter_map(|id| self.selectors.get(id))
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
                canonical_identity_divergence_recorded(
                    entry.canonical_gap_id.as_deref(),
                    candidate,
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
fn candidate_ids(candidate: &GateCandidate) -> Vec<&str> {
    [
        candidate.canonical_gap_id.as_deref(),
        candidate.check_gap_id.as_deref(),
        candidate.gap_id.as_deref(),
        candidate.seam_id.as_deref(),
        Some(candidate.source_id.as_str()),
    ]
    .into_iter()
    .flatten()
    .filter(|id| !id.is_empty())
    .collect()
}

fn canonical_identity_divergence_recorded(
    baseline: Option<&str>,
    candidate: &GateCandidate,
) -> Option<String> {
    let baseline = baseline?;
    let current = candidate
        .canonical_gap_id
        .as_deref()
        .or(candidate.check_gap_id.as_deref())?;
    if baseline_gap_identity_aliases(baseline)
        .iter()
        .any(|alias| baseline_gap_identity_aliases(current).contains(alias))
    {
        return None;
    }
    canonical_identity_divergence(Some(baseline), Some(current))
}

pub(super) fn baseline_index_from_value(value: &Value) -> BaselineIndex {
    let mut entries = Vec::new();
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
            let entry = BaselineEntry {
                // Same lookup and precedence as `ripr baseline diff` (#1964).
                canonical_gap_id: canonical_gap_id_from_value(item),
                selectors: selectors
                    .iter()
                    .filter_map(|pointer| identity_text(item, pointer))
                    .collect(),
                fallback: (array == "entries")
                    .then(|| identity_text(item, "/identity/fallback"))
                    .flatten(),
            };
            if entry.has_identity() {
                entries.push(entry);
            }
        }
    }
    BaselineIndex { entries }
}

fn identity_text(item: &Value, pointer: &str) -> Option<String> {
    item.pointer(pointer)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests;
