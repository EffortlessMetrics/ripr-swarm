# Fixture: rust_effect_receiver_deref_free_fn_projection

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #6753

## Given

A `receive` that now calls `refresh_store(&mut *self)`; the free function writes only `low`, and the only test compares `s.history()` (the `log` field).

## When

`cargo xtask fixtures rust_effect_receiver_deref_free_fn_projection` runs the public diff analyzer.

## Then

The finding stays `weakly_exposed`: the projection never reads `low`, and deleting the call leaves the test green.

## Must Not

- Confirm a state-writing call through a whole-object equality that only compares a projection of the receiver, unless the projection reads a field the call writes.
