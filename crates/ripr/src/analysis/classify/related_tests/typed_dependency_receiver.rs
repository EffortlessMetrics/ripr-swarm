//! A dependent package's test that calls an inherent method on a receiver
//! typed as the owner's type, when the method's name is not unique in the
//! workspace (#17528).
//!
//! The package guard keeps a test of another package related to an owner
//! only through a workspace-unique owner name (#2971) or a dependency edge
//! with a free or type-path call spelling (#2972, #4558). A receiver call
//! `m.is_event()` is neither spelling, so the cross-package reading of
//! `let m = mk::Meta::new(1); m.is_event()` held only while no other type in
//! the workspace declared an `is_event`. A second `Flag::is_event` beside
//! `Meta::is_event` dropped the test from the owner's relations entirely
//! ("no test path"), although nothing about the call changed.
//!
//! This is the receiver form of the dependency-edge admit. It adds no new
//! reading of the test; it lets the existing receiver authority decide for a
//! test the guard used to drop first:
//!
//! - the owner is an inherent method with a `self` receiver, so the receiver
//!   authority (`inherent_receiver_call_resolves_with`) and not the method's
//!   name decides the relation;
//! - the index spans the workspace and the path-dependency graph is
//!   complete, as the other cross-package admits require;
//! - the test's package declares a `[dependencies]` or `[dev-dependencies]`
//!   path edge on the owner's package (nearest manifest on both sides). A
//!   reverse or build-only edge, a missing edge and a facade hop admit
//!   nothing here;
//! - the receiver authority types the call's receiver as the owner's impl
//!   type, the same answer that makes the relation `direct_owner_call`.
//!
//! A receiver typed as the other type, an untyped receiver and a call that
//! only shares the method's name all keep the guard's refusal, so a test
//! that runs `Flag::is_event` is never related to `Meta::is_event` by this
//! route.

use super::{
    DependencyEdgeContext, FunctionSummary, PathDependencyGraphStatus, RelationReason, TestSummary,
    has_callable_forward_dependency, nearest_manifest_identity,
    requires_inherent_receiver_identity,
};

/// Whether `test`, in a package that depends on `owner`'s package, calls
/// `owner` on a receiver the receiver authority types as `owner`'s impl
/// type. `relation` is the caller's owner-call relation for this test; it is
/// evaluated only after the cheap manifest checks pass.
pub(super) fn typed_receiver_call_crosses_dependency_edge(
    context: &DependencyEdgeContext<'_>,
    owner: &FunctionSummary,
    test: &TestSummary,
    workspace_complete: bool,
    relation: impl FnOnce() -> RelationReason,
) -> bool {
    if !workspace_complete
        || !requires_inherent_receiver_identity(owner)
        || context.adjacency.status() != PathDependencyGraphStatus::Complete
    {
        return false;
    }
    let Some(test_manifest) = nearest_manifest_identity(context.manifest_dir_prefixes, &test.file)
    else {
        return false;
    };
    let Some(owner_manifest) =
        nearest_manifest_identity(context.manifest_dir_prefixes, &owner.file)
    else {
        return false;
    };
    test_manifest != owner_manifest
        && has_callable_forward_dependency(context.adjacency, &test_manifest, &owner_manifest)
        && relation() == RelationReason::DirectOwnerCall
}
