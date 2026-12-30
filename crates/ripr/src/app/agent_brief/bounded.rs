//! Bounded full-payload retention for the review-comments consumer.
//! Ranking and omission meaning stay in the parent agent-brief authority.
use super::*;

struct OwnedCandidate {
    ordinal: usize,
    entry: ClassifiedSeam,
    why_now: AgentBriefWhyNow,
    second_stage: bool,
    // #21204: matched the working set on a changed line or in a changed
    // function, so it is kept past the cap for the gate to judge.
    scoped: bool,
    twin: Option<(TwinRole, String)>,
}

impl OwnedCandidate {
    fn selected(&self) -> AgentBriefSelectedSeam<'_> {
        AgentBriefSelectedSeam {
            seam: &self.entry,
            why_now: self.why_now.clone(),
            arm_result: None,
        }
    }
}

#[derive(Clone)]
struct OmissionCount {
    kind: AgentBriefOmission,
    count: usize,
    // Ten global named omissions can hide at most ten occurrences of a kind.
    // Eleven positions suffice to recover its first unnamed occurrence.
    first_ordinals: Vec<usize>,
}

/// Time kept back when the second stage stops at its sub-budget (#12940).
/// Workers observe the expiry only between seams, and on ripr-swarm one
/// seam's evidence took up to 28 s, so the in-flight seams overrun the
/// sub-budget by about that much (measured: a 20 s reserve left the run
/// finishing at 600.0 of 600 s). Rendering the capped selection and writing
/// the artifacts take well under a second of the rest.
const SECOND_STAGE_RESERVE: std::time::Duration = std::time::Duration::from_mins(1);

/// Warning for a streamed selection that dropped retained seams before their
/// twins folded. PR guidance reads it to keep its cap disclosure
/// conservative (#17806).
pub(crate) const RETENTION_OVERFLOW_WARNING: &str = "streamed selection dropped seams past its retention bound before \
     return_value twins folded; lower-ranked visible seams may be missing \
     from this brief";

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
    unresolved_owners: BTreeMap<String, usize>,
    // Changed-scope gap seams withheld as static limitations (#13892);
    // fixed-size identity and message only, bounded by the changed scope.
    withheld_changed_gaps: Vec<AgentBriefWithheldChangedGap>,
    // Normalized file and line of each static-limited omission (#20321). The
    // second stage's lines stay after a budget stop: they can only withhold
    // a function from `fully_judged_changed_functions`.
    unjudged_lines: BTreeSet<(String, usize)>,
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
    // #12940: the selection state as the first stage left it, kept while a
    // second stage that may stop early runs.
    first_stage: Option<FirstStageSelection>,
    // Seams the second stage still had to evaluate when its budget ran out.
    second_stage_stopped: Option<usize>,
}

