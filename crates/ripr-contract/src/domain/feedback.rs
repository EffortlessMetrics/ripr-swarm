//! Local result-bound usefulness feedback identity (RIPR-SPEC-0179 / #4585).
//!
//! This module owns the typed receipt vocabulary and identity rules. It does
//! not write files, talk to the network, or change analyzer, gate, baseline,
//! suppression, or diagnostic state.

/// Schema version for usefulness-feedback receipts and join documents.
pub const FEEDBACK_SCHEMA_VERSION: &str = "0.1";

/// Maximum UTF-8 byte length of an optional note.
pub const FEEDBACK_NOTE_MAX_BYTES: usize = 1024;

/// Closed usefulness judgment. Parent reason codes map onto these five
/// classes so positive, incorrect, unclear, expensive, and intentional
/// no-action remain distinguishable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedbackJudgment {
    /// `useful`: the result helped.
    Useful,
    /// `incorrect`: the result was wrong.
    Incorrect,
    /// `unclear`: the result was hard to act on.
    Unclear,
    /// `expensive`: the result cost too much to use.
    Expensive,
    /// `intentional_no_action`: no action was taken on purpose, such as for
    /// intentional defensive code or a preference for manual review. It does
    /// not say whether the result was right.
    IntentionalNoAction,
}

impl FeedbackJudgment {
    /// The snake_case wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Useful => "useful",
            Self::Incorrect => "incorrect",
            Self::Unclear => "unclear",
            Self::Expensive => "expensive",
            Self::IntentionalNoAction => "intentional_no_action",
        }
    }

    /// Parse a wire name, or return an error naming the accepted values.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "useful" => Ok(Self::Useful),
            "incorrect" => Ok(Self::Incorrect),
            "unclear" => Ok(Self::Unclear),
            "expensive" => Ok(Self::Expensive),
            "intentional_no_action" => Ok(Self::IntentionalNoAction),
            other => Err(format!(
                "unknown feedback judgment {other:?}; expected useful, incorrect, unclear, expensive, or intentional_no_action"
            )),
        }
    }
}

/// Closed reason taxonomy. `other` is the escape hatch and requires a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedbackReason {
    /// `useful_actionable`: led to a useful action.
    UsefulActionable,
    /// `useful_limitation`: usefully named a limitation.
    UsefulLimitation,
    /// `correct_target`: named the right target.
    CorrectTarget,
    /// `correct_discriminator`: named the right missing discriminator.
    CorrectDiscriminator,
    /// `clear_explanation`: explained the result clearly.
    ClearExplanation,
    /// `wrong_target`: named the wrong target.
    WrongTarget,
    /// `wrong_discriminator`: named the wrong discriminator.
    WrongDiscriminator,
    /// `false_actionable`: was marked actionable but was not.
    FalseActionable,
    /// `duplicate_item`: repeated another item.
    DuplicateItem,
    /// `already_covered`: the result was already addressed.
    AlreadyCovered,
    /// `incorrect_causal_attribution`: tied the result to the wrong cause.
    IncorrectCausalAttribution,
    /// `stale_result`: no longer matched the code.
    StaleResult,
    /// `missing_context`: lacked context needed to act.
    MissingContext,
    /// `ambiguous_target`: the target could be read more than one way.
    AmbiguousTarget,
    /// `unclear_explanation`: the explanation was hard to follow.
    UnclearExplanation,
    /// `verify_command_failed`: the suggested verify command failed.
    VerifyCommandFailed,
    /// `receipt_command_failed`: the suggested receipt command failed.
    ReceiptCommandFailed,
    /// `route_too_broad`: the suggested route did more than needed.
    RouteTooBroad,
    /// `too_slow`.
    TooSlow,
    /// `too_noisy`.
    TooNoisy,
    /// `unsupported_workflow`: did not fit the user's workflow.
    UnsupportedWorkflow,
    /// `intentional_defensive_code`: the code is defensive on purpose.
    IntentionalDefensiveCode,
    /// `intentional_low_grip`: low test grip is accepted on purpose.
    IntentionalLowGrip,
    /// `manual_review_preferred`: a person reviews this instead.
    ManualReviewPreferred,
    /// `other`: none of the above; needs a note and an explicit judgment.
    Other,
}

