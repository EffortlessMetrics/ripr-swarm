# Fixture: rust_effect_receiver_path_free_fn_projection

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #6753

## Given

A `receive` that now calls the module function `util::refresh_store(self)`, which writes only `low`; the only test compares `s.history()`.

## When

`cargo xtask fixtures rust_effect_receiver_path_free_fn_projection` runs the public diff analyzer.

## Then

The finding stays `weakly_exposed`: the path-qualified callee is resolved by its module and its writes exclude `log`.

## Must Not

- Confirm a state-writing call through a whole-object equality that only compares a projection of the receiver, unless the projection reads a field the call writes.
