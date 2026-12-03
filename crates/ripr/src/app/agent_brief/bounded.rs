//! Bounded full-payload retention for the review-comments consumer.
//! Ranking and omission meaning stay in the parent agent-brief authority.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

struct OwnedCandidate {
    ordinal: usize,
    entry: ClassifiedSeam,
    why_now: AgentBriefWhyNow,
}

struct OmissionCount {
    kind: AgentBriefOmission,
    count: usize,
    // Ten global named omissions can hide at most ten occurrences of a kind.
    // Eleven positions suffice to recover its first unnamed occurrence.
    first_ordinals: Vec<usize>,
}

pub(crate) struct BoundedAgentBrief<'a> {
    working_set: &'a AgentBriefResolvedWorkingSet,
    normalized: NormalizedAgentBriefWorkingSet<'a>,
    changed_scope: AgentBriefChangedScope<'a>,
    policy: AgentBriefPolicy<'a>,
    requested: usize,
    limit: usize,
    matched_scope: bool,
    visible_candidates: usize,
    candidates: Vec<OwnedCandidate>,
    named_omissions: Vec<(usize, AgentBriefOmission, String)>,
    omission_counts: Vec<OmissionCount>,
    // Changed-scope gap seams withheld as static limitations (#13892);
    // fixed-size identity and message only, bounded by the changed scope.
    withheld_changed_gaps: Vec<AgentBriefWithheldChangedGap>,
    // Only fixed-size identities, never discarded evidence payloads.
    seen_ids: BTreeSet<String>,
    // #14702 twin keys of visible seams. A key names file, line and
    // expression, so these stay bounded by the visible inventory, not payloads.
    visible_error_variants: BTreeSet<String>,
    visible_return_values: BTreeMap<String, usize>,
    folded_twins: usize,
    retention_overflow: bool,
    // Check-finding ids (#13895) minted by more than one observed seam. Ids
    // are fixed-size text; evidence payloads are never kept here.
    named_ids_once: BTreeSet<String>,
    named_ids_shared: BTreeSet<String>,
}

impl<'a> BoundedAgentBrief<'a> {
    pub(crate) fn new(
        working_set: &'a AgentBriefResolvedWorkingSet,
        requested: usize,
        policy: AgentBriefPolicy<'a>,
    ) -> Result<Self, String> {
        if working_set.seam_id.is_some() {
            return Err(
                "streamed review selection does not accept an explicit seam-id scope; remove the seam-id scope, or request the brief without streaming".into(),
            );
        }
        Ok(Self {
            working_set,
            normalized: NormalizedAgentBriefWorkingSet::new(working_set),
            changed_scope: AgentBriefChangedScope::new(working_set),
            policy,
            requested,
            limit: normalize_requested_max(requested),
            matched_scope: false,
            visible_candidates: 0,
            candidates: Vec::new(),
            named_omissions: Vec::new(),
            omission_counts: Vec::new(),
            withheld_changed_gaps: Vec::new(),
            seen_ids: BTreeSet::new(),
            visible_error_variants: BTreeSet::new(),
            visible_return_values: BTreeMap::new(),
            folded_twins: 0,
            retention_overflow: false,
            named_ids_once: BTreeSet::new(),
            named_ids_shared: BTreeSet::new(),
        })
    }

    /// Seams classified and handed to this consumer so far, whether retained,
    /// omitted by policy or ignored as fallback. A run stopped by its budget
    /// reports this as work done, never as a completed inventory.
    pub(crate) fn observed_seams(&self) -> usize {
        self.seen_ids.len()
    }

    /// Check-finding ids that more than one observed seam can be named by,
    /// over every seam this consumer saw (not only the selected ones).
    pub(crate) fn shared_named_ids(&self) -> BTreeSet<String> {
        self.named_ids_shared.clone()
    }