impl FeedbackReason {
    /// The snake_case wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UsefulActionable => "useful_actionable",
            Self::UsefulLimitation => "useful_limitation",
            Self::CorrectTarget => "correct_target",
            Self::CorrectDiscriminator => "correct_discriminator",
            Self::ClearExplanation => "clear_explanation",
            Self::WrongTarget => "wrong_target",
            Self::WrongDiscriminator => "wrong_discriminator",
            Self::FalseActionable => "false_actionable",
            Self::DuplicateItem => "duplicate_item",
            Self::AlreadyCovered => "already_covered",
            Self::IncorrectCausalAttribution => "incorrect_causal_attribution",
            Self::StaleResult => "stale_result",
            Self::MissingContext => "missing_context",
            Self::AmbiguousTarget => "ambiguous_target",
            Self::UnclearExplanation => "unclear_explanation",
            Self::VerifyCommandFailed => "verify_command_failed",
            Self::ReceiptCommandFailed => "receipt_command_failed",
            Self::RouteTooBroad => "route_too_broad",
            Self::TooSlow => "too_slow",
            Self::TooNoisy => "too_noisy",
            Self::UnsupportedWorkflow => "unsupported_workflow",
            Self::IntentionalDefensiveCode => "intentional_defensive_code",
            Self::IntentionalLowGrip => "intentional_low_grip",
            Self::ManualReviewPreferred => "manual_review_preferred",
            Self::Other => "other",
        }
    }

    /// Parse a wire name, or return an error that points at `ripr feedback
    /// --help`.
    pub fn parse(value: &str) -> Result<Self, String> {
        for reason in Self::all() {
            if reason.as_str() == value {
                return Ok(reason);
            }
        }
        let accepted = Self::all()
            .iter()
            .map(|reason| reason.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Err(format!(
            "unknown feedback reason {value:?}; expected one of: {accepted}"
        ))
    }

    /// The judgment this reason implies. `other` returns `unclear` here, but a
    /// payload with `other` must carry its own judgment.
    pub const fn judgment(self) -> FeedbackJudgment {
        match self {
            Self::UsefulActionable
            | Self::UsefulLimitation
            | Self::CorrectTarget
            | Self::CorrectDiscriminator
            | Self::ClearExplanation => FeedbackJudgment::Useful,
            Self::WrongTarget
            | Self::WrongDiscriminator
            | Self::FalseActionable
            | Self::DuplicateItem
            | Self::AlreadyCovered
            | Self::IncorrectCausalAttribution
            | Self::StaleResult => FeedbackJudgment::Incorrect,
            Self::MissingContext | Self::AmbiguousTarget | Self::UnclearExplanation => {
                FeedbackJudgment::Unclear
            }
            Self::VerifyCommandFailed
            | Self::ReceiptCommandFailed
            | Self::RouteTooBroad
            | Self::TooSlow
            | Self::TooNoisy
            | Self::UnsupportedWorkflow => FeedbackJudgment::Expensive,
            Self::IntentionalDefensiveCode
            | Self::IntentionalLowGrip
            | Self::ManualReviewPreferred => FeedbackJudgment::IntentionalNoAction,
            Self::Other => {
                // `other` has no implied class; callers must supply `--judgment`.
                FeedbackJudgment::Unclear
            }
        }
    }

    /// Whether the reason needs a note: only `other` does.
    pub const fn requires_note(self) -> bool {
        matches!(self, Self::Other)
    }

    /// Every reason, in declaration order.
    pub const fn all() -> [Self; 25] {
        [
            Self::UsefulActionable,
            Self::UsefulLimitation,
            Self::CorrectTarget,
            Self::CorrectDiscriminator,
            Self::ClearExplanation,
            Self::WrongTarget,
            Self::WrongDiscriminator,
            Self::FalseActionable,
            Self::DuplicateItem,
            Self::AlreadyCovered,
            Self::IncorrectCausalAttribution,
            Self::StaleResult,
            Self::MissingContext,
            Self::AmbiguousTarget,
            Self::UnclearExplanation,
            Self::VerifyCommandFailed,
            Self::ReceiptCommandFailed,
            Self::RouteTooBroad,
            Self::TooSlow,
            Self::TooNoisy,
            Self::UnsupportedWorkflow,
            Self::IntentionalDefensiveCode,
            Self::IntentionalLowGrip,
            Self::ManualReviewPreferred,
            Self::Other,
        ]
    }
}

