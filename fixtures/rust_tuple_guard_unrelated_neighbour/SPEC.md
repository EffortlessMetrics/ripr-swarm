# Fixture: rust_tuple_guard_unrelated_neighbour

Spec: RIPR-SPEC-0443

## Given

The fixture is `rust_tuple_guard_other_branch` with one more test in the same file. The edit swaps the operands in the then arm of `if a.0 > 100`. The only assertion that calls `f` passes `Money(2)`. The neighbour test `zz_unrelated` asserts `1 + 1 == 2` and never names `f`, so it is linked only through the shared file (#18328).

## When

Run `cargo xtask fixtures rust_tuple_guard_unrelated_neighbour`.

## Then

The neighbour cannot run `f`, because nothing else holds the owner. The only call still selects the else arm, so the single return-value finding reads `weakly_exposed`, the same as without the neighbour.

```expected-classes
probe:src_lib.rs:return_value:14002d8e -> weakly_exposed
```

## Must Not

- Let a related test that never names the owner switch off the other-branch reading.
- Report `exposed`.
