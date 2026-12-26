# Fixture: rust_let_bound_assertion_macro

Spec: RIPR-SPEC-0120

## Given

Two Rust tests call the same binomial coefficient function. Each uses an
assertion wrapper that binds the three expression arguments to typed locals.
One wrapper is declared in the module and the other inside its test function.

## When

The input check changes from `k > n` to `k >= n`. Both tests now fail on
`choose(0, 0)`.

## Then

Both rows name their unread wrapper and report `assertion_admission_unproven`.
The report makes no claim about which macro argument discriminates the edit.

```expected-classes
probe:src_lib.rs:predicate:3f577608 -> reachable_unrevealed
```

## Must Not

A similar macro that only computes a value leaves the no-assertion row intact.