/// Who recorded the receipt. Distinct from review status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActorKind {
    /// `human`.
    Human,
    /// `agent`.
    Agent,
    /// `unknown`.
    Unknown,
}

impl ActorKind {
    /// The snake_case wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
            Self::Unknown => "unknown",
        }
    }

    /// Parse a wire name, or return an error naming the accepted values.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "human" => Ok(Self::Human),
            "agent" => Ok(Self::Agent),
            "unknown" => Ok(Self::Unknown),
            other => Err(format!(
                "unknown feedback actor {other:?}; expected human, agent, or unknown"
            )),
        }
    }
}

/// Review disposition, independent of [`ActorKind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewStatus {
    /// `unreviewed`.
    Unreviewed,
    /// `reviewed_accepted`: a reviewer accepted the feedback.
    ReviewedAccepted,
    /// `reviewed_rejected`: a reviewer rejected the feedback.
    ReviewedRejected,
}

impl ReviewStatus {
    /// The snake_case wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unreviewed => "unreviewed",
            Self::ReviewedAccepted => "reviewed_accepted",
            Self::ReviewedRejected => "reviewed_rejected",
        }
    }

    /// Parse a wire name, or return an error naming the accepted values.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "unreviewed" => Ok(Self::Unreviewed),
            "reviewed_accepted" => Ok(Self::ReviewedAccepted),
            "reviewed_rejected" => Ok(Self::ReviewedRejected),
            other => Err(format!(
                "unknown feedback review status {other:?}; expected unreviewed, reviewed_accepted, or reviewed_rejected"
            )),
        }
    }

    /// Whether the feedback has been reviewed, accepted or rejected.
    pub const fn is_reviewed(self) -> bool {
        !matches!(self, Self::Unreviewed)
    }
}

/// Whether a stored identity still names the live result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceState {
    /// `current`: names the live result, or there is no live result to compare.
    Current,
    /// `historical`: the same snapshot, item and route, with a different
    /// attempt or receipt id. The ids are not ordered, so this does not check
    /// which one came later.
    Historical,
    /// `mismatched`: a different snapshot, item or route.
    Mismatched,
}

impl ReferenceState {
    /// The snake_case wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Historical => "historical",
            Self::Mismatched => "mismatched",
        }
    }
}

/// Immutable analysis/result identity. File/line is not part of this type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultIdentity {
    /// The analysis snapshot id; required.
    pub snapshot_id: String,
    /// The canonical item id, when known.
    pub canonical_item: Option<String>,
    /// The route digest, when known.
    pub route_digest: Option<String>,
    /// The repair attempt id, when known.
    pub attempt_id: Option<String>,
    /// The receipt id, when known.
    pub receipt_id: Option<String>,
}

