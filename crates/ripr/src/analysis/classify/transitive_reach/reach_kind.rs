//! Typed call-evidence for test-body `CallFact`s against one owner's reach graph.
//!
//! [`ReachKind`] names what a single call fact means relative to an owner.
//! [`OwnerCallers::test_calls_owner_or_caller`] and [`OwnerReach::test_may_reach`]
//! apply different acceptance rules on the same classification; their deliberate
//! disagreements stay in those methods.

use crate::analysis::facts::{CallFact, TestFact};
use std::collections::HashSet;

/// Evidence kind for one indexed call fact in a test body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum ReachKind {
    /// Callee name carries `!` (macro invocation).
    MacroInvocation,
    /// The test's own `fn` line is indexed under the test's name.
    TestOwnFnDeclaration,
    /// The call names the changed owner directly.
    DirectOwner,
    /// The call names a production function the bounded reverse walk lists.
    IndexedReachingCaller,
    /// No indexed production function of this name; looks like std/trait dispatch.
    UnindexedLowercaseOrUnderscore,
    /// Indexed but not on a name path to the owner, or not otherwise classified.
    NonReachingCall,
}

/// Classify one `call` from `test` against `owner_name` and the owner's
/// bounded `reaching` name set.
pub(in crate::analysis) fn reach_kind_for_test_call(
    owner_name: &str,
    reaching: &HashSet<&str>,
    call: &CallFact,
    test: &TestFact,
    production_indexed: impl Fn(&str) -> bool,
) -> ReachKind {
    let name = call.name.as_str();
    if super::is_macro_call(name) {
        return ReachKind::MacroInvocation;
    }
    if super::test_call_is_own_fn_declaration(test, call) {
        return ReachKind::TestOwnFnDeclaration;
    }
    if name == owner_name {
        return ReachKind::DirectOwner;
    }
    if reaching.contains(name) {
        return ReachKind::IndexedReachingCaller;
    }
    if !production_indexed(name)
        && name.starts_with(|character: char| {
            crate::analysis::starts_value_name(character) || character == '_'
        })
    {
        return ReachKind::UnindexedLowercaseOrUnderscore;
    }
    ReachKind::NonReachingCall
}

/// Whether named-caller ranking may treat this evidence as an owner or known
/// caller (unknown/unindexed calls never reorder related tests).
pub(in crate::analysis) fn reach_kind_counts_for_named_caller_ranking(kind: ReachKind) -> bool {
    matches!(
        kind,
        ReachKind::DirectOwner | ReachKind::IndexedReachingCaller
    )
}

/// Whether conservative may-reach treats this call as positive reach evidence
/// when the owner is not already blanket-reachable.
pub(in crate::analysis) fn reach_kind_counts_for_may_reach(
    kind: ReachKind,
    trait_dispatch_reachable: bool,
    callee_is_indexed_test: bool,
) -> bool {
    match kind {
        ReachKind::DirectOwner | ReachKind::IndexedReachingCaller => true,
        ReachKind::UnindexedLowercaseOrUnderscore => {
            trait_dispatch_reachable || callee_is_indexed_test
        }
        ReachKind::MacroInvocation
        | ReachKind::TestOwnFnDeclaration
        | ReachKind::NonReachingCall => false,
    }
}

/// Positive named path only: owner or indexed production on the reverse walk.
pub(in crate::analysis) fn reach_kind_counts_for_named_owner_path(kind: ReachKind) -> bool {
    reach_kind_counts_for_named_caller_ranking(kind)
}
