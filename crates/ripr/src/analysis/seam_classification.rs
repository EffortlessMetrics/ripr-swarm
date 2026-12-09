//! Seam classification per RIPR-SPEC-0005, v1.
//!
//! Maps `TestGripEvidence` produced by `analysis::test_grip_evidence`
//! into a single `SeamGripClass` per seam. Pure data transformation:
//! no I/O, no rendering, no badge policy. The
//! `output/repo-exposure-report-v1` work item is the first consumer.
//!
//! Classification rules (priority order, top wins):
//!
//! 1. `reach == No`                                     → `Ungripped`
//! 2. any stage `== Opaque`                              → `Opaque`
//! 3. all five stages `== Yes`                           → `StronglyGripped`
//! 4. `discriminate == No`                               → `ReachableUnrevealed`
//! 5. `activate != Unknown` and (`discriminate == Weak`
//!    or `missing_discriminators` non-empty)             → `WeaklyGripped`
//! 6. `activate == Unknown`                              → `ActivationUnknown`
//! 7. `propagate == Unknown`                             → `PropagationUnknown`
//! 8. `observe == Unknown`                               → `ObservationUnknown`
//! 9. `discriminate == Unknown`                          → `DiscriminationUnknown`
//! 10. fallback                                          → `Opaque`
//!
//! `reach == Weak` (related tests only share the owner's file, module or an
//! asserted token, yet something may run the owner unseen) never satisfies
//! rule 3; with every other stage `Yes` it falls back to `Opaque` (#5335).
//!
//! `Intentional` and `Suppressed` are reserved variants. The classifier
//! does not emit them today; a follow-up PR will consult declared test
//! intent (`.ripr/intents.toml`-style) and reasoned suppressions
//! (`.ripr/suppressions.toml`) and post-process the natural class
//! into one of those two.

use super::seams::{RepoSeam, SeamGripClass, SeamId};
use super::test_grip_evidence::TestGripEvidence;
use crate::domain::StageState;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::cell::Cell;
#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::HashMap;

/// A seam paired with its evidence and the resulting grip class.
/// Crate-private; the report PR consumes `Vec<ClassifiedSeam>` directly.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ClassifiedSeam {
    pub(crate) seam: RepoSeam,
    pub(crate) evidence: TestGripEvidence,
    pub(crate) class: SeamGripClass,
}

#[cfg(test)]
thread_local! {
    static CLASSIFIED_SEAM_CLONES: Cell<usize> = const { Cell::new(0) };
}

impl Clone for ClassifiedSeam {
    fn clone(&self) -> Self {
        #[cfg(test)]
        CLASSIFIED_SEAM_CLONES.with(|count| count.set(count.get().saturating_add(1)));
        Self {
            seam: self.seam.clone(),
            evidence: self.evidence.clone(),
            class: self.class,
        }
    }
}

