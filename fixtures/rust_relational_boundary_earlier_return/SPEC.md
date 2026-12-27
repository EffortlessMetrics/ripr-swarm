# Fixture: rust_relational_boundary_earlier_return

Spec: RIPR-SPEC-0164

Issue: #17955

## Given

`discount(qty, price)` returns `0` from `if price == 0 { return 0; }` before
it compares `qty`. The edit turns `if qty > 10` into `if qty >= 10`. The test
asserts `discount(10, 0) == 0`, `discount(50, 8) == 4` and
`discount(1, 8) == 8`: the only call on the boundary value `10` passes
`price = 0`, so it takes the earlier return.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and on the tree after it.

## When

Run `cargo xtask fixtures rust_relational_boundary_earlier_return`.

## Then

The call's literal arguments decide the earlier guard, so `discount(10, 0)`
is not a boundary row for the changed comparison. No call that reaches the
comparison sits on its boundary, and the single predicate finding reads
`infection_unknown` with the call named.

```expected-classes
probe:src_lib.rs:predicate:6eb094fd -> infection_unknown
```

## Must Not

- Read `exposed` from a call whose own arguments return before the changed
  comparison runs.
- Name a missing boundary input, since the test already passes the boundary
  value.
