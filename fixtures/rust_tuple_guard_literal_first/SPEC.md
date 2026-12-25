# Fixture: rust_tuple_guard_literal_first

Spec: RIPR-SPEC-0443

## Given

The fixture is `rust_tuple_guard_other_branch` with the assertion's operands
swapped: `assert_eq!(Money(0), f(Money(2), Money(3)))` (#18248). The edit swaps
the operands in the then arm of `if a.0 > 100`, and the only call passes
`Money(2)`.

## When

Run `cargo xtask fixtures rust_tuple_guard_literal_first`.

## Then

`assert_eq!` is symmetric, so the call still selects the else arm and the single
return-value finding reads `weakly_exposed`, the same as with the call first.

```expected-classes
probe:src_lib.rs:return_value:14002d8e -> weakly_exposed
```

## Must Not

- Let the order of the `assert_eq!` operands switch off the other-branch reading.
- Report `exposed`.
