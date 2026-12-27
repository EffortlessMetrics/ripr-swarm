# Fixture: rust_effect_receiver_free_fn_writes_projected_field

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #6753

## Given

A `receive` that now calls `refresh_store(&mut *self)`, which appends a second log entry; the test compares `s.history()` including that entry.

## When

`cargo xtask fixtures rust_effect_receiver_free_fn_writes_projected_field` runs the public diff analyzer.

## Then

The finding is `exposed`: the compared projection reads `log`, a field the callee writes, and deleting the call fails the test.

## Must Not

- Confirm a state-writing call through a whole-object equality that only compares a projection of the receiver, unless the projection reads a field the call writes.
