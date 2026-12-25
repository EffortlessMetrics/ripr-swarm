//! #21212: a call chain that lends reach and takes no gap away.
//!
//! Two kinds of chain were not followed at all until ripr read them: one whose
//! tests a macro writes (#21286), and one in an index narrowed to the changed
//! packages (#21287). Behind such a chain the input the owner receives, or the
//! result it hands back, is often unread. The abstentions for that
//! (#9889, `helper_result_not_forwarded`) would then turn a gap ripr had
//! reported into `infection_unknown` or `propagation_unknown`, though nothing
//! was learned about the changed line except that a test runs it. On axum pull
//! request 3926 that withdrew both findings that no test catches.
//!
//! The finding keeps the infection reading it had, and its propagation reads
//! `weak`. `exposed` needs a propagation of `yes`, so no credit can follow.

use super::{ProbeContext, helper_only_reach};
use crate::domain::{Confidence, RelationReason, StageEvidence, StageState};

/// The two stages an abstention replaced, and the abstained ones.
pub(super) struct KeptGap {
    infect: StageEvidence,
    propagate: StageEvidence,
    stopped_infect: String,
    stopped_propagate: String,
}

impl KeptGap {
    /// `before` holds the infection and propagation readings the abstentions
    /// for the helper chain started from, `after` what they left.
    pub(super) fn new(
        context: &ProbeContext<'_>,
        before: (&StageEvidence, &StageEvidence),
        after: (&StageEvidence, &StageEvidence),
    ) -> Option<Self> {
        let stated =
            |stage: &StageEvidence| matches!(stage.state, StageState::Yes | StageState::Weak);
        let withdrawn =
            after.0.state == StageState::Unknown || after.1.state == StageState::Unknown;
        if !stated(before.0)
            || !stated(before.1)
            || !withdrawn
            || !helper_only_reach(&context.related_tests)
            || !lends_reach_only(context)
        {
            return None;
        }
        let owner = context.owner_fn?;
        Some(Self {
            infect: before.0.clone(),
            propagate: StageEvidence::new(
                StageState::Weak,
                Confidence::Low,
                format!(
                    "Tests reach `{}` through its callers; ripr does not read what those callers pass on or hand back",
                    owner.name
                ),
            ),
            stopped_infect: after.0.summary.clone(),
            stopped_propagate: after.1.summary.clone(),
        })
    }

    /// The stages to report. A stage that a later rule read differently stays
    /// as that rule left it, and then the gap is not kept.
    pub(super) fn restore(
        self,
        infect: StageEvidence,
        propagate: StageEvidence,
    ) -> (StageEvidence, StageEvidence) {
        if infect.summary == self.stopped_infect && propagate.summary == self.stopped_propagate {
            (self.infect, self.propagate)
        } else {
            (infect, propagate)
        }
    }
}

/// Whether the related tests reach the owner only through a chain of the two
/// kinds: the index holds the changed packages and not the workspace, or a
/// macro writes every test that reaches the owner.
fn lends_reach_only(context: &ProbeContext<'_>) -> bool {
    context.index.package_scope.is_some()
        || context
            .related_tests
            .iter()
            .filter(|(_, reason)| *reason == RelationReason::HelperOwnerCall)
            .all(|(test, _)| test.generated.is_some())
}
