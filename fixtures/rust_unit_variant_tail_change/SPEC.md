# Fixture: rust_unit_variant_tail_change

Spec: RIPR-SPEC-0197

## Given

`max_level`'s whole body changes from `Level::Trace` to `Level::Debug`, two
unit variants of the enum `Level` declared in the same file. The only test
pins `assert_eq!(max_level(), Level::Debug)`.

## When

`ripr check` analyzes the changed tail.

## Then

The tail reaches the owner's returned value (propagation `yes`) and the exact
owner pin exposes it (#15274).

## Must Not

Leave the tail `propagation_unknown`: the two variants are different values
on every call.