    pub(crate) fn observe(&mut self, ordinal: usize, entry: ClassifiedSeam) -> Result<(), String> {
        if !self.seen_ids.insert(entry.seam.id().as_str().to_string()) {
            return Err("duplicate seam identity in streamed review evidence".into());
        }
        for id in crate::analysis::canonical_gap::seam_nameable_ids(&entry) {
            if !self.named_ids_once.insert(id.clone()) {
                self.named_ids_shared.insert(id);
            }
        }
        let direct = why_now_for(&entry, &self.normalized);
        let why_now = if let Some(why_now) = direct {
            if !self.matched_scope {
                // Fallback never contributes once any scoped seam is represented,
                // even when every matching seam is configured off/non-actionable.
                self.matched_scope = true;
                self.visible_candidates = 0;
                self.candidates.clear();
                self.visible_error_variants.clear();
                self.visible_return_values.clear();
                self.folded_twins = 0;
                self.retention_overflow = false;
            }
            if let Some(omission) = AgentBriefOmission::for_entry(&entry, self.policy) {
                self.withheld_changed_gaps
                    .extend(AgentBriefWithheldChangedGap::for_omission(
                        &entry,
                        &self.normalized,
                        omission,
                    ));
                self.record_omission(ordinal, &entry, omission)?;
                return Ok(());
            }
            why_now
        } else {
            if self.matched_scope || agent_brief_omission_reason(&entry, self.policy).is_some() {
                return Ok(());
            }
            AgentBriefWhyNow {
                reason: AgentBriefWhyNowReason::RepoActionableFallback,
                confidence: AgentBriefWhyNowConfidence::Low,
                evidence: "no working-set seam matched; selected a repo-actionable seam"
                    .to_string(),
            }
        };
        if !self.fold_twin(&entry)? {
            return Ok(());
        }
        self.visible_candidates = self
            .visible_candidates
            .checked_add(1)
            .ok_or("streamed review candidate count overflow")?;
        self.candidates.push(OwnedCandidate {
            ordinal,
            entry,
            why_now,
        });
        let policy = self.policy;
        self.candidates.sort_by(|left, right| {
            compare_selected_parts(
                &left.entry,
                &left.why_now,
                &right.entry,
                &right.why_now,
                policy,
            )
            .then(left.ordinal.cmp(&right.ordinal))
        });
        self.retain_top();
        Ok(())
    }

    /// Keeps the candidates that can still reach the final top `limit`. A
    /// return-value seam with a twin key may fold when its error-variant twin
    /// arrives, so it does not count toward the cap until then; truncating it
    /// as a definite survivor would drop the seam the complete selection shows
    /// in its place.
    ///
    /// Payload retention stays bounded at twice the cap. When more unmatched
    /// twins than that rank ahead of the cap, a seam the complete selection
    /// could show may be dropped; `retention_overflow` records it so the
    /// selection says so instead of claiming parity.
    fn retain_top(&mut self) {
        let mut definite = 0usize;
        let mut kept = 0usize;
        let mut overflow = false;
        let limit = self.limit;
        let bound = limit.saturating_mul(2);
        self.candidates.retain(|candidate| {
            if definite >= limit {
                return false;
            }
            if kept >= bound {
                overflow = true;
                return false;
            }
            kept += 1;
            if !matches!(
                twin_key(&candidate.entry.seam),
                Some((TwinRole::ReturnValue, _))
            ) {
                definite += 1;
            }
            true
        });
        self.retention_overflow |= overflow;
    }

    /// Applies #14702 folding to a visible seam, matching the complete
    /// selection whichever twin arrives first. Returns false when the seam
    /// folds into an already visible error-variant twin.
    fn fold_twin(&mut self, entry: &ClassifiedSeam) -> Result<bool, String> {
        match twin_key(&entry.seam) {
            Some((TwinRole::ReturnValue, key)) => {
                if self.visible_error_variants.contains(&key) {
                    self.folded_twins = self
                        .folded_twins
                        .checked_add(1)
                        .ok_or("streamed review fold count overflow")?;
                    return Ok(false);
                }
                let count = self.visible_return_values.entry(key).or_insert(0);
                *count = count
                    .checked_add(1)
                    .ok_or("streamed review fold count overflow")?;
            }
            Some((TwinRole::ErrorVariant, key)) => {
                if let Some(twins) = self.visible_return_values.remove(&key) {
                    self.visible_candidates = self
                        .visible_candidates
                        .checked_sub(twins)
                        .ok_or("streamed review fold accounting incomplete")?;
                    self.folded_twins = self
                        .folded_twins
                        .checked_add(twins)
                        .ok_or("streamed review fold count overflow")?;
                    self.candidates.retain(|candidate| {
                        !matches!(
                            twin_key(&candidate.entry.seam),
                            Some((TwinRole::ReturnValue, retained)) if retained == key
                        )
                    });
                }
                self.visible_error_variants.insert(key);
            }
            None => {}
        }
        Ok(true)
    }

    fn record_omission(
        &mut self,
        ordinal: usize,
        entry: &ClassifiedSeam,
        kind: AgentBriefOmission,
    ) -> Result<(), String> {
        let position = self
            .omission_counts
            .iter()
            .position(|item| item.kind == kind);
        let position = match position {
            Some(position) => position,
            None => {
                self.omission_counts.push(OmissionCount {
                    kind,
                    count: 0,
                    first_ordinals: Vec::new(),
                });
                self.omission_counts.len() - 1
            }
        };
        let count = &mut self.omission_counts[position];
        count.count = count
            .count
            .checked_add(1)
            .ok_or("streamed review omission count overflow")?;
        count.first_ordinals.push(ordinal);
        count.first_ordinals.sort_unstable();
        count
            .first_ordinals
            .truncate(AGENT_BRIEF_MAX_NAMED_OMISSIONS + 1);
        self.named_omissions.push((
            ordinal,
            kind,
            format!(
                "{} at {}:{}",
                entry.seam.id().as_str(),
                display_path(entry.seam.file()),
                entry.seam.display_line()
            ),
        ));
        self.named_omissions.sort_by_key(|item| item.0);
        self.named_omissions
            .truncate(AGENT_BRIEF_MAX_NAMED_OMISSIONS);
        Ok(())
    }

