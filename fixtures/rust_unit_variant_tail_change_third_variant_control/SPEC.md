# Fixture: rust_unit_variant_tail_change_third_variant_control

Spec: RIPR-SPEC-0197

## Given

`max_level`'s whole body changes from `Level::Trace` to `Level::Debug`, two
unit variants of the enum `Level` declared in the same file with derived
`PartialEq` and `Debug`. The only test pins a third variant,
`assert_eq!(max_level(), Level::Off)`.

## When

`ripr check` analyzes the changed tail.

## Then

The assertion contradicts the owner's current value, as an integer literal
the owner does not fold to does, so the test fails on both versions and
earns no credit: the finding is `infection_unknown` (#15274).

```expected-classes
probe:src_lib.rs:return_value:89d789d0 -> infection_unknown
```

## Must Not

Report `exposed`: the pinned variant is neither the old nor the new value.
