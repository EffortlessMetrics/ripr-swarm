# Fixture: rust_effect_receiver_other_type_same_field_projection

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #19159

## Given

A `receive` that now calls `refresh_store(&mut *self)`, which appends to the receiver's `log`. The test compares `(s.stock, o.log)`, where `o` is a separate `Other` value whose field is also named `log`.

## When

`cargo xtask fixtures rust_effect_receiver_other_type_same_field_projection` runs the public diff analyzer.

## Then

The finding stays `weakly_exposed`: `o.log` reads another value's field of the same name, and `s.stock` is not written by the call, so deleting the call leaves the test passing (`cargo test` passes before and after the diff).

## Must Not

- Confirm a state-writing call through a projection whose field name matches a written field when the receiver binding cannot hold the callee's receiver.
