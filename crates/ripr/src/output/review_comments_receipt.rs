//! Review-comments run receipt DTO and JSON attachment helpers.
//!
//! Git identity resolution, cache identity, phase transitions, and atomic
//! persistence are owned by [`crate::app::review_comments_receipt`]. This
//! module exposes only the serializable receipt shape and rendering helpers
//! consumers need.

mod completion;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const REVIEW_COMMENTS_RECEIPT_SCHEMA_VERSION: &str = "0.2";

/// Named limitation category for a review-guidance dispatch refused at the
/// memory ceiling (#4388). Consumers match this category — not error prose —
/// when distinguishing an instrument-limited pass from a real gap.
pub(crate) const REVIEW_GUIDANCE_OVERSIZED_LIMITATION_CATEGORY: &str = "review_guidance_oversized";

/// Named limitation when `--check-output` is present but no compatible prepared
/// workspace handoff was supplied (#4692 compatibility route).
pub(crate) const REVIEW_GUIDANCE_INDEX_RECOMPUTE_LIMITATION_CATEGORY: &str =
    "review_guidance_index_recompute";

pub(crate) const REVIEW_GUIDANCE_INDEX_RECOMPUTE_REPAIR_ROUTE: &str =
    "analysis/review-guidance-index-handoff";

pub(crate) const REVIEW_GUIDANCE_INDEX_RECOMPUTE_NON_CLAIM: &str = "compatible analysis index reuse did not occur; guidance rebuilt the workspace index on the documented compatibility route";

/// Named limitation when the review-guidance second stage (related-test and
/// same-file seams) stopped at its share of the budget (#12940). The guidance
/// lists only seams on changed lines and in changed owner functions (the
/// first-stage selection) and says how many seams it skipped.
pub(crate) const REVIEW_GUIDANCE_BUDGET_PARTIAL_LIMITATION_CATEGORY: &str =
    "review_guidance_budget_partial";

pub(crate) const REVIEW_GUIDANCE_BUDGET_PARTIAL_NON_CLAIM: &str = "related-test and same-file review seams were not all evaluated; guidance lists only seams on changed lines and in changed owner functions, and no all-clear is claimed for the rest";

/// Non-claim added when the budget expires inside `canonical_analysis` (#11107).
/// Whether a partial classification may be stored and reused is an open design
/// question (what it may claim, and the exact inputs each classification read);
/// until it is settled nothing from the timed-out phase is kept.
pub(crate) const CANONICAL_ANALYSIS_NOT_RESUMABLE_NON_CLAIM: &str = "canonical_analysis work done before the timeout is not persisted; an unchanged retry restarts it and no reuse is claimed";

/// Named limitation when the tracked files the run read are not the content
/// of the `head_sha` commit (#19023): an uncommitted tracked edit, or a
/// checkout of another commit. The diff is the committed range; the evidence
/// is whatever was on disk.
pub(crate) const WORKTREE_DIFFERS_FROM_HEAD_LIMITATION_CATEGORY: &str =
    "worktree_differs_from_head";

pub(crate) const WORKTREE_DIFFERS_FROM_HEAD_NON_CLAIM: &str = "evidence was read from working-tree files that differ from head_sha; the guidance is not bound to head_sha and no reusable identity is claimed";

/// Named limitation when the comparison between the working tree and
/// `head_sha` could not be made (#19023). Never read as a match.
pub(crate) const WORKTREE_HEAD_UNVERIFIED_LIMITATION_CATEGORY: &str = "worktree_head_unverified";

pub(crate) const WORKTREE_HEAD_UNVERIFIED_NON_CLAIM: &str = "the working tree was not verified to be head_sha; the guidance is not bound to head_sha and no reusable identity is claimed";

/// Why a run receipt's `head_sha` does not identify the files the run read
/// (#19107). Every reader that would otherwise present guidance as describing
/// the head commit asks this one question instead of reading `head_sha` alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeadUnbound {
    /// The tracked files differed from the `head_sha` commit.
    Differs,
    /// The comparison with `head_sha` was not made, or the receipt offers no
    /// reusable identity without saying why.
    Unverified,
}