    pub(crate) fn selection(&self) -> Result<AgentBriefSelection<'_>, String> {
        // Unfolded return-value twins may be retained past the cap; only the
        // first `limit` are shown.
        let shown = &self.candidates[..self.candidates.len().min(self.limit)];
        let mut warnings = grouped_omission_warnings(
            self.named_omissions
                .iter()
                .map(|item| (item.1, item.2.clone())),
        );
        let mut more = Vec::new();
        for item in &self.omission_counts {
            let named = self
                .named_omissions
                .iter()
                .filter(|named| named.1 == item.kind)
                .count();
            let count = item
                .count
                .checked_sub(named)
                .ok_or("streamed review omission accounting incomplete")?;
            if count == 0 {
                continue;
            }
            let first = item
                .first_ordinals
                .iter()
                .find(|ordinal| {
                    !self
                        .named_omissions
                        .iter()
                        .any(|named| named.0 == **ordinal)
                })
                .copied()
                .ok_or("streamed review omission ordering incomplete")?;
            more.push((first, item.kind.more(count)));
        }
        more.sort_by_key(|item| item.0);
        warnings.extend(more.into_iter().map(|item| item.1));
        if !self.matched_scope {
            warnings.push(if self.candidates.is_empty() {
                format!(
                    "No seams matched the requested scope (source: {}), and no other \
                 agent-actionable seam in the analyzed inventory is visible under the \
                 current config.",
                    self.working_set.source.as_str()
                )
            } else {
                format!(
                    "No seams matched the requested scope (source: {}); showing all \
                 repo-actionable seams instead — this is NOT a scoped result.",
                    self.working_set.source.as_str()
                )
            });
        }
        if let Some(warning) = folded_twin_warning(self.folded_twins) {
            warnings.push(warning);
            if self.retention_overflow {
                warnings.push(
                    "streamed selection dropped seams past its retention bound before \
                     return_value twins folded; lower-ranked visible seams may be missing \
                     from this brief"
                        .to_string(),
                );
            }
        }
        let omitted = self
            .visible_candidates
            .checked_sub(shown.len())
            .ok_or("streamed review candidate accounting incomplete")?;
        if omitted > 0 {
            warnings.push(format!(
                "{omitted} additional visible seams were omitted by the brief cap"
            ));
        }
        Ok(AgentBriefSelection {
            requested: self.requested,
            returned: shown.len(),
            default: DEFAULT_AGENT_BRIEF_MAX_SEAMS,
            hard_cap: AGENT_BRIEF_HARD_MAX_SEAMS,
            top_seams: shown
                .iter()
                .map(|item| AgentBriefSelectedSeam {
                    seam: &item.entry,
                    why_now: item.why_now.clone(),
                    arm_result: None,
                })
                .collect(),
            warnings,
            omitted_by_cap: omitted,
            omitted_by_policy: self.omission_counts.iter().map(|item| item.count).sum(),
            withheld_changed_gaps: {
                let mut gaps = self.withheld_changed_gaps.clone();
                sort_withheld_changed_gaps(&mut gaps);
                gaps
            },
            omitted_static_limited: self
                .omission_counts
                .iter()
                .filter(|item| item.kind.is_static_limited())
                .map(|item| item.count)
                .sum(),
        })
    }
}

impl crate::analysis::ScopedEvidenceConsumer for BoundedAgentBrief<'_> {
    fn in_first_stage(&self, seam: &RepoSeam) -> bool {
        self.changed_scope.contains(seam)
    }

    fn observe(&mut self, ordinal: usize, entry: ClassifiedSeam) -> Result<(), String> {
        self.observe(ordinal, entry)
    }

    fn first_stage_sufficient(&self) -> bool {
        self.changed_scope.fills_selection(
            self.candidates.iter().map(|item| &item.entry),
            self.requested,
            self.policy,
        )
    }

    fn retained_payloads(&self) -> usize {
        self.candidates.len()
    }

    fn second_stage_scope(&self) -> Option<crate::analysis::SecondStageScope<'_>> {
        // Fallback seams are discarded once any scoped seam is represented, so
        // narrowing is only sound after a first-stage seam matched.
        if !self.matched_scope {
            return None;
        }
        let scope = &self.changed_scope;
        Some(crate::analysis::SecondStageScope {
            keep_without_relation: Box::new(move |seam| scope.can_match_non_fallback(seam, false)),
            relation_pool: Box::new(move |file, line| {
                scope.related_test_can_raise_why_now(file, line)
            }),
            // Without edit attribution every test in a working-set file is in
            // the pool, which per-seam lookups cannot afford on a large test
            // file (#12940), so a non-empty pool then keeps every seam.
            relation_lookup: scope.knows_edited_tests(),
            counts_relation: super::related_test_counts_for_why_now,
        })
    }
}

#[cfg(test)]
mod tests;