/// The selection-bearing state after the first stage (#12940). Candidates
/// are not copied: the first stage's own are marked and kept in place.
struct FirstStageSelection {
    matched_scope: bool,
    visible_candidates: usize,
    candidates: usize,
    named_omissions: Vec<(usize, AgentBriefOmission, String)>,
    omission_counts: Vec<OmissionCount>,
    unresolved_owners: BTreeMap<String, usize>,
    withheld_changed_gaps: Vec<AgentBriefWithheldChangedGap>,
    visible_error_variants: BTreeSet<String>,
    visible_return_values: BTreeMap<String, usize>,
    folded_twins: usize,
    retention_overflow: bool,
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
            unresolved_owners: BTreeMap::new(),
            withheld_changed_gaps: Vec::new(),
            unjudged_lines: BTreeSet::new(),
            seen_ids: BTreeSet::new(),
            visible_error_variants: BTreeSet::new(),
            visible_return_values: BTreeMap::new(),
            folded_twins: 0,
            retention_overflow: false,
            named_ids_once: BTreeSet::new(),
            named_ids_shared: BTreeSet::new(),
            first_stage: None,
            second_stage_stopped: None,
        })
    }

    /// Whether any observed seam matched the working set. Until one does the
    /// candidates are repo-actionable fallback picks drawn only from what the
    /// scoped inventory evaluated, so a caller wanting the repo-wide fallback
    /// must select over the complete inventory instead (#17504).
    pub(crate) fn matched_scope(&self) -> bool {
        self.matched_scope
    }

    /// Seams classified and handed to this consumer so far, whether retained,
    /// omitted by policy or ignored as fallback. A run stopped by its budget
    /// reports this as work done, never as a completed inventory.
    pub(crate) fn observed_seams(&self) -> usize {
        self.seen_ids.len()
    }

    /// Seams the second stage still had to evaluate when its sub-budget ran
    /// out (#12940); `None` when it finished or never ran. The selection then
    /// holds only what the first stage found.
    pub(crate) fn second_stage_stopped(&self) -> Option<usize> {
        self.second_stage_stopped
    }

    fn begin_second_stage(&mut self) {
        self.first_stage = Some(FirstStageSelection {
            matched_scope: self.matched_scope,
            visible_candidates: self.visible_candidates,
            candidates: self.candidates.len(),
            named_omissions: self.named_omissions.clone(),
            omission_counts: self.omission_counts.clone(),
            unresolved_owners: self.unresolved_owners.clone(),
            withheld_changed_gaps: self.withheld_changed_gaps.clone(),
            visible_error_variants: self.visible_error_variants.clone(),
            visible_return_values: self.visible_return_values.clone(),
            folded_twins: self.folded_twins,
            retention_overflow: self.retention_overflow,
        });
    }

    /// Restores the first-stage selection (#12940): the seams on changed
    /// lines and in changed owners, which `retain_top` keeps through the
    /// second stage. The second stage's partial picks are dropped, since
    /// unevaluated seams could outrank them. This is the first-stage
    /// selection, not the head of a complete one: a changed-owner seam whose
    /// why-now reason is a related test can rank level with second-stage
    /// matches. A first-stage candidate that a second-stage twin folded away
    /// cannot come back; that is disclosed as overflow.
    fn stop_second_stage(&mut self, pending: usize) {
        self.second_stage_stopped = Some(pending);
        let Some(first) = self.first_stage.take() else {
            return;
        };
        self.candidates.retain(|candidate| !candidate.second_stage);
        let lost = self.candidates.len() < first.candidates;
        self.matched_scope = first.matched_scope;
        self.visible_candidates = first.visible_candidates;
        self.named_omissions = first.named_omissions;
        self.omission_counts = first.omission_counts;
        self.unresolved_owners = first.unresolved_owners;
        self.withheld_changed_gaps = first.withheld_changed_gaps;
        self.visible_error_variants = first.visible_error_variants;
        self.visible_return_values = first.visible_return_values;
        self.folded_twins = first.folded_twins;
        self.retention_overflow = first.retention_overflow || lost;
        if !self.matched_scope {
            // A first stage that matched nothing holds only fallback picks,
            // which a complete run would choose over the whole inventory.
            self.candidates.clear();
            self.visible_candidates = 0;
        }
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
        let scoped = direct.is_some() && self.changed_scope.contains(&entry.seam);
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
        let candidate = OwnedCandidate {
            ordinal,
            second_stage: self.first_stage.is_some(),
            scoped,
            twin: twin_key(&entry.seam),
            entry,
            why_now,
        };
        // The list stays ranked: a changed-scope seam is never dropped, so a
        // large diff must not re-sort it on every observation.
        let policy = self.policy;
        let position = self.candidates.partition_point(|retained| {
            compare_selected_parts(
                &retained.entry,
                &retained.why_now,
                &candidate.entry,
                &candidate.why_now,
                policy,
            )
            .then(retained.ordinal.cmp(&candidate.ordinal))
                == Ordering::Less
        });
        self.candidates.insert(position, candidate);
        self.retain_top();
        Ok(())
    }

    /// Keeps the candidates that can still reach the final top `limit`. A
    /// return-value seam with a twin key may fold when its error-variant twin
    /// arrives, so it does not count toward the cap until then; truncating it
    /// as a definite survivor would drop the seam the complete selection shows
    /// in its place.
    ///
    /// A seam on a changed line or in a changed function is never dropped:
    /// the gate judges each one the cap cuts (#21204). Retention of every
    /// other seam stays bounded at twice the cap. When more unmatched
    /// twins than that rank ahead of the cap, a seam the complete selection
    /// could show may be dropped; `retention_overflow` records it so the
    /// selection says so instead of claiming parity.
    fn retain_top(&mut self) {
        let mut definite = 0usize;
        let mut kept = 0usize;
        let mut overflow = false;
        let limit = self.limit;
        let bound = limit.saturating_mul(2);
        // #12940: while the second stage runs, its seams never evict a
        // first-stage candidate, so a budget stop can restore every one. The
        // first stage's own retention bounds them, so payloads stay within
        // four times the cap.
        let protect = self.first_stage.is_some();
        self.candidates.retain(|candidate| {
            let protected = candidate.scoped || (protect && !candidate.second_stage);
            if definite >= limit && !protected {
                return false;
            }
            if kept >= bound && !protected {
                overflow = true;
                return false;
            }
            kept += 1;
            if !matches!(candidate.twin, Some((TwinRole::ReturnValue, _))) {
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
                            &candidate.twin,
                            Some((TwinRole::ReturnValue, retained)) if *retained == key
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
        count_unresolved_owner(&mut self.unresolved_owners, entry, kind);
        if kind.is_static_limited() {
            self.unjudged_lines.insert(seam_line_key(&entry.seam));
        }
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
        let (shown, past_cap) = self
            .candidates
            .split_at(self.candidates.len().min(self.limit));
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
        if !self.matched_scope && self.second_stage_stopped.is_none() {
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
                warnings.push(RETENTION_OVERFLOW_WARNING.to_string());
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
            top_seams: shown.iter().map(OwnedCandidate::selected).collect(),
            cut_scoped_seams: past_cap
                .iter()
                .filter(|item| item.scoped)
                .map(OwnedCandidate::selected)
                .collect(),
            warnings,
            omitted_by_cap: omitted,
            omitted_by_policy: self.omission_counts.iter().map(|item| item.count).sum(),
            withheld_changed_gaps: {
                let mut gaps = self.withheld_changed_gaps.clone();
                sort_withheld_changed_gaps(&mut gaps);
                gaps
            },
            omitted_unresolved_new_owners: new_owners(self.working_set, &self.unresolved_owners),
            omitted_unresolved_owners: self.unresolved_owners.clone(),
            fully_judged_changed_functions: fully_judged_changed_functions(
                self.working_set,
                &self.unjudged_lines,
            ),
            omitted_static_limited: self
                .omission_counts
                .iter()
                .filter(|item| item.kind.is_static_limited())
                .map(|item| item.count)
                .sum(),
            omitted_strongly_gripped: self
                .omission_counts
                .iter()
                .filter(|item| item.kind.is_strongly_gripped())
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

    fn second_stage_reserve(&self) -> Option<std::time::Duration> {
        Some(SECOND_STAGE_RESERVE)
    }

    fn begin_second_stage(&mut self) {
        self.begin_second_stage();
    }

    fn second_stage_stopped(&mut self, pending: usize) {
        self.stop_second_stage(pending);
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
