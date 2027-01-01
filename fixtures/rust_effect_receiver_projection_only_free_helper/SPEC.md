# Fixture: rust_effect_receiver_projection_only_free_helper

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #19159

## Given

A `receive` that calls `util::elsewhere(self)`; the callee's writes are unknown (unbounded receiver lend), and the test compares a shadowed `let h` bound from `s.history().to_vec()` (not the written `low` field).

## When

`cargo xtask fixtures rust_effect_receiver_projection_only_free_helper` runs the public diff analyzer.

## Then

The finding stays `weakly_exposed`: the last `let h` is the one in scope at the assertion, and it only projects unrelated history.

## Must Not

- Promote to `exposed` because the name has two `let` bindings.
