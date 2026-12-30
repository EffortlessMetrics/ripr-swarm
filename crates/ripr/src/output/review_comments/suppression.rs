//! Policy suppression for diff-scoped review comments (#13895).
//!
//! `ripr check --suppression-policy` marks findings suppressed. Review-comments
//! reaches the gate through seams, so the same decision has to reach seams:
//! this module only joins seams to the shared matcher in
//! [`crate::output::suppressions`] (the single owner of entry parsing,
//! expiry, `finding_id`, `path` glob and `path` + `function` selection). It
//! never decides what a selector means.
//!
//! Suppressed seams move to the document's existing `suppressed` array, which
//! `gate evaluate` already reads as non-blocking. Nothing is hidden: the seam
//! id, location and the matching policy entry stay visible.

use crate::analysis::ClassifiedSeam;
use crate::output::suppressions::{
    CheckSuppressionCandidate, SuppressionEntry, SuppressionKind, apply_check_suppressions,
    current_iso_date, exposure_gap_suppression_entries, function_selector_label, is_expired,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;

/// The `reason` a policy-suppressed seam carries in the `suppressed` array.
pub(crate) const SUPPRESSED_BY_POLICY_REASON: &str = "suppressed_by_policy";

/// One finding a `ripr check --json` document marks `suppressed: true`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CheckOutputSuppressedFinding {
    pub(crate) finding_id: String,
    /// The check document's `suppressed_by` selector label.
    pub(crate) selector: String,
}

/// Suppression inputs for one review-comments run: an explicit policy file
/// and/or the suppressions a `--check-output` document already recorded. When
/// both are present the union applies; the policy names the entry first.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReviewCommentsSuppression {
    policy: Option<LoadedPolicy>,
    check_output: Vec<CheckOutputSuppressedFinding>,
    today: String,
    /// Check-finding ids more than one seam of the whole diff-scoped
    /// inventory can be named by. `None` means the inventory was not
    /// supplied, so no id can be shown unique and id entries fail closed.
    shared_ids: Option<BTreeSet<String>>,
}

#[derive(Clone, Debug)]
struct LoadedPolicy {
    path: String,
    entries: Vec<SuppressionEntry>,
}

/// Outcome of resolving suppression against the selected seams.
#[derive(Debug, Default)]
pub(crate) struct ResolvedSeamSuppression {
    /// Seam id to the human message naming the matching entry.
    pub(crate) by_seam: BTreeMap<String, String>,
    /// Expired and ambiguous-selector warnings (never "unmatched" noise: a
    /// repository-wide policy rarely matches every diff).
    pub(crate) warnings: Vec<String>,
}

impl ReviewCommentsSuppression {
    pub(crate) fn new(
        policy_path: Option<String>,
        policy_entries: Vec<SuppressionEntry>,
        check_output: Vec<CheckOutputSuppressedFinding>,
    ) -> Self {
        Self::with_today(
            policy_path,
            policy_entries,
            check_output,
            current_iso_date(),
        )
    }

    pub(crate) fn with_today(
        policy_path: Option<String>,
        policy_entries: Vec<SuppressionEntry>,
        check_output: Vec<CheckOutputSuppressedFinding>,
        today: String,
    ) -> Self {
        Self {
            policy: policy_path.map(|path| LoadedPolicy {
                path,
                entries: exposure_gap_suppression_entries(&policy_entries),
            }),
            check_output,
            today,
            shared_ids: None,
        }
    }

    /// Supplies the ids shared by several seams of the full diff-scoped
    /// inventory (not only the selected or capped subset).
    pub(crate) fn with_inventory_shared_ids(mut self, shared_ids: BTreeSet<String>) -> Self {
        self.shared_ids = Some(shared_ids);
        self
    }

