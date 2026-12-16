# Fixture: rust_relational_boundary_guard_passed

Spec: RIPR-SPEC-0164

Issue: #17955

## Given

`fee(a, on)` returns `0` from `if !on { return 0; }` before it compares `a`.
The edit turns `if a > 18` into `if a >= 18`. The test asserts
`fee(18, true) == 1`: the call passes the guard and sits on the boundary.

Executed separately with `cargo test` (not a claim of this analysis): the
test passes on the tree before the edit and fails on the tree after it.

## When

Run `cargo xtask fixtures rust_relational_boundary_guard_passed`.

## Then

The call's literal arguments do not take the earlier return, so it stays a
boundary row and the single predicate finding reads `exposed`.

```expected-classes
probe:src_lib.rs:predicate:fe722fc7 -> exposed
```

## Must Not

- Withdraw a boundary row only because an earlier `if` can return.