impl ResultIdentity {
    /// Check that the snapshot id is present and every given id is non-blank
    /// with no control characters.
    pub fn validate(&self) -> Result<(), String> {
        if self.snapshot_id.trim().is_empty() {
            return Err(
                "feedback requires --snapshot; file and line are not a result identity; pass the snapshot id from the finding".to_string(),
            );
        }
        if self.snapshot_id.chars().any(char::is_control) {
            return Err("feedback --snapshot must not contain control characters; pass the snapshot id exactly as the finding printed it".to_string());
        }
        for (label, value) in [
            ("--item", self.canonical_item.as_deref()),
            ("--route-digest", self.route_digest.as_deref()),
            ("--attempt", self.attempt_id.as_deref()),
            ("--receipt", self.receipt_id.as_deref()),
        ] {
            if let Some(value) = value
                && (value.trim().is_empty() || value.chars().any(char::is_control))
            {
                return Err(format!(
                    "feedback {label} must be a non-empty identity without control characters; pass the id exactly as the finding printed it"
                ));
            }
        }
        Ok(())
    }
}

/// In-memory usefulness-feedback receipt. Timestamp is outside payload identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedbackReceipt {
    /// The receipt id.
    pub feedback_id: String,
    /// The key that makes repeat recording of the same payload idempotent.
    pub idempotency_key: String,
    /// The result the feedback is about.
    pub identity: ResultIdentity,
    /// Who recorded the feedback.
    pub actor_kind: ActorKind,
    /// Whether the feedback was reviewed.
    pub review_status: ReviewStatus,
    /// Who reviewed it; present exactly when `review_status` is reviewed.
    pub review_actor_kind: Option<ActorKind>,
    /// Why the feedback was given.
    pub reason: FeedbackReason,
    /// Required when `reason` is `other`; otherwise derived from the reason.
    pub judgment_override: Option<FeedbackJudgment>,
    /// An optional note of at most [`FEEDBACK_NOTE_MAX_BYTES`] bytes; required
    /// for `other`.
    pub note: Option<String>,
    /// How `identity` compared with the live result when the feedback was
    /// recorded. It is stored, not rechecked, and is `current` when no live
    /// identity was supplied.
    pub reference_state: ReferenceState,
    /// When the feedback was recorded; not part of the payload identity.
    pub recorded_at: String,
}

impl FeedbackReceipt {
    /// The judgment: the override when set, else the one the reason implies.
    pub fn judgment(&self) -> FeedbackJudgment {
        self.judgment_override
            .unwrap_or_else(|| self.reason.judgment())
    }
}

/// Semantic payload used for idempotency comparison. Timestamp is excluded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedbackPayload {
    /// The result the feedback is about.
    pub identity: ResultIdentity,
    /// Who recorded the feedback.
    pub actor_kind: ActorKind,
    /// Whether the feedback was reviewed.
    pub review_status: ReviewStatus,
    /// Who reviewed it; present exactly when `review_status` is reviewed.
    pub review_actor_kind: Option<ActorKind>,
    /// Why the feedback was given.
    pub reason: FeedbackReason,
    /// An explicit judgment; required for `other` and otherwise must match the
    /// reason's.
    pub judgment_override: Option<FeedbackJudgment>,
    /// An optional note; required for `other`.
    pub note: Option<String>,
}

impl FeedbackPayload {
    /// The payload of a receipt, without its id, key, reference state or
    /// timestamp.
    pub fn from_receipt(receipt: &FeedbackReceipt) -> Self {
        Self {
            identity: receipt.identity.clone(),
            actor_kind: receipt.actor_kind,
            review_status: receipt.review_status,
            review_actor_kind: receipt.review_actor_kind,
            reason: receipt.reason,
            judgment_override: receipt.judgment_override,
            note: receipt.note.clone(),
        }
    }

    /// The judgment: the override when set, else the one the reason implies.
    pub fn judgment(&self) -> FeedbackJudgment {
        self.judgment_override
            .unwrap_or_else(|| self.reason.judgment())
    }

    /// Collapse a matching `--judgment` onto the derived class so reload and
    /// repeat recording compare the same payload.
    pub fn normalized(mut self) -> Self {
        if self.reason != FeedbackReason::Other
            && self.judgment_override == Some(self.reason.judgment())
        {
            self.judgment_override = None;
        }
        self
    }

