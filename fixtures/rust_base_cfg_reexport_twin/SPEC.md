# Fixture: rust_base_cfg_reexport_twin

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #16158

## Given

The base version exposes `real::ready` through `api` in ordinary builds.
In test builds a second `api` module supplies a different `ready` that
always returns `false`. The test pins `api::ready()` to `false`.

## When

The edit removes both the enclosing `#[cfg(not(test))]` and the test-only
module. The re-export declaration stays the same, and `real::ready`
changes from `true` to `false`. The test passes on both versions.

## Then

The return-value finding on line 2 of `src/real.rs` reads
`propagation_unknown`. The base test observed the stand-in, so its
assertion cannot establish propagation from the changed owner.

The body of the removed test-only module gives no finding: those lines were
test code in the old file (#22044).

The run is incomplete with `attribute_change_not_judged` for the removed
`#[cfg(not(test))]` on old line 2: ripr does not judge what removing a `cfg`
changes, here or elsewhere (#21700).

## Must Not

Promote the finding based on the post-edit re-export alone. The ungated
companion in `crates/ripr/tests/base_owner_cfg_gates.rs` removes only
`#[doc(hidden)]`: its assertion observes the owner on both versions,
fails before the edit and passes afterward.