#[cfg(test)]
pub(crate) fn classified_seam_clone_count() -> usize {
    CLASSIFIED_SEAM_CLONES.with(Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_classified_seam_clone_count() {
    CLASSIFIED_SEAM_CLONES.with(|count| count.set(0));
}

/// Compact per-class count summary for repo-scoped consumers that only
/// need headline counts, not full per-seam evidence. This keeps badge
/// rendering from loading or writing the much larger `ClassifiedSeam`
/// fact cache.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SeamGripClassCounts {
    analyzed_seams: usize,
    counts: BTreeMap<SeamGripClass, usize>,
}

#[cfg(test)]
impl SeamGripClassCounts {
    pub(crate) fn new(analyzed_seams: usize) -> Self {
        let mut counts = BTreeMap::new();
        for class in SeamGripClass::ALL {
            counts.insert(class, 0);
        }
        Self {
            analyzed_seams,
            counts,
        }
    }

    pub(crate) fn increment(&mut self, class: SeamGripClass) {
        let entry = self.counts.entry(class).or_insert(0);
        *entry += 1;
    }

    pub(crate) fn analyzed_seams(&self) -> usize {
        self.analyzed_seams
    }

    pub(crate) fn count_for(&self, class: SeamGripClass) -> usize {
        self.counts.get(&class).copied().unwrap_or(0)
    }
}

/// Apply the classification rules in priority order.
pub(crate) fn classify_seam(_seam: &RepoSeam, evidence: &TestGripEvidence) -> SeamGripClass {
    if evidence.reach.state == StageState::No {
        return SeamGripClass::Ungripped;
    }

    if any_stage_opaque(evidence) {
        return SeamGripClass::Opaque;
    }

    if all_stages_yes(evidence) {
        return SeamGripClass::StronglyGripped;
    }

    if evidence.discriminate.state == StageState::No {
        return SeamGripClass::ReachableUnrevealed;
    }

    // Weak grip is a claim about tests that run the seam: their oracle is
    // weak, or the activation values they pass miss a needed discriminator.
    // With activation unknown ripr has not established that any related
    // test runs the seam (a same-file relation, or #4214's boundary hint
    // with no observed value), so the seam falls through to
    // `ActivationUnknown` instead of ranking as a weak-grip gap.
    if evidence.activate.state != StageState::Unknown
        && (evidence.discriminate.state == StageState::Weak
            || !evidence.missing_discriminators.is_empty())
    {
        return SeamGripClass::WeaklyGripped;
    }

    if evidence.activate.state == StageState::Unknown {
        return SeamGripClass::ActivationUnknown;
    }
    if evidence.propagate.state == StageState::Unknown {
        return SeamGripClass::PropagationUnknown;
    }
    if evidence.observe.state == StageState::Unknown {
        return SeamGripClass::ObservationUnknown;
    }
    if evidence.discriminate.state == StageState::Unknown {
        return SeamGripClass::DiscriminationUnknown;
    }

    SeamGripClass::Opaque
}

/// Classify each seam by pairing it with its matching evidence record.
///
/// Pairing is done by `seam_id`, not by index, because
/// `evidence_for_seams` sorts its output by `seam_id` while the
/// inventory walker sorts seams by `(file, byte_offset, kind, owner)`.
/// Index-alignment would silently misattribute evidence to seams once
/// the input has more than one seam — caught by chatgpt-codex during
/// review and pinned by `classify_seams_pairs_evidence_by_seam_id`.
///
/// Seams without a matching evidence record are skipped. The inventory
/// walker always builds evidence for every seam, so this only filters
/// out genuinely orphaned input.
pub(crate) fn classify_seams(
    seams: &[RepoSeam],
    evidence: &[TestGripEvidence],
) -> Vec<ClassifiedSeam> {
    let evidence_by_id: HashMap<&SeamId, &TestGripEvidence> =
        evidence.iter().map(|ev| (&ev.seam_id, ev)).collect();
    seams
        .iter()
        .filter_map(|seam| {
            let ev = evidence_by_id.get(seam.id())?;
            Some(ClassifiedSeam {
                seam: seam.clone(),
                evidence: (*ev).clone(),
                class: classify_seam(seam, ev),
            })
        })
        .collect()
}

pub(crate) fn classify_seams_owned(
    seams: Vec<RepoSeam>,
    evidence: Vec<TestGripEvidence>,
) -> Vec<ClassifiedSeam> {
    let mut evidence_by_id: HashMap<SeamId, TestGripEvidence> = evidence
        .into_iter()
        .map(|ev| (ev.seam_id.clone(), ev))
        .collect();
    seams
        .into_iter()
        .filter_map(|seam| {
            let ev = evidence_by_id.remove(seam.id())?;
            let class = classify_seam(&seam, &ev);
            Some(ClassifiedSeam {
                seam,
                evidence: ev,
                class,
            })
        })
        .collect()
}

fn any_stage_opaque(evidence: &TestGripEvidence) -> bool {
    matches!(evidence.reach.state, StageState::Opaque)
        || matches!(evidence.activate.state, StageState::Opaque)
        || matches!(evidence.propagate.state, StageState::Opaque)
        || matches!(evidence.observe.state, StageState::Opaque)
        || matches!(evidence.discriminate.state, StageState::Opaque)
}

fn all_stages_yes(evidence: &TestGripEvidence) -> bool {
    evidence.reach.state == StageState::Yes
        && evidence.activate.state == StageState::Yes
        && evidence.propagate.state == StageState::Yes
        && evidence.observe.state == StageState::Yes
        && evidence.discriminate.state == StageState::Yes
        && evidence.missing_discriminators.is_empty()
}

#[cfg(test)]
mod tests;
