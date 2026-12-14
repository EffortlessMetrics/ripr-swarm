# Fixture: rust_relational_boundary_recursive_earlier_exit

Spec: RIPR-SPEC-0164

Issue: #19487

## Given

`fee(a, depth)` is recursive, but its early exit `if depth == 0 { return 0; }`
does not name `fee`. The edit turns `if a > 18` into `if a >= 18`. The test
asserts `fee(18, 0) == 0`: the only call on the boundary value `18` passes
`depth = 0`, so it returns before the comparison, and nothing on that exit
path re-enters `fee`.

## When

Run `cargo xtask fixtures rust_relational_boundary_recursive_earlier_exit`.

## Then

The call's literal arguments decide the earlier guard, so `fee(18, 0)` is not
a boundary row for the changed comparison, even though the owner recurses
elsewhere (the comparison's own `else` branch). The single predicate finding
reads `infection_unknown` with the call named.

```expected-classes
probe:src_lib.rs:predicate:fe722fc7 -> infection_unknown
```

## Must Not

- Read `exposed` from a call whose own arguments return before the changed
  comparison runs because the owner names itself on a branch the call does
  not take.
- Withdraw a row of an owner that names itself when the call can still reach
  a place that may re-enter it (in the guard, the exit, a statement before
  it, or code after a branch that falls through).
