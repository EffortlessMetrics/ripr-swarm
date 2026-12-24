# Fixture: rust_unit_variant_tail_change_custom_eq_control

Spec: RIPR-SPEC-0197

## Given

`max_level`'s whole body changes from `Level::Trace` to `Level::Debug`, two
unit variants of the enum `Level` declared in the same file. `Level` derives
`Debug` but implements `PartialEq` by hand, and that `eq` answers `true` for
every pair. The only test pins `assert_eq!(max_level(), Level::Debug)`.

## When

`ripr check` analyzes the changed tail.

## Then

The variant tail is not read as a changed returned value, so the exact pin
earns no exposure credit (#15274): the finding stays `propagation_unknown`.

```expected-classes
probe:src_lib.rs:return_value:89d789d0 -> propagation_unknown
```

## Must Not

Report `exposed`: the hand-written `eq` makes `assert_eq!` pass for either
variant, so the test cannot tell them apart.
