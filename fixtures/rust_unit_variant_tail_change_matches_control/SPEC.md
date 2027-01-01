# Fixture: rust_unit_variant_tail_change_matches_control

Spec: RIPR-SPEC-0197

## Given

`max_level`'s whole body changes from `Level::Trace` to `Level::Debug`. The
only test checks `matches!(max_level(), Level::Debug | Level::Trace)`.

## When

`ripr check` analyzes the changed tail.

## Then

The tail propagates to the owner's return, but the assertion accepts both the
old and the new variant, so the finding stays `weakly_exposed` (#15274).

```expected-classes
probe:src_lib.rs:return_value:89d789d0 -> weakly_exposed
```

## Must Not

Promote the tail because the assertion names the changed variant.
