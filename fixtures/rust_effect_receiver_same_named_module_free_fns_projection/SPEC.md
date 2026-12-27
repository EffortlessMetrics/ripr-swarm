# Fixture: rust_effect_receiver_same_named_module_free_fns_projection

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #6753

## Given

A `receive` that now calls `a::refresh_store(self)` while module `b` defines a function with the same name.

## When

`cargo xtask fixtures rust_effect_receiver_same_named_module_free_fns_projection` runs the public diff analyzer.

## Then

The finding stays `weakly_exposed`: the callee cannot be told apart by bare name, so its writes are unbounded.

## Must Not

- Confirm a state-writing call through a whole-object equality that only compares a projection of the receiver, unless the projection reads a field the call writes.