    /// Check the identity, the note and judgment rules for `other`, the note
    /// limits, and that a review actor is present exactly when the feedback is
    /// reviewed.
    pub fn validate(&self) -> Result<(), String> {
        self.identity.validate()?;
        if self.reason.requires_note()
            && self.note.as_ref().is_none_or(|note| note.trim().is_empty())
        {
            return Err("feedback reason `other` requires a bounded --note; add a short --note explaining the reason".to_string());
        }
        if self.reason == FeedbackReason::Other && self.judgment_override.is_none() {
            return Err(
                "feedback reason `other` requires --judgment useful|incorrect|unclear|expensive|intentional_no_action; add one of those values"
                    .to_string(),
            );
        }
        if self.reason != FeedbackReason::Other
            && self
                .judgment_override
                .is_some_and(|judgment| judgment != self.reason.judgment())
        {
            return Err(
                "feedback --judgment must match the closed reason class unless --reason is `other`; pass the --judgment that matches --reason, or use --reason other"
                    .to_string(),
            );
        }
        if let Some(note) = &self.note {
            if note.len() > FEEDBACK_NOTE_MAX_BYTES {
                return Err(format!(
                    "feedback --note exceeds {FEEDBACK_NOTE_MAX_BYTES} bytes; use a shorter note"
                ));
            }
            if note.chars().any(|ch| ch == '\0') {
                return Err(
                    "feedback --note must not contain NUL; remove the NUL character and retry"
                        .to_string(),
                );
            }
        }
        if self.review_status.is_reviewed() && self.review_actor_kind.is_none() {
            return Err(
                "reviewed feedback requires --review-actor (human, agent, or unknown)".to_string(),
            );
        }
        if !self.review_status.is_reviewed() && self.review_actor_kind.is_some() {
            return Err(
                "unreviewed feedback cannot carry --review-actor; drop it or set --review"
                    .to_string(),
            );
        }
        Ok(())
    }

    /// The canonical text form of the payload, which feeds the automatic
    /// idempotency key and the feedback id.
    /// Recording compares normalized payloads, not this text, so an absent
    /// note and an empty note give the same text but are not equal payloads.
    pub fn canonical_bytes(&self) -> String {
        format!(
            "v1\nsnapshot={}\nitem={}\nroute={}\nattempt={}\nreceipt={}\nactor={}\nreview={}\nreview_actor={}\nreason={}\njudgment={}\nnote={}\n",
            self.identity.snapshot_id,
            self.identity.canonical_item.as_deref().unwrap_or(""),
            self.identity.route_digest.as_deref().unwrap_or(""),
            self.identity.attempt_id.as_deref().unwrap_or(""),
            self.identity.receipt_id.as_deref().unwrap_or(""),
            self.actor_kind.as_str(),
            self.review_status.as_str(),
            self.review_actor_kind.map(ActorKind::as_str).unwrap_or(""),
            self.reason.as_str(),
            self.judgment().as_str(),
            self.note.as_deref().unwrap_or(""),
        )
    }
}

/// Classify a stored identity against a live result identity.
///
/// Absent live identity is not evidence of staleness: recording and export
/// without a comparison subject keep the binding `current`. Historical is
/// reserved for a later attempt/receipt on the same result. Mismatch is a
/// different snapshot or item, not an absent comparison.
pub fn classify_reference(
    stored: &ResultIdentity,
    live: Option<&ResultIdentity>,
) -> ReferenceState {
    let Some(live) = live else {
        return ReferenceState::Current;
    };
    if stored == live {
        return ReferenceState::Current;
    }
    if stored.snapshot_id == live.snapshot_id
        && stored.canonical_item == live.canonical_item
        && stored.route_digest == live.route_digest
    {
        // Same result, later attempt/receipt: retain the historical binding.
        return ReferenceState::Historical;
    }
    ReferenceState::Mismatched
}

#[cfg(kani)]
#[path = "feedback_kani.rs"]
mod kani_proofs;

#[cfg(test)]
mod tests;