    pub(crate) fn resolve(
        &self,
        root: &Path,
        seams: &[&ClassifiedSeam],
    ) -> ResolvedSeamSuppression {
        let mut resolved = ResolvedSeamSuppression::default();
        if let Some(policy) = &self.policy {
            // A `static_class` narrowing names an exposure class; a review
            // seam carries a grip class from a different vocabulary, so the
            // entry can never be shown to apply. Say so; never apply it
            // unnarrowed.
            let (narrowed, applicable): (Vec<&SuppressionEntry>, Vec<&SuppressionEntry>) = policy
                .entries
                .iter()
                .partition(|entry| entry.static_class.is_some());
            for entry in narrowed {
                resolved.warnings.push(format!(
                    "exposure_gap suppression `{}` uses static_class, which does not apply to review-comments seams; entry not applied",
                    entry_label(entry)
                ));
            }
            let applicable: Vec<SuppressionEntry> = applicable.into_iter().cloned().collect();
            let (candidates, ambiguous) = CheckSuppressionCandidate::for_seams(
                root,
                seams,
                &applicable,
                self.shared_ids.as_ref(),
            );
            resolved.warnings.extend(ambiguous);
            let (matched, warnings) =
                apply_check_suppressions(&candidates, &applicable, &self.today);
            resolved
                .warnings
                .extend(warnings.into_iter().filter(|w| w.starts_with("expired ")));
            for (seam_id, selector) in matched {
                // The entry's own owner and reason, so a reader can ask the
                // right person (#21201). Several live entries can share one
                // selector; the matcher applies the first.
                let recorded = applicable
                    .iter()
                    .find(|entry| {
                        entry_label(entry) == selector
                            && !is_expired(entry.expires.as_deref(), &self.today)
                    })
                    .map(|entry| format!(" (owner: {}; reason: {})", entry.owner, entry.reason))
                    .unwrap_or_default();
                resolved.by_seam.insert(
                    seam_id,
                    format!(
                        "Suppressed by suppression policy `{}` entry `{selector}`{recorded}.",
                        policy.path
                    ),
                );
            }
        }
        if !self.check_output.is_empty() {
            let entries = self.check_output_entries();
            let (candidates, ambiguous) = CheckSuppressionCandidate::for_seams(
                root,
                seams,
                &entries,
                self.shared_ids.as_ref(),
            );
            resolved.warnings.extend(ambiguous);
            let (matched, _) = apply_check_suppressions(&candidates, &entries, &self.today);
            for (seam_id, selector) in matched {
                resolved.by_seam.entry(seam_id).or_insert_with(|| {
                    format!(
                        "Suppressed in the --check-output document (finding `{selector}` was marked suppressed by the check run's policy)."
                    )
                });
            }
        }
        resolved.warnings.sort();
        resolved.warnings.dedup();
        resolved
    }

    /// Synthetic exposure-gap entries standing for what the check run already
    /// decided: one per suppressed finding id, bound to that identity alone.
    /// The check run's `suppressed_by` selector is deliberately not widened to
    /// its owner function: that would drop any `static_class` narrowing the
    /// original entry carried and suppress seams the run left blocking.
    fn check_output_entries(&self) -> Vec<SuppressionEntry> {
        self.check_output
            .iter()
            .map(|item| synthetic_entry(&item.finding_id))
            .collect()
    }
}

fn entry_label(entry: &SuppressionEntry) -> String {
    match (&entry.finding_id, &entry.path, &entry.function) {
        (Some(id), _, _) => id.clone(),
        (None, Some(path), Some(function)) => function_selector_label(path, function),
        (None, Some(path), None) => path.clone(),
        (None, None, _) => "unselected".to_string(),
    }
}

/// Suppressed findings of a `ripr check --json` document (already validated
/// as a consumable producer envelope by the caller).
pub(crate) fn check_output_suppressed_findings(
    document: &Value,
) -> Vec<CheckOutputSuppressedFinding> {
    document
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|finding| finding.get("suppressed").and_then(Value::as_bool) == Some(true))
        .filter_map(|finding| {
            let finding_id = finding.get("id")?.as_str()?.to_string();
            let selector = finding
                .get("suppressed_by")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            Some(CheckOutputSuppressedFinding {
                finding_id,
                selector,
            })
        })
        .collect()
}

fn synthetic_entry(finding_id: &str) -> SuppressionEntry {
    SuppressionEntry {
        kind: SuppressionKind::ExposureGap,
        finding_id: Some(finding_id.to_string()),
        test: None,
        path: None,
        function: None,
        reason: "recorded by the check run".to_string(),
        owner: "check-output".to_string(),
        expires: None,
        scope: None,
        created_at: None,
        last_seen: None,
        review_by: None,
        expected_visibility: None,
        static_class: None,
        language: None,
        language_status: None,
        block_line: 0,
    }
}

#[cfg(test)]
mod tests;
