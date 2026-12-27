# Fixture: rust_unit_variant_tail_change_let_bound_third_variant_control

Spec: RIPR-SPEC-0197

## Given

`max_level`'s whole body changes from `Level::Trace` to `Level::Debug`, two
unit variants of the enum `Level` declared in the same file with derived
`PartialEq` and `Debug`. The only test binds the result and pins a third
variant with reversed operands and a message whose format argument names
the new variant, `assert_eq!(Level::Off, level, "{:?} expected", Level::Debug)`.

## When

`ripr check` analyzes the changed tail.

## Then

The assertion shares only the enum name `Level` with the changed value and
names neither the old nor the new variant in its compared operands (the
message pins nothing), so it does not confirm
observation: the finding stays `weakly_exposed` (#15274).

```expected-classes
probe:src_lib.rs:return_value:89d789d0 -> weakly_exposed
```

## Must Not

Report `exposed`: the test fails on both versions.