impl HeadUnbound {
    /// Read a `run_receipt` object. A named limitation decides. A receipt
    /// whose `reusable_cache_identity` is present and `null` with neither
    /// limitation reads as `Unverified`, because that field is `null` exactly
    /// when the run did not establish that it read the head commit (#19023).
    /// A receipt without the field (written before #19023) is left as bound.
    pub(crate) fn of_receipt(receipt: &Value) -> Option<Self> {
        let has = |category: &str| {
            receipt
                .get("limitations")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|limitation| {
                    limitation.get("category").and_then(Value::as_str) == Some(category)
                })
        };
        if has(WORKTREE_DIFFERS_FROM_HEAD_LIMITATION_CATEGORY) {
            Some(Self::Differs)
        } else if has(WORKTREE_HEAD_UNVERIFIED_LIMITATION_CATEGORY)
            || receipt
                .get("reusable_cache_identity")
                .is_some_and(Value::is_null)
        {
            Some(Self::Unverified)
        } else {
            None
        }
    }

    /// Read the `run_receipt` of a `review-comments` guidance document.
    pub(crate) fn of_guidance(guidance: &Value) -> Option<Self> {
        guidance.get("run_receipt").and_then(Self::of_receipt)
    }

    /// Read a category name another report copied from a receipt.
    pub(crate) fn of_category(category: &str) -> Option<Self> {
        match category {
            WORKTREE_DIFFERS_FROM_HEAD_LIMITATION_CATEGORY => Some(Self::Differs),
            WORKTREE_HEAD_UNVERIFIED_LIMITATION_CATEGORY => Some(Self::Unverified),
            _ => None,
        }
    }

    /// The receipt limitation category this state is recorded under.
    pub(crate) fn category(self) -> &'static str {
        match self {
            Self::Differs => WORKTREE_DIFFERS_FROM_HEAD_LIMITATION_CATEGORY,
            Self::Unverified => WORKTREE_HEAD_UNVERIFIED_LIMITATION_CATEGORY,
        }
    }

    /// Plain words for "a working tree that ... `<sha>`".
    pub(crate) fn relation(self) -> &'static str {
        match self {
            Self::Differs => "differs from",
            Self::Unverified => "was not confirmed to match",
        }
    }

    /// One warning sentence for a report that still records `head`.
    pub(crate) fn warning(self, head: &str) -> String {
        format!(
            "{}: the PR guidance was made from a working tree that {} head `{head}`; the evidence was read from those files, so it does not describe that commit. Check out that commit with no uncommitted changes to tracked files and rerun review-comments.",
            self.category(),
            self.relation()
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewCommentsReceiptLimitation {
    pub(crate) category: String,
    pub(crate) repair_route: String,
}

/// Wall time spent in one named pass inside a phase. Step rows subdivide
/// their phase row, so consumers must not add step and phase elapsed times.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewCommentsStepTiming {
    pub(crate) step: String,
    pub(crate) elapsed_ms: u64,
    pub(crate) completed: bool,
}

/// Wall time spent in one review-comments phase (#1604). `completed: false`
/// means the phase was still active when the run reached a terminal state,
/// so `elapsed_ms` is the partial time spent there, not a completed duration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewCommentsPhaseTiming {
    pub(crate) phase: String,
    pub(crate) elapsed_ms: u64,
    pub(crate) completed: bool,
    pub(crate) steps: Vec<ReviewCommentsStepTiming>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewCommentsPhaseEvidence {
    pub(crate) phase: String,
    pub(crate) duration_ms: u64,
    pub(crate) reused: bool,
    pub(crate) subject_count: Option<usize>,
    pub(crate) stop_reason: String,
    pub(crate) input_identity_digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewCommentsFailure {
    pub(crate) phase: String,
    pub(crate) category: String,
    pub(crate) message: String,
    pub(crate) secondary_diagnostics: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviewCommentsRunReceipt<S = &'static str> {
    pub(crate) schema_version: S,
    pub(crate) status: S,
    pub(crate) root_identity: String,
    pub(crate) base_sha: String,
    pub(crate) head_sha: String,
    pub(crate) requested_mode: String,
    pub(crate) analysis_identity: Option<crate::app::review_comments::ReviewAnalysisIdentity>,
    pub(crate) phase_evidence: Vec<ReviewCommentsPhaseEvidence>,
    pub(crate) primary_failure: Option<ReviewCommentsFailure>,
    pub(crate) configured_timeout_ms: u64,
    pub(crate) last_completed_phase: Option<String>,
    pub(crate) active_phase: Option<String>,
    /// The pass running inside `active_phase`, for phases that run several
    /// (`language_facts` runs corpus admission, test-change detection and
    /// owner attribution). Absent when the phase has no named passes, so a
    /// timeout can say which one spent the budget (#1604).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) active_step: Option<String>,
    /// Seams `canonical_analysis` had classified when its budget expired. Work
    /// done, not work kept: nothing classified in a timed-out run is persisted,
    /// so an unchanged retry restarts the phase (#11107). Absent unless the
    /// timeout landed in `canonical_analysis`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) canonical_analysis_evaluated_seams: Option<usize>,
    /// Per-phase wall-time history in transition order (#1604). Unlike
    /// `last_completed_phase`/`active_phase`, this survives terminalization,
    /// so a timeout can show where the elapsed budget went.
    ///
    /// The receipt embedded in guidance JSON omits it (elapsed time is not
    /// reproducible), so a reader accepts its absence.
    #[serde(default)]
    pub(crate) phase_timings: Vec<ReviewCommentsPhaseTiming>,
    /// Unix time in milliseconds through which an `in_progress` checkpoint
    /// measured `phase_timings` (#1604). Its last row is the phase still
    /// running at that instant (`completed: false`). If the producer is
    /// terminated before it closes that phase, wall time after this instant is
    /// unattributed. Absent from terminal receipts, whose rows are closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) phase_timings_measured_through_unix_ms: Option<u64>,
    pub(crate) completed_artifacts: Vec<String>,
    pub(crate) missing_artifacts: Vec<String>,
    /// `null` when the run did not establish that the files it read are the
    /// `head_sha` commit (#19023): no identity of such a run is safe to reuse.
    pub(crate) reusable_cache_identity: Option<String>,
    pub(crate) limitations: Vec<ReviewCommentsReceiptLimitation>,
    pub(crate) non_claims: Vec<String>,
    pub(crate) atomic_write_status: S,
}

/// Admit the persisted producer DTO only after a terminal, committed write.
pub(crate) fn is_completed_receipt(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let Ok(receipt) = serde_json::from_value::<ReviewCommentsRunReceipt<String>>(value.clone())
    else {
        return false;
    };
    // serde reads an absent `Option` field as `None`, so a receipt that
    // drops a field the writer always emits (for example `analysis_identity`)
    // would still parse. A completed receipt carries every written field.
    let Ok(Value::Object(written)) = serde_json::to_value(&receipt) else {
        return false;
    };
    // The guidance packet leaves out `phase_timings`, whose elapsed times are
    // not reproducible, so its absence is the one that is accepted.
    if !written
        .keys()
        .all(|key| key == "phase_timings" || object.contains_key(key))
    {
        return false;
    }
    let mut violations = Vec::new();
    completion::validate_completion(object, &mut violations);
    violations.is_empty()
        && receipt.schema_version == REVIEW_COMMENTS_RECEIPT_SCHEMA_VERSION
        && receipt.status == "complete"
        && receipt.atomic_write_status == "committed"
        && !object.contains_key("active_step")
        && !object.contains_key("canonical_analysis_evaluated_seams")
        && receipt.configured_timeout_ms > 0
        && receipt.reusable_cache_identity.as_deref()
            == Some(
                crate::app::review_comments_receipt::reusable_cache_identity(
                    &receipt.root_identity,
                    &receipt.base_sha,
                    &receipt.head_sha,
                )
                .as_str(),
            )
        && receipt
            .completed_artifacts
            .iter()
            .all(|p| !p.trim().is_empty())
        && receipt.non_claims.iter().all(|s| !s.trim().is_empty())
        && receipt
            .limitations
            .iter()
            .all(|l| !l.category.trim().is_empty() && !l.repair_route.trim().is_empty())
}

pub(crate) fn attach_to_json(
    rendered: &str,
    receipt: &ReviewCommentsRunReceipt,
) -> Result<String, String> {
    let mut value: Value = serde_json::from_str(rendered).map_err(|err| {
        format!("parse review-comments JSON for receipt attachment failed: {err}; regenerate the input with the command that wrote it, then rerun")
    })?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| "review-comments JSON must be an object; regenerate the input with the command that wrote it, then rerun".to_string())?;
    let Value::Object(mut receipt_fields) = serde_json::to_value(receipt)
        .map_err(|err| format!("serialize review-comments receipt failed: {err}; this is a ripr bug, report it with the command you ran"))?
    else {
        return Err("serialized review-comments receipt must be an object; this is a ripr bug, report it with the command you ran".to_string());
    };
    // Elapsed time is observed, not reproducible; keep it in the separately
    // written run-receipt.json and preserve the deterministic guidance bytes.
    receipt_fields.remove("phase_timings");
    receipt_fields.remove("phase_timings_measured_through_unix_ms");
    object.insert("run_receipt".to_string(), Value::Object(receipt_fields));
    serde_json::to_string_pretty(&value)
        .map_err(|err| format!("render review-comments JSON with receipt failed: {err}; this is a ripr bug, report it with the command you ran"))
}
