//! #21212: a call chain that lends reach and takes no gap away.
//!
//! Two kinds of chain were not followed at all until ripr read them: one whose
//! tests a macro writes (#21286), and one in an index narrowed to the changed
//! packages (#21287). A third says less: one whose tests assert nothing.
//! Behind such a chain the input the owner receives, or the result it hands
//! back, is often unread. The abstentions for that
//! (#9889, `helper_result_not_forwarded`) would then turn a gap ripr had
//! reported into `infection_unknown` or `propagation_unknown`, though nothing
//! was learned about the changed line except that a test runs it. On one real
//! pull request that withdrew both findings that no test catches.
//!
//! The finding keeps the infection reading it had, and its propagation reads
//! `weak`. `exposed` needs a propagation of `yes`, so no credit can follow.

use super::{ProbeContext, helper_only_reach};
use crate::analysis::classify::enters_chain_by_name_alone;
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

/// What a finding's credit may owe to a link that ripr could not make before
/// it followed more callers ([`LinkReading`](crate::analysis::classify::LinkReading)).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::analysis) enum BorrowedCredit {
    /// Every test that enters through a caller is judged by the rules for a
    /// caller that hands the owner's result back, or there is no such test.
    None,
    /// A test calls the owner itself, and another enters through a caller. The
    /// rules on what a caller hands back step aside for a direct call, and then
    /// an exact assertion on the caller's result, which an earlier exit may have
    /// produced, stands in for one on the owner's.
    BesideDirectCall,
    /// A link was matched by a name. In an index narrowed to the changed
    /// packages the chain's names are unique only as far as the text of the
    /// left-out files shows (#21287), and a test may enter an associated
    /// function by its type's name alone (#21301). Another function or type of
    /// the name can hide behind an `include!`, a macro or a renamed re-export.
    ByName,
}

pub(in crate::analysis) fn borrowed_credit(context: &ProbeContext<'_>) -> BorrowedCredit {
    let related = |wanted: RelationReason| {
        context
            .related_tests
            .iter()
            .filter(move |(_, reason)| *reason == wanted)
    };
    let Some(chain) = context.helper_chain.as_ref() else {
        return BorrowedCredit::None;
    };
    let mut through_caller = related(RelationReason::HelperOwnerCall).peekable();
    if through_caller.peek().is_none() {
        BorrowedCredit::None
    } else if related(RelationReason::DirectOwnerCall).next().is_some() {
        BorrowedCredit::BesideDirectCall
    } else if context.index.package_scope.is_some()
        || through_caller.any(|(test, _)| enters_chain_by_name_alone(test, chain, context.index))
    {
        BorrowedCredit::ByName
    } else {
        BorrowedCredit::None
    }
}

/// The propagation reading of a finding whose credit would rest on a name.
pub(super) fn withhold_credit_by_name(
    context: &ProbeContext<'_>,
    propagate: StageEvidence,
) -> StageEvidence {
    let Some(owner) = context.owner_fn.filter(|_| context.credit_rests_on_a_name) else {
        return propagate;
    };
    StageEvidence::new(
        StageState::Unknown,
        Confidence::Low,
        format!(
            "Propagation unknown: tests appear to check `{}` through a caller, but ripr matched that caller by name only, so it cannot tell whether they run this code",
            owner.name
        ),
    )
}

/// Whether the related tests reach the owner only through a chain of the three
/// kinds: the index holds the changed packages and not the workspace, a macro
/// writes every test that reaches the owner, or none of those tests asserts.
fn lends_reach_only(context: &ProbeContext<'_>) -> bool {
    let reaching = || {
        context
            .related_tests
            .iter()
            .filter(|(_, reason)| *reason == RelationReason::HelperOwnerCall)
    };
    context.index.package_scope.is_some()
        || reaching().all(|(test, _)| test.generated.is_some())
        || reaching().all(|(test, _)| test.assertions.is_empty())
}
